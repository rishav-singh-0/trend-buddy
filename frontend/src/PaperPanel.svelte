<script lang="ts">
  import { onMount, tick } from 'svelte'

  type RunStatus = 'running' | 'paused' | 'closing' | 'softClosed' | 'squaredOff'
  type FeedStatus = 'available' | 'interrupted' | 'awaitingReview' | 'exhausted'
  type PlaybackStatus = 'ready' | 'available' | 'interrupted' | 'exhausted'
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
  let selectedId = $state<number>()
  let detailHeading = $state<HTMLHeadingElement>()
  let closeHeading = $state<HTMLHeadingElement>()
  let busy = $state('')
  let refreshing = $state(false)
  let mutationVersion = 0
  let refreshError = $state('')
  let actionError = $state('')
  let feedback = $state('')
  let strategy = $state<Strategy>('recorded-infosys-entry-v1')
  let allocation = $state<number | undefined>(50_000)
  let shares = $state<number | undefined>()
  let changedAllocation = $state<number | undefined>()
  let closeReview = $state<{ id: number; action: CloseAction; snapshot: CloseSnapshot }>()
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
    running: 'Running', paused: 'Paused', closing: 'Closing', softClosed: 'Soft-closed', squaredOff: 'Squared off',
  }
  const feedLabels: Record<FeedStatus, string> = {
    available: 'Available', interrupted: 'Interrupted', awaitingReview: 'Awaiting review', exhausted: 'Recording ended',
  }
  const playbackLabels: Record<PlaybackStatus, string> = {
    ready: 'Ready to start', available: 'Available', interrupted: 'Interrupted', exhausted: 'Recording ended',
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
  let selected = $derived(overview?.runs.find((run) => run.id === selectedId))
  let activeStrategy = $derived(overview?.runs.find((run) => run.strategy === strategy && run.strategyActive))
  let recoveryRun = $derived(overview?.runs.find(needsFeedReview))
  let latestValuation = $derived(overview?.runs.reduce<string | null>((latest, run) => {
    if (!run.valuationTime) return latest
    return !latest || Date.parse(run.valuationTime) > Date.parse(latest) ? run.valuationTime : latest
  }, null))
  let running = $derived(overview?.runs.some((run) => run.status === 'running') ?? false)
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

  function isActive(run: Run) {
    return run.status === 'running' || run.status === 'paused' || run.status === 'closing'
  }

  function canClose(run: Run, action: CloseAction) {
    if (action === 'softClose') return isActive(run)
    return run.status === 'running' || run.status === 'paused' || (run.status === 'softClosed' && run.positionShares > 0)
  }

  function needsFeedReview(run: Run) {
    return isActive(run) && (run.feedStatus === 'interrupted' || run.feedStatus === 'awaitingReview')
  }

  function needsAttention(run: Run) {
    return run.status === 'closing' || needsFeedReview(run)
  }

  function readable(value: string) {
    const label = value.replace(/([a-z])([A-Z])/g, '$1 $2').replaceAll('_', ' ').toLowerCase()
    return label.charAt(0).toUpperCase() + label.slice(1)
  }

  async function request<T>(path = '', method = 'GET', payload?: object): Promise<T> {
    const response = await fetch(`${endpoint}${path}`, {
      method,
      signal: lifecycle.signal,
      ...(payload ? { headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(payload) } : {}),
    })
    if (response.status === 401) {
      lifecycle.abort()
      onSignedOut()
      throw new Error('Session expired.')
    }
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
    try {
      const result = await request<Overview>()
      if (version !== mutationVersion || lifecycle.signal.aborted) return
      overview = result
      refreshError = ''
    } catch (error) {
      if (version === mutationVersion && !lifecycle.signal.aborted) refreshError = (error as Error).message
    } finally {
      refreshing = false
      if (version !== mutationVersion && !busy) void refresh()
    }
  }

  function updateRun({ account, playback, run }: RunResult) {
    const others = overview?.runs.filter((previous) => previous.id !== run.id) ?? []
    overview = { account, playback, runs: [run, ...others] }
  }

  async function selectRun(run: Run) {
    selectedId = run.id
    changedAllocation = run.allocationPaise / 100
    closeReview = undefined
    actionError = ''
    feedback = ''
    await tick()
    detailHeading?.focus()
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
      await selectRun(result.run)
      feedback = 'Paper run joined the shared recording.'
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
      if (action === 'softClose' || action === 'squareOff') await dismissClose()
      feedback = actionFeedback[action]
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
      feedback = 'Running paper runs paused.'
    })
  }

  async function reviewClose(run: Run, action: CloseAction) {
    closeReview = { id: run.id, action, snapshot: closeSnapshot(run) }
    await tick()
    closeHeading?.focus()
  }

  async function dismissClose() {
    closeReview = undefined
    await tick()
    detailHeading?.focus()
  }

  onMount(() => {
    void refresh()
    const interval = window.setInterval(() => {
      if (overview?.playback.status === 'available' ||
        overview?.runs.some((run) => run.status === 'closing' && run.feedStatus === 'available')) void refresh()
    }, 1_000)
    return () => {
      window.clearInterval(interval)
      lifecycle.abort()
    }
  })
</script>

<section class="panel" aria-labelledby="paper-account-heading">
  <header class="panel-heading">
    <h2 id="paper-account-heading" tabindex="-1">Shared paper account</h2>
    <span class="muted">Shared synthetic Infosys recording · Simulated fills · INR</span>
  </header>
  {#if overview}
    <dl class="balances playback">
      <div><dt>Shared playback</dt><dd class:warning={overview.playback.status === 'interrupted'}>{overview.playback.status === 'exhausted' && overview.playback.cursor < overview.playback.frameCount ? 'Entry playback ended · Square-off quotes available' : playbackLabels[overview.playback.status]}</dd></div>
      <div><dt>Latest shared quote</dt><dd>{time(overview.playback.latestQuoteTime)}</dd></div>
      <div><dt>Recorded frames processed</dt><dd>{overview.playback.cursor} of {overview.playback.frameCount}</dd></div>
    </dl>
    <dl class="balances">
      <div><dt>Available cash</dt><dd>{cash(overview.account.availablePaise)}</dd></div>
      <div><dt>Reserved cash</dt><dd>{cash(overview.account.blockedPaise)}</dd></div>
      <div><dt>Total cash</dt><dd>{cash(overview.account.cashPaise)}</dd></div>
      <div><dt>Opening cash</dt><dd>{cash(overview.account.initialCashPaise)}</dd></div>
      <div><dt>Latest run valuation</dt><dd>{time(latestValuation)}</dd></div>
    </dl>
    <div class="account-actions">
      {#if recoveryRun}
        <p class="warning">{recoveryRun.feedStatus === 'interrupted' ? 'A run has a feed gap to reconcile.' : 'A reconciled run is awaiting review.'}</p>
      {:else if playbackInUse}
        <p class="muted">Close active runs before restarting playback.</p>
      {:else if overview.playback.status === 'ready'}
        <p class="muted">Start the shared recording before starting a strategy.</p>
      {:else}
        <p class="muted">Restart from the first frame with your existing holdings and cash.</p>
      {/if}
      <div class="actions">
        {#if recoveryRun}
          <button class="secondary" type="button" disabled={!!busy} onclick={() => recoveryRun && selectRun(recoveryRun)}>Inspect run #{recoveryRun.id}</button>
        {/if}
        {#if !playbackInUse}
          <button type="button" disabled={!!busy} onclick={startPlayback}>{overview.playback.status === 'ready' ? 'Start playback' : 'Restart playback'}</button>
        {/if}
        <button class="secondary" type="button" disabled={!!busy || refreshing} onclick={refresh}>Refresh account</button>
        {#if running}<button class="secondary" type="button" disabled={!!busy} onclick={pauseAll}>Pause all</button>{/if}
      </div>
    </div>
  {:else if !refreshError}
    <p class="body muted" role="status">Loading paper account…</p>
  {/if}
  {#if refreshError}
    <div class="notice">
      <p class="warning" role="alert">{refreshError}{overview ? ' Showing the last loaded account.' : ''}</p>
      {#if !overview}<button type="button" disabled={refreshing} onclick={refresh}>Retry</button>{/if}
    </div>
  {/if}
</section>

{#if overview}
  <div class="paper-feedback">
    {#if actionError}<p class="warning" role="alert">{actionError}</p>{/if}
    {#if busy || feedback}<p role="status">{busy ? `${busy}…` : feedback}</p>{/if}
  </div>

  <section class="panel" aria-labelledby="paper-runs-heading">
    <header class="panel-heading">
      <h2 id="paper-runs-heading">Paper runs</h2>
      <a class="start-link" href="#paper-start-heading">Start review</a>
    </header>
    {#if runs.length}
      <ul class="run-list">
        {#each runs as run (run.id)}
          <li class:current={selectedId === run.id}>
            <div>
              <p><strong>{strategies[run.strategy] ?? run.strategy}</strong> <span class="muted">#{run.id}</span></p>
              <p class:warning={needsAttention(run)}>{runLabels[run.status]} · {feedLabels[run.feedStatus]}</p>
            </div>
            <p class="muted">{run.positionShares} shares · {cash(run.blockedPaise)} reserved</p>
            <button class="secondary" type="button" aria-label={`Inspect paper run ${run.id}`} disabled={!!busy} onclick={() => selectRun(run)}>Inspect run</button>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="body muted">No paper runs yet. Choose a strategy in Start review.</p>
    {/if}
  </section>

  {#if selected}
    {@const run = selected}
    {@const pending = pendingOrders(run)}
    <section class="panel" aria-labelledby="paper-run-heading">
      <header class="panel-heading">
        <h2 id="paper-run-heading" tabindex="-1" bind:this={detailHeading}>{strategies[run.strategy] ?? run.strategy} <span class="muted">#{run.id}</span></h2>
        <strong class:warning={needsAttention(run)}>{runLabels[run.status]}</strong>
      </header>
      <dl class="balances">
        <div><dt>Recorded feed</dt><dd>{feedLabels[run.feedStatus]}</dd></div>
        <div><dt>Last usable quote and valuation time</dt><dd>{time(run.valuationTime)}</dd></div>
        <div><dt>Strategy buying power</dt><dd>{cash(run.availablePaise)}</dd></div>
        <div><dt>Net cash movement</dt><dd>{cash(run.netCashMovementPaise)}</dd></div>
        <div><dt>Allocation</dt><dd>{cash(run.allocationPaise)}</dd></div>
        <div><dt>Reserved cash</dt><dd>{cash(run.blockedPaise)}</dd></div>
        <div><dt>Shares held</dt><dd>{run.positionShares} {run.instrument}</dd></div>
        <div><dt>Last recorded bid</dt><dd>{run.valuationPricePaise === null ? 'No quote yet' : cash(run.valuationPricePaise)}</dd></div>
        <div><dt>Marked position value</dt><dd>{run.valuationPricePaise === null ? 'No quote yet' : cash(run.positionShares * run.valuationPricePaise)}</dd></div>
        <div><dt>Orders with remaining shares</dt><dd>{pending.length}</dd></div>
        <div><dt>Realized P&amp;L before fees</dt><dd>{cash(run.realizedPnlPaise)}</dd></div>
        <div><dt>Unrealized P&amp;L before fees</dt><dd>{cash(run.unrealizedPnlPaise)}</dd></div>
        {#if run.softCloseSnapshot}
          {@const frozen = run.softCloseSnapshot}
          <div><dt>Soft close</dt><dd>{time(frozen.recordedAt)} · {frozen.positionShares} shares retained</dd></div>
          <div><dt>Value at soft close</dt><dd>{frozen.valuationPricePaise === null ? 'No quote available' : cash(frozen.positionShares * frozen.valuationPricePaise)}</dd></div>
          <div><dt>P&amp;L after soft close, before fees</dt><dd>{frozen.valuationPricePaise === null ? 'Unavailable' : cash(run.realizedPnlPaise + run.unrealizedPnlPaise - frozen.realizedPnlPaise - frozen.unrealizedPnlPaise)}</dd></div>
        {/if}
      </dl>
      <div class="body run-actions">
        {#if isActive(run) && run.feedStatus === 'interrupted'}
          <p class="warning">The recording has a feed gap. Reconcile the run before resuming.</p>
        {:else if isActive(run) && run.feedStatus === 'awaitingReview'}
          <p class="warning">Review the reconciliation in Recorded activity before resuming.</p>
        {/if}
        {#if run.status === 'paused' && run.feedStatus === 'available'}
          <p class="muted">The strategy is paused. Eligible open orders can still fill.</p>
        {:else if run.status === 'closing'}
          {#if run.feedStatus === 'exhausted'}
            <p class="warning">The recording ended with {run.positionShares} shares unsold. Use soft close to retain them.</p>
          {:else}
            <p class="warning">Close in progress. {run.positionShares} shares remain in the run, with {cash(run.blockedPaise)} reserved.</p>
          {/if}
        {:else if run.status === 'softClosed' && run.positionShares > 0}
          <p>The soft-closed run retains {run.positionShares} shares.</p>
        {/if}
        <div class="actions">
          {#if run.status === 'running'}
            <button type="button" disabled={!!busy} onclick={() => runAction(run, 'pause')}>Pause run</button>
          {:else if (run.status === 'paused' || run.status === 'closing') && run.feedStatus === 'interrupted'}
            <button type="button" disabled={!!busy} onclick={() => runAction(run, 'reconcile')}>Reconcile feed gap</button>
          {:else if run.status === 'paused' || run.status === 'closing'}
            {#if run.feedStatus === 'awaitingReview' || (run.status === 'paused' && run.feedStatus === 'available')}
              <button type="button" disabled={!!busy} onclick={() => runAction(run, 'resume')}>{run.status === 'closing' ? 'Resume square-off' : 'Resume run'}</button>
            {/if}
          {/if}
          {#if canClose(run, 'softClose')}
            <button class="secondary" type="button" disabled={!!busy} onclick={() => reviewClose(run, 'softClose')}>Review soft close</button>
          {/if}
          {#if canClose(run, 'squareOff')}
            <button class="secondary" type="button" disabled={!!busy} onclick={() => reviewClose(run, 'squareOff')}>Review square-off</button>
          {/if}
        </div>
        {#if closeReview?.id === run.id}
          {@const review = closeReview}
          {@const changed = closeChanged(run, review.snapshot)}
          <section class="close-review" aria-labelledby="paper-close-heading">
            <h3 id="paper-close-heading" tabindex="-1" bind:this={closeHeading}>{review.action === 'softClose' ? 'Review soft close' : 'Review square-off'}</h3>
            <p>Closing stops new strategy orders and requests cancellation of outstanding orders. Cash stays reserved until cancellation is confirmed.</p>
            <p>{review.action === 'softClose' ? 'The run keeps its remaining shares.' : 'The run attempts to sell its remaining shares against recorded bids. Shares can remain if liquidity is unavailable.'}</p>
            <dl>
              <div><dt>Pending orders</dt><dd>{pending.length}</dd></div>
              <div><dt>Reserved cash awaiting cancellation</dt><dd>{cash(run.blockedPaise)}</dd></div>
              <div><dt>Shares currently held</dt><dd>{run.positionShares}</dd></div>
            </dl>
            {#if pending.length}
              <ul class="pending-list">
                {#each pending as order (order.id)}
                  <li>{readable(order.side)} order #{order.id} · {order.requestedShares - order.filledShares} shares remaining</li>
                {/each}
              </ul>
            {/if}
            {#if changed}<p class="warning" role="status">Run activity changed. Review the current orders, cash, and shares before confirming.</p>{/if}
            <div class="actions">
              {#if !canClose(run, review.action)}
                <p class="warning" role="status">This close action is now unavailable.</p>
              {:else if changed}
                <button type="button" disabled={!!busy} onclick={() => reviewClose(run, review.action)}>Review updated figures</button>
              {:else}
                <button type="button" disabled={!!busy} onclick={() => runAction(run, review.action, undefined, review.snapshot)}>{review.action === 'softClose' ? 'Confirm soft close' : 'Confirm square-off'}</button>
              {/if}
              <button class="secondary" type="button" disabled={!!busy} onclick={dismissClose}>Cancel review</button>
            </div>
          </section>
        {/if}
      </div>
      <div class="body evidence">
        <h3>Orders and simulated fills</h3>
        {#if run.orders.length}
          <ul class="order-list">
            {#each run.orders as order (order.id)}
              <li>
                <h4>{readable(order.side)} order #{order.id} <span class="muted">· {readable(order.status)}</span></h4>
                <p>{order.requestedShares} requested · {order.filledShares} filled · {order.canceledShares} canceled · {cash(order.reservedPaise)} reserved</p>
                {#if order.fills.length}
                  <ul class="fills">
                    {#each order.fills as fill}
                      <li>
                        <p><strong>{fill.shares} shares at {cash(fill.pricePaise)}</strong> <span class="muted">· {time(fill.quoteTime)}</span></p>
                        <p class="muted">Recorded bid {cash(fill.bidPaise)} × {fill.bidShares} · Recorded offer {cash(fill.askPaise)} × {fill.askShares}</p>
                        {#if fill.availableSharesBefore !== undefined}
                          <p class="muted">{fill.availableSharesBefore} shares remained on the execution side before this order.</p>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              </li>
            {/each}
          </ul>
        {:else}
          <p class="muted">No orders recorded yet.</p>
        {/if}
      </div>
      <div class="body evidence">
        <h3>Recorded activity</h3>
        {#if run.events.length}
          <ol class="activity">
            {#each [...run.events].reverse() as event}
              <li><span class="muted">{event.quoteTime == null ? readable(event.kind) : time(event.quoteTime)}</span> <span>{event.message}</span></li>
            {/each}
          </ol>
        {:else}
          <p class="muted">No recorded activity yet.</p>
        {/if}
      </div>
      <div class="body evidence">
        <h3>Run settings</h3>
        <p>Buys up to {run.requestedShares} shares when the recorded offer is {cash(entryThresholds[run.strategy])} or lower on an entry frame.</p>
        <p class="muted">Recording revision {run.feedRevision}</p>
        {#if run.status === 'running' || run.status === 'paused'}
          <form class="entry-form" onsubmit={(event) => {
            event.preventDefault()
            if (changedAllocation !== undefined) void runAction(run, 'setAllocation', Math.round(changedAllocation * 100))
          }}>
            <label>Strategy allocation (INR)<input type="number" min="0" max={overview.account.initialCashPaise / 100} step="0.01" required bind:value={changedAllocation}></label>
            <button class="secondary" type="submit" disabled={!!busy || changedAllocation === run.allocationPaise / 100}>Update allocation</button>
          </form>
        {/if}
      </div>
    </section>
  {/if}

  <section class="panel" aria-labelledby="paper-start-heading">
    <header class="panel-heading"><h2 id="paper-start-heading" tabindex="-1">Start review</h2></header>
    <div class="body start-review">
      <p>Runs join the next unprocessed frame of the shared synthetic recording. Simulated market orders share the displayed bid and offer quantities, and any unmatched shares are canceled. P&amp;L excludes fees.</p>
      <p class="muted">INFY.NSE · Entry on selected quotes at {cash(entryThresholds[strategy])} or lower · Shared cash funds new orders</p>
      <form class="entry-form" onsubmit={start}>
        <label>Strategy
          <select bind:value={strategy}>
            {#each Object.entries(strategies) as [value, label]}<option {value}>{label}</option>{/each}
          </select>
        </label>
        <label>Strategy allocation (INR)<input type="number" min="0" max={overview.account.initialCashPaise / 100} step="0.01" bind:value={allocation} required></label>
        <label>Shares (default 20)<input type="number" min="1" max="100" step="1" bind:value={shares}></label>
        <button type="submit" disabled={!!busy || !!activeStrategy || !canStartRun}>Start recorded run</button>
      </form>
      {#if activeStrategy}
        <div class="actions">
          <p class="warning">This strategy already has an active paper run.</p>
          <button type="button" class="secondary" disabled={!!busy} onclick={() => activeStrategy && selectRun(activeStrategy)}>Inspect active run</button>
        </div>
      {:else if !canStartRun}
        {#if overview.playback.status === 'exhausted'}
          <p class="warning">The recording ended. {playbackInUse ? 'Close active runs, then restart playback.' : 'Restart playback before starting a run.'}</p>
        {:else if overview.playback.status === 'interrupted'}
          <p class="warning">Reconcile and resume an affected run to continue shared playback before starting another run.</p>
        {:else}
          <p class="warning">Start the shared recording before starting a run.</p>
        {/if}
        <a href="#paper-account-heading">Open shared playback controls</a>
      {/if}
    </div>
  </section>
{/if}

<style>
  .body, .account-actions, .balances { padding: 12px 16px; }
  .balances {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(160px, 1fr));
    gap: 10px 20px;
    background: var(--shelf);
    border-bottom: 1px solid var(--grid);
  }
  .playback { background: var(--active); }
  dd { font-weight: 650; }
  .account-actions, .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px 12px; }
  .account-actions { justify-content: space-between; }
  .start-link { display: inline-flex; align-items: center; min-height: 42px; }
  .paper-feedback { display: grid; gap: 4px; }
  .paper-feedback:empty, .actions:empty { display: none; }
  .run-list, .order-list, .activity, .fills { list-style: none; margin: 0; padding: 0; }
  .run-list li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: 8px 16px;
    padding: 10px 16px;
    border-bottom: 1px solid var(--grid);
    box-shadow: inset 3px 0 transparent;
  }
  .run-list li:last-child { border-bottom: 0; }
  .run-list li.current { background: var(--active); box-shadow: inset 3px 0 var(--accent); }
  .entry-form { display: flex; flex-wrap: wrap; align-items: end; gap: 8px 12px; }
  .entry-form input, .entry-form select {
    min-height: 42px;
    padding: 6px 10px;
    width: 100%;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--panel);
    color: var(--ink);
    font: inherit;
  }
  .entry-form label { display: grid; gap: 4px; font-size: 13px; color: var(--quiet); }
  .run-actions, .start-review, .evidence, .close-review { display: grid; gap: 8px; }
  .evidence { border-top: 1px solid var(--grid); }
  h3, h4 { margin: 0; font-size: 15px; }
  .order-list > li, .activity li { padding-block: 6px; border-bottom: 1px solid var(--grid); }
  .order-list > li:last-child, .activity li:last-child { border-bottom: 0; }
  .fills { margin-block-start: 6px; padding-inline-start: 12px; border-inline-start: 2px solid var(--line); }
  .fills li + li { margin-top: 6px; }
  .activity li { display: flex; flex-wrap: wrap; gap: 2px 12px; align-items: baseline; }
  .close-review { padding: 12px; background: var(--shelf); border: 1px solid var(--line); border-radius: 8px; }
  .pending-list { margin: 0; padding-inline-start: 20px; }
  .close-review dl { display: flex; flex-wrap: wrap; gap: 6px 24px; }
  @media (max-width: 620px) {
    .run-list li { grid-template-columns: minmax(0, 1fr) auto; }
    .run-list li > .muted { grid-column: 1; grid-row: 2; }
    .run-list li button { grid-column: 2; grid-row: 1 / span 2; }
  }
</style>
