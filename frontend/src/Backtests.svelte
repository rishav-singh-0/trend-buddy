<script lang="ts">
  import { onMount, tick } from 'svelte'
  import BacktestReport from './BacktestReport.svelte'
  import TradeExplorer from './TradeExplorer.svelte'
  import type { Catalog } from './strategy-settings'
  import { backtestRequest, backtestStatuses as statuses, isBacktestActive as active, candleInterval, dateTime, inr, runUrl, setupUrl, type EventRow, type Run } from './backtests'

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  const searchParams = new URLSearchParams(location.search)
  const runId = searchParams.get('run')
  const tradeView = searchParams.get('view') === 'trades'
  const executionView = searchParams.get('view') === 'execution' || location.hash === '#execution'
  const request = new AbortController()
  let runs = $state<Run[]>()
  let run = $state<Run>()
  let rows = $state<EventRow[]>([])
  let fills = $state(executionView)
  let eventPageFull = $state(false)
  let pending = $state(false)
  let rerunning = $state(false)
  let error = $state('')
  let eventError = $state('')
  let timer: ReturnType<typeof setTimeout>
  const filters = [
    { label: 'All runs', matches: (_item: Run) => true },
    { label: 'In progress', matches: active },
    { label: 'Completed', matches: (item: Run) => item.status === 'completed' },
    { label: 'Failed', matches: (item: Run) => item.status === 'failed' },
  ]
  const symbols = (item: Run) => item.inputs.stocks.map(stock => stock.symbol).join(', ')
  let catalog = $state<Catalog>()
  const name = (item: Run) => catalog?.strategies.find(strategy => strategy.id === item.inputs.strategy)?.label ?? item.inputs.strategy
  const tone = (value: number) => value < 0 ? 'bt-loss' : value > 0 ? 'positive' : ''
  let filter = $state(0)
  let query = $state('')
  const counts = $derived(filters.map(group => runs?.filter(group.matches).length))
  const visible = $derived(runs?.filter(item => filters[filter].matches(item)
    && `${name(item)} ${item.inputs.strategy} ${symbols(item)} #${item.id}`.toLowerCase().includes(query.trim().toLowerCase())))
  let dialog = $state<HTMLDialogElement>()
  let selectedId = $state<number>()
  const selected = $derived(runs?.find(item => item.id === selectedId))

  async function showDetails(id: number) {
    selectedId = id
    await tick()
    dialog?.showModal()
  }

  async function loadCatalog() {
    try {
      const response = await fetch('/api/strategies/catalog', { signal: request.signal, cache: 'no-store' })
      if (response.ok) catalog = await response.json()
    } catch {
      // Run IDs and saved settings remain usable without catalog labels.
    }
  }

  async function load() {
    error = ''
    clearTimeout(timer)
    try {
      if (runId) {
        run = await backtestRequest<Run>('/' + encodeURIComponent(runId), request.signal, onSignedOut)
        if (active(run)) timer = setTimeout(load, 750)
        else if (run.result && executionView) void loadEvents()
      } else {
        runs = await backtestRequest<Run[]>('', request.signal, onSignedOut)
        if (runs.some(active)) timer = setTimeout(load, 750)
      }
    } catch (failure) {
      if (!request.signal.aborted) error = failure instanceof Error ? failure.message : 'Could not load backtests.'
    }
  }

  async function loadEvents(append = false) {
    if (!runId || pending) return
    pending = true
    eventError = ''
    const after = append ? rows.at(-1)?.seq ?? 0 : 0
    try {
      const page = await backtestRequest<EventRow[]>(`/${encodeURIComponent(runId)}/events?after=${after}&fills=${fills}`, request.signal, onSignedOut)
      rows = append ? [...rows, ...page] : page
      eventPageFull = page.length === 200
    } catch (failure) {
      if (!request.signal.aborted) eventError = failure instanceof Error ? failure.message : 'Could not load the trace.'
    } finally { pending = false }
  }

  async function rerun() {
    if (!runId || rerunning) return
    rerunning = true
    error = ''
    try {
      const result = await backtestRequest<{ id: number }>(`/${encodeURIComponent(runId)}/rerun`, request.signal, onSignedOut, { method: 'POST' })
      location.assign(runUrl(result.id))
    } catch (failure) {
      if (!request.signal.aborted) error = failure instanceof Error ? failure.message : 'Could not rerun the backtest.'
    } finally { rerunning = false }
  }

  onMount(() => {
    void load()
    void loadCatalog()
    return () => { clearTimeout(timer); request.abort() }
  })
</script>

{#snippet status(item: Run)}
  <span class={`pill dot ${statuses[item.status].color}`}>{statuses[item.status].label}</span>
{/snippet}

{#if runId}
  <div class="stats">
    <a class="text-action stats-back" href="/backtests">← Back to Backtests</a>
    {#if run}
      {@const interval = run.result && candleInterval(run.result.coverage)}
      <header class="stats-heading">
        <div>
          <p class="stats-context">Backtest #{run.id} · Version {run.inputs.version} {@render status(run)}</p>
          <h1>{name(run)}</h1>
          <p class="stats-subtitle">{symbols(run)} · {#if tradeView && run.inputs.stocks.length > 1}Shared account · {/if}{#if run.inputs.timeframe}{run.inputs.timeframe} strategy timeframe · {/if}{#if interval && interval !== run.inputs.timeframe}{interval} source candles · {/if}{run.inputs.from} to {run.inputs.to}</p>
        </div>
        {#if run.result && !executionView && !tradeView}<button class="action" id="stats-print" type="button" onclick={() => window.print()}>Print report</button>{/if}
      </header>
      {#if active(run)}<p class="stats-subtitle" role="status">{run.status === 'queued' ? 'Waiting to start…' : 'Running simulation…'}</p>{/if}
      {#if run.status === 'failed'}<p role="alert">{run.error ?? 'The backtest failed.'}</p>{/if}
      {#if run.result}
        <nav class="stats-views" aria-label="Backtest views">
          <a href={runUrl(run.id)} aria-current={tradeView || executionView ? undefined : 'page'}>Portfolio stats</a>
          <a href={runUrl(run.id) + '&view=trades'} aria-current={tradeView ? 'page' : undefined}>Trade explorer</a>
          <a href={runUrl(run.id) + '&view=execution'} aria-current={executionView ? 'page' : undefined}>Execution trace, coverage, and run inputs</a>
        </nav>
      {/if}
      {#if run.result && !executionView && !tradeView}
        <BacktestReport {run} result={run.result} />
      {:else if run.result && tradeView}
        <TradeExplorer {run} result={run.result} {onSignedOut} />
      {:else}
        {#if run.result}
          {@const result = run.result}
          <section class="card stats-card" id="execution"><h2>Decisions and execution</h2>
            <label class="choice-row"><input type="checkbox" bind:checked={fills} disabled={pending} onchange={() => loadEvents()} /> Fills only</label>
            {#if eventError}<p role="alert">{eventError}</p><button class="action" type="button" onclick={() => loadEvents()}>Retry</button>{/if}
            {#each rows as row (row.seq)}
              <details><summary>{dateTime(row.event.time)} IST · {row.event.decision.symbol} · {row.event.decision.type}</summary>
                <pre>{JSON.stringify(row.event.decision, null, 2)}</pre>
              </details>
            {:else}
              <p role="status">{pending ? 'Loading events…' : 'No matching events.'}</p>
            {/each}
            {#if eventPageFull}<button class="action" type="button" disabled={pending} onclick={() => loadEvents(true)}>Load more</button>{/if}
          </section>
          <section class="card stats-card" aria-label="Saved performance details">
            <details>
              <summary>Execution and benchmark totals</summary>
              <dl class="allocation">
                <div><dt>Strategy exits won</dt><dd>{result.wins?.strategyClosed ? `${result.wins.strategy} of ${result.wins.strategyClosed}` : '—'}</dd></div>
                <div><dt>Exits won including square-offs</dt><dd>{result.wins?.allClosed ? `${result.wins.all} of ${result.wins.allClosed}` : '—'}</dd></div>
                {#if result.benchmark}<div><dt>Benchmark ending equity</dt><dd>{inr(result.benchmark.finalEquityPaise)}</dd></div>
                <div><dt>Benchmark net P&amp;L</dt><dd>{inr(result.benchmark.pnlPaise)}</dd></div>{/if}
                <div><dt>Strategy max drawdown at candle closes</dt><dd>{result.strategy.drawdownPct.toFixed(2)}%</dd></div>
                {#if result.benchmark}<div><dt>Benchmark max drawdown at candle closes</dt><dd>{result.benchmark.drawdownPct.toFixed(2)}%</dd></div>{/if}
              </dl>
            </details>
            <details><summary>Session-end equity</summary>
              <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
              <div class="stats-table-wrap" role="region" tabindex="0" aria-label="Session-end equity values">
                <table><thead><tr><th scope="col">Close (IST)</th><th scope="col">Strategy</th><th scope="col">Benchmark</th></tr></thead>
                  <tbody>{#each result.equity as point (point.time)}
                    <tr><td>{dateTime(point.time)}</td><td>{inr(point.strategyPaise)}</td><td>{point.benchmarkPaise === null ? '—' : inr(point.benchmarkPaise)}</td></tr>
                  {/each}</tbody>
                </table>
              </div>
            </details>
          </section>
          <section class="card stats-card" id="coverage"><h2>Candle coverage</h2>
            {#each result.coverage as stock (stock.symbol)}
              <p>{stock.symbol}: {stock.observed} of {stock.expected} candles observed; {stock.missing} missing.</p>
              {#if stock.calendar === 'archive-observed-sessions-v1'}
                <p>This archive has no pinned exchange calendar. Coverage counts only dates with at least one recorded candle; whole missing sessions cannot be distinguished from closures.</p>
              {/if}
              {#if stock.gaps.length}
                <details><summary>{stock.gaps.length} candle gaps · {stock.symbol}</summary><ul>
                  {#each stock.gaps as gap (gap.first)}
                    <li>{dateTime(gap.first)} to {dateTime(gap.last)} IST · {gap.count} missing</li>
                  {/each}
                </ul></details>
              {/if}
            {/each}
          </section>
        {/if}
        <section class="card stats-card" id="inputs">
          <h2>Run inputs</h2>
          <details><summary>Pinned inputs</summary><code>{run.build}</code><pre>{JSON.stringify(run.inputs, null, 2)}</pre></details>
          {#if !active(run)}
            <div class="card-actions">
              <button type="button" class="action" disabled={rerunning} onclick={rerun}>Run again with the same inputs</button>
              <a class="action" href={setupUrl(run.inputs, run.id)}>Run again with changes</a>
            </div>
          {/if}
        </section>
      {/if}
    {:else if !error}
      <p role="status">Loading backtest…</p>
    {/if}
    {#if error}{@render retry()}{/if}
  </div>
{:else}
  <div class="bt-page">
    <header class="bt-heading"><h1>Backtests</h1><a class="action primary" href="/strategies">+ New backtest</a></header>
    <div class="bt-ledger">
      <div class="bt-metrics" role="group" aria-label="Filter by run status">
        {#each filters as group, i (group.label)}
          <button class="status-metric" type="button" aria-pressed={filter === i}
            disabled={!runs} onclick={() => { filter = i }}>
            <span>{group.label}</span><strong>{counts[i] ?? '—'}</strong>
          </button>
        {/each}
      </div>
      <section class="bt-panel" aria-labelledby="ledger-title">
        <div class="bt-toolbar">
          <h2 id="ledger-title">Run history</h2>
          <label class="bt-search">
            <span class="bt-sr">Search backtests</span><span aria-hidden="true">⌕</span>
            <input type="search" placeholder="Search strategy, symbol, or run ID" bind:value={query} />
          </label>
        </div>
        {#if error}
          {@render retry()}
        {:else if visible?.length}
          <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
          <div class="bt-table-scroll" role="region" aria-label="Backtest run table" tabindex="0">
            <table class="bt-table">
              <thead><tr><th scope="col">Strategy</th><th scope="col">Market data</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Run details</th></tr></thead>
              <tbody>
                {#each visible as item (item.id)}
                  <tr>
                    <th scope="row">{name(item)}<small>#{item.id} · Version {item.inputs.version} · {dateTime(Date.parse(item.createdAt) / 1000)} IST</small></th>
                    <td>{symbols(item)}<small>{item.inputs.from} to {item.inputs.to}</small></td>
                    <td>{@render status(item)}</td>
                    <td class="amount">
                      {#if item.result}
                        <strong class={tone(item.result.strategy.pnlPaise)}>{inr(item.result.strategy.pnlPaise)}</strong>
                      {:else}—{/if}
                    </td>
                    <td>
                      {#if item.status === 'completed'}
                        <a class="text-action bt-open" href={runUrl(item.id)} aria-label={`View stats for run #${item.id}`}>View stats <span aria-hidden="true">→</span></a>
                      {:else}
                        <button type="button" class="text-action bt-open" aria-label={`View details for run #${item.id}`}
                          onclick={() => showDetails(item.id)}>
                          Details <span aria-hidden="true">↗</span>
                        </button>
                      {/if}
                    </td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {:else}
          <p class="bt-empty" role="status">{!runs ? 'Loading backtests…' : runs.length ? 'No matching backtests.' : 'No backtests yet.'}</p>
        {/if}
      </section>
    </div>
    <dialog class="dialog" bind:this={dialog} aria-labelledby="run-dialog-title">
      {#if selected}
        <header class="bt-summary-head">
          <div><small>Backtest #{selected.id} · Version {selected.inputs.version}</small><h2 id="run-dialog-title">{name(selected)}</h2></div>
          {@render status(selected)}
        </header>
        <p class="bt-ready-note" role="status">
          {selected.status === 'queued' ? 'Waiting to start…' : selected.status === 'running' ? 'Running simulation…'
            : selected.status === 'failed' ? selected.error ?? 'The backtest failed.' : 'Results are ready.'}
        </p>
        <dl class="allocation bt-run-facts">
          <div><dt>Stock pool</dt><dd>{symbols(selected)}</dd></div>
          <div><dt>Market range</dt><dd>{selected.inputs.from} to {selected.inputs.to}</dd></div>
          <div><dt>Starting cash</dt><dd>{inr(selected.inputs.startingCashPaise)}</dd></div>
        </dl>
        <footer class="card-actions">
          <a class="action" href={runUrl(selected.id)}>{selected.status === 'completed' ? 'View stats' : 'Open run'}</a>
          <form method="dialog"><button class="action">Close</button></form>
        </footer>
      {/if}
    </dialog>
  </div>
{/if}

{#snippet retry()}
  <div class="bt-empty"><p role="alert">{error}</p><button class="action" type="button" onclick={load}>Retry loading</button></div>
{/snippet}

<style>
  pre { overflow: auto; }
  code { overflow-wrap: anywhere; }
  details { margin-block: 8px; }
  .bt-table th, .bt-table td { overflow-wrap: anywhere; }
  .bt-open { white-space: nowrap; }
</style>
