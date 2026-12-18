# History pagination audit — 2026-12-16

## Observed architecture and causes

The GPUI dependency is pinned to 0.3.0. Its actual ListState implementation was inspected, including logical_scroll_top, scroll_px_offset_for_scrollbar, splice, remeasure_items and viewport_bounds.

Before this change, a scroll callback deferred a request to ChatView, which required both an index below 20 AND an offset within one viewport of the loaded beginning. It armed up to four follow-up requests. The backend launched a Tokio task with a selection generation and cancellation receiver. The application took the global history_sync mutex before reading local storage; that mutex also protects network history synchronization. The RocksDB read used spawn_blocking and the messages_by_chat_timestamp cursor index, but its API awaited cache-recency writes before returning. The UI then projected JSON, deduplicated incoming IDs, appended the page, sorted the entire bounded window, requested page-wide images and synchronized the virtual list.

This proves late triggering and avoidable serialization in the local path. It does not prove that every observed pause is caused by RocksDB. Existing JSON projection on the UI thread, metadata scans of cache-page records, remote latency and media work remain relevant.

## Changed pipeline

Scroll callback → deferred geometry observation → event-driven predictor → existing single-flight backend task → read-only indexed local projection without history_sync → eviction-gap check → return cached messages, or acquire history_sync and recheck before remote cursor advancement → existing persistence/dispatch → merge page and preserve stable anchor → GPUI virtual list.

The predictor starts at two viewports and adds measured upward velocity multiplied by smoothed request latency, capped at four viewports. Downward movement does not arm older history. Completion resets the position sample because prepend changes the coordinate origin. An upward gesture arms continuous prefetch: each completed page rechecks the viewport and immediately requests another while the loaded buffer remains inside the prefetch zone. It stops when enough older rows are available, the local/remote history is exhausted, an error occurs, or the chat changes. This also advances through empty pages returned while a remote cursor bridge reaches the visible timeline anchor. The parameters are engineering starting points, not a claim of optimal calibration on all hardware.

Messages are inserted immediately when ready; no extra decoded-page buffer is needed. The existing 40-message pages and 500-row sliding window remain. Pinned-message retention exceptions in the existing trimming policy remain. Tail trimming permits subsequent local forward pagination. Existing ListState splice and localized remeasurement preserve measured rows. The view captures a stable message projection key and offset inside the row, then resolves that key after prepend; index alone is not used as identity.

Incoming pages are sorted independently and merged with the existing ordered window by moving messages, without cloning or sorting the whole window. Deduplication uses the existing stable projection keys. The existing backend loading guards, cancellation receiver, page generation, selection generation and selected-chat identity prevent concurrent cursor duplication and stale-chat insertion. Remote commits continue using the serialized history path.

Read-only projection intentionally does not refresh persistent cache-recency metadata on each scroll page. Existing explicit cache-mutating APIs retain that behavior. This avoids a writer dependency but means merely viewing an old page does not renew its persistent LRU age; normal cache eviction/refill semantics still apply. This tradeoff requires validation during prolonged navigation under storage pressure.

Secondary resources for older pages are requested when a virtual row enters the mounted region, through deferred UI intents. A row-scoped keyed state prevents repeated work while mounted. Initial-history resource loading outside this older-page path still exists. The compact top indicator is shown only when the user reaches the first loaded row while a request remains pending. It is absolutely positioned and does not consume list height. Requests that finish before the user reaches that boundary stay visually silent.

## Instrumentation

The added diagnostics use the existing dev-profiling feature, which is disallowed in release builds, and its environment-controlled activation. No message bodies or chat IDs are added to these metrics.

- history.prefetch.proximity: distance, viewport, threshold, velocity, latency estimate, scroll-event source and boundary reached.
- history.prefetch.complete: request-to-UI completion latency.
- conversation.older_page_started / conversation.older_page_ready / conversation.older_page_failed: backend lifecycle and error code, without message IDs or bodies.
- history.local_page_checked, history.remote_sync_lock_wait / acquired, history.remote_request_started / response_received and history.remote_cursor_missing: distinguishes local pages, cursor exhaustion, sync-lock wait and provider response.
- history.read_worker_queue: queue delay for RocksDB read workers (covers all reads, not only history).
- history.local_projection / history.local_page: separate read-only and cache-mutating API spans.
- history.remote_page: remote request span.
- ui.chat.prepend_history: synchronous incremental UI insertion.
- Existing message_row, draw, text/layout/render spans and process sampler remain available.

A boundary proximity sample is not a count of unique stalls: multiple gestures at a stalled boundary generate multiple samples. No physical-pixel anchor error, dropped-frame counter or end-to-end stall percentile was established in this session.

## Validation

Automated tests cover prediction bounds and chat changes, latency sampling reset, stable message identity with a 17 px intra-row offset across prepend and tail eviction, remeasurement above the anchor, grouping/date/read-marker regressions, indexed pagination through 10,000 real RocksDB records with identical timestamps, and 300 expired cache messages evicted over three bounded transactions. Pages are bounded to 40, deterministic, nonduplicating and the read-only result IDs are compared to the previous cache-mutating path. The synthetic stores are isolated from the user account and removed after success.

On macOS the app was rebuilt, signed, reopened and scrolled through the existing conversation containing text, quotes, images and rich text. The user confirmed FortiClient VPN was connected. After raising the app window, Chat rendered the local conversation and its 50-message initial page. Four additional 50-message local pages completed across two captures: 156/194 ms and 247/227 ms, all with `has_more=true`. The UI scroll reached messages dated 1 December while retaining the visible message through prepends. In the first capture the discrete gestures reached `distance_px=0` before loading, so predictive lead was not demonstrated. The later capture likewise logged boundary hits. These app runs show local page retrieval and a stable visible position during this sample, but do not establish seamless behavior for continuous high-velocity scrolling.

The live run after the user confirmed VPN connectivity reached the older-history service route. In the same `load_older` operation the HTTP trace recorded status 200 responses of 60,635 bytes in 619 ms and 6,470 bytes in 424 ms. ChatSvc card recovery also ran for the older page. The UI callback nevertheless received `rows=0, has_more=true` after 1.326 s, and a later boundary attempt returned another empty page after 7.89 s. This confirms authenticated remote access, but not a usable local-to-remote transition. The current legacy-cursor fallback restarts ChatSvc at the latest page and skips one page when it cannot interpret a persisted Graph cursor; that can leave the fetched page newer than the timeline anchor. This is the leading explanation, not yet proven by per-message timestamp instrumentation.

To avoid returning a blank page when a bounded cursor bridge is needed, the interactive loader now allows up to three remote pages in one request, stopping as soon as rows older than the visible anchor appear. A service integration test covers a newer remote page followed by the page that crosses the anchor. Its first run is blocked before execution by concurrent Calendar UI compile errors (`on_mouse_down` argument mismatch, unavailable `overflow_y_scroll`, and missing `CalendarIntent::PrintCalendar`). The older integration test for a direct cursor had passed before the latest shared Calendar edits. The current app process is still the older binary, so it does not include this three-page adjustment.

The local bootstrap query took 14.49 seconds in the newer capture (versus 17.34 seconds in an earlier, uncontrolled run); startup latency remains unresolved. No Microsoft Teams original comparison was completed. Linux and Windows were not executed.

A macOS process sample placed the background `superior-rocksdb-writer` inside `maintain_message_cache → evict_expired_message_cache_pages → delete_message`, deleting search indexes. After reducing an earlier 5,000-message limit to 128, a later 3-second sample still showed roughly 70–95% of one logical CPU in this maintenance path, with RSS around 141–155 MB. This confirmed that a bounded transaction alone was not enough because each 128-row delete batch was expensive. The source now limits best-effort startup maintenance to 8 messages per transaction, delays its first run by 30 seconds, and spaces later transactions by 5 seconds; normal cache-budget eviction on writes retains its separate 128-message cap. The regression fixture was updated to assert each maintenance batch removes no more than 8 of 300 expired rows. The 8-row pacing has not yet been verified in a rebuilt live app.

First instrumented app sample (not a controlled before/after benchmark): scroll handler p50 0.0526 ms / p95 0.204 ms / max 0.204 ms (19 scopes); row construction p50 0.153 ms / p95 0.374 ms / max 3.24 ms (890 scopes); draw p50 10.2 ms / p95 18.0 ms / max 69.4 ms (121 scopes). These are Rust span busy times, not presentation frame times. No prepend scope completed in that sample, so those numbers cannot be presented as proof of seamless pagination. General read workers included p95 414 ms and max 15.6 s, spanning startup and other reads. CPU/RSS snapshots were not collected under equivalent workloads and cannot support an improvement claim.

Outstanding acceptance work: controlled real-app local long-history navigation, remote/offline simulations, resize/sidebar checks, realtime and rapid chat-switch races, memory/CPU/frame-time before/after comparison, separate serialization/shaping/media timings and original Teams observation. Predictive loading and the isolated local path are implemented; complete acceptance is not established.

## Local adapter measurements

The paired 10,000-record test passed in 108.82 seconds including fixture writes, validation and cleanup. Measured request latencies (microseconds) are from the earlier run before cache-maintenance batching:

| API | p50 | p95 | p99 | max |
| --- | ---: | ---: | ---: | ---: |
| Cache-mutating messages_before | 170075 | 191845 | 211380 | 224505 |
| Read-only messages_before_for_projection, before metadata-scan short circuit | 75763 | 86298 | 98764 | 100622 |
| Read-only messages_before_for_projection, after metadata-scan short circuit | 67638 | 72372 | 85352 | 153644 |

The read-only query runs after the corresponding cache-mutating query, so the comparison favors warm cache; this is not a randomized cold-disk benchmark or an end-to-end UI before/after measurement. Both APIs return exactly the same page IDs in the fixture. Skipping the cache page metadata traversal when the local page proves more rows exist reduced read-only p50 by 10.7% and p99 by 13.6% in this run. The fixture has plain messages with tied timestamps and does not represent rich media or storage-pressure eviction. Remaining local latency is substantial in this debug build and must not be described as instant.

Changed files for this work: ui/chat/history_prefetch.rs, ui/chat/mod.rs, ui/chat/message_timeline.rs, application/message_engine.rs, application/message_engine/sync.rs, app_backend_parts/backend_chats.rs, app_backend.rs, infrastructure/local/rocks_database.rs, infrastructure/local/rocks_database/messages.rs and this report. These files also contain preexisting worktree changes; their complete git diff is not attributable to this task.

The earlier run showed the provider policy banner. With VPN connected, the live trace now confirms HTTP 200 from the remote older-history route, but the page returned to the UI was empty; the cursor bridge is being bounded to three pages and has a regression test. The current app process is old and still showed about 96% CPU at the last process sample, before the source-only 8-row maintenance pacing was rebuilt and launched. The latest build and test attempts are blocked by concurrent Calendar UI compile errors: `SharedString`/`String` mismatches, `on_mouse_down` calls with the wrong arity, `overflow_y_scroll` not present in the pinned GPUI API, and missing `CalendarIntent::PrintCalendar`. Those unrelated live edits were left untouched. Earlier shared worktree edits also caused transient non-exhaustive `RealtimeCommand` / `AuthenticationIntent` matches; those were not changed by this pagination work.

Reproduction commands from crates/desktop:

```sh
cargo test --features test-support --bin superior-teams-desktop history_prefetch
cargo test --features test-support --bin superior-teams-desktop ui::chat::message_timeline::tests
cargo test --features test-support --bin superior-teams-desktop cursor_pages_ten_thousand -- --nocapture
cargo build --bin superior-teams-desktop --features dev-profiling
```

Launch the diagnostic binary/bundle with SUPERIOR_TEAMS_PROFILING=1 and SUPERIOR_TEAMS_PROFILE_LOG pointing at a local JSONL path. The 10,000-row test includes durable fixture writes and is intentionally much slower than its individual page reads. Plain debug adapter times should not be compared to an optimized release executable or to the provider's network latency.

Final source validation after the shared reconnection matches were completed: 2 predictor tests passed; the stable-anchor timeline test passed; the 10,000-record paired RocksDB test passed; the 300-row bounded cache-maintenance regression passed; `cargo check --features dev-profiling` passed. `git diff --check` passed. Workspace `cargo fmt --check` reports pre-existing formatting differences in unrelated `examples/memory_probe.rs` and `ui/chat/message_content_view.rs`; the shared worktree also contains unrelated pending changes. Existing compiler warnings remain. No cross-platform runtime validation or controlled CPU/RSS improvement is claimed.
