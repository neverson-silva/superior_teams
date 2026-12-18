#!/bin/sh
set -eu

crate_dir=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$crate_dir"
cargo build --bin superior-teams-desktop
"$crate_dir/packaging/generate-macos-icon.sh"
metadata=$(cargo metadata --no-deps --format-version 1)
target_dir=$(printf '%s' "$metadata" | python3 -c 'import json, sys; print(json.load(sys.stdin)["target_directory"])')
bundle="$target_dir/Superior Teams.app"
contents="$bundle/Contents"
mkdir -p "$contents/MacOS" "$contents/Resources"
cp "$crate_dir/Info.plist" "$contents/Info.plist"
cp "$target_dir/debug/superior-teams-desktop" "$contents/MacOS/superior-teams-desktop"
icon_build_dir=$(mktemp -d "${TMPDIR:-/tmp}/superior-teams-icon.XXXXXX")
trap 'rm -rf "$icon_build_dir"' EXIT HUP INT TERM
xcrun actool "$crate_dir/assets/SuperiorTeams.icon" \
    --compile "$icon_build_dir" \
    --platform macosx \
    --minimum-deployment-target 26.0 \
    --app-icon SuperiorTeams \
    --include-all-app-icons \
    --enable-on-demand-resources NO \
    --development-region en \
    --target-device mac \
    --output-format human-readable-text \
    --notices --warnings \
    --output-partial-info-plist "$icon_build_dir/partial-info.plist"
cp "$icon_build_dir/Assets.car" "$contents/Resources/Assets.car"
cp "$icon_build_dir/SuperiorTeams.icns" "$contents/Resources/icon.icns"
rm -rf "$icon_build_dir"
codesign --force --sign - "$bundle"
if [ -t 0 ] && [ -t 1 ]; then
    stdout_path=$(tty 2>/dev/null || printf '%s' "$target_dir/superior-teams-desktop.stdout.log")
else
    stdout_path="$target_dir/superior-teams-desktop.stdout.log"
fi
if [ -t 2 ]; then
    stderr_path="$stdout_path"
else
    stderr_path="$target_dir/superior-teams-desktop.stderr.log"
fi

exec /usr/bin/open -W \
    --stdout "$stdout_path" --stderr "$stderr_path" \
    --env "RUST_BACKTRACE=${RUST_BACKTRACE:-0}" \
    --env "SUPERIOR_TROUTER_TRACE=${SUPERIOR_TROUTER_TRACE:-0}" \
    --env "SUPERIOR_MEETING_TRACE=${SUPERIOR_MEETING_TRACE:-0}" \
    --env "SUPERIOR_TEAMS_STARTUP_TRACE=${SUPERIOR_TEAMS_STARTUP_TRACE:-0}" \
    "$bundle" --args "$@"
