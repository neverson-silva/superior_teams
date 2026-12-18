use super::*;

use std::collections::HashMap;

use crate::domain::{message::same_user, user::CurrentUserProfile};

const CURRENT_USER_PROFILE_METADATA_KEY: &str = "current_user_profile";
const LAST_SELECTED_CHAT_METADATA_KEY: &str = "last_selected_chat_id";
const PROFILE_PHOTO_HYDRATION_METADATA_KEY: &str = "profile_photo_splash_hydration_account";
const PROFILE_PHOTO_FRESH_SECONDS: i64 = 600;
const CONVERSATION_SCAN_PAGE_SIZE: usize = 256;

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_profile_card(
        &self,
        user_id: String,
    ) -> Result<Option<String>, AppError> {
        let user_id = profile_card_user_key(&user_id)?;
        let key = format!("profile_card:{user_id}");
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            if metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?.is_none() {
                return Ok(None);
            }
            let Some(value) = store.get(txn, "metadata", key.as_bytes())? else {
                return Ok(None);
            };
            decode_record(value).map(Some)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_profile_card(
        &self,
        user_id: String,
        details_json: String,
    ) -> Result<(), AppError> {
        let user_id = profile_card_user_key(&user_id)?;
        if details_json.len() > 128 * 1024 {
            return Err(AppError::new(
                "profile_card_too_large",
                "As informações de perfil excedem o limite local.",
            ));
        }
        serde_json::from_str::<serde_json::Value>(&details_json)
            .map_err(|error| AppError::new("profile_card_encode", error.to_string()))?;
        let key = format!("profile_card:{user_id}");
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?.is_none() {
                return Err(rejected(
                    "local_store_account_unverified",
                    "A identidade da conta local ainda não foi confirmada.",
                ));
            }
            let encoded = encode_record(&details_json)?;
            let changed = store
                .get_for_update(txn, "metadata", key.as_bytes())?
                .is_none_or(|previous| previous != encoded.as_slice());
            if changed {
                store.put(txn, "metadata", key.as_bytes(), &encoded)?;
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn prepare_startup_account(
        &self,
        expected_account_id: String,
        refreshed_profile: Option<CurrentUserProfile>,
    ) -> Result<(), AppError> {
        if expected_account_id.trim().is_empty() {
            return Err(AppError::new(
                "local_store_account_unverified",
                "A identidade da conta não está disponível para abrir o banco local.",
            ));
        }
        let profile_json = refreshed_profile
            .map(|profile| {
                if !same_user(&profile.id, &expected_account_id) {
                    return Err(AppError::new(
                        "local_store_account_mismatch",
                        "O perfil autenticado não corresponde à conta do banco local.",
                    ));
                }
                serde_json::to_string(&profile).map_err(|error| {
                    AppError::new("current_user_profile_encode", error.to_string())
                })
            })
            .transpose()?;

        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            match metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)? {
                Some(stored_id) if !same_user(&stored_id, &expected_account_id) => {
                    return Err(rejected(
                        "local_store_account_mismatch",
                        "O banco local não corresponde à conta vinculada à sessão.",
                    ));
                }
                None if has_account_data_write(txn, store)? => {
                    return Err(rejected(
                        "local_store_account_unverified",
                        "O banco local não tem uma identidade de conta verificável.",
                    ));
                }
                _ => {}
            }

            let mut changed =
                put_metadata(txn, store, CURRENT_USER_METADATA_KEY, &expected_account_id)?;
            if let Some(profile_json) = profile_json.as_deref() {
                changed |=
                    put_metadata(txn, store, CURRENT_USER_PROFILE_METADATA_KEY, profile_json)?;
            }

            // SQLite clears only explicit false local overrides at account
            // preparation. Use the dedicated override index so startup never
            // scans the full chat catalog.
            let low = [0_u8];
            let high = [1_u8];
            let mut after: Option<Vec<u8>> = None;
            loop {
                let rows = match after.as_deref() {
                    Some(cursor) => store.range_after_for_update(
                        txn,
                        "conversations_by_unread_override",
                        cursor,
                        &high,
                        CONVERSATION_SCAN_PAGE_SIZE,
                    )?,
                    None => store.range_for_update(
                        txn,
                        "conversations_by_unread_override",
                        &low,
                        &high,
                        CONVERSATION_SCAN_PAGE_SIZE,
                    )?,
                };
                if rows.is_empty() {
                    break;
                }
                let count = rows.len();
                for (index_key, primary_key) in rows {
                    after = Some(index_key.clone());
                    if let Some(encoded) =
                        store.get_for_update(txn, "conversations", &primary_key)?
                    {
                        let mut record: StoredConversationRecord = decode_record(encoded)?;
                        if record.unread_override == Some(false) {
                            record.unread_override = None;
                            store.put(
                                txn,
                                "conversations",
                                &primary_key,
                                &encode_record(&record)?,
                            )?;
                            changed = true;
                        }
                    }
                    store.delete(txn, "conversations_by_unread_override", &index_key)?;
                }
                if count < CONVERSATION_SCAN_PAGE_SIZE {
                    break;
                }
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn has_account_data(&self) -> Result<bool, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            has_account_data_read(txn, store)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_current_user_id(&self, id: String) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let changed = put_metadata(txn, store, CURRENT_USER_METADATA_KEY, &id)?;
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn current_user_id(&self) -> Result<Option<String>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_current_user_profile(
        &self,
        profile: CurrentUserProfile,
    ) -> Result<(), AppError> {
        let profile_json = serde_json::to_string(&profile)
            .map_err(|error| AppError::new("current_user_profile_encode", error.to_string()))?;
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let changed =
                put_metadata(txn, store, CURRENT_USER_PROFILE_METADATA_KEY, &profile_json)?;
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_current_user_profile(
        &self,
    ) -> Result<Option<CurrentUserProfile>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let current_user_id = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?;
            if let Some(profile_json) =
                metadata_in_read(txn, store, CURRENT_USER_PROFILE_METADATA_KEY)?
            {
                return serde_json::from_str(&profile_json)
                    .map(Some)
                    .map_err(|error| {
                        rejected("current_user_profile_cache_invalid", error.to_string())
                    });
            }
            let Some(id) = current_user_id else {
                return Ok(None);
            };
            const PAGE_SIZE: usize = 128;
            let mut after: Option<Vec<u8>> = None;
            let mut display_name = None;
            loop {
                let page = match after.as_deref() {
                    Some(cursor) => store.range_after(
                        txn,
                        "messages_by_mine_created",
                        cursor,
                        &[u8::MAX; 480],
                        PAGE_SIZE,
                    )?,
                    None => store.range(
                        txn,
                        "messages_by_mine_created",
                        &[],
                        &[u8::MAX; 480],
                        PAGE_SIZE,
                    )?,
                };
                if page.is_empty() {
                    break;
                }
                after = page.last().map(|(key, _)| key.clone());
                for (_, primary_key) in &page {
                    let Some(encoded) = store.get(txn, "messages", primary_key)? else {
                        continue;
                    };
                    let record: StoredMessageRecord = decode_record(encoded)?;
                    if !record.message.sender_name.trim().is_empty() {
                        display_name = Some(record.message.sender_name);
                        break;
                    }
                }
                if display_name.is_some() || page.len() < PAGE_SIZE {
                    break;
                }
            }
            let Some(display_name) = display_name else {
                return Ok(None);
            };
            Ok(Some(CurrentUserProfile {
                id,
                display_name: Some(display_name),
                mail: None,
                user_principal_name: None,
            }))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn set_last_selected_chat_id(&self, chat_id: String) -> Result<(), AppError> {
        self.save_metadata(LAST_SELECTED_CHAT_METADATA_KEY.to_owned(), chat_id)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn last_selected_chat_id(&self) -> Result<Option<String>, AppError> {
        self.cached_metadata(LAST_SELECTED_CHAT_METADATA_KEY.to_owned())
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_profile_photos(
        &self,
        user_ids: Vec<String>,
    ) -> Result<HashMap<String, Option<String>>, AppError> {
        let records = self
            .read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                let account_id = metadata_in_read(txn, store, CURRENT_USER_METADATA_KEY)?;
                let mut ids = user_ids.clone();
                ids.sort_unstable();
                ids.dedup();
                let mut records = Vec::with_capacity(ids.len());
                for user_id in ids {
                    let Some(key) =
                        identity_key_in_read(txn, store, "profile_photo", user_id.as_bytes())?
                    else {
                        continue;
                    };
                    if let Some(encoded) = store.get(txn, "profile_photos", &key)? {
                        let record: ProfilePhotoRecord = decode_record(encoded)?;
                        records.push((account_id.clone(), key, record));
                    }
                }
                Ok(records)
            })
            .await?;

        // File migration, URL validation, and file existence checks happen
        // after the short RocksDB snapshot has been dropped.
        let (photos, repairs) = self
            .runtime
            .spawn_blocking(move || {
                let now = Utc::now().timestamp();
                let mut photos = HashMap::with_capacity(records.len());
                let mut repairs = Vec::new();
                for (account_id, key, record) in records {
                    match record.data_url.as_deref() {
                        None if record.updated_at >= now.saturating_sub(PROFILE_PHOTO_FRESH_SECONDS) => {
                            photos.insert(record.user_id, None);
                        }
                        None => {}
                        Some(stored) => {
                            match crate::infrastructure::local::avatar_cache::resolve_stored_avatar(
                                account_id.as_deref(),
                                &record.user_id,
                                stored,
                            ) {
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::Valid(url) => {
                                    photos.insert(record.user_id, Some(url));
                                }
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::Migrated(url) => {
                                    photos.insert(record.user_id.clone(), Some(url.clone()));
                                    let mut replacement = record.clone();
                                    replacement.data_url = Some(url);
                                    repairs.push((key, record, Some(replacement)));
                                }
                                crate::infrastructure::local::avatar_cache::StoredAvatarStatus::MissingOnDisk => {
                                    repairs.push((key, record, None));
                                }
                            }
                        }
                    }
                }
                (photos, repairs)
            })
            .await
            .map_err(|_| {
                AppError::new(
                    "local_store",
                    "A leitura do cache de avatares foi interrompida.",
                )
            })?;

        if !repairs.is_empty() {
            self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
                let mut changed = false;
                for (key, previous, replacement) in &repairs {
                    let Some(current) = store
                        .get_for_update(txn, "profile_photos", key)?
                        .map(decode_record::<ProfilePhotoRecord>)
                        .transpose()?
                    else {
                        continue;
                    };
                    if &current != previous {
                        continue;
                    }
                    match replacement {
                        Some(updated) => {
                            store.put(txn, "profile_photos", key, &encode_record(updated)?)?;
                        }
                        None => {
                            store.delete(txn, "profile_photos", key)?;
                            store.delete(txn, "identity_keys", key)?;
                        }
                    }
                    changed = true;
                }
                Ok(((), changed))
            })
            .await?;
        }
        Ok(photos)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_profile_photos(
        &self,
        photos: HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(None, photos).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_account_profile_photos(
        &self,
        account_id: String,
        photos: HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        self.write_profile_photos(Some(account_id), photos).await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.read_named(move |txn: &ReadTransaction<'_>, store: &LocalStore| {
            Ok(
                metadata_in_read(txn, store, PROFILE_PHOTO_HYDRATION_METADATA_KEY)?
                    .is_some_and(|stored| stored == account_id),
            )
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn mark_account_profile_photo_hydration_complete(
        &self,
        account_id: String,
    ) -> Result<bool, AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            if metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?.as_deref()
                != Some(account_id.as_str())
            {
                return Ok((false, false));
            }
            let changed = put_metadata(
                txn,
                store,
                PROFILE_PHOTO_HYDRATION_METADATA_KEY,
                &account_id,
            )?;
            Ok((true, changed))
        })
        .await
    }

    async fn write_profile_photos(
        &self,
        account_id: Option<String>,
        photos: HashMap<String, Option<String>>,
    ) -> Result<(), AppError> {
        let current_account = self.current_user_id().await?;
        if account_id
            .as_deref()
            .is_some_and(|requested| current_account.as_deref() != Some(requested))
        {
            return Ok(());
        }
        let effective_account = account_id
            .as_deref()
            .or(current_account.as_deref())
            .map(str::to_owned);
        let prepared = self
            .runtime
            .spawn_blocking(move || {
                photos
                    .into_iter()
                    .map(|(user_id, data_url)| {
                        let user_id = user_id.to_ascii_lowercase();
                        let value = match (data_url, effective_account.as_deref()) {
                            (Some(source), Some(account)) if source.trim().starts_with("data:") => {
                                Some(
                                    crate::infrastructure::local::avatar_cache::persist_avatar_data_url_to_disk(
                                        account,
                                        &user_id,
                                        &source,
                                    )
                                    .unwrap_or(source),
                                )
                            }
                            (other, _) => other,
                        };
                        (user_id, value)
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(|_| {
                AppError::new(
                    "local_store",
                    "A gravação do cache de avatares foi interrompida.",
                )
            })?;

        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let current = metadata_in_write(txn, store, CURRENT_USER_METADATA_KEY)?;
            if current != current_account
                || account_id
                    .as_deref()
                    .is_some_and(|requested| current.as_deref() != Some(requested))
            {
                return Ok(((), false));
            }
            let now = Utc::now().timestamp();
            let mut changed = false;
            for (user_id, data_url) in prepared.iter().cloned() {
                let key =
                    identity_key_in_write(txn, store, "profile_photo", user_id.as_bytes(), true)?
                        .ok_or(StoreError::WriterClosed)?;
                let record = ProfilePhotoRecord {
                    user_id,
                    data_url,
                    updated_at: now,
                };
                let encoded = encode_record(&record)?;
                if store
                    .get_for_update(txn, "profile_photos", &key)?
                    .is_none_or(|previous| previous != encoded.as_slice())
                {
                    store.put(txn, "profile_photos", &key, &encoded)?;
                    changed = true;
                }
            }
            Ok(((), changed))
        })
        .await
    }
}

fn profile_card_user_key(user_id: &str) -> Result<String, AppError> {
    uuid::Uuid::parse_str(user_id.trim())
        .map(|id| id.to_string().to_ascii_lowercase())
        .map_err(|_| {
            AppError::new(
                "profile_identity_invalid",
                "O identificador do perfil é inválido.",
            )
        })
}

fn rejected(code: &str, message: impl Into<String>) -> StoreError {
    StoreError::Rejected {
        code: code.to_owned(),
        message: message.into(),
    }
}

fn put_metadata(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    key: &str,
    value: &str,
) -> Result<bool, StoreError> {
    let encoded = encode_record(&value)?;
    let changed = store
        .get_for_update(txn, "metadata", key.as_bytes())?
        .is_none_or(|previous| previous != encoded.as_slice());
    if changed {
        store.put(txn, "metadata", key.as_bytes(), &encoded)?;
    }
    Ok(changed)
}

fn has_account_data_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
) -> Result<bool, StoreError> {
    let metadata_data = metadata_in_read(txn, store, CURRENT_USER_PROFILE_METADATA_KEY)?.is_some()
        || metadata_in_read(txn, store, LAST_SELECTED_CHAT_METADATA_KEY)?.is_some();
    Ok(metadata_data
        || has_rows_read(txn, store, "conversations")?
        || has_rows_read(txn, store, "messages")?
        || has_rows_read(txn, store, "calendar_range_cache")?
        || has_rows_read(txn, store, "calendar_delta_events")?)
}

fn has_account_data_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
) -> Result<bool, StoreError> {
    let metadata_data = metadata_in_write(txn, store, CURRENT_USER_PROFILE_METADATA_KEY)?.is_some()
        || metadata_in_write(txn, store, LAST_SELECTED_CHAT_METADATA_KEY)?.is_some();
    Ok(metadata_data
        || has_rows_write(txn, store, "conversations")?
        || has_rows_write(txn, store, "messages")?
        || has_rows_write(txn, store, "calendar_range_cache")?
        || has_rows_write(txn, store, "calendar_delta_events")?)
}

fn has_rows_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
) -> Result<bool, StoreError> {
    Ok(!store
        .range(txn, database, &[], &[u8::MAX; 480], 1)?
        .is_empty())
}

fn has_rows_write(
    txn: &WriteTransaction<'_>,
    store: &LocalStore,
    database: &'static str,
) -> Result<bool, StoreError> {
    Ok(!store
        .range_for_update(txn, database, &[], &[u8::MAX; 480], 1)?
        .is_empty())
}
