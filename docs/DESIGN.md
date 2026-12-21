# Trend Buddy design

Open the workspace from the [local app](../README.md#local-app). The screen inventory links to the Svelte views.

The approved screens cover the Backtesting, Replay, and paper workflows in the [product specification](SPEC.md#end-product-scope). The [technical specification](TECHNICAL-SPEC.md#implementation-layers) describes how those workflows are integrated and verified.

## Navigation and workflows

Open Dashboard to review portfolio totals, holdings exposure, paper activity, and recent work. In Strategies, open a strategy to see its versions, presets, and runs. Use Backtests to monitor runs and find and compare results across strategies, Replay to inspect historical market time, Paper to check the shared account or pause all runs, and Insights to review sector moves and AI reports. Open a run to see its orders, fills, and controls. Each strategy in a joint backtest links to the same saved result.

- **First visit.** In the working app, open Market Data to import candles and review session coverage. The design preview omits the standalone page; the intended workflow is to import candles and check coverage in Backtest setup. The working app's route and snapshot API are unchanged.
- **Replay.** Use the chart and event picker to step through historical time and inspect available holds, skipped evaluations, and simulated fills. This is separate from starting a backtest or opening its saved statistics.
- **Backtest setup.** Start from a strategy or Backtests. Choose compiled versions, stocks, and a candle snapshot, then review the settings. Preserve the draft while importing candles or when a start fails.
- **Saved results.** Open a completed backtest’s stats from Backtests without entering Replay. Restore the last committed view after a disconnect. Let the trader inspect the original settings or choose **Run again with changes** to open a prefilled draft. Show changed settings beside the results. Flag differences in starting cash or date range.
- **Paper operation.** Show the last usable market-data time and valuation time beside the account and run status. Link issues to affected runs and orders. Explain why a run cannot start and link to the active run if one already exists. For each close choice, show what happens to orders, cash, and shares. Update progress as cancellations and fills are confirmed.

### Deploy preview

**Deploy** opens on deployments that need monitoring or action. Prioritize runs that need attention, active runs, and closed runs that still hold shares. Completed runs and the account-wide order book stay accessible but secondary. Each row represents one deployment, not one strategy: a soft-closed paper run with retained shares stays separate from a newer active run of the same strategy.

- **Trading environment.** Default to **Paper**. The **Paper / Live market** switch scopes both the deployment ledger and the account-wide Orderbook. Label Live market as preview-only; switching views never starts a deployment or sends an order.
- **Ledger filters.** Put **Needs attention** first and reserve it for conditions the trader should review. Select it on entry if there are affected runs; otherwise select **Active**, with retained positions still visible nearby. Don't change the selected filter as statuses update. A running deployment waiting for an entry signal shows that activity without changing its run status. Distinguish soft-closed runs with shares from completed runs with no exposure.
- **Paper account controls.** Show feed health and shared balances in a compact summary. Keep **Pause all** secondary and require confirmation. Run setup and fund management belong to the individual strategy, not the Deploy ledger. Put individual run controls on **Overview**.
- **Run detail.** Open active runs and runs that still hold shares on **Overview**, with status, positions, open orders, and relevant controls. Open completed runs with no exposure on **Stats**. Explicit links to **Stats** or **Orderbook** take precedence over those defaults. Show recorded P&L and counts when available, label figures **before fees** when charges aren't included, and distinguish an unavailable metric from zero. Show charts and analyses only when there's enough history for them.
- **Orderbook.** Use the same order columns in the account and run views. Keep **Time**, **Strategy**, and **Tag** at account level; keep only **Time** on a run. Following an account-wide order link opens the exact run, overrides any run Time filter that would hide the order, and highlights the order. Going back restores the account filters.

The navigation and layout are being refined in the design preview first. These decisions do not change the working app's Paper navigation or routes.
The preview lets readers try pausing, resuming, soft-closing, and squaring off sample paper runs. Sample changes survive navigation within the preview but reset on reload. Live market stays read-only.

## Screen inventory

| Screen | Approved layout and primary content | States to cover |
| --- | --- | --- |
| [Sign-in](../frontend/src/App.svelte) | GitHub sign-in for the private workspace. | Signed out, signing in, access denied |
| [Dashboard](DASHBOARD-SPEC.md) | Put portfolio totals above the holdings breakdown. On desktop, align Stocks, Sectors, and the allocation and concentration panels in one row. Put the wider Order Book beside Deployed strategies. Keep paper issues and recent backtests accessible. | Loading, unavailable, empty holdings, empty stock exposure, empty orders, paper issues, light and dark appearance |
| [Portfolio](../designs/portfolio.html) (design preview) | Start with the same Holdings breakdown as Dashboard, using the shared section. | Shared filters and holdings views, light and dark appearance |
| [Strategies](SPEC.md#strategy-library) | Show one card per strategy, not one per preset. Open the card to choose a version and preset, configure supported settings and choose symbols. **Continue to backtest** hands off to Backtest setup; it does not start a run. Favoriting applies to the strategy. | Built-in strategies, saved presets, missing build, loading, load error |
| [Strategy detail](../frontend/src/Strategies.svelte) | Group the compiled version, preset controls, and **Configure backtest**. Keep rules, required inputs, paper status, and run history visible. | Missing version, invalid preset, preset saved, active paper run |
| [Backtest history](../frontend/src/BacktestHistory.svelte) | Show version, stock pool, dates, status, and net result. Opening a result is the primary action. Start and compare are secondary. | Empty, populated, loading, load error |
| [Multi-symbol backtest result](../designs/backtest-stats.html?run=109&view=trades) (design preview) | In the preview, open the completed multi-symbol run from Backtests. Portfolio stats summarize the shared account. Trade Explorer shows fills by session and marks buys and sells on the selected symbol’s chart. Production integration is deferred. | Sample result, no fills |
| Insights | Lead with a sector treemap in the workspace visual system. Place the Day, Week, and Month selector with the data timestamp. Size tiles by the absolute move and use color and signed returns to show direction. Keep flat sectors visible and identify sectors with missing data. Make full sector names and values available by keyboard and touch. Below the heatmap, show the latest AI report, a conversation for editing its saved brief, and an action to request a new report after editing. | Loading, fresh, refreshing with cached data, stale, partial coverage, unavailable, report pending, report ready, report failed |
| [Backtest setup](../frontend/src/ReplayPanel.svelte) | Put the settings that will apply beside editable inputs for strategy, data, cash, allocation, charges, and slippage. Identify the exact build and any symbols without coverage. Keep draft changes separate from saved presets and baskets. | Defaults, prefilled rerun, unavailable build, missing coverage, explicit partial pool, starting, start error |
| [Replay inspector](../frontend/src/ReplayPanel.svelte) | Keep the compact event record beside the chart. Link decisions to orders and fills, and show account and performance details. | Loading, unavailable or empty chart, running, reconnecting, paused, hold, skipped, unfilled, end of sample, saved result |
| [Backtest comparison](../frontend/src/ReplayComparison.svelte) | In one table, show settings and revisions before trades, charges, net P&L, and drawdown. Link to the underlying runs. | Two saved runs, differing dates or capital, loading, load error |
| [Paper account](../frontend/src/PaperPanel.svelte) | Put feed status and shared balances above active runs and retained positions. Lead with the run that needs attention. Keep **Pause all** secondary. | Feed unavailable, empty, healthy, stale, reconnecting, partial pause |
| [Paper start review](../frontend/src/PaperPanel.svelte) | Use one compact panel for the strategy, feed status, settings, stock pool, allocation, and fill assumptions. | Ready, unavailable feed, existing run, starting, start error |
| [Paper run detail](../frontend/src/PaperPanel.svelte) | Put status and balances above orders, fills, positions, and the settings used for the run. Lead with pause or resume when available. | Running, paused, reconciling, closing, soft-closed with shares, flat, stale data |
| [Close review](../frontend/src/PaperPanel.svelte) | Keep close type, affected orders, reserved cash, and shares together. Confirm the selected close and show its progress. | Ready, changed quantities, pending cancellation, partial square-off, complete |

## Replay inspector

On desktop, put the compact decision record on the left and give the chart most of the width. At 720 px and below, put the chart first in visual and keyboard order. Float Play/Pause, playback speed, Step backward, Step forward, Next event, and Skip to end over the chart. Give Play/Pause the filled action style and show when controls are unavailable at replay boundaries. Use a chart-header dropdown for the [supported chart timeframes](SPEC.md#replay-navigation).

Align event markers to the chart's time axis and give each an accessible name and time. Selecting an event updates both the marker and the decision record. The keyboard-accessible picker reaches events outside the visible chart. The inspector opens strategy and execution events only.

Use TradingView Lightweight Charts with a white plot and quiet grid lines. Keep the required attribution and link in chart credits outside the plot. Show loading, unavailable, and no-price messages in the chart area and label partial candles.

## Visual system

Use the [workspace CSS tokens](../frontend/src/app.css). Keep the workspace light and neutral with flat panels. Reserve shadows for floating controls.

| Role | Value | Use |
| --- | --- | --- |
| Page | `#EEF2F7` | Workspace background |
| Panel | `#FFFFFF` | Chart, evidence, and controls |
| Inset | `#F3F6FA` | Event lane, order trace, and chart messages |
| Text and secondary text | `#16243A` and `#526176` | Headings, values, labels, and chart axes |
| Border and grid | `#CFD8E5` and `#E8EDF4` | Control boundaries and chart guides |
| Action and selection | `#2356BF` and `#EAF1FF` | Primary action, focus, and selected events |
| Candle up and down | `#087D6F` and `#C83B4B` | Price direction |
| Warning | `#80520C` | Skipped evaluations and exceptions |

Use system sans-serif throughout. Use 22 px for page titles, 17 px for section headings, 27 px for the selected replay decision, and 13–15 px for labels and body text. Align times, prices, quantities, and balances with tabular figures. Use type size, weight, and color to distinguish key values, headings, and secondary labels within compact groups. Pair status color with text.

Use 4 px for tight control gaps, 8 px within groups, 12 px between groups, 16 px for page insets, and 8 px corners on standard panels and inputs. Use dividers for related settings. Keep standard controls at least 42 px high, with visible labels, blue focus outlines, and visible selected borders. Give icon-only controls accessible labels. Write status messages with the relevant time and consequence when available.
