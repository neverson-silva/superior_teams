#!/bin/sh
set -eu

engine_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cargo build --manifest-path "$engine_dir/Cargo.toml" -p superiorteams-media-engine-lab

app="$engine_dir/target/debug/MediaEngineLab.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS"
cp "$engine_dir/target/debug/media-engine-lab" "$contents/MacOS/media-engine-lab"
cp "$engine_dir/crates/media-engine-lab/macos/Info.plist" "$contents/Info.plist"

/usr/bin/codesign --force --sign - \
	--entitlements "$engine_dir/crates/media-engine-lab/macos/Entitlements.plist" \
	"$app"

exec /usr/bin/open -W -n \
	--stdout "$engine_dir/target/debug/media-engine-lab.stdout.log" \
	--stderr "$engine_dir/target/debug/media-engine-lab.stderr.log" \
	"$app" --args "$@"
