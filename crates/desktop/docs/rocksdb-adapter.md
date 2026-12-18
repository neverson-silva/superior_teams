# RocksDB local adapter

## Design references

- The last LMDB commit is the architecture reference.
- Current `HEAD` is the functional reference; later chat, calendar, media,
  realtime, and account behavior stays in the application.
- RocksDB is the replacement storage implementation behind the existing
  `Database` contract.

The app adapter lives in `src/infrastructure/local/rocks_database.rs`. The
low-level `superior-local-persistence` crate owns RocksDB options, snapshots,
transactions, the bounded FIFO writer, record encoding, and namespace ranges.
Repositories and application services continue to use the existing domain
operations through `Database`.

The adapter keeps the application-owned change revision used by selected-chat
and unread projections. RocksDB does not publish row streams or trigger a
generic table reducer. The application emits the changes associated with each
use case.

## Account storage

The account path is `account-<sha256(account-id)>.rocksdb` under the app's local
data directory. RocksDB opens that path directly on a blocking worker. It does
not search for, inspect, open, copy, import, or remove sibling `.ddb`, `.lmdb`,
or `.db` files.

The RocksDB store starts as a fresh local cache. Normal app sync and read paths
populate it during use. Existing local database files are intentionally left
alone and ignored.

## Writer and bounded work

Writes are serialized through a bounded FIFO actor in the persistence crate.
Each transaction has a mutation-count and byte ceiling. Large app operations
use their existing staged/page-based paths; their visible cursor or projection
is committed with the final stage.

The adapter uses RocksDB snapshots for reads and an in-memory mutation overlay
for read-your-writes. Range reads now seek only the matching ordered overlay
interval instead of scanning every pending mutation in the transaction.

## Platform and validation scope

The current implementation was compiled and exercised on macOS arm64. Linux,
Windows, and macOS Intel builds still need platform validation. Runtime startup
and account-opening performance must be profiled in the normal app build; a
storage microbenchmark or storage adapter test does not establish end-to-end
startup latency.
