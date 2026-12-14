#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."

gate=scripts/dev/ci-gate.sh

expect_success() {
    if ! sh "$gate" "$@" >/dev/null; then
        echo "Expected gate success for: $*" >&2
        exit 1
    fi
}

expect_failure() {
    if sh "$gate" "$@" >/dev/null 2>&1; then
        echo "Expected gate failure for: $*" >&2
        exit 1
    fi
}

expect_success success success success
expect_failure failure success success
expect_failure success failure success
expect_failure success success failure
expect_failure skipped success success
expect_failure success skipped success
expect_failure success success skipped
expect_failure cancelled success success
expect_failure success cancelled success
expect_failure success success cancelled
expect_failure success success neutral
expect_failure success success
expect_failure success success success extra

echo "ci-gate status cases passed"
