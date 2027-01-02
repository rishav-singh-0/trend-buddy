# Browser acceptance tests

Playwright drives the shipped frontend and real Rust workers against a disposable
TimescaleDB. Setup publishes synthetic candle history through the real import
API. Paper scenarios control the exchange clock and external provider responses,
not Trend Buddy's API, signal engine, fills, or database.
Kite ticks come from the [standalone mock ticker](../../../tools/mock-market-data/README.md)
over WebSocket and are decoded by Zerodha’s Kite Connect Rust SDK.

From the repository root, with Docker Compose and Buildx installed:

    npm --prefix frontend ci
    cd frontend
    npx playwright install chromium
    npm run test:e2e

Pass `-- --headed` to watch the browser, or pass a file name or `--grep`
expression to select workflows. Each invocation starts and removes its own
stack. It does not use the normal app's Compose environment, database, or
broker credentials. Set `E2E_APP_IMAGE` to a locally built production image
to verify that exact artifact without rebuilding it. CI uploads the HTML report and failure traces.

## Acceptance contract and CI

The default command runs all tests, including scenarios for unmet behavior.
`E2E_SUITE=required` runs the scenarios in [required.txt](./required.txt);
`E2E_SUITE=pending` runs the rest. The [CI workflow](../../../.github/workflows/browser-acceptance.yml)
runs both. In GitHub branch protection, select **Browser acceptance (required)**
as the required check. Pending failures remain visible but do not block merges.

Promote a passing, verified scenario by adding its exact title to the required
list, without changing its actions or assertions. Change the test contract only
when the intended user behavior changes. Assertions use visible page state and
known fixture outcomes, not the internal shape of the application.

The backtest matrix crosses stock pool, selection method, candle interval, and
date range for the reference crossover strategy. Intervals the product does
not yet support are acceptance gaps, not skipped cases. The crossover fixture
uses no charges. Each symbol buys at ₹104 and closes at
₹105 at the backtest cutoff. In the two-session run, the first position
carries overnight and sells at ₹99 after the next morning's downward
crossover, before the second buy. The automated paper tests are separate from
an actual provider connectivity check.

Weekly scenarios cover a complete Monday–Sunday week with a declared holiday.
They verify that a signal evaluation appears at the last trading close and
that a date range with no complete week is rejected.

### Real provider smoke check

During market hours, point the read-only review test at a running test workspace
with a configured live-data provider, imported history for the chosen symbol,
and no active SMA deployment. The check reaches deployment review but does not
confirm a paper run or submit an order. It is not part of the CI gate.

    E2E_CONNECTED_URL=http://127.0.0.1:8080 npm run test:e2e:connected

The defaults are INFY and Zerodha. Override them with
`E2E_CONNECTED_SYMBOL` and `E2E_CONNECTED_PROVIDER`.
