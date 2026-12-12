use super::*;

pub fn messages_json(items: &[Message]) -> String {
    serde_json::to_string(&items.iter().map(|item| {
        let content = serde_json::to_string(&item.content).unwrap_or_else(|_| "{}".into());
        let local_time = chrono::DateTime::parse_from_rfc3339(&item.created_at)
            .ok()
            // Use the OS local zone directly. The IANA detector can fail on
            // macOS configurations and its UTC fallback shifts chat times.
            .map(|timestamp| timestamp.with_timezone(&chrono::Local));
        let date = local_time
            .as_ref()
            .map(|timestamp| timestamp.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| item.created_at.split('T').next().unwrap_or_default().to_owned());
        let time = local_time
            .as_ref()
            .map(|timestamp| timestamp.format("%H:%M").to_string())
            .unwrap_or_else(|| item.created_at.split('T').nth(1).unwrap_or_default().chars().take(5).collect());
        let words = item.sender_name.split_whitespace().collect::<Vec<_>>();
        let initials = words.iter().take(2).filter_map(|word| word.chars().next()).collect::<String>().to_uppercase();
        json!({
            "messageId": item.id,
            "createdAt": item.created_at,
            "senderId": item.sender_id.as_deref().unwrap_or_default(),
            "author": item.sender_name,
            "initials": initials,
            "tint": "#7772b4",
            "time": time,
            "date": date,
            "deliveryState": item.delivery_state,
            "readReceiptState": item.read_receipt_state,
            "body": item.body,
            "contentJson": content,
            "mine": item.is_mine,
            "reaction": item.reactions.iter().map(|reaction| format!("{} {}", reaction.reaction_type, reaction.count)).collect::<Vec<_>>().join("  "),
            "reactions": item.reactions,
            "hasAttachment": !item.content.attachments.is_empty(),
            "important": item.is_important
        })
    }).collect::<Vec<_>>()).unwrap_or_else(|_| "[]".into())
}
