#[cfg(all(feature = "dev-profiling", not(debug_assertions)))]
compile_error!("dev-profiling requires a Cargo profile with debug assertions enabled");

#[cfg(all(feature = "dev-profiling-allocations", debug_assertions))]
#[global_allocator]
static GLOBAL_ALLOCATOR: tracy_client::ProfiledAllocator<std::alloc::System> =
    tracy_client::ProfiledAllocator::new(std::alloc::System, 16);

#[cfg(all(feature = "dev-profiling", debug_assertions))]
mod dev_profiling;
#[cfg(not(all(feature = "dev-profiling", debug_assertions)))]
mod dev_profiling {
    pub(crate) fn start() {}
    pub(crate) fn stop() {}
    pub(crate) fn event(_: &str, _: u64, _: &str) {}
    pub(crate) fn event_with_details(_: &str, _: u64, _: &str, _: &str) {}
    pub(crate) fn in_span<F: std::future::Future>(_: &'static str, future: F) -> F {
        future
    }
    pub(crate) fn profile_scope(_: &'static str) {}
    pub(crate) fn profiling_requested() -> bool {
        false
    }
    pub(crate) fn session_id() -> &'static str {
        ""
    }
    pub(crate) fn process_metric_fields() -> String {
        String::new()
    }
}

pub mod app_backend;
pub mod application;
pub mod auth;
pub mod calendar_timezone;
pub mod domain;
pub mod errors;
pub mod infrastructure;
pub mod startup_data;
pub mod startup_trace;
pub mod syntax_highlighting;
pub mod ui;

fn main() {
    #[cfg(target_os = "linux")]
    if std::env::args_os().any(|arg| arg == "--superior-teams-xwayland-notification-helper") {
        infrastructure::local::desktop_notifications::run_xwayland_notification_helper();
        return;
    }

    infrastructure::local::configure_gpui_gpu_preference();

    #[cfg(debug_assertions)]
    if std::env::args().any(|arg| arg == "--meeting-feedback-preview")
        || std::env::var_os("SUPERIOR_MEETING_FEEDBACK_PREVIEW").is_some()
    {
        ui::app::run_meeting_feedback_preview();
        return;
    }

    #[cfg(debug_assertions)]
    if let Some(scenario) = std::env::args().find_map(|arg| {
        arg.strip_prefix("--incoming-call-preview=")
            .map(str::to_owned)
    }) {
        ui::meeting::incoming_call_preview::run(scenario);
        return;
    }

    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let profile = args.windows(2).find_map(|arguments| {
        (arguments[0] == "--profile").then(|| arguments[1].to_string_lossy().into_owned())
    });
    infrastructure::local::initialize_instance_profile(profile.as_deref());
    let tenant = args.windows(2).find_map(|arguments| {
        (arguments[0] == "--tenant").then(|| arguments[1].to_string_lossy().into_owned())
    });
    infrastructure::local::initialize_instance_tenant(tenant.as_deref());
    let account_kind = args
        .windows(2)
        .find_map(|arguments| {
            (arguments[0] == "--account-kind").then(|| arguments[1].to_string_lossy().into_owned())
        })
        .or_else(|| {
            infrastructure::local::account_registry::local_account_manager()
                .saved_account_kind(infrastructure::local::instance_profile())
                .map(|kind| kind.as_cli_value().to_owned())
        });
    infrastructure::local::initialize_instance_account_kind(account_kind.as_deref());

    // If an identical (profile, tenant) instance is already running, focus it
    // immediately before GPUI or RocksDB initialize.
    if infrastructure::local::instance_ipc::try_activate_instance(
        infrastructure::local::instance_profile(),
        infrastructure::local::instance_tenant(),
    ) {
        return;
    }
    dev_profiling::start();
    startup_trace::start();
    #[cfg(all(feature = "dev-profiling", debug_assertions))]
    let app_lifecycle = tracing::info_span!(
        "app.lifecycle",
        run_id = dev_profiling::session_id(),
        build_profile = "dev"
    )
    .entered();
    ui::app::SuperiorTeamsApp::run();
    infrastructure::local::account_registry::local_account_manager()
        .cleanup_pending_profile_on_exit(infrastructure::local::instance_profile());
    #[cfg(all(feature = "dev-profiling", debug_assertions))]
    drop(app_lifecycle);
    startup_trace::event("application_stopped", 0, "process", "");
    dev_profiling::stop();
}
