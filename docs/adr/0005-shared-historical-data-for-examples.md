# Read examples through the shared historical data path

The workspace example was retired. Backtests use an explicitly selected snapshot and continue to read saved inputs from their run records.

Use the same historical data reader and backtest workflow for examples and trader-configured runs. The workspace remembers the preferred example's strategy version, symbol, snapshot revision, and date range. When the trader changes the symbol, show its available candle series and coverage so they can confirm the new selection before saving. Each saved backtest keeps the inputs selected when it was created.

The app ships the built-in Infosys example configuration and enables it when matching historical data is available through the workspace's import flow or configured source. The example selects one session inside a multi-year snapshot revision. Using a shared, bounded reader lets the workspace open that session and user-selected data consistently. Reading saved inputs from the backtest record lets an unfinished run resume after the example preference changes.
