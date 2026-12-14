#!/bin/sh
set -eu

if [ "$#" -ne 3 ]; then
    echo "usage: ci-gate.sh NATIVE_RESULT SECURITY_RESULT LINT_RESULT" >&2
    exit 2
fi

native=$1
security=$2
lint=$3
printf 'required checks: native=%s security=%s lint=%s\n' \
    "$native" "$security" "$lint"

if [ "$native" = success ] && [ "$security" = success ] && [ "$lint" = success ]; then
    echo "CI gate passed"
else
    echo "CI gate requires success from every required job" >&2
    exit 1
fi
