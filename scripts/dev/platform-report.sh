#!/usr/bin/env bash
# Report the tested environment, never infer a support floor from a build.
set -euo pipefail
host=$(rustc -vV | sed -n 's/^host: //p')
[[ "$host" == "${1:?expected a native Rust target triple}" ]] || exit 2
case "$host" in
    x86_64-pc-windows-msvc)
        runtime=$(powershell.exe -NoProfile -Command '[Environment]::OSVersion.Version.ToString()' | tr -d '\r')
        ;;
    x86_64-unknown-linux-gnu)
        runtime=$(getconf GNU_LIBC_VERSION)
        printf 'kernel=%s\n' "$(uname -r)"
        ;;
    aarch64-apple-darwin|x86_64-apple-darwin)
        runtime=$(sw_vers -productVersion)
        sdk=$(xcrun --show-sdk-version)
        printf 'sdk=%s\n' "$sdk"
        ;;
    *) exit 2 ;;
esac
[[ -n "$runtime" ]]
printf 'target=%s\nruntime=%s\nminimum=unverified\n' "$host" "$runtime"
