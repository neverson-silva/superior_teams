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
    startup_trace::start();
    ui::app::SuperiorTeamsApp::run();
}
