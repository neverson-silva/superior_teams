use super::*;

impl Database {
    pub async fn cached_presence(
        &self,
        user_ids: Vec<String>,
        max_age_ms: u64,
    ) -> Result<Vec<CachedPresence>, AppError> {
        self.run_named("cached_presence", move |connection| {
            let account_id = connection.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'",
                (),
                |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id else { return Ok(Vec::new()) };
            let mut wanted = user_ids.into_iter().map(|id| normalize_presence_id(&id)).filter(|id| !id.is_empty()).collect::<Vec<_>>();
            wanted.sort_unstable();
            wanted.dedup();
            if wanted.is_empty() { return Ok(Vec::new()) }
            let cutoff = (chrono::Utc::now().timestamp_millis().max(0) as u64).saturating_sub(max_age_ms);
            let mut result = Vec::new();
            // SQLite builds impose a finite bind-variable limit. Chunk only
            // the requested identities and let SQL filter before rows cross
            // into Rust; never scan/materialize the account's whole cache.
            for ids in wanted.chunks(400) {
                let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT user_id,availability,activity,out_of_office,observed_at,last_seen_at FROM presence_snapshots
                     WHERE account_id=?1 AND observed_at>=?2 AND user_id IN ({placeholders})"
                );
                let mut values = Vec::with_capacity(ids.len() + 2);
                values.push(Value::Text(account_id.clone()));
                values.push(Value::Integer(cutoff.min(i64::MAX as u64) as i64));
                values.extend(ids.iter().cloned().map(Value::Text));
                let mut statement = connection.prepare(&sql)?;
                let rows = statement.query_map(params_from_iter(values), |row| Ok(CachedPresence {
                    user_id: row.get(0)?, availability: row.get(1)?, activity: row.get(2)?,
                    out_of_office: row.get::<_, i64>(3)? != 0, observed_at: row.get::<_, i64>(4)?.max(0) as u64,
                    last_seen_at: row.get::<_, Option<i64>>(5)?.map(|value| value.max(0) as u64),
                }))?;
                result.extend(rows.collect::<Result<Vec<_>, _>>()?);
            }
            Ok(result)
        }).await
    }

    pub async fn save_presence(&self, snapshots: Vec<CachedPresence>) -> Result<(), AppError> {
        self.run_named("save_presence", move |connection| {
            let transaction = connection.transaction()?;
            let account_id = transaction.query_row(
                "SELECT value FROM app_metadata WHERE key='current_user_id'", (), |row| row.get::<_, String>(0),
            ).optional()?;
            let Some(account_id) = account_id else { return Ok(()) };
            for snapshot in snapshots {
                let user_id = normalize_presence_id(&snapshot.user_id);
                if user_id.is_empty() { continue; }
                transaction.execute(
                    "INSERT INTO presence_snapshots(account_id,user_id,availability,activity,out_of_office,observed_at,last_seen_at) VALUES(?1,?2,?3,?4,?5,?6,?7)
                     ON CONFLICT(account_id,user_id) DO UPDATE SET availability=excluded.availability,activity=excluded.activity,out_of_office=excluded.out_of_office,observed_at=excluded.observed_at,last_seen_at=COALESCE(excluded.last_seen_at,presence_snapshots.last_seen_at)
                     WHERE excluded.observed_at >= presence_snapshots.observed_at
                       AND (lower(trim(excluded.availability)) NOT IN ('', 'unknown', 'presenceunknown')
                            OR lower(trim(presence_snapshots.availability)) IN ('', 'unknown', 'presenceunknown'))",
                    params![account_id, user_id, snapshot.availability, snapshot.activity, snapshot.out_of_office as i64, snapshot.observed_at as i64, snapshot.last_seen_at.map(|value| value.min(i64::MAX as u64) as i64)],
                )?;
            }
            let stale_before = chrono::Utc::now().timestamp_millis().max(0) - 14 * 24 * 60 * 60 * 1000;
            transaction.execute("DELETE FROM presence_snapshots WHERE observed_at < ?1", [stale_before])?;
            transaction.commit()?;
            Ok(())
        }).await
    }
}
