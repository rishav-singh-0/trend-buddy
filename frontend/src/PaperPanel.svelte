<script lang="ts">
  import { onMount, tick, untrack } from 'svelte'
  import { isActive, needsFeedReview, type FeedStatus, type PlaybackStatus, type RunStatus } from './paper-runs'

  type CloseAction = 'softClose' | 'squareOff'
  type RunAction = CloseAction | 'pause' | 'reconcile' | 'resume' | 'setAllocation'
  interface CloseSnapshot {
    expectedPositionShares: number
    expectedBlockedPaise: number
    expectedEventCount: number
  }
  type Strategy = 'recorded-infosys-entry-v1' | 'recorded-infosys-entry-v2'

  interface Account {
    initialCashPaise: number
    cashPaise: number
    blockedPaise: number
    availablePaise: number
  }

  interface Fill {
    shares: number
    pricePaise: number
    availableSharesBefore?: number
    quoteTime: string
    bidPaise: number
    askPaise: number
    bidShares: number
    askShares: number
  }

  interface Order {
    id: number
    side: string
    status: string
    requestedShares: number
    filledShares: number
    canceledShares: number
    reservedPaise: number
    fills: Fill[]
  }

  interface Run {
    id: number
    strategy: Strategy
    strategyActive: boolean
    status: RunStatus
    feedStatus: FeedStatus
    allocationPaise: number
    requestedShares: number
    positionShares: number
    blockedPaise: number
    availablePaise: number
    netCashMovementPaise: number
    realizedPnlPaise: number
    unrealizedPnlPaise: number
    valuationTime: string | null
    valuationPricePaise: number | null
    feedRevision: string
    instrument: string
    softCloseSnapshot?: {
      recordedAt: string
      valuationPricePaise: number | null
      positionShares: number
      realizedPnlPaise: number
      unrealizedPnlPaise: number
    } | null
    orders: Order[]
    events: { kind: string; message: string; quoteTime: string | null }[]
  }

  interface Playback {
    revision: string
    cursor: number
    frameCount: number
    latestQuoteTime: string | null
    status: PlaybackStatus
  }

  interface Overview { account: Account; playback: Playback; runs: Run[] }
  interface RunResult { account: Account; playback: Playback; run: Run }

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  let overview = $state.raw<Overview>()
  let historicalRun = $state.raw<Run>()
  let location = $state(window.location.pathname.replace(/\/$/, ''))
  let pauseDialog = $state<HTMLDialogElement>()
  let selectedId = $derived(Number(/^\/paper\/runs\/(\d+)(?:\/close)?$/.exec(location)?.[1]))
  let startPage = $derived(location === '/paper/start')
  let closePage = $derived(location.endsWith('/close'))
  let accountPage = $derived(location === '/paper')
  let heading = $state<HTMLHeadingElement>()
  let busy = $state('')
  let refreshing = $state(false)
  let mutationVersion = 0
  let refreshError = $state('')
  let actionError = $state('')
  let feedback = $state('')
  const requestedStrategy = new URLSearchParams(window.location.search).get('strategy')
  let strategy = $state<Strategy>(requestedStrategy === 'recorded-infosys-entry-v2' ? requestedStrategy : 'recorded-infosys-entry-v1')
  let allocation = $state<number | undefined>(50_000)
  let shares = $state<number | undefined>()
  let changedAllocation = $state<number | undefined>()
  let closeReview = $state<{ id: number; action: CloseAction; snapshot: CloseSnapshot; status: RunStatus }>()
  const lifecycle = new AbortController()
  const endpoint = '/api/paper-runs'
  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const marketTime = new Intl.DateTimeFormat('en-IN', {
    timeZone: 'Asia/Kolkata', dateStyle: 'medium', timeStyle: 'medium',
  })
  const strategies: Record<Strategy, string> = {
    'recorded-infosys-entry-v1': 'Infosys recorded entry v1',
    'recorded-infosys-entry-v2': 'Infosys recorded entry v2',
  }
  const entryThresholds: Record<Strategy, number> = {
    'recorded-infosys-entry-v1': 150_000,
    'recorded-infosys-entry-v2': 150_050,
  }
  const runLabels: Record<RunStatus, string> = {
    running: 'Running', paused: 'Paused', closing: 'Closing', softClosed: 'Soft-closed', squaredOff: 'Closed · Flat',
  }
  const feedLabels: Record<FeedStatus, string> = {
    available: 'Available', interrupted: 'Interrupted', awaitingReview: 'Reconciled · Awaiting resume', exhausted: 'Recording ended',
  }
  const playbackLabels: Record<PlaybackStatus, string> = {
    ready: 'Paper feed unavailable', available: 'Feed healthy', interrupted: 'Feed stale', exhausted: 'Recording ended',
  }
  const actionLabels: Record<RunAction, string> = {
    pause: 'Pause run', reconcile: 'Reconcile feed gap', resume: 'Resume run', softClose: 'Soft close',
    squareOff: 'Square off', setAllocation: 'Update allocation',
  }
  const actionFeedback: Record<RunAction, string> = {
    pause: 'Run paused.', reconcile: 'Feed gap reconciled. Review the activity before resuming.',
    resume: 'Run resumed.', softClose: 'Soft close requested.', squareOff: 'Square-off requested.',
    setAllocation: 'Allocation updated.',
  }
  let canStartRun = $derived(overview?.playback.status === 'available')
  let playbackInUse = $derived(overview?.runs.some((run) => run.strategyActive || run.status === 'closing') ?? false)
  let selected = $derived(overview?.runs.find((run) => run.id === selectedId)
    ?? (historicalRun?.id === selectedId ? historicalRun : undefined))
  let activeStrategy = $derived(overview?.runs.find((run) => run.strategy === strategy && run.strategyActive))
  let recoveryRun = $derived(overview?.runs.find(needsFeedReview))
  let latestValuation = $derived(overview?.runs.reduce<string | null>((latest, run) => {
    if (!run.valuationTime) return latest
    return !latest || Date.parse(run.valuationTime) > Date.parse(latest) ? run.valuationTime : latest
  }, null))
  let running = $derived(overview?.runs.some((run) => run.status === 'running') ?? false)
  let feedLabel = $derived(recoveryRun?.feedStatus === 'awaitingReview'
    ? feedLabels.awaitingReview : overview ? playbackLabels[overview.playback.status] : '')
  let activeRuns = $derived(runs.filter(isActive))
  let retainedRuns = $derived(runs.filter((run) => run.status === 'softClosed' && run.positionShares > 0))
  let completedRuns = $derived(runs.filter((run) => !isActive(run) && !retainedRuns.includes(run)))
  let selectedRunId = $derived(selected?.id)

  $effect(() => {
    const id = selectedRunId
    if (id === undefined) return
    const run = untrack(() => selected)
    changedAllocation = run ? run.allocationPaise / 100 : undefined
  })

  $effect(() => {
    const run = selected
    if (!closePage || !run || closeReview?.id === run.id) return
    prepareClose(run, run.status === 'closing' || run.status === 'squaredOff' ? 'squareOff' : 'softClose')
  })
  let runs = $derived([...(overview?.runs ?? [])].sort((first, second) =>
    Number(needsAttention(second)) - Number(needsAttention(first)) || second.id - first.id))

  function cash(paise: number) {
    return money.format(paise / 100)
  }

  function time(value: string | null | undefined) {
    if (value == null) return 'No quote yet'
    return `${marketTime.format(new Date(value))} IST`
  }

  function pendingOrders(run: Run) {
    return run.orders.filter((order) => order.status === 'pending')
  }

  function closeSnapshot(run: Run): CloseSnapshot {
    return {
      expectedPositionShares: run.positionShares,
      expectedBlockedPaise: run.blockedPaise,
      expectedEventCount: run.events.length,
    }
  }

  function closeChanged(run: Run, snapshot: CloseSnapshot) {
    return snapshot.expectedPositionShares !== run.positionShares ||
      snapshot.expectedBlockedPaise !== run.blockedPaise || snapshot.expectedEventCount !== run.events.length
  }

  function prepareClose(run: Run, action: CloseAction) {
    closeReview = { id: run.id, action, status: run.status, snapshot: closeSnapshot(run) }
  }

  function canClose(run: Run, action: CloseAction) {
    if (action === 'softClose') return isActive(run)
    return run.status === 'running' || run.status === 'paused' || (run.status === 'softClosed' && run.positionShares > 0)
  }

  function needsAttention(run: Run) {
    return run.status === 'closing' || needsFeedReview(run)
  }

  function readable(value: string) {
    const label = value.replace(/([a-z])([A-Z])/g, '$1 $2').replaceAll('_', ' ').toLowerCase()
    return label.charAt(0).toUpperCase() + label.slice(1)
  }

  class RunNotFound extends Error {}

  async function request<T>(path = '', method = 'GET', payload?: object): Promise<T> {
    const response = await fetch(`${endpoint}${path}`, {
      method,
      cache: 'no-store',
      signal: lifecycle.signal,
      ...(payload ? { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) } : {}),
    })
    if (response.status === 401) {
      lifecycle.abort()
      onSignedOut()
      throw new Error('Session expired.')
    }
    if (response.status === 404 && method === 'GET' && path) throw new RunNotFound()
    if (!response.ok) {
      const detail = await response.json().catch(() => undefined)
      throw new Error(detail?.message ?? detail?.error ?? 'The paper account request failed. Try again.')
    }
    return response.json()
  }

  async function refresh() {
    if (refreshing || busy || lifecycle.signal.aborted) return
    refreshing = true
    const version = mutationVersion
    const pathAtStart = location
    const id = selectedId
    try {
      const result = await request<Overview>()
      if (version !== mutationVersion || lifecycle.signal.aborted) return
      overview = result
      if (id && id === selectedId && !result.runs.some((run) => run.id === id)) {
        const detail = await request<RunResult>(`/${id}`).catch((error) => {
          if (!(error instanceof RunNotFound)) throw error
          return undefined
        })
        if (version !== mutationVersion || lifecycle.signal.aborted) return
        if (id === selectedId) historicalRun = detail?.run
      }
      refreshError = ''
    } catch (error) {
      if (version === mutationVersion && !lifecycle.signal.aborted) refreshError = (error as Error).message
    } finally {
      refreshing = false
      if ((version !== mutationVersion || pathAtStart !== location) && !busy) void refresh()
    }
  }

  function updateRun({ account, playback, run }: RunResult) {
    const others = overview?.runs.filter((previous) => previous.id !== run.id) ?? []
    overview = { account, playback, runs: [run, ...others] }
  }

  function runPath(run: Run) {
    return `/paper/runs/${run.id}`
  }

  async function navigate(path: string, push = true) {
    const pathname = path.replace(/\/$/, '')
    if (pathname === location) return
    if (push) window.history.pushState(null, '', pathname)
    location = pathname
    closeReview = undefined
    actionError = ''
    feedback = ''
    if (selectedId) void refresh()
    await tick()
    heading?.focus()
  }

  function follow(event: MouseEvent) {
    if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const anchor = event.currentTarget as HTMLAnchorElement
    event.preventDefault()
    void navigate(anchor.pathname)
  }

  function runStatus(run: Run) {
    if (isActive(run) && run.feedStatus === 'awaitingReview') return 'Reconciled · Awaiting resume'
    if (isActive(run) && run.feedStatus === 'interrupted') return 'Paused during feed gap'
    return runLabels[run.status]
  }

  function positionValue(run: Run) {
    return run.valuationPricePaise === null ? 'Unavailable' : cash(run.positionShares * run.valuationPricePaise)
  }

  function remainingShares(order: Order) {
    return order.requestedShares - order.filledShares - order.canceledShares
  }

  async function start(event: SubmitEvent) {
    event.preventDefault()
    const initialAllocation = allocation
    if (activeStrategy || initialAllocation === undefined || !canStartRun) return
    await perform('Start run', async () => {
      const result = await request<RunResult>('', 'POST', {
        strategy, allocationPaise: Math.round(initialAllocation * 100), ...(shares === undefined ? {} : { shares }),
      })
      updateRun(result)
      if (startPage) {
        await navigate(runPath(result.run))
        feedback = 'Paper run joined the shared recording.'
      }
    })
  }

  async function perform(label: string, action: () => Promise<void>) {
    if (busy || lifecycle.signal.aborted) return
    mutationVersion += 1
    busy = label
    actionError = ''
    feedback = ''
    try {
      await action()
    } catch (error) {
      if (!lifecycle.signal.aborted) actionError = (error as Error).message
    } finally {
      busy = ''
      void refresh()
    }
  }

  async function runAction(run: Run, action: RunAction, allocationPaise?: number, expectedClose?: CloseSnapshot) {
    await perform(actionLabels[action], async () => {
      updateRun(await request<RunResult>(`/${run.id}/actions`, 'POST', { action, allocationPaise, ...expectedClose }))
      if (!closePage || (action !== 'softClose' && action !== 'squareOff')) feedback = actionFeedback[action]
    })
  }

  async function startPlayback() {
    if (!overview || playbackInUse) return
    const firstStart = overview.playback.status === 'ready'
    await perform(firstStart ? 'Start playback' : 'Restart playback', async () => {
      overview = await request<Overview>('/playback', 'POST')
      feedback = firstStart ? 'Shared recording started.' : 'Shared recording restarted.'
    })
  }

  async function pauseAll() {
    await perform('Pause all', async () => {
      overview = await request<Overview>('/pause-all', 'POST')
      feedback = overview.runs.some((run) => run.status === 'running')
        ? 'Some runs still report Running. Review their latest confirmed status.'
        : 'Running paper runs paused.'
    })
  }

  onMount(() => {
    void refresh().then(async () => {
      await tick()
      const target = document.getElementById(window.location.hash.slice(1))
      target?.scrollIntoView()
    })
    const restoreLocation = () => { void navigate(window.location.pathname, false) }
    window.addEventListener('popstate', restoreLocation)
    const interval = window.setInterval(() => {
      if (overview?.playback.status === 'available' ||
        overview?.runs.some((run) => run.status === 'closing' && run.feedStatus === 'available') ||
        (closePage && selected && selected.status !== 'squaredOff')) void refresh()
    }, 1_000)
    return () => {
      window.clearInterval(interval)
      window.removeEventListener('popstate', restoreLocation)
      lifecycle.abort()
    }
  })
</script>

{#snippet runRow(run: Run)}
  {@const orders = pendingOrders(run)}
  <li class="row">
    <div>
      <h3>{strategies[run.strategy] ?? run.strategy} <span class="muted">#{run.id}</span></h3>
      <p class="muted">{run.instrument} · {cash(run.allocationPaise)} allocated · {orders.length} open orders · {cash(run.blockedPaise)} reserved</p>
      {#if run.positionShares}<p class="muted">{run.positionShares} shares {run.status === 'softClosed' ? 'retained' : 'held'}</p>{/if}
      <a href={runPath(run)} onclick={follow} aria-label={`Open paper run ${run.id}`}>Open run</a>
    </div>
    <span class="status" class:warning={needsAttention(run)} class:positive={run.status === 'running'}>{runStatus(run)}</span>
  </li>
{/snippet}

{#snippet metric(label: string, value: string | number)}
  <div><dt>{label}</dt><dd>{value}</dd></div>
{/snippet}

{#snippet issues(run: Run)}
  {#if run.feedStatus === 'interrupted' && isActive(run)}
    <p class="warning">The recording has a feed gap. Reconcile the run before resuming.</p>
  {:else if run.feedStatus === 'awaitingReview' && isActive(run)}
    <p class="warning">Review the <a href="#paper-activity">reconciliation activity</a> before resuming.</p>
  {/if}
  {#if needsFeedReview(run)}
    {#each pendingOrders(run) as order (order.id)}
      <p class="muted"><a href={`#paper-order-${order.id}`}>Review affected {order.side.toLowerCase()} order #{order.id}</a> · {cash(order.reservedPaise)} reserved</p>
    {/each}
  {/if}
{/snippet}

{#if accountPage}
  <header class="page-heading">
    <div><h1 tabindex="-1" bind:this={heading}>Paper account</h1><p class="muted">Simulated account · NSE cash equities</p></div>
  </header>
{:else if startPage}
  <header class="page-heading"><h1 tabindex="-1" bind:this={heading}>Paper start review</h1></header>
{:else if selected && closePage}
  <header class="page-heading">
    <div><h1 tabindex="-1" bind:this={heading}>Close paper run</h1><p class="muted">{strategies[selected.strategy] ?? selected.strategy} · {selected.instrument} · Run #{selected.id}</p></div>
  </header>
{:else if selected}
  {@const run = selected}
  <header class="page-heading">
    <div>
      <a href="/paper" onclick={follow}>Paper account</a>
      <h1 tabindex="-1" bind:this={heading}>{strategies[run.strategy] ?? run.strategy}</h1>
      <p class="muted">Paper run #{run.id} · {run.instrument}</p>
    </div>
    <div class="actions">
      {#if run.status === 'running'}
        <button type="button" disabled={!!busy} onclick={() => runAction(run, 'pause')}>Pause run</button>
      {:else if isActive(run) && run.feedStatus === 'interrupted'}
        <button type="button" disabled={!!busy} onclick={() => runAction(run, 'reconcile')}>Reconcile feed gap</button>
      {:else if isActive(run) && (run.feedStatus === 'awaitingReview' || run.status === 'paused' && run.feedStatus === 'available')}
        <button type="button" disabled={!!busy} onclick={() => runAction(run, 'resume')}>{run.status === 'closing' ? 'Resume square-off' : 'Resume run'}</button>
      {/if}
      {#if run.status === 'running' || run.status === 'paused'}<a href="#run-allocation">Change allocation</a>{/if}
      {#if canClose(run, 'softClose') || canClose(run, 'squareOff') || run.status === 'squaredOff' || run.status === 'softClosed'}
        <a href={`${runPath(run)}/close`} onclick={follow}>{run.status === 'closing' ? 'Review close progress' : !isActive(run) ? 'View close result' : 'Review close'}</a>
      {/if}
    </div>
  </header>
{/if}

{#if refreshError || actionError || busy || feedback}
  <div class="paper-feedback">
    {#if refreshError}
      <p class="warning" role="alert">{refreshError}{overview ? ' Showing the last loaded account.' : ''}</p>
      <button class="secondary" type="button" disabled={refreshing || !!busy} onclick={refresh}>Retry</button>
    {/if}
    {#if actionError}<p class="warning" role="alert">{actionError}</p>{/if}
    {#if busy || feedback}<p role="status">{busy ? `${busy}…` : feedback}</p>{/if}
  </div>
{/if}

{#if !overview}
  {#if !refreshError}<p role="status" class="muted">Loading paper account…</p>{/if}
{:else if startPage}
  <form class="panel start-review" onsubmit={start}>
    <div class="start-grid">
      <div class="start-identity"><strong>{strategies[strategy]}</strong><span class="muted">Stock pool · INFY · NSE</span></div>
      <div class="start-feed" class:blocked={!canStartRun}>
        <strong class:positive={canStartRun} class:warning={!canStartRun}>{feedLabel}</strong>
        <span class="muted">Last usable tick · {time(overview.playback.latestQuoteTime)}</span>
      </div>
      <section class="start-group">
        <h2>Strategy settings</h2>
        <div class="fields">
          <label>Strategy version<select bind:value={strategy}>
            {#each Object.entries(strategies) as [value, label]}<option {value}>{label}</option>{/each}
          </select></label>
          <label>Shares (default 20)<input type="number" min="1" max="100" step="1" bind:value={shares}></label>
        </div>
        <dl class="value-list">{@render metric('Entry offer at or below', cash(entryThresholds[strategy]))}</dl>
      </section>
      <section class="start-group start-allocation">
        <h2>Allocation</h2>
        <div class="fields">
          <label>Proposed allocation (INR)<input type="number" min="0" max={overview.account.initialCashPaise / 100} step="0.01" bind:value={allocation} required></label>
        </div>
        <dl class="value-list">{@render metric('Available paper cash', cash(overview.account.availablePaise))}</dl>
      </section>
      <section class="start-group fill-rules">
        <h2>Fill rules</h2>
        <dl class="value-list">
          {@render metric('Order fills', 'Runs share displayed bid and offer quantities from the next unprocessed recorded frame. Unmatched shares are canceled.')}
          {@render metric('Open buy orders', 'Reserve cash until fill or confirmed cancellation. P&L excludes fees.')}
        </dl>
      </section>
    </div>
    <footer class="review-actions">
      {#if activeStrategy}
        <p class="warning">This strategy already has an active run.</p>
      {:else if !canStartRun}
        <p class="warning">
          {#if overview.playback.status === 'exhausted'}The recording ended. {playbackInUse ? 'Close active runs, then restart playback.' : 'Restart playback before starting a run.'}
          {:else if overview.playback.status === 'interrupted'}Reconcile and resume an affected run before starting another run.
          {:else}Start the shared recording before starting a run.{/if}
        </p>
      {:else}
        <p class="muted">Paper orders use simulated money. The run keeps these starting parameters.</p>
      {/if}
      <div class="actions">
        <a href="/paper" onclick={follow}>Back to Paper</a>
        {#if activeStrategy}
          <a class="button" href={runPath(activeStrategy)} onclick={follow}>Open existing run</a>
        {:else}
          <button type="submit" disabled={!!busy || !canStartRun}>Start paper run</button>
        {/if}
      </div>
    </footer>
  </form>
{:else if selected}
  {@const run = selected}
  {@const pending = pendingOrders(run)}
  {@const fills = run.orders.flatMap((order) => order.fills.map((fill) => ({ order, fill })))}
  {#if closePage}
    {#if closeReview}
      {@const review = closeReview}
      {@const completed = run.status === 'softClosed' || run.status === 'squaredOff'}
      {@const closing = run.status === 'closing'}
      {@const alternate = (run.status === 'softClosed' && review.status === 'softClosed' && review.action === 'squareOff') ||
        (closing && review.status === 'closing' && review.action === 'softClose' && run.feedStatus === 'exhausted')}
      {@const reviewing = ((!completed && !closing) || alternate) && canClose(run, review.action)}
      {@const changed = reviewing && closeChanged(run, review.snapshot)}
      {@const sold = run.orders.filter((order) => order.side === 'sell').reduce((total, order) => total + order.filledShares, 0)}
      <div class="panel close-review">
        <div class="close-grid">
          <section class="close-group close-type">
            <h2>Close type</h2>
            {#if closing || completed}
              <strong>{run.status === 'softClosed' ? 'Soft close' : 'Square off'}</strong>
              {#if alternate}<p class="muted">Reviewing {review.action === 'squareOff' ? 'square-off of retained shares' : 'soft close of the remaining shares'}.</p>{/if}
            {:else}
              <fieldset class="close-modes">
                <legend class="muted">Choose what happens to the shares</legend>
                {#each ['softClose', 'squareOff'] as choice}
                  {@const action = choice as CloseAction}
                  <label><input type="radio" name="close-type" value={action} checked={review.action === action} disabled={!!busy || !canClose(run, action)} onchange={() => closeReview = { ...review, action }}>
                    <span><strong>{actionLabels[action]}</strong><small>{action === 'softClose' ? 'Cancel open orders and keep the shares.' : 'Cancel open orders, then sell the shares.'}</small></span>
                  </label>
                {/each}
              </fieldset>
            {/if}
          </section>
          <section class="close-group">
            <h2>Open orders and cash</h2>
            <dl class="value-list">
              {@render metric('Open buy orders', pending.filter((order) => order.side.toLowerCase() === 'buy').length)}
              {@render metric('Reserved cash', cash(run.blockedPaise))}
              {@render metric('Cancellation', pending.length ? closing ? 'Pending' : 'Required' : (completed || closing) && run.orders.some((order) => order.canceledShares > 0) ? 'Confirmed' : 'No cancellation pending')}
            </dl>
            {#if pending.length}
              <ul class="pending-list">
                {#each pending as order (order.id)}
                  <li><a href={`${runPath(run)}#paper-order-${order.id}`}>{readable(order.side)} order #{order.id}</a> · {remainingShares(order)} shares remaining</li>
                {/each}
              </ul>
            {/if}
          </section>
          <section class="close-group">
            <h2>Shares and progress</h2>
            <dl class="value-list">
              {@render metric('Current position', `${run.positionShares} shares · ${run.instrument}`)}
              {@render metric(run.status === 'softClosed' ? 'Shares retained'
                : reviewing && review.action === 'softClose' ? 'Shares to retain' : 'Shares still to sell', run.positionShares)}
              {#if completed || closing}{@render metric('Shares sold', sold)}{/if}
            </dl>
          </section>
          <div class="close-notice">
            {#if completed || closing}
              <p role="status" class:positive={completed} class:warning={closing}>
                {#if run.status === 'softClosed'}Soft close complete. {run.positionShares} shares retained.
                {:else if run.status === 'squaredOff'}Square-off complete. The run is flat.
                {:else if closing && pending.length}Waiting for order cancellation. Cash stays reserved until cancellation is confirmed.
                {:else if closing && run.feedStatus === 'exhausted'}The recording ended before all shares sold. A soft close retains them.
                {:else if closing && needsFeedReview(run)}Square-off is paused. Review the affected run before resuming.
                {:else if closing}Square-off in progress. Remaining shares depend on available recorded bids.{/if}
              </p>
            {/if}
            {#if reviewing}
              <p role="status" class:warning={changed}>
                {#if changed}Run activity changed. Review the updated orders, cash, and shares before confirming.
                {:else}Review the affected orders and shares. Cash stays reserved until cancellation is confirmed.
                  {review.action === 'squareOff' ? 'Shares may remain if recorded bids lack liquidity.' : ''}{/if}
              </p>
            {/if}
          </div>
        </div>
        <footer class="review-actions">
          <a href={runPath(run)} onclick={follow}>{completed ? 'Open run' : 'Back to run'}</a>
          {#if reviewing}
            {#if changed}
              <button type="button" disabled={!!busy} onclick={() => prepareClose(run, review.action)}>Review updated figures</button>
            {:else}
              <button type="button" disabled={!!busy} onclick={() => runAction(run, review.action, undefined, review.snapshot)}>{review.action === 'softClose' ? 'Confirm soft close' : 'Confirm square-off'}</button>
            {/if}
          {:else if closing && run.feedStatus === 'exhausted'}
            <button type="button" disabled={!!busy} onclick={() => prepareClose(run, 'softClose')}>Review soft close</button>
          {:else if run.status === 'softClosed' && run.positionShares > 0}
            <button type="button" disabled={!!busy} onclick={() => prepareClose(run, 'squareOff')}>Review square-off of retained shares</button>
          {/if}
        </footer>
      </div>
    {/if}
  {:else}
    <div class="run-layout">
      <section class="panel run-status body" aria-label="Run status">
        <div class="actions"><strong class:warning={needsAttention(run)} class:positive={run.status === 'running'}>{runStatus(run)}</strong><span class="muted">Recorded feed · {feedLabels[run.feedStatus]}</span></div>
        <p class="muted">Last usable tick · {time(overview.playback.latestQuoteTime)}</p>
        {@render issues(run)}
        {#if run.status === 'paused' && run.feedStatus === 'available'}
          <p class="muted">The strategy is paused. Eligible open orders can still fill.</p>
        {:else if run.status === 'closing'}
          <p class="warning">{run.feedStatus === 'exhausted'
            ? `The recording ended with ${run.positionShares} shares unsold. Use soft close to retain them.`
            : `Close in progress. ${run.positionShares} shares remain and ${cash(run.blockedPaise)} is reserved.`}</p>
        {:else if run.status === 'softClosed'}
          <p class="muted">The run stopped with {run.positionShares} shares retained.</p>
        {:else if run.status === 'squaredOff'}
          <p class="muted">No shares or open reservations remain.</p>
        {/if}
      </section>
      <dl class="panel balances run-balances">
        {@render metric('Unrealized P&L before fees', cash(run.unrealizedPnlPaise))}
        {@render metric('Realized P&L before fees', cash(run.realizedPnlPaise))}
        {@render metric('Open buy reservation', cash(run.blockedPaise))}
        {@render metric('Valuation as of', time(run.valuationTime))}
      </dl>
      <div class="run-columns">
        <div>
          <section class="panel">
            <header class="panel-heading"><h2>Orders</h2></header>
            {#if run.orders.length}
              <ul class="rows">
                {#each run.orders as order (order.id)}
                  <li class="row" id={`paper-order-${order.id}`}>
                    <div><h3>{readable(order.side)} order #{order.id}</h3><p class="muted">{order.requestedShares} requested · {order.filledShares} filled · {order.canceledShares} canceled · {cash(order.reservedPaise)} reserved</p></div>
                    <span class="status" class:warning={order.status === 'pending' && needsAttention(run)}>{order.status === 'pending' ? 'Open' : readable(order.status)}</span>
                  </li>
                {/each}
              </ul>
            {:else}<p class="body muted">No orders recorded yet.</p>{/if}
          </section>
          <section class="panel">
            <header class="panel-heading"><h2>Fills</h2></header>
            {#if fills.length}
              <ul class="rows">
                {#each fills as { order, fill }}
                  <li class="row">
                    <div>
                      <h3>{readable(order.side)} {fill.shares} {run.instrument} at {cash(fill.pricePaise)}</h3>
                      <p class="muted">{time(fill.quoteTime)} · <a href={`#paper-order-${order.id}`}>Order #{order.id}</a></p>
                      <p class="muted">Recorded bid {cash(fill.bidPaise)} × {fill.bidShares} · Offer {cash(fill.askPaise)} × {fill.askShares}</p>
                      {#if fill.availableSharesBefore !== undefined}<p class="muted">{fill.availableSharesBefore} shares remained on the execution side before this order.</p>{/if}
                    </div>
                    <span class="status positive">Filled</span>
                  </li>
                {/each}
              </ul>
            {:else}<p class="body muted">No fills yet.</p>{/if}
          </section>
        </div>
        <div>
          <section class="panel">
            <header class="panel-heading"><h2>Positions</h2></header>
            {#if run.positionShares}
              <div class="body"><h3>{run.instrument} · {run.positionShares} shares</h3><p class="muted">Marked value {positionValue(run)} · Last recorded bid {run.valuationPricePaise === null ? 'Unavailable' : cash(run.valuationPricePaise)}</p></div>
            {:else}<p class="body muted">No shares held.</p>{/if}
            {#if run.softCloseSnapshot}
              {@const frozen = run.softCloseSnapshot}
              <dl class="body value-list soft-snapshot">
                {@render metric('Soft close', time(frozen.recordedAt))}
                {@render metric('Shares retained at close', frozen.positionShares)}
                {@render metric('Value at soft close', frozen.valuationPricePaise === null ? 'Unavailable' : cash(frozen.positionShares * frozen.valuationPricePaise))}
                {@render metric('P&L after soft close, before fees', frozen.valuationPricePaise === null ? 'Unavailable' : cash(run.realizedPnlPaise + run.unrealizedPnlPaise - frozen.realizedPnlPaise - frozen.unrealizedPnlPaise))}
              </dl>
            {/if}
          </section>
          <section class="panel">
            <header class="panel-heading"><h2>Effective settings</h2></header>
            <dl class="body value-list">
              {@render metric('Strategy version', strategies[run.strategy] ?? run.strategy)}
              {@render metric('Entry', `Up to ${run.requestedShares} shares at ${cash(entryThresholds[run.strategy])} or lower on an entry frame`)}
              {@render metric('Allocation', cash(run.allocationPaise))}
              {@render metric('Strategy buying power', cash(run.availablePaise))}
              {@render metric('Net cash movement', cash(run.netCashMovementPaise))}
              {@render metric('Stock pool', run.instrument)}
              {@render metric('Recording revision', run.feedRevision)}
            </dl>
            {#if run.status === 'running' || run.status === 'paused'}
              <form class="body fields" id="run-allocation" onsubmit={(event) => {
                event.preventDefault()
                if (changedAllocation !== undefined) void runAction(run, 'setAllocation', Math.round(changedAllocation * 100))
              }}>
                <label>Strategy allocation (INR)<input type="number" min="0" max={overview.account.initialCashPaise / 100} step="0.01" required bind:value={changedAllocation}></label>
                <button class="secondary" type="submit" disabled={!!busy || changedAllocation === run.allocationPaise / 100}>Update allocation</button>
              </form>
            {/if}
          </section>
        </div>
      </div>
      <section class="panel" id="paper-activity">
        <header class="panel-heading"><h2>Recorded activity</h2></header>
        {#if run.events.length}
          <ol class="rows activity">
            {#each [...run.events].reverse() as event}
              <li class="body"><span class="muted">{event.quoteTime == null ? readable(event.kind) : time(event.quoteTime)}</span> <span>{event.message}</span></li>
            {/each}
          </ol>
        {:else}<p class="body muted">No recorded activity yet.</p>{/if}
      </section>
    </div>
  {/if}
{:else if !accountPage && selectedId && refreshing}
  <p role="status" class="muted">Loading paper run…</p>
{:else if !accountPage}
  <header class="page-heading"><h1 tabindex="-1" bind:this={heading}>Paper page unavailable</h1></header>
  <p>{selectedId ? `Run #${selectedId} could not be found.` : 'This page could not be found.'} <a href="/paper" onclick={follow}>Back to Paper</a></p>
{:else}
  <div class="paper-layout">
    <section class="panel full">
      <header class="panel-heading"><h2>Market feed</h2><strong class="status" class:positive={canStartRun} class:warning={!canStartRun}>{feedLabel}</strong></header>
      <div class="row">
        <div>
          {#if recoveryRun}
            <p class="warning">{recoveryRun.feedStatus === 'interrupted' ? 'A run has a feed gap to reconcile.' : 'A reconciled run is awaiting resume.'} <a href={runPath(recoveryRun)} onclick={follow}>Open run #{recoveryRun.id}</a></p>
          {:else if overview.playback.status === 'ready'}
            <p>Start the shared recording before starting a paper run.</p>
          {:else if overview.playback.status === 'exhausted'}
            <p>{overview.playback.cursor < overview.playback.frameCount ? 'Entry playback ended. Square-off quotes remain available.' : 'The shared recording ended.'} {playbackInUse ? 'Close active runs before restarting playback.' : ''}</p>
          {/if}
          <p class="muted">Last usable tick · {time(overview.playback.latestQuoteTime)} · {overview.playback.cursor} of {overview.playback.frameCount} recorded frames processed</p>
        </div>
        <div class="actions">
          {#if !playbackInUse}
            <button type="button" class="secondary" disabled={!!busy} onclick={startPlayback}>{overview.playback.status === 'ready' ? 'Start playback' : 'Restart playback'}</button>
          {/if}
          <button class="secondary" type="button" disabled={!!busy || refreshing} onclick={refresh}>Refresh account</button>
          <a class="button" href="/paper/start" onclick={follow}>Review paper start</a>
        </div>
      </div>
    </section>
    <section class="panel full">
      <header class="panel-heading"><h2>Shared paper account</h2><span class="muted">Latest run valuation · {time(latestValuation)}</span></header>
      <dl class="body balances account-balances">
        {@render metric('Settled cash', cash(overview.account.cashPaise))}
        {@render metric('Reserved for open buys', cash(overview.account.blockedPaise))}
        {@render metric('Available to trade', cash(overview.account.availablePaise))}
      </dl>
    </section>
    <section class="panel" id="active-runs">
      <header class="panel-heading">
        <h2>Active runs</h2>
        {#if running}<button class="secondary" type="button" disabled={!!busy} onclick={() => {
          if (!pauseDialog) return
          pauseDialog.returnValue = 'cancel'
          pauseDialog.showModal()
        }}>Pause all</button>{/if}
      </header>
      {#if activeRuns.length}
        <ul class="rows">{#each activeRuns as run (run.id)}{@render runRow(run)}{/each}</ul>
      {:else}<p class="body muted">No active paper runs.</p>{/if}
    </section>
    <section class="panel">
      <header class="panel-heading"><h2>Retained positions</h2></header>
      {#if retainedRuns.length}
        <ul class="rows">{#each retainedRuns as run (run.id)}{@render runRow(run)}{/each}</ul>
      {:else}<p class="body muted">No retained positions.</p>{/if}
    </section>
    {#if completedRuns.length}
      <section class="panel full">
        <header class="panel-heading"><h2>Completed runs</h2></header>
        <ul class="rows">{#each completedRuns as run (run.id)}{@render runRow(run)}{/each}</ul>
      </section>
    {/if}
  </div>
  <dialog class="panel pause-review" bind:this={pauseDialog} aria-labelledby="pause-title" onclose={() => {
    if (pauseDialog?.returnValue === 'pause') void pauseAll()
  }}>
    <form method="dialog" class="body">
      <h2 id="pause-title">Pause all paper runs?</h2>
      <p>Pausing stops new strategy orders. Existing orders can still fill and retain their cash reservations.</p>
      <div class="actions"><button class="secondary" value="cancel">Cancel</button><button value="pause">Pause all</button></div>
    </form>
  </dialog>
{/if}

<style>
  .page-heading, .actions, .paper-feedback, .row, .review-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
  }

  .page-heading, .row, .review-actions { justify-content: space-between; }
  .page-heading { gap: 12px; }
  .page-heading h1 { margin-block: 2px; }
  .page-heading a, .row a { font-weight: 600; }
  .positive { color: var(--positive, #286047); }
  .status { font-size: 13px; font-weight: 650; }

  .body, .row, .balances { padding: 9px 12px; }
  .panel-heading { padding: 7px 12px; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .rows > li + li, .soft-snapshot, #run-allocation { border-top: 1px solid var(--grid); }
  .row { align-items: start; overflow-wrap: anywhere; }
  .row > div:first-child { min-width: 0; }
  h3 { margin: 0; font-size: 14px; }
  dd { margin: 0; font-weight: 650; }
  [id^='paper-order-']:target { background: var(--active); }
  #paper-activity:target, #run-allocation:target { outline: 2px solid var(--accent); }

  .paper-layout, .run-layout, .run-columns, .run-columns > div {
    display: grid;
    gap: 8px;
    align-items: start;
    min-width: 0;
  }

  .paper-layout { grid-template-columns: minmax(0, 1.65fr) minmax(230px, 1fr); }
  .run-columns { grid-template-columns: minmax(0, 1.25fr) minmax(0, 1fr); }
  .full { grid-column: 1 / -1; }

  .balances { display: grid; gap: 8px 12px; }
  .balances dd { font-size: 16px; }
  .account-balances { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .account-balances dd { font-size: 18px; }
  .run-balances { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  .run-status > p { margin-block-start: 4px; }

  .start-review { width: min(100%, 940px); }
  .start-grid, .close-grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .start-identity, .start-feed, .fill-rules, .close-type, .close-notice { grid-column: 1 / -1; }
  .start-identity, .start-feed, .start-group, .close-group, .close-notice, .review-actions { padding: 8px 14px; }
  .start-identity, .start-feed { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 12px; }
  .start-identity strong { font-size: 18px; }
  .start-feed, .close-notice { background: var(--shelf); }
  .start-feed { border-block: 1px solid var(--grid); }
  .blocked { border-inline-start: 3px solid var(--warning); }
  .fill-rules, .review-actions, .close-notice { border-top: 1px solid var(--grid); }
  .close-type { border-bottom: 1px solid var(--grid); }
  .start-allocation, .close-group + .close-group + .close-group { border-inline-start: 1px solid var(--grid); }
  .start-group h2, .close-group h2 { margin-bottom: 4px; font-size: 15px; }
  .value-list, .fields { display: grid; gap: 4px; }
  .value-list div { display: grid; grid-template-columns: minmax(108px, .8fr) minmax(0, 1.2fr); gap: 8px; align-items: baseline; }
  .value-list dd { font-size: 14px; overflow-wrap: anywhere; }
  .fields { grid-template-columns: repeat(auto-fit, minmax(min(100%, 145px), 1fr)); align-items: end; gap: 8px; }
  .fields + .value-list { margin-top: 8px; }
  .fields label { display: grid; gap: 4px; font-size: 13px; color: var(--quiet); }
  .fields input, .fields select {
    min-width: 0;
    min-height: 42px;
    width: 100%;
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 6px;
    background: var(--panel);
    color: var(--ink);
    font: inherit;
  }

  .review-actions { align-items: center; }
  .close-review .review-actions { justify-content: flex-end; }
  .close-modes { display: flex; flex-wrap: wrap; gap: 4px 16px; margin: 0; padding: 0; border: 0; }
  .close-modes legend { padding: 0; }
  .close-modes label { display: flex; align-items: center; gap: 6px; min-height: 42px; cursor: pointer; }
  .close-modes small { display: block; }
  .pending-list { margin: 4px 0 0; padding-inline-start: 20px; }
  .activity li { display: flex; flex-wrap: wrap; align-items: baseline; gap: 2px 12px; }
  .pause-review { width: min(420px, calc(100% - 24px)); padding: 0; color: var(--ink); }
  .pause-review::backdrop { background: #16243a66; }
  .pause-review form { display: grid; gap: 12px; padding: 14px; }
  .pause-review .actions { justify-content: flex-end; }

  @media (max-width: 740px) {
    .paper-layout, .run-columns, .start-grid, .close-grid { grid-template-columns: minmax(0, 1fr); }
    .run-balances { grid-template-columns: repeat(2, minmax(0, 1fr)); }
    .start-allocation, .close-group + .close-group + .close-group { border-inline-start: 0; border-top: 1px solid var(--grid); }
  }

  @media (max-width: 420px) {
    .account-balances { grid-template-columns: minmax(0, 1fr); }
  }
</style>
