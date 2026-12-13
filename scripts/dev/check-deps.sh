#!/bin/sh
# Check both real Cargo graphs, not a synthetic workspace.
set -eu
cd "$(dirname "$0")/../.."
case "${1:-}" in
    ""|--locked) ;;
    *) echo "usage: $0 [--locked]" >&2; exit 2 ;;
esac
ui_tree=$(cargo tree --locked -p aether --features native-ui --prefix none --depth 1)
engine_tree=$(cd apps/engine-host && cargo tree -p engine-servo --locked --prefix none --depth 1)
printf '%s\n%s\n' "$ui_tree" "$engine_tree"
printf '%s\n' "$ui_tree" | grep -q '^gpui v'
printf '%s\n' "$ui_tree" | grep -q '^gpui_platform v'
servo=$(printf '%s\n' "$engine_tree" | sed -n 's/^servo v\([^ ]*\).*/\1/p')
test -n "$servo"
if grep -q '^name = "servo"$' Cargo.lock || grep -q '^name = "gpui"$' apps/engine-host/Cargo.lock; then
    echo "Engine and UI dependencies must remain in separate graphs" >&2
    exit 1
fi
if [ "${1:-}" = --locked ]; then
    echo "Skipping online version check (--locked)" >&2
    exit 0
fi
# cargo search uses the public registry even when a workspace pins an older release.
result=$(cargo search servo --registry crates-io --limit 1)
latest=$(printf '%s\n' "$result" | sed -n 's/^servo *= *"\([0-9][0-9.]*\)".*/\1/p')
if [ -z "$latest" ] || [ "$latest" != "$servo" ]; then
    echo "Servo: locked=$servo, registry=${latest:-unknown}; verify before push" >&2
    exit 1
fi
echo "Servo $servo matches crates.io"
