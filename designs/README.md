# Trend Buddy design system

The design preview uses static HTML, CSS, and native JavaScript modules. The dashboard uses sample data and is the visual reference for the [Dashboard frontend specification](../docs/DASHBOARD-SPEC.md). Python 3 is the only requirement for serving it locally.

## Run locally

From the repository root, run:

```sh
python3 -m http.server 8766 --bind 127.0.0.1 --directory designs
```

Open [the dashboard](http://localhost:8766/), [the design guide](http://localhost:8766/design-guide.html), or [the dark dashboard](http://localhost:8766/dashboard.html?theme=dark). Press Ctrl+C in the terminal to stop the server.

## Pages

| File | Purpose |
| --- | --- |
| [dashboard.html](dashboard.html) | Finalized dashboard |
| [portfolio.html](portfolio.html) | The shared Holdings breakdown, followed by a sortable Positions comparison with search and asset filtering |
| [strategies.html](strategies.html) | One card per sample strategy, with versions, presets, baskets, and advanced options. **Generate strategy** previews a recommendation, direct library addition, and build states including failure, retry, and blocked requests. No AI, builds, or backtests execute. See the [Strategy library specification](../docs/SPEC.md#strategy-library) for production scope. |
| [backtests.html](backtests.html) | Run ledger for running and saved backtests, with an interactive setup for drafts from Strategies |
| [Backtest setup](backtests.html?strategy=SMA+crossover&version=1&build=Current+sample+build&symbols=UPL) | Final setup design with sample inputs. No backtest is submitted. |
| [backtest-stats.html](backtest-stats.html) | Portfolio stats and a [multi-symbol trade explorer](http://localhost:8766/backtest-stats.html?run=109&view=trades). The explorer uses Lightweight Charts loaded from a CDN. Both views use sample data, not live backtest results. |
| [deploy.html](deploy.html) | Paper account, ten sample strategies, account-wide Orderbook, and [run detail](deploy.html?run=42) with Overview, Stats, and a run Orderbook. Short selling, derivatives, news, and transcript examples are illustrative, not capabilities of the working app. Pause, resume, and close sample paper runs; reload to reset them. The Live market view sends no orders. |
| [design-guide.html](design-guide.html) | Design rules, component examples, and a live dashboard |
| [index.html](index.html) | Redirects the preview root to the dashboard |

## Shared components

Five preview stylesheets link to their canonical copies in [the app styles](../frontend/src/design/). Run the preview from the repository checkout so those links resolve.

- [components.js](components.js) defines the `<trend-shell page="…">` element and exports markup helpers for cards, status pills, list rows, and dialogs.
- [components.css](components.css) defines the base tokens and styles for cards, controls, dialogs, grids, and lists.
- [shell.css](shell.css) styles the shared sidebar, page navigation, top bar, and dropdowns.
- [trend-buddy-theme.css](trend-buddy-theme.css) contains the dark theme and shared chart colors. [trend-buddy-theme.js](trend-buddy-theme.js) handles system appearance and saved preferences.
- [dashboard.css](dashboard.css) and [dashboard.js](dashboard.js) contain the shared Holdings breakdown and the Dashboard-only totals and activity.

Use one of the blank pages as a template for new content. Keep the `<main>` inside `<trend-shell>` and put page-specific styles or scripts in separate files.

The [connected broker preview](http://localhost:8766/dashboard.html?broker=Zerodha) shows the sample `Broker: Zerodha` state. Set `connected-broker` on `<trend-shell>` when a connection is confirmed, and remove the attribute on disconnect.

## Backtest setup

Open a draft from Strategies to see the selected setup design: 7 days, 30 days, 1 year, or a custom date range. Broker, month, and year use the same compact picker; the year list also supports search.
