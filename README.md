# Superior Teams

Superior Teams is an unofficial, cross-platform desktop client for Microsoft Teams and an independent reimplementation of selected functionality. It is not affiliated with, sponsored by, or endorsed by Microsoft. Microsoft, Microsoft Teams, and related marks belong to their respective owners.

The primary application is written in Rust with GPUI and lives in [`crates/desktop`](crates/desktop/README.md). This repository also contains standalone native media crates.

## Project structure

| Path | Role |
| --- | --- |
| [`crates/desktop`](crates/desktop/) | Primary desktop app: native UI, application services, local persistence, Teams/Graph integrations and meeting coordination. |
| [`crates/native-media-engine`](crates/native-media-engine/) | Standalone Rust media I/O engine and platform adapters. |
| [`crates/native-media-effects`](crates/native-media-effects/) | Standalone audio/video effects SDK used by the desktop app. |

The media crates are works in progress. A platform adapter compiling does not mean every capability is complete or runtime-validated. See the [media overview](docs/media-engine/README.md), [platform checklist](docs/media-engine/PLATFORM_CHECKLIST.md), and [effects status](docs/native-media-effects/mvp-checklist.md).

## Architecture and data flow

The desktop app separates views, application workflows, domain types, and infrastructure. RocksDB is the durable local store; Graph and Teams services supply remote data and operations. The app coordinates persistence, remote synchronization, realtime events, and UI updates.

```mermaid
flowchart LR
    UI[Native views and user actions] --> APP[Application services]
    APP --> DOMAIN[Domain models and rules]
    APP --> LOCAL[Local persistence adapter]
    LOCAL --> DB[Per-account RocksDB]
    APP --> REMOTE[Remote adapters]
    REMOTE --> SERVICES[Microsoft Graph and Teams services]
    PUSH[Realtime events] --> APP
    APP --> UI
    APP --> MEDIA[Meeting and media coordination]
    MEDIA --> ENGINE[Native Media Engine]
    MEDIA --> EFFECTS[Native Media Effects]
    ENGINE --> OS[Operating-system media APIs]
```

### Local-first chat history

- Opening a conversation hydrates its available messages from the local database first. Remote reconciliation can continue in the background.
- Scrolling toward older history requests bounded pages from the local indexed store first. The UI prefetches while the user scrolls and preserves a message anchor when older rows are inserted.
- When local history is exhausted (or a cache gap requires it), the application proceeds through the remote history path, persists returned data, and publishes it to the UI.
- Realtime events are handled by application services, which update local state and publish the corresponding UI changes. RocksDB itself is not a realtime event source.

Local pagination, continuous prefetch, and anchor preservation are implemented. End-to-end validation of the local-to-remote cursor boundary and uninterrupted scrolling across all account/history states is still in progress; see the [history pagination audit](crates/desktop/docs/history-pagination.md).

For the persistence boundary and storage behavior, see [reactive persistence](crates/desktop/docs/reactive-persistence.md) and the [RocksDB adapter notes](crates/desktop/docs/rocksdb-adapter.md). For the wider app structure, see [Desktop architecture](crates/desktop/docs/architecture.md).

## Requirements

- Stable Rust **1.100.1 or newer** (`rustup update stable`).
- For hot reload only: [`dx` 0.7.10](https://github.com/DioxusLabs/dioxus/releases/tag/v0.7.10) available on `PATH`.
- Platform SDKs and system libraries required by GPUI and the native media adapters on your OS.

Run the following commands from the repository root.

## Development without hot reload

Start the primary desktop app:

```sh
./crates/desktop/dev
```

This is the default mode: it does not start a file watcher. On macOS it builds and opens the development `.app` bundle; on other supported targets the launcher uses `cargo run`. Cargo artifacts are shared in `crates/target` by default.

These options also run without a watcher:

```sh
./crates/desktop/dev --no-watch
./crates/desktop/dev --plain
```

The launcher enables `SUPERIOR_TROUTER_TRACE=1` by default. Disable that trace when you need a quieter run:

```sh
./crates/desktop/dev --no-trace
```

To see all launcher options:

```sh
./crates/desktop/dev --help
```

Without hot reload, restart the app after changing code.

## Development with GPUI hot reload

Install `dx` 0.7.10 and confirm it is on `PATH`:

```sh
dx --version
```

Then start the desktop watcher:

```sh
./crates/desktop/dev --watch
```

`--hot-reload` is an alias for `--watch`. The launcher starts `dx serve` with GPUI hot patching and uses the shared Cargo target directory. Changes inside a `Render::render` body can be patched into the running app. Changes to struct layout, initialization, or dependencies require a restart. The watcher requires the pinned `dx` 0.7.10 release; see the [desktop development notes](crates/desktop/README.md#hot-reload).

## Profiling the desktop app

The normal development launcher does not enable the profiling feature. Build and run a profiling session explicitly from the repository root:

```sh
CARGO_TARGET_DIR="$PWD/crates/target" \
SUPERIOR_TEAMS_PROFILE_LOG=/tmp/superior-teams-profile.jsonl \
SUPERIOR_TEAMS_GPU_TRACE_PATH=/tmp/superior-teams-gpu-trace.json \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --bin superior-teams-desktop --features dev-profiling
```

This debug-only mode records instrumented tracing spans and process samples to JSON Lines, plus a GPU frame trace when the graphics adapter supports timestamp queries. Collection starts automatically. `SUPERIOR_TEAMS_PROFILE_LOG` and `SUPERIOR_TEAMS_GPU_TRACE_PATH` choose output paths; without overrides, the JSONL goes to the system temporary directory and the GPU trace defaults to `target/superior-teams-profiling/gpu-trace.json` relative to the app's working directory.

Process samples use a 250 ms interval by default. Set `SUPERIOR_TEAMS_PROFILE_INTERVAL_MS` to a value from 100 to 10,000 ms to change it. Set `SUPERIOR_TEAMS_PROFILING=0` to disable collection in a profiling build. JSONL files rotate at 32 MiB and keep up to five previous parts. The instrumentation records selected lifecycle, UI, network, persistence, and process metrics; it does not record message bodies, tokens, or URLs. Profiling adds overhead, so use it to locate work and compare runs under the same build and workload.

For a heavier forensic capture with allocation events and Tokio task instrumentation, use `dev-profiling-full`:

```sh
RUSTFLAGS="--cfg tokio_unstable" \
CARGO_TARGET_DIR="$PWD/crates/target" \
SUPERIOR_TEAMS_PROFILE_LOG=/tmp/superior-teams-profile-full.jsonl \
SUPERIOR_TEAMS_TOKIO_CONSOLE=1 \
cargo run --manifest-path crates/desktop/Cargo.toml \
  --bin superior-teams-desktop --features dev-profiling-full
```

This mode has substantially more overhead and recompiles Tokio dependencies with the specified `RUSTFLAGS`. Tokio Console listens on `127.0.0.1:6669`; allocation profiling requires the Tracy viewer. Open the GPU trace JSON in [Perfetto](https://ui.perfetto.dev/). The [profiling guide](crates/desktop/docs/performance-profiling.md) describes individual instruments, limits, and optional capture modes.

## Linux media diagnostics

The repository's `hotplug-test.sh` script exercises camera recovery and monitor sharing in a Wayland session. Use `--help` for supported options:

```sh
./hotplug-test.sh --monitor
./hotplug-test.sh --camera
./hotplug-test.sh --all
```

These checks depend on local devices, desktop portals, permissions, and hardware. The [platform checklist](docs/media-engine/PLATFORM_CHECKLIST.md) tracks capability validation; a successful build alone does not establish runtime support.

## Further documentation

- [desktop app development](crates/desktop/README.md)
- [Desktop architecture](crates/desktop/docs/architecture.md)
- [Reactive local persistence](crates/desktop/docs/reactive-persistence.md)
- [History pagination](crates/desktop/docs/history-pagination.md)
- [Performance profiling](crates/desktop/docs/performance-profiling.md)
- [Media engine overview](docs/media-engine/README.md)
- [Third-party licenses and acknowledgements](third_party/licences.md)

## Acknowledgements

Thank you to the [Rusty Teams project](https://github.com/danieldaeschle/rusty-teams). It helped me understand parts of native Teams clients that I had not been able to figure out with the tools I had tried, and it was a major source of inspiration. Superior Teams is independently implemented; no Rusty Teams code was copied. More details are in [`third_party/licences.md`](third_party/licences.md).

## Third-party notices

Selected Microsoft Fluent System Icons are bundled with the app under the MIT license. The interface also uses Microsoft Fluent Design as a visual reference. See [`third_party/licences.md`](third_party/licences.md) for attribution and license details.
