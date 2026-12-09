const signal = 1
const fill = 2
const gap = 9
const last = candles.length - 1
const { direction, variation } = document.documentElement.dataset
const compactRecord = variation === 'compact-record'
const preview = compactRecord ? new URLSearchParams(location.search).get('preview') : null
const savedResult = preview === 'saved-result'
let cursor = savedResult ? last : 4
let timeframe = 1
let speed = 1
let playback
const timeframes = [[1, '1m'], [5, '5m'], [15, '15m'], [60, '1h'], [1440, '1D'], [10080, '1W']]
let activeEvent = signal
const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
const inr = value => money.format(value)
const eventRows = [
  [0, 'Hold', 'Fast average below slow average'],
  [signal, 'Buy', 'Fast crosses above slow'],
  [fill, 'Fill', '1 share at the next open'],
  [gap, 'Skipped', 'Expected candle missing'],
]

document.body.innerHTML = `
  <main>
    <div class="workspace">
      <section class="chart" aria-labelledby="market-heading">
        <header>
          <div><h1 id="market-heading">Infosys replay</h1><p>NSE · INFY · Moving-average crossover · Example v1</p><p>27 Nov 2026 · ${savedResult ? 'Saved result preview' : 'Illustrative data'} · INR</p></div>
          <label class="timeframe-picker">Timeframe
            <select id="timeframe">
              ${timeframes.map(([minutes, label]) => `<option value="${minutes}">${label}</option>`).join('')}
            </select>
          </label>
          <p class="clock" role="status"></p>
        </header>
        <div class="chart-stage">
          <div class="plot" role="img" aria-label="Infosys price chart"></div>
          ${compactRecord ? '<p class="chart-state" role="status">Loading price chart…</p>' : ''}
          <div class="transport" role="group" aria-label="Replay controls">
          <button data-replay="back" aria-label="Step backward" title="Step backward">|◀</button>
          <button data-replay="play">Play</button>
          <button data-replay="step" aria-label="Step forward" title="Step forward">▶|</button>
          <label>Speed <select id="speed">
            <option value="0.5">0.5×</option><option value="1" selected>1×</option>
            <option value="2">2×</option><option value="5">5×</option>
          </select></label>
          <button data-replay="next">Next event</button>
          <button class="complete" data-replay="finish">Skip to end</button>
          </div>
        </div>
        <div class="event-lane" role="group" aria-label="Replay events">
          ${eventRows.map(([index, label, summary]) => `
            <button class="event" data-event="${index}" data-kind="${label}" aria-label="${candles[index].time} IST, ${label}: ${summary}" title="${candles[index].time} IST · ${label} · ${summary}">
              <span aria-hidden="true">${label === 'Skipped' ? '!' : label[0]}</span>
            </button>`).join('')}
        </div>
        ${compactRecord ? '<label class="event-picker">Open event <select id="event-picker"></select></label>' : ''}
      </section>
      <section class="record" aria-labelledby="record-heading">
        <header><h2 id="record-heading">Event details</h2><p id="event-time"></p></header>
        <div id="evidence" aria-live="polite"></div>
        <button id="linked" hidden></button>
      </section>
    </div>
    ${compactRecord ? '<section class="replay-end" aria-live="polite" hidden></section>' : ''}
    ${savedResult ? `<dialog id="rerun">
      <h2>Run again with changes</h2>
      <p>This preview opens a draft using the saved settings.</p>
      <form method="dialog">
        <label>Fast moving average <input type="number" min="1" step="1" value="2" required> candles</label>
        <label>Slow moving average <input type="number" min="1" step="1" value="4" required> candles</label>
        <button>Close draft</button>
      </form>
    </dialog>` : ''}
    <div class="context">
      <details><summary>Effective settings</summary><p>Example v1 uses 2- and 4-candle simple moving averages on the INFY 1-minute snapshot.</p></details>
      <details><summary>Execution assumptions</summary><p>A market buy placed at the signal close fills at the next scheduled open when that candle is present. Charges and slippage are zero in this example.</p></details>
      <details><summary>Replay account at replay time</summary><div id="account"></div></details>
      <details><summary>Performance at replay time</summary><div id="performance"></div></details>
    </div>
    <footer class="credits">
      <a href="dashboard.html">Dashboard</a>
      <a href="../index.html#approved">Design previews</a>
      ${compactRecord ? (savedResult
        ? '<a href="?">Open replay sample</a>'
        : '<a href="?preview=saved-result">Preview saved result</a> · <a href="?preview=no-prices">Preview chart without prices</a>') : ''}
      <details><summary>Chart credits</summary><p>TradingView Lightweight Charts™<br>Copyright (с) 2025 <a href="https://www.tradingview.com/">TradingView, Inc.</a></p></details>
    </footer>
  </main>`

const workspace = document.querySelector('.workspace')
const record = workspace.querySelector('.record')
if (compactRecord) {
  const narrow = matchMedia('(max-width: 720px)')
  const orderPanels = () => {
    if (narrow.matches) workspace.append(record)
    else workspace.prepend(record)
  }
  narrow.addEventListener('change', orderPanels)
  orderPanels()
} else if (direction === 'decision') workspace.prepend(record)

const linked = document.querySelector('#linked')
const plot = document.querySelector('.plot')
const eventLane = document.querySelector('.event-lane')
const eventPicker = document.querySelector('#event-picker')
const chartState = document.querySelector('.chart-state')
const endPanel = document.querySelector('.replay-end')
const eventButtons = document.querySelectorAll('[data-event]')
const metrics = pairs => `<dl>${pairs.map(([label, value]) => `<div><dt>${label}</dt><dd>${value}</dd></div>`).join('')}</dl>`
const startTime = Date.parse('2026-11-27T09:15:00+05:30') / 1000
const indiaOffset = 19800
const monday = Date.parse('2026-11-23T00:00:00+05:30') / 1000

function bucketTime(index) {
  const seconds = timeframe * 60
  const anchor = timeframe === 10080 ? monday : timeframe === 1440 ? -indiaOffset : startTime
  const timestamp = startTime + index * 60
  return anchor + Math.floor((timestamp - anchor) / seconds) * seconds + indiaOffset
}

function chartCandles() {
  const buckets = new Map()
  for (const [index, candle] of candles.slice(0, cursor + 1).entries()) {
    const time = bucketTime(index)
    if (index === gap) {
      if (!buckets.has(time)) buckets.set(time, { time })
      continue
    }
    const { open, high, low, close } = candle
    const bar = buckets.get(time)
    buckets.set(time, bar?.open === undefined ? { time, open, high, low, close } : {
      time, open: bar.open, high: Math.max(bar.high, high), low: Math.min(bar.low, low), close,
    })
  }
  return [...buckets.values()]
}

let chart
let series
function mountChart(library) {
  if (!library) {
    if (chartState) chartState.textContent = 'Price chart unavailable. Replay controls and events are still available.'
    else plot.textContent = 'Chart unavailable. Replay controls and events are still available.'
    return
  }
  const styles = getComputedStyle(document.documentElement)
  const color = name => styles.getPropertyValue(name).trim()
  chart = library.createChart(plot, {
    autoSize: true,
    layout: {
      attributionLogo: false,
      background: { color: color('--panel') },
      textColor: color('--quiet'),
      fontFamily: color('--font'),
    },
    grid: { vertLines: { visible: false }, horzLines: { color: color('--grid') || color('--line') } },
    rightPriceScale: { borderColor: color('--line') },
    timeScale: { timeVisible: true, secondsVisible: false, borderColor: color('--line'), rightOffset: 2 },
    crosshair: {
      vertLine: { visible: false, labelVisible: false },
      horzLine: { visible: false, labelVisible: false },
    },
  })
  eventLane.classList.add('aligned')
  chart.timeScale().subscribeVisibleLogicalRangeChange(positionEvents)
  new ResizeObserver(positionEvents).observe(plot)
  series = chart.addSeries(library.CandlestickSeries, {
    upColor: color('--up'), downColor: color('--down'),
    wickUpColor: color('--up'), wickDownColor: color('--down'),
    borderVisible: false, priceLineVisible: false,
  })
  renderChart(true)
}

function renderChart(resetView = false) {
  if (!chart) return
  const bars = preview === 'no-prices' ? [] : chartCandles()
  series.setData(bars)
  if (chartState) {
    const hasPrices = bars.some(bar => bar.open !== undefined)
    const reached = startTime + (cursor + 1) * 60 + indiaOffset
    const partial = timeframe > 1 && reached < bucketTime(cursor) + timeframe * 60
    chartState.textContent = !hasPrices ? 'No prices available for this view.' : partial ? 'Latest candle is partial' : ''
    chartState.hidden = hasPrices && !partial
    chartState.classList.toggle('partial', hasPrices && partial)
    plot.setAttribute('aria-hidden', String(!hasPrices))
  }
  if (resetView) {
    chart.timeScale().applyOptions({ timeVisible: timeframe < 1440 })
    chart.timeScale().fitContent()
  }
  positionEvents()
}

function positionEvents() {
  const scale = chart.timeScale()
  const rowEnds = []
  for (const button of eventButtons) {
    if (button.hidden) continue
    const coordinate = scale.timeToCoordinate(bucketTime(Number(button.dataset.event)))
    const outside = coordinate === null || coordinate < 0 || coordinate > scale.width()
    button.classList.toggle('offscreen', outside)
    if (outside) continue

    const x = Math.max(20, coordinate)
    let row = rowEnds.findIndex(end => end + 38 <= x)
    if (row === -1) row = rowEnds.length
    rowEnds[row] = x
    button.style.left = x + 'px'
    button.style.top = (row * 34 + 4) + 'px'
  }
  eventLane.style.height = Math.max(1, rowEnds.length) * 34 + 8 + 'px'
}

function nextEvent() {
  return eventRows.find(([index]) => index > cursor)?.[0]
}

function setPlayback(playing) {
  clearInterval(playback)
  playback = undefined
  if (playing && cursor < last) {
    playback = setInterval(() => moveReplay(cursor + 1), 1000 / speed)
  }
}

function moveReplay(index) {
  cursor = Math.min(last, Math.max(0, index))
  if (cursor === last) setPlayback(false)
  if (activeEvent > cursor) activeEvent = eventRows.filter(([event]) => event <= cursor).at(-1)[0]
  render()
  renderChart()
}

function render() {
  const candle = candles[activeEvent]
  const [, outcome] = eventRows.find(([index]) => index === activeEvent)
  const replayCandle = candles[cursor]
  const lastClose = candles[cursor === gap ? cursor - 1 : cursor].close
  const settled = savedResult && cursor === last
  const filled = cursor >= fill
  const pending = cursor === signal
  const orderPrice = inr(candles[fill].open)
  const related = activeEvent === signal || activeEvent === fill

  document.querySelector('.clock').innerHTML = `<strong>${cursor === last ? (savedResult ? 'Result preview' : 'End of sample') : playback ? 'Playing' : 'Paused'}</strong><span>Replay time <b>${replayCandle.time} IST</b></span>`
  document.querySelector('[data-replay="play"]').textContent = playback ? 'Pause' : 'Play'
  for (const button of document.querySelectorAll('[data-replay]')) {
    const action = button.dataset.replay
    const disabled = action === 'back' ? cursor === 0 : action === 'next' ? nextEvent() === undefined : cursor === last
    button.setAttribute('aria-disabled', String(disabled))
  }
  for (const button of eventButtons) {
    const index = Number(button.dataset.event)
    button.hidden = index > cursor
    button.setAttribute('aria-pressed', String(index === activeEvent))
    button.classList.toggle('related', related && (index === signal || index === fill))
  }
  if (eventPicker) {
    const reached = eventRows.filter(([index]) => index <= cursor)
    if (eventPicker.options.length !== reached.length) {
      eventPicker.innerHTML = reached.map(([index, label]) =>
        `<option value="${index}">${candles[index].time} IST · ${label}</option>`).join('')
    }
    eventPicker.value = String(activeEvent)
  }
  if (endPanel && endPanel.hidden !== (cursor !== last)) {
    endPanel.hidden = cursor !== last
    if (!endPanel.hidden) {
      endPanel.innerHTML = savedResult
        ? `<div><h2>Backtest result preview</h2><p>Illustrative net P&L <strong>${inr(lastClose - candles[fill].open)}</strong> · 1 closed trade</p></div>
          <button type="button" data-open-rerun>Run again with changes</button>`
        : '<div><h2>End of sample</h2><p>You reached the last sample candle. Step back to review the replay or open the saved-result preview.</p></div><a href="?preview=saved-result">Preview a saved result</a>'
    }
  }
  plot.setAttribute('aria-label', `Infosys prices through ${replayCandle.time} IST. Last available close ${inr(lastClose)}.`)

  document.querySelector('#event-time').textContent = candle.time + ' IST'
  const reasons = {
    Skipped: 'The strategy needs four consecutive closes. The 09:24 candle is missing.',
    Fill: `The market buy filled at the next open at ${orderPrice} per share.`,
  }
  const inputs = outcome === 'Buy' || outcome === 'Hold'
    ? metrics([['SMA 2', inr(candle.fast)], ['SMA 4', inr(candle.slow)]])
    : ''
  document.querySelector('#evidence').innerHTML = `
    <div class="verdict" data-outcome="${outcome}"><strong>${outcome}</strong><p>${reasons[outcome] ?? candle.reason}</p></div>
    ${inputs}
    ${related ? `<ol class="trace">
      <li><time>09:16 close</time><strong>Market buy</strong><span>1 INFY share</span></li>
      ${filled ? `<li><time>09:17 open</time><strong>Simulated fill</strong><span>${orderPrice} · ₹0.00 charges</span></li>` : ''}
    </ol>` : '<p class="missing">No order was placed.</p>'}`
  linked.hidden = !related || !filled
  linked.textContent = activeEvent === signal ? 'Open fill at 09:17' : 'Open buy signal at 09:16'

  document.querySelector('#account').innerHTML = metrics([
    ['Starting cash', inr(50000)],
    ['Available cash', pending ? 'Unavailable' : inr(50000 + (settled ? lastClose - candles[fill].open : filled ? -candles[fill].open : 0))],
    ['Blocked cash', pending ? 'Unavailable' : inr(0)],
    ['Position', filled && !settled ? '1 INFY share' : 'No shares'],
  ])
  document.querySelector('#performance').innerHTML = metrics([
    ['Realized P&L', inr(settled ? lastClose - candles[fill].open : 0)],
    ['Unrealized P&L', inr(filled && !settled ? lastClose - candles[fill].open : 0)],
    ['Closed trades', settled ? '1' : '0'],
  ])
}

linked.addEventListener('click', () => {
  activeEvent = activeEvent === signal ? fill : signal
  render()
})
eventPicker?.addEventListener('change', event => {
  activeEvent = Number(event.target.value)
  render()
})
endPanel?.addEventListener('click', event => {
  if (event.target.closest('[data-open-rerun]')) document.querySelector('#rerun').showModal()
})
document.querySelector('#timeframe').addEventListener('change', event => {
  timeframe = Number(event.target.value)
  renderChart(true)
})
document.querySelector('#speed').addEventListener('change', event => {
  speed = Number(event.target.value)
  setPlayback(Boolean(playback))
})
document.addEventListener('click', event => {
  const eventButton = event.target.closest('[data-event]')
  const replay = event.target.closest('[data-replay]')
  if (eventButton) {
    activeEvent = Number(eventButton.dataset.event)
    render()
  }
  if (!replay || replay.getAttribute('aria-disabled') === 'true') return
  if (replay.dataset.replay === 'play') {
    setPlayback(!playback)
    render()
    return
  }
  setPlayback(false)
  switch (replay.dataset.replay) {
    case 'back': moveReplay(cursor - 1); break
    case 'step': moveReplay(cursor + 1); break
    case 'next': activeEvent = nextEvent(); moveReplay(activeEvent); break
    case 'finish': moveReplay(last); break
  }
})

render()
if (compactRecord) {
  const script = document.createElement('script')
  script.src = 'https://cdn.jsdelivr.net/npm/lightweight-charts@5.0.9/dist/lightweight-charts.standalone.production.js'
  script.addEventListener('load', () => mountChart(window.LightweightCharts))
  script.addEventListener('error', () => mountChart())
  document.head.append(script)
} else {
  mountChart(window.LightweightCharts)
}
