#!/usr/bin/env bash
# Install the Linux native dependencies used by the Ubuntu 24.04 CI job.
set -euo pipefail

packages=(
    build-essential clang cmake gperf llvm-dev pkg-config
    libdbus-1-dev libfontconfig-dev libfreetype6-dev libglib2.0-dev
    libharfbuzz-dev liblzma-dev libudev-dev libunwind-dev
    libegl1-mesa-dev libgles2-mesa-dev libgl1-mesa-dri libvulkan1
    libwayland-dev libx11-xcb-dev libxcb-randr0-dev libxcb-render0-dev
    libxcb-shape0-dev libxcb-xfixes0-dev libxkbcommon-dev
    libxkbcommon-x11-dev libxmu-dev xauth xvfb
)

case "${1:-}" in
    --print)
        printf '%s\n' "${packages[@]}"
        ;;
    --install)
        if [[ ! -r /etc/os-release ]]; then
            echo "Cannot identify the Linux distribution" >&2
            exit 2
        fi
        . /etc/os-release
        if [[ "${ID:-}:${VERSION_ID:-}" != "ubuntu:24.04" ]]; then
            echo "Install mode is validated only on Ubuntu 24.04; use --print elsewhere" >&2
            exit 2
        fi
        if (( EUID != 0 )); then
            echo "Run explicitly as root: sudo bash scripts/dev/bootstrap-linux.sh --install" >&2
            exit 2
        fi
        apt-get update
        apt-get install -y --no-install-recommends "${packages[@]}"
        ;;
    *)
        echo "Usage: $0 --print | --install" >&2
        exit 2
        ;;
esac
