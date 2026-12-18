use super::*;
use crate::domain::card_interaction::{
    CardActionOutcome, CardInvokeRequest, CardTaskContent, CardTaskDialog,
};
use crate::domain::message_content::{MessageBlock, MessageContent, is_teams_card_attachment};
use serde_json::{Map, Value, json};

const CARD_DOCUMENT_LIMIT: usize = 128 * 1024;
const CARD_INPUT_LIMIT: usize = 100;

impl<R: MessageRemote> MessageEngine<R> {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn search_adaptive_card_choices(
        &self,
        chat_id: String,
        message_id: String,
        card_index: usize,
        input_id: String,
        query_text: String,
    ) -> Result<Vec<crate::domain::card_interaction::CardChoice>, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        if card_index >= 16
            || input_id.trim().is_empty()
            || input_id.len() > 128
            || input_id.chars().any(char::is_control)
            || query_text.trim().len() < 2
            || query_text.len() > 256
            || query_text.chars().any(char::is_control)
        {
            return Err(invalid_card_action());
        }
        let message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .ok_or_else(invalid_card_action)?;
        let bot_id = message
            .sender_id
            .as_deref()
            .filter(|sender| {
                sender
                    .get(..3)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
            })
            .filter(|sender| sender.len() <= 512 && !sender.chars().any(char::is_control))
            .ok_or_else(invalid_card_action)?
            .to_owned();
        let task_document = self
            .card_task_documents
            .lock()
            .await
            .get(&task_card_key(&chat_id, &message_id, card_index))
            .cloned();
        let document = task_document
            .as_ref()
            .cloned()
            .or_else(|| card_document(&message.content, card_index))
            .ok_or_else(invalid_card_action)?;
        let input = find_card_input(&document, &input_id).ok_or_else(invalid_card_action)?;
        if input.get("type").and_then(Value::as_str) != Some("Input.ChoiceSet") {
            return Err(invalid_card_action());
        }
        let data = input
            .get("choices.data")
            .filter(|data| data.get("type").and_then(Value::as_str) == Some("Data.Query"))
            .ok_or_else(invalid_card_action)?;
        let dataset = data
            .get("dataset")
            .and_then(Value::as_str)
            .filter(|dataset| {
                !dataset.trim().is_empty()
                    && dataset.len() <= 128
                    && !dataset.chars().any(char::is_control)
            })
            .ok_or_else(invalid_card_action)?;
        let count = data
            .get("count")
            .and_then(Value::as_u64)
            .filter(|count| *count > 0)
            .unwrap_or(15)
            .clamp(1, 50);
        let display_name = self
            .cached_current_user_profile()
            .await?
            .and_then(|profile| profile.display_name)
            .unwrap_or_default();
        let response = self
            .remote
            .invoke_card_action(
                chat_id,
                message_id,
                bot_id,
                Some("application/search".to_owned()),
                json!({
                    "queryText": query_text,
                    "queryOptions": {"skip": 0, "top": count},
                    "dataset": dataset,
                }),
                display_name,
            )
            .await?;
        if response
            .get("statusCode")
            .and_then(Value::as_u64)
            .is_some_and(|status| status >= 400)
        {
            return Err(AppError::new(
                "card_choice_search_failed",
                "O aplicativo não conseguiu pesquisar opções para este campo.",
            ));
        }
        let results = response
            .pointer("/value/results")
            .or_else(|| response.pointer("/results"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|result| {
                let title = result.get("title")?.as_str()?.trim();
                let value = result.get("value")?.as_str()?;
                (!title.is_empty()
                    && title.len() <= 512
                    && value.len() <= 512
                    && !title.chars().any(char::is_control)
                    && !value.chars().any(char::is_control))
                .then(|| crate::domain::card_interaction::CardChoice {
                    title: title.to_owned(),
                    value: value.to_owned(),
                })
            })
            .take(count as usize)
            .collect();
        Ok(results)
    }

    /// Sends an interactive card action after checking that the selected card
    /// belongs to this message and that the message was posted by a bot.
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn invoke_adaptive_card_action(
        &self,
        chat_id: String,
        message_id: String,
        request: CardInvokeRequest,
    ) -> Result<CardActionOutcome, AppError> {
        validate_chat_message_action_id(&chat_id, "chat")?;
        validate_chat_message_action_id(&message_id, "message")?;
        if request.card_index >= 16 || request.inputs.as_object().is_none() {
            return Err(invalid_card_action());
        }
        if serde_json::to_vec(&request.action)
            .map_or(true, |value| value.len() > CARD_DOCUMENT_LIMIT)
            || serde_json::to_vec(&request.inputs)
                .map_or(true, |value| value.len() > CARD_DOCUMENT_LIMIT)
            || request.inputs.as_object().is_some_and(|inputs| {
                inputs.len() > CARD_INPUT_LIMIT
                    || inputs.iter().any(|(key, value)| {
                        key.trim().is_empty()
                            || key.len() > 128
                            || key.chars().any(char::is_control)
                            || !value.is_string()
                            || value.as_str().is_some_and(|text| text.len() > 8192)
                    })
            })
        {
            return Err(invalid_card_action());
        }

        let mut message = self
            .database
            .get_message(chat_id.clone(), message_id.clone())
            .await?
            .ok_or_else(invalid_card_action)?;
        let task_key = task_card_key(&chat_id, &message_id, request.card_index);
        let task_document = self
            .card_task_documents
            .lock()
            .await
            .get(&task_key)
            .cloned();
        let bot_id = message
            .sender_id
            .as_deref()
            .filter(|sender| {
                sender
                    .get(..3)
                    .is_some_and(|prefix| prefix.eq_ignore_ascii_case("28:"))
            })
            .filter(|sender| sender.len() <= 512 && !sender.chars().any(char::is_control))
            .ok_or_else(|| {
                AppError::new(
                    "card_action_unavailable",
                    "Este cartão não foi publicado por um aplicativo compatível.",
                )
            })?
            .to_owned();
        let document = task_document
            .clone()
            .or_else(|| card_document(&message.content, request.card_index))
            .ok_or_else(invalid_card_action)?;
        if !contains_action(&document, &request.action) {
            return Err(invalid_card_action());
        }
        if request.trigger == crate::domain::card_interaction::CardInvokeTrigger::Manual {
            let action_scope = card_action_scope(&document, &request.action).unwrap_or(&document);
            validate_card_inputs(action_scope, &request)?;
        }
        let (name, value) = card_invoke_payload(&request.action, &request.inputs, request.trigger)?;
        let display_name = self
            .cached_current_user_profile()
            .await?
            .and_then(|profile| profile.display_name)
            .unwrap_or_default();
        let response = self
            .remote
            .invoke_card_action(chat_id, message_id, bot_id, name, value, display_name)
            .await?;
        let outcome = card_action_response(response)?;
        match &outcome {
            CardActionOutcome::OpenDialog(dialog) => {
                if let CardTaskContent::Card(document) = &dialog.content {
                    let mut tasks = self.card_task_documents.lock().await;
                    if tasks.len() >= 128 && !tasks.contains_key(&task_key) {
                        tasks.clear();
                    }
                    tasks.insert(task_key, document.clone());
                }
            }
            CardActionOutcome::ReplaceCard(document) if task_document.is_some() => {
                self.card_task_documents
                    .lock()
                    .await
                    .insert(task_key, document.clone());
            }
            CardActionOutcome::ReplaceCard(document) => {
                replace_card_document(&mut message.content, request.card_index, document.clone());
                self.database.apply_message_change(message.clone()).await?;
                self.message_cache.insert(message);
            }
            CardActionOutcome::Sent | CardActionOutcome::Message(_) if task_document.is_some() => {
                self.card_task_documents.lock().await.remove(&task_key);
            }
            _ => {}
        }
        Ok(outcome)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub async fn close_adaptive_card_task(
        &self,
        chat_id: String,
        message_id: String,
        card_index: usize,
    ) {
        self.card_task_documents.lock().await.remove(&task_card_key(
            &chat_id,
            &message_id,
            card_index,
        ));
    }
}

fn task_card_key(chat_id: &str, message_id: &str, card_index: usize) -> String {
    format!("{chat_id}\u{1f}{message_id}\u{1f}{card_index}")
}

fn replace_card_document(content: &mut MessageContent, index: usize, document: Value) {
    if let Some(card) = content
        .blocks
        .iter_mut()
        .filter_map(|block| match block {
            MessageBlock::Card { document, .. } => Some(document),
            _ => None,
        })
        .nth(index)
    {
        *card = Some(document.clone());
    }
    if let Some(attachment) = content
        .attachments
        .iter_mut()
        .filter(|attachment| is_teams_card_attachment(attachment))
        .nth(index)
        && let Some(object) = attachment.as_object_mut()
    {
        object.insert("content".to_owned(), document);
    }
}

fn invalid_card_action() -> AppError {
    AppError::new("invalid_card_action", "A ação deste cartão é inválida.")
}

fn card_document(
    content: &crate::domain::message_content::MessageContent,
    index: usize,
) -> Option<Value> {
    let block_document = content
        .blocks
        .iter()
        .filter_map(|block| match block {
            MessageBlock::Card { document, .. } => document.clone(),
            _ => None,
        })
        .nth(index);
    block_document.or_else(|| {
        content
            .attachments
            .iter()
            .filter(|attachment| is_teams_card_attachment(attachment))
            .filter_map(|attachment| attachment.get("content"))
            .filter_map(|value| match value {
                Value::Object(_) => Some(value.clone()),
                Value::String(json) if json.len() <= CARD_DOCUMENT_LIMIT => {
                    serde_json::from_str(json).ok()
                }
                _ => None,
            })
            .nth(index)
    })
}

fn find_card_input<'a>(document: &'a Value, input_id: &str) -> Option<&'a Value> {
    fn find<'a>(
        node: &'a Value,
        input_id: &str,
        depth: usize,
        remaining: &mut usize,
    ) -> Option<&'a Value> {
        if depth > 12
            || *remaining == 0
            || node.get("isVisible").and_then(Value::as_bool) == Some(false)
        {
            return None;
        }
        *remaining -= 1;
        match node {
            Value::Array(items) => items
                .iter()
                .find_map(|item| find(item, input_id, depth + 1, remaining)),
            Value::Object(fields) => {
                if fields.get("id").and_then(Value::as_str) == Some(input_id)
                    && fields
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.starts_with("Input."))
                {
                    return Some(node);
                }
                fields
                    .values()
                    .find_map(|value| find(value, input_id, depth + 1, remaining))
            }
            _ => None,
        }
    }

    find(document, input_id, 0, &mut 128)
}

fn contains_action(document: &Value, expected: &Value) -> bool {
    fn visit(node: &Value, expected: &Value, depth: usize, remaining: &mut usize) -> bool {
        if depth > 12 || *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        if node == expected {
            return true;
        }
        match node {
            Value::Array(values) => values
                .iter()
                .any(|value| visit(value, expected, depth + 1, remaining)),
            Value::Object(values) => values
                .values()
                .any(|value| visit(value, expected, depth + 1, remaining)),
            _ => false,
        }
    }

    visit(document, expected, 0, &mut 128)
}

fn card_action_scope<'a>(document: &'a Value, expected: &Value) -> Option<&'a Value> {
    fn contains_here(node: &Value, expected: &Value, depth: usize, remaining: &mut usize) -> bool {
        if depth > 12 || *remaining == 0 {
            return false;
        }
        *remaining -= 1;
        if node == expected {
            return true;
        }
        match node {
            Value::Array(items) => items
                .iter()
                .any(|item| contains_here(item, expected, depth + 1, remaining)),
            Value::Object(fields) => fields
                .iter()
                .filter(|(key, _)| key.as_str() != "card")
                .any(|(_, value)| contains_here(value, expected, depth + 1, remaining)),
            _ => false,
        }
    }
    fn find<'a>(
        node: &'a Value,
        expected: &Value,
        depth: usize,
        remaining: &mut usize,
    ) -> Option<&'a Value> {
        if depth > 12 || *remaining == 0 {
            return None;
        }
        *remaining -= 1;
        if node.get("body").is_some() && contains_here(node, expected, 0, &mut 128) {
            return Some(node);
        }
        match node {
            Value::Array(items) => items
                .iter()
                .find_map(|item| find(item, expected, depth + 1, remaining)),
            Value::Object(fields) => fields
                .get("card")
                .and_then(|card| find(card, expected, depth + 1, remaining))
                .or_else(|| {
                    fields
                        .iter()
                        .filter(|(key, _)| key.as_str() != "card")
                        .find_map(|(_, value)| find(value, expected, depth + 1, remaining))
                }),
            _ => None,
        }
    }

    find(document, expected, 0, &mut 128)
}

fn validate_card_inputs(document: &Value, request: &CardInvokeRequest) -> Result<(), AppError> {
    if request
        .action
        .get("associatedInputs")
        .and_then(Value::as_str)
        == Some("none")
    {
        return Ok(());
    }
    let Some(values) = request.inputs.as_object() else {
        return Err(invalid_card_action());
    };
    let mut inputs = Vec::new();
    collect_inputs(document, 0, &mut 128, &mut inputs);
    for input in inputs {
        let Some(id) = input.get("id").and_then(Value::as_str) else {
            continue;
        };
        let value = values.get(id).and_then(Value::as_str).unwrap_or_default();
        if input.get("isRequired").and_then(Value::as_bool) == Some(true) && value.trim().is_empty()
        {
            return Err(AppError::new(
                "card_input_required",
                input
                    .get("errorMessage")
                    .and_then(Value::as_str)
                    .filter(|message| !message.trim().is_empty())
                    .unwrap_or("Preencha os campos obrigatórios do cartão."),
            ));
        }
        match input
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
        {
            "Input.Text" if !value.is_empty() => {
                if input
                    .get("maxLength")
                    .and_then(Value::as_u64)
                    .is_some_and(|max| value.chars().count() as u64 > max)
                {
                    return Err(AppError::new(
                        "card_input_too_long",
                        "O texto excede o limite deste campo.",
                    ));
                }
            }
            "Input.Number" if !value.is_empty() => {
                let number = value
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or_else(|| {
                        AppError::new("card_input_invalid", "Informe um número válido.")
                    })?;
                if input
                    .get("min")
                    .and_then(Value::as_f64)
                    .is_some_and(|min| number < min)
                    || input
                        .get("max")
                        .and_then(Value::as_f64)
                        .is_some_and(|max| number > max)
                {
                    return Err(AppError::new(
                        "card_input_out_of_range",
                        "O número está fora do intervalo permitido.",
                    ));
                }
            }
            "Input.Date" if !value.is_empty() => {
                let date = chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
                    .map_err(|_| AppError::new("card_input_invalid", "Informe uma data válida."))?;
                if input
                    .get("min")
                    .and_then(Value::as_str)
                    .and_then(|min| chrono::NaiveDate::parse_from_str(min, "%Y-%m-%d").ok())
                    .is_some_and(|min| date < min)
                    || input
                        .get("max")
                        .and_then(Value::as_str)
                        .and_then(|max| chrono::NaiveDate::parse_from_str(max, "%Y-%m-%d").ok())
                        .is_some_and(|max| date > max)
                {
                    return Err(AppError::new(
                        "card_input_out_of_range",
                        "A data está fora do intervalo permitido.",
                    ));
                }
            }
            "Input.Time" if !value.is_empty() => {
                let time = chrono::NaiveTime::parse_from_str(value, "%H:%M").map_err(|_| {
                    AppError::new("card_input_invalid", "Informe um horário válido.")
                })?;
                if input
                    .get("min")
                    .and_then(Value::as_str)
                    .and_then(|min| chrono::NaiveTime::parse_from_str(min, "%H:%M").ok())
                    .is_some_and(|min| time < min)
                    || input
                        .get("max")
                        .and_then(Value::as_str)
                        .and_then(|max| chrono::NaiveTime::parse_from_str(max, "%H:%M").ok())
                        .is_some_and(|max| time > max)
                {
                    return Err(AppError::new(
                        "card_input_out_of_range",
                        "O horário está fora do intervalo permitido.",
                    ));
                }
            }
            "Input.ChoiceSet" if !value.is_empty() => {
                if input
                    .get("choices.data")
                    .and_then(|data| data.get("type"))
                    .and_then(Value::as_str)
                    == Some("Data.Query")
                {
                    continue;
                }
                let allowed = input
                    .get("choices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|choice| choice.get("value").and_then(Value::as_str))
                    .collect::<HashSet<_>>();
                let selected = if input.get("isMultiSelect").and_then(Value::as_bool) == Some(true)
                {
                    value.split(',').collect::<Vec<_>>()
                } else {
                    vec![value]
                };
                if selected.iter().any(|choice| !allowed.contains(choice)) {
                    return Err(AppError::new(
                        "card_input_invalid",
                        "A opção selecionada não pertence ao cartão.",
                    ));
                }
            }
            "Input.Toggle" if !value.is_empty() => {
                let on = input
                    .get("valueOn")
                    .and_then(Value::as_str)
                    .unwrap_or("true");
                let off = input
                    .get("valueOff")
                    .and_then(Value::as_str)
                    .unwrap_or("false");
                if value != on && value != off {
                    return Err(AppError::new(
                        "card_input_invalid",
                        "A opção selecionada não é válida.",
                    ));
                }
            }
            "Input.Rating" if !value.is_empty() => {
                let rating = value
                    .parse::<f64>()
                    .ok()
                    .filter(|rating| rating.is_finite())
                    .ok_or_else(|| {
                        AppError::new("card_input_invalid", "Informe uma avaliação válida.")
                    })?;
                let maximum = input
                    .get("maxValue")
                    .and_then(Value::as_u64)
                    .unwrap_or(5)
                    .clamp(1, 10) as f64;
                if rating < 0. || rating > maximum {
                    return Err(AppError::new(
                        "card_input_out_of_range",
                        "A avaliação está fora do intervalo permitido.",
                    ));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn collect_inputs(document: &Value, depth: usize, remaining: &mut usize, output: &mut Vec<Value>) {
    if depth > 12 || *remaining == 0 || output.len() >= CARD_INPUT_LIMIT {
        return;
    }
    if document.get("isVisible").and_then(Value::as_bool) == Some(false) {
        return;
    }
    *remaining -= 1;
    match document {
        Value::Array(items) => {
            for item in items {
                collect_inputs(item, depth + 1, remaining, output);
            }
        }
        Value::Object(fields) => {
            if fields
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.starts_with("Input."))
                && fields.get("id").and_then(Value::as_str).is_some()
            {
                output.push(document.clone());
            }
            for (key, value) in fields {
                if matches!(key.as_str(), "body" | "items" | "columns") {
                    collect_inputs(value, depth + 1, remaining, output);
                }
            }
        }
        _ => {}
    }
}

fn card_invoke_payload(
    action: &Value,
    inputs: &Value,
    trigger: crate::domain::card_interaction::CardInvokeTrigger,
) -> Result<(Option<String>, Value), AppError> {
    let action_type = action
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let values = if action.get("associatedInputs").and_then(Value::as_str) == Some("none") {
        Map::new()
    } else {
        inputs.as_object().cloned().unwrap_or_default()
    };
    match action_type {
        "Action.Submit" => {
            let data = merge_card_values(action.get("data").unwrap_or(&Value::Null), &values)?;
            let teams = data.get("msteams").cloned().unwrap_or(Value::Null);
            let settings = teams
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let is_forms_vote = data
                .get("data")
                .and_then(|data| data.get("Type"))
                .and_then(Value::as_str)
                .is_some_and(|kind| kind.starts_with("QuickPoll."));
            if is_forms_vote
                && (settings.eq_ignore_ascii_case("invoke")
                    || settings.eq_ignore_ascii_case("messageBack"))
            {
                let mut poll_value = data.as_object().cloned().unwrap_or_default();
                poll_value.remove("msteams");
                if let Some(extra) = teams.get("value").and_then(Value::as_object) {
                    for (key, value) in extra {
                        poll_value
                            .entry(key.clone())
                            .or_insert_with(|| value.clone());
                    }
                }
                return Ok((None, Value::Object(poll_value)));
            }
            if settings.eq_ignore_ascii_case("task/fetch") {
                let mut task_data = data.as_object().cloned().unwrap_or_default();
                task_data.remove("msteams");
                task_data.insert("type".to_owned(), json!("task/fetch"));
                return Ok((
                    Some("task/fetch".into()),
                    json!({"data": task_data, "context": {"theme": "dark"}}),
                ));
            }
            if settings.eq_ignore_ascii_case("task/submit")
                || data.get("type").and_then(Value::as_str) == Some("task/submit")
            {
                let mut task_data = data.as_object().cloned().unwrap_or_default();
                task_data.remove("msteams");
                task_data.insert("type".to_owned(), json!("task/submit"));
                return Ok((
                    Some("task/submit".into()),
                    json!({"data": task_data, "context": {"theme": "dark"}}),
                ));
            }
            if settings.eq_ignore_ascii_case("invoke")
                && let Some(invoke) = teams.get("value")
                && let Some(name) = invoke.get("type").and_then(Value::as_str)
                && !name.trim().is_empty()
                && name.len() <= 256
            {
                return Ok((Some(name.to_owned()), invoke.clone()));
            }
            if settings.eq_ignore_ascii_case("messageBack")
                || settings.eq_ignore_ascii_case("imBack")
            {
                if settings.eq_ignore_ascii_case("messageBack") && !values.is_empty() {
                    let mut message_back = data.as_object().cloned().unwrap_or_default();
                    message_back.remove("msteams");
                    return Ok((Some("messageback".into()), Value::Object(message_back)));
                }
                return Ok((
                    Some("messageback".into()),
                    teams.get("value").cloned().unwrap_or(data),
                ));
            }
            Ok((Some("messageback".into()), data))
        }
        "Action.Execute" => {
            let verb = action
                .get("verb")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if verb.is_empty() || verb.len() > 256 || verb.chars().any(char::is_control) {
                return Err(invalid_card_action());
            }
            let data = merge_card_values(action.get("data").unwrap_or(&Value::Null), &values)?;
            let mut action_data = Map::new();
            action_data.insert("type".into(), json!("Action.Execute"));
            if let Some(id) = action.get("id") {
                action_data.insert("id".into(), id.clone());
            }
            action_data.insert("verb".into(), json!(verb));
            action_data.insert("data".into(), data);
            let trigger = match trigger {
                crate::domain::card_interaction::CardInvokeTrigger::Manual => "manual",
                crate::domain::card_interaction::CardInvokeTrigger::Automatic => "automatic",
            };
            Ok((
                Some("adaptiveCard/action".into()),
                json!({"action": action_data, "trigger": trigger}),
            ))
        }
        _ => Err(AppError::new(
            "unsupported_card_action",
            "Esta ação de cartão ainda não pode ser executada.",
        )),
    }
}

fn merge_card_values(data: &Value, values: &Map<String, Value>) -> Result<Value, AppError> {
    let mut merged = data.as_object().cloned().unwrap_or_default();
    for (key, value) in values {
        if key.len() > 128 || key.chars().any(char::is_control) {
            return Err(invalid_card_action());
        }
        merged.insert(key.clone(), value.clone());
    }
    Ok(Value::Object(merged))
}

fn card_action_response(response: Value) -> Result<CardActionOutcome, AppError> {
    let status = response
        .get("statusCode")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    if status >= 400 {
        let message = response
            .get("value")
            .and_then(|value| value.as_str().or_else(|| value.get("text")?.as_str()))
            .filter(|text| !text.trim().is_empty())
            .map(|text| text.chars().take(512).collect::<String>())
            .unwrap_or_else(|| "O aplicativo recusou esta ação.".into());
        return Err(AppError::new("card_action_rejected", message));
    }
    if let Some(task) = response.get("task") {
        let value = task.get("value").unwrap_or(&Value::Null);
        return match task.get("type").and_then(Value::as_str) {
            Some("message") => Ok(CardActionOutcome::Message(card_response_text(value))),
            Some("continue") => {
                let content = if let Some(card) = value.get("card") {
                    let card = match card.get("content") {
                        Some(content @ Value::Object(_)) => content.clone(),
                        Some(Value::String(content)) if content.len() <= CARD_DOCUMENT_LIMIT => {
                            serde_json::from_str::<Value>(content).unwrap_or_else(|_| card.clone())
                        }
                        _ => card.clone(),
                    };
                    if !card.is_object()
                        || serde_json::to_vec(&card)
                            .map_or(true, |bytes| bytes.len() > CARD_DOCUMENT_LIMIT)
                    {
                        return Err(invalid_card_action());
                    }
                    CardTaskContent::Card(card)
                } else if let Some(url) = value.get("url").and_then(Value::as_str) {
                    if !safe_task_url(url) {
                        return Err(AppError::new(
                            "card_task_url_invalid",
                            "O aplicativo retornou um endereço de diálogo inválido.",
                        ));
                    }
                    let fallback_url = value
                        .get("fallbackUrl")
                        .and_then(Value::as_str)
                        .filter(|url| safe_task_url(url))
                        .map(str::to_owned);
                    CardTaskContent::Url {
                        url: url.to_owned(),
                        fallback_url,
                    }
                } else {
                    return Ok(CardActionOutcome::Sent);
                };
                Ok(CardActionOutcome::OpenDialog(CardTaskDialog {
                    title: value
                        .get("title")
                        .and_then(Value::as_str)
                        .map(|title| title.chars().take(256).collect()),
                    width: task_dimension(value.get("width")),
                    height: task_dimension(value.get("height")),
                    content,
                }))
            }
            _ => Ok(CardActionOutcome::Sent),
        };
    }
    match response.get("type").and_then(Value::as_str) {
        Some("application/vnd.microsoft.card.adaptive") => response
            .get("value")
            .cloned()
            .map(CardActionOutcome::ReplaceCard)
            .ok_or_else(invalid_card_action),
        Some("application/vnd.microsoft.activity.message") => Ok(CardActionOutcome::Message(
            card_response_text(response.get("value").unwrap_or(&Value::Null)),
        )),
        _ => Ok(CardActionOutcome::Sent),
    }
}

fn card_response_text(value: &Value) -> String {
    value
        .as_str()
        .or_else(|| value.get("text").and_then(Value::as_str))
        .unwrap_or_default()
        .chars()
        .take(4096)
        .collect()
}

fn task_dimension(value: Option<&Value>) -> Option<u32> {
    value
        .and_then(Value::as_u64)
        .and_then(|value| u32::try_from(value).ok())
        .filter(|value| *value > 0 && *value <= 1600)
}

fn safe_task_url(value: &str) -> bool {
    let Ok(url) = url::Url::parse(value) else {
        return false;
    };
    url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
}
