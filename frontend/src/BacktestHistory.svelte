<script lang="ts">
  import { onMount } from 'svelte'
  import { marketDate } from './market-data'
  import { stockPoolLabel, summarizeReplay, type ReplayResult, type ReplaySummary } from './replay-comparison'

  let { onSignedOut, strategy }: { onSignedOut?: () => void; strategy?: string } = $props()

  const lifecycle = new AbortController()
  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' })
  const sessionBounds = new Intl.DateTimeFormat('en-GB', {
    timeZone: 'Asia/Kolkata',
    day: 'numeric', month: 'short', year: 'numeric',
    hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
  })
  const statusLabels = { ready: 'Ready', running: 'In progress', completed: 'Completed' }

  let runs = $state.raw<ReplaySummary[]>([])
  let netResults = $state<Record<number, number | null>>({})
  let loading = $state(true)
  let error = $state('')
  let hasComparison = $derived(runs.filter((run) => run.status === 'completed').length >= 2)

  async function read<T>(url: string): Promise<T> {
    const response = await fetch(url, { cache: 'no-store', signal: lifecycle.signal })
    if (response.status === 401 && !lifecycle.signal.aborted) onSignedOut?.()
    if (!response.ok) throw new Error('Saved backtests could not load.')
    return response.json()
  }

  async function load() {
    loading = true
    error = ''
    try {
      const history = await read<ReplaySummary[]>('/api/replays/history')
      if (lifecycle.signal.aborted) return
      runs = strategy ? history.filter((run) => run.strategy === strategy) : history
      netResults = {}
    } catch {
      if (!lifecycle.signal.aborted) error = 'Saved backtests could not load.'
      return
    } finally {
      loading = false
    }

    // History summaries omit equity. Fetch completed results in small batches.
    const completed = runs.filter((run) => run.status === 'completed')
    for (let index = 0; index < completed.length && !lifecycle.signal.aborted; index += 4) {
      await Promise.all(completed.slice(index, index + 4).map(async ({ id }) => {
        try {
          const run = await read<ReplayResult>(`/api/replays/${id}`)
          if (!lifecycle.signal.aborted) netResults[id] = summarizeReplay(run).netPnlPaise
        } catch {
          if (!lifecycle.signal.aborted) netResults[id] = null
        }
      }))
    }
  }

  onMount(() => {
    void load()
    return () => lifecycle.abort()
  })
</script>

{#snippet candleSeries(run: ReplaySummary)}
  {@const instrument = [stockPoolLabel(run), run.venue].filter(Boolean).join(' · ')}
  {@const adjustment = run.adjustmentPolicy === 'archive-adjustment-unknown' ? 'Archive adjustment unknown' : run.adjustmentPolicy}
  {@const series = [run.source, run.interval, adjustment].filter(Boolean).join(' · ')}
  <div>{instrument || 'Unknown stock'}</div>
  {#if run.stockPool}
    <div class="muted">{run.interval} · {run.stockPool.length} pinned candle series</div>
  {:else}
    <div class="muted">{series || 'Series details unavailable'}</div>
  {/if}
{/snippet}

{#snippet bounds(run: ReplaySummary)}
  {#if run.startTime && run.endTime}
    {sessionBounds.formatRange(Date.parse(run.startTime), Date.parse(run.endTime))} IST
  {:else}
    {marketDate(run.sessionDate)}
  {/if}
{/snippet}

{#snippet revision(run: ReplaySummary, label = '')}
  {#if run.stockPool}
    <details class="revision">
      <summary>{run.stockPool.length} pinned revisions</summary>
      {#each run.stockPool as stock (stock.symbol)}
        <div>{stock.symbol}</div><code>{stock.revision}</code>
      {/each}
    </details>
  {:else if run.revision}
    <details class="revision">
      <summary>{label}<code>{run.revision.slice(0, 12)}</code></summary>
      <code>{run.revision}</code>
    </details>
  {:else}
    {label}Unavailable
  {/if}
{/snippet}

{#if !strategy}
  <header class="page-header">
    <h1>Backtests</h1>
    <a class="button secondary-link" href="/backtests/setup">New backtest</a>
  </header>
{/if}

<section class="panel" aria-labelledby="backtest-history">
  <header class="panel-heading">
    <h2 id="backtest-history">{strategy ? 'Run history' : 'Saved backtests'}</h2>
    {#if !strategy && hasComparison}
      <a class="text-action" href="/compare">Compare runs</a>
    {/if}
  </header>

  {#if loading}
    <p class="message muted" role="status">Loading backtests…</p>
  {:else if error}
    <div class="message error">
      <p class="warning" role="alert">{error}</p>
      <button type="button" class="secondary" onclick={load}>Retry</button>
    </div>
  {:else if !runs.length}
    <div class="message">
      <h3>No saved backtests</h3>
      {#if !strategy}
        <p class="muted">Configure a backtest to start building your history.</p>
      {/if}
    </div>
  {:else if strategy}
    <ul class="run-list">
      {#each runs as run (run.id)}
        <li>
          <div>
            <h3>Backtest #{run.id}</h3>
            {@render candleSeries(run)}
            <p class="muted">{@render bounds(run)} · {run.resumeIssue ? 'Resume blocked' : statusLabels[run.status]}
              {#if typeof netResults[run.id] === 'number'}
                · <span class:gain={netResults[run.id]! > 0} class:loss={netResults[run.id]! < 0}>{money.format(netResults[run.id]! / 100)} net</span>
              {/if}
            </p>
            {@render revision(run, 'Snapshot revision ')}
          </div>
          <a class="text-action" href={`/replay?run=${run.id}`}>{run.status === 'completed' ? 'Open result' : 'Open replay'}</a>
        </li>
      {/each}
    </ul>
  {:else}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll all table columns.) -->
    <div class="table-scroll" tabindex="0" role="region" aria-label="Saved backtests">
      <table aria-labelledby="backtest-history">
        <thead>
          <tr>
            <th scope="col">Backtest</th>
            <th scope="col">Version</th>
            <th scope="col">Candle series</th>
            <th scope="col">Session</th>
            <th scope="col">Snapshot revision</th>
            <th scope="col">Status</th>
            <th scope="col" class="value">Net P&amp;L</th>
            <th scope="col">Result</th>
          </tr>
        </thead>
        <tbody>
          {#each runs as run (run.id)}
            {@const pnl = netResults[run.id]}
            <tr>
              <th scope="row">Backtest #{run.id}</th>
              <td>{run.strategy}</td>
              <td>{@render candleSeries(run)}</td>
              <td>{@render bounds(run)}</td>
              <td>{@render revision(run)}</td>
              <td>{run.resumeIssue ? 'Resume blocked' : statusLabels[run.status]}</td>
              <td class="value" class:gain={typeof pnl === 'number' && pnl > 0} class:loss={typeof pnl === 'number' && pnl < 0}>
                {#if typeof pnl === 'number'}{money.format(pnl / 100)}
                {:else if run.status !== 'completed'}Pending
                {:else if pnl === null}Unavailable
                {:else}<span class="muted">Loading…</span>
                {/if}
              </td>
              <td><a class="text-action" href={`/replay?run=${run.id}`} aria-label={`${run.status === 'completed' ? 'Open result' : 'Open replay'} for backtest ${run.id}`}>{run.status === 'completed' ? 'Open result' : 'Open replay'}</a></td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {/if}
</section>

<style>
  .page-header, .error, li { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 8px 16px; }
  .page-header { min-height: 42px; }
  .secondary-link { color: var(--accent); background: var(--panel); border-color: var(--line); }
  .message { padding: 12px 16px; }
  h3 { margin: 0; font-size: 15px; }
  .table-scroll { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-variant-numeric: tabular-nums; }
  th, td { padding: 7px 12px; text-align: start; border-bottom: 1px solid var(--grid); }
  th:first-child { padding-inline-start: 16px; }
  th:last-child, td:last-child { padding-inline-end: 16px; }
  thead { background: var(--shelf); color: var(--quiet); }
  tbody th { font-weight: 650; }
  tbody tr:last-child > * { border-bottom: 0; }
  .value { text-align: end; white-space: nowrap; }
  .gain { color: var(--up, #087d6f); }
  .loss { color: var(--down, #c83b4b); }
  .text-action { display: inline-flex; align-items: center; min-height: 42px; font-weight: 650; white-space: nowrap; }
  .run-list { list-style: none; padding: 0; margin: 0; }
  .revision > code { display: block; overflow-wrap: anywhere; }
  li { padding: 7px 16px; border-bottom: 1px solid var(--grid); }
  li:last-child { border-bottom: 0; }
</style>
