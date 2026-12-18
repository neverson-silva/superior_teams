use crate::ui::theme::Theme;
use gpui::{BoxShadow, Div, Hsla, Pixels, Styled, div, point, px, rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceEdge {
    Top,
    Bottom,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceElevation {
    None,
    Subtle,
    Medium,
}

/// Build a decorative edge divider with an optional directional shadow.
/// The divider is absolutely positioned, so it adds no layout size; its box
/// remains one hairline thick and the shadow itself does not affect hit testing.
pub fn elevated_divider(
    theme: Theme,
    edge: SurfaceEdge,
    elevation: SurfaceElevation,
    color: u32,
    thickness: Pixels,
    edge_inset: Pixels,
) -> Div {
    let shadows = surface_elevation_shadow(theme, edge, elevation);
    let divider = div().absolute().bg(rgb(color));
    let divider = if shadows.is_empty() {
        divider
    } else {
        divider.shadow(shadows)
    };

    match edge {
        SurfaceEdge::Top => divider.left_0().right_0().top(edge_inset).h(thickness),
        SurfaceEdge::Bottom => divider.left_0().right_0().bottom(edge_inset).h(thickness),
        SurfaceEdge::Left => divider.left(edge_inset).top_0().bottom_0().w(thickness),
        SurfaceEdge::Right => divider.right(edge_inset).top_0().bottom_0().w(thickness),
    }
}

/// Directional surface separation using the design-system shadow tokens.
/// High Contrast retains its explicit divider without adding a shadow.
pub(crate) fn surface_elevation_shadow(
    theme: Theme,
    edge: SurfaceEdge,
    elevation: SurfaceElevation,
) -> Vec<BoxShadow> {
    let (opacity_scale, contact_blur, ambient_blur, contact_distance, ambient_distance) =
        match elevation {
            SurfaceElevation::None => return Vec::new(),
            SurfaceElevation::Subtle => (0.55, 1.5, 5., 1., 3.),
            SurfaceElevation::Medium => (0.9, 2., 8., 1., 4.),
        };
    if matches!(theme.variant, crate::ui::theme::ThemeVariant::HighContrast) {
        return Vec::new();
    }

    let (x_direction, y_direction) = match edge {
        SurfaceEdge::Top => (0., -1.),
        SurfaceEdge::Bottom => (0., 1.),
        SurfaceEdge::Left => (-1., 0.),
        SurfaceEdge::Right => (1., 0.),
    };
    let mut contact: Hsla = theme.color("windowFrameShadowContact").into();
    let mut ambient: Hsla = theme.color("windowFrameShadowAmbient").into();
    contact.a *= opacity_scale;
    ambient.a *= opacity_scale;

    vec![
        BoxShadow {
            color: contact,
            blur_radius: px(contact_blur),
            spread_radius: px(0.),
            offset: point(
                px(x_direction * contact_distance),
                px(y_direction * contact_distance),
            ),
            inset: false,
        },
        BoxShadow {
            color: ambient,
            blur_radius: px(ambient_blur),
            spread_radius: px(0.),
            offset: point(
                px(x_direction * ambient_distance),
                px(y_direction * ambient_distance),
            ),
            inset: false,
        },
    ]
}

/// Shared two-layer elevation for floating UI surfaces such as menus,
/// popovers, dropdowns, hover cards, and toasts.
pub(crate) fn floating_surface_shadow() -> Vec<BoxShadow> {
    let theme = Theme::dark();
    let ambient: Hsla = theme.color("floatingSurfaceShadowAmbient").into();
    let contact: Hsla = theme.color("floatingSurfaceShadowContact").into();
    vec![
        BoxShadow {
            color: ambient,
            blur_radius: px(8.),
            spread_radius: px(0.),
            offset: point(px(0.), px(2.)),
            inset: false,
        },
        BoxShadow {
            color: contact,
            blur_radius: px(16.),
            spread_radius: px(0.),
            offset: point(px(0.), px(4.)),
            inset: false,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{SurfaceEdge, SurfaceElevation, surface_elevation_shadow};
    use crate::ui::theme::{Theme, ThemeVariant};
    use gpui::px;

    #[test]
    fn surface_elevation_projects_away_from_each_edge() {
        let theme = Theme::dark();
        let bottom = surface_elevation_shadow(theme, SurfaceEdge::Bottom, SurfaceElevation::Subtle);
        let top = surface_elevation_shadow(theme, SurfaceEdge::Top, SurfaceElevation::Subtle);
        let right = surface_elevation_shadow(theme, SurfaceEdge::Right, SurfaceElevation::Subtle);
        let left = surface_elevation_shadow(theme, SurfaceEdge::Left, SurfaceElevation::Subtle);

        assert_eq!(bottom.len(), 2);
        assert_eq!(bottom[0].offset, gpui::point(px(0.), px(1.)));
        assert_eq!(top[0].offset, gpui::point(px(0.), px(-1.)));
        assert_eq!(right[0].offset, gpui::point(px(1.), px(0.)));
        assert_eq!(left[0].offset, gpui::point(px(-1.), px(0.)));
    }

    #[test]
    fn no_elevation_and_high_contrast_keep_flat_dividers() {
        assert!(
            surface_elevation_shadow(Theme::dark(), SurfaceEdge::Bottom, SurfaceElevation::None,)
                .is_empty()
        );

        let high_contrast = Theme::from_variant(ThemeVariant::HighContrast);
        assert!(
            surface_elevation_shadow(high_contrast, SurfaceEdge::Bottom, SurfaceElevation::Subtle,)
                .is_empty()
        );
    }
}
