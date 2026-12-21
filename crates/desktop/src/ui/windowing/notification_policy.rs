//! Desktop notification placement policy and monitor geometry.
//!
//! This module decides a position only. The caller chooses a rendering backend
//! that can honor it; `SystemManaged` means the desktop notification service
//! owns presentation and the app must not guess coordinates.

use gpui::{Bounds, Pixels, Size, point, px};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationPosition {
    TopLeft,
    TopCenter,
    TopRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
    NearNotificationWidget,
    SystemManaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PositionSource {
    DesktopPolicy,
    PlasmaSettings,
    SystemManaged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PositionResolution {
    pub position: NotificationPosition,
    pub source: PositionSource,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinuxDesktop {
    Gnome,
    Plasma,
    Cinnamon,
    Deepin,
    Zorin,
    Lxqt,
    Xfce,
    Mate,
    Other,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LinuxDistro {
    Ubuntu,
    Zorin,
    Other,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SessionType {
    Wayland,
    X11,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Horizontal {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Vertical {
    Top,
    Bottom,
}

impl NotificationPosition {
    fn alignment(self) -> Option<(Horizontal, Vertical)> {
        Some(match self {
            Self::TopLeft => (Horizontal::Left, Vertical::Top),
            Self::TopCenter => (Horizontal::Center, Vertical::Top),
            Self::TopRight => (Horizontal::Right, Vertical::Top),
            Self::BottomLeft => (Horizontal::Left, Vertical::Bottom),
            Self::BottomCenter => (Horizontal::Center, Vertical::Bottom),
            Self::BottomRight => (Horizontal::Right, Vertical::Bottom),
            Self::NearNotificationWidget | Self::SystemManaged => return None,
        })
    }

    pub fn is_system_managed(self) -> bool {
        self.alignment().is_none()
    }

    /// Use a conservative custom corner when a desktop does not expose a
    /// usable placement for an independently rendered application window.
    pub fn custom_surface_fallback(self) -> Self {
        match self {
            Self::NearNotificationWidget | Self::SystemManaged => Self::BottomRight,
            position => position,
        }
    }

    /// `(top, right, bottom, left)` anchors for a layer-shell surface.
    pub fn layer_shell_edges(self) -> Option<(bool, bool, bool, bool)> {
        let (horizontal, vertical) = self.alignment()?;
        Some((
            vertical == Vertical::Top,
            horizontal != Horizontal::Left,
            vertical == Vertical::Bottom,
            horizontal != Horizontal::Right,
        ))
    }

    pub fn is_horizontally_centered(self) -> bool {
        self.alignment()
            .is_some_and(|(horizontal, _)| horizontal == Horizontal::Center)
    }

    pub fn entry_offset(self, distance: f32) -> (f32, f32) {
        match self.alignment() {
            Some((_, Vertical::Top)) => (0., -distance),
            Some((_, Vertical::Bottom)) => (0., distance),
            None => (0., 0.),
        }
    }

    pub fn window_bounds(
        self,
        visible: Bounds<Pixels>,
        size: Size<Pixels>,
        margin: Pixels,
    ) -> Option<Bounds<Pixels>> {
        let (horizontal, vertical) = self.alignment()?;
        let size = Size::new(
            size.width.min(visible.size.width),
            size.height.min(visible.size.height),
        );
        let margin = margin.max(px(0.));
        let x = match horizontal {
            Horizontal::Left => visible.origin.x + margin,
            Horizontal::Center => visible.origin.x + (visible.size.width - size.width) / 2.,
            Horizontal::Right => visible.origin.x + visible.size.width - size.width - margin,
        };
        let y = match vertical {
            Vertical::Top => visible.origin.y + margin,
            Vertical::Bottom => visible.origin.y + visible.size.height - size.height - margin,
        };
        let x = x
            .max(visible.origin.x)
            .min(visible.origin.x + visible.size.width - size.width);
        let y = y
            .max(visible.origin.y)
            .min(visible.origin.y + visible.size.height - size.height);
        Some(Bounds::new(point(x, y), size))
    }

    pub fn stacked_window_bounds(
        self,
        visible: Bounds<Pixels>,
        size: Size<Pixels>,
        margin: Pixels,
        stack_index: usize,
        gap: Pixels,
    ) -> Option<Bounds<Pixels>> {
        let (_, vertical) = self.alignment()?;
        let mut bounds = self.window_bounds(visible, size, margin)?;
        let distance = (size.height + gap) * stack_index as f32;
        let y = match vertical {
            Vertical::Top => bounds.origin.y + distance,
            Vertical::Bottom => bounds.origin.y - distance,
        };
        let min_y = visible.origin.y + margin;
        let max_y = visible.origin.y + visible.size.height - size.height - margin;
        bounds.origin.y = y.max(min_y).min(max_y.max(min_y));
        Some(bounds)
    }
}

pub(crate) fn resolve_system_position(compositor_name: &str) -> PositionResolution {
    #[cfg(target_os = "windows")]
    {
        let _ = compositor_name;
        return fixed(NotificationPosition::BottomRight);
    }
    #[cfg(target_os = "macos")]
    {
        let _ = compositor_name;
        // Keep the existing macOS development preview and incoming surface.
        return fixed(NotificationPosition::TopRight);
    }
    #[cfg(target_os = "linux")]
    {
        let distro = active_linux_distro();
        let desktop = active_linux_desktop(distro);
        let session = session_type(compositor_name);
        return resolve_linux_position(desktop, distro, session);
    }
    #[allow(unreachable_code)]
    fixed(NotificationPosition::SystemManaged)
}

pub(crate) fn compositor_uses_wayland(compositor_name: &str) -> bool {
    #[cfg(target_os = "linux")]
    {
        return session_type(compositor_name) == SessionType::Wayland;
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = compositor_name;
        false
    }
}

pub(crate) fn uses_gnome_banner_queue() -> bool {
    #[cfg(target_os = "linux")]
    {
        active_linux_desktop(active_linux_distro()) == LinuxDesktop::Gnome
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

#[cfg(target_os = "linux")]
fn resolve_linux_position(
    desktop: LinuxDesktop,
    distro: LinuxDistro,
    _session: SessionType,
) -> PositionResolution {
    if desktop == LinuxDesktop::Plasma {
        if let Some(position) = plasma_notification_position() {
            return PositionResolution {
                position,
                source: PositionSource::PlasmaSettings,
            };
        }
        return fixed(NotificationPosition::SystemManaged);
    }
    if desktop == LinuxDesktop::Zorin || distro == LinuxDistro::Zorin {
        return fixed(NotificationPosition::BottomRight);
    }
    match (desktop, distro) {
        (LinuxDesktop::Gnome, _) => fixed(NotificationPosition::TopCenter),
        (LinuxDesktop::Cinnamon | LinuxDesktop::Deepin | LinuxDesktop::Lxqt, _) => {
            fixed(NotificationPosition::BottomRight)
        }
        // Ubuntu is not inferred from ID_LIKE. Derivatives keep their own
        // desktop policy and unknown desktops delegate presentation to the OS.
        (LinuxDesktop::Xfce | LinuxDesktop::Mate | LinuxDesktop::Other, _) => {
            fixed(NotificationPosition::SystemManaged)
        }
        (LinuxDesktop::Plasma | LinuxDesktop::Zorin, _) => {
            fixed(NotificationPosition::SystemManaged)
        }
    }
}

#[cfg(target_os = "linux")]
fn session_type(compositor_name: &str) -> SessionType {
    if compositor_name.eq_ignore_ascii_case("wayland") {
        SessionType::Wayland
    } else if compositor_name.eq_ignore_ascii_case("x11")
        || compositor_name.eq_ignore_ascii_case("x")
    {
        SessionType::X11
    } else {
        match std::env::var("XDG_SESSION_TYPE")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "wayland" => SessionType::Wayland,
            "x11" | "xorg" => SessionType::X11,
            _ => SessionType::Unknown,
        }
    }
}

#[cfg(target_os = "linux")]
fn active_linux_desktop(distro: LinuxDistro) -> LinuxDesktop {
    // Zorin is checked before GNOME because its desktop reports GNOME tokens.
    if distro == LinuxDistro::Zorin {
        return LinuxDesktop::Zorin;
    }
    let names = [
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
        "DESKTOP_SESSION",
    ];
    let values = names
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .collect::<Vec<_>>();
    desktop_from_names(&values)
}

#[cfg(target_os = "linux")]
fn active_linux_distro() -> LinuxDistro {
    let id = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|contents| {
            contents.lines().find_map(|line| {
                let (key, value) = line.split_once('=')?;
                key.trim()
                    .eq_ignore_ascii_case("ID")
                    .then(|| value.trim().trim_matches(['\'', '"']).to_ascii_lowercase())
            })
        })
        .unwrap_or_default();
    distro_from_id(&id)
}

#[cfg(target_os = "linux")]
fn desktop_from_names(names: &[String]) -> LinuxDesktop {
    let tokens = names
        .iter()
        .flat_map(|name| {
            name.split(|character: char| !character.is_ascii_alphanumeric())
                .filter(|token| !token.is_empty())
                .map(str::to_ascii_lowercase)
        })
        .collect::<Vec<_>>();
    let has = |name: &str| tokens.iter().any(|token| token == name);
    if has("deepin") || has("dde") {
        LinuxDesktop::Deepin
    } else if has("plasma") || has("kde") {
        LinuxDesktop::Plasma
    } else if has("gnome") {
        LinuxDesktop::Gnome
    } else if has("cinnamon") {
        LinuxDesktop::Cinnamon
    } else if has("lxqt") {
        LinuxDesktop::Lxqt
    } else if has("xfce") {
        LinuxDesktop::Xfce
    } else if has("mate") {
        LinuxDesktop::Mate
    } else {
        LinuxDesktop::Other
    }
}

#[cfg(target_os = "linux")]
fn distro_from_id(id: &str) -> LinuxDistro {
    match id.trim().to_ascii_lowercase().as_str() {
        "ubuntu" => LinuxDistro::Ubuntu,
        "zorin" | "zorinos" => LinuxDistro::Zorin,
        _ => LinuxDistro::Other,
    }
}

#[cfg(target_os = "linux")]
fn plasma_notification_position() -> Option<NotificationPosition> {
    let config_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|path| !path.is_empty())
                .map(|home| std::path::PathBuf::from(home).join(".config"))
        })?;
    let content = std::fs::read_to_string(config_dir.join("plasmanotifyrc")).ok()?;
    let mut in_notifications = false;
    for line in content.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            in_notifications = line.eq_ignore_ascii_case("[Notifications]");
            continue;
        }
        if !in_notifications {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("PopupPosition") {
            return parse_plasma_position(value.trim());
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn parse_plasma_position(value: &str) -> Option<NotificationPosition> {
    match value
        .trim()
        .trim_matches(['\'', '"'])
        .to_ascii_lowercase()
        .as_str()
    {
        "closetowidget" | "0" => Some(NotificationPosition::NearNotificationWidget),
        "topleft" | "1" => Some(NotificationPosition::TopLeft),
        "topcenter" | "2" => Some(NotificationPosition::TopCenter),
        "topright" | "3" => Some(NotificationPosition::TopRight),
        "bottomleft" | "4" => Some(NotificationPosition::BottomLeft),
        "bottomcenter" | "5" => Some(NotificationPosition::BottomCenter),
        "bottomright" | "6" => Some(NotificationPosition::BottomRight),
        _ => None,
    }
}

const fn fixed(position: NotificationPosition) -> PositionResolution {
    let source = if matches!(position, NotificationPosition::SystemManaged) {
        PositionSource::SystemManaged
    } else {
        PositionSource::DesktopPolicy
    };
    PositionResolution { position, source }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{px, size};

    #[cfg(target_os = "linux")]
    #[test]
    fn explicit_desktop_policies_match_supported_environments() {
        assert_eq!(
            resolve_linux_position(
                LinuxDesktop::Gnome,
                LinuxDistro::Ubuntu,
                SessionType::Wayland
            )
            .position,
            NotificationPosition::TopCenter
        );
        assert_eq!(
            resolve_linux_position(LinuxDesktop::Gnome, LinuxDistro::Other, SessionType::X11)
                .position,
            NotificationPosition::TopCenter
        );
        for desktop in [
            LinuxDesktop::Cinnamon,
            LinuxDesktop::Deepin,
            LinuxDesktop::Zorin,
            LinuxDesktop::Lxqt,
        ] {
            assert_eq!(
                resolve_linux_position(desktop, LinuxDistro::Other, SessionType::Wayland).position,
                NotificationPosition::BottomRight
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zorin_and_ubuntu_detection_do_not_use_ubuntu_derivatives() {
        assert_eq!(distro_from_id("Zorin"), LinuxDistro::Zorin);
        assert_eq!(distro_from_id("pop"), LinuxDistro::Other);
        assert_eq!(
            desktop_from_names(&["GNOME:ubuntu".into()]),
            LinuxDesktop::Gnome
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn plasma_widget_and_unknown_settings_are_not_guessed() {
        assert_eq!(
            parse_plasma_position("CloseToWidget"),
            Some(NotificationPosition::NearNotificationWidget)
        );
        assert_eq!(parse_plasma_position("9"), None);
        assert_eq!(
            parse_plasma_position("TopLeft"),
            Some(NotificationPosition::TopLeft)
        );
        assert_eq!(
            parse_plasma_position("2"),
            Some(NotificationPosition::TopCenter)
        );
        assert_eq!(
            parse_plasma_position("TopRight"),
            Some(NotificationPosition::TopRight)
        );
        assert_eq!(
            parse_plasma_position("BottomLeft"),
            Some(NotificationPosition::BottomLeft)
        );
        assert_eq!(
            parse_plasma_position("5"),
            Some(NotificationPosition::BottomCenter)
        );
        assert_eq!(
            parse_plasma_position("BottomRight"),
            Some(NotificationPosition::BottomRight)
        );
        assert_eq!(
            resolve_linux_position(
                LinuxDesktop::Other,
                LinuxDistro::Other,
                SessionType::Unknown
            )
            .position,
            NotificationPosition::SystemManaged
        );
    }

    #[test]
    fn top_center_and_negative_monitor_coordinates_are_respected() {
        let work = Bounds::new(point(px(-1920.), px(28.)), size(px(1920.), px(1000.)));
        let placed = NotificationPosition::TopCenter
            .window_bounds(work, size(px(328.), px(310.)), px(16.))
            .expect("fixed position");
        assert_eq!(placed.origin, point(px(-1124.), px(44.)));
        let small = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.)));
        assert_eq!(
            NotificationPosition::BottomRight.window_bounds(
                small,
                size(px(328.), px(310.)),
                px(16.)
            ),
            Some(small)
        );
        assert_eq!(
            NotificationPosition::SystemManaged.window_bounds(
                work,
                size(px(100.), px(100.)),
                px(16.)
            ),
            None
        );
    }

    #[test]
    fn custom_surfaces_fall_back_to_a_fixed_corner_without_desktop_geometry() {
        assert_eq!(
            NotificationPosition::SystemManaged.custom_surface_fallback(),
            NotificationPosition::BottomRight
        );
        assert_eq!(
            NotificationPosition::NearNotificationWidget.custom_surface_fallback(),
            NotificationPosition::BottomRight
        );
        assert_eq!(
            NotificationPosition::TopCenter.custom_surface_fallback(),
            NotificationPosition::TopCenter
        );
    }
}
