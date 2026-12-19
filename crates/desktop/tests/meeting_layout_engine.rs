// The geometry solver is deliberately UI-free, so its layout matrix can run
// without starting GPUI or depending on a native window.
#[path = "../src/ui/meeting/meeting_layout_engine.rs"]
mod meeting_layout_engine;
