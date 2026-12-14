#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
expected=$(cat <<'PACKAGES'
build-essential
clang
cmake
gperf
llvm-dev
pkg-config
libdbus-1-dev
libfontconfig-dev
libfreetype6-dev
libglib2.0-dev
libharfbuzz-dev
liblzma-dev
libudev-dev
libunwind-dev
libegl1-mesa-dev
libgles2-mesa-dev
libgl1-mesa-dri
libvulkan1
libwayland-dev
libx11-xcb-dev
libxcb-randr0-dev
libxcb-render0-dev
libxcb-shape0-dev
libxcb-xfixes0-dev
libxkbcommon-dev
libxkbcommon-x11-dev
libxmu-dev
xauth
xvfb
PACKAGES
)
actual=$(bash "$root/scripts/dev/bootstrap-linux.sh" --print)
[[ "$actual" == "$expected" ]]
if bash "$root/scripts/dev/bootstrap-linux.sh" --unknown >/dev/null 2>&1; then
    echo "Unknown option was accepted" >&2
    exit 1
fi
printf 'Linux bootstrap package list and argument validation passed\n'
