//! Business logic adapted from the authorized Tauri application source.

pub mod account_manager;
pub mod activity_badge;
pub mod bootstrap;
pub mod call_report;
pub mod chat_sync_service;
pub mod live_meeting_monitor;
pub mod meeting_call;
pub mod meeting_join;
pub mod message_cache;
pub mod message_engine;
pub mod message_remote;
pub mod other_device_call;
pub mod presence_manager;
pub mod realtime_chat_sync;
pub mod settings_service;
pub mod typing_manager;

pub mod notifications;

pub(crate) mod incoming_calls;
