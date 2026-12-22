#!/usr/bin/env bash
# Ubuntu 24.04 dev container for Linux Vulkan/Wayland builds (colima or native Docker).
# Only manages the fixed name ap-native-linux; never touches other containers.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NAME=ap-native-linux
IMAGE=ubuntu:24.04
export CARGO_TARGET_DIR="$ROOT/target-linux"

if ! command -v docker >/dev/null; then
  echo "linux-container: docker not found" >&2
  exit 1
fi

container_running() {
  docker inspect -f '{{.State.Running}}' "$NAME" 2>/dev/null | grep -q true
}

container_exists() {
  docker inspect "$NAME" >/dev/null 2>&1
}

create() {
  if container_exists; then
    echo "linux-container: $NAME already exists"
    return 0
  fi
  docker create -it --name "$NAME" -v "$ROOT:$ROOT" -w "$ROOT" "$IMAGE" bash
  echo "linux-container: created $NAME (mount $ROOT)"
}

provision() {
  docker exec -w "$ROOT" "$NAME" bash -lc '
    set -euo pipefail
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y --no-install-recommends \
      build-essential pkg-config curl ca-certificates git dbus-daemon \
      libvulkan-dev mesa-vulkan-drivers vulkan-tools \
      glslang-tools spirv-tools vulkan-validationlayers \
      libwayland-dev wayland-protocols libdbus-1-dev libxkbcommon-dev weston
    export RUSTUP_HOME=/usr/local/rustup CARGO_HOME=/usr/local/cargo
    export PATH="/usr/local/cargo/bin:$PATH"
    if ! command -v rustup >/dev/null; then
      curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none
    fi
    channel=$(grep "^channel = " rust-toolchain.toml | cut -d \" -f 2)
    rustup toolchain install "${channel:-1.99.1}" -c rustfmt -c clippy
    rustup default "${channel:-1.99.1}"
  '
}

start() {
  create
  docker start "$NAME" >/dev/null
  if ! container_running; then
    echo "linux-container: could not start $NAME" >&2
    exit 1
  fi
  provision
}

ensure() {
  if container_running; then return 0; fi
  start
}

run_env='export CARGO_TARGET_DIR="'"$ROOT"'/target-linux" PATH="/usr/local/cargo/bin:$PATH"'

shell() {
  ensure
  exec docker exec -it "$NAME" bash -lc "$run_env; cd '$ROOT'; exec bash"
}

exec_in() {
  ensure
  docker exec -it "$NAME" bash -lc "$run_env; cd '$ROOT'; $*"
}

case "${1:-}" in
  create) create ;;
  start) start ;;
  shell) shift || true; shell "$@" ;;
  exec)
    shift || true
    [ "$#" -gt 0 ] || { echo "linux-container: exec needs a command" >&2; exit 1; }
    exec_in "$*"
    ;;
  env)
    cat <<EOF
# Repo path is the same inside and outside the container.
export CARGO_TARGET_DIR="$ROOT/target-linux"
export PATH=/usr/local/cargo/bin:$PATH
export XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-/tmp/pxui-runtime}
mkdir -p "$XDG_RUNTIME_DIR" && chmod 700 "$XDG_RUNTIME_DIR"
export VK_ICD_FILENAMES=$(ls /usr/share/vulkan/icd.d/lvp_icd.*.json 2>/dev/null | head -1)
# In another shell: weston --backend=headless --socket=pxui --idle-time=0 &
export WAYLAND_DISPLAY=pxui
EOF
    ;;
  *)
    echo "Usage: linux-container.sh {create|start|shell|exec|env} [cmd...]" >&2
    exit 1
    ;;
esac
