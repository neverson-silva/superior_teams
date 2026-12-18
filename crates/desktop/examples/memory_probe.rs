//! Standalone measurement only: does not load account, database, or services.
use std::{io::Write, time::Duration};
fn mark(stage: &str) {
    eprintln!("MEMORY_STAGE {stage}");
    std::io::stderr().flush().unwrap();
    std::thread::sleep(Duration::from_secs(8));
}
fn main() {
    mark("rust_minimal");
    let mode = std::env::args().nth(1).unwrap_or_default();
    if mode == "effects" {
        let effects = native_media_effects::NativeMediaEffects::new().unwrap();
        mark("effects_initialized");
        drop(effects);
        mark("effects_dropped");
    } else if mode == "runtime" {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        mark("runtime_initialized");
        drop(runtime);
        mark("runtime_dropped");
    } else if mode == "platform" {
        let application = gpui_platform::application();
        mark("gpui_platform_initialized");
        drop(application);
        mark("gpui_platform_dropped");
    } else if mode == "database" {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let path = std::env::temp_dir().join(format!("superior-memory-{}.db", std::process::id()));
        let database = runtime
            .block_on(turso::Builder::new_local(path.to_str().unwrap()).build())
            .unwrap();
        let connection = database.connect().unwrap();
        mark("database_initialized");
        drop(connection);
        drop(database);
        drop(runtime);
        mark("database_dropped");
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
    } else if mode == "gpui" {
        use gpui::{AppContext as _, Context, IntoElement, Render, Window, div, prelude::*};
        struct Empty;
        impl Render for Empty {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().size_full()
            }
        }
        gpui_platform::application().run(|cx| {
            cx.spawn(async |cx| {
                cx.open_window(gpui::WindowOptions::default(), |_, cx| cx.new(|_| Empty))
                    .await
                    .unwrap();
                eprintln!("MEMORY_STAGE gpui_window_created");
            })
            .detach();
            cx.spawn(async |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(20))
                    .await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    }
}
