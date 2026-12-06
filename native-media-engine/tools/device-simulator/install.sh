#!/bin/sh
set -eu

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
INSTALL_DIR="$HOME/Library/Application Support/SuperiorTeams/device-simulator"
BIN_DIR=${DEVICE_SIMULATOR_BIN_DIR:-/opt/homebrew/bin}
BIN_PATH="$BIN_DIR/device-simulator"

if ! command -v swiftc >/dev/null 2>&1; then
    echo "swiftc não encontrado; instale as Command Line Tools do Xcode." >&2
    exit 1
fi
mkdir -p "$INSTALL_DIR" "$BIN_DIR"
swiftc -O -framework AVFoundation -framework CoreGraphics -framework Foundation \
    -o "$INSTALL_DIR/device-simulator" "$SCRIPT_DIR/device-simulator.swift"
chmod 755 "$INSTALL_DIR/device-simulator"
ln -sfn "$INSTALL_DIR/device-simulator" "$BIN_PATH"

echo "Instalado: $BIN_PATH"
echo "Binário:   $INSTALL_DIR/device-simulator"
echo "Execute:   device-simulator doctor"
