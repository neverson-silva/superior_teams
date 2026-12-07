# SuperiorTeams Video Effects

Standalone Rust crate for person segmentation, temporally stable matte refinement, and GPU background composition.

This crate is separate from both the Tauri application and `crates/native-media-engine`. Production dependencies will contain only effect-pipeline/runtime dependencies. Tauri can consume its public Rust API; the Native Media Engine remains responsible for native device/media I/O. Tests that need physical PC resources use the Native Media Engine only as a development dependency.

The architecture and non-negotiable constraints are in [AGENTS.md](AGENTS.md). The sequential implementation gates are in [ROADMAP.md](ROADMAP.md). No effect-processing implementation is included in this bootstrap.

## Current phase

- Rust library bootstrap and architecture boundaries.
- macOS is the first implementation target.
- Linux and Windows remain future native-adapter work; existing Native Media Engine adapters/evidence are preserved.
- Zero-copy is a required accelerated-path contract: native surfaces must not round-trip through CPU memory. Any unavoidable fallback must be visible and measured.
