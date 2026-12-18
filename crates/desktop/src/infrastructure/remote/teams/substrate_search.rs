use super::*;
use crate::startup_trace::TraceHttpRequest as _;
use serde_json::{Value, json};
use url::Url;

const SUBSTRATE_ROOT: &str = "https://substrate.office.com";
const SUBSTRATE_RESOURCE: &str = "https://substrate.office.com";
const SUBSTRATE_SCOPE: &str = "SubstrateSearch-Internal.ReadWrite";
const POWERBAR_SCENARIO: &str = "powerbar";
const POWERBAR_CLIENT_VERSION: &str = "T2.1";
const POWERBAR_FLIGHTS: &str = "IncludeHistoryInBMDynamic,PeopleKeywordAsTextSuggestion,TDPeopleSynthetic,EnableKql,EnableSelfSuggestion";
const POWERBAR_SET_FLIGHTS: &str = "EnableMessageImageSearch,EnableTeamsChannelDomainPowerbar";

impl StartupData {
    pub(super) async fn commander_suggestions(
        &self,
        query: String,
        session_id: String,
    ) -> Result<crate::domain::search::CommanderSuggestions, AppError> {
        let query = query.trim();
        let session_id = uuid::Uuid::parse_str(&session_id)
            .map_err(|_| {
                AppError::new("search_session_invalid", "A sessão de pesquisa é inválida.")
            })?
            .to_string();
        let logical_id = uuid::Uuid::new_v4().to_string();
        let token = self
            .auth
            .access_token(SUBSTRATE_RESOURCE, SUBSTRATE_SCOPE)
            .await
            .map_err(super::catalog_mapping::auth_app_error)?;
        let identity =
            substrate_identity(&token, self.auth.cached_account_id().await.ok().flatten())?;
        let url = suggestions_url(query, &session_id, &logical_id)?;

        let response = loop {
            let request = if query.is_empty() {
                self.http.get(url.clone())
            } else {
                self.http.post(url.clone()).json(&suggestion_request_body(
                    query,
                    &session_id,
                    &logical_id,
                ))
            }
            .bearer_auth(&token)
            .header("Accept", "application/json")
            .header("x-client-version", POWERBAR_CLIENT_VERSION)
            .header("X-ClientType", "MicrosoftTeams")
            .header("X-ClientScenario", "TeamsSearch")
            .header("client-request-id", uuid::Uuid::new_v4().to_string())
            .header("client-session-id", &session_id)
            .header(
                "x-anchormailbox",
                format!("Oid:{}@{}", identity.user_id, identity.tenant_id),
            )
            .header(
                "x-routingparameter-sessionkey",
                format!("OID:{}@{}", identity.user_id, identity.tenant_id),
            )
            .header("x-client-flights", POWERBAR_FLIGHTS);
            let response = request.send_traced().await.map_err(|_| {
                AppError::new(
                    "connection_lost",
                    "Não foi possível conectar à pesquisa do Teams.",
                )
            })?;
            if let Some(next_token) = self
                .auth
                .retry_token_for_http_challenge(
                    response.status(),
                    response.headers(),
                    SUBSTRATE_RESOURCE,
                    SUBSTRATE_SCOPE,
                )
                .await
                .map_err(super::catalog_mapping::auth_app_error)?
            {
                // Keep the refreshed credential local to this one retry. The
                // token is never logged or persisted by the search adapter.
                break self
                    .send_substrate_suggestions_retry(
                        query,
                        &session_id,
                        &logical_id,
                        &identity,
                        &next_token,
                    )
                    .await?;
            }
            break response;
        };

        let status = response.status();
        let body = response.json::<Value>().await.unwrap_or(Value::Null);
        if !status.is_success() {
            self.auth.note_unrecovered_auth_status(status);
            return Err(AppError::new(
                if status == reqwest::StatusCode::UNAUTHORIZED {
                    "auth_required"
                } else if status == reqwest::StatusCode::FORBIDDEN {
                    "substrate_search_forbidden"
                } else {
                    "substrate_search_failed"
                },
                format!("A pesquisa do Teams respondeu HTTP {}.", status.as_u16()),
            ));
        }
        Ok(parse_powerbar_suggestions(&body))
    }

    async fn send_substrate_suggestions_retry(
        &self,
        query: &str,
        session_id: &str,
        logical_id: &str,
        identity: &SubstrateIdentity,
        token: &str,
    ) -> Result<reqwest::Response, AppError> {
        let url = suggestions_url(query, session_id, logical_id)?;
        let request = if query.is_empty() {
            self.http.get(url)
        } else {
            self.http
                .post(url)
                .json(&suggestion_request_body(query, session_id, logical_id))
        }
        .bearer_auth(token)
        .header("Accept", "application/json")
        .header("x-client-version", POWERBAR_CLIENT_VERSION)
        .header("X-ClientType", "MicrosoftTeams")
        .header("X-ClientScenario", "TeamsSearch")
        .header("client-request-id", uuid::Uuid::new_v4().to_string())
        .header("client-session-id", session_id)
        .header(
            "x-anchormailbox",
            format!("Oid:{}@{}", identity.user_id, identity.tenant_id),
        )
        .header(
            "x-routingparameter-sessionkey",
            format!("OID:{}@{}", identity.user_id, identity.tenant_id),
        )
        .header("x-client-flights", POWERBAR_FLIGHTS);
        request.send_traced().await.map_err(|_| {
            AppError::new(
                "connection_lost",
                "Não foi possível conectar à pesquisa do Teams.",
            )
        })
    }
}

struct SubstrateIdentity {
    user_id: String,
    tenant_id: String,
}

fn substrate_identity(
    token: &str,
    cached_user_id: Option<String>,
) -> Result<SubstrateIdentity, AppError> {
    let claims = token
        .split('.')
        .nth(1)
        .and_then(|payload| {
            base64::engine::general_purpose::URL_SAFE_NO_PAD
                .decode(payload)
                .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(payload))
                .ok()
        })
        .and_then(|payload| serde_json::from_slice::<Value>(&payload).ok())
        .unwrap_or(Value::Null);
    let user_id = cached_user_id
        .filter(|value| valid_header_identity(value))
        .or_else(|| claims.get("oid").and_then(Value::as_str).map(str::to_owned))
        .filter(|value| valid_header_identity(value))
        .ok_or_else(|| {
            AppError::new(
                "search_identity_missing",
                "Não foi possível identificar a conta para pesquisar no Teams.",
            )
        })?;
    let tenant_id = claims
        .get("tid")
        .and_then(Value::as_str)
        .filter(|value| valid_header_identity(value))
        .map(str::to_owned)
        .ok_or_else(|| {
            AppError::new(
                "search_tenant_missing",
                "Não foi possível identificar a organização da conta.",
            )
        })?;
    Ok(SubstrateIdentity { user_id, tenant_id })
}

fn valid_header_identity(value: &str) -> bool {
    !value.trim().is_empty()
        && value.len() <= 256
        && !value
            .chars()
            .any(|character| character.is_control() || character == '@')
}

fn suggestions_url(query: &str, session_id: &str, logical_id: &str) -> Result<Url, AppError> {
    let mut url =
        Url::parse(&format!("{SUBSTRATE_ROOT}/search/api/v1/suggestions")).map_err(|_| {
            AppError::new(
                "substrate_search_url",
                "O endereço da pesquisa do Teams é inválido.",
            )
        })?;
    let mut params = url.query_pairs_mut();
    params.append_pair("scenario", POWERBAR_SCENARIO);
    if query.is_empty() {
        params.append_pair("query", "");
        params.append_pair("cvid", session_id);
        params.append_pair("logicalId", logical_id);
    } else {
        params.append_pair("setflight", POWERBAR_SET_FLIGHTS);
    }
    drop(params);
    Ok(url)
}

fn suggestion_request_body(query: &str, session_id: &str, logical_id: &str) -> Value {
    const PEOPLE_FIELDS: [&str; 15] = [
        "Id",
        "MRI",
        "DisplayName",
        "EmailAddresses",
        "PeopleType",
        "PeopleSubtype",
        "Phones",
        "UserPrincipalName",
        "GivenName",
        "Surname",
        "CompanyName",
        "JobTitle",
        "ImAddress",
        "ExternalDirectoryObjectId",
        "Department",
    ];
    let query_value = json!({
        "QueryString": query,
        "DisplayQueryString": query,
        "NormalizedQueryString": query,
    });
    let entity = |entity_type: &str, size: usize| json!({"EntityType": entity_type, "Size": size, "Query": query_value});
    let mut people = entity("People", 5);
    people["Fields"] = json!(PEOPLE_FIELDS);
    people["Filter"] = people_filter();
    people["Provenances"] = json!(["Mailbox", "Directory"]);
    people["From"] = json!(0);
    let mut channel = entity("Channel", 4);
    channel["Filter"] = json!({"Or": [
        {"Term": {"ChannelType": "Standard"}},
        {"Term": {"ChannelType": "Shared"}},
    ]});
    json!({
        "EntityRequests": [
            people,
            entity("File", 3),
            entity("Chat", 5),
            entity("Team", 3),
            channel,
            entity("Text", 2),
            entity("Message", 11),
            entity("Event", 3),
        ],
        "Scenario": {
            "Name": POWERBAR_SCENARIO,
            "Dimensions": [{"DimensionName": "QueryType", "DimensionValue": "PeopleCentricSearch"}],
        },
        "Cvid": session_id,
        "LogicalId": logical_id,
        "AppName": "Microsoft Teams",
        "dataSource": "personScoped",
    })
}

fn people_filter() -> Value {
    let any_term = |field: &str, values: &[&str]| json!({"Or": values.iter().map(|value| json!({"Term": {field: value}})).collect::<Vec<_>>()});
    json!({"And": [
        any_term("PeopleType", &["Person", "Other"]),
        any_term("PeopleSubtype", &[
            "OrganizationUser",
            "MTOUser",
            "PersonalContact",
            "Guest",
            "ImplicitContact",
            "ChatImplicitContact",
            "OrganizationContact",
            "Unknown",
        ]),
        any_term("Flags", &["NonHidden"]),
    ]})
}

fn value_string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn value_string_any(value: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|key| value_string(value, key))
        .find(|text| !text.is_empty())
        .unwrap_or_default()
}

fn chat_member_summary(value: &Value) -> String {
    let members = value
        .get("MatchingMembers")
        .or_else(|| value.get("ChatMembers"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|member| {
            let name = value_string(member, "DisplayName");
            (!name.is_empty()).then_some(name)
        })
        .take(4)
        .collect::<Vec<_>>();
    if members.is_empty() {
        return String::new();
    }
    let total = value
        .get("TotalChatMembersCount")
        .and_then(Value::as_u64)
        .unwrap_or(members.len() as u64);
    let visible = members.len() as u64;
    let mut summary = members.join(", ");
    if total > visible {
        summary.push_str(&format!(", +{}", total - visible));
    }
    summary
}

fn parse_powerbar_suggestions(body: &Value) -> crate::domain::search::CommanderSuggestions {
    use crate::domain::search::{
        CommanderPersonSuggestion as Person, CommanderSuggestion as Suggestion,
        CommanderSuggestionKind as Kind, CommanderSuggestions,
    };

    let mut result = CommanderSuggestions::default();
    for group in body
        .get("Groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let group_type = value_string(group, "Type");
        for item in group
            .get("Suggestions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let reference_id = value_string(item, "ReferenceId");
            match group_type.as_str() {
                "People" => {
                    let mri = value_string(item, "MRI");
                    let user_id =
                        value_string(item, "ExternalDirectoryObjectId").or_else_empty(|| {
                            mri.strip_prefix("8:orgid:").unwrap_or_default().to_owned()
                        });
                    let address = item
                        .get("EmailAddresses")
                        .and_then(Value::as_array)
                        .and_then(|values| values.iter().find_map(Value::as_str))
                        .map(str::to_owned)
                        .unwrap_or_default()
                        .or_else_empty(|| {
                            value_string_any(item, &["UserPrincipalName", "ImAddress"])
                        });
                    let display_name = value_string(item, "DisplayName");
                    if !display_name.is_empty() {
                        result.people.push(Person {
                            reference_id,
                            user_id,
                            address,
                            display_name,
                            subtitle: value_string_any(item, &["JobTitle", "Department"]),
                        });
                    }
                }
                "Chat" => {
                    let chat_id = value_string(item, "ThreadId");
                    let title = value_string(item, "Name");
                    let members = chat_member_summary(item);
                    let title = if title.is_empty() {
                        members.clone()
                    } else {
                        title
                    };
                    if !chat_id.is_empty() && !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Chat,
                            reference_id,
                            id: chat_id.clone(),
                            title,
                            subtitle: members,
                            trailing: value_string(item, "LastMessageTime"),
                            chat_id,
                            ..Default::default()
                        });
                    }
                }
                "File" => {
                    let title = value_string_any(item, &["FileName", "Filename", "Title"]);
                    if !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::File,
                            reference_id,
                            id: value_string(item, "Id"),
                            title,
                            subtitle: value_string(item, "Author"),
                            trailing: value_string_any(item, &["DateModified", "LastModifiedTime"]),
                            url: value_string_any(item, &["AccessUrl", "Path"]),
                            ..Default::default()
                        });
                    }
                }
                "Message" => {
                    let chat_id = value_string(item, "ClientThreadId");
                    let message_id = value_string(item, "InternetMessageId");
                    let title = item
                        .pointer("/From/EmailAddress/Name")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            item.pointer("/Sender/EmailAddress/Name")
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("Mensagem")
                        .to_owned();
                    let subtitle = value_string(item, "Preview");
                    if !chat_id.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Message,
                            reference_id,
                            id: message_id.clone(),
                            title,
                            subtitle,
                            trailing: value_string(item, "DateTimeSent"),
                            chat_id,
                            message_id,
                            ..Default::default()
                        });
                    }
                }
                "Channel" => {
                    let title = value_string(item, "Name");
                    let id = value_string(item, "ThreadId");
                    if !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Channel,
                            reference_id,
                            id,
                            title,
                            subtitle: value_string(item, "TeamName"),
                            ..Default::default()
                        });
                    }
                }
                "Team" => {
                    let title = value_string(item, "Name");
                    if !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Team,
                            reference_id,
                            id: value_string_any(item, &["GroupId", "ThreadId"]),
                            title,
                            ..Default::default()
                        });
                    }
                }
                "Event" => {
                    let title = value_string(item, "Subject");
                    if !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Event,
                            reference_id,
                            id: value_string(item, "Id"),
                            title,
                            subtitle: value_string(item, "OrganizerName"),
                            trailing: value_string(item, "Start"),
                            url: value_string_any(item, &["WebLink", "SkypeTeamsMeetingUrl"]),
                            ..Default::default()
                        });
                    }
                }
                "Text" => {
                    let title = value_string(item, "Text");
                    if !title.is_empty() {
                        result.suggestions.push(Suggestion {
                            kind: Kind::Text,
                            reference_id,
                            id: value_string(item, "QueryText"),
                            title,
                            subtitle: value_string(item, "TextSuggestionType"),
                            ..Default::default()
                        });
                    }
                }
                _ => {}
            }
        }
    }
    result
}

trait EmptyFallback {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String;
}

impl EmptyFallback for String {
    fn or_else_empty(self, fallback: impl FnOnce() -> String) -> String {
        if self.is_empty() { fallback() } else { self }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_query_uses_powerbar_get_shape_and_session_ids() {
        let url = suggestions_url("", "session-id", "logical-id").unwrap();
        assert_eq!(url.path(), "/search/api/v1/suggestions");
        let query = url.query_pairs().collect::<Vec<_>>();
        assert_eq!(query[0], ("scenario".into(), "powerbar".into()));
        assert_eq!(query[1], ("query".into(), "".into()));
        assert_eq!(query[2], ("cvid".into(), "session-id".into()));
        assert_eq!(query[3], ("logicalId".into(), "logical-id".into()));
    }

    #[test]
    fn typed_query_requests_match_teams_powerbar_domains_and_people_filter() {
        let url = suggestions_url("rafael", "session", "logical").unwrap();
        assert!(url.query().unwrap().contains("EnableMessageImageSearch"));
        let body = suggestion_request_body("rafael", "session", "logical");
        let types = body["EntityRequests"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|item| item["EntityType"].as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            types,
            [
                "People", "File", "Chat", "Team", "Channel", "Text", "Message", "Event"
            ]
        );
        assert_eq!(body["EntityRequests"][0]["Size"], 5);
        assert_eq!(body["Cvid"], "session");
        assert_eq!(
            body["Scenario"]["Dimensions"][0]["DimensionValue"],
            "PeopleCentricSearch"
        );
    }

    #[test]
    fn parser_keeps_people_separate_and_preserves_mixed_suggestion_types() {
        let parsed = parse_powerbar_suggestions(&json!({
            "Groups": [
                {"Type": "People", "Suggestions": [{
                    "ReferenceId": "person-ref",
                    "ExternalDirectoryObjectId": "user-id",
                    "DisplayName": "Rafael Ozelin",
                    "JobTitle": "Engenheiro"
                }]},
                {"Type": "Chat", "Suggestions": [{
                    "ReferenceId": "chat-ref",
                    "ThreadId": "chat-id",
                    "Name": "Engenharia / Dados / Infra",
                    "ChatMembers": [{"DisplayName": "Erick"}, {"DisplayName": "Jonathan"}],
                    "TotalChatMembersCount": 6
                }]},
                {"Type": "File", "Suggestions": [{
                    "ReferenceId": "file-ref",
                    "FileName": "Plano.pdf",
                    "AccessUrl": "https://example.test/Plano.pdf",
                    "Author": "Marcio"
                }]}
            ]
        }));
        assert_eq!(parsed.people.len(), 1);
        assert_eq!(parsed.people[0].user_id, "user-id");
        assert_eq!(parsed.people[0].display_name, "Rafael Ozelin");
        assert_eq!(parsed.suggestions.len(), 2);
        assert_eq!(
            parsed.suggestions[0].kind,
            crate::domain::search::CommanderSuggestionKind::Chat
        );
        assert_eq!(parsed.suggestions[0].subtitle, "Erick, Jonathan, +4");
        assert_eq!(
            parsed.suggestions[1].kind,
            crate::domain::search::CommanderSuggestionKind::File
        );
        assert_eq!(parsed.suggestions[1].url, "https://example.test/Plano.pdf");
    }

    #[test]
    fn identity_uses_oid_and_tenant_from_the_scoped_token() {
        let claims = json!({"oid":"user-id","tid":"tenant-id"});
        let encoded = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&claims).unwrap());
        let identity = substrate_identity(&format!("header.{encoded}.signature"), None).unwrap();
        assert_eq!(identity.user_id, "user-id");
        assert_eq!(identity.tenant_id, "tenant-id");
    }
}
