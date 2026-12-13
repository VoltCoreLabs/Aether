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
    cargo build --locked --example fixture --example resize
    cargo test --locked
)
