use super::*;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ChannelFileMutation {
    team_id: String,
    channel_id: String,
    drive_id: String,
    parent_folder_id: String,
    item_id: String,
    name: String,
    path: String,
    level: String,
    include_replies: bool,
}

impl Default for ChannelFileMutation {
    fn default() -> Self {
        Self {
            team_id: String::new(),
            channel_id: String::new(),
            drive_id: String::new(),
            parent_folder_id: String::new(),
            item_id: String::new(),
            name: String::new(),
            path: String::new(),
            level: "feed".to_owned(),
            include_replies: false,
        }
    }
}

fn set_channel_files_result(
    mut object: Pin<&mut backend_model::AppBackend>,
    request_id: &str,
    page: Result<crate::domain::teams::ChannelFilesPage, crate::errors::AppError>,
) {
    if object.channel_files_request_id() != request_id {
        return;
    }
    match page {
        Ok(page) => {
            let payload = serialize_or_empty(&page);
            object.as_mut().set_channel_files_json(payload);
            object.as_mut().set_channel_files_issue(String::new());
        }
        Err(error) => object.as_mut().set_channel_files_issue(error.message),
    }
    object.as_mut().set_channel_files_busy(false);
}

pub(super) fn load_channel_files(
    mut this: Pin<&mut backend_model::AppBackend>,
    team_id: String,
    channel_id: String,
    folder_id: Option<String>,
    request_id: String,
) {
    this.as_mut()
        .set_channel_files_request_id(request_id.clone());
    this.as_mut().set_channel_files_busy(true);
    this.as_mut().set_channel_files_issue(String::new());

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_files_busy(false);
        this.as_mut().set_channel_files_issue(String::from(
            "O serviço de arquivos do canal ainda não está disponível.",
        ));
        return;
    };

    runtime.spawn(async move {
        let data = StartupData::with_caches(auth, cache, authz_cache);
        let page = data
            .channel_files_page(&team_id, &channel_id, folder_id.as_deref())
            .await;
        let _ = ui_dispatcher.queue(move |object| {
            set_channel_files_result(object, &request_id, page);
        });
    });
}

pub(super) fn mutate_channel_files(
    mut this: Pin<&mut backend_model::AppBackend>,
    action: String,
    payload_json: String,
    request_id: String,
) {
    this.as_mut()
        .set_channel_files_request_id(request_id.clone());
    this.as_mut().set_channel_files_busy(true);
    this.as_mut().set_channel_files_issue(String::new());
    let payload = serde_json::from_str::<ChannelFileMutation>(&payload_json).unwrap_or_default();

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_files_busy(false);
        this.as_mut().set_channel_files_issue(String::from(
            "O serviço de arquivos do canal ainda não está disponível.",
        ));
        return;
    };

    runtime.spawn(async move {
        let data = StartupData::with_caches(auth, cache, authz_cache);
        let mutation = match action.as_str() {
            "createFolder" => data
                .create_channel_file_folder(
                    &payload.drive_id,
                    &payload.parent_folder_id,
                    &payload.name,
                )
                .await
                .map(|_| ()),
            "rename" => {
                data.rename_channel_file(&payload.drive_id, &payload.item_id, &payload.name)
                    .await
            }
            "delete" => {
                data.delete_channel_file(&payload.drive_id, &payload.item_id)
                    .await
            }
            "upload" => data
                .upload_channel_file(
                    &payload.drive_id,
                    &payload.parent_folder_id,
                    std::path::PathBuf::from(&payload.path),
                )
                .await
                .map(|_| ()),
            "notifications" => {
                data.set_channel_notifications(
                    &payload.channel_id,
                    crate::domain::teams::ChannelNotifications {
                        level: payload.level.clone(),
                        include_replies: payload.include_replies,
                    },
                )
                .await
            }
            _ => Err(crate::errors::AppError::new(
                "channel_files_action",
                "Ação de arquivos do canal desconhecida.",
            )),
        };
        let page = match mutation {
            Ok(()) => {
                data.channel_files_page(
                    &payload.team_id,
                    &payload.channel_id,
                    Some(&payload.parent_folder_id),
                )
                .await
            }
            Err(error) => Err(error),
        };
        let _ = ui_dispatcher.queue(move |object| {
            set_channel_files_result(object, &request_id, page);
        });
    });
}

fn serialize_or_empty<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "[]".into())
}

fn set_channel_tabs_result(
    mut object: Pin<&mut backend_model::AppBackend>,
    request_id: &str,
    result: Result<Vec<crate::domain::teams::TeamChannelTab>, crate::errors::AppError>,
) {
    if object.channel_tabs_request_id() != request_id {
        return;
    }
    match result {
        Ok(tabs) => {
            object
                .as_mut()
                .set_channel_tabs_json(serialize_or_empty(&tabs));
            object.as_mut().set_channel_tabs_issue(String::new());
        }
        Err(error) => {
            object.as_mut().set_channel_tabs_json("[]".to_owned());
            object.as_mut().set_channel_tabs_issue(error.message);
        }
    }
    object.as_mut().set_channel_tabs_busy(false);
}

pub(super) fn load_channel_tabs(
    mut this: Pin<&mut backend_model::AppBackend>,
    team_id: String,
    channel_id: String,
    request_id: String,
) {
    this.as_mut()
        .set_channel_tabs_request_id(request_id.clone());
    this.as_mut().set_channel_tabs_team_id(team_id.clone());
    this.as_mut()
        .set_channel_tabs_channel_id(channel_id.clone());
    this.as_mut().set_channel_tabs_json("[]".to_owned());
    this.as_mut().set_channel_tabs_issue(String::new());
    this.as_mut().set_channel_tabs_busy(true);

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_tabs_busy(false);
        this.as_mut().set_channel_tabs_issue(String::from(
            "O serviço de guias do canal ainda não está disponível.",
        ));
        return;
    };

    runtime.spawn(async move {
        let startup_data = StartupData::with_caches(auth, cache, authz_cache);
        let result = startup_data.load_channel_tabs(&team_id, &channel_id).await;
        let _ = ui_dispatcher.queue(move |object| {
            set_channel_tabs_result(object, &request_id, result);
        });
    });
}

fn channel_action_result(request_id: &str, success: bool, issue: &str) -> String {
    serde_json::json!({
        "requestId": request_id,
        "success": success,
        "issue": issue,
    })
    .to_string()
}

pub(super) fn load_team_catalog(mut this: Pin<&mut backend_model::AppBackend>) {
    this.as_mut().set_team_catalog_busy(true);
    this.as_mut().set_team_catalog_issue(String::new());

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let database_slot = this.rust().database.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_team_catalog_busy(false);
        this.as_mut().set_team_catalog_issue(String::from(
            "O serviço de equipes ainda não está disponível.",
        ));
        return;
    };

    runtime.spawn(async move {
        let database = database_slot.lock().await.clone();
        if let Some(database) = database.as_ref() {
            match database.cached_team_channel_groups().await {
                Ok(Some(groups)) => {
                    let payload = serialize_or_empty(&groups);
                    let _ = ui_dispatcher.queue(move |mut object| {
                        object.as_mut().set_team_catalog_json(payload);
                    });
                }
                Ok(None) => {}
                Err(error) => eprintln!("[teams] local catalog read failed: {}", error.code),
            }
        }

        let startup_data = StartupData::with_caches(auth, cache, authz_cache);
        let (fetched, organizations) = tokio::join!(
            startup_data.load_joined_team_channels(),
            startup_data.list_organizations(),
        );
        let organizations_payload = organizations
            .as_ref()
            .map(serialize_or_empty)
            .unwrap_or_else(|error| {
                tracing::warn!(
                    target: "superior_teams::teams",
                    event = "organization_list_failed",
                    code = %error.code,
                    detail = %error.message,
                    "[teams] organization list failed: {} detail={}",
                    error.code,
                    error.message,
                );
                eprintln!(
                    "[teams] organization list failed: {} detail={}",
                    error.code, error.message
                );
                "[]".to_owned()
            });
        let _ = ui_dispatcher.queue(move |mut object| {
            object
                .as_mut()
                .set_organizations_json(organizations_payload);
        });
        match fetched {
            Ok(rows) => {
                let first_issue = rows
                    .iter()
                    .find_map(|(_, _, issue)| issue.as_ref().map(|error| error.message.clone()));
                let groups = rows
                    .into_iter()
                    .map(
                        |(team, channels, _)| crate::domain::teams::TeamChannelGroup {
                            team,
                            channels,
                        },
                    )
                    .collect::<Vec<_>>();
                if first_issue.is_none()
                    && let Some(database) = database.as_ref()
                    && let Err(error) = database.save_team_channel_groups(groups.clone()).await
                {
                    eprintln!("[teams] local catalog write failed: {}", error.code);
                }
                let payload = serialize_or_empty(&groups);
                let issue = first_issue.unwrap_or_default();
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_team_catalog_json(payload);
                    object.as_mut().set_team_catalog_issue(issue);
                    object.as_mut().set_team_catalog_busy(false);
                });
            }
            Err(error) => {
                let issue = error.message;
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_team_catalog_issue(issue);
                    object.as_mut().set_team_catalog_busy(false);
                });
            }
        }
    });
}

pub(super) fn load_channel_post_threads(
    mut this: Pin<&mut backend_model::AppBackend>,
    team_id: String,
    channel_id: String,
    channel_name: String,
    request_id: String,
) {
    this.as_mut().set_channel_request_id(request_id.clone());
    this.as_mut().set_channel_post_threads_json("[]".to_owned());
    this.as_mut().set_channel_busy(true);
    this.as_mut().set_channel_issue(String::new());

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let database_slot = this.rust().database.clone();
    let current_user_slot = this.rust().current_user_id.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_busy(false);
        this.as_mut().set_channel_issue(String::from(
            "O serviço de mensagens ainda não está disponível.",
        ));
        return;
    };

    runtime.spawn(async move {
        let database = database_slot.lock().await.clone();
        if let Some(database) = database.as_ref() {
            let _ = database
                .prepare_channel_history(team_id.clone(), channel_id.clone(), channel_name.clone())
                .await;
            if let Ok(cached) = database
                .cached_channel_post_threads(team_id.clone(), channel_id.clone(), 50)
                .await
            {
                let payload = serialize_or_empty(&cached);
                let expected_request_id = request_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if object.channel_request_id() != expected_request_id {
                        return;
                    }
                    object.as_mut().set_channel_post_threads_json(payload);
                });
            }
        }

        let current_user_id = current_user_slot.lock().await.clone().unwrap_or_default();
        let startup_data = StartupData::with_caches(auth, cache, authz_cache);
        match startup_data
            .read_channel_post_threads(&team_id, &channel_id, &current_user_id)
            .await
        {
            Ok(threads) => {
                let result = if let Some(database) = database.as_ref() {
                    database
                        .save_channel_post_threads(
                            team_id.clone(),
                            channel_id.clone(),
                            channel_name,
                            threads,
                        )
                        .await
                } else {
                    Ok(())
                };
                match result {
                    Ok(()) => {
                        let cached = if let Some(database) = database.as_ref() {
                            database
                                .cached_channel_post_threads(team_id, channel_id, 50)
                                .await
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        };
                        let payload = serialize_or_empty(&cached);
                        let expected_request_id = request_id.clone();
                        let _ = ui_dispatcher.queue(move |mut object| {
                            if object.channel_request_id() != expected_request_id {
                                return;
                            }
                            object.as_mut().set_channel_post_threads_json(payload);
                            object.as_mut().set_channel_issue(String::new());
                            object.as_mut().set_channel_busy(false);
                        });
                    }
                    Err(error) => {
                        let issue = error.message;
                        let expected_request_id = request_id.clone();
                        let _ = ui_dispatcher.queue(move |mut object| {
                            if object.channel_request_id() != expected_request_id {
                                return;
                            }
                            object.as_mut().set_channel_issue(issue);
                            object.as_mut().set_channel_busy(false);
                        });
                    }
                }
            }
            Err(error) => {
                let issue = error.message;
                let expected_request_id = request_id.clone();
                let _ = ui_dispatcher.queue(move |mut object| {
                    if object.channel_request_id() != expected_request_id {
                        return;
                    }
                    object.as_mut().set_channel_issue(issue);
                    object.as_mut().set_channel_busy(false);
                });
            }
        }
    });
}

pub(super) fn create_channel_entry(
    mut this: Pin<&mut backend_model::AppBackend>,
    team_id: String,
    channel_id: String,
    channel_name: String,
    subject: String,
    body: String,
    request_id: String,
) {
    this.as_mut().set_channel_busy(true);
    this.as_mut().set_channel_issue(String::new());

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let database_slot = this.rust().database.clone();
    let current_user_slot = this.rust().current_user_id.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_busy(false);
        this.as_mut().set_channel_issue(String::from(
            "O serviço de mensagens ainda não está disponível.",
        ));
        this.as_mut()
            .set_channel_action_result_json(channel_action_result(
                &request_id,
                false,
                "O serviço de mensagens ainda não está disponível.",
            ));
        return;
    };

    runtime.spawn(async move {
        let Some(database) = database_slot.lock().await.clone() else {
            let issue = "O banco local não está disponível para guardar a publicação.";
            let action_json = channel_action_result(&request_id, false, issue);
            let _ = ui_dispatcher.queue(move |mut object| {
                object.as_mut().set_channel_issue(issue.to_owned());
                object.as_mut().set_channel_action_result_json(action_json);
                object.as_mut().set_channel_busy(false);
            });
            return;
        };
        let current_user_id = current_user_slot.lock().await.clone().unwrap_or_default();
        let startup_data = StartupData::with_caches(auth, cache, authz_cache);
        let result = startup_data
            .create_channel_entry(&team_id, &channel_id, &subject, &body, &current_user_id)
            .await;
        match result {
            Ok(thread) => {
                let save_result = database
                    .save_channel_post_threads(
                        team_id.clone(),
                        channel_id.clone(),
                        channel_name,
                        vec![thread.clone()],
                    )
                    .await;
                let mut posts = database
                    .cached_channel_post_threads(team_id, channel_id, 50)
                    .await
                    .unwrap_or_default();
                let issue = save_result.err().map(|error| error.message);
                if issue.is_some() && !posts.iter().any(|post| post.post.id == thread.post.id) {
                    posts.insert(0, thread);
                }
                let posts_json = serialize_or_empty(&posts);
                let action_json =
                    channel_action_result(&request_id, true, issue.as_deref().unwrap_or_default());
                let issue = issue.unwrap_or_default();
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_channel_post_threads_json(posts_json);
                    object.as_mut().set_channel_issue(issue);
                    object.as_mut().set_channel_action_result_json(action_json);
                    object.as_mut().set_channel_busy(false);
                });
            }
            Err(error) => {
                let issue = error.message;
                let action_json = channel_action_result(&request_id, false, &issue);
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_channel_issue(issue);
                    object.as_mut().set_channel_action_result_json(action_json);
                    object.as_mut().set_channel_busy(false);
                });
            }
        }
    });
}

pub(super) fn append_channel_response(
    mut this: Pin<&mut backend_model::AppBackend>,
    team_id: String,
    channel_id: String,
    channel_name: String,
    parent_message_id: String,
    body: String,
    request_id: String,
) {
    this.as_mut().set_channel_busy(true);
    this.as_mut().set_channel_issue(String::new());

    let auth = this.rust().auth.clone();
    let cache = this.rust().teams_media_token_cache.clone();
    let authz_cache = this.rust().authz_cache.clone();
    let database_slot = this.rust().database.clone();
    let current_user_slot = this.rust().current_user_id.clone();
    let ui_dispatcher = this.ui_dispatcher();
    let Some(runtime) = TOKIO_HANDLE.get().cloned() else {
        this.as_mut().set_channel_busy(false);
        this.as_mut().set_channel_issue(String::from(
            "O serviço de mensagens ainda não está disponível.",
        ));
        this.as_mut()
            .set_channel_action_result_json(channel_action_result(
                &request_id,
                false,
                "O serviço de mensagens ainda não está disponível.",
            ));
        return;
    };

    runtime.spawn(async move {
        let Some(database) = database_slot.lock().await.clone() else {
            let issue = "O banco local não está disponível para guardar a resposta.";
            let action_json = channel_action_result(&request_id, false, issue);
            let _ = ui_dispatcher.queue(move |mut object| {
                object.as_mut().set_channel_issue(issue.to_owned());
                object.as_mut().set_channel_action_result_json(action_json);
                object.as_mut().set_channel_busy(false);
            });
            return;
        };
        if let Err(error) = database
            .prepare_channel_history(team_id.clone(), channel_id.clone(), channel_name)
            .await
        {
            let issue = error.message;
            let action_json = channel_action_result(&request_id, false, &issue);
            let _ = ui_dispatcher.queue(move |mut object| {
                object.as_mut().set_channel_issue(issue);
                object.as_mut().set_channel_action_result_json(action_json);
                object.as_mut().set_channel_busy(false);
            });
            return;
        }
        let current_user_id = current_user_slot.lock().await.clone().unwrap_or_default();
        let startup_data = StartupData::with_caches(auth, cache, authz_cache);
        let result = startup_data
            .append_channel_response(
                &team_id,
                &channel_id,
                &parent_message_id,
                &body,
                &current_user_id,
            )
            .await;
        match result {
            Ok(reply) => {
                let save_result = database
                    .save_channel_replies(
                        crate::domain::teams::channel_history_key(&team_id, &channel_id),
                        parent_message_id.clone(),
                        vec![reply.clone()],
                    )
                    .await;
                let save_result = match save_result {
                    Ok(()) => {
                        database
                            .increment_channel_post_reply_count(
                                team_id.clone(),
                                channel_id.clone(),
                                parent_message_id.clone(),
                            )
                            .await
                    }
                    Err(error) => Err(error),
                };
                let mut posts = database
                    .cached_channel_post_threads(team_id, channel_id, 50)
                    .await
                    .unwrap_or_default();
                let issue = save_result.err().map(|error| error.message);
                if issue.is_some()
                    && let Some(thread) = posts
                        .iter_mut()
                        .find(|thread| thread.post.id == parent_message_id)
                {
                    thread.replies.retain(|saved| saved.id != reply.id);
                    thread.replies.push(reply);
                    thread.reply_count = thread.reply_count.saturating_add(1);
                    thread.replies.sort_by(|left, right| {
                        left.created_at
                            .cmp(&right.created_at)
                            .then_with(|| left.id.cmp(&right.id))
                    });
                    if thread.replies.len() > 3 {
                        thread.replies.drain(..thread.replies.len() - 3);
                    }
                }
                let posts_json = serialize_or_empty(&posts);
                let action_json =
                    channel_action_result(&request_id, true, issue.as_deref().unwrap_or_default());
                let issue = issue.unwrap_or_default();
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_channel_post_threads_json(posts_json);
                    object.as_mut().set_channel_issue(issue);
                    object.as_mut().set_channel_action_result_json(action_json);
                    object.as_mut().set_channel_busy(false);
                });
            }
            Err(error) => {
                let issue = error.message;
                let action_json = channel_action_result(&request_id, false, &issue);
                let _ = ui_dispatcher.queue(move |mut object| {
                    object.as_mut().set_channel_issue(issue);
                    object.as_mut().set_channel_action_result_json(action_json);
                    object.as_mut().set_channel_busy(false);
                });
            }
        }
    });
}
