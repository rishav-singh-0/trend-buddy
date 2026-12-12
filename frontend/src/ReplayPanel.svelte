<script lang="ts">
  import { onMount } from 'svelte'
  import CandleChart, { type CandleMarker } from './CandleChart.svelte'
  import ReplayPresets from './ReplayPresets.svelte'
  import { marketDate, marketTime, SECONDS_PER_MINUTE, type Candle } from './market-data'

  type Side = 'buy' | 'sell'
  const intentLabels = {
    queued: 'Queued for the next scheduled open',
    submitted: 'Submitted to the simulator',
    missingOpen: 'Unfilled because the scheduled open is missing',
    insufficientCash: 'Unfilled because buying power is insufficient',
    canceledAtCutoff: 'Canceled at the end of replay',
    liquidatingAtCutoff: 'Submitted for end-of-replay square-off',
  }
  type ReplayEvent =
    | { type: 'hold'; fastPaise: number; slowPaise: number; reason: string }
    | { type: 'skipped'; requiredCandles: number; consecutiveCandles: number; reason: string }
    | { type: 'signal'; side: Side; fastPaise: number; slowPaise: number }
    | { type: 'intent'; orderId: string; side: Side; status: keyof typeof intentLabels }
    | { type: 'fill'; orderId: string; side: Side; shares: number; pricePaise: number; chargesPaise: number; slippagePaise: number; executionCandleTime: number; cutoff: boolean }
  type ReplayFrame = {
    time: number
    candle: { time: number; openPaise: number; highPaise: number; lowPaise: number; closePaise: number; volume: number } | null
    events: ReplayEvent[]
    cashPaise: number
    spendableCashPaise: number
    shares: number
    equityPaise: number
  }
  type Replay = {
    id: number
    strategy: string
    revision: string
    sessionDate: string
    status: 'ready' | 'running' | 'completed'
    cursor: number
    totalSteps: number
    initialCashPaise: number
    chargePaise: number
    slippagePaise: number
    config: { fastPeriod: number; slowPeriod: number }
    frames: ReplayFrame[]
  }
  type ReplaySummary = Pick<Replay, 'id' | 'strategy' | 'revision' | 'sessionDate' | 'status' | 'cursor' | 'totalSteps' | 'config'>
  type Record = { key: string; time: number; event: ReplayEvent }

  let {
    onSignedOut,
    onCheckSession,
  }: { onSignedOut?: () => void; onCheckSession?: () => Promise<void> } = $props()

  const timeframes = [
    [60, '1 minute'], [300, '5 minutes'], [900, '15 minutes'],
    [3600, '1 hour'], [86400, '1 day'], [604800, '1 week'],
  ] as const
  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const percent = new Intl.NumberFormat('en-IN', { style: 'percent', maximumFractionDigits: 2 })
  const quantity = new Intl.NumberFormat('en-IN')

  let replay = $state.raw<Replay>()
  let cursor = $state(0)
  let selectedKey = $state('')
  let timeframe = $state<number>(SECONDS_PER_MINUTE)
  let speed = $state(1)
  let fastPeriod = $state<number | undefined>(2)
  let slowPeriod = $state<number | undefined>(5)
  let playing = $state(false)
  let pending = $state<'load' | 'start' | 'advance'>('load')
  let busy = $state(true)
  let failure = $state('')
  let request: AbortController | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let stream: EventSource | undefined
  let streamCursor = 0
  let reconnecting = $state(false)
  let history = $state.raw<ReplaySummary[]>()
  let historyFailure = $state(false)
  let historyRequest: AbortController | undefined

  let frames = $derived(replay?.frames.slice(0, cursor) ?? [])
  let currentFrame = $derived(frames.at(-1))
  let records = $derived(frames.flatMap((frame) => frame.events.map((event, index) => ({
    key: `${frame.time}-${index}`, time: frame.time, event,
  }))))
  let selected = $derived(records.find((record) => record.key === selectedKey) ?? records.at(-1))
  let startTime = $derived(replay ? Date.parse(`${replay.sessionDate}T09:15:00+05:30`) / 1000 : 0)
  let candles = $derived(aggregate(frames, timeframe, startTime))
  let lastCandle = $derived(candles.at(-1))
  let fromTime = $derived(bucket(startTime, timeframe, startTime))
  let throughTime = $derived(currentFrame ? bucket(currentFrame.time - SECONDS_PER_MINUTE, timeframe, startTime) : undefined)
  let partial = $derived(Boolean(lastCandle && currentFrame && timeframe > SECONDS_PER_MINUTE
    && lastCandle.time === throughTime && (
      timeframe === 604800 ||
      currentFrame.time < Math.min(lastCandle.time + timeframe, startTime + (replay?.totalSteps ?? 0) * SECONDS_PER_MINUTE)
    )))
  let equity = $derived(currentFrame?.equityPaise ?? replay?.initialCashPaise ?? 0)
  let markers = $derived(chartMarkers(records, selected?.key, timeframe, startTime))
  let canAdvance = $derived(Boolean(replay && cursor < replay.totalSteps))
  let end = $derived(Boolean(replay?.status === 'completed' && cursor === replay.cursor))
  let validPeriods = $derived(fastPeriod !== undefined && slowPeriod !== undefined
    && Number.isInteger(fastPeriod) && Number.isInteger(slowPeriod)
    && fastPeriod > 0 && fastPeriod < slowPeriod && slowPeriod <= 375)

  function inr(paise: number) {
    return money.format(paise / 100)
  }

  function sideLabel(side: Side) {
    return side === 'buy' ? 'Buy' : 'Sell'
  }

  function eventLabel(event: ReplayEvent) {
    switch (event.type) {
      case 'hold': return 'Hold'
      case 'skipped': return 'Skipped evaluation'
      case 'signal': return sideLabel(event.side)
      case 'intent': return `${sideLabel(event.side)} order`
      case 'fill': return event.cutoff ? 'End-of-replay square-off' : `${sideLabel(event.side)} fill`
    }
  }

  function bucket(time: number, interval: number, open: number) {
    const indiaOffset = 19_800
    const mondayAnchor = -3 * 86_400 - indiaOffset
    const anchor = interval === 604800 ? mondayAnchor : interval === 86400 ? -indiaOffset : open
    return anchor + Math.floor((time - anchor) / interval) * interval
  }

  function aggregate(points: ReplayFrame[], interval: number, open: number) {
    const result: Candle[] = []
    for (const { candle } of points) {
      if (!candle) continue
      const time = bucket(candle.time, interval, open)
      const last = result.at(-1)
      if (last?.time === time) {
        last.high = Math.max(last.high, candle.highPaise / 100)
        last.low = Math.min(last.low, candle.lowPaise / 100)
        last.close = candle.closePaise / 100
        last.volume += candle.volume
      } else {
        result.push({
          time, open: candle.openPaise / 100, high: candle.highPaise / 100,
          low: candle.lowPaise / 100, close: candle.closePaise / 100, volume: candle.volume,
        })
      }
    }
    return result
  }

  function chartMarkers(events: Record[], active: string | undefined, interval: number, open: number) {
    const aligned = new Map<number, CandleMarker>()
    for (const { key, time, event } of events) {
      const point = bucket(time - SECONDS_PER_MINUTE, interval, open)
      if (aligned.get(point)?.key === active) continue
      const color = key === active ? '#2356bf' : event.type === 'skipped' ? '#80520c' : '#526176'
      const label = eventLabel(event)
      aligned.set(point, {
        key, time: point, color, selected: key === active, label: `${marketTime(time)} IST · ${label}`,
        text: event.type === 'skipped' ? '!' : event.type === 'fill' ? 'F' : label[0],
      })
    }
    return [...aligned.values()]
  }

  function showCursor(position: number, eventKey = '') {
    cursor = position
    selectedKey = eventKey
  }

  function applyReplay(next: Replay, follow: boolean) {
    const changed = replay?.id !== next.id
    if (changed) {
      closeStream()
      fastPeriod = next.config.fastPeriod
      slowPeriod = next.config.slowPeriod
    }
    const followProgress = follow || cursor === replay?.cursor
    replay = next
    if (changed || follow) showCursor(next.cursor)
    else if (followProgress) cursor = next.cursor
    else if (cursor > next.cursor) showCursor(next.cursor)
  }

  async function query(kind: typeof pending, endpoint: string, init?: RequestInit, follow = true) {
    if (busy && request) return false
    const controller = new AbortController()
    request = controller
    busy = true
    pending = kind
    if (follow) failure = ''
    try {
      const response = await fetch(endpoint, { cache: 'no-store', ...init, signal: controller.signal })
      if (response.status === 401) {
        onSignedOut?.()
        throw new Error('Your sign-in expired.')
      }
      if (response.status === 404 && endpoint === '/api/replays') return true
      if (!response.ok) {
        if (response.status === 404 && kind === 'start') throw new Error('The Infosys snapshot is unavailable.')
        if (response.status === 503) throw new Error('The replay service is currently unavailable.')
        if (response.status === 409) throw new Error(kind === 'start'
          ? 'Another replay is active with different settings. Open the latest run to continue.'
          : 'The replay advanced in another view. Reload saved progress to continue.')
        throw new Error(kind === 'advance' ? 'Could not advance the replay.' : 'Could not open the replay.')
      }
      const next: Replay = await response.json()
      if (controller.signal.aborted) return false
      applyReplay(next, follow)
      if (next.status === 'completed') closeStream()
      else connect(next.id)
      if (history && (kind === 'start' || next.status === 'completed')) void loadHistory()
      return true
    } catch (error) {
      if (!controller.signal.aborted) failure = error instanceof TypeError
        ? 'The replay connection was interrupted.' : error instanceof Error ? error.message : 'Replay unavailable.'
      stopPlaying()
      return false
    } finally {
      if (request === controller) {
        request = undefined
        busy = false
        if (replay && streamCursor > replay.cursor) void refreshProgress()
      }
    }
  }

  function load() {
    return query('load', replay ? `/api/replays/${replay.id}` : '/api/replays')
  }

  function refreshProgress() {
    if (!replay) return
    streamCursor = 0
    return query('load', `/api/replays/${replay.id}`, undefined, false)
  }

  async function loadHistory() {
    if (historyRequest) return
    const controller = new AbortController()
    historyRequest = controller
    historyFailure = false
    try {
      const response = await fetch('/api/replays/history', { signal: controller.signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) throw new Error('History unavailable')
      history = await response.json()
    } catch {
      if (!controller.signal.aborted) historyFailure = true
    } finally {
      historyRequest = undefined
    }
  }

  function start() {
    if (!validPeriods) return
    return query('start', '/api/replays', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ fastPeriod, slowPeriod }),
    })
  }

  function advance(action: 'step' | 'finish') {
    if (!replay) return
    return query('advance', `/api/replays/${replay.id}/advance`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, expectedCursor: replay.cursor }),
    })
  }

  async function step() {
    if (!replay || !canAdvance || busy) return false
    if (cursor < replay.cursor) {
      showCursor(cursor + 1)
      return true
    }
    return advance('step')
  }

  async function nextEvent() {
    stopPlaying()
    if (!replay || busy) return
    const selectedIndex = records.findIndex(({ key }) => key === selected?.key)
    const nextRecord = records[selectedIndex + 1]
    if (nextRecord) {
      selectedKey = nextRecord.key
      return
    }
    while (canAdvance) {
      const count = records.length
      if (!(await step())) return
      const next = records[count]
      if (next) {
        selectedKey = next.key
        return
      }
    }
  }

  function stopPlaying() {
    playing = false
    clearTimeout(timer)
  }

  function scheduleStep() {
    clearTimeout(timer)
    timer = setTimeout(async () => {
      if (await step() && playing && canAdvance) scheduleStep()
      else stopPlaying()
    }, 1000 / speed)
  }

  function togglePlay() {
    if (playing) stopPlaying()
    else {
      playing = true
      scheduleStep()
    }
  }

  function closeStream() {
    stream?.close()
    stream = undefined
    streamCursor = 0
    reconnecting = false
  }

  function connect(id: number) {
    if (stream || typeof EventSource === 'undefined') return
    const connection = new EventSource(`/api/replays/${id}/events`)
    stream = connection
    connection.onerror = () => {
      if (stream !== connection) return
      if (!reconnecting) void onCheckSession?.()
      reconnecting = true
    }
    connection.onopen = () => {
      if (stream !== connection) return
      if (reconnecting && !busy) void refreshProgress()
      reconnecting = false
    }
    connection.addEventListener('progress', (message: MessageEvent<string>) => {
      if (stream !== connection || replay?.id !== id) return
      try {
        const next: { cursor: number } = JSON.parse(message.data)
        if (!Number.isSafeInteger(next.cursor) || next.cursor <= replay.cursor) return
        streamCursor = Math.max(streamCursor, next.cursor)
        if (!busy) void refreshProgress()
      } catch {
        if (!busy) void refreshProgress()
      }
    })
  }

  onMount(() => {
    const requestedId = Number(new URLSearchParams(location.search).get('run'))
    if (Number.isSafeInteger(requestedId) && requestedId > 0) void query('load', `/api/replays/${requestedId}`)
    else void load()
    return () => {
      stopPlaying()
      request?.abort()
      historyRequest?.abort()
      closeStream()
    }
  })
</script>

{#snippet setupForm(label: string)}
  <div class="replay-setup">
    <ReplayPresets {fastPeriod} {slowPeriod} {onSignedOut} onSelect={(preset) => {
      fastPeriod = preset.fastPeriod
      slowPeriod = preset.slowPeriod
    }} />
    <form class="replay-setup" onsubmit={(event) => { event.preventDefault(); void start() }}>
      <div class="periods">
        <label>Fast average (candles)
          <input type="number" min="1" max="374" required bind:value={fastPeriod} />
        </label>
        <label>Slow average (candles)
          <input type="number" min="2" max="375" required bind:value={slowPeriod} />
        </label>
      </div>
      {#if !validPeriods}<p class="warning" role="status">Use a fast period shorter than the slow period. Both periods must fit within the 375-minute session.</p>{/if}
      <button type="submit" disabled={!validPeriods || busy}>{label}</button>
    </form>
  </div>
{/snippet}

<section class="replay" aria-labelledby="replay-title">
  <header class="panel panel-heading">
    <div>
      <h2 id="replay-title">Infosys replay</h2>
      {#if replay}
        <p class="muted">NSE · INFY · {replay.strategy} · {marketDate(replay.sessionDate)} · Historical replay</p>
      {:else}
        <p class="muted">NSE · INFY · Historical replay</p>
      {/if}
    </div>
    {#if replay}
      <span class="muted" role="status">
        {end ? 'Saved result' : playing ? 'Playing' : busy && pending === 'advance' ? 'Advancing…' : 'Paused'}
        · {quantity.format(cursor)} of {quantity.format(replay.totalSteps)} minutes
      </span>
    {/if}
  </header>

  {#if !replay}
    <div class="panel notice">
      {#if failure}
        <p class="warning" role="alert">{failure}</p>
        {#if pending === 'load'}<button type="button" onclick={load}>Retry</button>{/if}
      {:else if busy}
        <p role="status">{pending === 'start' ? 'Starting replay…' : 'Loading replay…'}</p>
      {/if}
      {#if !busy && (!failure || pending === 'start')}{@render setupForm('Start replay')}{/if}
    </div>
  {:else}
    {#if failure || reconnecting}
      <div class="panel notice">
        {#if failure}
          <p class="warning" role="alert">{failure}</p>
          <button type="button" class="secondary" disabled={busy} onclick={load}>Reload saved progress</button>
          {#if pending === 'start'}<button type="button" class="secondary" disabled={busy} onclick={() => query('load', '/api/replays')}>Open latest run</button>{/if}
        {:else}
          <p class="muted" role="status">Reconnecting to replay progress…</p>
        {/if}
      </div>
    {/if}
    <div class="replay-workspace">
      <section class="panel replay-chart" aria-label="Replay price chart">
        <div class="panel-heading chart-heading">
          <div>
            <h2>Price chart</h2>
            <p class="muted">
              {currentFrame ? `Through ${marketTime(currentFrame.time)} IST` : 'Before the first candle'}
              · INR{partial ? ' · Last candle partial' : ''}
            </p>
          </div>
          <label>Timeframe
            <select bind:value={timeframe}>
              {#each timeframes as [seconds, label] (seconds)}
                <option value={seconds}>{label}</option>
              {/each}
            </select>
          </label>
        </div>
        <div class="stage">
          {#if candles.length}
            {#key timeframe}
              <CandleChart {candles} {markers} {fromTime} {throughTime} intervalSeconds={timeframe}
                showTime={timeframe < 86400} onMarkerClick={(key) => selectedKey = key} label="Infosys replay candlestick chart"
                fallback="Price chart unavailable. The last closing price is shown below." />
            {/key}
          {:else}
            <p class="empty-plot" role="status">{cursor === 0 ? 'Play or step to reveal the first candle.' : 'No prices at this point in the replay.'}</p>
          {/if}
          <div class="transport" role="group" aria-label="Replay controls">
            <button type="button" class="secondary" disabled={cursor === 0 || busy || playing} onclick={() => showCursor(cursor - 1)}>Step backward</button>
            <button type="button" disabled={!playing && (!canAdvance || busy)} onclick={togglePlay}>{playing ? 'Pause' : 'Play'}</button>
            <button type="button" class="secondary" disabled={!canAdvance || busy || playing} onclick={step}>Step forward</button>
            <label>Speed
              <select bind:value={speed} onchange={() => { if (playing && !busy) scheduleStep() }}>
                <option value={0.5}>0.5×</option>
                <option value={1}>1×</option>
                <option value={2}>2×</option>
                <option value={5}>5×</option>
              </select>
            </label>
            <button type="button" class="secondary" disabled={busy || playing || (!canAdvance && records.at(-1)?.key === selected?.key)} onclick={nextEvent}>Next event</button>
            <button type="button" class="secondary" disabled={!canAdvance || busy || playing} onclick={() => replay?.status === 'completed' ? showCursor(replay.cursor) : advance('finish')}>Skip to end</button>
          </div>
        </div>
        <footer class="chart-credits">
          {#if lastCandle}<span>Last close {inr(lastCandle.close * 100)} · </span>{/if}
          <span>Charts by <a href="https://www.tradingview.com/">TradingView</a></span>
        </footer>
      </section>

      <section class="panel replay-record" aria-labelledby="replay-record-title">
        <header class="panel-heading"><h2 id="replay-record-title">Event details</h2></header>
        {#if selected}
          {@const event = selected.event}
          <div class="evidence">
            <label class="event-picker">Open event
              <select value={selected.key} onchange={(change) => selectedKey = change.currentTarget.value}>
                {#each records as record (record.key)}
                  <option value={record.key}>{marketTime(record.time)} IST · {eventLabel(record.event)}</option>
                {/each}
              </select>
            </label>
            <div aria-live="polite">
              <p class="muted">{marketTime(selected.time)} IST</p>
              <h3 class:warning={event.type === 'skipped'}>{eventLabel(event)}</h3>
              {#if event.type === 'hold' || event.type === 'signal'}
                {#if event.type === 'hold'}<p>{event.reason}</p>
                {:else}<p>The fast average crossed {event.side === 'buy' ? 'above' : 'below'} the slow average.</p>{/if}
                <dl class="evidence-metrics">
                  <div><dt>Fast average</dt><dd>{inr(event.fastPaise)}</dd></div>
                  <div><dt>Slow average</dt><dd>{inr(event.slowPaise)}</dd></div>
                </dl>
                {#if event.type === 'signal'}
                  {@const order = records.find((record) => record.time === selected.time && record.event.type === 'intent' && record.event.side === event.side && record.event.status !== 'liquidatingAtCutoff')}
                  {#if order}<button class="secondary" type="button" onclick={() => selectedKey = order.key}>Open linked order</button>{/if}
                {/if}
              {:else if event.type === 'skipped'}
                <p>{event.reason}</p>
                <dl class="evidence-metrics">
                  <div><dt>Required candles</dt><dd>{event.requiredCandles}</dd></div>
                  <div><dt>Consecutive candles</dt><dd>{event.consecutiveCandles}</dd></div>
                </dl>
              {:else}
                <p class="muted">{event.orderId}</p>
                {#if event.type === 'intent'}
                  <p>{intentLabels[event.status]}</p>
                {:else}
                  <dl class="evidence-metrics">
                    <div><dt>Shares</dt><dd>{quantity.format(event.shares)}</dd></div>
                    <div><dt>Fill price</dt><dd>{inr(event.pricePaise)}</dd></div>
                    <div><dt>Charges</dt><dd>{inr(event.chargesPaise)}</dd></div>
                    <div><dt>Slippage</dt><dd>{inr(event.slippagePaise)}</dd></div>
                    <div><dt>Execution candle</dt><dd>{marketTime(event.executionCandleTime)} IST</dd></div>
                    <div><dt>Price basis</dt><dd>{event.cutoff ? 'Last available close' : 'Scheduled open'}</dd></div>
                  </dl>
                {/if}
                <div class="links">
                  {#each records.filter((record) => (record.event.type === 'intent' || record.event.type === 'fill') && record.event.orderId === event.orderId && record.key !== selected?.key) as related (related.key)}
                    <button class="secondary" type="button" onclick={() => selectedKey = related.key}>
                      {marketTime(related.time)} · {related.event.type === 'intent' ? intentLabels[related.event.status] : eventLabel(related.event)}
                    </button>
                  {/each}
                </div>
              {/if}
            </div>
          </div>
        {:else}
          <p class="empty-record muted">Strategy decisions and simulated orders appear here as the replay advances.</p>
        {/if}
      </section>
    </div>

    <div class="panel replay-context">
      <details open>
        <summary>Replay account</summary>
        <dl class="account-metrics">
          <div><dt>Cash</dt><dd>{inr(currentFrame?.cashPaise ?? replay.initialCashPaise)}</dd></div>
          <div><dt>Spendable cash</dt><dd>{inr(currentFrame?.spendableCashPaise ?? replay.initialCashPaise)}</dd></div>
          <div><dt>Shares</dt><dd>{quantity.format(currentFrame?.shares ?? 0)}</dd></div>
          <div><dt>Equity</dt><dd>{inr(equity)}</dd></div>
          <div><dt>Net P&amp;L</dt><dd>{inr(equity - replay.initialCashPaise)}</dd></div>
          {#if replay.initialCashPaise}
            <div><dt>Net return</dt><dd>{percent.format(equity / replay.initialCashPaise - 1)}</dd></div>
          {/if}
        </dl>
      </details>
      <details>
        <summary>Settings and execution</summary>
        <dl class="account-metrics">
          <div><dt>Starting cash</dt><dd>{inr(replay.initialCashPaise)}</dd></div>
          <div><dt>Fast average</dt><dd>{replay.config.fastPeriod} candles</dd></div>
          <div><dt>Slow average</dt><dd>{replay.config.slowPeriod} candles</dd></div>
          <div><dt>Charge per fill</dt><dd>{inr(replay.chargePaise)}</dd></div>
          <div><dt>Slippage</dt><dd>{inr(replay.slippagePaise)}</dd></div>
          <div><dt>Snapshot revision</dt><dd><code>{replay.revision}</code></dd></div>
        </dl>
      </details>
    </div>
    {#if replay.status === 'completed'}
      <details class="panel replay-context">
        <summary>Run again with changes</summary>
        {@render setupForm('Start new replay')}
      </details>
    {/if}
  {/if}
  <details class="panel replay-context" ontoggle={(event) => { if (event.currentTarget.open) void loadHistory() }}>
    <summary>Replay history</summary>
    {#if historyFailure}
      <p class="warning" role="alert">Could not load replay history.</p>
      <button class="secondary" type="button" onclick={loadHistory}>Retry</button>
    {:else if !history}
      <p class="muted" role="status">Loading replay history…</p>
    {:else if !history.length}
      <p class="muted">No saved replays yet.</p>
    {:else}
      <ul class="history">
        {#each history as run (run.id)}
          <li>
            <span>{marketDate(run.sessionDate)} · {run.config.fastPeriod}/{run.config.slowPeriod} candles
              <small class="muted">{run.status === 'completed' ? 'Saved result' : `${run.cursor} of ${run.totalSteps} minutes`}</small>
            </span>
            <button class="secondary" type="button" disabled={busy || replay?.id === run.id}
              onclick={() => { stopPlaying(); void query('load', `/api/replays/${run.id}`) }}
              aria-label={`Open replay ${run.id} from ${marketDate(run.sessionDate)}`}>
              {replay?.id === run.id ? 'Open now' : 'Open replay'}
            </button>
          </li>
        {/each}
      </ul>
    {/if}
  </details>
</section>

<style>
  .replay { display: grid; gap: 12px; }
  .replay-workspace {
    display: grid;
    grid-template-columns: minmax(250px, 29%) minmax(0, 1fr);
    align-items: start;
    gap: 12px;
  }
  .replay-record { grid-column: 1; grid-row: 1; }
  .replay-chart { grid-column: 2; grid-row: 1; }
  .chart-heading { align-items: end; }
  .stage { position: relative; }
  .stage :global(.chart) { height: clamp(330px, 55vh, 530px); }
  .empty-plot {
    min-height: 240px;
    display: grid;
    place-items: center;
    padding: 20px 16px;
    background: var(--shelf);
    color: var(--quiet);
  }
  .transport {
    display: flex;
    flex-wrap: wrap;
    align-items: end;
    gap: 4px;
    padding: 8px;
    background: var(--panel);
    border-top: 1px solid var(--grid);
  }
  .transport button { padding-inline: 8px; }
  select, input {
    display: block;
    min-height: 42px;
    max-width: 100%;
    padding: 4px 8px;
    color: var(--ink);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font: inherit;
  }
  label { color: var(--quiet); font-size: 13px; }
  .evidence, .empty-record, .replay-context { padding: 12px 16px; }
  .event-picker { display: block; margin-bottom: 16px; }
  .event-picker select { width: 100%; }
  .evidence h3 { font-size: 27px; line-height: 1.15; margin: 4px 0 8px; }
  .evidence-metrics, .account-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 16px;
    padding: 8px 0;
    overflow-wrap: anywhere;
  }
  .evidence-metrics dd, .account-metrics dd { font-weight: 650; }
  .links { display: grid; gap: 4px; }
  .links button { text-align: start; justify-content: start; }
  .replay-context { padding-block: 0; }
  .replay-context details + details { border-top: 1px solid var(--grid); }
  .periods { display: flex; flex-wrap: wrap; gap: 8px; }
  .periods input { width: 130px; }
  .replay-setup { display: grid; justify-items: start; gap: 8px; padding-bottom: 12px; }
  .history { list-style: none; margin: 0; padding: 0; }
  .history li {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    padding: 6px 0;
    border-top: 1px solid var(--grid);
  }
  .history small { display: block; }
  @media (max-width: 720px) {
    .replay-workspace { grid-template-columns: minmax(0, 1fr); }
    .replay-chart, .replay-record { grid-column: auto; grid-row: auto; }
  }
</style>
