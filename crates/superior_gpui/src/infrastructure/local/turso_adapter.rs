use std::{marker::PhantomData, path::Path, sync::Arc};

use tokio::runtime::Handle as RuntimeHandle;
use turso::{IntoParams, Value};

pub(crate) trait ToDbValue {
    fn to_db_value(&self) -> Value;
}

impl<T: ToDbValue + ?Sized> ToDbValue for &T {
    fn to_db_value(&self) -> Value {
        (*self).to_db_value()
    }
}

impl ToDbValue for str {
    fn to_db_value(&self) -> Value {
        Value::Text(self.to_owned())
    }
}

impl ToDbValue for String {
    fn to_db_value(&self) -> Value {
        Value::Text(self.clone())
    }
}

impl ToDbValue for bool {
    fn to_db_value(&self) -> Value {
        Value::Integer(i64::from(*self))
    }
}

macro_rules! integer_bindings {
    ($($ty:ty),* $(,)?) => {$ (
        impl ToDbValue for $ty {
            fn to_db_value(&self) -> Value { Value::Integer(*self as i64) }
        }
    )* };
}

integer_bindings!(i8, i16, i32, i64, u8, u16, u32, usize);

impl ToDbValue for u64 {
    fn to_db_value(&self) -> Value {
        Value::Integer((*self).min(i64::MAX as u64) as i64)
    }
}

impl ToDbValue for f32 {
    fn to_db_value(&self) -> Value {
        Value::Real(*self as f64)
    }
}

impl ToDbValue for f64 {
    fn to_db_value(&self) -> Value {
        Value::Real(*self)
    }
}

impl ToDbValue for Value {
    fn to_db_value(&self) -> Value {
        self.clone()
    }
}

impl ToDbValue for Vec<u8> {
    fn to_db_value(&self) -> Value {
        Value::Blob(self.clone())
    }
}

impl ToDbValue for [u8] {
    fn to_db_value(&self) -> Value {
        Value::Blob(self.to_vec())
    }
}

impl<T: ToDbValue> ToDbValue for Option<T> {
    fn to_db_value(&self) -> Value {
        self.as_ref().map_or(Value::Null, ToDbValue::to_db_value)
    }
}

macro_rules! params {
    ($($param:expr),* $(,)?) => {
        vec![$($crate::infrastructure::local::turso_adapter::ToDbValue::to_db_value(&$param)),*]
    };
}

pub(crate) use params;

pub(crate) type Error = turso::Error;
pub(crate) type Result<T> = std::result::Result<T, Error>;

// Trouter sync can import many message pages in a short startup window. Keep
// more FTS segments between write-path merges so indexing does less repeated
// compaction work while preserving searchable segments during the import.
const FTS_MERGE_THRESHOLD: i64 = 128;

#[derive(Clone)]
pub(crate) struct Connection {
    inner: turso::Connection,
    runtime: RuntimeHandle,
}

impl Connection {
    pub(crate) fn open(path: impl AsRef<Path>, runtime: RuntimeHandle) -> Result<Self> {
        let path = path.as_ref().to_string_lossy().into_owned();
        // Database::open runs its complete synchronous bootstrap on a dedicated
        // OS thread, so this block_on never runs on an async runtime worker.
        let database = runtime.block_on(
            turso::Builder::new_local(&path)
                .experimental_index_method(true)
                .build(),
        )?;
        let inner = database.connect()?;
        let connection = Self { inner, runtime };
        connection.execute_batch(&format!(
            "PRAGMA fts_merge_threshold = {FTS_MERGE_THRESHOLD};"
        ))?;
        Ok(connection)
    }

    pub(crate) fn execute<P: IntoParams>(&self, sql: &str, params: P) -> Result<usize> {
        let changed = self.runtime.block_on(self.inner.execute(sql, params))?;
        usize::try_from(changed)
            .map_err(|_| Error::Misuse("affected row count exceeds usize".into()))
    }

    pub(crate) fn execute_batch(&self, sql: &str) -> Result<()> {
        self.runtime.block_on(self.inner.execute_batch(sql))
    }

    pub(crate) fn prepare(&self, sql: &str) -> Result<Statement> {
        Ok(Statement {
            connection: self.clone(),
            sql: Arc::from(sql),
        })
    }

    pub(crate) fn prepare_cached(&self, sql: &str) -> Result<Statement> {
        // Turso compiles statements in-engine. Keep the call-site contract while
        // leaving statement caching to that engine rather than retaining Rust rows.
        self.prepare(sql)
    }

    pub(crate) fn query_row<P, F, T>(&self, sql: &str, params: P, map: F) -> Result<T>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T>,
    {
        self.prepare(sql)?.query_row(params, map)
    }

    pub(crate) fn transaction(&mut self) -> Result<Transaction<'_>> {
        self.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Transaction::new(self))
    }

    pub(crate) fn unchecked_transaction(&self) -> Result<Transaction<'_>> {
        self.execute_batch("BEGIN IMMEDIATE")?;
        Ok(Transaction::new(self))
    }
}

pub(crate) struct Transaction<'connection> {
    connection: &'connection Connection,
    finished: bool,
    _not_send_across_connection_lifetime: PhantomData<&'connection Connection>,
}

impl<'connection> Transaction<'connection> {
    fn new(connection: &'connection Connection) -> Self {
        Self {
            connection,
            finished: false,
            _not_send_across_connection_lifetime: PhantomData,
        }
    }

    pub(crate) fn execute<P: IntoParams>(&self, sql: &str, params: P) -> Result<usize> {
        self.connection.execute(sql, params)
    }

    pub(crate) fn prepare_cached(&self, sql: &str) -> Result<Statement> {
        self.connection.prepare_cached(sql)
    }

    pub(crate) fn query_row<P, F, T>(&self, sql: &str, params: P, map: F) -> Result<T>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T>,
    {
        self.connection.query_row(sql, params, map)
    }

    pub(crate) fn commit(mut self) -> Result<()> {
        self.connection.execute_batch("COMMIT")?;
        self.finished = true;
        Ok(())
    }
}

impl std::ops::Deref for Transaction<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.connection
    }
}

impl Drop for Transaction<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
    }
}

pub(crate) struct Statement {
    connection: Connection,
    sql: Arc<str>,
}

impl Statement {
    pub(crate) fn query_row<P, F, T>(&mut self, params: P, map: F) -> Result<T>
    where
        P: IntoParams,
        F: FnOnce(&Row) -> Result<T>,
    {
        let mut rows = self
            .connection
            .runtime
            .block_on(self.connection.inner.query(&self.sql, params))?;
        let first = match self.connection.runtime.block_on(rows.next())? {
            Some(row) => Row::from_turso(row)?,
            None => return Err(Error::QueryReturnedNoRows),
        };
        // A Turso connection remains busy until a result cursor reaches EOF.
        // Drain the tail before returning, even though query_row maps only row 0.
        while self.connection.runtime.block_on(rows.next())?.is_some() {}
        map(&first)
    }

    pub(crate) fn query_map<P, F, T>(&mut self, params: P, mut map: F) -> Result<MappedRows<T>>
    where
        P: IntoParams,
        F: FnMut(&Row) -> Result<T>,
    {
        let mut rows = self
            .connection
            .runtime
            .block_on(self.connection.inner.query(&self.sql, params))?;
        let mut mapped = Vec::new();
        while let Some(row) = self.connection.runtime.block_on(rows.next())? {
            let row = Row::from_turso(row)?;
            mapped.push(map(&row));
        }
        Ok(MappedRows(mapped.into_iter()))
    }
}

pub(crate) struct MappedRows<T>(std::vec::IntoIter<Result<T>>);

impl<T> Iterator for MappedRows<T> {
    type Item = Result<T>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

#[derive(Debug)]
pub(crate) struct Row(Vec<Value>);

impl Row {
    fn from_turso(row: turso::Row) -> Result<Self> {
        let mut values = Vec::with_capacity(row.column_count());
        for index in 0..row.column_count() {
            values.push(row.get_value(index)?);
        }
        Ok(Self(values))
    }

    pub(crate) fn get<I, T>(&self, index: I) -> Result<T>
    where
        I: RowIndex,
        T: FromValue,
    {
        let index = index.to_index()?;
        let value = self.0.get(index).ok_or_else(|| {
            Error::Misuse(format!(
                "column index {index} out of bounds (row has {} columns)",
                self.0.len()
            ))
        })?;
        T::from_value(value)
    }
}

pub(crate) trait RowIndex {
    fn to_index(self) -> Result<usize>;
}

impl RowIndex for usize {
    fn to_index(self) -> Result<usize> {
        Ok(self)
    }
}

pub(crate) trait FromValue: Sized {
    fn from_value(value: &Value) -> Result<Self>;
}

impl FromValue for String {
    fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::Text(value) => Ok(value.clone()),
            _ => Err(conversion_error("TEXT", value)),
        }
    }
}

impl FromValue for i64 {
    fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::Integer(value) => Ok(*value),
            _ => Err(conversion_error("INTEGER", value)),
        }
    }
}

macro_rules! integer_row_conversions {
    ($($ty:ty),* $(,)?) => {
        $(
            impl FromValue for $ty {
                fn from_value(value: &Value) -> Result<Self> {
                    match value {
                        Value::Integer(value) => <$ty>::try_from(*value)
                            .map_err(|_| conversion_error(stringify!($ty), &value_ref(value))),
                        _ => Err(conversion_error(stringify!($ty), value)),
                    }
                }
            }
        )*
    };
}

fn value_ref(value: &i64) -> Value {
    Value::Integer(*value)
}

integer_row_conversions!(u32, u64, usize);

impl FromValue for bool {
    fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::Integer(0) => Ok(false),
            Value::Integer(1) => Ok(true),
            _ => Err(conversion_error("BOOLEAN (0 or 1)", value)),
        }
    }
}

impl FromValue for Vec<u8> {
    fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::Blob(value) => Ok(value.clone()),
            _ => Err(conversion_error("BLOB", value)),
        }
    }
}

impl FromValue for f64 {
    fn from_value(value: &Value) -> Result<Self> {
        match value {
            Value::Real(value) => Ok(*value),
            Value::Integer(value) => Ok(*value as f64),
            _ => Err(conversion_error("REAL", value)),
        }
    }
}

impl<T: FromValue> FromValue for Option<T> {
    fn from_value(value: &Value) -> Result<Self> {
        if matches!(value, Value::Null) {
            Ok(None)
        } else {
            T::from_value(value).map(Some)
        }
    }
}

fn conversion_error(expected: &str, value: &Value) -> Error {
    Error::ConversionFailure(format!("expected {expected}, got {value:?}"))
}

pub(crate) trait OptionalExtension<T> {
    fn optional(self) -> Result<Option<T>>;
}

impl<T> OptionalExtension<T> for Result<T> {
    fn optional(self) -> Result<Option<T>> {
        match self {
            Ok(value) => Ok(Some(value)),
            Err(Error::QueryReturnedNoRows) => Ok(None),
            Err(error) => Err(error),
        }
    }
}
