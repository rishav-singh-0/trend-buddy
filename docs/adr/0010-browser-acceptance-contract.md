# Keep browser acceptance independent of implementation readiness

Trend Buddy runs customer workflows in Playwright against the production build
and a disposable TimescaleDB. External market inputs are deterministic fixtures;
the app and strategy workers are real. The suite specifies intended behavior
even when the app cannot yet deliver it. CI executes every scenario, but only
verified scenarios are merge-blocking; promotion changes the
[required list](../../frontend/tests/e2e/required.txt), not the test.
