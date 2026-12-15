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
| [portfolio.html](portfolio.html) | Portfolio placeholder |
| [strategies.html](strategies.html) | Strategies placeholder |
| [backtests.html](backtests.html) | Backtests placeholder |
| [market-data.html](market-data.html) | Market Data placeholder |
| [paper.html](paper.html) | Paper placeholder |
| [design-guide.html](design-guide.html) | Design rules, component examples, and a live dashboard |
| [index.html](index.html) | Redirects the preview root to the dashboard |

## Shared components

- [components.js](components.js) defines the `<trend-shell page="…">` element and exports markup helpers for cards, status pills, list rows, and dialogs.
- [components.css](components.css) defines the base tokens and styles for cards, controls, dialogs, grids, and lists.
- [shell.css](shell.css) styles the shared sidebar, page navigation, top bar, and dropdowns.
- [trend-buddy-theme.css](trend-buddy-theme.css) contains the dark theme and shared chart colors. [trend-buddy-theme.js](trend-buddy-theme.js) handles system appearance and saved preferences.
- [dashboard.css](dashboard.css) and [dashboard.js](dashboard.js) contain the dashboard-specific layout, holdings charts, sample data, and filters.

Use one of the blank pages as a template for new content. Keep the `<main>` inside `<trend-shell>` and put page-specific styles or scripts in separate files.

The [connected broker preview](http://localhost:8766/dashboard.html?broker=Zerodha) shows the sample `Broker: Zerodha` state. Set `connected-broker` on `<trend-shell>` when a connection is confirmed, and remove the attribute on disconnect.
