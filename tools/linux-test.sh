#!/usr/bin/env bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
export CARGO_TARGET_DIR="$ROOT/target-linux"
export RAYS_ALLOW_SKIP=1
export RAYS_SLOW=1
export PATH=/usr/local/cargo/bin:$PATH
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/tmp/pxui-runtime}
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json
weston --backend=headless --socket=pxui --idle-time=0 &
WESTON=$!
cleanup() { kill "$WESTON" 2>/dev/null || true; }
trap cleanup EXIT
export WAYLAND_DISPLAY=pxui
sleep 1
cd "$ROOT"
cargo check -p pxui_host -p pxui_wayland -p ogpu_vulkan -p pxui_render -p pxui_gallery
cargo t -p pxui_host
cargo t -p pxui_wayland
cargo t -p ogpu_vulkan
cargo t -p pxui_render
cargo t -p pxui_gallery --test linux_host_spike
