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
    if [[ "$expected" == x86_64-unknown-linux-gnu &&
          "${RUNNER_OS:-}" == Linux &&
          "${GITHUB_ACTIONS:-}" == true &&
          "${GITHUB_EVENT_NAME:-}" == pull_request ]]; then
        # Run the existing suite once. Even when it fails, run the separate
        # stable-document control on the same default-feature Cargo target.
        suite_status=0
        engine_cargo test --locked || suite_status=$?
        control_status=0
        engine_cargo test --locked -p aether-engine-host --test split_stream \
            actual_ae01_page_keys_after_resizing_a_stable_about_document \
            -- --exact --ignored || control_status=$?
        printf 'AE01 Page Keys diagnostic: mandatory_suite_exit=%s stable_control_exit=%s\n' \
            "$suite_status" "$control_status"
        if (( suite_status != 0 )); then
            exit "$suite_status"
        fi
        exit "$control_status"
    fi
    engine_cargo test --locked
)
