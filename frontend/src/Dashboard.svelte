<script lang="ts">
  import type { ProviderSettings } from './provider-settings'
  import { onMount } from 'svelte'
  import Holdings from './Holdings.svelte'
  import PaperOrderbook from './PaperOrderbook.svelte'
  import { backtestRequest, backtestStatuses, inr, isBacktestActive, runUrl, type Run as BacktestRun } from './backtests'
  import type { Catalog } from './strategy-settings'
  import { isActive, needsFeedReview, paperMoney, strategyLabels, type FeedStatus, type OrderRun, type RunStatus } from './paper-runs'

  type Run = OrderRun & {
    status: RunStatus
    feedStatus: FeedStatus
    allocationPaise: number
    availablePaise: number
    blockedPaise: number
    realizedPnlPaise: number
    unrealizedPnlPaise: number
    events: { kind: string }[]
  }
  const labels = { running: 'Running', paused: 'Paused', closing: 'Closing' }
  const pnl = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' })
  let { onSignedOut, providers }: { onSignedOut: () => void; providers: ProviderSettings | null | undefined } = $props()
  let runs = $state.raw<Run[]>()
  let pending = $state(true)
  let failed = $state(false)
  let interrupted = $state(false)
  let active = $derived(runs?.filter(isActive) ?? [])
  let issues = $derived(active.filter(run => needsFeedReview(run) || run.status === 'closing' && run.feedStatus === 'exhausted'))
  const request = new AbortController()

  let backtests = $state.raw<BacktestRun[]>()
  let catalog = $state.raw<Catalog>()
  let backtestError = $state(false)
  let backtestTimer: ReturnType<typeof setTimeout> | undefined

  async function loadBacktests() {
    clearTimeout(backtestTimer)
    backtestError = false
    try {
      const list = await backtestRequest<BacktestRun[]>('', request.signal, onSignedOut)
      if (!request.signal.aborted) backtests = list.slice(0, 5)
    } catch {
      if (!request.signal.aborted) backtestError = true
    } finally {
      if (!request.signal.aborted && backtests?.some(isBacktestActive)) {
        backtestTimer = setTimeout(loadBacktests, 1000)
      }
    }
  }

  async function loadCatalog() {
    try {
      const response = await fetch('/api/strategies/catalog', { signal: request.signal, cache: 'no-store' })
      if (response.ok) catalog = await response.json()
    } catch {
      // Strategy IDs still identify runs when the catalog is unavailable.
    }
  }

  function affectedOrders(run: Run) {
    const pending = run.orders.filter(order => order.status === 'pending')
    if (pending.length) return pending
    const reconciliation = run.events.findLastIndex(({ kind }) => kind === 'feedReconciled')
    const last = run.orders.at(-1)
    if (run.feedStatus === 'awaitingReview' && run.events[reconciliation - 1]?.kind === 'orderCanceled'
      && last?.status === 'canceled') return [last]
    const sale = run.status === 'closing' ? run.orders.findLast(order => order.side === 'sell') : undefined
    return sale ? [sale] : []
  }

  async function load() {
    pending = true
    failed = false
    try {
      const response = await fetch('/api/paper-runs', { signal: request.signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const result = await response.json()
      if (request.signal.aborted) return
      runs = result.runs
      interrupted = result.playback.status === 'interrupted'
    } catch {
      if (!request.signal.aborted) failed = true
    } finally {
      pending = false
    }
  }

  onMount(() => {
    void load()
    void loadBacktests()
    void loadCatalog()
    return () => {
      clearTimeout(backtestTimer)
      request.abort()
    }
  })
</script>

<h1>Dashboard</h1>
<Holdings totals {onSignedOut} {providers} />
<div class="grid">
  <PaperOrderbook {runs} dashboard loading={pending} />
  <section class="card" style:--span={5} aria-labelledby="deployed-strategies">
    <div class="card-head"><div><h2 id="deployed-strategies">Deployed strategies</h2><p>Simulated execution · P&amp;L before fees</p></div>
      {#if runs}<span class="pill green">{active.filter(run => run.status === 'running').length} running</span>{/if}
    </div>
    <div class="entries">
      {#each active as run (run.id)}
        <div class="entry">
          <div><h3><a href={`/deploy/runs/${run.id}`}>{strategyLabels[run.strategy] ?? run.strategy}</a></h3>
            <p>Run #{run.id} · {paperMoney.format(run.allocationPaise / 100)} allocated</p>
            <p>{paperMoney.format(run.availablePaise / 100)} available · {paperMoney.format(run.blockedPaise / 100)} blocked</p></div>
          <div><strong class="amount">{pnl.format((run.realizedPnlPaise + run.unrealizedPnlPaise) / 100)}</strong>
            <span class="pill" class:green={run.status === 'running'} class:amber={run.status !== 'running'}>{labels[run.status]}</span></div>
        </div>
      {:else}<p class="status-empty" role="status">{pending ? 'Loading paper runs…' : failed ? 'Paper runs are unavailable.' : 'No active paper runs.'}</p>{/each}
    </div>
    {#if interrupted || issues.length}
      <div class="notice-item">
        <strong>Paper runs need review</strong>
        {#if interrupted}<p>Recorded paper feed interrupted.</p>{/if}
        {#each issues as run (run.id)}
          <p><a class="text-action" href={`/deploy/runs/${run.id}#paper-activity`}>Review run #{run.id}</a>
            {#each affectedOrders(run) as order (order.id)}
              · <a class="text-action" href={`/deploy/runs/${run.id}#paper-order-${order.id}`}>Review order #{order.id}</a>
            {/each}
          </p>
        {/each}
      </div>
    {/if}
    <div class="card-actions"><a class="text-action" href="/deploy">Open paper account <span aria-hidden="true">›</span></a>
      {#if failed}<button class="text-action" type="button" onclick={load}>Retry</button>{/if}
    </div>
  </section>
</div>
<section class="card">
  <div class="card-head"><h2>Recent backtests</h2><a class="text-action" href="/backtests">All backtests</a></div>
  {#if backtestError}
    <p role="alert">Could not refresh recent backtests.</p>
    <button class="text-action" type="button" onclick={loadBacktests}>Retry</button>
  {/if}
  {#if backtests?.length}
    <div class="entries">
      {#each backtests as run (run.id)}
        {@const status = backtestStatuses[run.status]}
        {@const name = catalog?.strategies.find(item => item.id === run.inputs.strategy)?.label ?? run.inputs.strategy}
        <div class="entry">
          <div>
            <h3><a href={runUrl(run.id)}>{name}</a></h3>
            <p>Backtest #{run.id} · {run.inputs.stocks.map(stock => stock.symbol).join(', ')}</p>
          </div>
          <div>
            {#if run.result}<strong class="amount">{inr(run.result.strategy.pnlPaise)}</strong>{/if}
            <span class={`pill ${status.color}`}>{status.label}</span>
          </div>
        </div>
      {/each}
    </div>
  {:else if !backtestError}
    <p class="status-empty" role="status">{backtests ? 'No backtests yet.' : 'Loading recent backtests…'}</p>
  {/if}
</section>
