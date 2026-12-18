/// Realtime availability normalized to the labels consumed by the chat UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NormalizedPresence {
    pub state: &'static str,
    pub out_of_office: bool,
}

/// Map Graph/Teams availability and activity values to the same visual states
/// used by the official Teams client.
pub fn normalize_presence(
    availability: &str,
    activity: Option<&str>,
    out_of_office: bool,
) -> NormalizedPresence {
    let availability = availability.trim().to_ascii_lowercase();
    let activity = activity.unwrap_or_default().trim().to_ascii_lowercase();
    let has_out_of_office =
        out_of_office || availability == "outofoffice" || activity == "outofoffice";
    let in_call = matches!(availability.as_str(), "inacall" | "inconferencecall")
        || matches!(activity.as_str(), "inacall" | "inconferencecall");
    let state = if has_out_of_office {
        if in_call {
            "out-of-office-in-call"
        } else if availability == "available" || activity == "available" {
            "out-of-office-available"
        } else {
            "out-of-office"
        }
    } else if in_call {
        "in-call"
    } else if availability == "inameeting" || activity == "inameeting" {
        "in-meeting"
    } else if availability == "presenting" || activity == "presenting" {
        "presenting"
    } else if availability == "focusing" || activity == "focusing" {
        "focusing"
    } else if availability == "berightback" || activity == "berightback" {
        "be-right-back"
    } else if availability == "away" || activity == "away" {
        "away"
    } else if matches!(availability.as_str(), "availableidle" | "inactive")
        || matches!(activity.as_str(), "availableidle" | "inactive")
    {
        if availability == "inactive" || activity == "inactive" {
            "inactive"
        } else {
            "available-idle"
        }
    } else if availability == "busyidle" || activity == "busyidle" {
        "away"
    } else if availability == "busy" || activity == "busy" {
        "busy"
    } else if matches!(
        availability.as_str(),
        "donotdisturb" | "urgentinterruptionsonly"
    ) || activity == "donotdisturb"
    {
        "dnd"
    } else if availability == "offline" || activity == "offline" {
        if availability == "offwork" || activity == "offwork" {
            "appear-offline"
        } else {
            "offline"
        }
    } else if availability == "offwork" || activity == "offwork" {
        "appear-offline"
    } else if availability == "available" || activity == "available" {
        "online"
    } else {
        "unknown"
    };

    NormalizedPresence {
        state,
        out_of_office: has_out_of_office,
    }
}

#[cfg(test)]
mod tests {
    use super::{NormalizedPresence, normalize_presence};

    #[test]
    fn maps_supported_realtime_states_to_teams_visual_states() {
        for (input, expected) in [
            ("Available", "online"),
            ("Busy", "busy"),
            ("BusyIdle", "away"),
            ("DoNotDisturb", "dnd"),
            ("Away", "away"),
            ("BeRightBack", "be-right-back"),
            ("AvailableIdle", "available-idle"),
            ("Inactive", "inactive"),
            ("Offline", "offline"),
            ("OffWork", "appear-offline"),
            ("PresenceUnknown", "unknown"),
        ] {
            assert_eq!(
                normalize_presence(input, None, false).state,
                expected,
                "{input}"
            );
        }
    }

    #[test]
    fn retains_out_of_office_and_call_presence_flags() {
        assert_eq!(
            normalize_presence("Available", None, true),
            NormalizedPresence {
                state: "out-of-office-available",
                out_of_office: true,
            }
        );
        assert_eq!(
            normalize_presence("OutOfOffice", Some("InConferenceCall"), false),
            NormalizedPresence {
                state: "out-of-office-in-call",
                out_of_office: true,
            }
        );
    }
}
