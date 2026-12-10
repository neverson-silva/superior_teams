# macOS profiling setup

This setup is for a later profiling session. It does not launch Superior Teams.

## Installed tools

- Xcode 27.2 with Instruments and `xcrun xctrace`.
- `footprint`, `vmmap`, `heap`, `leaks`, and `sample` from the selected Xcode toolchain.
- Qt 6.12.0 and the `qmlprofiler` capture utility.
- Qt Creator 21.0.0 to open and inspect QML profiler traces.

Useful Instruments templates present on this machine include Allocations, Leaks, Game Memory, Metal System Trace, and System Trace.

## Profiling build

`ui/Cargo.toml` now has a separate `profiling` profile: optimized like release, with Rust debug symbols and stripping disabled. `ui/scripts/build-profiling.sh` builds it with Rust/C++ frame pointers and enables Qt's QML debugging infrastructure through `QT_QML_DEBUG`. The script only compiles; it never runs the binary.

From `ui/`, build when ready:

```sh
./scripts/build-profiling.sh
```

The resulting executable is `ui/target/profiling/superior-teams-qt`. For a future QML capture, launch it with the loopback-only Qt debugger option:

```sh
./target/profiling/superior-teams-qt --qt-window -qmljsdebugger=port:3768,host:127.0.0.1
```

Then capture QML events from another terminal:

```sh
qmlprofiler --attach 127.0.0.1 --port 3768 --output /tmp/superior-teams.qmlprofiler
```

Open the resulting trace in Qt Creator. The QML debugger opens a local TCP listener, so profiling builds should be used only on this trusted machine and launched on loopback; never ship them.

## Instruments capture examples (for a later session)

The app binary can be launched under Instruments directly, avoiding attach restrictions. For example:

```sh
xcrun xctrace record --template Allocations --output /tmp/superior-teams-allocations.trace --launch -- ./target/profiling/superior-teams-qt --qt-window
```

For memory footprint and graphics, use the Game Memory or Metal System Trace template as appropriate. `footprint --pid <pid>` and `vmmap --summary <pid>` are point-in-time snapshots; keep dirty/resident/graphics categories distinct rather than adding overlapping totals.

## Measurement boundaries

Use an optimized profiling build with symbols, not the debug watcher build, for representative memory measurements. QML debugger and allocation tracing add overhead, so use them to locate code paths and object churn, then confirm final footprint in a separate run without QML debugging. Record sync start/end, post-sync stabilization, and idle windows separately. This file configures tools only; no capture has been started.
