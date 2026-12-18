use super::*;

use std::collections::HashMap;

use crate::domain::{
    message::Message,
    teams::{ChannelMessage, ChannelPostThread, TeamChannelGroup, channel_history_key},
};

const TEAM_CHANNEL_SNAPSHOT_KEY: &[u8] = b"team_channel_snapshot_v1";
const POST_METADATA_PREFIX: &[u8] = b"channel_post";

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ChannelPostMetadataRecord {
    history_id: String,
    post_id: String,
    subject: Option<String>,
    reply_count: usize,
    activity_at: String,
}

impl RocksDatabase {
    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_team_channel_groups(
        &self,
    ) -> Result<Option<Vec<TeamChannelGroup>>, AppError> {
        self.read_named(|txn: &ReadTransaction<'_>, store: &LocalStore| {
            let Some(encoded) = store.get(txn, "team_channel_groups", TEAM_CHANNEL_SNAPSHOT_KEY)?
            else {
                return Ok(None);
            };
            decode_record(encoded).map(Some)
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_team_channel_groups(
        &self,
        groups: Vec<TeamChannelGroup>,
    ) -> Result<(), AppError> {
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let encoded = encode_record(&groups)?;
            let changed = store
                .get_for_update(txn, "team_channel_groups", TEAM_CHANNEL_SNAPSHOT_KEY)?
                .is_none_or(|previous| previous != encoded.as_slice());
            if changed {
                store.put(
                    txn,
                    "team_channel_groups",
                    TEAM_CHANNEL_SNAPSHOT_KEY,
                    &encoded,
                )?;
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn prepare_channel_history(
        &self,
        team_id: String,
        channel_id: String,
        channel_name: String,
    ) -> Result<(), AppError> {
        let history_id = channel_history_key(&team_id, &channel_id);
        self.prepare_hidden_channel_history(history_id, channel_name)
            .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn save_channel_post_threads(
        &self,
        team_id: String,
        channel_id: String,
        channel_name: String,
        threads: Vec<ChannelPostThread>,
    ) -> Result<(), AppError> {
        let history_id = channel_history_key(&team_id, &channel_id);
        let _change_batch = self.begin_change_batch();
        self.prepare_channel_history(team_id.clone(), channel_id.clone(), channel_name)
            .await?;

        let mut messages = Vec::with_capacity(threads.len());
        for thread in &threads {
            messages.push(Message {
                id: thread.post.id.clone(),
                chat_id: history_id.clone(),
                sender_id: thread.post.sender_id.clone(),
                sender_name: thread.post.sender_name.clone(),
                body: thread.post.body.clone(),
                created_at: thread.post.created_at.clone(),
                is_mine: thread.post.is_mine,
                delivery_state: thread.post.delivery_state.clone(),
                read_receipt_state: None,
                is_important: thread.post.is_important,
                is_urgent: thread.post.is_urgent,
                reactions: thread.post.reactions.clone(),
                content: thread.post.content.clone(),
                modified_at: None,
            });
        }
        self.save_chat_message_page(history_id.clone(), messages, None)
            .await?;

        for thread in &threads {
            if !thread.replies.is_empty() {
                self.save_channel_replies(
                    history_id.clone(),
                    thread.post.id.clone(),
                    thread.replies.clone(),
                )
                .await?;
            }
        }

        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let history_key = channel_history_key_in_write(txn, store, &history_id, true)?;
            let mut changed = false;
            for thread in &threads {
                let metadata_key = channel_post_metadata_key_in_write(
                    txn,
                    store,
                    &history_id,
                    &thread.post.id,
                    true,
                )?
                .ok_or(StoreError::WriterClosed)?;
                let previous = store
                    .get_for_update(txn, "channel_post_metadata", &metadata_key)?
                    .map(decode_record::<ChannelPostMetadataRecord>)
                    .transpose()?;
                let mut activity_at = thread.post.created_at.clone();
                for reply in &thread.replies {
                    if compare_message_times(&reply.created_at, &activity_at).is_gt() {
                        activity_at = reply.created_at.clone();
                    }
                }
                if let Some(previous) = &previous
                    && compare_message_times(&previous.activity_at, &activity_at).is_gt()
                {
                    activity_at = previous.activity_at.clone();
                }
                let reply_count = previous
                    .as_ref()
                    .map(|record| record.reply_count)
                    .unwrap_or_default()
                    .max(thread.reply_count)
                    .max(thread.replies.len());
                let record = ChannelPostMetadataRecord {
                    history_id: history_id.clone(),
                    post_id: thread.post.id.clone(),
                    subject: thread.post.subject.clone(),
                    reply_count,
                    activity_at,
                };
                if let Some(previous) = &previous {
                    delete_post_activity_index(txn, store, &history_key, previous)?;
                }
                store.put(
                    txn,
                    "channel_post_metadata",
                    &metadata_key,
                    &encode_record(&record)?,
                )?;
                put_post_activity_index(txn, store, &history_key, &record)?;
                changed = true;
            }
            Ok(((), changed))
        })
        .await
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn cached_channel_post_threads(
        &self,
        team_id: String,
        channel_id: String,
        limit: usize,
    ) -> Result<Vec<ChannelPostThread>, AppError> {
        let history_id = channel_history_key(&team_id, &channel_id);
        let messages = self
            .read_named({
                let history_id = history_id.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    super::messages::latest_channel_post_messages(txn, store, &history_id, limit)
                }
            })
            .await?;
        if messages.is_empty() {
            return Ok(Vec::new());
        }

        let post_ids = messages
            .iter()
            .map(|message| message.id.clone())
            .collect::<Vec<_>>();
        let metadata = self
            .read_named({
                let history_id = history_id.clone();
                move |txn: &ReadTransaction<'_>, store: &LocalStore| {
                    let mut records = HashMap::with_capacity(post_ids.len());
                    for post_id in post_ids {
                        let Some(key) =
                            channel_post_metadata_key_in_read(txn, store, &history_id, &post_id)?
                        else {
                            continue;
                        };
                        if let Some(encoded) = store.get(txn, "channel_post_metadata", &key)? {
                            let record: ChannelPostMetadataRecord = decode_record(encoded)?;
                            records.insert(post_id, record);
                        }
                    }
                    Ok(records)
                }
            })
            .await?;

        let mut threads = Vec::with_capacity(messages.len());
        for message in messages {
            let replies = self
                .latest_channel_replies(history_id.clone(), message.id.clone(), 3)
                .await?
                .items;
            let record = metadata.get(&message.id);
            let reply_count = record
                .map(|record| record.reply_count)
                .unwrap_or_default()
                .max(replies.len());
            threads.push(ChannelPostThread {
                post: ChannelMessage {
                    id: message.id.clone(),
                    team_id: team_id.clone(),
                    channel_id: channel_id.clone(),
                    subject: record.and_then(|record| record.subject.clone()),
                    sender_id: message.sender_id,
                    sender_name: message.sender_name,
                    body: message.body,
                    created_at: message.created_at,
                    is_mine: message.is_mine,
                    delivery_state: message.delivery_state,
                    is_important: message.is_important,
                    is_urgent: message.is_urgent,
                    reactions: message.reactions,
                    attachments: Vec::new(),
                    content: message.content,
                },
                reply_count,
                replies,
            });
        }
        threads.sort_by(|left, right| {
            channel_post_activity_at(right)
                .cmp(channel_post_activity_at(left))
                .then_with(|| right.post.id.cmp(&left.post.id))
        });
        Ok(threads)
    }

    #[cfg_attr(feature = "dev-profiling", tracing::instrument(skip_all))]
    pub(crate) async fn increment_channel_post_reply_count(
        &self,
        team_id: String,
        channel_id: String,
        post_id: String,
    ) -> Result<(), AppError> {
        let history_id = channel_history_key(&team_id, &channel_id);
        self.write_named(move |txn: &mut WriteTransaction<'_>, store: &LocalStore| {
            let history_key = channel_history_key_in_write(txn, store, &history_id, true)?;
            let cached_count =
                Self::channel_reply_count_in_write(txn, store, &history_id, &post_id)?;
            let metadata_key =
                channel_post_metadata_key_in_write(txn, store, &history_id, &post_id, true)?
                    .ok_or(StoreError::WriterClosed)?;
            let previous = store
                .get_for_update(txn, "channel_post_metadata", &metadata_key)?
                .map(decode_record::<ChannelPostMetadataRecord>)
                .transpose()?;
            let root_activity_at = if let Some(primary) = identity_key_in_write(
                txn,
                store,
                "message_row",
                &message_row_identity(&history_id, &post_id),
                false,
            )? {
                store
                    .get_for_update(txn, "messages", &primary)?
                    .map(decode_record::<StoredMessageRecord>)
                    .transpose()?
                    .map(|record| record.message.created_at)
            } else {
                None
            };
            let mut record = previous
                .clone()
                .unwrap_or_else(|| ChannelPostMetadataRecord {
                    history_id: history_id.clone(),
                    post_id: post_id.clone(),
                    subject: None,
                    reply_count: 0,
                    activity_at: root_activity_at.clone().unwrap_or_default(),
                });
            record.reply_count = record.reply_count.saturating_add(1).max(cached_count);
            if record.activity_at.is_empty() {
                record.activity_at = root_activity_at.unwrap_or_default();
            }
            if let Some(previous) = &previous {
                delete_post_activity_index(txn, store, &history_key, previous)?;
            }
            store.put(
                txn,
                "channel_post_metadata",
                &metadata_key,
                &encode_record(&record)?,
            )?;
            put_post_activity_index(txn, store, &history_key, &record)?;
            Ok(((), true))
        })
        .await
    }
}

/// Called by the reply persistence transaction so the root feed's activity
/// order changes atomically with the reply rows and their indexes.
pub(super) fn update_channel_post_activity_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    post_id: &str,
    newest_reply_created_at: &str,
) -> Result<(), StoreError> {
    let history_key = channel_history_key_in_write(txn, store, history_id, true)?;
    let metadata_key = channel_post_metadata_key_in_write(txn, store, history_id, post_id, true)?
        .ok_or(StoreError::WriterClosed)?;
    let previous = store
        .get_for_update(txn, "channel_post_metadata", &metadata_key)?
        .map(decode_record::<ChannelPostMetadataRecord>)
        .transpose()?;
    let mut record = previous
        .clone()
        .unwrap_or_else(|| ChannelPostMetadataRecord {
            history_id: history_id.to_owned(),
            post_id: post_id.to_owned(),
            subject: None,
            reply_count: 0,
            activity_at: newest_reply_created_at.to_owned(),
        });
    if compare_message_times(newest_reply_created_at, &record.activity_at).is_gt() {
        record.activity_at = newest_reply_created_at.to_owned();
    }
    if let Some(previous) = &previous {
        delete_post_activity_index(txn, store, &history_key, previous)?;
    }
    store.put(
        txn,
        "channel_post_metadata",
        &metadata_key,
        &encode_record(&record)?,
    )?;
    put_post_activity_index(txn, store, &history_key, &record)?;
    Ok(())
}

/// Removes a root post's cached metadata and activity ordering atomically with
/// deletion of its persisted message row.
pub(super) fn delete_channel_post_metadata_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    post_id: &str,
) -> Result<bool, StoreError> {
    let Some(metadata_key) =
        channel_post_metadata_key_in_write(txn, store, history_id, post_id, false)?
    else {
        return Ok(false);
    };
    let Some(encoded) = store.get_for_update(txn, "channel_post_metadata", &metadata_key)? else {
        return Ok(false);
    };
    let record: ChannelPostMetadataRecord = decode_record(encoded)?;
    let history_key = channel_history_key_in_write(txn, store, history_id, false)?;
    delete_post_activity_index(txn, store, &history_key, &record)?;
    store.delete(txn, "channel_post_metadata", &metadata_key)?;
    if let Some(post_key) = identity_key_in_write(
        txn,
        store,
        "channel_post",
        &channel_post_identity(history_id, post_id),
        false,
    )? {
        store.delete(txn, "identity_keys", &post_key)?;
    }
    Ok(true)
}

pub(super) fn delete_channel_post_metadata_for_history_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
) -> Result<bool, StoreError> {
    let Some(history_key) = identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
        false,
    )?
    else {
        return Ok(false);
    };
    let Some(end) = prefix_successor(&history_key) else {
        return Ok(false);
    };
    let mut changed = false;
    loop {
        let rows = store.range_for_update(txn, "channel_post_metadata", &history_key, &end, 256)?;
        if rows.is_empty() {
            break;
        }
        for (key, encoded) in &rows {
            let record: ChannelPostMetadataRecord = decode_record(encoded)?;
            delete_post_activity_index(txn, store, &history_key, &record)?;
            store.delete(txn, "channel_post_metadata", key)?;
            if let Some(post_key) = identity_key_in_write(
                txn,
                store,
                "channel_post",
                &channel_post_identity(history_id, &record.post_id),
                false,
            )? {
                store.delete(txn, "identity_keys", &post_key)?;
            }
            changed = true;
        }
    }
    loop {
        let rows =
            store.range_for_update(txn, "channel_posts_by_activity", &history_key, &end, 256)?;
        if rows.is_empty() {
            break;
        }
        for (key, _) in &rows {
            store.delete(txn, "channel_posts_by_activity", key)?;
            changed = true;
        }
    }
    Ok(changed)
}

pub(super) fn record_channel_reply_activity_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    post_id: &str,
    newest_reply_created_at: &str,
) -> Result<(), StoreError> {
    update_channel_post_activity_in_write(txn, store, history_id, post_id, newest_reply_created_at)
}

pub(super) fn latest_channel_post_message_keys_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    limit: usize,
) -> Result<Vec<Vec<u8>>, StoreError> {
    let Some(history_key) = identity_key_in_read(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
    )?
    else {
        return Ok(Vec::new());
    };
    let Some(end) = prefix_successor(&history_key) else {
        return Ok(Vec::new());
    };
    let rows = store
        .range(
            txn,
            "channel_posts_by_activity",
            &history_key,
            &end,
            limit.clamp(1, 100),
        )?
        .into_iter()
        .map(|(_, message_key)| message_key)
        .collect::<Vec<_>>();
    Ok(rows)
}

fn channel_history_identity(history_id: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(history_id.len() + 1);
    bytes.extend_from_slice(POST_METADATA_PREFIX);
    push_string_component(&mut bytes, history_id);
    bytes
}

fn channel_post_identity(history_id: &str, post_id: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(history_id.len() + post_id.len() + 4);
    push_string_component(&mut bytes, history_id);
    push_string_component(&mut bytes, post_id);
    bytes
}

fn channel_history_key_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    create: bool,
) -> Result<Vec<u8>, StoreError> {
    identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
        create,
    )?
    .ok_or(StoreError::WriterClosed)
}

fn channel_post_metadata_key_in_write(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    post_id: &str,
    create: bool,
) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(mut key) = identity_key_in_write(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
        create,
    )?
    else {
        return Ok(None);
    };
    let Some(post_key) = identity_key_in_write(
        txn,
        store,
        "channel_post",
        &channel_post_identity(history_id, post_id),
        create,
    )?
    else {
        return Ok(None);
    };
    key.extend_from_slice(&post_key);
    Ok(Some(key))
}

fn channel_post_metadata_key_in_read(
    txn: &ReadTransaction<'_>,
    store: &LocalStore,
    history_id: &str,
    post_id: &str,
) -> Result<Option<Vec<u8>>, StoreError> {
    let Some(history_key) = identity_key_in_read(
        txn,
        store,
        "channel_history",
        &channel_history_identity(history_id),
    )?
    else {
        return Ok(None);
    };
    let Some(post_key) = identity_key_in_read(
        txn,
        store,
        "channel_post",
        &channel_post_identity(history_id, post_id),
    )?
    else {
        return Ok(None);
    };
    let mut key = history_key;
    key.extend_from_slice(&post_key);
    Ok(Some(key))
}

fn post_activity_key(history_key: &[u8], record: &ChannelPostMetadataRecord) -> Vec<u8> {
    let timestamp = chrono::DateTime::parse_from_rfc3339(&record.activity_at)
        .map(|datetime| datetime.timestamp_millis())
        .unwrap_or_default();
    let mut key = Vec::with_capacity(history_key.len() + 8 + record.post_id.len() + 2);
    key.extend_from_slice(history_key);
    key.extend_from_slice(&descending_i64(timestamp));
    let mut descending_post_id = Vec::with_capacity(record.post_id.len() + 2);
    push_string_component(&mut descending_post_id, &record.post_id);
    descending_post_id
        .iter_mut()
        .for_each(|byte| *byte = !*byte);
    key.extend_from_slice(&descending_post_id);
    key
}

fn delete_post_activity_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_key: &[u8],
    record: &ChannelPostMetadataRecord,
) -> Result<(), StoreError> {
    let key = post_activity_key(history_key, record);
    store.delete(txn, "channel_posts_by_activity", &key)?;
    Ok(())
}

fn put_post_activity_index(
    txn: &mut WriteTransaction<'_>,
    store: &LocalStore,
    history_key: &[u8],
    record: &ChannelPostMetadataRecord,
) -> Result<(), StoreError> {
    let key = post_activity_key(history_key, record);
    let message_key = identity_key_in_write(
        txn,
        store,
        "message_row",
        &message_row_identity(&record.history_id, &record.post_id),
        false,
    )?;
    let Some(message_key) = message_key else {
        return Ok(());
    };
    store.put(txn, "channel_posts_by_activity", &key, &message_key)?;
    Ok(())
}

fn message_row_identity(history_id: &str, post_id: &str) -> Vec<u8> {
    let mut identity = Vec::with_capacity(history_id.len() + post_id.len() + 4);
    push_string_component(&mut identity, history_id);
    push_string_component(&mut identity, post_id);
    identity
}

fn channel_post_activity_at(thread: &ChannelPostThread) -> &str {
    thread
        .replies
        .last()
        .map(|reply| reply.created_at.as_str())
        .unwrap_or(thread.post.created_at.as_str())
}
