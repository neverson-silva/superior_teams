//! Account mailbox automatic replies, independent of local preferences.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyDateTime {
    pub date_time: String,
    pub time_zone: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AutomaticReplies {
    pub status: String,
    pub external_audience: String,
    pub internal_reply_message: String,
    pub external_reply_message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_start_date_time: Option<ReplyDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scheduled_end_date_time: Option<ReplyDateTime>,
}
impl Default for AutomaticReplies {
    fn default() -> Self {
        Self {
            status: "disabled".into(),
            external_audience: "none".into(),
            internal_reply_message: String::new(),
            external_reply_message: String::new(),
            scheduled_start_date_time: None,
            scheduled_end_date_time: None,
        }
    }
}
impl AutomaticReplies {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.status == "disabled" {
            return Ok(());
        }
        if self.internal_reply_message.trim().is_empty() {
            return Err("settings.absence.messageRequired");
        }
        if self.external_audience != "none" && self.external_reply_message.trim().is_empty() {
            return Err("settings.absence.messageRequired");
        }
        if self.status == "scheduled" {
            let parse = |date: &Option<ReplyDateTime>| {
                date.as_ref().and_then(|d| {
                    chrono::NaiveDateTime::parse_from_str(&d.date_time, "%Y-%m-%dT%H:%M:%S%.f").ok()
                })
            };
            match (
                parse(&self.scheduled_start_date_time),
                parse(&self.scheduled_end_date_time),
            ) {
                (Some(start), Some(end)) if end > start => {}
                _ => return Err("settings.absence.invalidPeriod"),
            }
        }
        Ok(())
    }
}
