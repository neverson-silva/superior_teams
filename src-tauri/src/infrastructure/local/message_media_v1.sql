CREATE TABLE IF NOT EXISTS media_blobs (
    hash TEXT PRIMARY KEY,
    mime TEXT NOT NULL,
    byte_len INTEGER NOT NULL,
    bytes BLOB NOT NULL,
    created_at INTEGER NOT NULL,
    CHECK (byte_len = length(bytes) AND byte_len BETWEEN 1 AND 8388608)
);
CREATE TABLE IF NOT EXISTS media_resources (
    resource_key TEXT PRIMARY KEY,
    hash TEXT REFERENCES media_blobs(hash),
    priority INTEGER NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0,
    next_attempt INTEGER NOT NULL DEFAULT 0,
    last_error TEXT,
    created_at INTEGER NOT NULL,
    updated_at INTEGER
);
CREATE INDEX IF NOT EXISTS media_pending ON media_resources(next_attempt,priority DESC) WHERE hash IS NULL;
CREATE INDEX IF NOT EXISTS media_resource_hash ON media_resources(hash);
CREATE TABLE IF NOT EXISTS media_refs (
    chat_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    selector TEXT NOT NULL,
    resource_key TEXT NOT NULL REFERENCES media_resources(resource_key) ON DELETE CASCADE,
    PRIMARY KEY(chat_id,message_id,selector),
    FOREIGN KEY(chat_id,message_id) REFERENCES messages(chat_id,id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS media_ref_resource ON media_refs(resource_key);
CREATE TABLE IF NOT EXISTS media_dirty (
    chat_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    priority INTEGER NOT NULL,
    PRIMARY KEY(chat_id,message_id),
    FOREIGN KEY(chat_id,message_id) REFERENCES messages(chat_id,id) ON DELETE CASCADE
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS media_dirty_priority ON media_dirty(priority DESC);
DROP TRIGGER IF EXISTS media_message_created_v1;
DROP TRIGGER IF EXISTS media_message_changed_v1;
DROP TRIGGER IF EXISTS media_message_created_v2;
DROP TRIGGER IF EXISTS media_message_changed_v2;
CREATE TRIGGER IF NOT EXISTS media_message_created_v4 AFTER INSERT ON messages
WHEN new.delivery_state='sent' AND (
    instr(new.content_json,'"kind":"image"')>0 OR instr(new.content_json,'"attachments":[')>0 OR instr(new.reactions_json,'customContentId')>0
)
BEGIN
    INSERT INTO media_dirty VALUES (new.chat_id,new.id,coalesce(CAST(strftime('%s',new.created_at) AS INTEGER),0))
    ON CONFLICT(chat_id,message_id) DO UPDATE SET priority=excluded.priority;
END;
CREATE TRIGGER IF NOT EXISTS media_message_changed_v4 AFTER UPDATE OF content_json,reactions_json,delivery_state ON messages
WHEN (new.content_json<>old.content_json OR new.reactions_json<>old.reactions_json OR new.delivery_state<>old.delivery_state)
AND (instr(new.content_json,'"kind":"image"')>0 OR instr(new.content_json,'"attachments":[')>0 OR instr(old.content_json,'"kind":"image"')>0 OR instr(old.content_json,'"attachments":[')>0
     OR instr(new.reactions_json,'customContentId')>0 OR instr(old.reactions_json,'customContentId')>0)
BEGIN
    INSERT INTO media_dirty VALUES (new.chat_id,new.id,coalesce(CAST(strftime('%s',new.created_at) AS INTEGER),0))
    ON CONFLICT(chat_id,message_id) DO UPDATE SET priority=excluded.priority;
END;
