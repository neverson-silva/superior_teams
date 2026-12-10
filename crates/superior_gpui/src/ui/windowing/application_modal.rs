use gpui::{MouseButton, div, prelude::*};

/// Transparent hit target placed above the main app window while an application
/// modal is open. Root intent filtering supplies the app-wide gate; native
/// adapters extend GPUI 0.3.0's platform-specific `WindowKind::Dialog` behavior
/// to the Qt app-modal flow across separate windows.
pub fn application_modal_input_shield() -> impl IntoElement {
    div()
        .id("application-modal-input-shield")
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .bottom_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Middle, |_, _, cx| cx.stop_propagation())
}
