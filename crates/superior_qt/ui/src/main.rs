use std::{
    env,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, SystemTime},
};

use cxx_qt_lib::{
    QGuiApplication, QMap, QMapPair_QString_QVariant, QQmlApplicationEngine, QQuickStyle, QString,
    QUrl, QVariant,
};

mod app_backend;
mod application;
mod auth;
mod calendar_timezone;
mod domain;
mod errors;
mod infrastructure;
mod startup_data;
mod syntax_highlighting;

unsafe extern "C" {
    fn register_superior_teams_native_types();
    fn initialize_qt_webengine();
    fn register_meeting_screen_video_output();
}

#[cfg(target_os = "macos")]
fn mac_titlebar_double_click_action() -> String {
    let Ok(output) = Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleActionOnDoubleClick"])
        .output()
    else {
        return "maximize".to_owned();
    };
    if !output.status.success() {
        return "maximize".to_owned();
    }
    match String::from_utf8_lossy(&output.stdout)
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "minimize" => "minimize".to_owned(),
        "none" => "none".to_owned(),
        // macOS calls the zoom action "Maximize" in this preference.
        _ => "maximize".to_owned(),
    }
}

#[cfg(not(target_os = "macos"))]
fn mac_titlebar_double_click_action() -> String {
    "maximize".to_owned()
}

fn run_qt_window(entry: &Path) {
    let tokio_runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to initialize Tokio runtime");
    app_backend::set_tokio_handle(tokio_runtime.handle().clone())
        .expect("Tokio runtime handle must only be set once");
    QQuickStyle::set_style(&QString::from("Basic"));
    unsafe { initialize_qt_webengine() };
    let mut app = QGuiApplication::new();
    cxx_qt::init_crate!(cxx_qt);
    cxx_qt::init_qml_module!("Superior.Teams.Backend");
    unsafe { register_superior_teams_native_types() };
    unsafe { register_meeting_screen_video_output() };
    app.pin_mut()
        .set_application_name(&QString::from("Superior Teams"));
    app.pin_mut()
        .set_application_display_name(&QString::from("Superior Teams"));

    let mut engine = QQmlApplicationEngine::new();
    let mut initial_properties = QMap::<QMapPair_QString_QVariant>::default();
    initial_properties.insert(
        QString::from("macTitleBarDoubleClickAction"),
        QVariant::from(&QString::from(mac_titlebar_double_click_action())),
    );
    engine.pin_mut().set_initial_properties(&initial_properties);
    engine.pin_mut().load(&QUrl::from_local_file(&QString::from(
        entry.to_string_lossy().as_ref(),
    )));
    app.pin_mut().exec();
}

fn launch(entry: &Path) -> std::io::Result<Child> {
    let executable = env::current_exe()?;
    let controls_config = entry
        .parent()
        .and_then(Path::parent)
        .map(|dir| dir.join("qtquickcontrols2.conf"));
    Command::new(executable)
        .arg("--qt-window")
        .current_dir(entry.parent().unwrap_or(Path::new(".")))
        .env(
            "QT_QUICK_CONTROLS_CONF",
            controls_config.unwrap_or_default(),
        )
        .env("QT_QUICK_CONTROLS_STYLE", "Basic")
        .stdin(Stdio::null())
        .spawn()
}

fn latest_change(dir: &Path) -> SystemTime {
    fn scan(dir: &Path, newest: &mut SystemTime) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if matches!(
                    path.file_name().and_then(|name| name.to_str()),
                    Some("target" | ".git")
                ) {
                    continue;
                }
                scan(&path, newest);
            } else if path.extension().is_some_and(|ext| {
                matches!(
                    ext.to_str(),
                    Some("qml" | "js" | "svg" | "png" | "jpg" | "webp" | "conf")
                )
            }) {
                if let Ok(modified) = entry.metadata().and_then(|metadata| metadata.modified()) {
                    *newest = (*newest).max(modified);
                }
            }
        }
    }

    let mut newest = SystemTime::UNIX_EPOCH;
    scan(dir, &mut newest);
    newest
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let entry = root.join("qml/Main.qml");
    if env::args_os().any(|arg| arg == "--qt-window") {
        run_qt_window(&entry);
        return Ok(());
    }
    let mut child = launch(&entry)?;

    let mut revision = latest_change(&root);
    loop {
        thread::sleep(Duration::from_millis(350));
        let current = latest_change(&root);
        if current > revision {
            revision = current;
            if child.try_wait()?.is_none() {
                let _ = child.kill();
                let _ = child.wait();
            }
            thread::sleep(Duration::from_millis(120));
            child = launch(&entry)?;
            println!("Qt Quick source or asset changed; relaunched the native window.");
            continue;
        }
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(350));
            child = launch(&entry)?;
            println!("Qt Quick exited unexpectedly; restarted the native window.");
        }
    }
}
