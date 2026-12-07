<script lang="ts">
  type Entry = {
    signal_time: number
    direction: string
    shares: number
    limit: number
    stop: number
    target: number
    order_status: string
  }

  type Trade = {
    direction: string
    entry_time: number
    exit_time: number
    shares: number
    entry_price: string
    exit_price: string
    reason: string
    pnl: number
  }

  type Replay = {
    synthetic: boolean
    realized_pnl: number
    entries: Entry[]
    trades: Trade[]
  }

  const dollars = new Intl.NumberFormat('en-US', { style: 'currency', currency: 'USD' })
  const localTime = new Intl.DateTimeFormat('en-US', {
    timeZone: 'America/New_York',
    month: 'short',
    day: 'numeric',
    year: 'numeric',
    hour: 'numeric',
    minute: '2-digit',
  })
  const fileLimit = 2_000_000

  let files = $state<FileList>()
  let result = $state<Replay>()
  let running = $state(false)
  let error = $state('')

  function time(seconds: number) {
    return localTime.format(seconds * 1000)
  }

  async function run(file?: File) {
    running = true
    error = ''
    result = undefined
    try {
      let request: object = { source: 'sample' }
      if (file) {
        if (file.size > fileLimit) throw new Error('Choose a JSON file smaller than 2 MB.')
        let history: unknown
        try {
          history = JSON.parse(await file.text())
        } catch {
          throw new Error('The history file is not valid JSON.')
        }
        if (!history || typeof history !== 'object' || Array.isArray(history)) {
          throw new Error('The history file must contain a JSON object with both candle series.')
        }
        request = { ...history, source: 'history' }
      }

      const response = await fetch('/api/backtests/amd', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(request),
      })
      if (!response.ok) {
        const type = response.headers.get('Content-Type') ?? ''
        throw new Error(type.startsWith('text/plain')
          ? await response.text()
          : 'The AMD backtest endpoint is unavailable.')
      }
      if (!response.headers.get('Content-Type')?.startsWith('application/json')) {
        throw new Error('The AMD backtest endpoint is unavailable.')
      }
      result = await response.json()
    } catch (cause) {
      error = cause instanceof Error ? cause.message : 'The AMD backtest could not run.'
    } finally {
      running = false
    }
  }
</script>

<section class="panel" aria-label="Backtest setup">
  <div class="detail-body setup">
    <div class="controls">
      <button class="action" disabled={running} onclick={() => run()}>Run sample</button>
      <div class="upload">
        <label for="amd-history">SPY history file</label>
        <input id="amd-history" type="file" accept=".json,application/json" bind:files disabled={running} />
      </div>
      <button class="action" disabled={running || !files?.length} onclick={() => run(files?.[0])}>Run history</button>
    </div>
    <p>Simulated USD margin account with $100,000 starting cash, a 1% risk budget, and zero commissions. Open positions close at the last supplied candle of each session.</p>
    <details>
      <summary>History file format</summary>
      <p>Supply a JSON object with <code>symbol</code> set to <code>SPY</code>, plus <code>five_minute</code> and <code>hourly</code> arrays. Each row needs <code>time</code> (Unix seconds at candle start), <code>open</code>, <code>high</code>, <code>low</code>, <code>close</code>, and <code>volume</code>. Sort each series oldest first and include hourly warm-up before the 5-minute history.</p>
    </details>
    {#if running}<p role="status">Running AMD backtest…</p>{/if}
    {#if error}<p class="run-error" role="alert">{error}</p>{/if}
  </div>
</section>

{#if result}
  <section class="panel result" aria-labelledby="amd-result-title" aria-live="polite">
    <div class="panel-heading">
      <div><h2 id="amd-result-title">Results</h2><small>{result.synthetic ? 'Synthetic SPY candles' : 'Uploaded SPY candles'} · Simulated fills · New York time</small></div>
    </div>
    <div class="detail-body">
      <dl class="values">
        <div><dt>Realized P&amp;L</dt><dd>{dollars.format(result.realized_pnl)}</dd></div>
        <div><dt>Entry orders</dt><dd>{result.entries.length}</dd></div>
        <div><dt>Closed trades</dt><dd>{result.trades.length}</dd></div>
      </dl>
    </div>
    {#if result.entries.length}
      <div class="panel-heading"><h2>Entry orders</h2></div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll the table at narrow widths.) -->
      <div class="table-scroll" role="region" aria-label="AMD entry orders" tabindex="0">
        <table>
          <thead><tr><th>Signal at candle close</th><th>Direction</th><th>Shares</th><th>Limit</th><th>Stop</th><th>Target</th><th>Status</th></tr></thead>
          <tbody>
            {#each result.entries as entry}
              <tr><th scope="row">{time(entry.signal_time)}</th><td>{entry.direction}</td><td>{entry.shares}</td><td>{dollars.format(entry.limit)}</td><td>{dollars.format(entry.stop)}</td><td>{dollars.format(entry.target)}</td><td>{entry.order_status}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <p class="panel-note">No entry order qualified in this history.</p>
    {/if}
    {#if result.trades.length}
      <div class="panel-heading"><h2>Closed trades</h2></div>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll the table at narrow widths.) -->
      <div class="table-scroll" role="region" aria-label="AMD closed trades" tabindex="0">
        <table>
          <thead><tr><th>Direction</th><th>Shares</th><th>Entry bar close</th><th>Entry price</th><th>Exit bar close</th><th>Exit price</th><th>Exit reason</th><th>P&amp;L</th></tr></thead>
          <tbody>
            {#each result.trades as trade}
              <tr><th scope="row">{trade.direction}</th><td>{trade.shares}</td><td>{time(trade.entry_time)}</td><td>{dollars.format(Number(trade.entry_price))}</td><td>{time(trade.exit_time)}</td><td>{dollars.format(Number(trade.exit_price))}</td><td>{trade.reason}</td><td>{dollars.format(trade.pnl)}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else if result.entries.length}
      <p class="panel-note">No trades closed in this replay.</p>
    {/if}
  </section>
{/if}

<style>
  .setup { display: grid; gap: .85rem; }
  .setup p { max-width: 74ch; }
  .controls { display: flex; flex-wrap: wrap; align-items: end; gap: .85rem; }
  .controls .action { border: 0; }
  .controls .action:disabled { background: #e4ecec; color: #4b606b; }
  .upload { display: grid; gap: .25rem; min-width: 0; font-size: .9rem; }
  .upload input { max-width: 100%; }
  details { font-size: .9rem; }
  details p { margin-top: .4rem; }
  .setup .run-error { color: #9e3030; }
  .result { margin-top: 1rem; }
  .result .values { margin-top: 0; }
</style>
