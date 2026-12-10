use super::turso_adapter::Connection;

pub(super) fn migrate(connection: &Connection) -> Result<(), super::turso_adapter::Error> {
    connection.execute_batch(include_str!("message_media_v1.sql"))?;
    let migrated = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM app_metadata WHERE key='media_schema' AND value='3')",
        (),
        |row| row.get::<_, bool>(0),
    )?;
    if !migrated {
        connection.execute_batch(include_str!("message_media_v3.sql"))?;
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

fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}
