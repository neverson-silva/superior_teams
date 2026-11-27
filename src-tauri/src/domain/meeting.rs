use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstantMeeting {
    pub id: String,
    pub title: String,
    pub starts_at: String,
    pub ends_at: String,
    pub join_url: String,
    pub attendee_count: usize,
    pub attendee_list_loaded: bool,
}
