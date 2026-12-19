use gpui::{Bounds, Pixels, Size, point};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationHorizontal {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NotificationVertical {
    Top,
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NotificationPosition {
    pub horizontal: NotificationHorizontal,
    pub vertical: NotificationVertical,
}

impl NotificationPosition {
    pub fn window_bounds(
        self,
        visible: Bounds<Pixels>,
        size: Size<Pixels>,
        margin: Pixels,
    ) -> Bounds<Pixels> {
        let size = Size::new(
            size.width.min(visible.size.width),
            size.height.min(visible.size.height),
        );
        let margin = margin.max(gpui::px(0.));
        let x = match self.horizontal {
            NotificationHorizontal::Left => visible.origin.x + margin,
            NotificationHorizontal::Center => {
                visible.origin.x + (visible.size.width - size.width) / 2.
            }
            NotificationHorizontal::Right => {
                visible.origin.x + visible.size.width - size.width - margin
            }
        };
        let y = match self.vertical {
            NotificationVertical::Top => visible.origin.y + margin,
            NotificationVertical::Bottom => {
                visible.origin.y + visible.size.height - size.height - margin
            }
        };
        let x = x
            .max(visible.origin.x)
            .min(visible.origin.x + visible.size.width - size.width);
        let y = y
            .max(visible.origin.y)
            .min(visible.origin.y + visible.size.height - size.height);
        Bounds::new(point(x, y), size)
    }

    pub fn stacked_window_bounds(
        self,
        visible: Bounds<Pixels>,
        size: Size<Pixels>,
        margin: Pixels,
        stack_index: usize,
        gap: Pixels,
    ) -> Bounds<Pixels> {
        let mut bounds = self.window_bounds(visible, size, margin);
        let distance = (size.height + gap) * stack_index as f32;
        let y = match self.vertical {
            NotificationVertical::Top => bounds.origin.y + distance,
            NotificationVertical::Bottom => bounds.origin.y - distance,
        };
        let min_y = visible.origin.y + margin;
        let max_y = visible.origin.y + visible.size.height - size.height - margin;
        bounds.origin.y = y.max(min_y).min(max_y.max(min_y));
        bounds
    }
}

pub(crate) fn system_notification_position() -> NotificationPosition {
    #[cfg(target_os = "macos")]
    {
        return position(NotificationHorizontal::Right, NotificationVertical::Top);
    }
    #[cfg(target_os = "windows")]
    {
        return position(NotificationHorizontal::Right, NotificationVertical::Bottom);
    }
    #[cfg(target_os = "linux")]
    {
        return linux_notification_position();
    }
    #[allow(unreachable_code)]
    position(NotificationHorizontal::Right, NotificationVertical::Top)
}

#[cfg(target_os = "linux")]
fn linux_notification_position() -> NotificationPosition {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .or_else(|_| std::env::var("XDG_SESSION_DESKTOP"))
        .unwrap_or_default()
        .to_ascii_lowercase();

    if desktop.contains("kde") || desktop.contains("plasma") {
        return plasma_notification_position().unwrap_or_else(|| {
            position(NotificationHorizontal::Right, NotificationVertical::Bottom)
        });
    }
    if desktop.contains("gnome") {
        return position(NotificationHorizontal::Center, NotificationVertical::Top);
    }
    if desktop.contains("xfce") || desktop.contains("pantheon") {
        return position(NotificationHorizontal::Right, NotificationVertical::Top);
    }
    if desktop.contains("cinnamon") || desktop.contains("mate") || desktop.contains("lxqt") {
        return position(NotificationHorizontal::Right, NotificationVertical::Bottom);
    }

    // KDE-based distros may expose a session name even when XDG_CURRENT_DESKTOP
    // is missing or contains only a vendor-specific label.
    let session = std::env::var("DESKTOP_SESSION")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if session.contains("plasma") || session.contains("kde") {
        return plasma_notification_position().unwrap_or_else(|| {
            position(NotificationHorizontal::Right, NotificationVertical::Bottom)
        });
    }
    if session.contains("gnome") {
        return position(NotificationHorizontal::Center, NotificationVertical::Top);
    }
    position(NotificationHorizontal::Right, NotificationVertical::Bottom)
}

#[cfg(target_os = "linux")]
fn plasma_notification_position() -> Option<NotificationPosition> {
    let config_path = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".config"))
        })?
        .join("plasmanotifyrc");
    let contents = std::fs::read_to_string(config_path).ok()?;
    let mut in_notifications = false;
    for line in contents.lines().map(str::trim) {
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
        if !key.trim().eq_ignore_ascii_case("PopupPosition") {
            continue;
        }
        return parse_plasma_position(value.trim());
    }
    None
}

#[cfg(target_os = "linux")]
fn parse_plasma_position(value: &str) -> Option<NotificationPosition> {
    let normalized = value.trim().to_ascii_lowercase();
    let (horizontal, vertical) = match normalized.as_str() {
        "topleft" | "1" => (NotificationHorizontal::Left, NotificationVertical::Top),
        "topcenter" | "2" => (NotificationHorizontal::Center, NotificationVertical::Top),
        "topright" | "3" => (NotificationHorizontal::Right, NotificationVertical::Top),
        "bottomleft" | "4" => (NotificationHorizontal::Left, NotificationVertical::Bottom),
        "bottomcenter" | "5" => (NotificationHorizontal::Center, NotificationVertical::Bottom),
        "bottomright" | "6" | "closetowidget" | "0" => {
            (NotificationHorizontal::Right, NotificationVertical::Bottom)
        }
        _ => return None,
    };
    Some(position(horizontal, vertical))
}

const fn position(
    horizontal: NotificationHorizontal,
    vertical: NotificationVertical,
) -> NotificationPosition {
    NotificationPosition {
        horizontal,
        vertical,
    }
}

#[cfg(test)]
mod incoming_tests {
    use super::*;
    use gpui::{px, size};
    #[test]
    fn incoming_notification_stays_inside_negative_origin_work_area() {
        let work = Bounds::new(point(px(-1920.), px(28.)), size(px(1920.), px(1000.)));
        let placed = position(NotificationHorizontal::Right, NotificationVertical::Top)
            .window_bounds(work, size(px(328.), px(310.)), px(16.));
        assert_eq!(placed.origin, point(px(-344.), px(44.)));
        let tiny = Bounds::new(point(px(0.), px(0.)), size(px(200.), px(200.)));
        let placed = position(NotificationHorizontal::Right, NotificationVertical::Bottom)
            .window_bounds(tiny, size(px(328.), px(310.)), px(16.));
        assert_eq!(placed, tiny);
    }
}
