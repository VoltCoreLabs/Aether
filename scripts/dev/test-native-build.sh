#!/usr/bin/env bash
# Exercise only launcher selection and failure propagation, not a native build.
set -euo pipefail
cd "$(dirname "$0")/../.."

rustc() { printf 'host: %s\n' "$native_host"; }
powershell.exe() { echo 10.0; }
getconf() { echo glibc; }
sw_vers() { echo 15; }
xcrun() { echo 15; }
cargo() { printf 'run: cargo %s\n' "$*"; }
cmd.exe() {
    [[ "$MSYS2_ARG_CONV_EXCL" == '*' && "$1" == /d && "$2" == /c ]]
    [[ "$3" == '..\..\scripts\dev\engine-cargo-v143.cmd' && "$PWD" == */apps/engine-host ]]
    shift 3
    printf 'run: v143 %s\n' "$*"
    if [[ "$1" == "$fail_on" ]]; then return 19; fi
}
export -f rustc powershell.exe getconf sw_vers xcrun cargo cmd.exe
export native_host fail_on=''
windows=x86_64-pc-windows-msvc
for native_host in "$windows" x86_64-unknown-linux-gnu aarch64-apple-darwin x86_64-apple-darwin; do
    engine=cargo
    if [[ "$native_host" == "$windows" ]]; then engine=v143; fi
    actual=$(bash scripts/dev/native-build.sh "$native_host" | grep '^run:')
    expected="run: cargo build --locked -p aether --features native-ui --example window_smoke
run: cargo test --locked --workspace --all-features
run: $engine build --locked --example fixture --example resize
run: $engine test --locked"
    if [[ "$actual" != "$expected" ]]; then
        printf 'Wrong native commands for %s:\n%s\n' "$native_host" "$actual" >&2
        exit 1
    fi
done

native_host=$windows
for fail_on in build test; do
    status=0
    output=$(bash scripts/dev/native-build.sh "$native_host") || status=$?
    [[ "$status" == 19 ]]
    if [[ "$fail_on" == build ]]; then [[ "$output" != *"run: v143 test"* ]]; fi
done
echo 'Native build platform selection and Windows failure handling passed'
