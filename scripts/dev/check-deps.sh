#!/bin/sh
# Probe Cargo resolution without modifying the application's lockfile.
set -eu
case "${1:-}" in
    facade) platform='gpui_platform = "=0.3.0"' ;;
    desktop|control) platform='
[target."cfg(target_os = \"windows\")".dependencies]
gpui_platform_windows = "=0.3.0"
[target."cfg(target_os = \"linux\")".dependencies]
gpui_platform_linux = { version = "=0.3.0", default-features = false, features = ["wayland", "x11"] }
[target."cfg(target_os = \"macos\")".dependencies]
gpui_platform_macos = { version = "=0.3.0", default-features = false }' ;;
    *) echo "usage: $0 facade|desktop|control" >&2; exit 2 ;;
esac
servo=0.9.0
if [ "$1" = control ]; then servo=0.4.0; fi
dir=$(mktemp -d)
trap 'rm -f "$dir/Cargo.toml" "$dir/Cargo.lock" "$dir/lib.rs"; rmdir "$dir"' EXIT
: > "$dir/lib.rs"
cat > "$dir/Cargo.toml" <<EOF
[workspace]
[package]
name = "aether-resolution"
version = "0.0.0"
edition = "2024"
publish = false
[lib]
path = "lib.rs"
[dependencies]
servo = "=$servo"
gpui = "=0.3.0"
$platform
EOF
cargo generate-lockfile --manifest-path "$dir/Cargo.toml"
