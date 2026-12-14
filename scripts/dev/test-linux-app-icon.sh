#!/usr/bin/env bash
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

export HOME="$tmp/home"
export XDG_DATA_HOME="$HOME/.local/share"
mkdir -p "$HOME"
fixture="$tmp/aether fixture"
printf '#!/bin/sh\nexit 0\n' > "$fixture"
chmod +x "$fixture"

"$root/scripts/dev/install-linux.sh" "$fixture"
desktop="$XDG_DATA_HOME/applications/com.voltcorelabs.aether.desktop"
[[ -x "$HOME/.local/bin/aether" ]]
[[ -f "$desktop" ]]
grep -Fx 'StartupWMClass=com.voltcorelabs.aether' "$desktop"
grep -Fx 'Icon=com.voltcorelabs.aether' "$desktop"
for size in 16 32 48 64 128 256; do
    icon="$XDG_DATA_HOME/icons/hicolor/${size}x${size}/apps/com.voltcorelabs.aether.png"
    [[ -s "$icon" ]]
    python3 - "$icon" "$size" <<'PY'
import struct
import sys

with open(sys.argv[1], "rb") as icon:
    header = icon.read(24)
width, height = struct.unpack(">II", header[16:24])
expected = int(sys.argv[2])
if (width, height) != (expected, expected):
    raise SystemExit(f"unexpected PNG dimensions: {width}x{height}")
PY
done
desktop-file-validate "$desktop"
grep -F "Exec=\"$HOME/.local/bin/aether\"" "$desktop"
rg -q 'app_id: Some\("com\.voltcorelabs\.aether"\.into\(\)\)' "$root/apps/desktop/src/window.rs"
