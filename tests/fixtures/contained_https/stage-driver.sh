#!/usr/bin/env bash
# Preserve the Cargo executable; strip writes a new build-owned output, never a 0555 input.
set -euo pipefail
if (( $# != 2 )) || [[ ! -f "$1" || -L "$1" || -e "$2" || -L "$2" ]]; then
    echo 'Expected an existing regular ELF input and a fresh output path' >&2
    exit 2
fi
umask 077
strip --strip-debug -o "$2" -- "$1"
chmod 0555 -- "$2"
[[ -s "$2" && -x "$2" && "$(stat -c '%a' -- "$2")" == 555 ]]
