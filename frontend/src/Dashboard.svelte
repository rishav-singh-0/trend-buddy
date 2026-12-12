<script lang="ts">
  import { onMount } from 'svelte'
  import CandleChart from './CandleChart.svelte'
  import { exampleQuery, loadSnapshot, loadWorkspaceExample, marketDate, marketDateRange, marketTime, replaySelectionIssue, type Snapshot, type WorkspaceExample } from './market-data'
  import { isActive, needsFeedReview, type FeedStatus, type PlaybackStatus, type RunStatus } from './paper-runs'
  import { summarizeReplay, type ReplayResult, type ReplaySummary } from './replay-comparison'

  interface PaperRun {
    id: number
    strategy: string
    status: RunStatus
    feedStatus: FeedStatus
    allocationPaise: number
    availablePaise: number
    blockedPaise: number
    realizedPnlPaise: number
    unrealizedPnlPaise: number
    orders: { id: number; side: string; status: string }[]
    events: { kind: string }[]
  }
  interface PaperStatus {
    playback: { status: PlaybackStatus }
    runs: PaperRun[]
  }

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  let paper = $state.raw<PaperStatus>()
  let runs = $state.raw<ReplaySummary[]>()
  let example = $state<WorkspaceExample>()
  let exampleLabel = $derived(example?.symbol === 'INFY' ? 'Infosys' : example?.symbol)
  let canRunExample = $derived(snapshot && (example?.endSessionDate || !replaySelectionIssue(snapshot)))
  let snapshot = $state.raw<Snapshot>()
  let latestNet = $state<number>()
  let unavailable = $state<string[]>([])
  let loading = $state(true)
  let request: AbortController | undefined

  const currency = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' })
  const quantity = new Intl.NumberFormat('en-IN')
  const feedLabels = {
    ready: 'Unavailable',
    available: 'Recorded feed playing',
    interrupted: 'Recorded feed interrupted',
    exhausted: 'Recorded feed complete',
  }
  let firstVisit = $derived(runs?.length === 0 && active?.length === 0)
  let completed = $derived(runs?.filter((run) => run.status === 'completed'))
  let inProgress = $derived(runs?.find((run) => run.status !== 'completed'))
  const balances = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const paperLabels = { running: 'Running', paused: 'Paused', closing: 'Closing' }
  const strategyLabels: Record<string, string> = {
    'recorded-infosys-entry-v1': 'Infosys recorded entry v1',
    'recorded-infosys-entry-v2': 'Infosys recorded entry v2',
  }
  let active = $derived(paper?.runs.filter(isActive))
  let needsReview = $derived(active?.filter((run) =>
    needsFeedReview(run) || (run.status === 'closing' && run.feedStatus === 'exhausted')))

  function affectedOrders(run: PaperRun) {
    const pending = run.orders.filter((order) => order.status === 'pending')
    if (pending.length) return pending
    const reconciliation = run.events.findLastIndex(({ kind }) => kind === 'feedReconciled')
    const last = run.orders.at(-1)
    if (run.feedStatus === 'awaitingReview' && run.events[reconciliation - 1]?.kind === 'orderCanceled'
      && last?.status === 'canceled') return [last]
    if (run.status === 'closing') {
      const sale = run.orders.findLast((order) => order.side === 'sell')
      if (sale) return [sale]
    }
    return []
  }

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
      ['Workspace example', async () => {
        snapshot = undefined
        const preferred = await loadWorkspaceExample(signal, onSignedOut)
        if (signal.aborted) return
        example = preferred
        const result = await loadSnapshot(signal, preferred.revision, preferred.sessionDate)
        if (signal.aborted) return
        if (result.kind === 'signed-out') onSignedOut()
        if (result.kind === 'ready') snapshot = result.snapshot
        else if (result.kind === 'error') throw new Error('Snapshot unavailable')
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

{#snippet exampleCard()}
  <section class="panel example-body" aria-labelledby="example-title">
    <h2 id="example-title">{exampleLabel ? `${exampleLabel} example` : 'Workspace example'}</h2>
    {#if example?.endSessionDate}
      <p>Saved range · {marketDateRange(example.sessionDate, example.endSessionDate)}</p>
    {/if}
    {#if example && canRunExample}
      <p class="muted">Follow a moving-average buy signal through to its simulated fill.</p>
      <a class="button" href={`/backtests/setup?${exampleQuery(example)}`}>Run {exampleLabel} example</a>
    {:else if !loading}
      <p class="muted">Import candles or choose an available session in Market Data.</p>
    {/if}
    <a href="/market-data#workspace-example">Change workspace example</a>
    {#if inProgress}<a href={`/replay?run=${inProgress.id}`}>Continue replay #{inProgress.id}</a>{/if}
  </section>
{/snippet}

<dl class="panel dashboard-summary" aria-label="Workspace status">
  <div><dt>Backtests</dt><dd>{runs?.length === 0 ? 'None yet' : completed ? `${completed.length} completed` : loading ? 'Checking…' : 'Unavailable'}</dd></div>
  <div><dt>Last backtest net P&amp;L</dt><dd class:positive={latestNet !== undefined && latestNet > 0}>{latestNet === undefined ? '—' : currency.format(latestNet / 100)}</dd></div>
  <div><dt>Paper feed</dt><dd>{paper ? feedLabels[paper.playback.status] : loading ? 'Checking…' : 'Unavailable'}</dd></div>
  <div><dt>Active paper runs</dt><dd>{active?.length ?? '—'}</dd></div>
</dl>

<div class="dashboard-grid">
  <section class="panel dashboard-chart" aria-labelledby="dashboard-chart-title">
    <header class="panel-heading">
      <h2 id="dashboard-chart-title">{exampleLabel ?? 'Example prices'} {#if example}<span class="instrument-symbol">{example.symbol === 'INFY' ? 'INFY · NSE' : 'NSE'}</span>{/if}</h2>
      {#if snapshot}<span class="muted">1 min · {example?.endSessionDate ? 'First session · ' : ''}{marketDate(snapshot.sessionDate)}</span>{/if}
    </header>
    {#if snapshot}
      <div class="dashboard-coverage">
        <p class="muted">{quantity.format(snapshot.observedCount)} of {quantity.format(snapshot.expectedCount)} expected candles present</p>
        {#if snapshot.gaps.length}
          <details>
            <summary class="warning">{quantity.format(snapshot.expectedCount - snapshot.observedCount)} missing candles · {snapshot.gaps.length} {snapshot.gaps.length === 1 ? 'gap' : 'gaps'}</summary>
            <ul>
              {#each snapshot.gaps as gap (gap.first)}
                <li>{marketTime(gap.first)}{gap.last !== gap.first ? ` to ${marketTime(gap.last)}` : ''} IST · {gap.count} {gap.count === 1 ? 'candle' : 'candles'}</li>
              {/each}
            </ul>
          </details>
        {/if}
      </div>
    {/if}
    {#if snapshot?.candles.length}
      <CandleChart candles={snapshot.candles} />
      <footer class="chart-credits dashboard-credits">
        <span>Prices in INR · Times in IST</span>
        <details>
          <summary>Chart credits</summary>
          <span>TradingView Lightweight Charts™</span><br />
          <a href="https://www.tradingview.com/">TradingView, Inc.</a>
        </details>
      </footer>
    {:else}
      <p class="plot-message dashboard-placeholder" role="status">{loading ? 'Loading example prices…' : snapshot ? 'This snapshot has no candles.' : 'The selected session is unavailable.'}</p>
    {/if}
  </section>

  <aside class="dashboard-actions" aria-label="Dashboard actions">
    {#if firstVisit}{@render exampleCard()}{/if}
    <section class="panel" class:has-issue={needsReview?.length || paper?.playback.status === 'interrupted'} aria-labelledby="attention-title">
      <header class="panel-heading">
        <h2 id="attention-title">{firstVisit ? 'Paper trading' : 'Needs attention'}</h2>
        {#if needsReview?.length}<span class="muted warning">{needsReview.length} {needsReview.length === 1 ? 'issue' : 'issues'}</span>{/if}
      </header>
      <div class="dashboard-body">
        {#if needsReview?.length}
          <ul class="alerts">
            {#each needsReview as run (run.id)}
              <li>
                <strong class="warning">{run.feedStatus === 'awaitingReview' ? 'Reconciled · Awaiting resume'
                  : run.feedStatus === 'exhausted' ? 'Recording ended during square-off' : 'Feed interruption'}</strong>
                <a href={`/paper/runs/${run.id}#paper-activity`}>Review run #{run.id}</a>
                {#each affectedOrders(run) as order (order.id)}
                  <a href={`/paper/runs/${run.id}#paper-order-${order.id}`}>Review order #{order.id}</a>
                {/each}
              </li>
            {/each}
          </ul>
        {:else if paper?.playback.status === 'interrupted'}
          <p class="warning">Recorded paper feed interrupted.</p>
          <a href="/paper">Review paper account</a>
        {:else if loading}
          <p class="muted" role="status">Checking workspace status…</p>
        {:else if paper?.playback.status === 'ready'}
          <div>
            <h3>Paper feed unavailable</h3>
            <p class="muted">Start the shared recording in <a href="/paper">Paper</a> to try a paper run.</p>
          </div>
        {:else if paper}
          <div>
            <h3>No open issues</h3>
            <p class="muted">No active paper runs need attention.</p>
          </div>
        {/if}
        {#if unavailable.length}
          <p role="status">{unavailable.join(', ')} could not load.</p>
          <button class="secondary" type="button" disabled={loading} onclick={refresh}>{loading ? 'Checking…' : 'Retry'}</button>
        {/if}
      </div>
    </section>
    {#if !firstVisit}{@render exampleCard()}{/if}
    {#if firstVisit && canRunExample}
      <section class="panel example-body" aria-labelledby="import-title">
        <h2 id="import-title">Run your own backtest</h2>
        <p class="muted">Import an NSE candle snapshot in <a href="/market-data">Market Data</a> to check its coverage.</p>
      </section>
    {/if}
  </aside>

  {#if active?.length}
    <section class="panel dashboard-paper" aria-labelledby="dashboard-paper-title">
      <header class="panel-heading"><h2 id="dashboard-paper-title">Active paper runs</h2><a href="/paper">Paper account</a></header>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Allow keyboard scrolling in every browser.) -->
      <div class="table-scroll" role="region" aria-label="Active paper runs" tabindex="0">
        <table>
          <thead><tr><th scope="col">Strategy run</th><th scope="col">Status</th><th scope="col">Allocation</th><th scope="col">Available to trade</th><th scope="col">Blocked cash</th><th scope="col">P&amp;L before fees</th></tr></thead>
          <tbody>
            {#each active as run (run.id)}
              <tr>
                <th scope="row"><a href={`/paper/runs/${run.id}`}>{strategyLabels[run.strategy] ?? run.strategy} #{run.id}</a></th>
                <td>{paperLabels[run.status]}</td>
                <td>{balances.format(run.allocationPaise / 100)}</td>
                <td>{balances.format(run.availablePaise / 100)}</td>
                <td>{balances.format(run.blockedPaise / 100)}</td>
                <td>{currency.format((run.realizedPnlPaise + run.unrealizedPnlPaise) / 100)}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
    </section>
  {/if}

  <section class="panel dashboard-recent" aria-labelledby="recent-title">
    <header class="panel-heading">
      <h2 id="recent-title">Recent work</h2>
      <a href="/backtests">All backtests</a>
    </header>
    {#if runs?.length}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Allow keyboard scrolling in every browser.) -->
      <div class="table-scroll recent-runs" role="region" aria-label="Recent backtests" tabindex="0">
        <table>
          <thead><tr><th scope="col">Backtest</th><th scope="col">Interval</th><th scope="col">Market range</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Result</th></tr></thead>
          <tbody>
            {#each runs.slice(0, 4) as run (run.id)}
              <tr>
                <th scope="row">{run.symbol ?? 'Unknown stock'} moving-average crossover #{run.id}</th>
                <td>1 min</td>
                <td>{marketDateRange(run.sessionDate, run.endSessionDate)}</td>
                <td>{run.status === 'completed' ? 'Completed' : run.status === 'running' ? 'In progress' : 'Ready'}</td>
                <td>{run.id === completed?.[0]?.id && latestNet !== undefined ? currency.format(latestNet / 100) : '—'}</td>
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
          <div><h3>No backtests yet</h3><p class="muted">Review candle coverage in <a href="/market-data">Market Data</a> before starting a backtest.</p></div>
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
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }

  .dashboard-summary div { padding: 9px 14px; }
  .dashboard-summary div + div { border-inline-start: 1px solid var(--grid); }
  dd { font-weight: 650; }
  .dashboard-summary dd { font-size: 16px; }
  .positive { color: var(--up); }
  .dashboard-grid { display: grid; grid-template-columns: minmax(0, 1fr) minmax(215px, 23%); gap: 12px; align-items: start; }
  .dashboard-actions { display: grid; gap: 12px; min-width: 0; }
  .dashboard-body, .example-body { display: grid; gap: 3px; justify-items: start; padding: 13px 16px; }
  .example-body .button { margin-top: 4px; }
  .has-issue { box-shadow: inset 3px 0 var(--warning); }
  .alerts { display: grid; gap: 8px; margin: 0; padding: 0; list-style: none; }
  .alerts li { display: grid; justify-items: start; }
  .dashboard-chart :global(.chart) { height: clamp(320px, 49vh, 560px); }
  .dashboard-coverage { padding: 8px 14px; border-bottom: 1px solid var(--grid); }
  .dashboard-coverage ul { margin-block: 4px 0; padding-inline-start: 20px; }
  .dashboard-credits { display: flex; flex-wrap: wrap; justify-content: space-between; align-items: center; gap: 4px 12px; padding: 8px 14px; }
  .dashboard-credits summary { color: var(--quiet); }
  .dashboard-placeholder { display: grid; place-content: center; min-height: 290px; }
  .dashboard-recent, .dashboard-paper { grid-column: 1 / -1; }
  .table-scroll { overflow-x: auto; }
  .recent-runs table { min-width: 570px; }
  .recent-runs :is(th, td) { text-align: start; padding: 7px 14px; }
  .recent-runs thead th { color: var(--quiet); font-size: 13px; font-weight: 600; }
  table a, .alerts a, .dashboard-recent header a, .dashboard-paper header a { display: inline-flex; min-height: 42px; align-items: center; }

  @media (max-width: 720px) {
    .dashboard-grid { grid-template-columns: minmax(0, 1fr); }
    .dashboard-summary { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .dashboard-summary div:nth-child(3) { border-inline-start: 0; }
    .dashboard-summary div:nth-child(n+3) { border-top: 1px solid var(--grid); }
  }
</style>
