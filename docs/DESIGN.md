# Trend Buddy design

Open the workspace from the [local app](../README.md#local-app). The screen inventory links to the Svelte views.

The approved screens cover the Backtesting and paper workflows in the [product specification](SPEC.md#end-product-scope). The [technical specification](TECHNICAL-SPEC.md#implementation-layers) describes how those workflows are integrated and verified.

## Navigation and workflows

Open Dashboard to review portfolio totals, holdings exposure, paper activity, and recent work. In Strategies, open a strategy to see its versions, presets, and runs. Use Backtests to monitor runs and find and compare results across strategies and Paper to check the shared account or pause all runs. Insights is planned. Open a run to see its orders, fills, and controls. Each strategy in a joint backtest links to the same saved result.

- **Backtest setup.** Start from a strategy or Backtests. Choose a strategy version and stock pool in Strategies, then review the run inputs. The saved historical provider determines the source; the server validates and pins candle revisions at launch. Use **Import candle data** to upload candles. Preserve the draft while importing candles or when a start fails.
- **Saved results.** Open a completed backtest’s stats from Backtests. Restore the last committed view after a disconnect. Let the trader inspect the original settings or choose **Run again with changes** to open a prefilled draft. Show changed settings beside the results. Flag differences in starting cash or date range.
- **Paper operation.** Show the last usable market-data time and valuation time beside the account and run status. Link issues to affected runs and orders. Explain why a run cannot start and link to the active run if one already exists. For each close choice, show what happens to orders, cash, and shares. Update progress as cancellations and fills are confirmed.

### Deploy preview

**Deploy** opens on deployments that need monitoring or action. Prioritize runs that need attention, active runs, and closed runs that still hold shares. Completed runs and the account-wide order book stay accessible but secondary. Each row represents one deployment, not one strategy: a soft-closed paper run with retained shares stays separate from a newer active run of the same strategy.

- **Trading environment.** Default to **Paper**. The **Paper / Live market** switch scopes both the deployment ledger and the account-wide Orderbook. In the current preview, Live market is read-only. In the release it shows broker deployments and their orders. Switching views never starts a deployment or sends an order.
- **Deployment review.** Start from **Continue to deploy** on a strategy. Carry the selected version, effective settings, and symbols into one review. Choose the destination and confirm there. Show blockers in the review rather than separate Backtest, Paper, or Live readiness subheadings on Strategies.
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
| [Portfolio](../designs/portfolio.html) | Start with the shared Holdings breakdown. Below it, compare each holding’s invested amount, current value, and P&L. Search and filter the table without changing the charts. Stack figures below the holding name when the table is narrow. | Shared breakdown filters, table search and asset filter, sortable values, no matching holdings, light and dark appearance |
| [Strategies](SPEC.md#strategy-library) | Show one card per strategy, not one per preset. Open the card to choose a version and preset, configure supported settings and choose symbols. **Continue to backtest** hands off to Backtest setup; it does not start a run. Favoriting applies to the strategy. | Built-in strategies, saved presets, missing build, loading, load error |
| [Strategy detail](../frontend/src/Strategies.svelte) | Group the compiled version, preset controls, **Continue to backtest**, and **Continue to deploy**. Keep rules, required inputs, and run history visible. | Missing version, invalid preset, preset saved, active deployment |
| [Backtest history](../frontend/src/Backtests.svelte) | Show version, stock pool, dates, status, and net result. Opening a result is the primary action. Start and compare are secondary. | Empty, populated, loading, load error |
| [Multi-symbol backtest result](../designs/backtest-stats.html?run=109&view=trades) | Portfolio stats summarize the shared account. Trade Explorer shows saved fills by session and marks buys and sells on session candles aggregated from the selected symbol’s pinned data. Individual fills show execution time, price, quantity, charges, and realized P&L when available. | Completed run, no fills, missing candles, loading, load error |
| Insights (planned) | Lead with a sector treemap in the workspace visual system. Place the Day, Week, and Month selector with the data timestamp. Size tiles by the absolute move and use color and signed returns to show direction. Keep flat sectors visible and identify sectors with missing data. Make full sector names and values available by keyboard and touch. Below the heatmap, show the latest AI report, a conversation for editing its saved brief, and an action to request a new report after editing. | Loading, fresh, refreshing with cached data, stale, partial coverage, unavailable, report pending, report ready, report failed |
| [Backtest setup](../frontend/src/BacktestSetup.svelte) | Put the settings that will apply beside editable inputs for strategy, data, cash, allocation, charges, and slippage. Identify the exact build and any symbols without coverage. Keep draft changes separate from saved presets and baskets. | Defaults, prefilled rerun, unavailable build, missing coverage, explicit partial pool, starting, start error |
| Backtest comparison (planned) | In one table, show settings and revisions before trades, charges, net P&L, and drawdown. Link to the underlying runs. | Two saved runs, differing dates or capital, loading, load error |
| [Paper account](../frontend/src/PaperPanel.svelte) | Put feed status and shared balances above active runs and retained positions. Lead with the run that needs attention. Keep **Pause all** secondary. | Feed unavailable, empty, healthy, stale, reconnecting, partial pause |
| Deployment review | Use one panel for the strategy, settings, stock pool, destination, feed status, and applicable allocation, execution costs, or broker limits. | Ready, unavailable feed, disconnected broker, existing run, starting, start error |
| [Paper run detail](../frontend/src/PaperPanel.svelte) | Put status and balances above orders, fills, positions, and the settings used for the run. Lead with pause or resume when available. | Running, paused, reconciling, closing, soft-closed with shares, flat, stale data |
| [Close review](../frontend/src/PaperPanel.svelte) | Keep close type, affected orders, reserved cash, and shares together. Confirm the selected close and show its progress. | Ready, changed quantities, pending cancellation, partial square-off, complete |

## Visual system

This document defines the shipped rules. The [visual guide](../designs/design-guide.html) illustrates them. Reuse the [shared workspace tokens](../frontend/src/design/components.css) and [dark theme](../frontend/src/design/trend-buddy-theme.css). Use flat panels and reserve shadows for floating controls.

| Role | Value | Use |
| --- | --- | --- |
| Page | `--canvas` | Workspace background |
| Panel | `--surface` | Flat cards and forms |
| Text and secondary text | `--ink`, `--muted` | Headings, values, and supporting copy |
| Border | `--border` | Control and panel boundaries |
| Action and selection | `--accent`, `--focus`, `--lavender` | Purple actions, focus ring, and selected surfaces |
| Status | `--green-text`, `--alert-text` | Positive and warning text; pair color with a label |

Use the shared sans-serif stack, responsive 28–44 px page titles, 17 px card titles, 13 px list titles, 12 px supporting copy, and 11 px status pills. Align times and monetary values with tabular figures. Use restrained tints only for selection, semantic states, and portfolio summary panels.

Use 14 px grid gaps, 17 px desktop card padding, and 13 px card corners. Keep primary inputs, buttons, and clickable choice labels at least 42 px tall. Inline text links and dense list options may be more compact. Use 8 px corners on standard inputs and buttons, visible labels, a visible keyboard focus ring, and a clear selected state. Use scroll containers for wide tables and long menus, not the page itself. On phones, wrap the workspace navigation so every destination remains discoverable.

In Portfolio Positions, let long holding names wrap independently of the monetary columns. When the card is too narrow for comparisons across columns, put the labeled values below each holding name. Stack the search and asset filter at phone widths. Check long fund names at desktop and tablet widths as well as the stacked layout at 320 px.

### Form layout and pickers

- Settings groups Appearance, Data providers and execution, and Broker connection. Bound Settings and Notifications to the viewport, scroll their contents independently, and let Escape return focus to the opener.
- Use the shared native select style for simple single-choice fields outside Backtest setup. A searchable list is appropriate for longer sets such as Strategy. Keep status filters distinct from editable form fields.

- Use the workspace shell and shared card styles. The page grid owns column placement; a shared card's default column span must not create implicit tracks. Use shrinkable tracks (`minmax(0, 1fr)`) and allow values, identifiers, and errors to wrap.
- Backtest setup places the strategy draft on the left and the editable form on the right. At 900 px and below, stack them in reading order. In the editor, stack Test period, Capital & costs, and any strategy-specific inputs. At 580 px and below, use one column of fields and place the launch button below the summary. Keep optional imports below the form. Date presets end yesterday in exchange time (IST); Custom can include today once its declared trading session has ended.
- In Backtest setup, use [SetupPicker](../frontend/src/SetupPicker.svelte) for single-choice lists, including timeframe, calendar month and year, and broker charges. Keep the visible label above the trigger where space permits. Use the shared selected marker, bounded list, and keyboard behavior; Escape closes the list and returns focus. Do not mix a native select into this form.
- Check the narrow layout at 320 px and the desktop layout with a long stock pool and a launch error. Open the picker and optional panels, tab through the inputs, and confirm none of these states widens the page or moves the launch button off-screen horizontally.
