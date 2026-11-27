use std::collections::HashMap;

use serde_json::Value;
use session::{ApiResponse, Request, Scope, Session};

use super::{GraphClient, graph_url};
use crate::{
    domain::message::{ChatMember, ConversationParticipant, same_user},
    errors::AppError,
    infrastructure::security::auth_service::map_graph_session_error,
};

pub(super) fn direct_chat_ids(id: &str) -> Option<(&str, &str)> {
    let pair = id.strip_prefix("19:")?.strip_suffix("@unq.gbl.spaces")?;
    let (first, second) = pair.split_once('_')?;
    (!first.is_empty() && !second.is_empty()).then_some((first, second))
}

pub(super) fn direct_chat_peer<'a>(id: &'a str, me: &str) -> Option<&'a str> {
    let (first, second) = direct_chat_ids(id)?;
    if same_user(first, me) {
        Some(second)
    } else if same_user(second, me) {
        Some(first)
    } else {
        None
    }
}

// The conversation list is scoped to ME. A single pair is ambiguous, so only
// use a unique intersection (or a self-chat) and only for display.
pub(super) fn display_user_from_chats<'a>(ids: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut pairs = ids
        .filter_map(direct_chat_ids)
        .filter(|(a, b)| uuid::Uuid::parse_str(a).is_ok() && uuid::Uuid::parse_str(b).is_ok());
    let (first, second) = pairs.next()?;
    let mut candidates = vec![first];
    if !same_user(first, second) {
        candidates.push(second);
    }
    for (a, b) in pairs {
        candidates.retain(|id| same_user(id, a) || same_user(id, b));
    }
    if candidates.len() == 1 {
        return Some(candidates[0].to_ascii_lowercase());
    }
    None
}

pub(super) fn thread_member(member: &Value) -> Option<ChatMember> {
    let mri = member["id"].as_str()?;
    let user_id = mri.strip_prefix("8:orgid:")?;
    Some(ChatMember {
        id: Some(mri.to_owned()),
        user_id: Some(user_id.to_ascii_lowercase()),
        display_name: None,
        email: None,
        roles: member["role"]
            .as_str()
            .filter(|role| role.eq_ignore_ascii_case("admin"))
            .map(|_| vec!["owner".to_owned()])
            .unwrap_or_default(),
    })
}

pub(super) fn avatar_members(
    members: impl IntoIterator<Item = ConversationParticipant>,
    me: &str,
    direct: bool,
) -> Vec<ConversationParticipant> {
    // Do not construct a photo grid from an unfiltered roster. If we cannot
    // identify the signed-in account, showing no photos is safer than showing
    // that account as one of the other participants.
    if me.trim().is_empty() {
        return Vec::new();
    }
    let mut unique_members: Vec<_> = Vec::new();
    for member in members {
        if same_user(&member.user_id, me)
            || unique_members
                .iter()
                .any(|existing: &ConversationParticipant| {
                    same_user(&existing.user_id, &member.user_id)
                })
        {
            continue;
        }
        unique_members.push(member);
    }
    unique_members.truncate(if direct { 1 } else { 4 });
    unique_members
}

const PHOTO_SCOPE: &str = "User.ReadBasic.All";
const PHOTO_BATCH_SIZE: usize = 16;
const MAX_PROFILE_PHOTO_BASE64_BYTES: usize = 1_400_000;
const TEAM_PHOTO_SCOPE: &str = "Team.ReadBasic.All";

impl GraphClient {
    pub async fn custom_chat_avatar_photo(
        &self,
        reference: &str,
    ) -> Result<Option<String>, AppError> {
        self.chat_service.custom_avatar_photo(reference).await
    }

    /// Read the signed-in user's own profile photo with the same delegated
    /// User.Read permission used for `/me`. This avoids requiring the broader
    /// directory photo permission used for other participants.
    pub async fn current_user_photo(&self) -> Result<Option<String>, AppError> {
        let session = self.auth.session().await?;
        let url = graph_url(&["me", "photo", "$value"])?;
        let response = session
            .send(
                Request::binary_get(url.clone()),
                &Scope::graph("User.Read".to_owned()),
            )
            .await
            .map_err(|error| map_graph_session_error(error, "User.Read"))?;
        if response.status == 404 {
            return Ok(None);
        }
        if !(200..300).contains(&response.status) {
            return Err(map_graph_session_error(
                session::Error::api(response.status, &url, response.body),
                "User.Read",
            ));
        }
        Ok(photo_source(response))
    }

    pub async fn chat_avatar_photos(
        &self,
        mut user_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        if user_ids.len() > PHOTO_BATCH_SIZE
            || user_ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err())
        {
            return Err(AppError::new(
                "avatar_users",
                "Os participantes informados são inválidos.",
            ));
        }
        user_ids.sort_unstable();
        user_ids.dedup();
        if user_ids.is_empty() {
            return Ok(HashMap::new());
        }
        let session = self.auth.session().await?;
        let mut photos = HashMap::new();
        let mut missing = Vec::new();
        let responses = photo_batch(&session, &user_ids, false).await?;
        for (id, response) in user_ids.into_iter().zip(responses) {
            if response.status == 404 {
                missing.push(id);
            } else if let Some(photo) = photo_source(response) {
                photos.insert(id, Some(photo));
            }
        }
        if !missing.is_empty() {
            let responses = photo_batch(&session, &missing, true).await?;
            for (id, response) in missing.into_iter().zip(responses) {
                match response.status {
                    404 => {
                        photos.insert(id, None);
                    }
                    200..=299 => {
                        photos.insert(id, photo_source(response));
                    }
                    _ => {}
                }
            }
        }
        Ok(photos)
    }

    pub async fn team_avatar_photos(
        &self,
        mut team_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        if team_ids.len() > PHOTO_BATCH_SIZE
            || team_ids.iter().any(|id| uuid::Uuid::parse_str(id).is_err())
        {
            return Err(AppError::new(
                "avatar_teams",
                "As equipes informadas para carregar fotos são inválidas.",
            ));
        }
        team_ids.sort_unstable();
        team_ids.dedup();
        if team_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let session = self.auth.session().await?;
        let requests = team_ids
            .iter()
            .map(|id| graph_url(&["teams", id, "photo", "$value"]).map(Request::binary_get))
            .collect::<Result<Vec<_>, _>>()?;
        let responses = session
            .batch(
                &requests,
                &session::Scope::graph(TEAM_PHOTO_SCOPE.to_string()),
            )
            .await
            .map_err(|error| map_graph_session_error(error, TEAM_PHOTO_SCOPE))?;

        Ok(team_ids
            .into_iter()
            .zip(responses)
            .map(|(id, response)| {
                let photo = if response.status == 404 {
                    None
                } else {
                    photo_source(response)
                };
                (id, photo)
            })
            .collect())
    }
}

async fn photo_batch(
    session: &Session,
    user_ids: &[String],
    original: bool,
) -> Result<Vec<ApiResponse>, AppError> {
    let requests = user_ids
        .iter()
        .map(|id| {
            let rendition = ["users", id.as_str(), "photos", "96x96", "$value"];
            let original_path = ["users", id.as_str(), "photo", "$value"];
            graph_url(if original { &original_path } else { &rendition }).map(Request::binary_get)
        })
        .collect::<Result<Vec<_>, _>>()?;
    session
        .batch(&requests, &Scope::graph(PHOTO_SCOPE))
        .await
        .map_err(|error| map_graph_session_error(error, PHOTO_SCOPE))
}

fn photo_source(response: ApiResponse) -> Option<String> {
    if !(200..300).contains(&response.status) {
        return None;
    }
    let mime = match response.body["contentType"]
        .as_str()?
        .split(';')
        .next()?
        .trim()
    {
        "image/jpeg" | "image/jpg" => "image/jpeg",
        "image/png" => "image/png",
        "image/webp" => "image/webp",
        "image/gif" => "image/gif",
        _ => return None,
    };
    let data = response.body["base64"].as_str()?;
    if data.is_empty() || data.len() > MAX_PROFILE_PHOTO_BASE64_BYTES {
        return None;
    }
    Some(format!("data:{mime};base64,{data}"))
}
