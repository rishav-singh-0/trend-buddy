#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

mode=${1:-dev}
case "$mode" in
  dev|test) ;;
  *) echo "Usage: $0 [dev|test [Playwright arguments...]]" >&2; exit 2 ;;
esac
if (( $# )); then shift; fi

if docker compose version >/dev/null 2>&1; then
  compose=(docker compose)
else
  compose=(docker-compose)
fi
project="trend-buddy-mock-$$"
if [[ $mode == test ]]; then project="trend-buddy-e2e-$$"; fi
compose+=(--env-file /dev/null -f tools/mock-market-data/compose.yaml -p "$project")
export E2E_SCENARIO MOCK_APP_IMAGE
E2E_SCENARIO=$(mktemp -d "$PWD/.mock-market-scenario.XXXXXXXX")
MOCK_APP_IMAGE=trend-buddy-with-mock-market:local
chmod 755 "$E2E_SCENARIO"
printf '%s\n' 100 > "$E2E_SCENARIO/liquidity"
cleanup() {
  status=$?
  cd "$(dirname "$E2E_SCENARIO")"
  if (( status != 0 )) && [[ $mode == test ]]; then
    "${compose[@]}" logs --no-color app db ticker > frontend/test-results-stack.log || true
  fi
  "${compose[@]}" down --volumes || true
  rm -f "$E2E_SCENARIO/time" "$E2E_SCENARIO/time.new" "$E2E_SCENARIO/liquidity" "$E2E_SCENARIO/liquidity.new"
  rm -f "$E2E_SCENARIO/niftybees-candles.json" "$E2E_SCENARIO/niftybees-observations.json"
  rmdir "$E2E_SCENARIO"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
python3 tools/mock-market-data/month-end.py "$E2E_SCENARIO"

if [[ -z "${E2E_APP_IMAGE:-}" ]]; then
  if docker buildx version >/dev/null 2>&1; then
    build=(docker buildx build)
  else
    build=(docker-buildx build)
  fi
  E2E_APP_IMAGE=trend-buddy-e2e:local
  # Colima can reset connections to registry.npmjs.org during the Docker build.
  "${build[@]}" --load -t "$E2E_APP_IMAGE" \
    --build-arg "NPM_CONFIG_REGISTRY=${NPM_CONFIG_REGISTRY:-https://registry.yarnpkg.com}" .
fi
docker build --build-arg "APP_IMAGE=$E2E_APP_IMAGE" -t "$MOCK_APP_IMAGE" tools/mock-market-data

if [[ $mode == dev ]]; then
  # Advance a shared synthetic clock at normal speed, starting at 09:16 IST.
  python3 -c 'import time; from datetime import datetime; start = datetime.fromisoformat("2025-12-31T09:16:00+05:30").timestamp(); print(f"{int(start - time.time()):+d}s")' > "$E2E_SCENARIO/time"
else
  printf '%s\n' '2026-01-02 12:00:00' > "$E2E_SCENARIO/time"
fi
"${compose[@]}" up -d --no-build
address=$("${compose[@]}" port browser 8080)
"${compose[@]}" exec -T app curl --fail --silent --show-error --retry 60 --retry-connrefused \
  --retry-delay 1 --max-time 5 http://127.0.0.1:8080/health/ready >/dev/null
if ! snapshot=$("${compose[@]}" exec -T app curl --fail-with-body --silent --show-error --max-time 15 \
  --header 'Content-Type: application/json' --data-binary @/scenario/niftybees-candles.json \
  'http://127.0.0.1:8080/api/market-data/snapshots?assignHistory=true'); then
  printf 'Could not import synthetic NIFTYBEES candles: %s\n' "$snapshot" >&2
  exit 1
fi

if [[ $mode == dev ]]; then
  printf 'Simulated market session: http://%s\nETF observations: %s/niftybees-observations.json\nPress Ctrl+C to stop. Data is disposable.\n' "$address" "$E2E_SCENARIO"
  "${compose[@]}" logs --follow app
else
  export E2E_DB_CONTAINER
  E2E_DB_CONTAINER=$("${compose[@]}" ps -q db)
  cd frontend
  E2E_BASE_URL="http://$address" ./node_modules/.bin/playwright test "$@"
fi
