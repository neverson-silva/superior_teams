use serde_json::Value;

#[derive(Clone, Debug)]
pub struct CardInvokeRequest {
    pub card_index: usize,
    pub action: Value,
    pub inputs: Value,
    pub trigger: CardInvokeTrigger,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardInvokeTrigger {
    Manual,
    Automatic,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardChoice {
    pub title: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CardTaskContent {
    Card(Value),
    Url {
        url: String,
        fallback_url: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct CardTaskDialog {
    pub title: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub content: CardTaskContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CardActionOutcome {
    Sent,
    Message(String),
    ReplaceCard(Value),
    OpenDialog(CardTaskDialog),
}
