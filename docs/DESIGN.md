# Trend Buddy design

Open any of the 13 approved screens, or start with the Infosys example, backtest setup, or paper workflow. The previews simulate sign-in, imports, backtests, and paper actions. Presets last for the browser session. [Design board](../designs/index.html#approved)

The approved screens cover the replay and paper workflows in the [product specification](SPEC.md#end-product-scope). The [technical specification](TECHNICAL-SPEC.md#implementation-layers) describes how those workflows are integrated and verified.

## Navigation and workflows

Open Dashboard to see issues and recent work. In Strategies, open a strategy to see its versions, presets, and runs. Use Backtests to find and compare results across strategies, Market Data to import and inspect snapshots, and Paper to check the shared account or pause all runs. Open a run to see its orders, fills, and controls. Each strategy in a joint backtest links to the same saved result.

- **First visit.** Open the Infosys example from Dashboard. The event picker and chart markers open holds, skipped evaluations, and decisions linked to simulated fills.
- **Backtest setup.** Start from a strategy or Backtests. Choose compiled versions, stocks, and a candle snapshot, then review the settings. Preserve the draft when the trader visits Market Data to fill a coverage gap or when a start fails.
- **Saved results.** Restore the last committed view after a disconnect. Let the trader inspect the original settings or choose **Run again with changes** to open a prefilled draft. Show changed settings beside the results. Flag differences in starting cash or date range.
- **Paper operation.** Show the last usable market-data time and valuation time beside the account and run status. Link issues to affected runs and orders. Explain why a run cannot start and link to the active run if one already exists. For each close choice, show what happens to orders, cash, and shares. Update progress as cancellations and fills are confirmed.

## Screen inventory

| Screen | Approved layout and primary content | States to cover |
| --- | --- | --- |
| [Sign-in](../designs/final/sign-in.html) | GitHub sign-in for the private workspace. | Signed out, signing in, access denied |
| [Dashboard](../designs/final/dashboard.html) | Put navigation on the left and a compact summary above the chart. Put issues and actions to the right of the wide chart, with recent work below. Label backtest results and paper status. | First visit, returning with or without issues, loading, status unavailable |
| [Strategies](../designs/strategies/index.html) | Responsive cards under **My strategies** and a separate **Built-in examples** section. Show version, key parameters, paper run status, and relevant preset and backtest actions. The preview includes five examples and three sample custom presets. | Examples only, registered strategies, missing build, loading, load error |
| [Strategy detail](../designs/strategies/a-configuration-first.html) | Group the compiled version, preset controls, and **Configure backtest**. Keep rules, required inputs, paper status, and run history visible. | Missing version, invalid preset, preset saved, active paper run |
| [Backtest history](../designs/final/backtests.html) | Show version, stock pool, dates, status, and net result. Opening a result is the primary action. Start and compare are secondary. | Empty, populated, loading, load error |
| [Market Data](../designs/final/market-data.html) | Show instrument, source, revision, interval, range, expected and missing candles, and gap details. | Empty, validating, invalid data, duplicate revision, saved |
| [Backtest setup](../designs/backtest-setup/a.html) | Put the settings that will apply beside editable inputs for strategy, data, cash, allocation, charges, and slippage. | Defaults, prefilled rerun, invalid or missing input, starting, start error |
| [Replay inspector](../designs/final/replay.html) | Keep the compact event record beside the chart. Link decisions to orders and fills, and show account and performance details. | Loading, unavailable or empty chart, running, reconnecting, paused, hold, skipped, unfilled, end of sample, saved result |
| [Backtest comparison](../designs/backtest-comparison/a.html) | In one table, show settings and revisions before trades, charges, net P&L, and drawdown. Link to the underlying runs. | Two saved runs, differing dates or capital, loading, load error |
| [Paper account](../designs/paper-account/a.html) | Put feed status and shared balances above active runs and retained positions. Lead with the run that needs attention. Keep **Pause all** secondary. | Feed unavailable, empty, healthy, stale, reconnecting, partial pause |
| [Paper start review](../designs/paper-start/a.html) | Use one compact panel for the strategy, feed status, settings, stock pool, allocation, and fill assumptions. | Ready, unavailable feed, existing run, starting, start error |
| [Paper run detail](../designs/paper-run/a.html) | Put status and balances above orders, fills, positions, and the settings used for the run. Lead with pause or resume when available. | Running, paused, reconciling, closing, soft-closed with shares, flat, stale data |
| [Close review](../designs/close-review/a.html) | Keep close type, affected orders, reserved cash, and shares together. Confirm the selected close and show its progress. | Ready, changed quantities, pending cancellation, partial square-off, complete |

## Replay inspector

On desktop, put the compact decision record on the left and give the chart most of the width. At 720 px and below, put the chart first in visual and keyboard order. Float Play/Pause, playback speed, Step backward, Step forward, Next event, and Skip to end over the chart. Give Play/Pause the filled action style and show when controls are unavailable at replay boundaries. Use a chart-header dropdown for the [supported chart timeframes](SPEC.md#replay-navigation).

Align event markers to the chart's time axis and give each an accessible name and time. Selecting an event updates both the marker and the decision record. The keyboard-accessible picker reaches events outside the visible chart. The inspector opens strategy and execution events only.

Use TradingView Lightweight Charts with a white plot and quiet grid lines. Keep the required attribution and link in chart credits outside the plot. Show loading, unavailable, and no-price messages in the chart area and label partial candles. Distinguish the end of the illustrative sample from a saved result.

## Visual system

Use the [CSS tokens](../designs/replay-tokens.css). Keep the workspace light and neutral with flat panels. Reserve shadows for floating controls.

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
