// Design reference for the Deploy ledger and deployment report. All rows and valuations are samples.
const statuses = { Running: "green", Paused: "amber", Closing: "amber", "Soft-closed": "blue", Cancelled: "", Finished: "blue" };
const runs = [
  { id: 42, name: "Opening Range", symbol: "INFY", status: "Running", tag: "Breakout", since: "1 Dec · 09:15", note: "Monitoring the open position" },
  { id: 41, name: "VWAP Reversion", symbol: "TCS", status: "Running", tag: "Mean reversion", since: "1 Dec · 09:15", note: "Monitoring for an exit signal" },
  { id: 40, name: "Gap Fade", symbol: "RELIANCE", status: "Running", tag: "Intraday", since: "18 Dec · 09:20", note: "Waiting for an entry signal" },
  { id: 39, name: "Earnings Headline Pulse", symbol: "HDFCBANK", status: "Cancelled", tag: "News", since: "17 Dec · 09:15", note: "News signal expired before the entry filled" },
  { id: 38, name: "Factor Rank Rotation", symbol: "INFY", status: "Finished", tag: "Quant", since: "1 Dec · 09:15", note: "Closed after the final factor rebalance" },
  { id: 37, name: "Failed Breakout Short", symbol: "TCS", status: "Finished", tag: "Short selling", since: "1 Dec · 09:20", note: "Covered all intraday shorts by session close", short: true },
  { id: 36, name: "Nifty 50 Trend", symbol: "NIFTYBEES", status: "Soft-closed", tag: "Index", since: "1 Dec · 09:15", note: "ETF units retained after soft close", unit: "units", softClosed: true },
  { id: 35, name: "Closing Range", symbol: "SBIN", status: "Paused", tag: "Breakout", since: "1 Dec · 09:15", note: "Review the market data interruption", needsReview: true },
  { id: 34, name: "Nifty Call Momentum", symbol: "NIFTY Dec 26 · 26000 CE", status: "Finished", tag: "Derivatives", since: "1 Dec · 09:20", note: "Closed the sample option position before expiry", unit: "units" },
  { id: 33, name: "Earnings Call Transcript", symbol: "HDFCBANK", status: "Running", tag: "Speech recognition", since: "1 Dec · 09:20", note: "Waiting for a signal from transcribed remarks" },
];
const orders = [
  { id: 109, run: 35, day: 18, time: "10:35:00", side: "Buy", quantity: 10, price: 800, type: "Limit", state: "Open" },
  { id: 108, run: 42, day: 18, time: "10:34:06", side: "Sell", quantity: 20, price: 1520, type: "Limit", state: "Open" },
  { id: 107, run: 41, day: 18, time: "10:05:12", side: "Buy", quantity: 10, price: 3459, type: "Market", state: "Filled" },
  { id: 106, run: 42, day: 18, time: "09:42:18", side: "Buy", quantity: 20, price: 1487, type: "Market", state: "Filled" },
  { id: 105, run: 39, day: 17, time: "09:44:00", side: "Buy", quantity: 30, price: 980, type: "Limit", state: "Cancelled" },
  { id: 104, run: 38, day: 16, time: "14:51:00", side: "Sell", quantity: 15, price: 1520, type: "Market", state: "Filled" },
  { id: 103, run: 38, day: 16, time: "10:21:00", side: "Buy", quantity: 15, price: 1500, type: "Market", state: "Filled" },
  { id: 102, run: 37, day: 10, time: "15:09:10", side: "Buy", quantity: 10, price: 3447, type: "Market", state: "Filled" },
  { id: 101, run: 37, day: 10, time: "09:55:31", side: "Sell", quantity: 10, price: 3459, type: "Market", state: "Filled" },
  { id: 100, run: 36, day: 9, time: "09:55:31", side: "Buy", quantity: 5, price: 253, type: "Market", state: "Filled" },
  { id: 99, run: 33, day: 18, time: "09:25:00", side: "Buy", quantity: 12, price: 979, type: "Limit", state: "Rejected" },
  { id: 98, run: 35, day: 17, time: "13:12:00", side: "Buy", quantity: 8, price: 790, type: "Limit", state: "Cancelled", filled: 3 },
  { id: 97, run: 35, day: 17, time: "15:16:00", side: "Sell", quantity: 3, price: 795, type: "Market", state: "Filled" },
];

const sampleMark = { INFY: 1500, TCS: 3450, RELIANCE: 1300, HDFCBANK: 980, SBIN: 800, NIFTYBEES: 260 };
const allocations = { 42: 50000, 41: 45000, 40: 25000, 39: 60000, 38: 40000, 37: 40000, 36: 30000, 35: 20000, 34: 35000, 33: 25000 };
const completedTrades = [
  // Run, quantity, then [session, entry price, exit price].
  [42, 20, [[1, 1476, 1488], [2, 1495, 1486], [4, 1498, 1506], [8, 1514, 1499], [10, 1489, 1508], [14, 1521, 1521], [16, 1500, 1527], [17, 1507, 1501]]],
  [41, 10, [[1, 3430, 3443], [3, 3441, 3464], [7, 3480, 3461], [9, 3448, 3457], [11, 3457, 3440], [15, 3454, 3454], [17, 3446, 3452]]],
  [38, 15, [[1, 1475, 1486], [3, 1490, 1480], [7, 1485, 1500], [10, 1507, 1498], [14, 1510, 1528], [15, 1525, 1517]]],
  [37, 10, [[1, 3452, 3441], [2, 3446, 3469], [4, 3480, 3462], [7, 3465, 3471], [8, 3462, 3451]]],
  [36, 60, [[1, 250, 254], [2, 255, 253], [3, 252, 256], [4, 254, 254], [7, 255, 259], [8, 256, 255]]],
  [35, 20, [[1, 788, 796], [4, 798, 793], [8, 792, 801], [11, 803, 796], [15, 799, 801]]],
  [34, 50, [[1, 122, 136], [3, 128, 113], [7, 112, 128], [9, 144, 138], [11, 120, 120], [15, 107, 129], [17, 130, 143]]],
  [33, 12, [[1, 962, 970], [4, 978, 972], [8, 968, 974], [10, 973, 986], [15, 982, 977], [17, 978, 985]]],
];

let fixtureOrderId = 200;
for (const [runId, quantity, trades] of completedTrades) {
  const run = runs.find(run => run.id === runId);
  for (const [day, entry, exit] of trades) {
    orders.push(
      { id: fixtureOrderId++, run: runId, day, time: "10:12:00", side: run.short ? "Sell" : "Buy", quantity, price: entry, type: "Limit", state: "Filled" },
      { id: fixtureOrderId++, run: runId, day, time: "14:48:00", side: run.short ? "Buy" : "Sell", quantity, price: exit, type: "Market", state: "Filled" },
    );
  }
}
orders.sort((a, b) => b.day - a.day || b.time.localeCompare(a.time) || b.id - a.id);

const filledQuantity = order => order.filled ?? (order.state === "Filled" ? order.quantity : 0);

function samplePerformance(run, allocation = allocations[run.id]) {
  const fills = orders.filter(order => order.run === run.id && filledQuantity(order)).reverse();
  const equity = fills.length ? [allocation] : [];
  let position = 0;
  let entryPrice = 0;
  let realized = 0;
  for (const order of fills) {
    const quantity = filledQuantity(order) * (order.side === "Buy" ? 1 : -1);
    if (position === 0 || Math.sign(position) === Math.sign(quantity)) {
      entryPrice = (position * entryPrice + quantity * order.price) / (position + quantity);
    } else {
      realized -= quantity * (order.price - entryPrice);
    }
    position += quantity;
    equity.push(allocation + realized + position * (order.price - entryPrice));
  }
  const unrealized = position === 0 ? 0 : position * (sampleMark[run.symbol] - entryPrice);
  if (position !== 0) equity.push(allocation + realized + unrealized);
  return { allocation, realized, unrealized, equity };
}
const performance = Object.fromEntries(runs.map(run => [run.id, samplePerformance(run)]));

const preview = document.querySelector(".deploy-preview");
const orderFilters = document.querySelector("#order-filters");
const summary = document.querySelector("#run-summary");
const params = new URL(location.href).searchParams;
const mode = params.get("mode") === "live" ? "live" : "paper";
const samePreview = document.referrer && new URL(document.referrer).pathname === location.pathname;
const navigation = window.performance.getEntriesByType("navigation")[0]?.type;
const scenarioKey = "trend-buddy-deploy-sample-v2";
const initialScenario = JSON.stringify({ runs, orders, performance });
if (navigation === "reload" || (!samePreview && navigation !== "back_forward")) {
  sessionStorage.removeItem(scenarioKey);
}

function restoreScenario() {
  const saved = JSON.parse(sessionStorage.getItem(scenarioKey) || initialScenario);
  runs.splice(0, runs.length, ...saved.runs);
  orders.splice(0, orders.length, ...saved.orders);
  Object.assign(performance, saved.performance);
}
restoreScenario();

function saveScenario() {
  sessionStorage.setItem(scenarioKey, JSON.stringify({ runs, orders, performance }));
}

const activeRuns = mode === "paper" ? runs : [];
const runId = params.get("run");
let detail = activeRuns.find(run => String(run.id) === runId);
const linkedOrder = params.get("order");
preview.dataset.mode = mode;
preview.querySelector(`[name="market-mode"][value="${mode}"]`).checked = true;
if (mode === "live") {
  document.querySelector("#deploy-context").textContent = "Live market preview · No orders are sent";
  orderFilters.hidden = true;
}

preview.querySelector(".deploy-mode").addEventListener("change", event => {
  const next = new URL(location.href);
  next.searchParams.delete("run");
  next.searchParams.delete("order");
  for (const name of ["time", "strategy", "tag"]) next.searchParams.delete(name);
  if (event.target.value === "live") next.searchParams.set("mode", "live");
  else next.searchParams.delete("mode");
  if (document.querySelector("#orderbook").hidden) next.searchParams.delete("view");
  else next.searchParams.set("view", "orders");
  location.assign(next);
});
const currency = new Intl.NumberFormat("en-IN", { style: "currency", currency: "INR", maximumFractionDigits: 0 });
const percent = new Intl.NumberFormat("en-IN", { style: "percent", maximumFractionDigits: 2 });
const money = value => currency.format(value);
const isActive = run => ["Running", "Paused", "Closing"].includes(run.status);
const needsAttention = run => run.needsReview || run.status === "Closing";
const orderIsOpen = order => ["Open", "Partially filled"].includes(order.state);
const belongsTo = run => order => order.run === run.id;
const sharesHeld = run => orders.filter(belongsTo(run)).reduce((shares, order) => {
  const filled = filledQuantity(order);
  return shares + (order.side === "Buy" ? filled : -filled);
}, 0);
const hasRetainedShares = run => run.status === "Soft-closed" && sharesHeld(run) > 0;
const reservedCash = order => orderIsOpen(order) && order.side === "Buy" ? (order.quantity - (order.filled ?? 0)) * order.price : 0;
const orderRun = order => runs.find(run => run.id === order.run);
const fillPrice = order => order.price ?? sampleMark[orderRun(order).symbol];

function deployFacts(entries) {
  return `<dl class="deploy-facts">${entries.map(([label, value]) =>
    `<div><dt>${label}</dt><dd>${value}</dd></div>`).join("")}</dl>`;
}

function ledgerLink() {
  const query = new URLSearchParams();
  if (params.has("theme")) query.set("theme", params.get("theme"));
  if (mode === "live") query.set("mode", "live");
  return `./deploy.html?${query}`;
}

function announce(message) {
  const status = document.querySelector("#deploy-message");
  status.hidden = false;
  status.textContent = message;
}

function confirmAction(title, copy, action) {
  const dialog = document.querySelector("#deploy-confirm");
  dialog.querySelector("h2").textContent = title;
  dialog.querySelector("p").textContent = copy;
  dialog.querySelector("#confirm-action").textContent = title;
  dialog.returnValue = "";
  dialog.addEventListener("close", () => {
    if (dialog.returnValue === "confirm") action();
  }, { once: true });
  dialog.showModal();
}

function renderAccount() {
  const account = document.querySelector("#paper-account");
  const blocked = orders.reduce((total, order) => total + reservedCash(order), 0);
  const cash = orders.reduce((total, order) => total +
    filledQuantity(order) * fillPrice(order) * (order.side === "Buy" ? -1 : 1), 250000);
  account.hidden = false;
  account.innerHTML = `
    <div class="paper-account-heading">
      <div><h2 id="paper-account-title" tabindex="-1">Paper account</h2><p>Sample feed connected · 18 Dec, 10:35 IST</p></div>
      <div class="deploy-actions">
        <button type="button" class="action" id="pause-all" ${runs.some(run => run.status === "Running") ? "" : "disabled"}>Pause all</button>
      </div>
    </div>
    ${deployFacts([["Cash", money(cash)], ["Blocked cash", money(blocked)], ["Available cash", money(cash - blocked)]])}`;
  account.querySelector("#pause-all").addEventListener("click", () => confirmAction(
    "Pause all paper runs",
    "Running strategies will stop placing new orders. Existing orders can still fill.",
    () => {
      for (const run of runs.filter(run => run.status === "Running")) pause(run);
      saveScenario();
      renderAccount();
      renderRuns();
      account.querySelector("#paper-account-title").focus();
      announce("All running paper strategies paused.");
    }
  ));
}

function pause(run) {
  run.activityBeforePause = run.note;
  run.status = "Paused";
  run.note = "Paused · Existing orders can still fill";
}

function refreshDetail(message) {
  saveScenario();
  renderDetail();
  renderOrders();
  document.querySelector("#deployment-overview").focus();
  announce(message);
}

function beginClose(run, keepShares) {
  for (const order of orders.filter(belongsTo(run)).filter(orderIsOpen)) {
    order.state = "Cancelled";
  }
  const shares = sharesHeld(run);
  if (keepShares) {
    run.status = "Soft-closed";
    run.note = shares ? "Shares retained after soft close" : "Soft-closed with no shares";
    run.softClosed = true;
  } else if (shares > 0) {
    run.status = "Closing";
    run.note = "Waiting for the square-off order to fill";
    orders.unshift({ id: Math.max(...orders.map(order => order.id)) + 1, run: run.id, day: 18,
      time: "10:36:00", side: "Sell", quantity: shares, price: sampleMark[run.symbol],
      type: "Market", state: "Open", squareOff: true, partialFirstFill: true });
  } else {
    run.status = "Finished";
    run.note = "Square-off complete · No shares remaining";
  }
  run.needsReview = false;
  refreshDetail(run.note);
}

function renderDetail() {
  document.querySelector("#deploy-context").innerHTML = `Run #${detail.id} · ${detail.symbol} · ${detail.tag} · Paper sample ${runStatus(detail)}`;
  const overview = document.querySelector("#deployment-overview");
  const run = detail;
  const shares = sharesHeld(run);
  const open = scopedOrders().filter(orderIsOpen);
  const squareOff = open.find(order => order.squareOff);
  const resumable = run.status === "Paused";
  const closable = isActive(run) && run.status !== "Closing";
  overview.innerHTML = `
    <section class="card">
      <div class="card-head"><div><h2>Run status</h2><p>${run.note}</p></div>${runStatus(run)}</div>
      ${deployFacts([["Allocation", money(performance[run.id].allocation)], ["Position", `${shares} ${run.symbol} ${run.unit ?? "shares"}`],
        ["Open orders", open.length], ["Blocked cash", money(open.reduce((total, order) => total + reservedCash(order), 0))]])}
      <div class="deploy-actions">
        ${run.status === "Running" ? '<button class="action" data-run-action="pause">Pause</button>' : ""}
        ${resumable ? `<button class="action primary" data-run-action="resume">${run.needsReview ? "Review and resume" : "Resume"}</button>` : ""}
        ${closable ? '<button class="action" data-run-action="soft">Soft close</button>' : ""}
        ${closable || hasRetainedShares(run) ? '<button class="action" data-run-action="square">Square off</button>' : ""}
        ${squareOff ? '<button class="action primary" data-run-action="fill">Simulate next fill</button>' : ""}
        ${resumable && !run.needsReview && open.length ? '<button class="action" data-run-action="paused-fill">Simulate open order fill</button>' : ""}
      </div>
    </section>
    <section class="card">
      <h2>Open orders</h2>
      ${open.length ? `<ul class="deploy-open-orders">${open.map(order => `<li>
        <a href="${runLink(run)}&amp;view=orders&amp;order=${order.id}">#${order.id} · ${order.side} ${order.quantity} ${run.symbol}</a>
        ${pill(order.state, "blue")}${order.filled ? `<small>${order.filled} filled</small>` : ""}
      </li>`).join("")}</ul>` : "<p>No open orders for this run.</p>"}
    </section>`;
  renderStats(run);
}

document.querySelector("#deployment-overview").addEventListener("click", event => {
  const action = event.target.closest("[data-run-action]")?.dataset.runAction;
  const run = detail;
  if (action === "pause") {
    pause(run);
    refreshDetail(run.note);
  } else if (action === "resume") {
    const resume = () => {
      run.status = "Running";
      run.note = run.activityBeforePause ?? "Waiting for the next market update";
      run.needsReview = false;
      refreshDetail("Run resumed. Past signals will not place new orders.");
    };
    if (run.needsReview) confirmAction("Resume after feed review",
      "The sample feed is back. The latest open order and reserved cash are shown on this run. Resuming won't act on signals from the gap.", resume);
    else resume();
  } else if (action === "soft" || action === "square") {
    const keepShares = action === "soft";
    const open = scopedOrders().filter(orderIsOpen);
    const blocked = money(open.reduce((total, order) => total + reservedCash(order), 0));
    confirmAction(keepShares ? "Soft close" : "Square off",
      `Cancel ${open.length} open orders and release ${blocked} in reservations when cancellation is confirmed. ${keepShares ? "Retain" : "Sell"} ${sharesHeld(run)} ${run.symbol} ${run.unit ?? "shares"}.`,
      () => beginClose(run, keepShares));
  } else if (action === "fill" || action === "paused-fill") {
    const order = scopedOrders().find(order => orderIsOpen(order) && (action === "fill" ? order.squareOff : !order.squareOff));
    if (!order) return;
    const fill = order.partialFirstFill ? Math.ceil(order.quantity / 2) : order.quantity - filledQuantity(order);
    order.filled = filledQuantity(order) + fill;
    order.state = order.filled === order.quantity ? "Filled" : "Partially filled";
    if (action === "fill") {
      if (sharesHeld(run) === 0) {
        run.status = "Finished";
        run.note = "Square-off complete · No shares remaining";
      } else {
        order.state = "Cancelled";
        orders.unshift({ ...order, id: Math.max(...orders.map(order => order.id)) + 1, quantity: sharesHeld(run),
          filled: 0, time: "10:37:00", state: "Open", partialFirstFill: false });
        run.note = "Partial square-off · Waiting for the remaining shares to sell";
      }
    }
    if (!run.softClosed) performance[run.id] = samplePerformance(run, performance[run.id].allocation);
    refreshDetail(`${fill} ${run.unit ?? "shares"} filled. ${run.note}`);
  }
});

const pill = (label, color = "") => `<span class="pill dot ${color}">${label}</span>`;
const runStatus = run => pill(run.status, statuses[run.status]);
const runLink = run => {
  const query = new URLSearchParams({ run: run.id });
  if (params.has("theme")) query.set("theme", params.get("theme"));
  return `./deploy.html?${query}`;
};
const table = (caption, headers, rows) => `
  <div class="table-frame" tabindex="0" role="region" aria-label="${caption}">
    <table><caption class="sr-only">${caption}</caption>
      <thead><tr>${headers.map(label => `<th scope="col">${label}</th>`).join("")}</tr></thead>
      <tbody>${rows.map(([first, ...cells]) => `<tr><th scope="row">${first}</th>${cells.map(cell => `<td>${cell}</td>`).join("")}</tr>`).join("")}</tbody>
    </table>
  </div>`;

function orderbook(visible) {
  if (mode === "live") return '<p class="card empty-orders">No live orders in this preview.</p>';
  if (!visible.length) {
    return `<p class="card empty-orders">${detail && !scopedOrders().length ? "No orders for this deployment yet." : "No orders match these filters."}</p>`;
  }
  return table("Orderbook",
    ["Order", "Time (IST)", "Deployment", "Tag", "Symbol", "Side / Qty", "Price", "Type", "Status"],
    visible.map(order => {
      const run = orderRun(order);
      return [
      `<span id="order-${order.id}">#${order.id}</span>`, `${order.day} Dec<small>${order.time}</small>`,
      detail ? `<span class="run-name">${detail.name}</span><small>Run #${detail.id}</small>`
        : `<a href="${runLink(run)}&amp;view=orders&amp;order=${order.id}" aria-label="Open order #${order.id} in run #${order.run}"><span class="run-name">${run.name}</span><small>Run #${order.run}</small></a>`,
      run.tag, run.symbol,
      `${run.short ? (order.side === "Sell" ? "Sell short" : "Buy to cover") : order.side} · ${order.quantity}${order.filled != null ? `<small>${order.filled} filled</small>` : ""}`,
      money(fillPrice(order)), order.type,
      pill(order.state, { Filled: "green", Open: "blue", Rejected: "amber", "Partially filled": "amber" }[order.state]),
    ];
  }));
}

const runFilters = [
  ["Needs attention", needsAttention],
  ["Active", isActive],
  ["Retained shares", hasRetainedShares],
  ["Completed", run => !isActive(run) && !hasRetainedShares(run)],
  ["All deployments", () => true],
];
let runFilter = activeRuns.some(needsAttention) ? "Needs attention" : "Active";

function runTable(caption, visible) {
  if (!visible.length) return '<p class="card empty-orders">No deployments in this view.</p>';
  return table(
    caption, ["Strategy", "Status", "Instrument", "Deployed (IST)", "Tag", "Activity"],
    visible.map(run => [
      `<a href="${runLink(run)}"><span class="run-name">${run.name}</span><small>Run #${run.id}</small></a>`,
      runStatus(run), run.symbol, run.since, run.tag, run.note,
    ]));
}

function renderRuns() {
  if (mode === "live") {
    document.querySelector("#run-results").innerHTML = '<p class="card empty-orders">No live deployments in this preview.</p>';
    return;
  }
  const visible = activeRuns.filter(runFilters.find(([label]) => label === runFilter)[1]);
  summary.innerHTML = runFilters.map(([label, match]) => `
    <button type="button" class="metric" data-status="${label}" aria-pressed="${runFilter === label}">
      <span>${label}</span>
      <strong>${activeRuns.filter(match).length}</strong>
    </button>`).join("");
  document.querySelector("#run-results").innerHTML = runTable(runFilter, visible);
  const retained = activeRuns.filter(run => hasRetainedShares(run) && !visible.includes(run));
  document.querySelector("#retained-runs").innerHTML = retained.length
    ? `<h2>Retained positions</h2>${runTable("Retained positions", retained)}` : "";
}

const scopedOrders = () => mode === "live" ? [] : detail ? orders.filter(belongsTo(detail)) : orders;

function renderOrders() {
  const { time, strategy, tag } = Object.fromEntries(new FormData(orderFilters));
  const orderSource = scopedOrders();
  const visible = orderSource.filter(order => (time !== "session" || order.day === 18)
    && (time !== "week" || order.day >= 12)
    && (!strategy || orderRun(order).name === strategy)
    && (!tag || orderRun(order).tag === tag));
  document.querySelector("#order-count").textContent = mode === "live" ? "" : `${visible.length} of ${orderSource.length} orders · Dec 2026 · IST`;
  document.querySelector("#order-results").innerHTML = orderbook(visible);
  if (linkedOrder && /^\d+$/.test(linkedOrder)) {
    const target = document.getElementById(`order-${linkedOrder}`)?.closest("tr");
    if (target) {
      target.classList.add("linked-order");
      target.tabIndex = -1;
    }
  }
}

let stopStats = () => {};
function renderStats(run) {
  stopStats();
  const { allocation, realized, unrealized, equity } = performance[run.id];
  const pnl = realized + unrealized;
  const hasHistory = equity.length > 1;
  let peak = allocation;
  const drawdown = equity.map(value => {
    peak = Math.max(peak, value);
    return value / peak - 1;
  });
  const maxDrawdown = hasHistory ? Math.min(...drawdown) : null;
  const runOrders = scopedOrders();
  const changes = equity.slice(1).map((value, i) => value / equity[i] - 1);
  const rollingReturns = equity.slice(3).map((value, i) => value / equity[i] - 1);
  const tone = value => value < 0 ? "stats-loss" : value > 0 ? "positive" : "";
  const kpis = [
    ["Total P&L before fees", money(pnl), tone(pnl)],
    ["Total return before fees", percent.format(pnl / allocation), tone(pnl)],
    ["Max drawdown", maxDrawdown === null ? "Not available" : percent.format(maxDrawdown), tone(maxDrawdown)],
    ["Realized P&L before fees", money(realized), tone(realized)],
    ["Filled orders", runOrders.filter(order => order.state === "Filled").length, ""],
  ];
  const report = document.querySelector("#deployment-stats");
  const charts = hasHistory ? [
    ["equity", "Equity curve", equity, money, "--accent"],
    ["drawdown", "Drawdown", drawdown, percent.format, "--alert-text"],
  ] : [];
  if (rollingReturns.length > 1) {
    charts.push(["rolling", "Rolling return · 3 marks", rollingReturns, percent.format, "--accent"]);
  }
  report.innerHTML = `
    <dl class="stats-kpis">${kpis.map(([label, value, color]) => `
      <div><dt>${label}</dt><dd class="${color}">${value}</dd></div>`).join("")}</dl>
    ${hasHistory ? "" : '<p class="card">Not enough equity history for charts yet.</p>'}
    ${charts.map(([id, title, values, format]) => `
      <section class="card stats-card">
        <h2>${title}</h2>
        <canvas id="${id}-chart" class="stats-chart" role="img"
          aria-label="${title}: sample values from ${format(values[0])} to ${format(values.at(-1))}"></canvas>
      </section>`).join("")}
    ${changes.length > 1 ? `<section class="card stats-card">
      <h2>Return distribution</h2>
      ${deployFacts([
        ["Positive marks", changes.filter(value => value > 0).length],
        ["Flat marks", changes.filter(value => value === 0).length],
        ["Negative marks", changes.filter(value => value < 0).length],
      ])}
    </section>` : ""}
    <section class="card stats-card">
      <h2>Run metrics</h2>
      ${deployFacts([
        ["Starting allocation", money(allocation)],
        ["Latest equity before fees", equity.length ? money(equity.at(-1)) : "Not available"],
        ["Unrealized P&L before fees", money(unrealized)],
        ["Orders placed", runOrders.length],
        ["Open orders", runOrders.filter(orderIsOpen).length],
        ["Cancelled / rejected", runOrders.filter(order => ["Cancelled", "Rejected"].includes(order.state)).length],
        ["Filled turnover before fees", money(runOrders.reduce((total, order) => total + filledQuantity(order) * fillPrice(order), 0))],
      ])}
    </section>`;

  const redraw = () => charts.forEach(([id, , values, format, color]) =>
    drawHistory(report.querySelector(`#${id}-chart`), values, format, color));
  const observer = new ResizeObserver(redraw);
  observer.observe(report);
  window.addEventListener("trend-buddy-theme-change", redraw);
  stopStats = () => {
    observer.disconnect();
    window.removeEventListener("trend-buddy-theme-change", redraw);
  };
}

function drawHistory(canvas, values, format, color) {
  const { width, height } = canvas.getBoundingClientRect();
  if (width <= 80 || height === 0) return;
  const ratio = window.devicePixelRatio || 1;
  canvas.width = width * ratio;
  canvas.height = height * ratio;
  const ctx = canvas.getContext("2d");
  ctx.scale(ratio, ratio);
  const styles = getComputedStyle(canvas);
  const left = 68;
  const top = 14;
  const bottom = height - 30;
  const right = width - 10;
  const high = Math.max(...values);
  const low = Math.min(...values);
  const range = high - low || Math.abs(high * .01) || .001;
  const y = value => top + (high - value) / range * (bottom - top);

  ctx.font = "11px system-ui";
  ctx.fillStyle = styles.getPropertyValue("--muted");
  ctx.strokeStyle = styles.getPropertyValue("--border");
  for (let mark = 0; mark < 4; mark++) {
    const value = high - range * mark / 3;
    const lineY = y(value);
    ctx.beginPath();
    ctx.moveTo(left, lineY);
    ctx.lineTo(right, lineY);
    ctx.stroke();
    ctx.fillText(format(value), 0, lineY + 4);
  }
  ctx.fillText("Start", left, height - 9);
  ctx.textAlign = "right";
  ctx.fillText("Latest", right, height - 9);
  ctx.beginPath();
  values.forEach((value, index) => {
    const x = left + (right - left) * index / Math.max(1, values.length - 1);
    if (index === 0) ctx.moveTo(x, y(value));
    else ctx.lineTo(x, y(value));
  });
  ctx.strokeStyle = styles.getPropertyValue(color);
  ctx.lineWidth = 2;
  ctx.stroke();
  ctx.lineTo(right, bottom);
  ctx.lineTo(left, bottom);
  ctx.closePath();
  ctx.globalAlpha = .1;
  ctx.fillStyle = ctx.strokeStyle;
  ctx.fill();
}

function bindTabs(tablist, views, initial) {
  const tabs = [...tablist.querySelectorAll('[role="tab"]')];
  function activate(tab) {
    const url = new URL(location.href);
    const view = views[tabs.indexOf(tab)];
    if (view) url.searchParams.set("view", view);
    else url.searchParams.delete("view");
    history.replaceState(history.state, "", url);
  }
  function select(tab, focus = false) {
    for (const button of tabs) {
      const selected = button === tab;
      button.setAttribute("aria-selected", String(selected));
      button.tabIndex = selected ? 0 : -1;
      document.getElementById(button.getAttribute("aria-controls")).hidden = !selected;
    }
    if (focus) tab.focus();
  }
  tabs.forEach((tab, index) => {
    tab.addEventListener("click", () => {
      select(tab);
      activate(tab);
    });
    tab.addEventListener("keydown", event => {
      const targets = {
        ArrowLeft: tabs[(index + tabs.length - 1) % tabs.length],
        ArrowRight: tabs[(index + 1) % tabs.length],
        Home: tabs[0], End: tabs.at(-1),
      };
      const target = targets[event.key];
      if (!target) return;
      event.preventDefault();
      select(target, true);
      activate(target);
    });
  });
  select(tabs[views.indexOf(initial)]);
}

if (runId !== null) {
  preview.querySelector(".deploy-tabs").hidden = true;
  document.querySelector("#deployments").hidden = true;
  document.querySelector("#deploy-back").hidden = false;
  const previous = samePreview ? new URL(document.referrer) : null;
  document.querySelector("#deploy-back").href = previous?.searchParams.get("view") === "orders"
      && !previous.searchParams.has("run") && !previous.searchParams.has("mode")
    ? previous.href : ledgerLink();
  if (detail) {
    document.title = `Trend Buddy | Deployment #${detail.id}`;
    document.querySelector("#page-title").textContent = detail.name;
    document.querySelector("#detail-tabs").hidden = false;
    document.querySelector("#orderbook").setAttribute("aria-labelledby", "run-orders-tab");
    renderDetail();
    const views = ["overview", "stats", "orders"];
    const requested = params.get("view");
    bindTabs(document.querySelector("#detail-tabs"), views, views.includes(requested) ? requested :
      isActive(detail) || sharesHeld(detail) > 0 ? "overview" : "stats");
  } else {
    document.querySelector("#page-title").textContent = "Deployment unavailable";
    document.querySelector("#deploy-context").textContent = mode === "live"
      ? "Live market preview · No orders are sent"
      : "Select a deployment from the ledger.";
  }
} else {
  summary.addEventListener("click", event => {
    const button = event.target.closest("[data-status]");
    if (!button) return;
    runFilter = button.dataset.status;
    renderRuns();
    summary.querySelector('[aria-pressed="true"]').focus();
  });
  bindTabs(preview.querySelector(".deploy-tabs"), ["", "orders"], params.get("view") === "orders" ? "orders" : "");
  if (mode === "paper") renderAccount();
  renderRuns();
}

function saveOrderFilters() {
  const url = new URL(location.href);
  for (const [name, value] of new FormData(orderFilters)) {
    if (value && value !== "all") url.searchParams.set(name, value);
    else url.searchParams.delete(name);
  }
  history.replaceState(history.state, "", url);
  renderOrders();
}

if (!runId || detail) {
  if (detail) {
    for (const choice of orderFilters.querySelectorAll(".order-choice")) {
      choice.hidden = true;
      choice.querySelector('input[type="hidden"]').disabled = true;
    }
  }
  const time = orderFilters.elements.time;
  const initialTime = params.get("time");
  const targetOrder = detail && scopedOrders().find(order => String(order.id) === linkedOrder);
  if (["session", "week"].includes(initialTime)) {
    time.value = initialTime;
    if (targetOrder && (initialTime === "session" ? targetOrder.day !== 18 : targetOrder.day < 12)) {
      time.value = "all";
      saveOrderFilters();
    }
  }
  for (const [name, key] of [["strategy", "name"], ["tag", "tag"]]) {
    if (detail) break;
    const popover = document.getElementById(`${name}-options`);
    const triggerValue = document.getElementById(`${name}-value`);
    const all = triggerValue.textContent;
    const selected = orderFilters.elements[name];
    const search = popover.querySelector('input[type="search"]');
    const list = popover.querySelector(".order-choice-list");
    const status = popover.querySelector('[role="status"]');
    const initial = params.get(name);
    if (activeRuns.some(run => run[key] === initial)) {
      selected.value = initial;
      triggerValue.textContent = initial;
    }
    function updateChoices() {
      const choices = [...new Set(activeRuns.map(run => run[key]))].sort((a, b) => a.localeCompare(b));
      const query = search.value.trim().toLowerCase();
      const matches = choices.filter(value => value.toLowerCase().includes(query));
      list.replaceChildren(...["", ...matches].map(value => {
        const option = document.createElement("button");
        option.type = "button";
        option.value = value;
        option.textContent = value || all;
        option.setAttribute("aria-pressed", String(value === selected.value));
        return option;
      }));
      status.textContent = query && !matches.length ? "No matching options" : "";
    }
    popover.addEventListener("beforetoggle", event => {
      if (event.newState !== "open") return;
      search.value = "";
      updateChoices();
    });
    search.addEventListener("input", updateChoices);
    popover.addEventListener("keydown", event => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      popover.hidePopover();
    });
    list.addEventListener("click", event => {
      const option = event.target.closest("button");
      if (!option) return;
      selected.value = option.value;
      triggerValue.textContent = option.textContent;
      popover.hidePopover();
      saveOrderFilters();
    });
    orderFilters.addEventListener("reset", () => {
      selected.value = "";
      triggerValue.textContent = all;
      popover.hidePopover();
    });
  }
  time.addEventListener("change", saveOrderFilters);
  document.querySelector("#clear-order-filters").addEventListener("click", () => {
    orderFilters.reset();
    saveOrderFilters();
  });
  orderFilters.addEventListener("submit", event => event.preventDefault());
  renderOrders();
  if (targetOrder) {
    const row = document.getElementById(`order-${targetOrder.id}`)?.closest("tr");
    row?.focus();
  }
}

window.addEventListener("pageshow", event => {
  if (!event.persisted || mode !== "paper") return;
  restoreScenario();
  if (detail) {
    detail = runs.find(run => String(run.id) === runId);
    if (detail) renderDetail();
    else location.replace(ledgerLink());
  } else {
    renderAccount();
    renderRuns();
  }
  renderOrders();
});
