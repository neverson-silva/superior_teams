use super::*;

impl Database {
    pub async fn cached_chat_sections(&self) -> Result<Option<Vec<ChatSection>>, AppError> {
        self.run(|connection| {
            let snapshot = connection
                .query_row(
                    "SELECT value FROM app_metadata WHERE key='chat_sections_snapshot'",
                    (),
                    |row| row.get::<_, String>(0),
                )
                .optional()?;
            snapshot
                .map(|value| {
                    serde_json::from_str(&value).map_err(|error| {
                        AppError::new("chat_sections_cache_invalid", error.to_string())
                    })
                })
                .transpose()
        })
        .await
    }

    pub async fn save_chat_sections(&self, sections: Vec<ChatSection>) -> Result<(), AppError> {
        self.run(move |connection| {
            let snapshot = serde_json::to_string(&sections)
                .map_err(|error| AppError::new("chat_sections_cache_encode", error.to_string()))?;
            connection.execute(
                "INSERT INTO app_metadata(key,value) VALUES('chat_sections_snapshot',?1)
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [snapshot.as_str()],
            )?;
            Ok(())
        })
        .await
    }
}
