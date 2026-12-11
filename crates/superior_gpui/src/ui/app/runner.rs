/// Owns process-level initialization for the GPUI application.
pub struct SuperiorTeamsApp;

impl SuperiorTeamsApp {
    pub fn run() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("failed to start the application runtime");
        crate::app_backend::set_tokio_handle(runtime.handle().clone())
            .expect("Tokio runtime is initialized once per process");

        let rail_preview = std::env::var("SUPERIOR_RAIL_BADGE_PREVIEW").ok();
        gpui_platform::application().run(move |cx| {
            if let Some(mode) = rail_preview.as_deref() {
                crate::ui::navigation::open_rail_badge_preview_window(
                    cx,
                    mode.eq_ignore_ascii_case("narrow"),
                );
            } else {
                super::open_app_window(cx);
            }
        });

        drop(runtime);
    }
}
