const stateLinks = {
  first: 'First visit',
  returning: 'Needs attention',
  ready: 'No open issues',
  loading: 'Loading',
  unavailable: 'Status unavailable',
}
const requestedState = new URLSearchParams(location.search).get('state')
const state = Object.hasOwn(stateLinks, requestedState) ? requestedState : 'returning'
document.documentElement.dataset.state = state

const issues = {
  first: ['Paper feed unavailable', 'Historical replay is ready. Paper runs need an incoming market data feed.'],
  returning: ['Paper feed unavailable', 'No incoming market data feed is configured. You can still run historical backtests.'],
  ready: ['No open issues', 'No active paper runs need attention.'],
  loading: ['Checking workspace status…', 'You can open the Infosys example while this loads.'],
  unavailable: ['Workspace status unavailable', 'Reload to check for current issues. The Infosys example is still available.'],
}
const [issueTitle, issueBody] = issues[state]
const showIssue = state === 'returning'
const attention = `
  <section class="panel attention ${showIssue ? 'has-issue' : ''}" aria-labelledby="attention-title">
    <div class="panel-heading"><h2 id="attention-title">${state === 'first' ? 'Paper trading' : 'Needs attention'}</h2>${showIssue ? '<small class="warning">1 issue</small>' : ''}</div>
    <div class="row">
      <div>
        <h3 class="${showIssue || state === 'unavailable' ? 'warning' : ''}">${issueTitle}</h3>
        <p class="quiet">${issueBody}</p>
        ${showIssue ? '<details class="detail"><summary>Review feed status</summary><p>Feed setup is pending. There are no active paper runs or open paper orders in this preview.</p></details>' : ''}
      </div>
      ${state === 'unavailable' ? '<button type="button" id="reload">Reload</button>' : ''}
    </div>
  </section>`

const recent = `
  <section class="panel recent" aria-labelledby="recent-title">
    <div class="panel-heading"><h2 id="recent-title">Recent work</h2></div>
    ${state === 'first' ? '<div class="empty"><h3>No backtests yet</h3><p class="quiet">For your own backtests, start by importing an NSE candle snapshot in Market Data.</p></div>'
      : state === 'loading' ? '<p class="empty quiet" role="status">Loading recent work…</p>'
      : state === 'unavailable' ? '<p class="empty quiet">Recent work is unavailable. Reload to try again.</p>'
      : `<div class="row">
          <div><h3>Infosys moving-average backtest</h3><p class="quiet">INFY · 1 minute · 27 Nov 2026</p><p><small>Completed</small> <small class="positive">+₹11.00 net</small></p></div>
          <a class="button" href="replay.html?preview=saved-result">Open result</a>
        </div>`}
  </section>`

const firstVisit = '<section class="panel empty" aria-labelledby="import-title"><h2 id="import-title">Run your own backtest</h2><p class="quiet">Import an NSE candle snapshot in Market Data to check coverage before starting.</p></section>'
const dashboard = document.querySelector('.dashboard')
const hasResult = state === 'returning' || state === 'ready'
const summary = [
  ['Backtests', hasResult ? '1 completed' : state === 'first' ? 'None yet' : 'Unavailable'],
  ['Last backtest net P&L', hasResult ? '+₹11.00' : '—'],
  ['Paper feed', state === 'loading' ? 'Checking…' : state === 'unavailable' ? 'Unknown' : 'Unavailable'],
  ['Active paper runs', state === 'loading' || state === 'unavailable' ? '—' : '0'],
]
document.querySelector('.workspace-summary').innerHTML = summary.map(([label, value]) =>
  `<div><dt>${label}</dt><dd>${value}</dd></div>`).join('')
const chart = `
  <section class="panel" aria-labelledby="chart-title">
    <div class="panel-heading"><h2 id="chart-title">Infosys <small>INFY · NSE</small></h2><small>1 min · 27 Nov 2026</small></div>
    <div class="workspace-plot"><div class="workspace-chart" role="img" aria-label="Illustrative Infosys candlesticks for the 1-minute replay sample"></div><p class="plot-status quiet" role="status">Loading price chart…</p></div>
    <footer class="workspace-chart-footer">
      <small>Illustrative prices in INR · Times in IST</small>
      <details><summary>Chart credits</summary><p>TradingView Lightweight Charts™<br>Copyright (с) 2025 <a href="https://www.tradingview.com/">TradingView, Inc.</a></p></details>
    </footer>
  </section>`
const replayAction = `
  <section class="panel empty" aria-labelledby="replay-action">
    <h2 id="replay-action">Infosys example</h2>
    <p class="quiet">Follow a moving-average buy signal through to its simulated fill.</p>
    <p><a class="button primary" href="replay.html">Open Infosys replay</a></p>
  </section>`
const runs = hasResult ? `
  <section class="panel recent" aria-labelledby="recent-title">
    <div class="panel-heading"><h2 id="recent-title">Recent work</h2></div>
    <div class="workspace-runs">
      <table aria-labelledby="recent-title">
        <thead><tr><th scope="col">Backtest</th><th scope="col">Interval</th><th scope="col">Sample date</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Result</th></tr></thead>
        <tbody><tr><td>INFY moving-average crossover</td><td>1 min</td><td>27 Nov 2026</td><td>Completed</td><td class="positive">+₹11.00</td><td><a class="text-link" href="replay.html?preview=saved-result">Open result</a></td></tr></tbody>
      </table>
    </div>
  </section>` : recent
dashboard.innerHTML = chart + '<aside class="workspace-actions" aria-label="Dashboard actions">' +
  (state === 'first' ? replayAction + attention + firstVisit : attention + replayAction) + '</aside>' + runs
loadDashboardChart()
document.querySelector('#reload')?.addEventListener('click', () => { location.search = '?state=returning' })
document.querySelector('.preview-tools').innerHTML = '<span class="quiet">Preview state</span>' +
  Object.entries(stateLinks).map(([key, label]) =>
    `<a class="text-link" href="?state=${key}"${key === state ? ' aria-current="true"' : ''}>${label}</a>`).join('')

function loadDashboardChart() {
  const status = document.querySelector('.plot-status')
  const plot = document.querySelector('.workspace-chart')
  const unavailable = () => {
    status.textContent = 'Price chart unavailable. You can still open the replay.'
    plot.setAttribute('aria-hidden', 'true')
  }
  const script = document.createElement('script')
  script.src = 'https://cdn.jsdelivr.net/npm/lightweight-charts@5.0.9/dist/lightweight-charts.standalone.production.js'
  script.addEventListener('error', unavailable)
  script.addEventListener('load', () => {
    const library = window.LightweightCharts
    if (!library) return unavailable()
    const styles = getComputedStyle(document.documentElement)
    const color = token => styles.getPropertyValue(token).trim()
    const chart = library.createChart(plot, {
      autoSize: true,
      layout: { attributionLogo: false, background: { color: color('--panel') }, textColor: color('--quiet'), fontFamily: color('--font') },
      grid: { vertLines: { color: color('--grid') }, horzLines: { color: color('--grid') } },
      rightPriceScale: { borderColor: color('--line') },
      timeScale: { timeVisible: true, secondsVisible: false, borderColor: color('--line') },
      crosshair: {
        vertLine: { visible: false, labelVisible: false },
        horzLine: { visible: false, labelVisible: false },
      },
      handleScroll: false,
      handleScale: false,
    })
    const series = chart.addSeries(library.CandlestickSeries, {
      upColor: color('--up'), downColor: color('--down'),
      wickUpColor: color('--up'), wickDownColor: color('--down'),
      borderVisible: false, priceLineVisible: false,
    })
    // The chart labels use IST, and the replay fixture skips its 09:24 candle.
    const start = Date.parse('2026-11-27T09:15:00Z') / 1000
    series.setData(candles.map(({ open, high, low, close, time }, index) => {
      const timestamp = start + index * 60
      return time === '09:24' ? { time: timestamp } : { time: timestamp, open, high, low, close }
    }))
    chart.timeScale().fitContent()
    status.hidden = true
  })
  document.head.append(script)
}
