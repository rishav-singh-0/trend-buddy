#!/usr/bin/env bash
set -euo pipefail
exec bash "$(dirname "$0")/../../../tools/mock-market-data/run.sh" test "$@"
