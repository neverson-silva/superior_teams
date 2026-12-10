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

        gpui_platform::application().run(|cx| {
            super::open_app_window(cx);
        });

        drop(runtime);
    }
}
