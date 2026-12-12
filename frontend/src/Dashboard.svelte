<script lang="ts">
  import { onMount } from 'svelte'
  import CandleChart from './CandleChart.svelte'
  import { loadSnapshot, marketDate, type Snapshot } from './market-data'
  import { summarizeReplay, type ReplayResult, type ReplaySummary } from './replay-comparison'

  interface PaperStatus {
    playback: { status: 'ready' | 'available' | 'interrupted' | 'exhausted' }
    runs: { id: number; strategyActive: boolean; feedStatus: string }[]
  }

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  let paper = $state.raw<PaperStatus>()
  let runs = $state.raw<ReplaySummary[]>()
  let snapshot = $state.raw<Snapshot>()
  let latestNet = $state<number>()
  let unavailable = $state<string[]>([])
  let loading = $state(true)
  let request: AbortController | undefined

  const currency = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' })
  const feedLabels = {
    ready: 'Recorded feed ready',
    available: 'Recorded feed playing',
    interrupted: 'Recorded feed interrupted',
    exhausted: 'Recorded feed complete',
  }
  let completed = $derived(runs?.filter((run) => run.status === 'completed'))
  let inProgress = $derived(runs?.find((run) => run.status !== 'completed'))
  let active = $derived(paper?.runs.filter((run) => run.strategyActive))
  let needsReview = $derived(active?.filter((run) => run.feedStatus === 'interrupted' || run.feedStatus === 'awaitingReview'))

  async function read<T>(path: string, signal: AbortSignal): Promise<T> {
    const response = await fetch(path, { signal, cache: 'no-store' })
    if (response.status === 401) onSignedOut()
    if (!response.ok) throw new Error('Request unavailable')
    return response.json()
  }

  async function refresh() {
    request?.abort()
    request = new AbortController()
    const { signal } = request
    loading = true
    const loads = [
      ['Infosys prices', async () => {
        const result = await loadSnapshot(signal)
        if (signal.aborted) return
        if (result.kind === 'signed-out') onSignedOut()
        if (result.kind !== 'ready') throw new Error('Snapshot unavailable')
        snapshot = result.snapshot
      }],
      ['Recent backtests', async () => {
        const history = await read<ReplaySummary[]>('/api/replays/history', signal)
        if (signal.aborted) return
        runs = history
        latestNet = undefined
        const last = history.find((run) => run.status === 'completed')
        if (last) {
          const result = await read<ReplayResult>(`/api/replays/${last.id}`, signal)
          if (!signal.aborted) latestNet = summarizeReplay(result).netPnlPaise
        }
      }],
      ['Paper status', async () => {
        const status = await read<PaperStatus>('/api/paper-runs', signal)
        if (!signal.aborted) paper = status
      }],
    ] as const
    const results = await Promise.allSettled(loads.map(([, load]) => load()))
    if (signal.aborted) return
    unavailable = loads.flatMap(([label], index) => results[index].status === 'rejected' ? [label] : [])
    loading = false
  }

  onMount(() => {
    void refresh()
    return () => request?.abort()
  })
</script>

<dl class="panel dashboard-summary" aria-label="Workspace status">
  <div><dt>Recent backtests</dt><dd>{completed ? `${completed.length} completed` : loading ? 'Checking…' : 'Unavailable'}</dd></div>
  <div><dt>Last backtest net P&amp;L</dt><dd class:positive={latestNet !== undefined && latestNet > 0}>{latestNet === undefined ? '—' : currency.format(latestNet / 100)}</dd></div>
  <div><dt>Paper feed</dt><dd>{paper ? feedLabels[paper.playback.status] : loading ? 'Checking…' : 'Unavailable'}</dd></div>
  <div><dt>Active paper runs</dt><dd>{active?.length ?? '—'}</dd></div>
</dl>

<div class="dashboard-grid">
  <section class="panel" aria-labelledby="dashboard-chart-title">
    <header class="panel-heading">
      <h2 id="dashboard-chart-title">Infosys <span class="instrument-symbol">INFY · NSE</span></h2>
      {#if snapshot}<span class="muted">1 min · {marketDate(snapshot.sessionDate)}</span>{/if}
    </header>
    {#if snapshot?.candles.length}
      <CandleChart candles={snapshot.candles} />
      <footer class="chart-credits dashboard-credits">
        <span>Archive prices in INR · Times in IST</span>
        <a href="https://www.tradingview.com/">Charts by TradingView</a>
      </footer>
    {:else}
      <p class="plot-message dashboard-placeholder" role="status">{loading ? 'Loading Infosys prices…' : snapshot ? 'This snapshot has no candles.' : 'Infosys prices are unavailable.'}</p>
    {/if}
  </section>

  <aside class="dashboard-actions" aria-label="Dashboard actions">
    <section class="panel" aria-labelledby="attention-title">
      <header class="panel-heading"><h2 id="attention-title">Needs attention</h2></header>
      <div class="dashboard-body">
        {#if needsReview?.length}
          <p class="warning">Paper runs need feed review.</p>
          <ul>
            {#each needsReview as run (run.id)}
              <li><a href={`/paper/runs/${run.id}`}>Review run #{run.id}</a></li>
            {/each}
          </ul>
        {:else if paper?.playback.status === 'interrupted'}
          <p class="warning">Recorded paper feed interrupted.</p>
          <a href="/paper">Review paper account</a>
        {:else if loading}
          <p class="muted" role="status">Checking workspace status…</p>
        {:else if paper}
          <p class="muted">No active paper runs need attention.</p>
          <a href="/paper">Open paper account</a>
        {/if}
        {#if unavailable.length}
          <p role="status">{unavailable.join(', ')} could not load.</p>
          <button class="secondary" type="button" disabled={loading} onclick={refresh}>{loading ? 'Checking…' : 'Retry'}</button>
        {/if}
      </div>
    </section>
    <section class="panel dashboard-body" aria-labelledby="example-title">
      <h2 id="example-title">Infosys example</h2>
      <p class="muted">Follow a moving-average decision to its simulated fill using the archived Infosys session.</p>
      <a class="button" href="/backtests/setup">Run Infosys example</a>
      {#if inProgress}<a href={`/replay?run=${inProgress.id}`}>Continue replay #{inProgress.id}</a>{/if}
    </section>
  </aside>

  <section class="panel dashboard-recent" aria-labelledby="recent-title">
    <header class="panel-heading">
      <h2 id="recent-title">Recent work</h2>
      <a href="/backtests">All backtests</a>
    </header>
    {#if runs?.length}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Allow keyboard scrolling in every browser.) -->
      <div class="table-scroll" role="region" aria-label="Recent backtests" tabindex="0">
        <table>
          <thead><tr><th scope="col">Backtest</th><th scope="col">Dataset date</th><th scope="col">Status</th><th scope="col">Result</th></tr></thead>
          <tbody>
            {#each runs.slice(0, 4) as run (run.id)}
              <tr>
                <th scope="row">INFY moving-average crossover #{run.id}</th>
                <td>{marketDate(run.sessionDate)}</td>
                <td>{run.status === 'completed' ? 'Completed' : run.status === 'running' ? 'In progress' : 'Ready'}</td>
                <td><a href={`/replay?run=${run.id}`}>{run.status === 'completed' ? 'Open result' : 'Open replay'} <span class="visually-hidden">#{run.id}</span></a></td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}
      <div class="dashboard-body">
        {#if loading}
          <p role="status">Loading recent work…</p>
        {:else if runs}
          <p>No backtests yet.</p>
          <a href="/market-data">Review candle coverage in Market Data</a>
        {:else}
          <p role="status">Recent work is unavailable.</p>
        {/if}
      </div>
    {/if}
  </section>
</div>

<style>
  .dashboard-summary {
    display: grid;
    grid-template-columns: repeat(4, 1fr);
    padding: 12px 16px;
    gap: 12px 16px;
  }

  dd { font-weight: 650; }
  .positive { color: var(--up); }
  .dashboard-grid { display: grid; grid-template-columns: minmax(0, 2fr) minmax(230px, 1fr); gap: 12px; align-items: start; }
  .dashboard-actions { display: grid; gap: 12px; min-width: 0; }
  .dashboard-body { display: grid; gap: 8px; justify-items: start; padding: 12px 16px; }
  ul { margin: 0; padding-inline-start: 20px; }
  .dashboard-credits { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; }
  .dashboard-placeholder { display: grid; place-content: center; min-height: 290px; }
  .dashboard-recent { grid-column: 1 / -1; }
  .table-scroll { overflow-x: auto; }
  table a { display: inline-flex; min-height: 32px; align-items: center; }

  @media (max-width: 720px) {
    .dashboard-grid { grid-template-columns: minmax(0, 1fr); }
    .dashboard-summary { grid-template-columns: repeat(2, 1fr); }
  }
</style>
