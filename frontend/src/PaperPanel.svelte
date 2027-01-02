<script lang="ts">
  import type { ProviderSettings } from './provider-settings'
  import KiteActivity from './KiteActivity.svelte'
  import { onMount, tick, untrack } from 'svelte'
  import PaperOrderbook from './PaperOrderbook.svelte'
  import { isActive, needsFeedReview, orderTypes, type Execution, type FeedStatus, type OrderType, type PaperRunsResponse, type PlaybackStatus, type RunStatus } from './paper-runs'

  type CloseAction = 'softClose' | 'squareOff'
  type RunAction = CloseAction | 'pause' | 'reconcile' | 'resume' | 'setAllocation'
  interface CloseSnapshot {
    expectedPositionShares: number
    expectedBlockedPaise: number
    expectedEventCount: number
  }
  type Strategy = string

  type PaperReview = {
    strategy: Strategy
    label: string
    incoming?: boolean
    marketOpen?: boolean
    fixture: boolean
    instrument: string
    feedRevision: string
    sources: { instrument: string; revision: string }[]
    feedHash: string
    build: string
    parameters: Record<string, number>
  }
  const tariffs = {
    none: 'None (no charges)',
    zerodhaNseCashV1: 'Zerodha NSE cash v1',
    growwNseCashV1: 'Groww NSE cash v1',
  }
  type Tariff = keyof typeof tariffs
  interface Account {
    tariff: Tariff | null
    initialCashPaise: number
    cashPaise: number
    blockedPaise: number
    availablePaise: number
  }

  interface Fill {
    chargesPaise: number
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
    chargesPaise: number
    tariff: Tariff | null
    id: number
    strategy: Strategy
    poolRunId?: number
    poolMembers?: { id: number; instrument: string }[]
    strategyActive: boolean
    incoming?: boolean
    buildAvailable?: boolean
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
    priorChargeAdjustmentPaise?: number
    softCloseSnapshot?: {
      chargesPaise?: number
      recordedAt: string
      valuationPricePaise: number | null
      positionShares: number
      realizedPnlPaise: number
      unrealizedPnlPaise: number
    } | null
    deployment?: { build: string; parameters: Record<string, number>; execution: Execution }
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

  interface Overview { account: Account; playback: Playback; runs: Run[]; olderBefore?: number | null }
  interface RunResult { account: Account; playback: Playback; run: Run }

  let { onSignedOut, providers, openProviderSettings, publishPaperRuns }: {
    onSignedOut: () => void
    providers: ProviderSettings | null | undefined
    openProviderSettings: () => void
    publishPaperRuns: (result: PaperRunsResponse | undefined, failed: boolean) => void
  } = $props()
  let overview = $state.raw<Overview>()
  let olderRuns = $state.raw<Run[]>([])
  let historyCursor = $state<number | null>()
  let olderBefore = $derived(historyCursor === undefined ? overview?.olderBefore : historyCursor)
  let loadingOlder = $state(false)
  let historyError = $state('')
  let historicalRun = $state.raw<Run>()
  let location = $state(window.location.pathname.replace(/\/$/, '').replace(/^\/paper(?=\/|$)/, '/deploy'))
  const query = new URLSearchParams(window.location.search)
  const live = query.get('mode') === 'live'
  type View = 'overview' | 'stats' | 'orders'
  function requestedView(url: URL): View | undefined {
    const tab = url.searchParams.get('view')
    if (tab === 'orders' || url.hash.startsWith('#paper-order-')) return 'orders'
    if (tab === 'stats' && /\/runs\/\d+\/?$/.test(url.pathname)) return 'stats'
    if (tab === 'overview') return 'overview'
  }
  let explicitView = $state(requestedView(new URL(window.location.href)))
  let view = $derived(explicitView ?? (selected?.status === 'squaredOff' ||
    selected?.status === 'softClosed' && !selected.positionShares ? 'stats' : 'overview'))
  let closeChoice = $state(query.get('action'))
  const tabLabels: Record<View, string> = { overview: 'Overview', stats: 'Stats', orders: 'Orderbook' }
  let tabs = $derived<View[]>(accountPage ? ['overview', 'orders'] : ['overview', 'stats', 'orders'])

  function selectView(tab: View) {
    explicitView = tab
    const url = new URL(window.location.href)
    url.searchParams.set('view', tab)
    url.searchParams.delete('order')
    url.hash = ''
    window.history.replaceState(null, '', url)
  }

  function tabKeys(event: KeyboardEvent, index: number) {
    const moves: Partial<Record<string, number>> = {
      ArrowLeft: (index + tabs.length - 1) % tabs.length,
      ArrowRight: (index + 1) % tabs.length,
      Home: 0,
      End: tabs.length - 1,
    }
    const next = moves[event.key]
    if (next === undefined) return
    event.preventDefault()
    selectView(tabs[next])
    document.getElementById(`deploy-tab-${tabs[next]}`)?.focus()
  }

  function modePath(mode: 'paper' | 'live') {
    const params = new URLSearchParams()
    if (mode === 'live') params.set('mode', 'live')
    if (view === 'orders') params.set('view', 'orders')
    return '/deploy' + (params.size ? `?${params}` : '')
  }
  const runFilters = ['Needs attention', 'Active', 'Retained shares', 'Completed', 'All deployments'] as const
  type RunFilter = (typeof runFilters)[number]
  let runFilter = $state<RunFilter>()
  let appliedFilter = $derived(runFilter ?? (runs.some(needsAttention) ? 'Needs attention' : 'Active'))
  let visibleRuns = $derived(runs.filter(run => matches(run, appliedFilter)))
  let otherRetained = $derived(retainedRuns.filter(run => !visibleRuns.includes(run)))
  function matches(run: Run, filter: RunFilter) {
    if (filter === 'Needs attention') return needsAttention(run)
    if (filter === 'Active') return isActive(run)
    if (filter === 'Retained shares') return retainedRuns.includes(run)
    if (filter === 'Completed') return completedRuns.includes(run)
    return true
  }
  let resumeDialog = $state<HTMLDialogElement>()
  let diagnosticsOpen = $state(window.location.hash === '#paper-activity' || window.location.hash === '#run-allocation')
  let pauseDialog = $state<HTMLDialogElement>()
  let selectedId = $derived(Number(/^\/deploy\/runs\/(\d+)(?:\/close)?$/.exec(location)?.[1]))
  let startPage = $derived(location === '/deploy/start')
  let closePage = $derived(location.endsWith('/close'))
  let accountPage = $derived(location === '/deploy')
  let heading = $state<HTMLHeadingElement>()
  let busy = $state('')
  let refreshing = $state(false)
  let mutationVersion = 0
  let refreshError = $state('')
  let actionError = $state('')
  let feedback = $state('')
  const requestedStrategy = query.get('strategy')
  const libraryDraft = query.has('version') && requestedStrategy !== null
  const replay = query.get('feed') === 'replay' || !libraryDraft
  const reviewQuery = replay ? '?replay=true' : ''
  const draftSymbols = (query.get('symbols') ?? '').split(',').filter(Boolean)
  let destination = $state<'paper' | 'zerodha'>('paper')
  let review = $state<PaperReview>()
  let reviewError = $state('')
  let orderType = $state<OrderType>('market')
  let limit = $state<number>()
  let trigger = $state<number>()
  let needsLimit = $derived(orderType === 'limit' || orderType === 'stopLimit')
  let needsTrigger = $derived(orderType === 'stopMarket' || orderType === 'stopLimit')
  let brokerStatus = $state('')
  let executionBroker = $derived(providers?.broker ?? 'none')
  let brokerRequest = 0

  async function loadBrokerStatus() {
    const current = ++brokerRequest
    brokerStatus = 'Checking broker connection…'
    try {
      const response = await fetch('/api/broker/zerodha', { cache: 'no-store', signal: lifecycle.signal })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const { status, accountId } = await response.json()
      if (current === brokerRequest) brokerStatus = status === 'connected' ? `Connected to Zerodha account ${accountId}.`
        : status === 'unconfigured' ? 'Zerodha is not configured.' : 'Connect Zerodha in Settings.'
    } catch {
      if (!lifecycle.signal.aborted && current === brokerRequest) brokerStatus = 'Broker connection could not be checked.'
    }
  }

  function selection() {
    return {
      strategy: requestedStrategy, version: Number(query.get('version')),
      symbols: draftSymbols, parameters: JSON.parse(query.get('parameters') ?? '{}'),
    }
  }

  let reviewRequest = 0

  async function reviewDraft() {
    const current = ++reviewRequest
    review = undefined
    reviewError = ''
    try {
      const result = await request<PaperReview>('/review' + reviewQuery, 'POST', selection())
      if (current !== reviewRequest || lifecycle.signal.aborted) return
      review = result
      strategy = result.strategy
    } catch (error) {
      if (current === reviewRequest && !lifecycle.signal.aborted) reviewError = error instanceof SyntaxError
        ? 'The saved selection is invalid. Return to Strategies and select it again.'
        : error instanceof Error ? error.message : 'Deployment review is unavailable.'
    }
  }
  let strategy = $state<Strategy>(requestedStrategy === 'recorded-infosys-entry-v2' ? requestedStrategy : 'recorded-infosys-entry-v1')
  let selectedTariff = $state<Tariff | ''>('')
  let tariff = $derived(overview?.account.tariff ?? selectedTariff)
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
    waitingForMarket: 'Waiting for market open', waitingForData: 'Waiting for fresh market data',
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
  let fixture = $derived(!libraryDraft || review?.fixture === true)
  let canStartRun = $derived(replay ? overview?.playback.status === 'available' : !!review?.incoming)
  let playbackInUse = $derived(overview?.runs.some((run) => !run.incoming && (run.strategyActive || run.status === 'closing')) ?? false)
  let selected = $derived(overview?.runs.find((run) => run.id === selectedId)
    ?? (historicalRun?.id === selectedId ? historicalRun : undefined))
  let refreshClose = $derived(selected && (isActive(selected) ||
    (closeReview?.status === 'softClosed' && closeReview.action === 'squareOff' && canClose(selected, 'squareOff'))))
  let activeStrategy = $derived(overview?.runs.find((run) => run.strategy === strategy && run.strategyActive))
  let recoveryRun = $derived(overview?.runs.find(needsFeedReview))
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
    prepareClose(run, closeChoice === 'squareOff' || run.status === 'closing' || run.status === 'squaredOff'
      ? 'squareOff' : 'softClose')
  })
  let runs = $derived([...new Map([...olderRuns, ...(overview?.runs ?? [])].map(run => [run.id, run])).values()].sort((first, second) =>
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
    return run.status === 'closing' || needsFeedReview(run) || isActive(run) && run.buildAvailable === false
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
      const previousBoundary = overview?.olderBefore
      if ((loadingOlder || historyCursor !== undefined) && previousBoundary != null) {
        const newest = new Set(result.runs.map(run => run.id))
        // Keep runs that rolled out of the recent window while paging.
        const displaced = overview?.runs.filter(run => run.id >= previousBoundary && !newest.has(run.id)) ?? []
        olderRuns = [...displaced, ...olderRuns]
      }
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

  async function loadOlderRuns() {
    const before = olderBefore
    if (before == null || loadingOlder) return
    loadingOlder = true
    historyError = ''
    try {
      const result = await request<Overview>(`?before=${before}`)
      olderRuns = [...olderRuns, ...result.runs]
      historyCursor = result.olderBefore ?? null
    } catch (error) {
      if (!lifecycle.signal.aborted) historyError = (error as Error).message
    } finally {
      loadingOlder = false
    }
  }

  function updateRun({ account, playback, run }: RunResult) {
    const others = overview?.runs.filter((previous) => previous.id !== run.id) ?? []
    overview = { ...overview, account, playback, runs: [run, ...others] }
  }

  function runPath(run: Pick<Run, 'id'>) {
    return `/deploy/runs/${run.id}`
  }

  async function navigate(path: string, push = true) {
    const url = new URL(path, window.location.href)
    const pathname = url.pathname.replace(/\/$/, '').replace(/^\/paper(?=\/|$)/, '/deploy')
    if (push) window.history.pushState(null, '', pathname + url.search + url.hash)
    location = pathname
    explicitView = requestedView(url)
    closeChoice = url.searchParams.get('action')
    closeReview = undefined
    diagnosticsOpen = url.hash === '#paper-activity' || url.hash === '#run-allocation'
    actionError = ''
    feedback = ''
    if (selectedId) void refresh()
    await tick()
    if (url.hash) document.getElementById(url.hash.slice(1))?.scrollIntoView()
    else heading?.focus()
  }

  function follow(event: MouseEvent) {
    if (event.button || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
    const anchor = event.currentTarget as HTMLAnchorElement
    event.preventDefault()
    void navigate(anchor.href)
  }

  function runStatus(run: Run) {
    if (isActive(run) && run.feedStatus === 'awaitingReview') return 'Reconciled · Awaiting resume'
    if (isActive(run) && run.feedStatus === 'interrupted') return 'Paused during feed gap'
    if (run.status !== 'paused' && isActive(run) && (run.feedStatus === 'waitingForMarket' || run.feedStatus === 'waitingForData')) return feedLabels[run.feedStatus]
    return runLabels[run.status]
  }

  function activity(run: Run) {
    if (run.status === 'softClosed') return run.positionShares ? `${run.positionShares} shares retained after soft close` : 'Soft-closed with no shares'
    if (run.status === 'squaredOff') return 'Square-off complete · No shares remaining'
    if (needsFeedReview(run) || run.feedStatus === 'waitingForMarket' || run.feedStatus === 'waitingForData') return runStatus(run)
    if (run.status === 'closing') return run.feedStatus === 'exhausted'
      ? 'Recording ended before square-off filled' : 'Waiting for the square-off order to fill'
    if (run.status === 'paused') return 'Paused · Eligible open orders can still fill'
    return run.events.at(-1)?.message ?? 'Waiting for the next recorded quote'
  }

  function remainingShares(order: Order) {
    return order.requestedShares - order.filledShares - order.canceledShares
  }

  async function start(event: SubmitEvent) {
    event.preventDefault()
    const initialAllocation = allocation
    if (!tariff || destination !== 'paper' || activeStrategy || initialAllocation === undefined || !canStartRun) return
    const checked = review
    if (libraryDraft && !checked) return
    await perform('Start run', async () => {
      const allocationPaise = Math.round(initialAllocation * 100)
      const result = checked
        ? await request<RunResult>('/confirm' + reviewQuery, 'POST', {
          selection: selection(), build: checked.build, feedHash: checked.feedHash,
          tariff, allocationPaise, shares: shares ?? 20,
          execution: {
            type: orderType,
            ...(needsLimit && limit !== undefined ? { limitPaise: Math.round(limit * 100) } : {}),
            ...(needsTrigger && trigger !== undefined ? { triggerPaise: Math.round(trigger * 100) } : {}),
          },
        })
        : await request<RunResult>('', 'POST', {
          strategy, tariff, allocationPaise, ...(shares === undefined ? {} : { shares }),
        })
      updateRun(result)
      if (startPage) {
        await navigate(runPath(result.run))
        feedback = replay ? 'Paper run joined the shared recording.' : feedLabels[result.run.feedStatus]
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

  async function cancelOrder(run: Run, order: Order) {
    await perform('Cancel paper order', async () => {
      updateRun(await request<RunResult>(`/${run.id}/actions`, 'POST', {
        action: 'cancelOrder', expectedOrderId: order.id,
      }))
      feedback = `Paper order #${order.id} canceled.`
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

  $effect(() => {
    const broker = executionBroker
    if (untrack(() => destination) !== broker) destination = 'paper'
  })

  $effect(() => {
    if (!live) publishPaperRuns(overview, !!refreshError)
  })

  $effect(() => {
    if (providers === undefined || live || !libraryDraft || replay) return
    if (untrack(() => startPage)) untrack(() => { void reviewDraft() })
  })

  onMount(() => {
    if (live) return () => lifecycle.abort()
    if (startPage && libraryDraft && replay) void reviewDraft()
    void refresh().then(async () => {
      await tick()
      const target = document.getElementById(window.location.hash.slice(1))
      target?.scrollIntoView()
      target?.focus({ preventScroll: true })
    })
    const restoreLocation = () => { void navigate(window.location.href, false) }
    window.addEventListener('popstate', restoreLocation)
    const interval = window.setInterval(() => {
      if (closePage ? refreshClose : overview?.playback.status === 'available' ||
        overview?.runs.some((run) => run.status === 'closing' && run.feedStatus === 'available')) void refresh()
    }, 1_000)
    const incomingInterval = window.setInterval(() => {
      if (!closePage && overview?.runs.some(run => run.incoming && isActive(run)
        && (run.feedStatus === 'available' || run.feedStatus === 'waitingForMarket' || run.feedStatus === 'waitingForData'))) {
        void refresh()
      }
    }, 4_000)
    return () => {
      window.clearInterval(interval)
      window.clearInterval(incomingInterval)
      window.removeEventListener('popstate', restoreLocation)
      lifecycle.abort()
    }
  })
</script>

{#snippet olderRunsControl()}
  {#if olderBefore != null}
    {#if historyError}<p role="alert">{historyError}</p>{/if}
    <button class="secondary" type="button" disabled={loadingOlder} onclick={loadOlderRuns}>
      {loadingOlder ? 'Loading older runs…' : historyError ? 'Retry loading older runs' : 'Load older runs'}
    </button>
  {/if}
{/snippet}

{#snippet statusPill(run: Run)}
  <span class="pill dot" class:amber={run.status === 'paused' || needsAttention(run)}
    class:green={run.status === 'running' && run.feedStatus === 'available' && !needsAttention(run)}
    class:blue={!isActive(run)}>{runStatus(run)}</span>
{/snippet}

{#snippet playbackAction()}
  {#if overview && !playbackInUse && overview.playback.status !== 'available'}
    <button type="button" class="action" disabled={!!busy} onclick={startPlayback}>
      {overview.playback.status === 'ready' ? 'Start playback' : 'Restart playback'}
    </button>
  {/if}
{/snippet}

{#snippet runTable(title: string, items: Run[])}
  {#if items.length}
    <!-- svelte-ignore a11y_no_noninteractive_tabindex (The table horizontally scrolls at narrow widths.) -->
    <div class="table-frame" role="region" aria-label={title} tabindex="0">
      <table>
        <caption class="sr-only">{title}</caption>
        <thead><tr><th scope="col">Strategy</th><th scope="col">Status</th><th scope="col">Instrument</th><th scope="col">Deployed (IST)</th><th scope="col">Tag</th><th scope="col">Activity</th></tr></thead>
        <tbody>
          {#each items as run (run.id)}
            <tr>
              <th scope="row"><a href={runPath(run)} onclick={follow}><span class="run-name">{strategies[run.strategy] ?? run.strategy}</span><small>{run.poolRunId ? `Deployment #${run.poolRunId}` : `Run #${run.id}`}</small></a></th>
              <td>{@render statusPill(run)}</td>
              <td>{run.instrument}</td><td>—</td><td>—</td>
              <td>{activity(run)}</td>
            </tr>
          {/each}
        </tbody>
      </table>
    </div>
  {:else}<p class="card empty-orders">No deployments in this view.</p>{/if}
{/snippet}

{#snippet metric(label: string, value: string | number)}
  <div><dt>{label}</dt><dd>{value}</dd></div>
{/snippet}

{#snippet softCloseResult(run: Run)}
  {#if run.softCloseSnapshot}
    {@const frozen = run.softCloseSnapshot}
    <dl class="body value-list soft-snapshot">
      {@render metric('Soft close', time(frozen.recordedAt))}
      {@render metric('Shares retained at close', frozen.positionShares)}
      {@render metric('Value at soft close', frozen.valuationPricePaise === null ? 'Unavailable' : cash(frozen.positionShares * frozen.valuationPricePaise))}
      {@render metric('Realized P&L at close', cash(frozen.realizedPnlPaise))}
      {@render metric('Unrealized P&L at close', cash(frozen.unrealizedPnlPaise))}
      {#if frozen.chargesPaise !== undefined}
        {@render metric('Charges at close', cash(frozen.chargesPaise))}
        {@render metric('Adjustment to pre-close charges', cash(run.priorChargeAdjustmentPaise ?? 0))}
      {/if}
      {@render metric('Net P&L since soft close', frozen.valuationPricePaise === null ? 'Unavailable' : cash(run.realizedPnlPaise + run.unrealizedPnlPaise - frozen.realizedPnlPaise - frozen.unrealizedPnlPaise + (run.priorChargeAdjustmentPaise ?? 0)))}
    </dl>
  {/if}
{/snippet}

{#snippet issues(run: Run)}
  {#if isActive(run) && run.buildAvailable === false}
    <p class="warning">The pinned strategy build is unavailable. You can still cancel orders or close the run.</p>
  {/if}
  {#if run.feedStatus === 'interrupted' && isActive(run)}
    <p class="warning">Recorded processing was interrupted. Review the run’s orders and reservations before resuming.</p>
  {:else if run.feedStatus === 'awaitingReview' && isActive(run)}
    <p class="warning">Review the <a href="#paper-activity" onclick={() => { diagnosticsOpen = true }}>reconciliation activity</a> before resuming.</p>
  {/if}
  {#if needsFeedReview(run)}
    {#each pendingOrders(run) as order (order.id)}
      <p class="muted"><a href={`${runPath(run)}?view=orders#paper-order-${order.id}`}>Review affected {order.side.toLowerCase()} order #{order.id}</a> · {cash(order.reservedPaise)} reserved</p>
    {/each}
  {/if}
{/snippet}

<div class="deploy-preview" data-mode={live ? 'live' : 'paper'}>
{#if accountPage}
  <header class="deploy-heading">
    <div><h1 tabindex="-1" bind:this={heading}>Deploy</h1></div>
    {@render modeSwitch()}
  </header>
{:else if startPage}
  <header class="deploy-heading">
    <div><a class="text-action" id="deploy-back" href="/deploy" onclick={follow}>← Back to Deploy</a><h1 tabindex="-1" bind:this={heading}>Deployment review</h1></div>
  </header>
{:else if selected && closePage}
  <header class="deploy-heading">
    <div><a class="text-action" id="deploy-back" href={runPath(selected)} onclick={follow}>← Back to run</a><h1 tabindex="-1" bind:this={heading}>Close paper run</h1><p>{strategies[selected.strategy] ?? selected.strategy} · {selected.instrument} · Run #{selected.id}</p></div>
  </header>
{:else if selected}
  {@const run = selected}
  <header class="deploy-heading">
    <div>
      <a class="text-action" id="deploy-back" href={view === 'orders' ? '/deploy?view=orders' : '/deploy'} onclick={follow}>← Back to Deploy</a>
      <h1 tabindex="-1" bind:this={heading}>{strategies[run.strategy] ?? run.strategy}</h1>
      <p id="deploy-context">Run #{run.id} · {run.instrument} · Paper {@render statusPill(run)}</p>
    </div>
    {@render modeSwitch()}
  </header>
{/if}

{#snippet modeSwitch()}
  <nav class="deploy-mode" aria-label="Trading environment">
    <a href={accountPage && !live ? modePath('paper') : '/deploy'} aria-current={!live ? 'page' : undefined}>Paper</a>
    <a href={modePath('live')} aria-current={live ? 'page' : undefined}>Live market</a>
  </nav>
{/snippet}

{#if accountPage || selected && !closePage}
  <div class="deploy-tabs" role="tablist" aria-label={accountPage ? 'Deploy views' : 'Deployment detail views'}>
    {#each tabs as tab, index (tab)}
      <button id={`deploy-tab-${tab}`} type="button" role="tab" aria-selected={view === tab} aria-controls="deploy-view"
        tabindex={view === tab ? 0 : -1} onclick={() => selectView(tab)} onkeydown={(event) => tabKeys(event, index)}>
        {accountPage && tab === 'overview' ? 'Deployed strategies' : tabLabels[tab]}
      </button>
    {/each}
  </div>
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

{#snippet pageContent()}
{#if accountPage && live}
  {#if view === 'orders' && executionBroker === 'zerodha'}
    <KiteActivity {onSignedOut} />
  {:else}
    <p class="card empty-orders">{view === 'orders' ? 'No live orders are available.' : 'Live deployments are not available.'}</p>
  {/if}
{:else if !overview}
  {#if !refreshError}<p role="status" class="muted">Loading paper account…</p>{/if}
{:else if startPage}
  <form class="panel start-review" onsubmit={start}>
    <div class="start-grid">
      <div class="start-identity">
        <strong>{libraryDraft ? (review?.label ?? requestedStrategy) : strategies[strategy]}</strong>
        <span class="muted">{libraryDraft ? draftSymbols.join(', ') : 'INFY'} · NSE</span>
      </div>
      <section class="start-group">
        <label class="destination-field">Execution destination
          <select bind:value={destination} onchange={() => { if (destination !== 'paper') void loadBrokerStatus() }}>
            <option value="paper">Paper account</option>
            {#if executionBroker === 'zerodha'}<option value="zerodha">Zerodha</option>{/if}
          </select>
        </label>
      </section>
      {#if destination !== 'paper'}
        <div class="start-feed blocked">
          <p role="status">{brokerStatus} Real-money submissions are not available in this build.</p>
        </div>
      {:else if libraryDraft && !review}
        <div class="start-feed blocked">
          {#if reviewError}
            <p role="alert">{reviewError}</p>
            {#if !replay}<button type="button" class="text-action" onclick={openProviderSettings}>Open Settings</button>{/if}
            <button type="button" class="text-action" onclick={reviewDraft}>Retry review</button>
          {:else}<p role="status">Checking the strategy and feed…</p>{/if}
        </div>
      {:else}
      <div class="start-feed" class:blocked={!canStartRun}>
        <strong class:positive={canStartRun} class:warning={!canStartRun}>{review?.incoming ? review.feedRevision : feedLabel}</strong>
        {#if review?.incoming}<span class="muted">{review.marketOpen ? 'Waiting for fresh market data on confirmation' : 'Waiting for market open'}</span>
        {:else}<span class="muted">Last usable tick · {time(overview.playback.latestQuoteTime)}</span>{/if}
      </div>
      <section class="start-group">
        <div class="fields">
          {#if !libraryDraft}
            <label>Strategy version<select bind:value={strategy}>
              {#each Object.entries(strategies) as [value, label]}<option {value}>{label}</option>{/each}
            </select></label>
          {/if}
          <label>{draftSymbols.length > 1 ? 'Shares per stock (default 20)' : 'Shares (default 20)'}<input type="number" min="1" max={fixture ? 100 : 2147483647} step="1" bind:value={shares}></label>
        </div>
        {#if fixture}
          <dl class="value-list">{@render metric('Entry offer at or below', cash(review?.parameters.entryCeilingPaise ?? entryThresholds[strategy]))}</dl>
        {:else if review}
          <dl class="value-list">
            {#each Object.entries(review.parameters) as [key, value]}
              {@render metric(readable(key), String(value))}
            {/each}
          </dl>
        {/if}
        {#if libraryDraft}
          <div class="fields">
            <label>Order type
              <select bind:value={orderType}>
                {#each Object.entries(orderTypes) as [value, label]}<option {value}>{label}</option>{/each}
              </select>
            </label>
            {#if needsLimit}
              <label>Limit price (INR)<input type="number" min={fixture ? 0.05 : 0.01} max={fixture ? 1520 : undefined} step={fixture ? 0.05 : 0.01} bind:value={limit} required></label>
            {/if}
            {#if needsTrigger}
              <label>Trigger price (INR)<input type="number" min={fixture ? 0.05 : 0.01} max={fixture ? 1520 : undefined} step={fixture ? 0.05 : 0.01} bind:value={trigger} required></label>
            {/if}
          </div>
        {/if}
      </section>
      <section class="start-group start-allocation">
        <div class="fields">
          {#if !overview.account.tariff}
            <label>Paper account tariff
              <select required bind:value={selectedTariff}>
                <option disabled value="">Choose a tariff</option>
                {#each Object.entries(tariffs) as [value, label]}<option {value}>{label}</option>{/each}
              </select>
            </label>
          {/if}
          <label>Proposed allocation (INR)<input type="number" min={fixture && libraryDraft ? 1520 : 0.01} max={overview.account.initialCashPaise / 100} step="0.01" bind:value={allocation} required></label>
        </div>
        <dl class="value-list">
          {@render metric('Available paper cash', cash(overview.account.availablePaise))}
          {#if overview.account.tariff}
            {@render metric('Paper account tariff', tariffs[overview.account.tariff])}
          {/if}
        </dl>
        <p class="muted">The first deployment sets the tariff for all runs on this account. Paper makes net sale proceeds available immediately.</p>
      </section>
      <section class="start-group fill-rules">
        <dl class="value-list">
          {#if review?.sources?.length}
            {#each review.sources as source (source.instrument)}
              {@render metric(source.instrument, source.revision)}
            {/each}
          {:else}
            {@render metric('Recording', review?.feedRevision ?? overview.playback.revision)}
          {/if}
          {@render metric('Order fills', 'Runs share displayed quote size. Stop orders wait for a trigger; eligible orders cancel any unmatched shares.')}
          {@render metric('Open buy orders', 'Reserve cash until fill or confirmed cancellation.')}
        </dl>
      </section>
      {/if}
    </div>
    <footer class="review-actions">
      {#if destination !== 'paper' || libraryDraft && !review}
        <a href="/strategies">Back to Strategies</a>
      {:else}
      {#if activeStrategy}
        <p class="warning">This strategy already has an active run.</p>
      {:else if !canStartRun}
        <p class="warning">
          {#if overview.playback.status === 'exhausted'}The recording ended. {playbackInUse ? 'Close active runs, then restart playback.' : 'Restart playback before starting a run.'}
          {:else if overview.playback.status === 'interrupted'}Reconcile and resume an affected run before starting another run.
          {:else}Start the shared recording before starting a run.{/if}
        </p>
      {:else}
        <p class="muted">{draftSymbols.length > 1
          ? 'The starting allocation is split evenly across the selected stocks.'
          : 'Paper orders use simulated money. The run keeps these starting parameters.'}</p>
      {/if}
      <div class="actions">
        {#if libraryDraft}<a href="/strategies">Back to Strategies</a>
        {:else}<a href="/deploy" onclick={follow}>Back to Deploy</a>{/if}
        {#if replay}{@render playbackAction()}{/if}
        {#if activeStrategy}
          <a class="button" href={runPath(activeStrategy)} onclick={follow}>Open existing run</a>
        {:else}
          <button type="submit" disabled={!!busy || !canStartRun || !tariff}>Confirm paper deployment</button>
        {/if}
      </div>
      {/if}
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
              {@render metric('Charges', cash(run.chargesPaise))}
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
                {:else if closing}Square-off in progress. Remaining shares depend on available bids.{/if}
              </p>
            {/if}
            {#if reviewing}
              <p role="status" class:warning={changed}>
                {#if changed}Run activity changed. Review the updated orders, cash, and shares before confirming.
                {:else}Review the affected orders and shares. Cash stays reserved until cancellation is confirmed.
                  {review.action === 'squareOff' ? 'Shares may remain if bids lack liquidity.' : ''}{/if}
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
  {:else if view === 'orders'}
    <PaperOrderbook runs={[run]} scoped />
  {:else if view === 'stats'}
    {@const totalPnl = run.realizedPnlPaise + run.unrealizedPnlPaise}
    <div id="deployment-stats">
      <dl class="stats-kpis">
        <div><dt>Net P&L</dt><dd class:positive={totalPnl > 0} class:stats-loss={totalPnl < 0}>{cash(totalPnl)}</dd></div>
        {@render metric('Charges', cash(run.chargesPaise))}
        {@render metric('Max drawdown', 'Unavailable')}
        {@render metric('Realized P&L after charges', cash(run.realizedPnlPaise))}
        {@render metric('Filled orders', run.orders.filter(order => order.status === 'filled').length)}
      </dl>
      {@render softCloseResult(run)}
      <p class="card">Equity history is unavailable for this paper run.</p>
      <section class="card stats-card"><h2>Run metrics</h2><dl class="deploy-facts">
        {@render metric('Tariff', run.tariff ? tariffs[run.tariff] : 'Unavailable')}
        {@render metric('Current allocation', cash(run.allocationPaise))}
        {@render metric('Valuation as of', time(run.valuationTime))}
        {@render metric('Unrealized P&L', cash(run.unrealizedPnlPaise))}
        {@render metric('Orders placed', run.orders.length)}
        {@render metric('Open orders', pendingOrders(run).length)}
        {@render metric('Canceled orders', run.orders.filter(order => order.status === 'canceled').length)}
        {@render metric('Filled turnover before fees', cash(fills.reduce((total, { fill }) => total + fill.pricePaise * fill.shares, 0)))}
      </dl></section>
    </div>
  {:else}
    <div id="deployment-overview">
      <section class="card">
        <div class="card-head">
          <div><h2>Run status</h2><p>{activity(run)}</p></div>
          {@render statusPill(run)}
        </div>
        {@render issues(run)}
        <dl class="deploy-facts">
          {@render metric('Allocation', cash(run.allocationPaise))}
          {@render metric('Valuation as of', time(run.valuationTime))}
          {@render metric('Feed', feedLabels[run.feedStatus])}
          {@render metric('Tariff', run.tariff ? tariffs[run.tariff] : 'Unavailable')}
          {@render metric('Charges', cash(run.chargesPaise))}
          {@render metric('Net P&L', cash(run.realizedPnlPaise + run.unrealizedPnlPaise))}
          {@render metric('Position', `${run.positionShares} ${run.instrument} shares`)}
          {@render metric('Marked position value', run.valuationPricePaise === null ? 'Unavailable' : cash(run.valuationPricePaise * run.positionShares))}
          {@render metric('Open orders', pending.length)}
          {@render metric('Blocked cash', cash(run.blockedPaise))}
        </dl>
        <div class="deploy-actions">
          {#each pending as order (order.id)}
            <button class="action" type="button" disabled={!!busy} onclick={() => cancelOrder(run, order)}>Cancel order #{order.id}</button>
          {/each}
          {#if run.status === 'running' && !needsFeedReview(run)}
            <button class="action" type="button" disabled={!!busy} onclick={() => runAction(run, 'pause')}>Pause</button>
          {/if}
          {#if isActive(run) && run.feedStatus === 'interrupted'}
            <button class="action" type="button" disabled={!!busy} onclick={() => runAction(run, 'reconcile')}>Reconcile feed gap</button>
          {:else if isActive(run) && (run.status === 'closing' || run.buildAvailable !== false) && (run.feedStatus === 'awaitingReview' || run.status === 'paused' && ['available', 'waitingForMarket', 'waitingForData'].includes(run.feedStatus))}
            <button class="action primary" type="button" disabled={!!busy} onclick={() => {
              if (run.feedStatus === 'awaitingReview') resumeDialog?.showModal()
              else void runAction(run, 'resume')
            }}>{run.feedStatus === 'awaitingReview' ? 'Review and resume' : 'Resume'}</button>
            <dialog class="card deploy-confirm" bind:this={resumeDialog} aria-labelledby="resume-title" onclose={() => {
              if (resumeDialog?.returnValue === 'resume') void runAction(run, 'resume')
              if (resumeDialog) resumeDialog.returnValue = ''
            }}>
              <form method="dialog">
                <h2 id="resume-title">Resume after feed review?</h2>
                <p>Review reconciliation activity and affected orders first. Resuming does not place orders from missed signals.</p>
                <div class="deploy-actions"><button class="action" value="cancel">Back</button><button class="action primary" value="resume">Resume</button></div>
              </form>
            </dialog>
          {/if}
          {#if canClose(run, 'softClose') && run.status !== 'closing'}
            <a class="action" href={`${runPath(run)}/close?action=softClose`} onclick={follow}>Soft close</a>
          {/if}
          {#if canClose(run, 'squareOff')}
            <a class="action" href={`${runPath(run)}/close?action=squareOff`} onclick={follow}>Square off</a>
          {/if}
          {#if run.status === 'closing' || !isActive(run)}
            <a class="action" href={`${runPath(run)}/close`} onclick={follow}>{run.status === 'closing' ? 'Review close progress' : 'View close result'}</a>
          {/if}
        </div>
      </section>
      <section class="card">
        <h2>Open orders</h2>
        {#if pending.length}
          <ul class="deploy-open-orders">
            {#each pending as order (order.id)}
              <li><a href={`${runPath(run)}?view=orders#paper-order-${order.id}`}>#{order.id} · {readable(order.side)} {order.requestedShares} {run.instrument}</a>
                <span class="pill dot blue">{order.filledShares ? 'Partially filled' : 'Open'}</span>
                {#if order.filledShares}<small>{order.filledShares} filled</small>{/if}
              </li>
            {/each}
          </ul>
        {:else}<p>No open orders for this run.</p>{/if}
      </section>
      {#if run.poolMembers && run.poolMembers.length > 1}
        <nav class="card body" aria-label="Deployment stocks">
          <span class="muted">Deployment #{run.poolRunId}:</span>
          {#each run.poolMembers as member (member.id)}
            {#if member.id === run.id}
              <strong aria-current="page">{member.instrument}</strong>
            {:else}
              <a class="text-action" href={runPath(member)} onclick={follow}>{member.instrument}</a>
            {/if}
          {/each}
        </nav>
      {/if}
      <details class="card run-diagnostics" bind:open={diagnosticsOpen}>
        <summary>Recorded activity, fills and settings</summary>
        <p>{run.feedRevision}</p>
        <div class="run-columns">
          <div>
            <section class="panel">
              <header class="panel-heading"><h2>Fills</h2></header>
              {#if fills.length}
                <ul class="rows">
                  {#each fills as { order, fill }}
                    <li class="row">
                      <div>
                        <h3>{readable(order.side)} {fill.shares} {run.instrument} at {cash(fill.pricePaise)}</h3>
                        <p class="muted">{time(fill.quoteTime)} · Charges {cash(fill.chargesPaise)} · <a href={`${runPath(run)}?view=orders#paper-order-${order.id}`}>Order #{order.id}</a></p>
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
                <div class="body"><h3>{run.instrument} · {run.positionShares} shares</h3><p class="muted">Marked value {run.valuationPricePaise === null ? 'Unavailable' : cash(run.positionShares * run.valuationPricePaise)} · Last usable bid {run.valuationPricePaise === null ? 'Unavailable' : cash(run.valuationPricePaise)}</p></div>
              {:else}<p class="body muted">No shares held.</p>{/if}
              {@render softCloseResult(run)}
            </section>
            <section class="panel">
              <header class="panel-heading"><h2>Effective settings</h2></header>
              <dl class="body value-list">
                {@render metric('Strategy version', strategies[run.strategy] ?? run.strategy)}
                {#if run.deployment}
                  {@render metric('Build', run.deployment.build.slice(0, 12))}
                  {@render metric('Order type', orderTypes[run.deployment.execution.type])}
                {/if}
                {#if entryThresholds[run.strategy] !== undefined}
                {@render metric('Entry', `Up to ${run.requestedShares} shares at ${cash(run.deployment?.parameters.entryCeilingPaise ?? entryThresholds[run.strategy])} or lower on an entry frame`)}
                {:else}
                  {@render metric('Requested shares', String(run.requestedShares))}
                  {#each Object.entries(run.deployment?.parameters ?? {}) as [key, value]}
                    {@render metric(readable(key), String(value))}
                  {/each}
                {/if}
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
      </details>
    </div>
  {/if}
{:else if !accountPage && selectedId && refreshing}
  <p role="status" class="muted">Loading paper run…</p>
{:else if !accountPage}
  <header class="page-heading"><h1 tabindex="-1" bind:this={heading}>Paper page unavailable</h1></header>
  <p>{selectedId ? `Run #${selectedId} could not be found.` : 'This page could not be found.'} <a href="/deploy" onclick={follow}>Back to Deploy</a></p>
{:else if view === 'orders'}
  <PaperOrderbook {runs} />
  {@render olderRunsControl()}
{:else}
    <section class="card" id="paper-account">
      <div class="paper-account-heading">
        <h2>Paper account</h2>
        <div class="deploy-actions">
          <a class="action primary" href="/strategies">Choose a strategy</a>
          <button class="action" type="button" disabled={!!busy || !running} onclick={() => {
            if (!pauseDialog) return
            pauseDialog.returnValue = 'cancel'
            pauseDialog.showModal()
          }}>Pause all</button>
        </div>
      </div>
      <dl class="deploy-facts">
        {@render metric('Cash', cash(overview.account.cashPaise))}
        {@render metric('Tariff', overview.account.tariff ? tariffs[overview.account.tariff] : 'Not set')}
        {@render metric('Blocked cash', cash(overview.account.blockedPaise))}
        {@render metric('Available cash', cash(overview.account.availablePaise))}
        {@render metric('Recorded feed', playbackLabels[overview.playback.status])}
        {@render metric('Last recorded quote', time(overview.playback.latestQuoteTime))}
      </dl>
      <p class="muted">Simulated balance: net sale proceeds are available immediately. Broker settlement delays are not modeled.</p>
      <details class="feed-controls">
        <summary>Replay testing and feed controls</summary>
        {#if recoveryRun}
          <p><a class="text-action" href={runPath(recoveryRun)} onclick={follow}>Open run #{recoveryRun.id}</a> to {recoveryRun.feedStatus === 'interrupted' ? 'reconcile its feed gap' : 'review reconciliation and resume'}.</p>
        {/if}
        <p>{overview.playback.cursor} of {overview.playback.frameCount} recorded frames processed.
          {#if overview.playback.status === 'exhausted' && playbackInUse}Close active runs before restarting playback.{/if}
        </p>
        <div class="deploy-actions">
          {@render playbackAction()}
          <button class="action" type="button" disabled={!!busy || refreshing} onclick={refresh}>Refresh account</button>
        </div>
      </details>
    </section>
    <div class="run-summary" aria-label="Paper run counts">
      {#each runFilters as filter (filter)}
        <button class="status-metric" type="button" aria-pressed={appliedFilter === filter} onclick={() => { runFilter = filter }}>
          <span>{filter === 'All deployments' && olderBefore != null ? 'All shown' : filter}</span><strong>{runs.filter(run => matches(run, filter)).length}</strong>
        </button>
      {/each}
    </div>
    {@render runTable(appliedFilter === 'All deployments' && olderBefore != null ? 'Deployments shown' : appliedFilter, visibleRuns)}
    {#if appliedFilter === 'Completed' || appliedFilter === 'All deployments'}
      {@render olderRunsControl()}
    {/if}
    {#if otherRetained.length}
      <section id="retained-runs" aria-label="Retained positions">
        <h2>Retained positions</h2>
        {@render runTable('Retained positions', otherRetained)}
      </section>
    {/if}
  <dialog class="card deploy-confirm" bind:this={pauseDialog} aria-labelledby="pause-title" onclose={() => {
    if (pauseDialog?.returnValue === 'pause') void pauseAll()
  }}>
    <form method="dialog">
      <h2 id="pause-title">Pause all paper runs?</h2>
      <p>Pausing stops new strategy orders. Existing orders can still fill and retain their cash reservations.</p>
      <div class="deploy-actions"><button class="action" value="cancel">Back</button><button class="action primary" value="pause">Pause all</button></div>
    </form>
  </dialog>
{/if}
{/snippet}

{#if accountPage || selected && !closePage}
  <div id="deploy-view" role="tabpanel" aria-labelledby={`deploy-tab-${view}`} tabindex="0">
    {@render pageContent()}
  </div>
{:else}
  {@render pageContent()}
{/if}
</div>

<style>
  .page-heading, .actions, .paper-feedback, .row, .review-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 12px;
  }

  .review-actions { justify-content: space-between; }
  .positive { color: var(--green-text); }
  .body { padding: 9px 12px; }
  .panel-heading { padding: 7px 12px; }
  .rows { list-style: none; margin: 0; padding: 0; }
  .rows > li + li, .soft-snapshot, #run-allocation { border-top: 1px solid var(--grid); }
  .row { padding: 9px 12px; align-items: start; overflow-wrap: anywhere; }
  .run-columns, .run-columns > div { display: grid; gap: 8px; align-items: start; min-width: 0; }
  .run-columns { grid-template-columns: repeat(2, minmax(0, 1fr)); margin-block: 12px; }
  .feed-controls { margin-top: 12px; }
  .feed-controls p { margin: 6px 0; }
  summary { cursor: pointer; }
  #paper-activity { scroll-margin-top: 12px; }
  #paper-activity:target { outline: 2px solid var(--accent); }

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
  .close-group h2 { margin-bottom: 4px; font-size: 17px; }
  .value-list, .fields { display: grid; gap: 4px; }
  .value-list div { display: grid; grid-template-columns: minmax(108px, .8fr) minmax(0, 1.2fr); gap: 8px; align-items: baseline; }
  .value-list dd { font-size: 14px; overflow-wrap: anywhere; }
  .fields { grid-template-columns: repeat(auto-fit, minmax(min(100%, 145px), 1fr)); align-items: end; gap: 8px; }
  .fields + .value-list { margin-top: 8px; }
  .destination-field, .fields label { display: grid; gap: 4px; font-size: 13px; color: var(--quiet); }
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

  @media (max-width: 740px) {
    .run-columns, .start-grid, .close-grid { grid-template-columns: minmax(0, 1fr); }
    .start-allocation, .close-group + .close-group + .close-group { border-inline-start: 0; border-top: 1px solid var(--grid); }
  }

</style>
