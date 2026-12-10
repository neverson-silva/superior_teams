#!/bin/bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ui_dir="$(cd "$script_dir/.." && pwd)"
cd "$ui_dir"

# Keep native and Rust stack frames useful to Instruments. QT_QML_DEBUG is
# enabled only in this dedicated profiling build, never in normal dev/release.
export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C force-frame-pointers=yes"
export CXXFLAGS="${CXXFLAGS:+$CXXFLAGS }-O2 -g -fno-omit-frame-pointer -DQT_QML_DEBUG"

cargo build --profile profiling
