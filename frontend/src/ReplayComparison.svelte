<script lang="ts">
  import { onMount } from 'svelte'
  import { marketDateRange, marketDateTime } from './market-data'
  import {
    costModelLabel,
    costProfileLabel,
    replayCandleCoverageLabel,
    replayCandleDataLabel,
    replayInputDifferences,
    sideCharges,
    stockPoolLabel,
    summarizeReplay,
    zerodhaMetricsLimitation,
    zerodhaModel,
    type ReplayResult,
    type ReplaySummary,
    type TradeCounts,
  } from './replay-comparison'

  let { onSignedOut }: { onSignedOut?: () => void } = $props()

  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const percent = new Intl.NumberFormat('en-IN', { style: 'percent', maximumFractionDigits: 2 })
  const expiredSession = new Error('Your sign-in expired.')
  const params = new URLSearchParams(location.search)

  let runs = $state.raw<ReplaySummary[]>([])
  let firstId = $state<number | undefined>(requestedId('first'))
  let secondId = $state<number | undefined>(requestedId('second'))
  let results = $state.raw<{ run: ReplayResult; metrics: ReturnType<typeof summarizeReplay> }[]>([])
  let pending = $state<'history' | 'results'>('history')
  let busy = $state(true)
  let failure = $state('')
  let request: AbortController | undefined

  let canCompare = $derived(firstId !== undefined && secondId !== undefined && firstId !== secondId)
  let scopeDifference = $derived(results.length === 2
    ? replayInputDifferences(results[0].run, results[1].run).join(', ')
    : '')
  let settings = $derived([
    { label: 'Strategy version', values: results.map(({ run }) => run.strategy) },
    { label: 'Replay engine version', values: results.map(({ run }) => run.engineVersion ?? 'Unrecorded') },
    { label: 'Worker checksum', values: results.map(({ run }) => run.compiledBuild?.workerChecksum ?? 'Unrecorded') },
    { label: 'Stock pool', values: results.map(({ run }) => stockPoolLabel(run)) },
    { label: 'Snapshot revision', values: results.map(({ run }) => replayCandleDataLabel(run, 'revision')) },
    { label: 'Candle source', values: results.map(({ run }) => replayCandleDataLabel(run, 'source')) },
    { label: 'Candle adjustment', values: results.map(({ run }) => replayCandleDataLabel(run, 'adjustmentPolicy')) },
    { label: 'Venue', values: results.map(({ run }) => run.venue ?? 'Unavailable') },
    { label: 'Currency', values: results.map(({ run }) => run.currency ?? 'Unavailable') },
    { label: 'Market range', values: results.map(({ run }) => marketDateRange(run.sessionDate, run.endSessionDate)) },
    { label: 'Replay window', values: results.map(({ run }) => run.startTime && run.endTime
      ? `${marketDateTime(Date.parse(run.startTime) / 1000)} – ${marketDateTime(Date.parse(run.endTime) / 1000)}`
      : 'Unavailable') },
    { label: 'Candle interval', values: results.map(({ run }) => run.interval ?? 'Unavailable') },
    { label: 'Trading calendar', values: results.map(({ run }) => run.calendarId ?? 'Regular session') },
    { label: 'Candle coverage', values: results.map(({ run }) => replayCandleCoverageLabel(run)) },
    { label: 'Fast average', values: results.map(({ run }) => `${run.config.fastPeriod} candles`) },
    { label: 'Slow average', values: results.map(({ run }) => `${run.config.slowPeriod} candles`) },
    { label: 'Starting cash', values: results.map(({ run }) => inr(run.initialCashPaise)) },
    { label: 'Simulation cost profile', values: results.map(({ run }) => costProfileLabel(run.costProfile)) },
    { label: 'Simulation cost model', values: results.map(({ run }) => costModelLabel(run)) },
    { label: 'Charge per buy', values: results.map(({ run }) => chargeLabel(run, 'buyChargePaise')) },
    { label: 'Charge per sell', values: results.map(({ run }) => chargeLabel(run, 'sellChargePaise')) },
    { label: 'Adverse slippage per share', values: results.map(({ run }) => inr(run.slippagePaise)) },
  ])
  let outcomes = $derived([
    { label: 'Buy fills', values: results.map(({ metrics }) => metrics.buyFills) },
    { label: 'Sell fills', values: results.map(({ metrics }) => metrics.sellFills) },
    { label: 'Total simulated charges', values: results.map(({ metrics }) => inr(metrics.chargesPaise)) },
    { label: 'Total simulated slippage', values: results.map(({ metrics }) => inr(metrics.slippagePaise)) },
    { label: 'P&L before charges and slippage', values: results.map(({ metrics }) => inr(metrics.grossPnlPaise)) },
    { label: 'Net P&L', values: results.map(({ metrics }) => inr(metrics.netPnlPaise)) },
    { label: 'Net return', values: results.map(({ metrics }) => rate(metrics.netReturn)) },
    { label: 'Closing equity', values: results.map(({ metrics }) => inr(metrics.closingEquityPaise)) },
    { label: 'Peak drawdown amount', values: results.map(({ metrics }) => inr(metrics.drawdownPaise)) },
    { label: 'Drawdown at candle closes', values: results.map(({ metrics }) => rate(metrics.drawdownRate)) },
    { label: 'Buy-and-hold net P&L', values: results.map(({ metrics }) => inr(metrics.benchmark?.netPnlPaise)) },
    { label: 'Buy-and-hold net return', values: results.map(({ metrics }) => rate(metrics.benchmark?.netReturn)) },
    { label: 'Buy-and-hold drawdown at candle closes', values: results.map(({ metrics }) => rate(metrics.benchmark?.drawdownRate)) },
    { label: 'Wins, strategy exits', values: results.map(({ metrics }) => wins(metrics.trades?.strategy)) },
    { label: 'Wins, including forced exits', values: results.map(({ metrics }) => wins(metrics.trades?.all)) },
  ])

  function chargeLabel(run: ReplayResult, side: 'buyChargePaise' | 'sellChargePaise') {
    if (run.costProfile?.model === zerodhaModel) return 'Tariff-based'
    return inr(sideCharges(run.costProfile, run.chargePaise)[side])
  }

  function requestedId(key: string) {
    const id = Number(params.get(key))
    return Number.isSafeInteger(id) && id > 0 ? id : undefined
  }

  function inr(paise: number | undefined) {
    return paise === undefined ? 'Unavailable' : money.format(paise / 100)
  }

  function rate(value: number | undefined) {
    return value === undefined ? 'Unavailable' : percent.format(value)
  }

  function wins(counts: TradeCounts | undefined) {
    if (!counts) return 'Unavailable'
    const winRate = counts.closed ? rate(counts.wins / counts.closed) : 'win rate unavailable'
    return `${counts.wins} of ${counts.closed} (${winRate})`
  }

  function optionLabel(run: ReplaySummary) {
    return `Run #${run.id} · ${stockPoolLabel(run)} · ${marketDateRange(run.sessionDate, run.endSessionDate)} · ${run.config.fastPeriod}/${run.config.slowPeriod} candles`
  }

  async function read<T>(path: string, signal: AbortSignal): Promise<T> {
    const response = await fetch(path, { cache: 'no-store', signal })
    if (response.status === 401) throw expiredSession
    if (response.status === 404) throw new Error('A selected replay is unavailable. Refresh the saved runs.')
    if (!response.ok) throw new Error('The replay service could not load the saved data.')
    return response.json()
  }

  async function load(kind: typeof pending, update: (signal: AbortSignal) => Promise<void>) {
    if (request) return
    const controller = new AbortController()
    request = controller
    pending = kind
    busy = true
    failure = ''
    results = []
    try {
      await update(controller.signal)
    } catch (error) {
      if (controller.signal.aborted) return
      failure = error instanceof TypeError
        ? 'The replay connection was interrupted.'
        : error instanceof Error ? error.message : 'Saved replays are unavailable.'
      if (error === expiredSession) onSignedOut?.()
    } finally {
      controller.abort()
      request = undefined
      busy = false
    }
  }

  function loadHistory() {
    return load('history', async (signal) => {
      const history = await read<ReplaySummary[]>('/api/replays/history', signal)
      if (signal.aborted) return
      const recent = history.filter((run) => run.status === 'completed')
      const selectedOlder = runs.filter((run) => (run.id === firstId || run.id === secondId) &&
        !recent.some((entry) => entry.id === run.id))
      runs = [...recent, ...selectedOlder]
    })
  }

  function compare() {
    if (firstId === undefined || secondId === undefined || firstId === secondId) return
    const ids = [firstId, secondId]
    return load('results', async (signal) => {
      const pair = await Promise.all(ids.map((id) =>
        read<ReplayResult>(`/api/replays/${id}`, signal)))
      if (signal.aborted) return
      results = pair.map((run) => ({ run, metrics: summarizeReplay(run) }))
      runs = [...runs, ...pair.filter((run) => !runs.some((entry) => entry.id === run.id))]
    })
  }

  function clearResults() {
    results = []
    failure = ''
  }

  onMount(() => {
    let mounted = true
    void loadHistory().then(() => {
      if (mounted && !failure && canCompare) void compare()
    })
    return () => {
      mounted = false
      request?.abort()
    }
  })
</script>

<header class="page-header">
  <a class="text-action" href="/backtests">Backtests</a>
  <h1>Compare backtests</h1>
</header>

<section class="panel" aria-labelledby="compare-title">
  <header class="panel-heading">
    <h2 id="compare-title">Saved runs</h2>
    <button type="button" class="secondary" disabled={busy} onclick={loadHistory}>Refresh saved runs</button>
  </header>

  <div class="comparison">
    {#if runs.length >= 2}
      <form onsubmit={(event) => { event.preventDefault(); void compare() }}>
        <label>First backtest
          <select bind:value={firstId} disabled={busy} onchange={clearResults}>
            <option value={undefined}>Choose a replay</option>
            {#each runs as run (run.id)}
              <option value={run.id} disabled={run.id === secondId}>{optionLabel(run)}</option>
            {/each}
          </select>
        </label>
        <label>Second backtest
          <select bind:value={secondId} disabled={busy} onchange={clearResults}>
            <option value={undefined}>Choose a replay</option>
            {#each runs as run (run.id)}
              <option value={run.id} disabled={run.id === firstId}>{optionLabel(run)}</option>
            {/each}
          </select>
        </label>
        <button type="submit" disabled={!canCompare || busy}>Compare runs</button>
      </form>
    {:else if !busy && !failure}
      <p>Complete at least two backtests to compare their results.</p>
    {/if}

    {#if busy}
      <p class="muted" role="status">{pending === 'history' ? 'Loading saved backtests…' : 'Loading comparison…'}</p>
    {:else if failure}
      <div class="failure">
        <p class="warning" role="alert">{failure}</p>
        <button type="button" class="secondary" onclick={pending === 'history' ? loadHistory : compare}>Retry</button>
      </div>
    {/if}

    {#if results.length}
      {#if scopeDifference}
        <p class="scope warning" role="status">These runs differ in {scopeDifference}.</p>
      {:else}
        <p class="scope muted" role="status">The recorded data and simulation baselines match.</p>
      {/if}
      <table aria-label="Saved backtest settings and results">
        <thead>
          <tr>
            <th scope="col">Metric</th>
            {#each results as { run } (run.id)}
              <th scope="col"><a class="text-action" href={`/replay?run=${run.id}`}>Run #{run.id}</a></th>
            {/each}
          </tr>
        </thead>
        <tbody aria-label="Settings">
          <tr class="section-label"><th scope="rowgroup" colspan="3">Settings</th></tr>
          {#each settings as row (row.label)}
            <tr class:changed={row.values[0] !== row.values[1]}>
              <th scope="row">{row.label}{#if row.values[0] !== row.values[1]}<small>Changed</small>{/if}</th>
              <td>{row.values[0]}</td>
              <td>{row.values[1]}</td>
            </tr>
          {/each}
        </tbody>
        <tbody aria-label="Results">
          <tr class="section-label"><th scope="rowgroup" colspan="3">Results</th></tr>
          {#each outcomes as row (row.label)}
            <tr>
              <th scope="row">{row.label}</th>
              <td>{row.values[0]}</td>
              <td>{row.values[1]}</td>
            </tr>
          {/each}
        </tbody>
      </table>
      <p class="muted">Buy-and-hold uses the same starting cash. It buys whole shares at the first available open, keeps leftover cash and sells at the last available close. Drawdown uses starting equity and available candle closes.</p>
      {#if results.some(({ run }) => run.costProfile?.model === zerodhaModel)}
        <p class="muted">{zerodhaMetricsLimitation}</p>
      {/if}
    {/if}
  </div>
</section>

<style>
  .page-header { display: grid; justify-items: start; }
  .text-action { display: inline-flex; align-items: center; min-height: 42px; font-weight: 650; }
  .comparison { display: grid; gap: 12px; padding: 12px 16px 16px; }
  form, .failure { display: flex; flex-wrap: wrap; align-items: end; gap: 8px 12px; }
  label { display: grid; flex: 1 1 13rem; min-width: 0; gap: 4px; color: var(--quiet); font-size: 13px; }
  select {
    min-height: 42px;
    min-width: 0;
    padding: 4px 8px;
    color: var(--ink);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font: inherit;
  }
  table { width: 100%; border-collapse: collapse; table-layout: fixed; }
  th, td { padding: 7px 8px; text-align: start; border-bottom: 1px solid var(--grid); overflow-wrap: anywhere; }
  thead th, .section-label > th { background: var(--shelf); }
  tbody th { font-weight: 550; }
  .section-label > th { font-weight: 650; }
  .changed > * { background: var(--active); }
  .changed small { display: block; color: var(--quiet); font-weight: 500; }
  .scope { padding: 8px 12px; background: var(--shelf); border: 1px solid var(--grid); border-radius: 8px; }
</style>
