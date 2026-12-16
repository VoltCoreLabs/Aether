#!/usr/bin/env bash
# Build the actual examples on the host. Window/display tests are separate.
set -euo pipefail
cd "$(dirname "$0")/../.."
expected=${1:?expected a native Rust target triple}

check_host() {
    local actual
    actual=$(rustc -vV | sed -n 's/^host: //p')
    if [[ "$actual" != "$expected" ]]; then
        echo "Expected $expected, found $actual" >&2
        exit 1
    fi
    rustc --version
}

check_host
bash scripts/dev/platform-report.sh "$expected"
cargo build --locked -p aether --features native-ui --example window_smoke
cargo test --locked --workspace --all-features
(
    cd apps/engine-host
    check_host
    engine_cargo() {
        if [[ "$expected" == x86_64-pc-windows-msvc ]]; then
            # Keep Git Bash from converting cmd switches into filesystem paths.
            MSYS2_ARG_CONV_EXCL='*' cmd.exe /d /c '..\..\scripts\dev\engine-cargo-v143.cmd' "$@"
        else
            cargo "$@"
        fi
    }
    engine_cargo build --locked --example fixture --example resize
    engine_cargo test --locked
)
