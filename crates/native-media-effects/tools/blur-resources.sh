#!/bin/bash
# Sample a development process without blocking the capture or render thread.
set -eu
[[ ${SUPERIOR_BLUR_TRACE:-} == 1 && ${1:-} =~ ^[1-9][0-9]*$ ]] || {
    echo 'usage: SUPERIOR_BLUR_TRACE=1 bash tools/blur-resources.sh PID' >&2
    exit 2
}
target=$1
command -v pidstat >/dev/null
gpu_monitor=
cleanup() {
    if [[ -n $gpu_monitor ]]; then
        kill "$gpu_monitor" 2>/dev/null || true
        wait "$gpu_monitor" 2>/dev/null || true
    fi
}
trap cleanup EXIT
if command -v nvidia-smi >/dev/null; then
    # pmon reports per-PID SM utilization and framebuffer memory on supported drivers.
    nvidia-smi pmon -s um -d 1 > >(awk -v pid="$target" '/^#/ || $2==pid {print; fflush()}') &
    gpu_monitor=$!
else
    echo 'NVIDIA process counters unavailable' >&2
fi
while kill -0 "$target" 2>/dev/null; do
    pidstat -h -u -r -p "$target" 1 1
done
