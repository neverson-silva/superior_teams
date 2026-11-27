BEGIN IMMEDIATE;
ALTER TABLE channel_replies ADD COLUMN content_json TEXT NOT NULL DEFAULT '{}';

-- The media index now accepts both root messages and channel replies. Its
-- deletion triggers replace the original FK to messages on the two queues.
DROP TRIGGER IF EXISTS media_message_created_v2;
DROP TRIGGER IF EXISTS media_message_changed_v2;
DROP TRIGGER IF EXISTS media_message_created_v4;
DROP TRIGGER IF EXISTS media_message_changed_v4;
CREATE TABLE media_refs_v3 (
    chat_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    selector TEXT NOT NULL,
    resource_key TEXT NOT NULL REFERENCES media_resources(resource_key) ON DELETE CASCADE,
    PRIMARY KEY(chat_id,message_id,selector)
) WITHOUT ROWID;
INSERT INTO media_refs_v3 SELECT * FROM media_refs;
DROP TABLE media_refs;
ALTER TABLE media_refs_v3 RENAME TO media_refs;
CREATE INDEX media_ref_resource ON media_refs(resource_key);

CREATE TABLE media_dirty_v3 (
    chat_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    priority INTEGER NOT NULL,
    PRIMARY KEY(chat_id,message_id)
) WITHOUT ROWID;
INSERT INTO media_dirty_v3 SELECT * FROM media_dirty;
DROP TABLE media_dirty;
ALTER TABLE media_dirty_v3 RENAME TO media_dirty;
CREATE INDEX media_dirty_priority ON media_dirty(priority DESC);

CREATE INDEX channel_reply_media_source ON channel_replies('channel-reply:' || json_array(channel_history_id,parent_message_id),id);
CREATE VIEW media_message_inputs AS
    SELECT chat_id,id,content_json,reactions_json,delivery_state FROM messages
    UNION ALL
    SELECT 'channel-reply:' || json_array(channel_history_id,parent_message_id),id,content_json,reactions_json,delivery_state
    FROM channel_replies;

CREATE TRIGGER media_message_removed_v3 AFTER DELETE ON messages
BEGIN
    DELETE FROM media_dirty WHERE chat_id=old.chat_id AND message_id=old.id;
    DELETE FROM media_refs WHERE chat_id=old.chat_id AND message_id=old.id;
END;
CREATE TRIGGER media_reply_added_v3 AFTER INSERT ON channel_replies
WHEN new.delivery_state='sent' AND (
    instr(new.content_json,'"kind":"image"')>0 OR instr(new.reactions_json,'customContentId')>0
)
BEGIN
    INSERT INTO media_dirty VALUES (
        'channel-reply:' || json_array(new.channel_history_id,new.parent_message_id),new.id,
        coalesce(CAST(strftime('%s',new.created_at) AS INTEGER),0)
    ) ON CONFLICT(chat_id,message_id) DO UPDATE SET priority=excluded.priority;
END;
CREATE TRIGGER media_reply_changed_v3 AFTER UPDATE OF content_json,reactions_json,delivery_state ON channel_replies
WHEN (new.content_json<>old.content_json OR new.reactions_json<>old.reactions_json OR new.delivery_state<>old.delivery_state)
AND (instr(new.content_json,'"kind":"image"')>0 OR instr(old.content_json,'"kind":"image"')>0
     OR instr(new.reactions_json,'customContentId')>0 OR instr(old.reactions_json,'customContentId')>0)
BEGIN
    INSERT INTO media_dirty VALUES (
        'channel-reply:' || json_array(new.channel_history_id,new.parent_message_id),new.id,
        coalesce(CAST(strftime('%s',new.created_at) AS INTEGER),0)
    ) ON CONFLICT(chat_id,message_id) DO UPDATE SET priority=excluded.priority;
END;
CREATE TRIGGER media_reply_removed_v3 AFTER DELETE ON channel_replies
BEGIN
    DELETE FROM media_dirty WHERE chat_id='channel-reply:' || json_array(old.channel_history_id,old.parent_message_id) AND message_id=old.id;
    DELETE FROM media_refs WHERE chat_id='channel-reply:' || json_array(old.channel_history_id,old.parent_message_id) AND message_id=old.id;
END;
INSERT INTO app_metadata VALUES ('media_schema','3');
COMMIT;
