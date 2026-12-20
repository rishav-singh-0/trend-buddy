// Prototype: a completed run's fill history, independent of the Replay feature.
import { instruments, sessions, sessionTimes } from './backtest-multi-sample.js';

// The static preview has no bundler. Match the version used by the frontend.
const lightweightCharts = await import('https://cdn.jsdelivr.net/npm/lightweight-charts@5.1.0/dist/lightweight-charts.standalone.production.mjs')
  .catch(() => null);

const price = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' });
const pnl = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' });
const fillCount = count => `${count} ${count === 1 ? 'fill' : 'fills'}`;
const events = sessions.map((_, day) => instruments.flatMap(instrument => instrument.fills
  .filter(fill => fill.day === day).map(fill => ({ ...fill, symbol: instrument.symbol }))));

export function showTradeExplorer(report, run, navigation) {
  let day = events.findIndex(fills => fills.length === Math.max(...events.map(session => session.length)));
  let symbol = events[day][0].symbol;
  report.innerHTML = `
    <header class="stats-heading"><div>
      <p class="stats-context">Backtest #${run.id} · ${run.version} <span class="pill green dot">Completed</span></p>
      <h1>${run.name}</h1>
      <p class="stats-subtitle">${run.symbol} · Shared account · Daily candles · ${run.range}</p>
    </div></header>
    ${navigation}
    <section class="card explorer-activity" aria-labelledby="activity-title">
      <header class="explorer-header">
        <div><h2 id="activity-title">Fill activity</h2><p>Buy and sell fills across all 5 symbols, by session.</p></div>
        <label class="explorer-picker">Session <select id="explorer-session">${sessions.map((date, index) =>
          `<option value="${index}">${date} · ${fillCount(events[index].length)}</option>`).join('')}</select></label>
      </header>
      <div class="explorer-timeline" role="group" aria-label="Fills by session">
        ${events.map((fills, index) => {
          const buys = fills.filter(fill => fill.side === 'Buy').length;
          const sells = fills.length - buys;
          const label = `${sessions[index]}: ${buys} buy, ${sells} sell`;
          return `<button type="button" data-session="${index}" title="${label}" aria-label="${label}">
            <span class="explorer-bar" aria-hidden="true">
              <i class="explorer-sell" style="--count:${sells}"></i><i class="explorer-buy" style="--count:${buys}"></i>
            </span><span class="explorer-tick" aria-hidden="true">${[0, 5, 10, 15, 20].includes(index) ? sessions[index].split(' ')[0] : ''}</span>
          </button>`;
        }).join('')}
      </div>
      <div class="explorer-axis"><span>November 2026</span><span><span><b class="explorer-buy">●</b> Buy</span><span><b class="explorer-sell">●</b> Sell</span></span></div>
    </section>
    <div class="explorer-workspace">
      <section class="card explorer-fills" aria-labelledby="fill-title">
        <h2 id="fill-title">Session fills</h2>
        <p id="explorer-day" role="status"></p>
        <div id="explorer-orders"></div>
      </section>
      <section class="card explorer-price" aria-labelledby="price-title">
        <header class="explorer-header">
          <div><h2 id="price-title">Price &amp; fills</h2><p>NSE · Daily · INR</p></div>
          <label class="explorer-picker">Symbol <select id="explorer-symbol">
            ${instruments.map(item => `<option>${item.symbol}</option>`).join('')}</select></label>
        </header>
        <div id="explorer-candles" role="group"></div>
        <p id="explorer-fill-detail" class="explorer-detail" role="status"></p>
      </section>
    </div>`;

  const sessionPicker = report.querySelector('#explorer-session');
  const symbolPicker = report.querySelector('#explorer-symbol');
  const plot = report.querySelector('#explorer-candles');
  const orders = report.querySelector('#explorer-orders');
  const detail = report.querySelector('#explorer-fill-detail');
  const days = [...report.querySelectorAll('[data-session]')];

  const chart = lightweightCharts?.createChart(plot, {
    autoSize: true,
    layout: { fontFamily: 'system-ui, sans-serif', fontSize: 11, attributionLogo: false },
    grid: { vertLines: { visible: false } },
    handleScroll: { vertTouchDrag: false },
  });
  const series = chart?.addSeries(lightweightCharts.CandlestickSeries, {
    borderVisible: false,
    lastValueVisible: false,
    priceLineVisible: false,
  });
  const markers = series && lightweightCharts.createSeriesMarkers(series);
  const themeColor = name => getComputedStyle(plot).getPropertyValue(name).trim();
  let chartSymbol;

  function applyChartTheme() {
    if (!chart) return;
    const border = themeColor('--border');
    chart.applyOptions({
      layout: { background: { color: themeColor('--surface') }, textColor: themeColor('--muted') },
      grid: { horzLines: { color: border } },
      rightPriceScale: { borderColor: border },
      timeScale: { borderColor: border },
    });
    const buy = themeColor('--explorer-buy');
    const sell = themeColor('--explorer-sell');
    series.applyOptions({ upColor: buy, wickUpColor: buy, downColor: sell, wickDownColor: sell });
  }

  function renderChart(instrument) {
    if (!chart) return;
    if (chartSymbol !== instrument.symbol) {
      series.setData(instrument.candles.map((candle, index) => ({ ...candle, time: sessionTimes[index] })));
      chartSymbol = instrument.symbol;
      chart.timeScale().fitContent();
    }
    markers.setMarkers(instrument.fills.map(fill => {
      const buy = fill.side === 'Buy';
      return {
        id: `fill-${fill.day}`,
        time: sessionTimes[fill.day],
        position: buy ? 'belowBar' : 'aboveBar',
        shape: buy ? 'arrowUp' : 'arrowDown',
        color: themeColor(buy ? '--explorer-buy' : '--explorer-sell'),
        text: fill.day === day ? fill.side : undefined,
      };
    }));
  }

  function render() {
    const instrument = instruments.find(item => item.symbol === symbol);
    const fills = events[day];
    const selected = instrument.fills.find(fill => fill.day === day);
    sessionPicker.value = day;
    symbolPicker.value = symbol;
    days.forEach((button, index) => button.setAttribute('aria-pressed', index === day));
    report.querySelector('#explorer-day').textContent = `${sessions[day]} · ${fillCount(fills.length)}`;
    orders.innerHTML = fills.length ? fills.map(fill => `
      <button type="button" class="explorer-order" data-symbol="${fill.symbol}" aria-pressed="${fill.symbol === symbol}">
        <span><strong>${fill.symbol}</strong><small>${fill.quantity} shares · ${price.format(fill.price)}</small></span>
        <span class="explorer-side explorer-${fill.side.toLowerCase()}">${fill.side}</span>
      </button>`).join('') : '<p class="explorer-empty">No executions this session.</p>';
    plot.setAttribute('aria-label', `${symbol} daily candlesticks with ${fillCount(instrument.fills.length)}. Use the session and symbol selectors to inspect fills.`);
    detail.innerHTML = selected
      ? `<strong class="explorer-${selected.side.toLowerCase()}">${selected.side} · ${sessions[day]}</strong>
         <span>${selected.quantity} shares at ${price.format(selected.price)}${selected.pnl === undefined ? '' : ` · Realized P&amp;L ${pnl.format(selected.pnl)}`}</span>`
      : instrument.fills.length ? `No ${symbol} fill on ${sessions[day]}.` : `No fills for ${symbol} in this run.`;
    renderChart(instrument);
  }

  function selectDay(index) {
    day = index;
    const fills = events[day];
    if (fills.length && !fills.some(fill => fill.symbol === symbol)) symbol = fills[0].symbol;
    render();
  }

  days.forEach((button, index) => button.addEventListener('click', () => selectDay(index)));
  sessionPicker.addEventListener('change', () => selectDay(Number(sessionPicker.value)));
  symbolPicker.addEventListener('change', () => { symbol = symbolPicker.value; render(); });
  orders.addEventListener('click', event => {
    const button = event.target.closest('[data-symbol]');
    if (!button) return;
    symbol = button.dataset.symbol;
    render();
    orders.querySelector(`[data-symbol="${symbol}"]`).focus();
  });
  chart?.subscribeClick(({ hoveredObjectId, time }) => {
    if (typeof hoveredObjectId !== 'string' || !hoveredObjectId.startsWith('fill-')) return;
    const index = sessionTimes.indexOf(time);
    if (index >= 0) selectDay(index);
  });
  window.addEventListener('trend-buddy-theme-change', () => {
    applyChartTheme();
    renderChart(instruments.find(item => item.symbol === symbol));
  });
  if (!chart) plot.textContent = 'Price chart unavailable. Select a session to inspect its fills.';
  applyChartTheme();
  render();
}
