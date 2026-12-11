use super::*;

impl Database {
    pub async fn save_current_user_id(&self, id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('current_user_id',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [id.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn current_user_id(&self) -> Result<Option<String>, AppError> {
        self.run(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn save_current_user_profile(
        &self,
        profile: CurrentUserProfile,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            let value = serde_json::to_string(&profile)
                .map_err(|error| AppError::new("current_user_profile_encode", error.to_string()))?;
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('current_user_profile',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [value.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn cached_current_user_profile(
        &self,
    ) -> Result<Option<CurrentUserProfile>, AppError> {
        self.run(|connection| {
            let current_user_id = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let value = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_profile'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            let profile = value
                .map(|value| {
                    serde_json::from_str(&value).map_err(|error| {
                        AppError::new("current_user_profile_cache_invalid", error.to_string())
                    })
                })
                .transpose()?;
            if profile.is_some() {
                return Ok(profile);
            }
            let Some(id) = current_user_id else {
                return Ok(None);
            };
            // Existing databases can contain the account ID and its sent
            // messages without the newer full profile snapshot. Reuse the
            // verified sender label for the self chat and profile menu while
            // network identity fields are being restored.
            let display_name = connection
                .query_row(
                    "SELECT sender_name FROM messages
                     WHERE is_mine=1 AND trim(sender_name) != ''
                     ORDER BY created_at DESC LIMIT 1",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            Ok(display_name.map(|display_name| CurrentUserProfile {
                id,
                display_name: Some(display_name),
                mail: None,
                user_principal_name: None,
            }))
        })
        .await
    }

    pub async fn set_last_selected_chat_id(&self, chat_id: String) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('last_selected_chat_id',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [chat_id.as_str()],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn last_selected_chat_id(&self) -> Result<Option<String>, AppError> {
        self.run(|connection| {
            connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='last_selected_chat_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn cached_profile_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<std::collections::HashMap<String, Option<String>>, AppError> {
        self.run_named("cached_profile_photos", move |connection| {
            let mut photos = std::collections::HashMap::with_capacity(user_ids.len());
            let account_id: Option<String> = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()?;
            let mut migrated_rows: Vec<(String, String)> = Vec::new();
            let mut stale_rows: Vec<String> = Vec::new();
            // Um catálogo real tem milhares de participantes. Buscar em
            // lotes com `IN` reduz ~3.000 consultas pontuais a poucas
            // consultas indexadas, mantendo o filtro de validade no SQL.
            let mut wanted = user_ids;
            wanted.sort_unstable();
            wanted.dedup();
            for ids in wanted.chunks(400) {
                let placeholders = std::iter::repeat_n("?", ids.len())
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT user_id, data_url FROM profile_photos
                     WHERE user_id IN ({placeholders})
                       AND (data_url IS NOT NULL OR updated_at >= unixepoch()-600)"
                );
                let mut values = Vec::with_capacity(ids.len());
                values.extend(ids.iter().cloned().map(Value::Text));
                let mut statement = connection.prepare(&sql)?;
                let rows = statement.query_map(params_from_iter(values), |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                })?;
                for row in rows {
                    let (id, data_url) = row?;
                    match data_url {
                        None => {
                            photos.insert(id, None);
                        }
                        Some(stored) => {
                            match crate::infrastructure::local::avatar_cache::resolve_stored_avatar(
                                account_id.as_deref(),
                                &id,
                                &stored,
                            ) {
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::Valid(url) => {
                                    photos.insert(id, Some(url));
                                }
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::Migrated(file_url) => {
                                    migrated_rows.push((id.clone(), file_url.clone()));
                                    photos.insert(id, Some(file_url));
                                }
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::MissingOnDisk => {
                                    stale_rows.push(id);
                                }
                            }
                        }
                    }
                }
            }
            if !migrated_rows.is_empty() || !stale_rows.is_empty() {
                let transaction = connection.transaction()?;
                for (id, file_url) in migrated_rows {
                    let _ = transaction.execute(
                        "UPDATE profile_photos SET data_url=?2 WHERE user_id=?1",
                        params![id, file_url],
                    );
                }
                for id in stale_rows {
                    let _ = transaction.execute("DELETE FROM profile_photos WHERE user_id=?1", [id]);
                }
                let _ = transaction.commit();
            }
            Ok(photos)
        })
        .await
    }

    pub async fn save_profile_photos(
        &self,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(None, photos).await
    }

    pub(crate) async fn save_account_profile_photos(
        &self,
        account_id: String,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(Some(account_id), photos).await
    }

    pub async fn account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.run_named("save_profile_photos", move |connection| {
            connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM app_metadata
                     WHERE key='profile_photo_splash_hydration_account' AND value=?1)",
                    [account_id],
                    |row| row.get(0),
                )
                .map_err(AppError::from)
        })
        .await
    }

    pub async fn mark_account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let transaction = connection.transaction()?;
            let matches: bool = transaction.query_row(
                "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id' AND value=?1)",
                [account_id.as_str()],
                |row| row.get(0),
            )?;
            if !matches {
                return Ok(false);
            }
            transaction.execute(
                "INSERT INTO app_metadata(key,value) VALUES('profile_photo_splash_hydration_account',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [account_id],
            )?;
            transaction.commit()?;
            Ok(true)
        })
        .await
    }

    async fn write_profile_photos(
        &self,
        account_id: Option<String>,
        photos: std::collections::HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.run_named("write_profile_photos", move |connection| {
            let transaction = connection.transaction()?;
            let current_account: Option<String> = transaction
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='current_user_id'",
                    (),
                    |row| row.get(0),
                )
                .optional()?;
            if let Some(account) = account_id.as_deref()
                && current_account.as_deref() != Some(account)
            {
                return Ok(());
            }
            let effective_account = account_id.or(current_account);
            let now = chrono::Utc::now().timestamp();
            for (user_id, data_url) in photos {
                let normalized_id = user_id.to_ascii_lowercase();
                let stored_value = match (data_url, effective_account.as_deref()) {
                    (Some(source), Some(acct)) if source.trim().starts_with("data:") => Some(
                        crate::infrastructure::local::avatar_cache::persist_avatar_data_url_to_disk(
                            acct,
                            &normalized_id,
                            &source,
                        )
                        .unwrap_or(source),
                    ),
                    (other, _) => other,
                };
                transaction.execute(
                    "INSERT INTO profile_photos(user_id,data_url,updated_at) VALUES(?1,?2,?3)
                     ON CONFLICT(user_id) DO UPDATE SET data_url=excluded.data_url,updated_at=excluded.updated_at",
                    params![normalized_id, stored_value, now],
                )?;
            }
            transaction.commit()?;
            Ok(())
        })
        .await
    }
}
