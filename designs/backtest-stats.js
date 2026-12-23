// Visual prototype only. The daily paths and benchmark are synthetic, not backtest output.
import { runs } from './backtest-samples.js';
import { instruments, multiRun } from './backtest-multi-sample.js';

const query = new URLSearchParams(location.search);
const runId = query.get('run') ?? '106';
const run = runs.find(sample => String(sample.id) === runId && sample.state === 'completed');
const report = document.querySelector('#stats-report');
const back = new URL(document.querySelector('#stats-back').href);
if (query.has('theme')) back.searchParams.set('theme', query.get('theme'));
document.querySelector('#stats-back').href = back.href;

const capital = 250000;
const day = 86400000;
const currency = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0 });
const signedMoney = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0, signDisplay: 'exceptZero' });
const fmtDate = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', timeZone: 'UTC' });
const pct = value => `${(100 * value).toFixed(2)}%`;
const signedPct = value => value > 0 ? `+${pct(value)}` : pct(value);
const mean = values => values.reduce((sum, value) => sum + value, 0) / values.length;
const sd = values => Math.sqrt(mean(values.map(value => (value - mean(values)) ** 2)));
const tone = value => value < 0 ? 'stats-loss' : 'positive';

function samplePath(run) {
  const [first, last] = run.range.split(' – ');
  const start = Date.parse(`${first} ${last.slice(-4)} UTC`);
  const end = Date.parse(`${last} UTC`);
  const dates = [];
  for (let at = start; at <= end; at += day) {
    if (new Date(at).getUTCDay() % 6 !== 0) dates.push(at);
  }
  if (run === multiRun) {
    let cash = capital;
    const positions = instruments.map(() => 0);
    const portfolio = [capital, ...dates.map((_, index) => {
      let marketValue = 0;
      instruments.forEach((instrument, slot) => {
        for (const fill of instrument.fills.filter(order => order.day === index)) {
          const shares = fill.side === 'Buy' ? fill.quantity : -fill.quantity;
          positions[slot] += shares;
          cash -= shares * fill.price;
        }
        marketValue += positions[slot] * instrument.candles[index].close;
      });
      return cash + marketValue;
    })];
    const benchmark = [capital, ...dates.map((_, index) =>
      instruments.reduce((equity, { candles }) =>
        equity + capital / instruments.length * candles[index].close / candles[0].close, 0))];
    return { dates, portfolio, benchmark };
  }

  const steps = dates.length;
  const portfolio = [capital, ...dates.map((_, index) => {
    const fraction = (index + 1) / steps;
    const variation = Math.sin(Math.PI * fraction) *
      (4400 * Math.sin(index * .27 + run.id) + 2800 * Math.cos(index * 1.44));
    return capital + fraction * run.pnl + variation;
  })];
  const benchmark = [capital, ...dates.map((_, index) => {
    const fraction = (index + 1) / steps;
    return capital * (1 + .029 * fraction + .013 * Math.sin(3 * Math.PI * fraction) + .004 * Math.sin(index * 1.7));
  })];
  return { dates, portfolio, benchmark };
}

function drawdowns(values, dates) {
  let peak = values[0];
  let peakIndex = 0;
  let episode = null;
  const episodes = [];
  const points = values.map((value, index) => {
    if (value >= peak) {
      if (episode) episodes.push({ ...episode, recovered: dates[index - 1] });
      episode = null;
      peak = value;
      peakIndex = index;
      return 0;
    }
    const depth = value / peak - 1;
    episode ??= { start: dates[Math.max(0, peakIndex - 1)], depth: 0 };
    if (depth < episode.depth) Object.assign(episode, { depth, trough: dates[index - 1] });
    return depth;
  });
  if (episode) episodes.push(episode);
  return { points, episodes: episodes.sort((a, b) => a.depth - b.depth) };
}

function groupedReturns(dates, returns, keyFor) {
  const groups = new Map();
  dates.forEach((date, index) => {
    const key = keyFor(date);
    groups.set(key, (groups.get(key) ?? 1) * (1 + returns[index]));
  });
  return [...groups].map(([label, factor]) => [label, factor - 1]);
}

function reportCard(id, title, content) {
  return `<section class="card stats-card" id="${id}" aria-labelledby="${id}-title">
    <h2 id="${id}-title">${title}</h2>${content}</section>`;
}

function heatmap(cells) {
  return `<dl class="stats-heatmap">${cells.map(([label, value]) => `<div class="${tone(value)}"
    style="--heat:${Math.min(30, 7 + Math.abs(value) * 580).toFixed(1)}%"><dt>${label}</dt><dd>${signedPct(value)}</dd></div>`).join('')}</dl>`;
}

function chart(id, description) {
  return `<canvas id="${id}" class="stats-chart" role="img" aria-label="${description}">${description}</canvas>`;
}

function drawChart(element, dates, series, format, includeZero = false) {
  const { width, height } = element.getBoundingClientRect();
  if (!width || !height) return;
  const pixelRatio = window.devicePixelRatio || 1;
  element.width = width * pixelRatio;
  element.height = height * pixelRatio;
  const ctx = element.getContext('2d');
  ctx.scale(pixelRatio, pixelRatio);
  const theme = getComputedStyle(element);
  const values = series.flatMap(line => line.values);
  if (includeZero) values.push(0);
  const min = Math.min(...values);
  const max = Math.max(...values);
  const padding = (max - min || 1) * .12;
  const low = min - padding;
  const high = max + padding;
  const left = 66;
  const right = width - 12;
  const top = 12;
  const bottom = height - 31;
  const x = index => left + index / Math.max(1, dates.length - 1) * (right - left);
  const y = value => top + (high - value) / (high - low) * (bottom - top);
  ctx.font = '11px system-ui';
  ctx.fillStyle = theme.getPropertyValue('--muted');
  ctx.strokeStyle = theme.getPropertyValue('--border');
  for (let grid = 0; grid <= 4; grid++) {
    const value = high - (high - low) * grid / 4;
    const pos = y(value);
    ctx.beginPath();
    ctx.moveTo(left, pos);
    ctx.lineTo(right, pos);
    ctx.stroke();
    ctx.fillText(format(value), 0, pos + 4);
  }
  ctx.textAlign = 'center';
  const ticks = width < 430 ? 3 : 5;
  for (let tick = 0; tick < ticks; tick++) {
    const index = Math.round((dates.length - 1) * tick / (ticks - 1));
    ctx.textAlign = tick === ticks - 1 ? 'right' : 'center';
    ctx.fillText(fmtDate.format(dates[index]), x(index), height - 9);
  }
  for (const { values: points, color, dashed, fill } of series) {
    const offset = dates.length - points.length;
    ctx.beginPath();
    points.forEach((value, index) => {
      if (index === 0) ctx.moveTo(x(offset), y(value));
      else ctx.lineTo(x(index + offset), y(value));
    });
    ctx.strokeStyle = theme.getPropertyValue(color);
    ctx.lineWidth = 2;
    ctx.setLineDash(dashed ? [5, 4] : []);
    ctx.stroke();
    if (fill) {
      const baseline = includeZero ? y(0) : bottom;
      ctx.lineTo(x(dates.length - 1), baseline);
      ctx.lineTo(x(offset), baseline);
      ctx.closePath();
      ctx.globalAlpha = .1;
      ctx.fillStyle = ctx.strokeStyle;
      ctx.fill();
      ctx.globalAlpha = 1;
    }
  }
}

function reportViews(view) {
  const statsURL = new URL(location.href);
  statsURL.hash = '';
  statsURL.searchParams.delete('view');
  const tradesURL = new URL(statsURL);
  tradesURL.searchParams.set('view', 'trades');
  return `<nav class="stats-views" aria-label="Backtest views">
    <a href="${statsURL.href}" ${view === 'stats' ? 'aria-current="page"' : ''}>Portfolio stats</a>
    <a href="${tradesURL.href}" ${view === 'trades' ? 'aria-current="page"' : ''}>Trade explorer</a>
  </nav>`;
}

function showReport(run) {
  const { dates, portfolio, benchmark } = samplePath(run);
  const benchmarkLabel = run === multiRun ? 'Equal-weight basket' : 'NIFTY 50';
  const dateAxis = [dates[0] - day, ...dates];
  const changes = values => values.slice(1).map((value, index) => value / values[index] - 1);
  const returns = changes(portfolio);
  const risk = drawdowns(portfolio, dates);
  const maxDrawdown = Math.min(...risk.points);
  const sharpe = values => mean(values) / sd(values) * Math.sqrt(252);
  const volatility = values => sd(values) * Math.sqrt(252);
  const positiveShare = values => values.filter(value => value > 0).length / values.length;
  const total = portfolio.at(-1) / capital - 1;
  const benchTotal = benchmark.at(-1) / capital - 1;
  const sorted = [...returns].sort((a, b) => a - b);
  const tail = sorted.slice(0, Math.max(1, Math.ceil(sorted.length * .05)));
  let streak = 0;
  let longestStreak = 0;
  for (const value of returns) {
    streak = value < 0 ? streak + 1 : 0;
    longestStreak = Math.max(longestStreak, streak);
  }
  const horizonRows = [['20 sessions', 20], ['60 sessions', 60], ['Full period', returns.length]]
    .map(([label, count]) => {
      if (count > returns.length) return `<tr><th scope="row">${label}</th><td colspan="3">Not enough history</td></tr>`;
      const values = portfolio.slice(-(count + 1));
      const change = values.at(-1) / values[0] - 1;
      const depth = Math.min(...drawdowns(values, dates.slice(-count)).points);
      return `<tr><th scope="row">${label}</th><td class="${tone(change)}">${signedPct(change)}</td>
        <td class="stats-loss">${pct(depth)}</td><td>${pct(volatility(returns.slice(-count)))}</td></tr>`;
    }).join('');
  const monthly = groupedReturns(dates, returns, date => new Intl.DateTimeFormat('en-GB', { month: 'short', year: 'numeric', timeZone: 'UTC' }).format(date));
  const weekly = groupedReturns(dates, returns, date => {
    const weekday = new Date(date).getUTCDay();
    return fmtDate.format(date - ((weekday + 6) % 7) * day);
  });

  const kpis = [
    ['Net P&L', signedMoney.format(run.pnl), tone(run.pnl)],
    ['Total return', signedPct(total), tone(total)],
    ['Max drawdown', pct(maxDrawdown), 'stats-loss'],
    ['Sharpe ratio', sharpe(returns).toFixed(2), ''],
    ['Trades', run.trades, ''],
  ];
  const facts = [
    ['Starting capital', currency.format(capital)], ['Ending equity', currency.format(portfolio.at(-1))],
    ['Benchmark return', signedPct(benchTotal)], ['Excess return', `${((total - benchTotal) * 100).toFixed(2)} pp`],
    ['Annualised volatility', pct(volatility(returns))], ['Positive sessions', pct(positiveShare(returns))],
    ['Best session', signedPct(sorted.at(-1))], ['Worst session', pct(sorted[0])],
    ['Longest losing streak', `${longestStreak} sessions`], ['5% session VaR', pct(tail.at(-1))], ['5% expected shortfall', pct(mean(tail))],
  ];
  const bins = Array.from({ length: 9 }, () => 0);
  const span = Math.ceil(Math.max(Math.abs(sorted[0]), Math.abs(sorted.at(-1))) * 1000) / 1000;
  const binWidth = 2 * span / bins.length;
  returns.forEach(value => bins[Math.min(8, Math.floor((value + span) / binWidth))]++);
  const distribution = `<div class="stats-histogram" aria-label="Session return distribution">
    ${bins.map((count, index) => {
      const from = -span + index * binWidth;
      return `<div class="stats-bin" title="${pct(from)} to ${pct(from + binWidth)}: ${count} sessions">
        <span class="stats-bin-count">${count}</span><span class="stats-bar ${index < 4 ? 'stats-loss' : 'positive'}"
        style="--bar:${count / Math.max(...bins) * 100}%"></span>
        <small>${pct(from + binWidth / 2)}</small></div>`;
    }).join('')}</div>`;

  report.innerHTML = `
    <header class="stats-heading"><div>
      <p class="stats-context">Backtest #${run.id} · ${run.version} <span class="pill green dot">Completed</span></p>
      <h1>${run.name}</h1><p class="stats-subtitle">${run.symbol} · ${run.interval} candles · ${run.range}</p>
    </div><button class="action" id="stats-print" type="button">Print report</button></header>
    ${run === multiRun ? reportViews('stats') : ''}
    <p class="stats-disclaimer">Sample report · equity and benchmark paths are simulated.</p>
    <nav class="stats-nav" aria-label="Report sections">
      <a href="#performance">Performance</a><a href="#risk">Risk</a><a href="#seasonality">Seasonality</a>
      <a href="#distribution">Distribution</a><a href="#metrics">Metrics</a>
    </nav>
    <dl class="stats-kpis">${kpis.map(([name, value, cls]) => `<div><dt>${name}</dt><dd class="${cls}">${value}</dd></div>`).join('')}</dl>
    ${reportCard('performance', 'Equity curve', `<div class="stats-chart-tools">
      <span class="stats-key">Strategy</span>
      <label class="stats-key benchmark"><input id="benchmark-toggle" type="checkbox" checked> ${benchmarkLabel} benchmark</label></div>
      ${chart('equity-chart', `Strategy equity ends at ${currency.format(portfolio.at(-1))} from ${currency.format(capital)}; sample benchmark returns ${pct(benchTotal)}.`)}`)}
    <div class="stats-pair">
      ${reportCard('risk', 'Drawdown', `<p>Change from the prior equity peak.</p>${chart('drawdown-chart', `Maximum drawdown: ${pct(maxDrawdown)}.`)}
        <h3>Worst drawdown episodes</h3>
        <div class="stats-table-wrap"><table><thead><tr><th scope="col">Peak</th><th scope="col">Trough</th><th scope="col">Depth</th><th scope="col">Recovered</th></tr></thead>
        <tbody>${risk.episodes.slice(0, 4).map(episode => `<tr><td>${fmtDate.format(episode.start)}</td><td>${fmtDate.format(episode.trough)}</td>
          <td class="stats-loss">${pct(episode.depth)}</td><td>${episode.recovered ? fmtDate.format(episode.recovered) : 'Open at end'}</td></tr>`).join('')}</tbody></table></div>`)}
      ${reportCard('rolling', 'Rolling performance', `<label class="stats-select">20-session window <select id="rolling-metric">
        <option value="sharpe">Sharpe ratio</option><option value="volatility">Annualised volatility</option><option value="positive">Positive sessions</option>
        </select></label>${chart('rolling-chart', '20-session rolling performance.')}
        <h3>Return and risk by horizon</h3>
        <div class="stats-table-wrap"><table><thead><tr><th scope="col">Horizon</th><th scope="col">Return</th>
          <th scope="col">Max drawdown</th><th scope="col">Ann. volatility</th></tr></thead><tbody>${horizonRows}</tbody></table></div>`)}
    </div>
    ${reportCard('seasonality', 'Seasonality', `<div class="stats-season">
      <div><h3>Monthly returns</h3>${heatmap(monthly)}</div>
      <div><h3>Weekly returns <small>Week starting · latest 12</small></h3>${heatmap(weekly.slice(-12))}</div>
      <div><h3>Benchmark comparison <small>Available 2026 sessions only</small></h3>
        ${heatmap([['Strategy', total], [benchmarkLabel, benchTotal]])}</div></div>`)}
    <div class="stats-pair">
      ${reportCard('distribution', 'Return distribution', `<p>Sessions by daily return. Mean session return: ${signedPct(mean(returns))}.</p>${distribution}`)}
      ${reportCard('metrics', 'Full-period metrics', `<dl class="allocation stats-metrics">${facts.map(([name, value]) => `<div><dt>${name}</dt><dd>${value}</dd></div>`).join('')}</dl>
        <p>Risk metrics use sample daily returns. Sharpe assumes a zero risk-free rate.</p>`)}
    </div>`;

  const benchmarkToggle = report.querySelector('#benchmark-toggle');
  const rollingMetric = report.querySelector('#rolling-metric');
  function redraw() {
    const equity = [{ values: portfolio, color: '--accent', fill: true }];
    if (benchmarkToggle.checked) equity.push({ values: benchmark, color: '--blue-text', dashed: true });
    drawChart(report.querySelector('#equity-chart'), dateAxis, equity, currency.format);
    drawChart(report.querySelector('#drawdown-chart'), dateAxis, [{ values: risk.points, color: '--alert-text', fill: true }], pct, true);
    const metrics = { sharpe, volatility, positive: positiveShare };
    const descriptor = rollingMetric.selectedOptions[0].text;
    const format = rollingMetric.value === 'sharpe' ? value => value.toFixed(1) : pct;
    const rolling = Array.from({ length: returns.length - 19 }, (_, index) => metrics[rollingMetric.value](returns.slice(index, index + 20)));
    const rollingChart = report.querySelector('#rolling-chart');
    rollingChart.setAttribute('aria-label', `20-session ${descriptor}. Latest value: ${format(rolling.at(-1))}.`);
    drawChart(rollingChart, dates.slice(19), [{ values: rolling, color: '--accent' }], format);
  }
  benchmarkToggle.addEventListener('change', redraw);
  rollingMetric.addEventListener('change', redraw);
  window.addEventListener('trend-buddy-theme-change', redraw);
  window.addEventListener('beforeprint', redraw);
  new ResizeObserver(redraw).observe(report);
  report.querySelector('#stats-print').addEventListener('click', () => window.print());
}

if (run === multiRun && query.get('view') === 'trades') {
  const { showTradeExplorer } = await import('./backtest-trades-prototype.js');
  showTradeExplorer(report, run, reportViews('trades'));
} else if (run) showReport(run);
else report.innerHTML = '<h1>Backtest stats unavailable</h1><p class="stats-subtitle">Choose a completed run from Backtests to view its report.</p>';
