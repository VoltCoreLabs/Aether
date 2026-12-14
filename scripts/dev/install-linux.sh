#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 || ! -x "$1" ]]; then
    printf 'Usage: %s /path/to/aether\n' "$0" >&2
    exit 2
fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
icon_name=com.voltcorelabs.aether
data_home=${XDG_DATA_HOME:-"$HOME/.local/share"}
bin_dir=${AETHER_BIN_DIR:-"$HOME/.local/bin"}
binary="$bin_dir/aether"

mkdir -p "$bin_dir"
install -m 755 "$1" "$binary"

for size in 16 32 48 64 128 256; do
    install -Dm 644 "$root/apps/desktop/data/icons/hicolor/${size}x${size}/apps/${icon_name}.png" \
        "$data_home/icons/hicolor/${size}x${size}/apps/${icon_name}.png"
done

applications="$data_home/applications"
mkdir -p "$applications"
cat > "$applications/${icon_name}.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Aether
GenericName=Web Browser
Comment=Browse the web with Servo
Exec="$binary"
Icon=$icon_name
StartupWMClass=$icon_name
Terminal=false
Categories=Network;WebBrowser;
DESKTOP
chmod 644 "$applications/${icon_name}.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "$applications"
fi
printf 'Installed Aether and its desktop icon. Restart the app to refresh taskbar grouping.\n'
