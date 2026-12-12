<script lang="ts">
  import { onDestroy } from 'svelte'
  import CandleChart from './CandleChart.svelte'
  import { marketTime, type Candle } from './market-data'

  interface Gap {
    firstMissingTime: number
    lastMissingTime: number
    missingCount: number
  }

  type FeedEvent = { runId: number; sequence: number } & (
    | { type: 'started' | 'stale' | 'complete' }
    | { type: 'candle'; candle: Candle; correction: boolean }
    | ({ type: 'gap' } & Gap)
    | { type: 'error'; message: string }
  )

  let { onSessionExpired, onStreamError }: {
    onSessionExpired: () => void
    onStreamError: () => Promise<void>
  } = $props()
  let runId = $state<number>()
  let lastSequence = -1
  let feed: EventSource | undefined
  let startRequest: AbortController | undefined
  let captureRequest: AbortController | undefined
  let candles = $state.raw<Candle[]>([])
  let gaps = $state<Gap[]>([])
  let corrections = $state(0)
  let lastCorrection = $state<number>()
  let phase = $state<'idle' | 'starting' | 'waiting' | 'playing' | 'stale' | 'complete' | 'failed'>('idle')
  let interrupted = $state(false)
  let recovered = $state(false)
  let error = $state('')
  let capturing = $state(false)
  let captureError = $state('')
  let capturedRevision = $state<string>()
  const price = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const status = {
    idle: 'Start a replay to see recorded Infosys candles arrive.',
    starting: 'Starting replay…',
    waiting: 'Waiting for recorded data…',
    playing: 'Replay in progress',
    stale: 'Feed stale. Waiting for the next candle…',
    complete: 'Replay complete',
    failed: 'Replay stopped',
  }
  let latest = $derived(candles.at(-1))

  function closeFeed() {
    feed?.close()
    feed = undefined
  }

  function applyEvent(event: FeedEvent) {
    if (event.type === 'started') phase = 'playing'
    if (event.type === 'candle') {
      const updated = candles.filter((candle) => candle.time !== event.candle.time)
      updated.push(event.candle)
      updated.sort((first, second) => first.time - second.time)
      candles = updated
      if (event.correction) {
        corrections += 1
        lastCorrection = event.candle.time
      }
      if (phase === 'stale') recovered = true
      phase = 'playing'
    }
    if (event.type === 'gap') gaps = [...gaps, event]
    if (event.type === 'stale') phase = 'stale'
    if (event.type === 'complete') {
      phase = 'complete'
      closeFeed()
    }
    if (event.type === 'error') {
      phase = 'failed'
      error = event.message
      closeFeed()
    }
  }

  function connect(currentRun: number) {
    closeFeed()
    const connection = new EventSource('/api/live/recorded/events')
    feed = connection
    connection.onerror = () => {
      if (feed !== connection) return
      if (!interrupted) void onStreamError()
      interrupted = true
    }
    connection.addEventListener('feed', (message: MessageEvent<string>) => {
      if (feed !== connection) return
      let event: FeedEvent
      try {
        event = JSON.parse(message.data)
      } catch {
        return
      }
      if (event?.runId !== currentRun || !Number.isSafeInteger(event.sequence)) return
      interrupted = false
      if (event.sequence <= lastSequence) return
      lastSequence = event.sequence
      applyEvent(event)
    })
  }

  async function startReplay() {
    closeFeed()
    startRequest?.abort()
    startRequest = new AbortController()
    const { signal } = startRequest
    phase = 'starting'
    error = ''
    captureError = ''
    interrupted = false

    try {
      const response = await fetch('/api/live/recorded/start', { method: 'POST', signal })
      if (response.status === 401) {
        onSessionExpired()
        throw new Error('Session expired')
      }
      if (response.status !== 202) throw new Error('Replay start failed')
      const result = await response.json()
      if (!Number.isSafeInteger(result.runId) || result.runId < 1) throw new Error('Invalid replay identifier')
      if (signal.aborted) return
      runId = result.runId
      lastSequence = -1
      candles = []
      gaps = []
      corrections = 0
      lastCorrection = undefined
      recovered = false
      phase = 'waiting'
      connect(result.runId)
    } catch {
      if (signal.aborted) return
      phase = 'failed'
      error = 'Could not start the recorded replay. Try again.'
    }
  }

  async function captureSnapshot() {
    if (phase !== 'complete' || runId === undefined || capturing) return
    captureRequest = new AbortController()
    const { signal } = captureRequest
    capturing = true
    captureError = ''
    try {
      const response = await fetch('/api/live/recorded/capture', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ runId }),
        signal,
      })
      if (response.status === 401) {
        onSessionExpired()
        return
      }
      if (response.status === 409) {
        captureError = 'The completed recording is unavailable. Run the replay again to capture it.'
        return
      }
      if (!response.ok) throw new Error('Capture failed')
      const { revision } = await response.json()
      if (typeof revision !== 'string' || !/^[0-9a-f]{64}$/.test(revision)) throw new Error('Invalid snapshot revision')
      capturedRevision = revision
    } catch {
      if (!signal.aborted) captureError = 'Could not capture the recorded candles. Try again.'
    } finally {
      if (!signal.aborted) capturing = false
    }
  }

  onDestroy(() => {
    startRequest?.abort()
    captureRequest?.abort()
    closeFeed()
  })
</script>

<section class="panel" aria-labelledby="recorded-title">
  <header class="panel-heading">
    <h2 id="recorded-title">Recorded feed <span class="instrument-symbol">· INFY</span></h2>
    <span class="muted">Synthetic demo · 1 minute · INR · IST</span>
  </header>
  <div class="notice">
    <div>
      <p role="status" class:warning={interrupted || phase === 'stale'}>
        {interrupted ? 'Feed connection interrupted.' : status[phase]}
      </p>
      {#if error}<p class="warning" role="alert">{error}</p>{/if}
      {#if captureError}<p class="warning" role="alert">{captureError}</p>{/if}
      {#if capturedRevision}
        <p role="status"><a href={`/market-data?revision=${capturedRevision}`}>Open captured snapshot</a></p>
      {/if}
    </div>
    <div class="feed-actions">
      {#if interrupted && runId}
        <button class="secondary" type="button" onclick={() => runId && connect(runId)}>Reconnect</button>
      {/if}
      {#if phase === 'complete'}
        <button class="secondary" type="button" disabled={capturing} onclick={captureSnapshot}>
          {capturing ? 'Capturing…' : 'Capture snapshot'}
        </button>
      {/if}
      <button
        type="button"
        onclick={startReplay}
        disabled={capturing || phase === 'starting' || (!interrupted && (phase === 'waiting' || phase === 'playing' || phase === 'stale'))}
      >{phase === 'complete' ? 'Play recording again' : 'Play recorded feed'}</button>
    </div>
  </div>

  {#if latest}
    <dl class="feed-meta">
      <div><dt>Candles received</dt><dd>{candles.length}</dd></div>
      <div><dt>Last close</dt><dd>{price.format(latest.close)} at {marketTime(latest.time)} IST</dd></div>
      {#if lastCorrection !== undefined}
        <div><dt>Corrections</dt><dd>{corrections} · Last at {marketTime(lastCorrection)} IST</dd></div>
      {/if}
    </dl>
    <CandleChart
      {candles}
      label="Recorded Infosys candlestick chart"
      fallback="The chart could not load. The last close is shown above."
    />
    <footer class="chart-credits">Charts by <a href="https://www.tradingview.com/">TradingView</a></footer>
  {/if}

  {#if gaps.length || recovered}
    <div class="coverage">
      {#if recovered}<p class="muted">Feed resumed after a stale period.</p>{/if}
      {#if gaps.length}
        <details open>
          <summary class="warning">{gaps.length} {gaps.length === 1 ? 'gap' : 'gaps'} in the recording</summary>
          <ul>
            {#each gaps as gap (gap.firstMissingTime)}
              <li>{marketTime(gap.firstMissingTime)}{gap.lastMissingTime !== gap.firstMissingTime ? ` to ${marketTime(gap.lastMissingTime)}` : ''} IST · {gap.missingCount} {gap.missingCount === 1 ? 'missing candle' : 'missing candles'}</li>
            {/each}
          </ul>
        </details>
      {/if}
    </div>
  {/if}
</section>
