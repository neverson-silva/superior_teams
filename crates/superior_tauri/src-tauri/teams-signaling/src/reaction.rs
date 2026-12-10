use serde_json::{Value, json};

pub const DEFAULT_SKIN_TONE: u8 = 2;
const REACTION_TYPE: &str = "Reaction";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reaction {
    Like,
    Heart,
    Applause,
    Laugh,
    Surprised,
    Other(String),
}

impl Reaction {
    pub const ALL: [Reaction; 5] = [
        Reaction::Like,
        Reaction::Heart,
        Reaction::Applause,
        Reaction::Laugh,
        Reaction::Surprised,
    ];

    pub fn name(&self) -> &str {
        match self {
            Reaction::Like => "like",
            Reaction::Heart => "heart",
            Reaction::Applause => "applause",
            Reaction::Laugh => "laugh",
            Reaction::Surprised => "surprised",
            Reaction::Other(name) => name,
        }
    }

    pub fn from_name(name: &str) -> Option<Reaction> {
        if name.trim().is_empty() {
            return None;
        }
        Some(
            Reaction::ALL
                .into_iter()
                .find(|reaction| reaction.name() == name)
                .unwrap_or_else(|| Reaction::Other(name.to_owned())),
        )
    }

    fn takes_skin_tone(&self) -> bool {
        matches!(self, Reaction::Like | Reaction::Applause)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReactionEvent {
    pub mri: String,
    pub reaction: Reaction,
    pub count: u32,
}

pub fn reaction_message(
    from: Value,
    reaction: Reaction,
    operation_id: &str,
    value_id: &str,
) -> Value {
    let skin_tone = reaction.takes_skin_tone().then_some(DEFAULT_SKIN_TONE);
    json!({
        "from": from,
        "messageContent": [{
            "operationId": operation_id,
            "type": REACTION_TYPE,
            "scope": "all",
            "to": [],
            "payload": {"values": [{
                "id": value_id,
                "name": reaction.name(),
                "count": 1,
                "attributes": {"skinTone": skin_tone},
            }]},
        }],
    })
}

pub fn parse_reactions(body: &Value) -> Vec<ReactionEvent> {
    let items: Vec<&Value> = match body["messageContent"].as_array() {
        Some(items) => items.iter().collect(),
        None => vec![body],
    };
    items
        .into_iter()
        .filter(|item| item["type"].as_str() == Some(REACTION_TYPE))
        .flat_map(|item| {
            let mri = item["from"]["id"]
                .as_str()
                .or_else(|| body["from"]["id"].as_str())
                .unwrap_or_default();
            item["payload"]["values"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(move |value| {
                    Some(ReactionEvent {
                        mri: mri.to_owned(),
                        reaction: Reaction::from_name(value["name"].as_str()?)?,
                        count: value["count"]
                            .as_u64()
                            .map_or(1, |count| u32::try_from(count).unwrap_or(u32::MAX)),
                    })
                })
        })
        .filter(|event| !event.mri.is_empty())
        .collect()
}
