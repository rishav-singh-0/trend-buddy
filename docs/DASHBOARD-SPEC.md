# Dashboard frontend specification

The local Dashboard at `/` lets the trader review holdings in the holding account and monitor simulated activity in the paper account. The [approved dashboard preview](../designs/dashboard.html) is the visual and interaction reference for [the Svelte Dashboard](../frontend/src/Dashboard.svelte). The preview uses sample balances, dates, orders, broker status, and notifications.

## Layout and workspace controls

- Keep the collapsible workspace navigation and indicate the current route. Keep the app's existing destinations, including Insights. Show execution mode, broker connection status, Notifications, and Settings in the header. Name a broker only when the application confirms a connection. Label sample data when the app displays it.
- Notifications show unread state and support **Mark all as read**. Link paper alerts to the affected run and order where available. Settings support dark appearance and the workspace's saved theme preference.
- Keep the original portfolio title panel colors in light and dark mode. Overlay the curved lines behind the totals. Preserve the Invested, Current, and P&L labels and their order.
- Keep **Stocks**, **Sectors**, and the stack of **Asset allocation** and **Concentration** in one desktop row. Stocks and Sectors use matching chart panel sizes. At narrower widths, move the summary stack below the charts and stack the charts when needed.
- Keep **Deployed strategies** beside the wider **Order Book** on desktop, and stack them on narrow screens. Keep the original activity card proportions and row styling. Alternate row shading in the Asset allocation and Concentration lists. Match the selected **Current** or **Invested** radio background to the selected holdings filters in both themes.
- Keep existing paper issues and recent backtest access from the dashboard. Preserve affected run and order links, result links, and the workspace's loading, unavailable, and retry behavior.

## Portfolio totals

Show the latest available portfolio snapshot date and the holding account's **Invested**, **Current**, and signed **P&L** in INR. Invested sums recorded invested amounts. Current sums recorded snapshot values. P&L is Current less Invested. When invested capital is positive, show P&L divided by invested capital as a percentage. Leave the percentage absent when invested capital is zero.

The totals always refer to the latest holding account snapshot. Holdings breakdown controls and order dates affect their own sections. Paper account cash and positions remain separate from holding account totals. While the snapshot is loading, show loading state. If the source is unavailable, show that state distinctly from a successfully loaded empty account.

Dashboard and Portfolio show the broker name and last successful sync time for broker holdings. After disconnect, session expiry, app restart, or a failed refresh, continue showing the available saved holdings and their derived totals and breakdowns, labeled as a saved snapshot. Keep the broker connection indicator independent of snapshot availability. If no saved holdings exist, show the unavailable state rather than a zero-valued portfolio.

## Holdings breakdown

The default view uses the latest portfolio snapshot, all asset types, all holding horizons, and the **Current** allocation basis. Fund look-through starts off.

| Control | Behavior |
| --- | --- |
| Snapshot, additional assets, and **Filter** | Open the holdings filter dialog with the applied selection. Offer available snapshot dates, Equity, Debt, Mutual funds, Cash, Unclassified, and All terms, Long term, Mid term, Short term, or Untagged. **Apply filters** commits the draft. **Reset** restores the default draft for the dialog. **Cancel** or Escape discards the draft. |
| Equity and Debt | Toggle the corresponding asset type immediately. A count on the additional-assets control reflects how many other groups are included. |
| **Current** and **Invested** | Switch the calculation basis for the whole breakdown. Current uses values as of the selected snapshot. Invested uses invested amounts recorded for that snapshot. |
| **Include stocks from mutual funds** | Include weighted fund constituents in stock exposure. Disable the control when none of the filtered funds have constituent weights. Preserve the trader's choice as they change filters. |

Show the selected date, matching holding count, horizon, asset selection, and basis. Apply the same filtered holding set and basis to all breakdown panels. A selection with no matching holdings is valid.

When **Apply filters** selects a saved date that has not loaded, keep the previous breakdown visible until the snapshot arrives, then apply the draft. If the read fails, keep the dialog and draft open so the trader can retry. Do not display the failed selection as empty holdings. Portfolio totals still reflect the latest snapshot.

| Panel | Data and denominator |
| --- | --- |
| **Stocks** | Use the inner ring to group stock exposure into large, mid, and small cap. Use the outer ring for constituents within each cap group. The **Individual stocks** disclosure lists constituents and their shares. Both rings use total included stock exposure as the denominator. Keep the disclosure open across filter changes whenever constituents remain available. |
| **Sectors** | Group the same stock exposure by sector. Sector percentages use total included stock exposure as the denominator. Label whether the charts show direct equity or include fund constituents. |
| **Asset allocation** | Show each asset type's share of total filtered holding value on the selected basis. Count a mutual fund as a single holding. |
| **Concentration** | Show the largest holding and the five largest holdings (or all holdings if fewer than five) as shares of total filtered holding value. Funds count as single holdings for both measures. Show the largest stock sector as a share of stock exposure. Display an unavailable value for that measure when there is no stock exposure. |

Asset allocation starts open and Concentration starts collapsed. Opening either closes the other. If filters return no holdings or no usable total, show an appropriate empty state in the summaries. If stocks have zero included exposure, show a stock exposure empty state in the chart panels while continuing to display any valid asset breakdown.

For look-through, multiply each included fund holding's amount on the selected basis by each supplied constituent weight. Combine repeated exposure to the same stock across funds and direct holdings before grouping by cap and sector. Attribute only the supplied portion of each fund. Its full holding value still contributes to asset allocation and position concentration.

Pointer hover and keyboard focus show the corresponding name and share. Selecting a slice or its legend button pins the selection, and activating it again or pressing Escape clears it in that chart. Use the slice highlight and the corresponding legend state. Pointer interaction leaves the ring free of rectangular focus and tap outlines. The legend exposes the names, percentages, and pressed state to assistive technology and keeps a visible keyboard focus indicator.

## Paper activity

Identify Local Paper or Remote Paper on paper activity and preserve that account in links to orders and runs. Never add the two balances together.

**Deployed strategies** lists paper runs with their strategy or version label, run number, status, allocation, and signed P&L. Show the running count and provide **Open paper account**. Preserve links to run details and the existing requirements for available cash, blocked cash, and P&L after charges. Label before-fee figures distinctly when the available data or preview provides only those figures.

**Order Book** lists paper orders newest first. Display instrument, side, quantity, order ID, time in IST, run number, and order status. Show the active date or date range. When the range spans multiple dates, include the date on each row. **Order details** opens the selected order's details and identifies its originating run.

Default the order date range to the latest paper session with orders. The date filter takes inclusive From and To dates in IST. Require both dates and flag a To date earlier than From. **Latest session** resets the draft range. **Apply** commits a valid range, and **Cancel** or Escape discards it. Show a distinct empty state for a valid range with no orders. Keep the order date filter independent of the portfolio snapshot and holdings controls.

## Acceptance examples

- If the latest snapshot contains ₹100,000 invested and is valued at ₹110,000, totals show +₹10,000 and 10%. Selecting an earlier snapshot or filtering to Debt changes the breakdown and leaves the totals on the latest snapshot.
- With ₹50,000 directly in one stock and ₹50,000 in one fund whose supplied weight in that stock is 20%, look-through shows ₹60,000 of stock exposure. Asset allocation still reads 50% Equity and 50% Mutual funds. The largest position remains 50% of filtered holdings.
- When the filtered set contains only debt and cash, the stock charts show no stock exposure, the fund checkbox is disabled, and the asset breakdown still shows the valid holdings. A filter with no matching holdings also shows an empty state in the summaries.
- A range that includes two dates includes orders on both endpoints. A reversed range displays a validation message and preserves the previously applied range. An empty order range leaves the strategy list and holdings intact.
- Verify the desktop layout and narrow-screen stacking in both themes. Check selection with a pointer, touch, and keyboard, including dialog dismissal and the chart legend's focus visibility.

## Data dependency

Build portfolio history from successful Zerodha holdings syncs going forward. Keep the existing sync when Dashboard or Portfolio opens; do not add a background job. The first release does not reconstruct earlier holdings or support manual snapshot imports. The holdings connection does not require the app to use Zerodha for market data.

Keep one snapshot per Zerodha account per India calendar day, using the latest successful sync that day. The in-app Zerodha connection and the Kite Connect SDK provider share history when Zerodha reports the same account ID. Keep existing saved observations from both connection methods at their original sync times; if they fall on the same date for the same account, keep the later one. Show the actual sync time, not an end-of-day valuation time. A failed sync does not change history. When connected, show only the connected account's history. When disconnected, show the most recently synced Zerodha account's history; never combine accounts.

Classify instruments by ISIN using current reference data stored in the database: asset type, and market-cap band and sector where applicable. Use [AMFI's published market-cap bands](https://www.amfiindia.com/otherdata/categorisation-of-stocks) and verified exchange mappings for sectors. Apply the same current classifications to every holdings date. Show missing classifications as **Unclassified** rather than assuming equity. Holding horizon is a trader tag, not an instrument classification.

Offer fund look-through only where constituent weights are available, and do not present missing weights as zero exposure. The production source for constituent weights remains open.

Paper runs, orders, and backtests use their own application records, not the connected broker's order history.
