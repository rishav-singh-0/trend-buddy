#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

if docker compose version >/dev/null 2>&1; then
  compose=(docker compose)
else
  compose=(docker-compose)
fi
compose+=(--env-file /dev/null -f tests/e2e/compose.yaml -p "trend-buddy-e2e-$$")
export E2E_SCENARIO
E2E_SCENARIO=$(mktemp -d "$PWD/.e2e-scenario.XXXXXXXX")
chmod 755 "$E2E_SCENARIO"
printf '%s\n' '2026-01-02 12:00:00' > "$E2E_SCENARIO/time"
printf '%s\n' 100 > "$E2E_SCENARIO/liquidity"
touch "$E2E_SCENARIO/quotes"
chmod 666 "$E2E_SCENARIO/quotes"
cleanup() {
  status=$?
  if (( status != 0 )); then
    "${compose[@]}" logs --no-color app db > test-results-stack.log || true
  fi
  "${compose[@]}" down --volumes
  rm -f "$E2E_SCENARIO/time" "$E2E_SCENARIO/liquidity" "$E2E_SCENARIO/quotes"
  rmdir "$E2E_SCENARIO"
}
trap cleanup EXIT
if [[ -z "${E2E_APP_IMAGE:-}" ]]; then
  if docker buildx version >/dev/null 2>&1; then
    build=(docker buildx build)
  else
    build=(docker-buildx build)
  fi
  E2E_APP_IMAGE=trend-buddy-e2e:local
  "${build[@]}" --load -t "$E2E_APP_IMAGE" ..
fi
docker build --build-arg "APP_IMAGE=$E2E_APP_IMAGE" -t trend-buddy-e2e-with-fixtures:local tests/e2e
"${compose[@]}" up -d --no-build
address=$("${compose[@]}" port app 8080)
export E2E_DB_CONTAINER
E2E_DB_CONTAINER=$("${compose[@]}" ps -q db)
E2E_BASE_URL="http://$address" ./node_modules/.bin/playwright test "$@"
