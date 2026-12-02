use serde_json::{Value, json};
use session::{Method, Request};

use crate::{
    domain::message::{ChatMessageSearchPage, ChatMessageSearchResult},
    errors::AppError,
};

use super::{GraphClient, graph_url};

const SEARCH_PAGE_SIZE: usize = 15;

pub(super) async fn search_chat_messages(
    client: &GraphClient,
    query: &str,
    offset: usize,
) -> Result<ChatMessageSearchPage, AppError> {
    let url = graph_url(&["search", "query"])?;
    let mut request = Request::with_body(
        Method::Post,
        url,
        json!({
            "requests": [{
                "entityTypes": ["chatMessage"],
                "query": {"queryString": query},
                "from": offset,
                "size": SEARCH_PAGE_SIZE,
                "enableTopResults": true,
            }]
        }),
    );
    request
        .headers
        .push(("Content-Type".to_string(), "application/json".to_string()));

    let response: Value = client.request_json(request, "Chat.Read").await?;
    let Some(container) = response.pointer("/value/0/hitsContainers/0") else {
        return Ok(ChatMessageSearchPage {
            items: Vec::new(),
            next_offset: None,
        });
    };
    let hits = container["hits"].as_array().ok_or_else(|| {
        AppError::new(
            "graph_search_response",
            "O Microsoft Graph retornou resultados de busca em formato inválido.",
        )
    })?;
    let items = hits.iter().filter_map(search_result).collect::<Vec<_>>();
    let next_offset = (container["moreResultsAvailable"].as_bool() == Some(true)
        && !hits.is_empty())
    .then_some(offset + SEARCH_PAGE_SIZE);

    Ok(ChatMessageSearchPage { items, next_offset })
}

fn search_result(hit: &Value) -> Option<ChatMessageSearchResult> {
    let resource = hit.get("resource")?;
    Some(ChatMessageSearchResult {
        message_id: resource.get("id")?.as_str()?.to_owned(),
        chat_id: resource.get("chatId")?.as_str()?.to_owned(),
        summary: hit.get("summary")?.as_str()?.to_owned(),
        sender_name: resource
            .pointer("/from/emailAddress/name")
            .and_then(Value::as_str)
            .or_else(|| {
                resource
                    .pointer("/from/user/displayName")
                    .and_then(Value::as_str)
            })
            .unwrap_or("Microsoft Teams")
            .to_owned(),
        created_at: resource
            .get("createdDateTime")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}
