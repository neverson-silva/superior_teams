use gpui::{
    AnyElement, Bounds, BoxShadow, Corners, CursorStyle, Decorations, Edges, Hsla, MouseButton,
    ResizeEdge, Size, Tiling, Window, div, point, prelude::*, px, rgba, size,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const CLIENT_INSET: f32 = 32.;
const CORNER_RADIUS: f32 = 11.;
const BORDER_WIDTH: f32 = 1.;
const RESIZE_HIT_SIZE: f32 = 4.;
const AMBIENT_BLUR: f32 = 9.;
const AMBIENT_OFFSET_Y: f32 = 2.;
const CONTACT_BLUR: f32 = 5.;
const CONTACT_OFFSET_Y: f32 = 1.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct RegionRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl RegionRect {
    fn bounds(self) -> Bounds<gpui::Pixels> {
        Bounds::new(
            point(px(self.x), px(self.y)),
            size(px(self.width), px(self.height)),
        )
    }

    fn is_non_empty(self) -> bool {
        self.width > 0. && self.height > 0.
    }
}

#[derive(Clone, Debug, PartialEq)]
enum AppliedInputRegion {
    Client(Vec<RegionRect>),
    Server,
}

#[derive(Default)]
struct X11InputShape {
    connection: Option<x11rb::rust_connection::RustConnection>,
    window_id: Option<u32>,
    last_rectangles: Option<Vec<x11rb::protocol::xproto::Rectangle>>,
    extension_checked: bool,
    extension_available: bool,
    warning_emitted: bool,
}

/// Client-side Linux window frame. It owns only frame rendering and input on
/// the transparent inset; the wrapped application root keeps its own layout.
#[derive(Default)]
pub(crate) struct LinuxWindowFrame {
    last_wayland_region: Option<(gpui::WindowId, AppliedInputRegion)>,
    x11: X11InputShape,
}

impl LinuxWindowFrame {
    pub(crate) fn wrap(
        &mut self,
        window: &mut Window,
        content: AnyElement,
        theme: crate::ui::theme::Theme,
    ) -> AnyElement {
        let decorations = window.window_decorations();
        // On Wayland, maximized and fullscreen window bounds hold the
        // restore geometry. Input regions use the current surface size.
        let window_size = window.viewport_size();
        let scale_factor = window.scale_factor().max(f32::EPSILON);

        let Decorations::Client { tiling } = decorations else {
            window.set_client_inset(px(0.));
            window.set_client_corner_radii(Corners::default());
            let _ = self.apply_input_region(
                window,
                AppliedInputRegion::Server,
                window_size,
                scale_factor,
            );
            return div()
                .id("linux-window-frame")
                .size_full()
                .child(content)
                .into_any_element();
        };

        // Keep the platform inset stable across tiling, maximize and restore.
        // GPUI's Wayland/X11 backends remove the extents on edges constrained by
        // the compositor and restore them without a geometry jump.
        window.set_client_inset(px(CLIENT_INSET));

        let tiling = if window.is_maximized() || window.is_fullscreen() {
            Tiling::tiled()
        } else {
            tiling
        };
        let insets = frame_insets(px(CLIENT_INSET), tiling);
        let radii = corner_radii(px(CORNER_RADIUS), tiling);
        window.set_client_corner_radii(radii);

        let input_rectangles =
            input_region_rectangles(window_size, insets, radii, tiling, window.is_resizable());
        let input_region_applied = self.apply_input_region(
            window,
            AppliedInputRegion::Client(input_rectangles.clone()),
            window_size,
            scale_factor,
        );
        if !input_region_applied {
            // Without X Shape, an X11 client cannot make transparent pixels
            // pass input through. Fall back to a flush, square client surface
            // instead of leaving an invisible 32px area that swallows clicks.
            window.set_client_inset(px(0.));
            window.set_client_corner_radii(Corners::default());
            let mut fallback = div()
                .id("linux-window-frame")
                .relative()
                .size_full()
                .child(content);
            if window.is_resizable() {
                fallback = fallback.children(resize_hit_zones(
                    window_size,
                    Edges::all(px(0.)),
                    Corners::default(),
                    tiling,
                ));
            }
            return fallback.into_any_element();
        }

        let active = window.is_window_active();
        let border_alpha = if active { 0x92 } else { 0x58 };
        let border_color = rgba(((theme.line & 0x00ff_ffff) << 8) | border_alpha);
        let has_external_frame = insets.top > px(0.)
            || insets.right > px(0.)
            || insets.bottom > px(0.)
            || insets.left > px(0.);
        let mut client = div()
            .absolute()
            .left(insets.left)
            .top(insets.top)
            .right(insets.right)
            .bottom(insets.bottom)
            .flex()
            .flex_col()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .border_color(border_color)
            .bg(crate::ui::theme::Theme::dark().color("transparent"))
            // GPUI paints drop shadows before the background and children. The
            // app surface therefore covers the shadow inside its opaque area,
            // while the rounded, transparent inset reveals the exterior tail.
            // This keeps just two GPU shadow primitives instead of clipping
            // and repainting both layers in eight separate regions.
            .when(has_external_frame, |client| {
                client.shadow(frame_shadows(active))
            });
        if !tiling.top {
            client = client.border_t(px(BORDER_WIDTH));
        }
        if !tiling.right {
            client = client.border_r(px(BORDER_WIDTH));
        }
        if !tiling.bottom {
            client = client.border_b(px(BORDER_WIDTH));
        }
        if !tiling.left {
            client = client.border_l(px(BORDER_WIDTH));
        }
        let mut root = div()
            .id("linux-window-frame")
            .relative()
            .size_full()
            .bg(crate::ui::theme::Theme::dark().color("transparent"))
            .child(client.child(content));

        if window.is_resizable() {
            root = root.children(resize_hit_zones(window_size, insets, radii, tiling));
        }

        root.into_any_element()
    }

    fn apply_input_region(
        &mut self,
        window: &Window,
        region: AppliedInputRegion,
        window_size: Size<gpui::Pixels>,
        scale_factor: f32,
    ) -> bool {
        let Ok(handle) = HasWindowHandle::window_handle(window) else {
            return false;
        };
        match handle.as_raw() {
            RawWindowHandle::Xcb(handle) => {
                self.apply_x11_input_region(handle.window.get(), region, window_size, scale_factor)
            }
            RawWindowHandle::Wayland(_) => {
                let window_id = window.window_handle().window_id();
                if self
                    .last_wayland_region
                    .as_ref()
                    .is_some_and(|(last_window_id, last_region)| {
                        *last_window_id == window_id && last_region == &region
                    })
                {
                    return true;
                }
                match &region {
                    // An empty Wayland region passes every click to the window
                    // behind us. Leave the surface interactive during layout.
                    AppliedInputRegion::Client(rectangles) if rectangles.is_empty() => {
                        window.set_input_region(None);
                    }
                    AppliedInputRegion::Client(rectangles) => {
                        let bounds = rectangles
                            .iter()
                            .copied()
                            .map(RegionRect::bounds)
                            .collect::<Vec<_>>();
                        window.set_input_region(Some(&bounds));
                    }
                    AppliedInputRegion::Server => window.set_input_region(None),
                }
                self.last_wayland_region = Some((window_id, region));
                true
            }
            _ => false,
        }
    }

    fn apply_x11_input_region(
        &mut self,
        window_id: u32,
        region: AppliedInputRegion,
        window_size: Size<gpui::Pixels>,
        scale_factor: f32,
    ) -> bool {
        use x11rb::{
            connection::Connection,
            protocol::{
                shape::{ConnectionExt as ShapeConnectionExt, SK, SO},
                xproto::{ClipOrdering, Rectangle},
            },
        };
        let is_server_region = matches!(&region, AppliedInputRegion::Server);

        let rectangles = match region {
            AppliedInputRegion::Client(rectangles) => rectangles
                .into_iter()
                .filter(|rect| rect.is_non_empty())
                .filter_map(|rect| to_x11_rectangle(rect, scale_factor))
                .collect::<Vec<_>>(),
            AppliedInputRegion::Server => vec![Rectangle {
                x: 0,
                y: 0,
                width: (f32::from(window_size.width) * scale_factor)
                    .ceil()
                    .clamp(1., u16::MAX as f32) as u16,
                height: (f32::from(window_size.height) * scale_factor)
                    .ceil()
                    .clamp(1., u16::MAX as f32) as u16,
            }],
        };

        // An X11 window starts with its full rectangular input shape. Avoid
        // opening a second X connection for the server-decoration path unless
        // this same window previously had a custom client-side input region.
        if is_server_region && self.x11.window_id != Some(window_id) {
            self.x11.window_id = Some(window_id);
            self.x11.last_rectangles = None;
            return true;
        }
        if is_server_region && self.x11.last_rectangles.is_none() {
            return true;
        }

        if self.x11.window_id != Some(window_id) {
            self.x11.window_id = Some(window_id);
            self.x11.last_rectangles = None;
        }
        if self
            .x11
            .last_rectangles
            .as_deref()
            .is_some_and(|last| x11_rectangles_equal(last, &rectangles))
        {
            return true;
        }

        if self.x11.connection.is_none() {
            match x11rb::connect(None) {
                Ok((connection, _)) => self.x11.connection = Some(connection),
                Err(error) => {
                    self.warn_x11_once(format!(
                        "could not connect for X Shape input regions: {error}"
                    ));
                    return false;
                }
            }
        }

        let connection = self
            .x11
            .connection
            .as_ref()
            .expect("X11 connection initialized");
        if !self.x11.extension_checked {
            self.x11.extension_checked = true;
            self.x11.extension_available = connection
                .shape_query_version()
                .map(|cookie| cookie.reply().is_ok())
                .unwrap_or(false);
        }
        if !self.x11.extension_available {
            self.warn_x11_once("the X server does not provide the Shape extension".to_owned());
            return false;
        }

        let request = connection.shape_rectangles(
            SO::SET,
            SK::INPUT,
            ClipOrdering::UNSORTED,
            window_id,
            0,
            0,
            &rectangles,
        );
        match request.and_then(|_| connection.flush()) {
            Ok(()) => {
                self.x11.last_rectangles = Some(rectangles);
                true
            }
            Err(error) => {
                self.warn_x11_once(format!("could not apply X Shape input region: {error}"));
                false
            }
        }
    }

    fn warn_x11_once(&mut self, message: String) {
        if !self.x11.warning_emitted {
            eprintln!("[window-frame] x11_input_region_unavailable={message}");
            self.x11.warning_emitted = true;
        }
    }
}

fn x11_rectangles_equal(
    left: &[x11rb::protocol::xproto::Rectangle],
    right: &[x11rb::protocol::xproto::Rectangle],
) -> bool {
    left.len() == right.len()
        && left.iter().zip(right).all(|(left, right)| {
            left.x == right.x
                && left.y == right.y
                && left.width == right.width
                && left.height == right.height
        })
}

fn frame_insets(inset: gpui::Pixels, tiling: Tiling) -> Edges<gpui::Pixels> {
    Edges {
        top: if tiling.top { px(0.) } else { inset },
        right: if tiling.right { px(0.) } else { inset },
        bottom: if tiling.bottom { px(0.) } else { inset },
        left: if tiling.left { px(0.) } else { inset },
    }
}

fn corner_radii(radius: gpui::Pixels, tiling: Tiling) -> Corners<gpui::Pixels> {
    let corner = |round| if round { radius } else { px(0.) };
    Corners {
        top_left: corner(!tiling.top && !tiling.left),
        top_right: corner(!tiling.top && !tiling.right),
        bottom_right: corner(!tiling.bottom && !tiling.right),
        bottom_left: corner(!tiling.bottom && !tiling.left),
    }
}

fn frame_bounds(size: Size<gpui::Pixels>, insets: Edges<gpui::Pixels>) -> Bounds<gpui::Pixels> {
    Bounds::from_corners(
        point(insets.left, insets.top),
        point(
            (size.width - insets.right).max(insets.left),
            (size.height - insets.bottom).max(insets.top),
        ),
    )
}

fn frame_shadows(active: bool) -> Vec<BoxShadow> {
    let opacity = if active { 1. } else { 0.66 };
    let theme = crate::ui::theme::Theme::dark();
    let mut ambient: Hsla = theme.color("windowFrameShadowAmbient").into();
    let mut contact: Hsla = theme.color("windowFrameShadowContact").into();
    ambient.a *= opacity;
    contact.a *= opacity;
    vec![
        BoxShadow {
            color: ambient,
            blur_radius: px(AMBIENT_BLUR),
            spread_radius: px(-1.),
            offset: point(px(0.), px(AMBIENT_OFFSET_Y)),
            inset: false,
        },
        BoxShadow {
            color: contact,
            blur_radius: px(CONTACT_BLUR),
            spread_radius: px(0.),
            offset: point(px(0.), px(CONTACT_OFFSET_Y)),
            inset: false,
        },
    ]
}

fn resize_hit_zones(
    window_size: Size<gpui::Pixels>,
    insets: Edges<gpui::Pixels>,
    radii: Corners<gpui::Pixels>,
    tiling: Tiling,
) -> Vec<AnyElement> {
    let frame = frame_bounds(window_size, insets);
    let hit = px(RESIZE_HIT_SIZE);
    let mut zones = Vec::with_capacity(8);
    let mut add = |edge: ResizeEdge, rect: Bounds<gpui::Pixels>| {
        if rect.size.width <= px(0.) || rect.size.height <= px(0.) {
            return;
        }
        let cursor = resize_cursor(edge);
        zones.push(
            div()
                .absolute()
                .left(rect.origin.x)
                .top(rect.origin.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .cursor(cursor)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    if window.is_resizable() {
                        cx.stop_active_drag(window);
                        cx.stop_propagation();
                        window.start_window_resize(edge);
                    }
                })
                .into_any_element(),
        );
    };
    let region = |x, y, width, height| Bounds::new(point(x, y), size(width, height));

    if !tiling.top {
        let top = if insets.top > px(0.) {
            frame.top() - hit
        } else {
            frame.top()
        };
        add(
            ResizeEdge::Top,
            region(
                frame.left() + radii.top_left,
                top,
                frame.size.width - radii.top_left - radii.top_right,
                hit,
            ),
        );
    }
    if !tiling.bottom {
        let bottom = if insets.bottom > px(0.) {
            frame.bottom()
        } else {
            frame.bottom() - hit
        };
        add(
            ResizeEdge::Bottom,
            region(
                frame.left() + radii.bottom_left,
                bottom,
                frame.size.width - radii.bottom_left - radii.bottom_right,
                hit,
            ),
        );
    }
    if !tiling.left {
        let left = if insets.left > px(0.) {
            frame.left() - hit
        } else {
            frame.left()
        };
        add(
            ResizeEdge::Left,
            region(
                left,
                frame.top() + radii.top_left,
                hit,
                frame.size.height - radii.top_left - radii.bottom_left,
            ),
        );
    }
    if !tiling.right {
        let right = if insets.right > px(0.) {
            frame.right()
        } else {
            frame.right() - hit
        };
        add(
            ResizeEdge::Right,
            region(
                right,
                frame.top() + radii.top_right,
                hit,
                frame.size.height - radii.top_right - radii.bottom_right,
            ),
        );
    }
    if !tiling.top && !tiling.left {
        let left = if insets.left > px(0.) {
            frame.left() - hit
        } else {
            frame.left()
        };
        let top = if insets.top > px(0.) {
            frame.top() - hit
        } else {
            frame.top()
        };
        add(ResizeEdge::TopLeft, region(left, top, hit, hit));
    }
    if !tiling.top && !tiling.right {
        let right = if insets.right > px(0.) {
            frame.right()
        } else {
            frame.right() - hit
        };
        let top = if insets.top > px(0.) {
            frame.top() - hit
        } else {
            frame.top()
        };
        add(ResizeEdge::TopRight, region(right, top, hit, hit));
    }
    if !tiling.bottom && !tiling.left {
        let left = if insets.left > px(0.) {
            frame.left() - hit
        } else {
            frame.left()
        };
        let bottom = if insets.bottom > px(0.) {
            frame.bottom()
        } else {
            frame.bottom() - hit
        };
        add(ResizeEdge::BottomLeft, region(left, bottom, hit, hit));
    }
    if !tiling.bottom && !tiling.right {
        let right = if insets.right > px(0.) {
            frame.right()
        } else {
            frame.right() - hit
        };
        let bottom = if insets.bottom > px(0.) {
            frame.bottom()
        } else {
            frame.bottom() - hit
        };
        add(ResizeEdge::BottomRight, region(right, bottom, hit, hit));
    }
    zones
}

fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

fn input_region_rectangles(
    size: Size<gpui::Pixels>,
    insets: Edges<gpui::Pixels>,
    radii: Corners<gpui::Pixels>,
    tiling: Tiling,
    resizable: bool,
) -> Vec<RegionRect> {
    let frame = frame_bounds(size, insets);
    let (left, top, right, bottom) = (
        f32::from(frame.left()),
        f32::from(frame.top()),
        f32::from(frame.right()),
        f32::from(frame.bottom()),
    );
    let tl = f32::from(radii.top_left);
    let tr = f32::from(radii.top_right);
    let bl = f32::from(radii.bottom_left);
    let br = f32::from(radii.bottom_right);
    let mut rectangles = rounded_frame_rectangles(left, top, right, bottom, tl, tr, bl, br);

    if resizable {
        let hit = RESIZE_HIT_SIZE;
        if !tiling.top {
            rectangles.push(RegionRect {
                x: left + tl,
                y: (top - hit).max(0.),
                width: (right - tr - left - tl).max(0.),
                height: (top - (top - hit).max(0.)).max(0.),
            });
        }
        if !tiling.bottom {
            rectangles.push(RegionRect {
                x: left + bl,
                y: bottom,
                width: (right - br - left - bl).max(0.),
                height: (f32::from(size.height) - bottom).min(hit).max(0.),
            });
        }
        if !tiling.left {
            rectangles.push(RegionRect {
                x: (left - hit).max(0.),
                y: top + tl,
                width: (left - (left - hit).max(0.)).max(0.),
                height: (bottom - bl - top - tl).max(0.),
            });
        }
        if !tiling.right {
            rectangles.push(RegionRect {
                x: right,
                y: top + tr,
                width: (f32::from(size.width) - right).min(hit).max(0.),
                height: (bottom - br - top - tr).max(0.),
            });
        }
        for (enabled, x, y) in [
            (!tiling.top && !tiling.left, left - hit, top - hit),
            (!tiling.top && !tiling.right, right, top - hit),
            (!tiling.bottom && !tiling.left, left - hit, bottom),
            (!tiling.bottom && !tiling.right, right, bottom),
        ] {
            if enabled {
                rectangles.push(RegionRect {
                    x: x.max(0.),
                    y: y.max(0.),
                    width: (hit - (0. - x).max(0.)).max(0.),
                    height: (hit - (0. - y).max(0.)).max(0.),
                });
            }
        }
    }

    rectangles
        .into_iter()
        .filter(|rect| rect.is_non_empty())
        .collect()
}

fn rounded_frame_rectangles(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    top_left: f32,
    top_right: f32,
    bottom_left: f32,
    bottom_right: f32,
) -> Vec<RegionRect> {
    let mut rectangles = Vec::with_capacity(26);
    let top_radius = top_left.max(top_right);
    let bottom_radius = bottom_left.max(bottom_right);
    let top_steps = top_radius.ceil() as usize;
    for step in 0..top_steps {
        let y0 = top + step as f32;
        let y1 = (y0 + 1.).min(top + top_radius);
        let from_top = (y0 + y1) * 0.5 - top;
        let left_inset = circle_corner_inset(top_left, from_top);
        let right_inset = circle_corner_inset(top_right, from_top);
        rectangles.push(RegionRect {
            x: left + left_inset,
            y: y0,
            width: (right - right_inset - left - left_inset).max(0.),
            height: y1 - y0,
        });
    }

    let middle_top = top + top_radius;
    let middle_bottom = bottom - bottom_radius;
    rectangles.push(RegionRect {
        x: left,
        y: middle_top,
        width: right - left,
        height: middle_bottom - middle_top,
    });

    let bottom_steps = bottom_radius.ceil() as usize;
    for step in 0..bottom_steps {
        let y0 = bottom - bottom_radius + step as f32;
        let y1 = (y0 + 1.).min(bottom);
        let from_bottom = bottom - (y0 + y1) * 0.5;
        let left_inset = circle_corner_inset(bottom_left, from_bottom);
        let right_inset = circle_corner_inset(bottom_right, from_bottom);
        rectangles.push(RegionRect {
            x: left + left_inset,
            y: y0,
            width: (right - right_inset - left - left_inset).max(0.),
            height: y1 - y0,
        });
    }
    rectangles
}

fn circle_corner_inset(radius: f32, distance_from_outer_edge: f32) -> f32 {
    if radius <= 0. || distance_from_outer_edge >= radius {
        return 0.;
    }
    let inner = radius - distance_from_outer_edge;
    (radius - (radius * radius - inner * inner).max(0.).sqrt()).max(0.)
}

fn to_x11_rectangle(
    rect: RegionRect,
    scale_factor: f32,
) -> Option<x11rb::protocol::xproto::Rectangle> {
    let scale = scale_factor.max(f32::EPSILON);
    let left = (rect.x * scale).floor().clamp(0., i16::MAX as f32) as i16;
    let top = (rect.y * scale).floor().clamp(0., i16::MAX as f32) as i16;
    let right = ((rect.x + rect.width) * scale)
        .ceil()
        .clamp(0., i16::MAX as f32 + u16::MAX as f32) as u32;
    let bottom = ((rect.y + rect.height) * scale)
        .ceil()
        .clamp(0., i16::MAX as f32 + u16::MAX as f32) as u32;
    let width = right.saturating_sub(left as u32).min(u16::MAX as u32) as u16;
    let height = bottom.saturating_sub(top as u32).min(u16::MAX as u32) as u16;
    (width > 0 && height > 0).then_some(x11rb::protocol::xproto::Rectangle {
        x: left,
        y: top,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_input_excludes_rounded_corners_but_keeps_client_area() {
        let rects = rounded_frame_rectangles(32., 32., 468., 268., 11., 11., 11., 11.);
        assert!(rects.iter().all(|rect| rect.is_non_empty()));
        assert!(!rects.iter().any(|rect| {
            rect.x <= 32.
                && rect.y <= 32.
                && rect.x + rect.width >= 33.
                && rect.y + rect.height >= 33.
        }));
        assert!(rects.iter().any(|rect| rect.y >= 43. && rect.x == 32.));
    }

    #[test]
    fn tiled_sides_have_no_frame_inset_or_rounding() {
        let tiling = Tiling {
            left: true,
            top: true,
            ..Tiling::default()
        };
        let insets = frame_insets(px(CLIENT_INSET), tiling);
        let radii = corner_radii(px(CORNER_RADIUS), tiling);
        assert_eq!(insets.left, px(0.));
        assert_eq!(insets.top, px(0.));
        assert_eq!(radii.top_left, px(0.));
        assert_eq!(radii.top_right, px(0.));
        assert_eq!(insets.right, px(CLIENT_INSET));
        assert_eq!(insets.bottom, px(CLIENT_INSET));
    }

    #[test]
    fn x11_shape_rectangles_compare_by_geometry() {
        let first = x11rb::protocol::xproto::Rectangle {
            x: 12,
            y: 24,
            width: 8,
            height: 4,
        };
        let same = x11rb::protocol::xproto::Rectangle {
            x: 12,
            y: 24,
            width: 8,
            height: 4,
        };
        let moved = x11rb::protocol::xproto::Rectangle { x: 13, ..same };

        assert!(x11_rectangles_equal(&[first], &[same]));
        assert!(!x11_rectangles_equal(&[first], &[moved]));
    }

    #[test]
    fn fractional_scale_rounds_x11_input_outward() {
        let rect = to_x11_rectangle(
            RegionRect {
                x: 32.,
                y: 24.,
                width: 4.,
                height: 8.,
            },
            1.25,
        )
        .expect("non-empty input rectangle");

        assert_eq!(rect.x, 40);
        assert_eq!(rect.y, 30);
        assert_eq!(rect.width, 5);
        assert_eq!(rect.height, 10);
    }

    #[test]
    fn subunit_scale_is_preserved_for_x11_input_regions() {
        let rect = to_x11_rectangle(
            RegionRect {
                x: 32.,
                y: 24.,
                width: 4.,
                height: 8.,
            },
            0.8,
        )
        .expect("non-empty input rectangle");

        assert_eq!(rect.x, 25);
        assert_eq!(rect.y, 19);
        assert_eq!(rect.width, 4);
        assert_eq!(rect.height, 7);
    }
}
