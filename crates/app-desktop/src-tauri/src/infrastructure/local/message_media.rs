use std::collections::HashSet;

use super::turso_adapter::{Connection, Error as DatabaseError, OptionalExtension, params};
use sha2::{Digest, Sha256};

use super::database::{Database, normalize_search_text};
use crate::{
    domain::{
        message::{Message, MessageReaction},
        message_content::{ImageSource, MessageBlock, MessageContent},
    },
    errors::AppError,
    infrastructure::remote::graph::{
        detected_image_type, recover_attachment_media, stable_message_image_identity,
    },
};

pub(super) fn migrate(connection: &Connection) -> Result<(), DatabaseError> {
    connection.execute_batch(include_str!("message_media_v1.sql"))?;
    let migrated = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='media_schema' AND value='3')",
        (),
        |row| row.get::<_, bool>(0),
    )?;
    if !migrated {
        connection.execute_batch(include_str!("message_media_v3.sql"))?;
        // Restore the root triggers with the new media_dirty table in place.
        connection.execute_batch(include_str!("message_media_v1.sql"))?;
    }
    let tx = connection.unchecked_transaction()?;
    if tx.execute(
        "INSERT INTO app_metadata VALUES ('media_emoji_recovery','3')
         ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE value<>excluded.value",
        (),
    )? > 0
    {
        tx.execute(
            "UPDATE media_resources SET next_attempt=0 WHERE hash IS NULL AND last_error IS NOT NULL
             AND resource_key IN (SELECT resource_key FROM media_refs WHERE selector=?1)",
            [digest(b"discover\0original-message")],
        )?;
    }
    tx.commit()?;
    Ok(())
}

#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaReference {
    pub chat_id: String,
    pub message_id: String,
    pub kind: String,
    pub value: String,
}

impl MediaReference {
    fn selector(&self) -> String {
        digest(format!("{}\0{}", self.kind, self.value).as_bytes())
    }

    fn resource(&self) -> String {
        digest(
            stable_message_image_identity(&self.chat_id, &self.message_id, &self.kind, &self.value)
                .as_bytes(),
        )
    }

    pub fn valid(&self) -> bool {
        !self.chat_id.is_empty()
            && self.chat_id.len() <= 512
            && !self.message_id.is_empty()
            && self.message_id.len() <= 512
            && !self.value.is_empty()
            && self.value.len() <= 4096
            && matches!(
                self.kind.as_str(),
                "hosted" | "teams" | "public" | "discover"
            )
            && ![&self.chat_id, &self.message_id, &self.value]
                .iter()
                .any(|field| field.chars().any(char::is_control))
    }
}

#[derive(Clone)]
pub(crate) struct MediaJob {
    pub epoch: String,
    pub key: String,
    pub reference: MediaReference,
    pub attempts: u32,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaReady {
    pub chat_id: String,
    pub message_id: String,
}

#[derive(Debug, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MediaStorageStats {
    pub resources: u64,
    pub pending: u64,
    pub failed: u64,
    pub bytes: u64,
    pub queued_messages: u64,
    pub backfill_cursor: i64,
    pub backfill_complete: bool,
}

fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn references(
    chat_id: &str,
    message_id: &str,
    content: &str,
    reactions: &str,
) -> Vec<MediaReference> {
    let content: MessageContent = serde_json::from_str(content).unwrap_or_default();
    let reactions: Vec<MessageReaction> = serde_json::from_str(reactions).unwrap_or_default();
    let sources = content
        .media_blocks()
        .filter_map(|block| match block {
            MessageBlock::Image {
                source: ImageSource::Hosted { id },
                ..
            } => Some(("hosted", id.as_str())),
            MessageBlock::Image {
                source: ImageSource::Teams { url },
                ..
            } => Some(("teams", url.as_str())),
            MessageBlock::Image {
                source: ImageSource::Public { url },
                ..
            } => Some(("public", url.as_str())),
            MessageBlock::Image {
                source: ImageSource::Unavailable,
                ..
            } if !chat_id.starts_with("channel:") && !chat_id.starts_with("channel-reply:") => {
                Some(("discover", "original-message"))
            }
            _ => None,
        })
        .chain(reactions.iter().filter_map(|reaction| {
            reaction
                .custom_content_id
                .as_deref()
                .map(|id| ("hosted", id))
        }));
    let mut seen = HashSet::new();
    sources
        .filter(|source| seen.insert(*source))
        .map(|(kind, value)| MediaReference {
            chat_id: chat_id.to_owned(),
            message_id: message_id.to_owned(),
            kind: kind.to_owned(),
            value: value.to_owned(),
        })
        .filter(MediaReference::valid)
        .collect()
}

fn report_refs(connection: &Connection, key: &str) -> Result<Vec<MediaReady>, DatabaseError> {
    let mut rows = connection.prepare_cached(
        "SELECT DISTINCT chat_id,message_id FROM media_refs WHERE resource_key=?1",
    )?;
    rows.query_map([key], |row| {
        Ok(MediaReady {
            chat_id: row.get(0)?,
            message_id: row.get(1)?,
        })
    })?
    .collect()
}

fn repair_sources<'a>(
    blocks: &mut [MessageBlock],
    sources: &mut impl Iterator<Item = &'a MessageBlock>,
) -> bool {
    let mut changed = false;
    for block in blocks {
        match block {
            MessageBlock::Image {
                source,
                alt,
                inline_emoji,
                ..
            } => {
                if let Some(MessageBlock::Image {
                    source: candidate,
                    alt: candidate_alt,
                    inline_emoji: candidate_emoji,
                    ..
                }) = sources.next()
                    && (!candidate_emoji
                        || alt.trim_matches(':') == candidate_alt.trim_matches(':'))
                {
                    if *candidate_emoji && !*inline_emoji {
                        *inline_emoji = true;
                        changed = true;
                    }
                    if matches!(source, ImageSource::Unavailable)
                        && !matches!(candidate, ImageSource::Unavailable)
                    {
                        *source = candidate.clone();
                        changed = true;
                    }
                }
            }
            MessageBlock::List { items, .. } => {
                for item in items {
                    changed |= repair_sources(&mut item.blocks, sources);
                }
            }
            _ => {}
        }
    }
    changed
}

impl Database {
    pub(crate) async fn missing_participant_photos(&self) -> Result<Vec<String>, AppError> {
        self.run(|connection| {
            let mut query = connection.prepare_cached(
                "SELECT DISTINCT p.user_id FROM (
                    SELECT lower(trim(json_extract(j.value,'$.userId'))) AS user_id
                    FROM conversations c, json_each(c.avatar_members_json) j
                    WHERE json_valid(c.avatar_members_json) AND j.type='object'
                 ) p LEFT JOIN profile_photos f ON f.user_id=p.user_id
                 WHERE length(p.user_id)=36 AND (f.user_id IS NULL OR (f.data_url IS NULL AND f.updated_at<unixepoch()-600))
                 ORDER BY p.user_id LIMIT 16",
            )?;
            Ok(query.query_map((), |row| row.get::<_,String>(0))?
                .collect::<Result<Vec<_>,_>>()?.into_iter().filter(|id| uuid::Uuid::parse_str(id).is_ok()).collect())
        }).await
    }

    pub(crate) async fn prepare_initial_chat_media(&self, chat_id: String) -> Result<(), AppError> {
        let chat = chat_id.clone();
        self.run(move |connection| {
            connection.execute(
                "INSERT OR IGNORE INTO media_dirty
                 SELECT chat_id,id,coalesce(CAST(strftime('%s',created_at) AS INTEGER),0)
                 FROM (SELECT chat_id,id,created_at,delivery_state,content_json,reactions_json FROM messages
                       WHERE chat_id=?1 ORDER BY created_at DESC,id DESC LIMIT 96) m
                 WHERE m.delivery_state='sent'
                   AND (instr(m.content_json,'\"kind\":\"image\"')>0 OR instr(m.content_json,'\"attachments\":[')>0 OR instr(m.reactions_json,'customContentId')>0)
                   AND NOT EXISTS(SELECT 1 FROM media_refs f WHERE f.chat_id=m.chat_id AND f.message_id=m.id)",
                [chat],
            )?;
            Ok(())
        }).await?;
        self.index_message_media(Some(chat_id)).await?;
        Ok(())
    }

    /// Index only a bounded batch. Backfill cursor and discovered work commit together.
    pub(crate) async fn index_message_media(
        &self,
        priority_chat: Option<String>,
    ) -> Result<Vec<MediaReady>, AppError> {
        self.run(move |connection| {
            let tx = connection.transaction()?;
            let account: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id')", (), |r| r.get(0))?;
            if !account { return Ok(Vec::new()); }
            tx.execute("INSERT OR IGNORE INTO app_metadata VALUES ('media_epoch',?1)", [uuid::Uuid::new_v4().to_string()])?;
            let cursor: Option<String> = tx.query_row("SELECT value FROM app_metadata WHERE key='media_scan_v4'", (), |r| r.get(0)).optional()?;
            if priority_chat.is_none() && cursor.as_deref() != Some("done") {
                let after = cursor.as_deref().and_then(|value| value.parse::<i64>().ok()).unwrap_or(0);
                let next: Option<i64> = tx.query_row(
                    "SELECT max(rowid) FROM (SELECT rowid FROM messages WHERE rowid>?1 ORDER BY rowid LIMIT 128)",
                    [after], |r| r.get(0),
                )?;
                if let Some(next) = next {
                    tx.execute(
                        "INSERT OR IGNORE INTO media_dirty SELECT chat_id,id,coalesce(CAST(strftime('%s',created_at) AS INTEGER),0)
                         FROM messages WHERE rowid>?1 AND rowid<=?2 AND delivery_state='sent'
                           AND (instr(content_json,'\"kind\":\"image\"')>0 OR instr(content_json,'\"attachments\":[')>0 OR instr(reactions_json,'customContentId')>0)",
                        params![after,next],
                    )?;
                }
                tx.execute("INSERT OR REPLACE INTO app_metadata VALUES ('media_scan_v4',?1)",
                    [next.map(|v| v.to_string()).unwrap_or_else(|| "done".to_owned())])?;
            }
            if priority_chat.is_none() {
                let replies: Option<String> = tx.query_row(
                    "SELECT value FROM app_metadata WHERE key='media_reply_scan_v3'", (), |row| row.get(0),
                ).optional()?;
                if replies.as_deref() != Some("done") {
                    let after = replies.as_deref().and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
                    let next: Option<i64> = tx.query_row(
                        "SELECT max(rowid) FROM (SELECT rowid FROM channel_replies WHERE rowid>?1 ORDER BY rowid LIMIT 128)",
                        [after], |row| row.get(0),
                    )?;
                    if let Some(next) = next {
                        tx.execute(
                            "INSERT OR IGNORE INTO media_dirty
                             SELECT 'channel-reply:' || json_array(channel_history_id,parent_message_id),id,coalesce(CAST(strftime('%s',created_at) AS INTEGER),0)
                             FROM channel_replies WHERE rowid>?1 AND rowid<=?2 AND delivery_state='sent'
                             AND (instr(content_json,'\"kind\":\"image\"')>0 OR instr(content_json,'\"attachments\":[')>0 OR instr(reactions_json,'customContentId')>0)",
                            params![after,next],
                        )?;
                    }
                    tx.execute("INSERT OR REPLACE INTO app_metadata VALUES ('media_reply_scan_v3',?1)",
                        [next.map(|v| v.to_string()).unwrap_or_else(|| "done".to_owned())])?;
                }
            }
            let rows = {
                let mut query = tx.prepare_cached(
                    "SELECT d.chat_id,d.message_id,m.content_json,m.reactions_json,m.delivery_state,d.priority
                     FROM media_dirty d JOIN media_message_inputs m ON m.chat_id=d.chat_id AND m.id=d.message_id
                     WHERE (?1 IS NULL OR d.chat_id=?1)
                     ORDER BY d.priority DESC LIMIT 96"
                )?;
                query.query_map([priority_chat], |row| Ok((
                    row.get::<_,String>(0)?, row.get::<_,String>(1)?, row.get::<_,String>(2)?,
                    row.get::<_,String>(3)?, row.get::<_,String>(4)?, row.get::<_,i64>(5)?,
                )))?.collect::<Result<Vec<_>,_>>()?
            };
            let mut ready = Vec::new();
            for (chat_id,message_id,mut content,reactions,state,priority) in rows {
                if state == "sent" && !chat_id.starts_with("channel-reply:")
                    && let Ok(mut existing) = serde_json::from_str::<MessageContent>(&content)
                    && !existing.attachments.is_empty()
                    && recover_attachment_media(&mut existing)
                    && let Ok(updated) = serde_json::to_string(&existing)
                {
                    tx.execute("UPDATE messages SET content_json=?1,search_content_json=?2 WHERE chat_id=?3 AND id=?4",params![updated,normalize_search_text(&updated),chat_id,message_id])?;
                    content = updated;
                }
                tx.execute("DELETE FROM media_refs WHERE chat_id=?1 AND message_id=?2", params![chat_id,message_id])?;
                let mut has_ready = false;
                if state == "sent" {
                    for reference in references(&chat_id, &message_id, &content, &reactions) {
                        let key = reference.resource();
                        tx.execute(
                            "INSERT INTO media_resources(resource_key,priority,created_at) VALUES (?1,?2,?3)
                             ON CONFLICT(resource_key) DO UPDATE SET priority=max(priority,excluded.priority)",
                            params![key, priority, now()],
                        )?;
                        tx.execute("INSERT INTO media_refs VALUES (?1,?2,?3,?4)", params![chat_id,message_id,reference.selector(),key])?;
                        has_ready |= tx.query_row("SELECT hash IS NOT NULL FROM media_resources WHERE resource_key=?1", [key], |row| row.get::<_,bool>(0))?;
                    }
                    if has_ready { ready.push(MediaReady { chat_id: chat_id.clone(), message_id: message_id.clone() }); }
                }
                tx.execute("DELETE FROM media_dirty WHERE chat_id=?1 AND message_id=?2", params![chat_id,message_id])?;
            }
            // Bounded cleanup also removes resources whose source message was deleted.
            tx.execute(
                "DELETE FROM media_resources WHERE resource_key IN (
                    SELECT r.resource_key FROM media_resources r WHERE NOT EXISTS
                    (SELECT 1 FROM media_refs f WHERE f.resource_key=r.resource_key) LIMIT 128
                )", (),
            )?;
            tx.execute(
                "DELETE FROM media_blobs WHERE hash IN (
                    SELECT b.hash FROM media_blobs b WHERE NOT EXISTS
                    (SELECT 1 FROM media_resources r WHERE r.hash=b.hash) LIMIT 128
                )", (),
            )?;
            tx.commit()?;
            Ok(ready)
        }).await
    }

    pub(crate) async fn next_media_job(&self) -> Result<Option<MediaJob>, AppError> {
        self.run(|connection| {
            let candidate = connection.query_row(
                "SELECT r.resource_key,r.attempts,f.chat_id,f.message_id,f.selector,m.content_json,m.reactions_json,
                        (SELECT value FROM app_metadata WHERE key='media_epoch')
                 FROM media_resources r JOIN media_refs f ON f.resource_key=r.resource_key
                 JOIN media_message_inputs m ON m.chat_id=f.chat_id AND m.id=f.message_id
                 WHERE r.hash IS NULL AND r.next_attempt<=?1 AND m.delivery_state='sent'
                   AND NOT EXISTS(SELECT 1 FROM media_dirty d WHERE d.chat_id=f.chat_id AND d.message_id=f.message_id)
                   AND EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id')
                 ORDER BY r.next_attempt,r.priority DESC LIMIT 1",
                [now()], |r| Ok((r.get::<_,String>(0)?,r.get::<_,u32>(1)?,r.get::<_,String>(2)?,
                    r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?,r.get::<_,String>(6)?,r.get::<_,String>(7)?)),
            ).optional()?;
            let Some((key, attempts, chat, message, selector, content, reactions, epoch)) = candidate else { return Ok(None) };
            let reference = references(&chat, &message, &content, &reactions).into_iter().find(|reference| reference.selector() == selector);
            Ok(reference.map(|reference| MediaJob { epoch, key, reference, attempts }))
        }).await
    }

    pub(crate) async fn repair_message_media_sources(
        &self,
        job: MediaJob,
        source: Message,
    ) -> Result<bool, AppError> {
        self.run(move |connection| {
            let chat = &job.reference.chat_id;
            let message = &job.reference.message_id;
            if source.chat_id != *chat || source.id != *message || source.delivery_state != "sent" {
                return Ok(false);
            }
            let original = connection.query_row(
                "SELECT body,content_json FROM messages WHERE chat_id=?1 AND id=?2 AND delivery_state='sent'
                 AND EXISTS(SELECT 1 FROM app_metadata WHERE key='media_epoch' AND value=?3)",
                params![chat,message,job.epoch],
                |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)),
            ).optional()?;
            let Some((body, json)) = original else { return Ok(false) };
            if !body.split_whitespace().eq(source.body.split_whitespace()) {
                return Ok(false);
            }
            let mut existing: MessageContent = serde_json::from_str(&json).unwrap_or_default();
            let original_count = existing.leaf_blocks().filter(|block| matches!(block, MessageBlock::Image {..})).count();
            let sources = source.content.leaf_blocks().filter(|block| matches!(block, MessageBlock::Image { .. })).collect::<Vec<_>>();
            if original_count != sources.len() { return Ok(false); }
            let changed = repair_sources(&mut existing.blocks, &mut sources.into_iter());
            if changed {
                let content = serde_json::to_string(&existing).map_err(|_| AppError::new("media_encode", "Não foi possível salvar as referências de imagem."))?;
                connection.execute("UPDATE messages SET content_json=?1,search_content_json=?2 WHERE chat_id=?3 AND id=?4", params![content,normalize_search_text(&content),chat,message])?;
            }
            Ok(changed)
        }).await
    }

    pub(crate) async fn persist_media(
        &self,
        job: MediaJob,
        bytes: Vec<u8>,
        mime: &'static str,
    ) -> Result<(Vec<MediaReady>, bool), AppError> {
        self.run(move |connection| {
            let tx = connection.transaction()?;
            let still_authorized: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM media_refs f JOIN media_message_inputs m ON m.chat_id=f.chat_id AND m.id=f.message_id
                   WHERE f.resource_key=?1 AND f.chat_id=?2 AND f.message_id=?3 AND f.selector=?4 AND m.delivery_state='sent'
                       AND NOT EXISTS(SELECT 1 FROM media_dirty d WHERE d.chat_id=f.chat_id AND d.message_id=f.message_id))
                   AND EXISTS(SELECT 1 FROM app_metadata WHERE key='media_epoch' AND value=?5)",
                params![job.key,job.reference.chat_id,job.reference.message_id,job.reference.selector(),job.epoch],
                |row| row.get(0),
            )?;
            if !still_authorized { return Ok((Vec::new(), false)); }
            let hash = digest(&bytes);
            let inserted = tx.execute("INSERT OR IGNORE INTO media_blobs(hash,mime,byte_len,bytes,created_at) VALUES (?1,?2,?3,?4,?5)", 
                params![hash,mime,bytes.len(),bytes,now()])?;
            tx.execute("UPDATE media_resources SET hash=?1,updated_at=?2,next_attempt=0,last_error=NULL WHERE resource_key=?3", params![hash,now(),job.key])?;
            let ready = report_refs(&tx, &job.key)?;
            tx.commit()?;
            Ok((ready, inserted == 0))
        }).await
    }

    pub(crate) async fn retry_media(
        &self,
        job: MediaJob,
        code: String,
        delay: i64,
    ) -> Result<(), AppError> {
        self.run(move |connection| {
            connection.execute(
                "UPDATE media_resources SET attempts=attempts+1,next_attempt=?1,last_error=?2
                 WHERE resource_key=?3 AND hash IS NULL AND EXISTS(SELECT 1 FROM app_metadata WHERE key='media_epoch' AND value=?4)",
                params![now().saturating_add(delay),code,job.key,job.epoch],
            )?;
            Ok(())
        }).await
    }

    pub(crate) async fn read_message_media(
        &self,
        reference: MediaReference,
        meta_only: bool,
    ) -> Result<Option<(String, Vec<u8>)>, AppError> {
        self.run(move |connection| {
            let thread = reference.chat_id.strip_prefix("channel-reply:")
                .and_then(|value| serde_json::from_str::<(String, String)>(value).ok());
            let (channel, parent) = thread.as_ref().map_or((None, None),
                |(channel, parent)| (Some(channel.as_str()), Some(parent.as_str())));
            let row = connection.prepare_cached(
                "SELECT r.hash,b.mime,b.byte_len,CASE WHEN ?4 THEN X'' ELSE b.bytes END
                 FROM media_refs f JOIN media_resources r ON r.resource_key=f.resource_key
                 LEFT JOIN media_blobs b ON b.hash=r.hash
                 WHERE f.chat_id=?1 AND f.message_id=?2 AND f.selector=?3 AND r.hash IS NOT NULL
                   AND EXISTS(SELECT 1 FROM app_metadata WHERE key='current_user_id')
                   AND CASE WHEN ?5 IS NULL THEN EXISTS(
                       SELECT 1 FROM messages WHERE chat_id=?1 AND id=?2 AND delivery_state='sent'
                   ) ELSE EXISTS(
                       SELECT 1 FROM channel_replies WHERE channel_history_id=?5 AND parent_message_id=?6
                       AND id=?2 AND delivery_state='sent'
                   ) END
                   AND NOT EXISTS(SELECT 1 FROM media_dirty d WHERE d.chat_id=f.chat_id AND d.message_id=f.message_id)",
            )?.query_row(
                params![reference.chat_id,reference.message_id,reference.selector(),meta_only,channel,parent],
                |r| Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<usize>>(2)?,r.get::<_,Option<Vec<u8>>>(3)?)),
            ).optional()?;
            let Some((hash,mime,size,bytes)) = row else { return Ok(None); };
            if let (Some(mime), Some(size), Some(bytes)) = (mime, size, bytes)
                && (meta_only || (bytes.len() == size && digest(&bytes) == hash
                    && detected_image_type(&bytes) == Some(mime.as_str())))
            {
                return Ok(Some((mime, bytes)));
            }
            let tx = connection.transaction()?;
            tx.execute("UPDATE media_resources SET hash=NULL,next_attempt=0,last_error='corrupt' WHERE hash=?1", [hash.as_str()])?;
            tx.execute("DELETE FROM media_blobs WHERE hash=?1", [hash.as_str()])?;
            tx.commit()?;
            Err(AppError::new("local_media_corrupt", "A cópia local da imagem está inválida."))
        }).await
    }

    pub(crate) async fn media_storage_stats(&self) -> Result<MediaStorageStats, AppError> {
        self.run(|connection| {
            let cursor: Option<String> = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='media_scan_v4'",
                    (),
                    |r| r.get(0),
                )
                .optional()?;
            Ok(MediaStorageStats {
                resources: connection.query_row(
                    "SELECT count(*) FROM media_resources WHERE hash IS NOT NULL",
                    (),
                    |r| r.get(0),
                )?,
                pending: connection.query_row(
                    "SELECT count(*) FROM media_resources WHERE hash IS NULL",
                    (),
                    |r| r.get(0),
                )?,
                failed: connection.query_row(
                    "SELECT count(*) FROM media_resources WHERE last_error IS NOT NULL",
                    (),
                    |r| r.get(0),
                )?,
                bytes: connection.query_row(
                    "SELECT coalesce(sum(byte_len),0) FROM media_blobs",
                    (),
                    |r| r.get(0),
                )?,
                queued_messages: connection.query_row(
                    "SELECT count(*) FROM media_dirty",
                    (),
                    |r| r.get(0),
                )?,
                backfill_cursor: cursor
                    .as_deref()
                    .and_then(|value| value.parse().ok())
                    .unwrap_or(0),
                backfill_complete: cursor.as_deref() == Some("done"),
            })
        })
        .await
    }
}
