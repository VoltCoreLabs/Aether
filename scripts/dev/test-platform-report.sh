#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
host=$(rustc -vV | sed -n 's/^host: //p')
report=$(bash platform-report.sh "$host")
grep -Fx "target=$host" <<<"$report"
grep -E '^runtime=.+' <<<"$report"
grep -Fx 'minimum=unverified' <<<"$report"
if bash platform-report.sh wrong-target; then exit 1; fi
