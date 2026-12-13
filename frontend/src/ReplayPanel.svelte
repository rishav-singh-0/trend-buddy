<script lang="ts">
  import { onMount } from 'svelte'
  import CandleChart, { type CandleMarker } from './CandleChart.svelte'
  import EquityChart from './EquityChart.svelte'
  import ReplayPresets from './ReplayPresets.svelte'
  import { loadSnapshot, replaySelectionIssue, marketDate, marketDateRange, marketDateTime, marketTime, SECONDS_PER_MINUTE, type Candle, type Snapshot, type SnapshotCatalogEntry, type SnapshotState } from './market-data'

  import {
    costModelLabel, costProfileLabel, sideCharges, summarizeReplay, brokerMetricsLimitation, tariffBrokerName,
    type CostProfile, type ReplayResult, type TradeCounts,
  } from './replay-comparison'
  import { compiledBuildLabel, fetchCompiledBuilds, validateLookbacks, type CompiledBuild } from './replay-settings'

  type Side = 'buy' | 'sell'
  const intentLabels = {
    queued: 'Queued for the next scheduled open',
    submitted: 'Submitted to the simulator',
    missingOpen: 'Unfilled because the scheduled open is missing',
    insufficientCash: 'Unfilled because buying power is insufficient',
    canceledAtCutoff: 'Canceled at the end of replay',
    liquidatingAtCutoff: 'Submitted for end-of-replay square-off',
  }
  const chargeComponents = [
    ['brokeragePaise', 'Brokerage'],
    ['sttPaise', 'Securities transaction tax'],
    ['exchangePaise', 'Exchange fees'],
    ['ipftPaise', 'Investor Protection Fund Trust (IPFT)'],
    ['sebiPaise', 'SEBI fees'],
    ['gstPaise', 'GST on trading fees'],
    ['stampDutyPaise', 'Stamp duty'],
    ['dpPaise', 'Depository charge including GST'],
  ] as const
  type ChargeBreakdown = Partial<Record<(typeof chargeComponents)[number][0], number>>
  type ReplayEvent =
    | { type: 'hold'; fastPaise: number; slowPaise: number; reason: string }
    | { type: 'skipped'; requiredCandles: number; consecutiveCandles: number; reason: string }
    | { type: 'signal'; side: Side; fastPaise: number; slowPaise: number }
    | { type: 'intent'; orderId: string; side: Side; status: keyof typeof intentLabels }
    | { type: 'openingMissed'; orderId: string; scheduledOpenTime: number }
    | { type: 'fill'; orderId: string; side: Side; shares: number; pricePaise: number; chargesPaise: number; chargeBreakdown?: ChargeBreakdown; slippagePaise: number; executionCandleTime: number; cutoff: boolean }
  type ReplayCandle = { time: number; openPaise: number; highPaise: number; lowPaise: number; closePaise: number; volume: number }
  type StockSelection = { symbol: string; revision: string }
  type ReplayFrame = {
    time: number
    candle: ReplayCandle | null
    events: ReplayEvent[]
    cashPaise: number
    spendableCashPaise: number
    shares: number
    equityPaise: number
    stockPool?: {
      stocks: { symbol: string; candle: ReplayCandle | null; shares: number }[]
      events: (ReplayEvent & { symbol: string })[]
    }
  }
  type Replay = Omit<ReplayResult, 'frames'> & { frames: ReplayFrame[] }
  type Record = { key: string; time: number; event: ReplayEvent; symbol?: string }

  let {
    mode = 'inspector',
    onSignedOut,
    onCheckSession,
  }: {
    mode?: 'setup' | 'inspector'
    onSignedOut?: () => void
    onCheckSession?: () => Promise<void>
  } = $props()

  const params = new URLSearchParams(location.search)
  const requestedId = Number(params.get('run'))
  const exactRun = Number.isSafeInteger(requestedId) && requestedId > 0
  const originId = Number(params.get('from'))
  const hasOrigin = exactRun && Number.isSafeInteger(originId) && originId > 0 && originId !== requestedId
  const setupPath = '/backtests/setup'
  const draftRevision = params.get('revision')
  const draftDate = params.get('sessionDate')
  const draftEndDate = params.get('endSessionDate') ?? undefined
  const draftSymbol = params.get('symbol')
  const draftWorkerChecksum = params.get('workerChecksum')
  const parsedProfileId = Number(params.get('costProfileId'))
  const draftProfileId = params.has('costProfileId') && Number.isSafeInteger(parsedProfileId) && (parsedProfileId >= -2)
    ? parsedProfileId : undefined
  const hasDraftSelection = draftRevision !== null || draftDate !== null || draftSymbol !== null

  function replayPath(id: number, from?: number) {
    return `/replay?run=${id}${from && from !== id ? `&from=${from}` : ''}`
  }

  const timeframes = [
    [60, '1m', '1 minute'], [300, '5m', '5 minutes'], [900, '15m', '15 minutes'],
    [3600, '1h', '1 hour'], [86400, '1D', '1 day'], [604800, '1W', '1 week'],
  ] as const
  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })
  const percent = new Intl.NumberFormat('en-IN', { style: 'percent', maximumFractionDigits: 2 })
  const quantity = new Intl.NumberFormat('en-IN')

  let replay = $state.raw<Replay>()
  let cursor = $state(0)
  let selectedKey = $state('')
  let chartStock = $state('')
  let timeframe = $state<number>(SECONDS_PER_MINUTE)
  let speed = $state(1)
  let fastPeriod = $state<number | undefined>(2)
  let slowPeriod = $state<number | undefined>(5)
  let playing = $state(false)
  let pending = $state<'load' | 'start' | 'advance'>('load')
  let busy = $state(true)
  let failure = $state('')
  let request: AbortController | undefined
  let timer: ReturnType<typeof setTimeout> | undefined
  let stream: EventSource | undefined
  let streamCursor = 0
  let reconnecting = $state(false)
  let showPerformance = $state(false)
  let refreshOnIdle = false

  let frames = $derived(replay?.frames.slice(0, cursor) ?? [])
  let currentFrame = $derived(frames.at(-1))
  let scheduledTimes = $derived(replay?.calendarId
    ? [...new Set(frames.map(({ time }) => bucket(time - SECONDS_PER_MINUTE, timeframe, startTime)))]
    : undefined)
  let chartFrames = $derived(replay?.stockPool ? frames.map((frame) => ({
    ...frame, candle: candleForStock(frame, chartStock),
  })) : frames)
  let replayGaps = $derived(gapsFor(chartFrames))

  function gapsFor(input: { time: number; candle: ReplayCandle | null }[]) {
    const gaps: Snapshot['gaps'] = []
    for (const { time, candle } of input) {
      if (candle) continue
      const missing = time - SECONDS_PER_MINUTE
      const prior = gaps.at(-1)
      if (prior && prior.last + SECONDS_PER_MINUTE === missing) {
        prior.last = missing
        prior.count++
      } else gaps.push({ first: missing, last: missing, count: 1 })
    }
    return gaps
  }

  function candleForStock(frame: ReplayFrame, symbol?: string) {
    return frame.stockPool ? frame.stockPool.stocks.find((stock) => stock.symbol === symbol)?.candle ?? null : frame.candle
  }

  let records = $derived(frames.flatMap((frame) => (frame.stockPool?.events ?? frame.events).map((event, index): Record => ({
    key: `${frame.time}-${index}`, time: frame.time, event,
    symbol: 'symbol' in event ? event.symbol : undefined,
  }))))
  let selected = $derived(records.find((record) => record.key === selectedKey) ?? records.at(-1))
  let startTime = $derived(replay ? Date.parse(replay.startTime ?? `${replay.sessionDate}T09:15:00+05:30`) / 1000 : 0)
  let endTime = $derived(replay?.endTime ? Date.parse(replay.endTime) / 1000
    : startTime + (replay?.totalSteps ?? 0) * SECONDS_PER_MINUTE)
  let replayTitle = $derived(replay?.stockPool ? `${replay.stockPool.map(({ symbol }) => symbol).join(', ')} replay` : replay?.symbol ? `${replay.symbol === 'INFY' ? 'Infosys' : replay.symbol} replay` : 'Saved replay')
  let candles = $derived(aggregate(chartFrames, timeframe, startTime))
  let lastCandle = $derived(candles.at(-1))
  let fromTime = $derived(bucket(startTime, timeframe, startTime))
  let throughTime = $derived(currentFrame ? bucket(currentFrame.time - SECONDS_PER_MINUTE, timeframe, startTime) : undefined)
  let partial = $derived(Boolean(lastCandle && currentFrame && timeframe > SECONDS_PER_MINUTE
    && lastCandle.time === throughTime && (
      timeframe === 604800 ||
      currentFrame.time < Math.min(lastCandle.time + timeframe, endTime)
    )))
  let equity = $derived(currentFrame?.equityPaise ?? replay?.initialCashPaise ?? 0)
  let markers = $derived(chartMarkers(records.filter(({ symbol }) => !symbol || symbol === chartStock), selected?.key, timeframe, startTime))
  let canCommit = $derived(Boolean(replay && !replay.resumeIssue && replay.cursor < replay.totalSteps))
  let canAdvance = $derived(Boolean(replay && (cursor < replay.cursor || canCommit)))
  let end = $derived(Boolean(replay?.status === 'completed' && cursor === replay.cursor))
  let savedPerformance = $derived(replay?.status === 'completed' ? summarizeReplay(replay) : undefined)
  let closingFrames = $derived(frames.filter((frame) => frame.candle || frame.stockPool?.stocks.some(({ candle }) => candle)))
  let fills = $derived(records.filter(({ event }) => event.type === 'fill').length)
  let selectedFrame = $derived(frames.find((frame) => frame.time === selected?.time))
  let selectedCandle = $derived(selectedFrame && candleForStock(selectedFrame, selected?.symbol))
  let selectedOrderId = $derived(selected && 'orderId' in selected.event
    ? selected.event.orderId : undefined)
  let orderTrace = $derived(selectedOrderId ? records.filter(({ event }) =>
    'orderId' in event && event.orderId === selectedOrderId) : [])
  let originatingOrder = $derived(orderTrace.find(({ event }) =>
    event.type === 'intent' && event.status !== 'submitted' && event.status !== 'liquidatingAtCutoff'))
  let originatingSignal = $derived(originatingOrder && records.find(({ event, time, symbol }) =>
    event.type === 'signal' && time === originatingOrder?.time && symbol === originatingOrder?.symbol))
  let validPeriods = $derived(validateLookbacks(fastPeriod, slowPeriod))

  let coverage = $state<SnapshotState>({ kind: 'loading' })
  let selectedSnapshot = $derived(coverage.kind === 'ready' ? coverage.snapshot : undefined)
  let firstSession = $state('')
  let lastSession = $state('')
  let sessionDates = $derived(selectedSnapshot
    ? selectedSnapshot.range?.days.filter(({ startsAt }) => startsAt !== null).map(({ sessionDate }) => sessionDate)
      ?? [selectedSnapshot.sessionDate]
    : [])
  let chosenDates = $derived(sessionDates.filter((date) => date >= firstSession && date <= lastSession))
  // Replay cursors are stored as signed 16-bit minute counts.
  const maxSessions = Math.floor(32_767 / 375)
  let chosenSessions = $state.raw<Snapshot[]>([])
  let rangeIssue = $state('')
  let rangeReady = $derived(chosenDates.length > 0 && chosenDates.length === chosenSessions.length
    && chosenDates.every((date, index) => chosenSessions[index].sessionDate === date
      && chosenSessions[index].revision === selectedSnapshot?.revision))
  let observedCount = $derived(chosenSessions.reduce((total, session) => total + session.observedCount, 0))
  let expectedCount = $derived(chosenSessions.reduce((total, session) => total + session.expectedCount, 0))
  let dateIssue = $derived(!selectedSnapshot ? ''
    : chosenDates.length === 0 ? 'Choose the start and end dates.'
    : chosenDates.length > maxSessions ? `Choose up to ${maxSessions} regular sessions per backtest.`
    : rangeIssue)
  let selectionIssue = $derived(
    dateIssue || (!selectedSnapshot ? ''
      : !rangeReady ? 'Checking candle coverage…'
      : chosenSessions.length === 1 ? replaySelectionIssue(chosenSessions[0])
      : observedCount === 0 ? 'This range has no candles. Choose another range or revision.' : '')
  )
  let catalog = $state.raw<SnapshotCatalogEntry[]>([])
  let catalogLoading = $state(true)
  let catalogFailure = $state('')
  let additional = $state.raw<StockSelection[]>(params.getAll('stock').flatMap((entry) => {
    const split = entry.lastIndexOf(':')
    const symbol = entry.slice(0, split)
    const revision = entry.slice(split + 1)
    return split > 0 && /^[0-9a-f]{64}$/i.test(revision) ? [{ symbol, revision }] : []
  }).filter(({ symbol }, index, stocks) => stocks.findIndex((stock) => stock.symbol === symbol) === index))
  let nextRevision = $state('')
  let additionalCoverage = $state.raw<{ stock: StockSelection; observedCount?: number; error?: string }[]>([])
  let poolReady = $derived(additional.length === additionalCoverage.length
    && additional.every((stock, index) => additionalCoverage[index]?.stock === stock && !additionalCoverage[index].error))
  let availableStocks = $derived(catalog.filter((entry) =>
    entry.symbol !== setupSelection?.symbol
    && !additional.some(({ symbol }) => entry.symbol === symbol)
    && (chosenDates.length < 2 || Boolean(entry.sessionDates?.length))
    && chosenDates.every((date) => catalogCovers(entry, date))
  ))

  function catalogCovers(entry: SnapshotCatalogEntry, date: string) {
    return entry.sessionDates?.includes(date) ?? (date >= entry.firstDate && date <= entry.lastDate)
  }

  async function loadCatalog(signal: AbortSignal) {
    try {
      const response = await fetch('/api/market-data/snapshots', { signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) throw new Error('The snapshot catalog is unavailable.')
      const entries: SnapshotCatalogEntry[] = await response.json()
      if (!signal.aborted) catalog = entries
    } catch {
      if (!signal.aborted) catalogFailure = 'The snapshot catalog is unavailable.'
    } finally {
      if (!signal.aborted) catalogLoading = false
    }
  }

  function selectedWindows(snapshot: Snapshot, firstDate: string, lastDate: string) {
    return snapshot.range?.days.filter(({ sessionDate, startsAt }) =>
      startsAt !== null && sessionDate >= firstDate && sessionDate <= lastDate)
      ?? [{
        sessionDate: snapshot.sessionDate,
        startsAt: `${snapshot.sessionDate}T03:45:00Z`,
        endsAt: `${snapshot.sessionDate}T10:00:00Z`,
      }]
  }

  async function checkStock(signal: AbortSignal, stock: StockSelection, sessions: Snapshot[]) {
    try {
      const states = await Promise.all(sessions.map(({ sessionDate }) => loadSnapshot(signal, stock.revision, sessionDate)))
      const firstDate = sessions[0].sessionDate
      const lastDate = sessions[sessions.length - 1].sessionDate
      const expectedWindows = selectedWindows(sessions[0], firstDate, lastDate)
      const mismatch = { stock, error: 'Choose a revision with the same selected NSE session windows.' }
      let observedCount = 0
      for (const [index, state] of states.entries()) {
        if (state.kind === 'signed-out') onSignedOut?.()
        if (state.kind !== 'ready') return { stock, error: 'Choose a revision covering the selected sessions.' }
        const snapshot = state.snapshot
        if (snapshot.symbol !== stock.symbol || snapshot.currency !== 'INR'
          || snapshot.expectedCount !== sessions[index].expectedCount) return mismatch
        if (index === 0) {
          const windows = selectedWindows(snapshot, firstDate, lastDate)
          if (windows.length !== expectedWindows.length || windows.some(({ sessionDate, startsAt, endsAt }, i) =>
            sessionDate !== expectedWindows[i].sessionDate || startsAt !== expectedWindows[i].startsAt
            || endsAt !== expectedWindows[i].endsAt)) return mismatch
        }
        observedCount += snapshot.observedCount
      }
      return observedCount ? { stock, observedCount } : { stock, error: 'This revision has no candles in the selected range.' }
    } catch {
      return { stock, error: 'The snapshot coverage could not load.' }
    }
  }

  $effect(() => {
    const primary = selectedSnapshot
    const sessions = chosenSessions
    const stocks = additional
    additionalCoverage = []
    if (!primary || !rangeReady || !stocks.length) return
    const controller = new AbortController()
    void Promise.all(stocks.map((stock) => checkStock(controller.signal, stock, sessions)))
      .then((checked) => { if (!controller.signal.aborted) additionalCoverage = checked })
    return () => controller.abort()
  })

  function addStock() {
    const entry = availableStocks.find(({ revision }) => revision === nextRevision)
    if (!entry) return
    if (setupSelection?.revision) {
      additional = [...additional, { symbol: entry.symbol, revision: entry.revision }]
    } else {
      const date = entry.sessionDates?.at(-1) ?? entry.lastDate
      selectedInput = { symbol: entry.symbol, revision: entry.revision, sessionDate: date }
      firstSession = date
      lastSession = date
      coverage = { kind: 'loading' }
    }
    nextRevision = ''
  }

  let selectedInput = $state<{ revision: string; sessionDate: string; endSessionDate?: string; symbol: string } | null>()
  let setupSelection = $derived.by(() => {
    if (selectedInput !== undefined) return selectedInput
    if (hasDraftSelection) return { revision: draftRevision, sessionDate: draftDate, endSessionDate: draftEndDate, symbol: draftSymbol }
    if (exactRun) return replay && { revision: replay.revision, sessionDate: replay.sessionDate, endSessionDate: replay.endSessionDate, symbol: replay.symbol }
  })
  let primaryCatalogEntry = $derived(catalog.find(({ revision }) => revision === setupSelection?.revision))
  let dateOptions = $derived(sessionDates.length && selectedSnapshot?.range
    ? sessionDates : primaryCatalogEntry?.sessionDates ?? [])

  function removeFirstStock() {
    const [first, ...rest] = additional
    const start = firstSession || setupSelection?.sessionDate
    const end = lastSession || setupSelection?.endSessionDate
    selectedInput = first && start ? { ...first, sessionDate: start, endSessionDate: end } : null
    additional = rest
    if (!selectedInput) {
      firstSession = ''
      lastSession = ''
    }
    nextRevision = ''
    coverage = { kind: 'loading' }
  }

  function chooseStartDate(date: string) {
    if (lastSession < date || !dateOptions.includes(lastSession)) lastSession = date
    firstSession = date
    if (coverage.kind !== 'ready' && setupSelection?.revision && setupSelection.symbol) {
      selectedInput = { revision: setupSelection.revision, symbol: setupSelection.symbol, sessionDate: date, endSessionDate: lastSession }
    }
  }

  function chooseArchiveDate(entry: SnapshotCatalogEntry, sessionDate: string) {
    if (!sessionDate || !catalogCovers(entry, sessionDate) || sessionDate === setupSelection?.sessionDate) return
    selectedInput = { revision: entry.revision, symbol: entry.symbol, sessionDate }
    firstSession = sessionDate
    lastSession = sessionDate
    nextRevision = ''
    coverage = { kind: 'loading' }
  }
  let compiledBuilds = $state.raw<CompiledBuild[]>()
  let buildIssue = $state('')
  let selectedWorkerChecksum = $state(draftWorkerChecksum ?? '')
  let activeBuild = $derived(compiledBuilds?.find(({ workerChecksum }) => workerChecksum === selectedWorkerChecksum)
    ?? (!selectedWorkerChecksum ? compiledBuilds?.[0] : undefined))
  let missingBuild = $derived(Boolean(compiledBuilds && selectedWorkerChecksum && !activeBuild))

  let setupCash = $derived(inr(replay?.initialCashPaise ?? 1_000_000))
  const profilesEndpoint = '/api/replays/cost-profiles'
  let profiles = $state<CostProfile[]>([])
  let profileId = $state(draftProfileId ?? 0)
  let activeProfile = $derived(profiles.find(({ id }) => id === profileId)
    ?? (replay?.costProfile?.id === profileId ? replay.costProfile : undefined))
  let profileName = $state('')
  let profileBuyCharge = $state<number | undefined>(0)
  let profileSellCharge = $state<number | undefined>(0)
  let profileSlippage = $state<number | undefined>(0)
  let profileIssue = $state('')
  let savingProfile = $state(false)
  let profileRequest: AbortController | undefined
  let profileReady = $derived(profileId === 0 || Boolean(activeProfile))
  let setupCostLabel = $derived(profileReady ? costProfileLabel(activeProfile) : `Unavailable profile (#${profileId})`)
  let setupSlippage = $derived(profileId === 0 ? 0 : activeProfile?.slippagePaise)

  function setupDraft() {
    const draft = new URLSearchParams({
      fast: fastPeriod?.toString() ?? '',
      slow: slowPeriod?.toString() ?? '',
      costProfileId: String(profileId),
    })
    if (activeBuild || selectedWorkerChecksum) draft.set('workerChecksum', activeBuild?.workerChecksum ?? selectedWorkerChecksum)
    if (exactRun) draft.set('run', String(requestedId))
    return draft
  }

  let coveragePath = $derived.by(() => {
    const draft = setupDraft()
    const revision = setupSelection?.revision
    const start = firstSession || setupSelection?.sessionDate
    const end = lastSession || setupSelection?.endSessionDate
    const symbol = selectedSnapshot?.symbol ?? setupSelection?.symbol
    if (revision) draft.set('revision', revision)
    if (symbol) draft.set('symbol', symbol)
    if (start) draft.set('sessionDate', start)
    if (end && end !== start) draft.set('endSessionDate', end)
    for (const stock of additional) draft.append('stock', `${stock.symbol}:${stock.revision}`)
    const search = new URLSearchParams({ return: 'backtest-setup', setupDraft: draft.toString() })
    if (revision) search.set('revision', revision)
    if (start) search.set('sessionDate', start)
    return `/market-data?${search}`
  })

  function useDraftPeriods() {
    for (const name of ['fast', 'slow'] as const) {
      const value = params.get(name)
      if (value === null) continue
      const period = value && Number.isInteger(Number(value)) ? Number(value) : undefined
      if (name === 'fast') fastPeriod = period
      else slowPeriod = period
    }
  }

  function inr(paise: number | undefined) {
    return paise === undefined ? 'Unavailable' : money.format(paise / 100)
  }

  function rate(value: number | undefined) {
    return value === undefined ? 'Unavailable' : percent.format(value)
  }

  function wins(counts: TradeCounts | undefined) {
    if (!counts) return 'Unavailable'
    return `${counts.wins} of ${counts.closed} (${counts.closed ? rate(counts.wins / counts.closed) : 'win rate unavailable'})`
  }

  function sideLabel(side: Side) {
    return side === 'buy' ? 'Buy' : 'Sell'
  }

  function recordTime(time: number) {
    return replay?.calendarId ? marketDateTime(time) : `${marketTime(time)} IST`
  }

  function eventTime(event: ReplayEvent, frameTime: number) {
    if (event.type === 'openingMissed') return event.scheduledOpenTime
    if (event.type === 'fill' && !event.cutoff) return event.executionCandleTime
    return frameTime
  }

  function eventLabel(event: ReplayEvent) {
    switch (event.type) {
      case 'hold': return 'Hold'
      case 'skipped': return 'Skipped evaluation'
      case 'signal': return sideLabel(event.side)
      case 'openingMissed': return 'Opening candle missing'
      case 'intent': return `${sideLabel(event.side)} order`
      case 'fill': return event.cutoff ? 'End-of-replay square-off' : `${sideLabel(event.side)} fill`
    }
  }

  function bucket(time: number, interval: number, open: number) {
    const indiaOffset = 19_800
    const mondayAnchor = -3 * 86_400 - indiaOffset
    const anchor = interval === 604800 ? mondayAnchor : interval === 86400 ? -indiaOffset : open
    return anchor + Math.floor((time - anchor) / interval) * interval
  }

  function aggregate(points: ReplayFrame[], interval: number, open: number) {
    const result: Candle[] = []
    for (const { candle } of points) {
      if (!candle) continue
      const time = bucket(candle.time, interval, open)
      const last = result.at(-1)
      if (last?.time === time) {
        last.high = Math.max(last.high, candle.highPaise / 100)
        last.low = Math.min(last.low, candle.lowPaise / 100)
        last.close = candle.closePaise / 100
        last.volume += candle.volume
      } else {
        result.push({
          time, open: candle.openPaise / 100, high: candle.highPaise / 100,
          low: candle.lowPaise / 100, close: candle.closePaise / 100, volume: candle.volume,
        })
      }
    }
    return result
  }

  function chartMarkers(events: Record[], active: string | undefined, interval: number, open: number) {
    const aligned = new Map<number, CandleMarker>()
    for (const { key, time, event } of events) {
      // Use the execution candle once it has closed. At the opening fill,
      // the closed prefix ends at the previous candle.
      const candleTime = event.type === 'fill' && (event.cutoff || event.executionCandleTime < (currentFrame?.time ?? 0))
        ? event.executionCandleTime : time - SECONDS_PER_MINUTE
      const point = bucket(candleTime, interval, open)
      const previous = aligned.get(point)
      if (previous?.key === active || (key !== active && previous?.text === 'F' && event.type !== 'fill')) continue
      const color = key === active ? '#2356bf' : event.type === 'skipped' ? '#80520c' : '#526176'
      const label = eventLabel(event)
      aligned.set(point, {
        key, time: point, color, selected: key === active, label: `${recordTime(eventTime(event, time))} · ${label}`,
        text: event.type === 'skipped' ? '!' : event.type === 'fill' ? 'F' : label[0],
      })
    }
    return [...aligned.values()].sort((first, second) => first.time - second.time)
  }

  function showCursor(position: number, eventKey = '') {
    cursor = position
    selectedKey = eventKey
  }

  function applyReplay(next: Replay, follow: boolean) {
    const changed = replay?.id !== next.id
    if (changed) {
      closeStream()
      fastPeriod = next.config.fastPeriod
      slowPeriod = next.config.slowPeriod
      chartStock = next.stockPool?.[0].symbol ?? ''
      if (mode === 'setup') {
        if (!hasDraftSelection) {
          additional = next.stockPool?.slice(1).map(({ symbol, revision }) => ({ symbol, revision })) ?? []
        }
        selectedWorkerChecksum = draftWorkerChecksum ?? next.compiledBuild?.workerChecksum ?? ''
        profileId = draftProfileId ?? next.costProfile?.id ?? 0
      }
    }
    const followProgress = follow || cursor === replay?.cursor
    replay = next
    if (changed || follow) showCursor(next.cursor)
    else if (followProgress) cursor = next.cursor
    else if (cursor > next.cursor) showCursor(next.cursor)
  }

  async function query(kind: typeof pending, endpoint: string, init?: RequestInit, follow = true) {
    if (busy && request) return false
    const controller = new AbortController()
    request = controller
    busy = true
    pending = kind
    if (follow) failure = ''
    try {
      const response = await fetch(endpoint, { cache: 'no-store', ...init, signal: controller.signal })
      if (response.status === 401) {
        onSignedOut?.()
        throw new Error('Your sign-in expired.')
      }
      if (response.status === 404 && kind === 'load' && endpoint === '/api/replays') return true
      if (!response.ok) {
        if (kind === 'start' || response.status === 409) {
          const problem = await response.json().catch(() => null)
          throw new Error(typeof problem?.error === 'string' ? problem.error : 'Reload saved progress and retry.')
        }
        if (response.status === 404) throw new Error('This saved replay is unavailable.')
        if (response.status === 503) throw new Error('The replay service is currently unavailable.')
        throw new Error(kind === 'advance' ? 'Could not advance the replay.' : 'Could not open the replay.')
      }
      const next: Replay = await response.json()
      if (controller.signal.aborted) return false
      if (kind === 'start') {
        location.assign(replayPath(next.id, exactRun ? replay?.id : undefined))
        return true
      }
      applyReplay(next, follow)
      if (mode === 'setup') useDraftPeriods()
      else {
        if (!exactRun) history.replaceState(history.state, '', replayPath(next.id))
        if (next.status === 'completed' || next.resumeIssue) closeStream()
        else connect(next.id)
      }
      return true
    } catch (error) {
      if (!controller.signal.aborted) failure = error instanceof TypeError
        ? 'The replay connection was interrupted.' : error instanceof Error ? error.message : 'Replay unavailable.'
      stopPlaying()
      return false
    } finally {
      if (request === controller) {
        request = undefined
        busy = false
        if (replay && (refreshOnIdle || streamCursor > replay.cursor)) void refreshProgress()
      }
    }
  }

  function load() {
    const id = replay?.id ?? (exactRun ? requestedId : undefined)
    return query('load', id ? `/api/replays/${id}` : '/api/replays')
  }

  function refreshProgress() {
    if (!replay) return
    streamCursor = 0
    refreshOnIdle = false
    return query('load', `/api/replays/${replay.id}`, undefined, false)
  }

  async function readCompiledBuilds(signal: AbortSignal) {
    buildIssue = ''
    try {
      const response = await fetchCompiledBuilds(signal)
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) throw new Error()
      const builds: CompiledBuild[] = await response.json()
      if (!signal.aborted) compiledBuilds = builds
    } catch {
      if (!signal.aborted) buildIssue = 'Could not load compiled strategy builds.'
    }
  }

  async function readCostProfiles(signal: AbortSignal) {
    profileIssue = ''
    try {
      const response = await fetch(profilesEndpoint, { signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) throw new Error('Could not load simulation cost profiles.')
      const listed: CostProfile[] = await response.json()
      if (!signal.aborted) {
        profiles = listed
        if (!listed.some((profile) => tariffBrokerName(profile) === 'Zerodha')
          || !listed.some((profile) => tariffBrokerName(profile) === 'Groww')) {
          profileIssue = 'The connected backend did not return both broker presets.'
        }
      }
    } catch {
      if (!signal.aborted) profileIssue = 'Could not load simulation cost profiles.'
    }
  }

  function loadCostProfiles() {
    profileRequest?.abort()
    profileRequest = new AbortController()
    void readCostProfiles(profileRequest.signal)
  }

  async function saveCostProfile(event: SubmitEvent) {
    event.preventDefault()
    if (savingProfile) return
    savingProfile = true
    profileIssue = ''
    profileRequest?.abort()
    const controller = new AbortController()
    profileRequest = controller
    try {
      const response = await fetch(profilesEndpoint, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          name: profileName, buyChargePaise: profileBuyCharge, sellChargePaise: profileSellCharge,
          slippagePaise: profileSlippage,
        }),
        signal: controller.signal,
      })
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) {
        const problem = await response.json().catch(() => null)
        throw new Error(typeof problem?.error === 'string' ? problem.error : 'Could not save the simulation cost profile.')
      }
      const saved: CostProfile = await response.json()
      if (controller.signal.aborted) return
      profiles = [...profiles, saved].sort((a, b) => a.name.localeCompare(b.name))
      profileId = saved.id
      profileName = ''
      profileBuyCharge = 0
      profileSellCharge = 0
      profileSlippage = 0
    } catch (error) {
      if (!controller.signal.aborted) profileIssue = error instanceof Error ? error.message : 'Could not save the simulation cost profile.'
    } finally {
      savingProfile = false
    }
  }

  function start() {
    if (!validPeriods || !selectedSnapshot || selectionIssue || !poolReady || !profileReady || !activeBuild || savingProfile) return
    const { symbol, revision } = selectedSnapshot
    const dates = { sessionDate: firstSession, endSessionDate: lastSession }
    const inputs = additional.length
      ? { pool: { ...dates, stocks: [{ symbol, revision }, ...additional] } }
      : { selection: { ...dates, symbol, revision } }
    const { strategyVersion, workerChecksum } = activeBuild
    return query('start', '/api/replays', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...validPeriods, ...inputs, strategyVersion, workerChecksum, costProfileId: profileId || undefined }),
    })
  }

  function advance(action: 'step' | 'finish') {
    if (!replay) return
    return query('advance', `/api/replays/${replay.id}/advance`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action, expectedCursor: replay.cursor }),
    })
  }

  async function step() {
    if (!replay || !canAdvance || busy) return false
    if (cursor < replay.cursor) {
      showCursor(cursor + 1)
      return true
    }
    return advance('step')
  }

  async function nextEvent() {
    stopPlaying()
    if (!replay || busy) return
    const selectedIndex = records.findIndex(({ key }) => key === selected?.key)
    const nextRecord = records[selectedIndex + 1]
    if (nextRecord) {
      selectedKey = nextRecord.key
      return
    }
    while (canAdvance) {
      const count = records.length
      if (!(await step())) return
      const next = records[count]
      if (next) {
        selectedKey = next.key
        return
      }
    }
  }

  function stopPlaying() {
    playing = false
    clearTimeout(timer)
  }

  function scheduleStep() {
    clearTimeout(timer)
    timer = setTimeout(async () => {
      if (await step() && playing && canAdvance) scheduleStep()
      else stopPlaying()
    }, 1000 / speed)
  }

  function togglePlay() {
    if (playing) stopPlaying()
    else {
      playing = true
      scheduleStep()
    }
  }

  function closeStream() {
    stream?.close()
    stream = undefined
    streamCursor = 0
    reconnecting = false
    refreshOnIdle = false
  }

  function connect(id: number) {
    if (stream || typeof EventSource === 'undefined') return
    const connection = new EventSource(`/api/replays/${id}/events`)
    stream = connection
    connection.onerror = () => {
      if (stream !== connection) return
      if (!reconnecting) void onCheckSession?.()
      reconnecting = true
    }
    connection.onopen = () => {
      if (stream !== connection) return
      if (reconnecting) {
        if (busy) refreshOnIdle = true
        else void refreshProgress()
      }
      reconnecting = false
    }
    connection.addEventListener('progress', (message: MessageEvent<string>) => {
      if (stream !== connection || replay?.id !== id) return
      try {
        const next: { cursor: number } = JSON.parse(message.data)
        if (!Number.isSafeInteger(next.cursor) || next.cursor <= replay.cursor) return
        streamCursor = Math.max(streamCursor, next.cursor)
        if (!busy) void refreshProgress()
      } catch {
        if (!busy) void refreshProgress()
      }
    })
  }

  async function readCoverage(signal: AbortSignal, revision: string, sessionDate: string, endSessionDate?: string, symbol?: string | null) {
    try {
      const snapshot = await loadSnapshot(signal, revision, sessionDate)
      if (signal.aborted) return
      if (snapshot.kind !== 'ready') {
        if (snapshot.kind === 'signed-out') onSignedOut?.()
        coverage = snapshot
        return
      }
      if (symbol && snapshot.snapshot.symbol !== symbol) {
        coverage = { kind: 'unavailable', reason: 'The snapshot belongs to a different symbol. Choose its data in Market Data.' }
        return
      }
      const selected = snapshot.snapshot
      const dates = selected.range?.days.filter((day) => day.startsAt).map((day) => day.sessionDate)
        ?? [selected.sessionDate]
      if (endSessionDate && (endSessionDate < sessionDate || !dates.includes(endSessionDate))) {
        coverage = { kind: 'unavailable', reason: 'Choose an ordered range with both dates in this revision.' }
        return
      }
      firstSession = selected.sessionDate
      lastSession = endSessionDate ?? firstSession
      coverage = snapshot
    } catch {
      if (!signal.aborted) coverage = { kind: 'error' }
    }
  }

  $effect(() => {
    const snapshot = selectedSnapshot
    const dates = chosenDates
    chosenSessions = []
    rangeIssue = ''
    if (!snapshot || !dates.length || dates.length > maxSessions) return
    if (dates.length === 1 && dates[0] === snapshot.sessionDate) {
      chosenSessions = [snapshot]
      return
    }
    const controller = new AbortController()
    const { signal } = controller
    void Promise.all(dates.map((date) => date === snapshot.sessionDate
      ? { kind: 'ready' as const, snapshot } : loadSnapshot(signal, snapshot.revision, date)))
      .then((states) => {
        if (signal.aborted) return
        const sessions: Snapshot[] = []
        for (const state of states) {
          if (state.kind === 'signed-out') onSignedOut?.()
          if (state.kind !== 'ready') {
            rangeIssue = 'Candle coverage could not load for the selected dates.'
            return
          }
          sessions.push(state.snapshot)
        }
        chosenSessions = sessions
      })
      .catch(() => { if (!signal.aborted) rangeIssue = 'Candle coverage could not load for the selected dates.' })
    return () => controller.abort()
  })

  $effect(() => {
    if (mode !== 'setup' || (exactRun && !hasDraftSelection && !replay)) return
    const { revision, sessionDate, endSessionDate, symbol } = setupSelection ?? {}
    if (!revision || !sessionDate) {
      coverage = { kind: 'unavailable', reason: 'Choose a primary symbol to set the backtest dates.' }
      return
    }
    coverage = { kind: 'loading' }
    const controller = new AbortController()
    void readCoverage(controller.signal, revision, sessionDate, endSessionDate, symbol)
    return () => controller.abort()
  })

  onMount(() => {
    const controller = new AbortController()
    if (mode === 'setup') {
      void loadCatalog(controller.signal)
      loadCostProfiles()
      void readCompiledBuilds(controller.signal)
    }
    if (mode === 'inspector' || exactRun) void load()
    else {
      useDraftPeriods()
      busy = false
    }
    return () => {
      controller.abort()
      profileRequest?.abort()
      stopPlaying()
      request?.abort()
      closeStream()
    }
  })
</script>

{#snippet gapList(gaps: Snapshot['gaps'])}
  <details>
    <summary>{gaps.length} {gaps.length === 1 ? 'gap' : 'gaps'}</summary>
    <ul>
      {#each gaps as gap (gap.first)}
        <li>{marketDateTime(gap.first)}{gap.first === gap.last ? '' : ` to ${marketTime(gap.last)} IST`} · {gap.count} {gap.count === 1 ? 'candle' : 'candles'}</li>
      {/each}
    </ul>
  </details>
{/snippet}

{#snippet brokerTariff(profile: CostProfile)}
  {@const groww = tariffBrokerName(profile) === 'Groww'}
  <dl class="evidence-metrics">
    <div><dt>Brokerage</dt><dd>{groww ? '0.1% per executed order, capped at ₹20. Minimum is the lower of ₹5 and 2.5% of order value.' : '₹0 for delivery. Intraday is 0.03% per executed order, capped at ₹20.'}</dd></div>
    <div><dt>Securities transaction tax (STT)</dt><dd>Delivery 0.1% on buys and sells. Intraday 0.025% on sells.</dd></div>
    <div><dt>NSE exchange and IPFT</dt><dd>0.00307% on buys and sells combined.</dd></div>
    <div><dt>SEBI turnover fee</dt><dd>0.0001% on buys and sells.</dd></div>
    <div><dt>Stamp duty</dt><dd>Delivery 0.015% on buys. Intraday 0.003% on buys.</dd></div>
    <div><dt>GST</dt><dd>18% on brokerage, exchange, IPFT, SEBI and depository fees.</dd></div>
    <div><dt>Depository fee on delivery sells</dt><dd>{groww ? '₹23.60 per sell. ₹4.13 when the sale is below ₹100. Both include GST.' : '₹15.34 per stock per day including GST.'}</dd></div>
  </dl>
  <p class="muted">The preset uses the standard male primary-holder depository tariff across the selected dates. Same-session matches adjust provisional delivery charges. Net sale proceeds are available immediately in replay.</p>
{/snippet}

{#snippet costSettings(profile: CostProfile | undefined, fixedChargePaise: number | undefined, slippagePaise: number | undefined)}
  {@const charges = sideCharges(profile, fixedChargePaise)}
  {#if tariffBrokerName(profile)}
    <div><dt>Trading charges</dt><dd>{tariffBrokerName(profile)} NSE cash-equity tariff</dd></div>
  {:else}
    <div><dt>Charge per buy</dt><dd>{inr(charges.buyChargePaise)}</dd></div>
    <div><dt>Charge per sell</dt><dd>{inr(charges.sellChargePaise)}</dd></div>
  {/if}
  <div><dt>Adverse slippage per share</dt><dd>{inr(slippagePaise)}</dd></div>
{/snippet}

{#snippet setupSymbolRow(symbol: string, revision: string, count: number | undefined, issue: string | undefined, remove: () => void)}
  {@const entry = catalog.find((snapshot) => snapshot.revision === revision)}
  <li class="symbol-row">
    <div class="symbol-data">
      <strong>{symbol}</strong>
      <span class="muted"><span>{entry?.source ?? (selectedSnapshot?.revision === revision ? selectedSnapshot.source : 'Snapshot')}</span> <code title={revision}>{revision.slice(0, 8)}</code></span>
    </div>
    <p class="symbol-coverage" class:warning={Boolean(issue) || (count !== undefined && count < expectedCount)} aria-live="polite">
      {#if issue}{issue}
      {:else if count !== undefined && rangeReady}{quantity.format(count)} / {quantity.format(expectedCount)} candles
      {:else if dateIssue || (coverage.kind === 'unavailable' && setupSelection?.revision)}Awaiting valid dates
      {:else}Checking coverage…
      {/if}
    </p>
    <button type="button" class="secondary" aria-label={`Remove ${symbol}`} onclick={remove}>Remove</button>
  </li>
{/snippet}

{#snippet setupForm()}
  <div class="replay-setup">
    <label>Compiled build
      <select value={activeBuild?.workerChecksum ?? selectedWorkerChecksum} onchange={(event) => selectedWorkerChecksum = event.currentTarget.value}>
        {#if missingBuild}
          <option value={selectedWorkerChecksum} disabled>Unavailable build · {selectedWorkerChecksum.slice(0, 12)}</option>
        {:else if !activeBuild}
          <option value="" disabled>{compiledBuilds || buildIssue ? 'Unavailable' : 'Loading…'}</option>
        {/if}
        {#each compiledBuilds ?? [] as build (build.workerChecksum)}
          <option value={build.workerChecksum}>{compiledBuildLabel(build)}</option>
        {/each}
      </select>
    </label>
    {#if buildIssue}
      <p class="warning" role="alert">{buildIssue}</p>
    {:else if missingBuild}
      <p class="warning" role="status">The selected compiled build is unavailable. Choose an available build to start a new backtest.</p>
    {:else if compiledBuilds && !compiledBuilds.length}
      <p class="warning" role="status">No compiled build is available on this deployment.</p>
    {/if}
    <ReplayPresets {fastPeriod} {slowPeriod} {onSignedOut} onSelect={(preset) => {
      fastPeriod = preset.fastPeriod
      slowPeriod = preset.slowPeriod
    }} />
    <form class="replay-setup" id="backtest-settings" onsubmit={(event) => { event.preventDefault(); void start() }}>
      <div class="periods">
        <label>Fast average (candles)
          <input type="number" min="1" max="374" required bind:value={fastPeriod} />
        </label>
        <label>Slow average (candles)
          <input type="number" min="2" max="375" required bind:value={slowPeriod} />
        </label>
      </div>
      {#if !validPeriods}<p class="warning" role="status">Use a fast period shorter than the slow period. Both periods must fit within the 375-minute session.</p>{/if}
    </form>
  </div>
{/snippet}

<section class="replay" aria-label={mode === 'setup' ? 'Backtest setup' : replayTitle}>
  {#if mode === 'setup'}
    <div class="replay-workspace setup-workspace">
      <div class="setup-column">
        <section class="panel" aria-labelledby="replay-data-title">
          <header class="panel-heading"><h2 id="replay-data-title">Market data and coverage</h2></header>
          <div class="market-setup">
            <fieldset class="shared-dates">
              <legend>Shared backtest dates</legend>
              <div class="field-pair">
                {#if dateOptions.length}
                  <label>Start date
                    <select value={firstSession || setupSelection?.sessionDate || ''} onchange={(event) => chooseStartDate(event.currentTarget.value)}>
                      <option value="" disabled>Choose a start date</option>
                      {#each dateOptions as date (date)}
                        <option value={date}>{marketDate(date)}</option>
                      {/each}
                    </select>
                  </label>
                  <label>End date
                    <select bind:value={lastSession} disabled={coverage.kind !== 'ready'}>
                      {#each dateOptions.filter((date) => date >= firstSession) as date (date)}
                        <option value={date}>{marketDate(date)}</option>
                      {/each}
                    </select>
                  </label>
                {:else}
                  <label>Start date
                    <input type="date" min={primaryCatalogEntry?.firstDate} max={primaryCatalogEntry?.lastDate}
                      disabled={!primaryCatalogEntry} value={setupSelection?.sessionDate ?? ''}
                      onchange={(event) => {
                        if (primaryCatalogEntry) chooseArchiveDate(primaryCatalogEntry, event.currentTarget.value)
                      }} />
                  </label>
                  <label>End date
                    <input type="date" value={setupSelection?.sessionDate ?? ''} readonly disabled={!setupSelection?.revision} />
                  </label>
                {/if}
              </div>
              {#if !setupSelection?.revision}
                <p class="muted">Add a symbol to choose dates.</p>
              {:else if !dateOptions.length && primaryCatalogEntry && primaryCatalogEntry.firstDate !== primaryCatalogEntry.lastDate}
                <p class="muted">This candle archive supports one session per backtest. Use a snapshot with a trading calendar to select a range.</p>
              {/if}
              {#if rangeReady}
                <p class="muted">{chosenDates.length} {chosenDates.length === 1 ? 'session' : 'sessions'} · 1-minute candles</p>
              {/if}
              {#if dateIssue}<p class="warning" role="status">{dateIssue}</p>{/if}
            </fieldset>

            <div class="symbol-setup">
              <h3>Selected symbols</h3>
              {#if setupSelection?.revision || additional.length}
                <ul class="symbol-list">
                  {#if setupSelection?.revision}
                    {@render setupSymbolRow(
                      setupSelection.symbol ?? selectedSnapshot?.symbol ?? 'Selected symbol',
                      setupSelection.revision,
                      rangeReady ? observedCount : undefined,
                      (rangeReady ? selectionIssue : '') || (coverage.kind === 'unavailable' ? coverage.reason
                        : coverage.kind === 'error' ? 'Candle coverage could not load.' : ''),
                      removeFirstStock,
                    )}
                  {/if}
                  {#each additional as stock, index (stock.symbol)}
                    {@const checked = additionalCoverage[index]?.stock === stock ? additionalCoverage[index] : undefined}
                    {@render setupSymbolRow(stock.symbol, stock.revision, checked?.observedCount, checked?.error,
                      () => additional = additional.filter((entry) => entry !== stock))}
                  {/each}
                </ul>
              {/if}
              {#if rangeReady && chosenSessions.length > 1 && observedCount < expectedCount}
                {@render gapList(chosenSessions.flatMap(({ gaps }) => gaps))}
              {/if}
              {#if catalogFailure}
                <p class="warning" role="status">{catalogFailure}</p>
              {:else}
                <div class="add-symbol">
                  <label>Add a symbol
                    <select bind:value={nextRevision} disabled={!availableStocks.length || (exactRun && !replay)}>
                      <option value="">{catalogLoading ? 'Loading symbols…' : availableStocks.length
                        ? 'Choose symbol and data' : catalog.length ? 'No more symbols cover these dates' : 'No imported symbols'}</option>
                      {#each availableStocks as stock (stock.revision)}
                        <option value={stock.revision}>{stock.symbol} · {stock.source} · {stock.revision.slice(0, 8)}</option>
                      {/each}
                    </select>
                  </label>
                  <button type="button" class="secondary" disabled={!availableStocks.some(({ revision }) => revision === nextRevision) || (exactRun && !replay)} onclick={addStock}>Add</button>
                </div>
              {/if}
              <a class="market-data-link" href={coveragePath}>Browse market data</a>
            </div>
          </div>
        </section>
        <section class="panel" aria-labelledby="replay-settings-title">
          <header class="panel-heading"><h2 id="replay-settings-title">Strategy and parameters</h2></header>
          <div class="setup-content">
            <p class="muted">Moving-average crossover · {replay?.strategy ?? 'infosys-sma-cross-v1'}</p>
            {#if !exactRun || replay}{@render setupForm()}{/if}
          </div>
        </section>
        <section class="panel" aria-labelledby="replay-assumptions-title">
          <header class="panel-heading"><h2 id="replay-assumptions-title">Cash and fill assumptions</h2></header>
          <div class="setup-content">
            <dl class="fixed-settings field-pair">
              <div><dt>Starting cash</dt><dd>{setupCash}</dd></div>
              <div><dt>Order size</dt><dd>1 share</dd></div>

            </dl>
            <label>Simulation cost profile
              <select bind:value={profileId} disabled={savingProfile || busy}>
                <option value={0}>Zero simulated costs</option>
                {#if !profileReady}
                  <option value={profileId} disabled>{setupCostLabel}</option>
                {/if}
                {#if activeProfile && !profiles.some(({ id }) => id === activeProfile?.id)}
                  <option value={activeProfile.id}>{costProfileLabel(activeProfile)}</option>
                {/if}
                {#each profiles as profile (profile.id)}
                  <option value={profile.id}>{costProfileLabel(profile)}</option>
                {/each}
              </select>
            </label>
            {#if activeProfile && tariffBrokerName(activeProfile)}
              {@render brokerTariff(activeProfile)}
            {/if}
            <details>
              <summary>Save a custom cost profile</summary>
              <form class="replay-setup" onsubmit={saveCostProfile}>
                <label>Profile name
                  <input type="text" required maxlength="80" bind:value={profileName} />
                </label>
                <div class="field-pair">
                  <label>Charge per buy (paise)
                    <input type="number" min="0" max="1000000" step="1" required bind:value={profileBuyCharge} />
                  </label>
                  <label>Charge per sell (paise)
                    <input type="number" min="0" max="1000000" step="1" required bind:value={profileSellCharge} />
                  </label>
                </div>
                <label>Adverse slippage per share (paise)
                  <input type="number" min="0" max="1000000" step="1" required bind:value={profileSlippage} />
                </label>
                <button type="submit" class="secondary" disabled={savingProfile || busy}>{savingProfile ? 'Saving…' : 'Save and select profile'}</button>
              </form>
            </details>
            {#if profileIssue}
              <p class="warning" role="alert">{profileIssue}</p>
              <button type="button" class="secondary" disabled={savingProfile} onclick={loadCostProfiles}>Reload profiles</button>
            {/if}
            <p class="muted">Market orders fill at the next scheduled open. A missing open within a session expires the order. An overnight order waits for the first observed open. Open positions square off at the last available close at the selected cutoff.</p>
          </div>
        </section>
      </div>
      <section class="panel setup-review" aria-labelledby="effective-settings-title">
        <header class="panel-heading"><h2 id="effective-settings-title">Effective settings</h2></header>
        <div class="setup-content">
          <dl class="settings-metrics" aria-live="polite">
            <div><dt>Moving averages</dt><dd>{fastPeriod ?? '—'} / {slowPeriod ?? '—'} candles</dd></div>
            <div><dt>Stock pool</dt><dd>{selectedSnapshot ? `${[selectedSnapshot.symbol, ...additional.map(({ symbol }) => symbol)].join(', ')} · ${selectedSnapshot.venue}` : 'Unavailable'}</dd></div>
            <div><dt>Starting cash</dt><dd>{setupCash}</dd></div>
            <div><dt>Simulation cost profile</dt><dd>{setupCostLabel}</dd></div>
            {@render costSettings(activeProfile, profileId === 0 ? 0 : activeProfile?.chargePaise, setupSlippage)}
          </dl>
          {#if failure}
            <p class="warning" role="alert">{failure}</p>
            {#if pending === 'load'}
              <button type="button" class="secondary" disabled={busy} onclick={load}>Retry saved settings</button>
            {:else}
              <a href="/replay">Open latest replay</a>
            {/if}
          {:else if busy}
            <p role="status">{pending === 'start' ? 'Starting replay…' : 'Loading saved settings…'}</p>
          {/if}
          <button type="submit" form="backtest-settings" disabled={!validPeriods || !selectedSnapshot || Boolean(selectionIssue) || !poolReady || !profileReady || !activeBuild || busy || savingProfile || (exactRun && !replay)}>Start backtest</button>
        </div>
      </section>
    </div>
  {:else if !replay}
    <section class="panel replay-chart" aria-label="Replay price chart">
      <header class="panel-heading chart-heading"><h1>Replay</h1></header>
      <div class="empty-plot">
        {#if failure}
          <p class="warning" role="alert">{failure}</p>
          <button type="button" class="secondary" onclick={load}>Retry</button>
        {:else if busy}
          <p role="status">Loading replay…</p>
        {:else}
          <p>Start a backtest to open its price chart and strategy decisions.</p>
          <a class="button" href={setupPath}>Set up a backtest</a>
        {/if}
      </div>
    </section>
  {:else}
    {#if failure || replay.resumeIssue || reconnecting}
      <div class="panel notice">
        {#if failure}
          <p class="warning" role="alert">{failure}</p>
          <button type="button" class="secondary" disabled={busy} onclick={load}>Reload saved progress</button>
        {:else if replay.resumeIssue}
          <p class="warning" role="status">{replay.resumeIssue}</p>
          <button type="button" class="secondary" disabled={busy} onclick={load}>Reload saved progress</button>
        {:else}
          <p class="muted" role="status">Reconnecting to replay progress…</p>
        {/if}
      </div>
    {/if}
    <div class="replay-workspace">
      <section class="panel replay-chart" aria-label="Replay price chart">
        <div class="panel-heading chart-heading">
          <div>
            <h1>{replayTitle}</h1>
            <p class="muted">{[replay.venue, replay.stockPool ? undefined : replay.symbol, replay.strategy].filter(Boolean).join(' · ')}</p>
            {#if replay.compiledBuild}
              <p class="muted">Compiled worker <a href={`/strategies/${encodeURIComponent(replay.strategy)}?workerChecksum=${replay.compiledBuild.workerChecksum}`} title={replay.compiledBuild.workerChecksum}>{replay.compiledBuild.workerChecksum.slice(0, 12)}</a> · {replay.compiledBuild.runtime}</p>
            {/if}
            <p class="muted">{marketDateRange(replay.sessionDate, replay.endSessionDate)} · {marketTime(startTime)}–{marketTime(endTime)} IST</p>
          </div>
          {#if replay.stockPool}
            <label>Chart stock
              <select bind:value={chartStock}>
                {#each replay.stockPool as stock (stock.symbol)}
                  <option value={stock.symbol}>{stock.symbol}</option>
                {/each}
              </select>
            </label>
          {/if}
          <label>Timeframe
            <select bind:value={timeframe}>
              {#each timeframes as [seconds, label, description] (seconds)}
                <option value={seconds} aria-label={description}>{label}</option>
              {/each}
            </select>
          </label>
          <p class="clock muted" role="status">
            <strong>{end ? 'Saved result' : playing ? 'Playing' : busy && pending === 'advance' ? 'Advancing…' : 'Paused'}</strong>
            <span>{currentFrame ? `Through ${recordTime(currentFrame.time)}` : 'Before the first candle'}</span>
            <span>{quantity.format(cursor)} of {quantity.format(replay.totalSteps)} minutes</span>
          </p>
        </div>
        <div class="stage">
          {#if partial}<p class="chart-message" role="status">Last candle partial</p>{/if}
          <div class="transport" role="group" aria-label="Replay controls">
            <button type="button" class="secondary" disabled={cursor === 0 || busy || playing} onclick={() => showCursor(cursor - 1)} aria-label="Step backward" title="Step backward"><span aria-hidden="true">|◀</span></button>
            <button type="button" disabled={!playing && (!canAdvance || busy)} onclick={togglePlay}>{playing ? 'Pause' : 'Play'}</button>
            <button type="button" class="secondary" disabled={!canAdvance || busy || playing} onclick={step} aria-label="Step forward" title="Step forward"><span aria-hidden="true">▶|</span></button>
            <label>Speed
              <select bind:value={speed} onchange={() => { if (playing && !busy) scheduleStep() }}>
                <option value={0.5}>0.5×</option>
                <option value={1}>1×</option>
                <option value={2}>2×</option>
                <option value={5}>5×</option>
              </select>
            </label>
            <button type="button" class="secondary" disabled={busy || playing || (!canAdvance && records.at(-1)?.key === selected?.key)} onclick={nextEvent}>Next event</button>
            <button type="button" class="secondary" disabled={!canAdvance || busy || playing} onclick={() => canCommit ? advance('finish') : replay && showCursor(replay.cursor)}>Skip to end</button>
          </div>
          {#if candles.length}
            {#key `${chartStock}-${timeframe}`}
              <CandleChart {candles} {markers} {scheduledTimes} {fromTime} {throughTime} intervalSeconds={timeframe}
                showTime={timeframe < 86400} onMarkerClick={(key) => selectedKey = key} label={`${chartStock || replayTitle} candlestick chart`}
                fallback="Price chart unavailable. The last closing price is shown below." />
            {/key}
          {:else}
            <p class="empty-plot" role="status">{cursor === 0 ? 'Play or step to reveal the first candle.' : 'No prices at this point in the replay.'}</p>
          {/if}
        </div>
        {#if selected}
          <label class="event-picker">Open event
            <select value={selected.key} onchange={(change) => selectedKey = change.currentTarget.value}>
              {#each records as record (record.key)}
                <option value={record.key}>{recordTime(eventTime(record.event, record.time))} · {record.symbol ? `${record.symbol} · ` : ''}{eventLabel(record.event)}</option>
              {/each}
            </select>
          </label>
        {/if}
        <footer class="chart-credits">
          {#if lastCandle}<span>Last close {inr(lastCandle.close * 100)} · </span>{/if}
          <span>Charts by <a href="https://www.tradingview.com/">TradingView</a></span>
        </footer>
      </section>

      <section class="panel replay-record" aria-labelledby="replay-record-title">
        <header class="panel-heading">
          <h2 id="replay-record-title">Event details</h2>
          {#if selected}<time class="muted">{recordTime(eventTime(selected.event, selected.time))}</time>{/if}
        </header>
        {#if selected}
          {@const event = selected.event}
          <div class="evidence" aria-live="polite">
            <div class="verdict">
              <h3 class:warning={event.type === 'skipped'}>{selected.symbol ? `${selected.symbol} · ` : ''}{eventLabel(event)}</h3>
              {#if event.type === 'hold' || event.type === 'skipped'}
                <p>{event.reason}</p>
              {:else if event.type === 'signal'}
                <p>The fast average crossed {event.side === 'buy' ? 'above' : 'below'} the slow average.</p>
              {:else if event.type === 'intent'}
                <p>{intentLabels[event.status]}</p>
              {:else if event.type === 'openingMissed'}
                <p>The order stayed open and waited for the first observed candle.</p>
              {:else}
                <p>{quantity.format(event.shares)} {selected.symbol ?? replay.symbol ?? ''} {event.shares === 1 ? 'share' : 'shares'} at {inr(event.pricePaise)}</p>
              {/if}
            </div>
            {#if event.type === 'hold' || event.type === 'signal'}
              <dl class="evidence-metrics">
                <div><dt>Fast average</dt><dd>{inr(event.fastPaise)}</dd></div>
                <div><dt>Slow average</dt><dd>{inr(event.slowPaise)}</dd></div>
              </dl>
              {#if event.type === 'signal'}
                {@const order = records.find((record) => record.time === selected.time && record.symbol === selected.symbol && record.event.type === 'intent' && record.event.side === event.side && record.event.status !== 'liquidatingAtCutoff')}
                {#if order}<button class="secondary" type="button" onclick={() => selectedKey = order.key}>Open linked order</button>{/if}
              {/if}
            {:else if event.type === 'skipped'}
              <dl class="evidence-metrics">
                <div><dt>Required candles</dt><dd>{event.requiredCandles}</dd></div>
                <div><dt>Consecutive candles</dt><dd>{event.consecutiveCandles}</dd></div>
              </dl>
            {:else}
              <p class="order-id muted">{event.orderId}</p>
              {#if event.type === 'fill'}
                <dl class="evidence-metrics">
                  <div><dt>Net charges</dt><dd>{inr(event.chargesPaise)}</dd></div>
                  <div><dt>{event.side === 'buy' ? 'Cash debited' : 'Net proceeds'}</dt><dd>{inr(
                    event.pricePaise * event.shares + (event.side === 'buy' ? event.chargesPaise : -event.chargesPaise),
                  )}</dd></div>
                  <div><dt>Slippage per share</dt><dd>{inr(event.slippagePaise)}</dd></div>
                  {#if event.chargeBreakdown}
                    {#each chargeComponents as [key, label] (key)}
                      {#if event.chargeBreakdown[key] !== undefined}
                        <div><dt>{key === 'exchangePaise' && event.chargeBreakdown.ipftPaise === undefined ? 'Exchange fees and IPFT' : label}</dt><dd>{inr(event.chargeBreakdown[key])}</dd></div>
                      {/if}
                    {/each}
                  {/if}
                  <div><dt>Execution candle</dt><dd>{recordTime(event.executionCandleTime)}</dd></div>
                  <div><dt>Price basis</dt><dd>{event.cutoff ? 'Last available close' : orderTrace.some(({ event }) => event.type === 'openingMissed') ? 'First observed open after the missing opening candle' : 'Scheduled open'}</dd></div>
                </dl>
              {/if}
              <ul class="links" aria-label="Order trace">
                {#if originatingSignal}
                  <li><button class="secondary" type="button" onclick={() => selectedKey = originatingSignal.key}>
                    {recordTime(originatingSignal.time)} · Open {eventLabel(originatingSignal.event).toLowerCase()} signal
                  </button></li>
                {/if}
                {#each orderTrace as related (related.key)}
                  {#if related.key !== selected.key}
                    <li><button class="secondary" type="button" onclick={() => selectedKey = related.key}>
                      {recordTime(eventTime(related.event, related.time))} · {related.event.type === 'intent' ? intentLabels[related.event.status] : eventLabel(related.event)}
                    </button></li>
                  {/if}
                {/each}
              </ul>
            {/if}
            {#if selectedCandle && event.type !== 'fill'}
              <p class="event-candle muted">Candle {marketTime(selectedCandle.time)} IST · Close {inr(selectedCandle.closePaise)}</p>
            {/if}
            {#if event.type === 'hold' || event.type === 'skipped'}
              <p class="event-candle muted">No order was placed for this evaluation.</p>
            {/if}
          </div>
        {:else}
          <p class="empty-record muted">Strategy decisions and simulated orders appear here as the replay advances.</p>
        {/if}
      </section>
    </div>

    {#if end && savedPerformance}
      <section class="panel" aria-labelledby="saved-replay-title">
        <header class="panel-heading">
          <h2 id="saved-replay-title">Saved result</h2>
          <div class="result-links">
            {#if hasOrigin}<a class="button secondary" href={`/compare?first=${originId}&second=${replay.id}`}>Compare with run #{originId}</a>{/if}
            <a class="button secondary" href={`${setupPath}?run=${replay.id}`}>Run again with changes</a>
          </div>
        </header>
        <dl class="account-metrics result-metrics">
          <div><dt>Net P&amp;L</dt><dd>{inr(savedPerformance.netPnlPaise)}</dd></div>
          <div><dt>Net return</dt><dd>{rate(savedPerformance.netReturn)}</dd></div>
          <div><dt>Fills</dt><dd>{quantity.format(savedPerformance.buyFills + savedPerformance.sellFills)}</dd></div>
          <div><dt>Simulation cost profile</dt><dd>{costProfileLabel(replay.costProfile)}</dd></div>
          {@render costSettings(replay.costProfile, replay.chargePaise, replay.slippagePaise)}
          <div><dt>P&amp;L before charges and slippage</dt><dd>{inr(savedPerformance.grossPnlPaise)}</dd></div>
          <div><dt>Total simulated charges</dt><dd>{inr(savedPerformance.chargesPaise)}</dd></div>
          <div><dt>Total simulated slippage</dt><dd>{inr(savedPerformance.slippagePaise)}</dd></div>
          <div><dt>Drawdown at candle closes</dt><dd>{rate(savedPerformance.drawdownRate)}</dd></div>
          <div><dt>Buy-and-hold net P&amp;L</dt><dd>{inr(savedPerformance.benchmark?.netPnlPaise)}</dd></div>
          <div><dt>Buy-and-hold net return</dt><dd>{rate(savedPerformance.benchmark?.netReturn)}</dd></div>
          <div><dt>Buy-and-hold drawdown at candle closes</dt><dd>{rate(savedPerformance.benchmark?.drawdownRate)}</dd></div>
          <div><dt>Wins, strategy exits</dt><dd>{wins(savedPerformance.trades?.strategy)}</dd></div>
          <div><dt>Wins, including forced exits</dt><dd>{wins(savedPerformance.trades?.all)}</dd></div>
        </dl>
        {#if tariffBrokerName(replay.costProfile)}
          <p class="muted">{brokerMetricsLimitation}</p>
        {/if}
      </section>
    {/if}

    <div class="replay-context">
      <details class="panel">
        <summary>Effective settings</summary>
        <dl class="account-metrics">
          <div><dt>Fast average</dt><dd>{replay.config.fastPeriod} candles</dd></div>
          <div><dt>Slow average</dt><dd>{replay.config.slowPeriod} candles</dd></div>
          {#if replay.stockPool}
            <div><dt>Stock evaluation order</dt><dd>{replay.stockPool.map(({ symbol }) => symbol).join(', ')}</dd></div>
            {#each replay.stockPool as stock (stock.symbol)}
              <div><dt>{stock.symbol} snapshot</dt><dd>{stock.source} · {replay.interval} · {stock.adjustmentPolicy}<br /><code>{stock.revision}</code></dd></div>
            {/each}
          {:else}
            <div><dt>Candle series</dt><dd>{[replay.symbol, replay.interval, replay.source, replay.adjustmentPolicy].filter(Boolean).join(' · ') || 'Unavailable'}</dd></div>
            <div><dt>Snapshot revision</dt><dd><code>{replay.revision ?? 'Unavailable'}</code></dd></div>
          {/if}
          {#if replay.calendarId}<div><dt>Trading calendar</dt><dd>{replay.calendarId}</dd></div>{/if}
        </dl>
      </details>
      {#if replay.stockPool}
        <details class="panel" open>
          <summary>Stock coverage and positions</summary>
          {#each replay.stockPool as stock (stock.symbol)}
            {@const byStock = currentFrame?.stockPool?.stocks.find(({ symbol }) => symbol === stock.symbol)}
            {@const gaps = gapsFor(frames.map((frame) => ({ time: frame.time, candle: candleForStock(frame, stock.symbol) })))}
            <section aria-label={`${stock.symbol} coverage and position`}>
              <h3>{stock.symbol}</h3>
              <p>{stock.observedCount} of {replay.totalSteps} one-minute candles · {replay.totalSteps - stock.observedCount} missing</p>
              <p>Shares at replay time · {quantity.format(byStock?.shares ?? 0)}</p>
              {#if gaps.length}{@render gapList(gaps)}{/if}
            </section>
          {/each}
        </details>
      {:else if replay.observedCount !== undefined || replay.status === 'completed'}
        {@const observed = replay.observedCount ?? replay.frames.filter(({ candle }) => candle).length}
        <details class="panel">
          <summary>Market data coverage</summary>
          <p>{observed} of {replay.totalSteps} one-minute candles · {replay.totalSteps - observed} missing</p>
          {#if replayGaps.length}{@render gapList(replayGaps)}{/if}
        </details>
      {/if}
      <details class="panel">
        <summary>Execution assumptions</summary>
        {#if replay.costProfile && tariffBrokerName(replay.costProfile)}
          {@render brokerTariff(replay.costProfile)}
        {/if}
        <p class="muted">Market orders fill at the next scheduled open. A missing open within a session expires the order. An overnight order waits for the first observed open. Open positions square off at the last available close at the selected cutoff.</p>
        <dl class="account-metrics">
          <div><dt>Simulation cost profile</dt><dd>{costProfileLabel(replay.costProfile)}</dd></div>
          <div><dt>Simulation cost model</dt><dd>{costModelLabel(replay)}</dd></div>
          {@render costSettings(replay.costProfile, replay.chargePaise, replay.slippagePaise)}
        </dl>
      </details>
      <details class="panel">
        <summary>Replay account at replay time</summary>
        <dl class="account-metrics">
          <div><dt>Starting cash</dt><dd>{inr(replay.initialCashPaise)}</dd></div>
          <div><dt>Cash</dt><dd>{inr(currentFrame?.cashPaise ?? replay.initialCashPaise)}</dd></div>
          <div><dt>Spendable cash</dt><dd>{inr(currentFrame?.spendableCashPaise ?? replay.initialCashPaise)}</dd></div>
          {#if !replay.stockPool}<div><dt>Shares</dt><dd>{quantity.format(currentFrame?.shares ?? 0)}</dd></div>{/if}
          <div><dt>Equity</dt><dd>{inr(equity)}</dd></div>
        </dl>
      </details>
      <details class="panel" bind:open={showPerformance}>
        <summary>Performance at replay time</summary>
        <dl class="account-metrics">
          <div><dt>Net P&amp;L</dt><dd>{inr(equity - replay.initialCashPaise)}</dd></div>
          {#if replay.initialCashPaise}
            <div><dt>Net return</dt><dd>{percent.format(equity / replay.initialCashPaise - 1)}</dd></div>
          {/if}
          <div><dt>Fills</dt><dd>{quantity.format(fills)}</dd></div>
        </dl>
        {#if showPerformance && closingFrames.length}
          <h3>Equity at candle closes</h3>
          <EquityChart frames={closingFrames} />
          <details>
            <summary>View equity values</summary>
            <div class="equity-table">
              <table aria-label="Equity at candle closes">
                <thead><tr><th scope="col">Time (IST)</th><th scope="col">Equity (INR)</th></tr></thead>
                <tbody>
                  {#each closingFrames as frame (frame.time)}
                    <tr><th scope="row">{marketTime(frame.time)}</th><td>{inr(frame.equityPaise)}</td></tr>
                  {/each}
                </tbody>
              </table>
            </div>
          </details>
        {/if}
      </details>
    </div>
  {/if}
</section>

<style>
  .replay { display: grid; gap: 12px; }
  .market-setup { min-width: 0; }
  .shared-dates {
    min-width: 0;
    margin: 0;
    padding: 14px 16px;
    display: grid;
    gap: 8px;
    border: 0;
    border-bottom: 1px solid var(--line);
    background: var(--shelf);
  }
  .shared-dates legend { float: left; padding: 0; font-weight: 650; color: var(--ink); }
  .shared-dates :is(input, select), .add-symbol select { width: 100%; min-width: 0; }
  .shared-dates input[readonly] { color: var(--quiet); }
  .symbol-setup { display: grid; gap: 10px; padding: 14px 16px; min-width: 0; }
  .symbol-setup h3 { margin: 0; font-size: 15px; }
  .symbol-list { margin: 0; padding: 0; list-style: none; border-top: 1px solid var(--line); }
  .symbol-row {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 10rem) auto;
    gap: 8px 12px;
    align-items: center;
    padding: 10px 0;
    border-bottom: 1px solid var(--line);
  }
  .symbol-data { display: grid; gap: 3px; min-width: 0; overflow-wrap: anywhere; }
  .symbol-data .muted { font-size: 12px; }
  .symbol-data code { white-space: nowrap; }
  .symbol-coverage { margin: 0; color: var(--quiet); font-size: 13px; font-variant-numeric: tabular-nums; }
  .symbol-coverage.warning { color: var(--warning); }
  .add-symbol { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: end; gap: 10px; }
  .market-data-link { justify-self: start; }

  .replay-workspace {
    display: grid;
    grid-template-columns: minmax(212px, .62fr) minmax(0, 1.65fr);
    align-items: start;
    gap: 12px;
    reading-flow: grid-rows;
  }
  .replay-workspace .replay-record { grid-column: 1; grid-row: 1; align-self: stretch; }
  .replay-workspace .replay-chart { grid-column: 2; grid-row: 1; }
  .replay-workspace .panel-heading { align-items: baseline; padding: 8px 15px; border-bottom-color: var(--line); }
  .chart-heading h1 { font-weight: 680; letter-spacing: -.025em; }
  .chart-heading h1 + p { margin-top: 4px; }
  .chart-heading label { margin-inline-start: auto; }
  .clock {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 4px 12px;
    font-size: 12px;
  }
  .clock strong { color: var(--ink); }
  .stage { position: relative; --plot-height: clamp(320px, 55vh, 620px); }
  .stage :global(.chart) {
    height: var(--plot-height);
    /* Keep the chart's canvas layers below the replay controls. */
    isolation: isolate;
  }
  .stage :global(.plot-message), .stage .empty-plot { min-height: calc(var(--plot-height) + 44px); }
  .empty-plot {
    min-height: 260px;
    display: flex;
    flex-direction: column;
    justify-content: center;
    align-items: center;
    gap: 8px;
    padding: 20px 16px;
    text-align: center;
    background: var(--shelf);
    color: var(--quiet);
  }
  .chart-message {
    position: absolute;
    z-index: 1;
    inset: 12px auto auto 12px;
    padding: 5px 8px;
    pointer-events: none;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--shelf);
    color: var(--quiet);
    font-size: 13px;
  }
  .transport {
    position: absolute;
    z-index: 2;
    inset: auto 50% 79px auto;
    transform: translateX(50%);
    width: max-content;
    max-width: calc(100% - 16px);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 4px;
    padding: 4px;
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 10px;
    box-shadow: 0 3px 12px #17283224;
  }
  .transport button { white-space: nowrap; padding-inline: 8px; }
  .transport button.secondary:not(:disabled) { border-color: transparent; color: var(--ink); }
  .transport button.secondary:hover:not(:disabled) { border-color: var(--line); }
  .transport button[aria-label] { min-width: 42px; }
  .transport label, .chart-heading label { display: flex; align-items: center; gap: 5px; }
  select, input {
    display: block;
    min-height: 42px;
    max-width: 100%;
    padding: 4px 8px;
    color: var(--ink);
    background: var(--panel);
    border: 1px solid var(--line);
    border-radius: 8px;
    font: inherit;
  }
  label { color: var(--quiet); font-size: 13px; }
  .evidence, .empty-record, .setup-content { padding: 12px 16px; }
  .event-picker {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    padding: 5px 12px;
    border-top: 1px solid var(--line);
  }
  .event-picker select { flex: 1 1 200px; min-width: 0; }
  .verdict {
    padding: 9px 11px;
    background: var(--active);
    border-radius: 8px;
  }
  .verdict h3 { color: var(--accent); font-size: 27px; font-weight: 680; line-height: 1.05; letter-spacing: -.025em; margin: 0 0 6px; }
  .verdict h3.warning { color: var(--warning); }
  .verdict p { color: var(--quiet); font-size: 13px; }
  .evidence-metrics, .account-metrics, .settings-metrics {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(106px, 1fr));
    gap: 8px 12px;
    padding-block: 8px;
    overflow-wrap: anywhere;
  }
  .evidence-metrics dd, .account-metrics dd, .settings-metrics dd { font-weight: 650; }
  .event-candle, .order-id { margin-top: 8px; }
  .links { display: grid; gap: 4px; list-style: none; padding: 0; margin: 8px 0 0; }
  .links button { text-align: start; justify-content: start; width: 100%; }
  .replay-context { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 0 18px; align-items: start; }
  .setup-workspace { grid-template-columns: minmax(0, 1.5fr) minmax(240px, 1fr); }
  .setup-review { border-top: 3px solid var(--accent); }
  .replay-context > details { background: transparent; border: 0; border-top: 1px solid var(--line); border-radius: 0; padding-inline: 4px; }
  .replay-context > details > summary { color: var(--ink); font-weight: 650; }
  .replay-context details[open] summary { font-weight: 650; }
  .replay-context code { font-size: 12px; }
  .result-links { display: flex; flex-wrap: wrap; gap: 8px; }
  .result-metrics { padding: 12px 16px; }
  .equity-table { overflow: auto; max-height: 260px; }
  .setup-column { display: grid; gap: 12px; min-width: 0; }
  .periods, .field-pair { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 10px; }
  .periods label { display: grid; gap: 8px; }
  .periods input { width: 100%; }
  .setup-content, .replay-setup, .fixed-settings { display: grid; gap: 8px; }
  .setup-content > :is(a, button) { justify-self: start; }
  .fixed-settings.field-pair { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  .fixed-settings dd { margin-top: 4px; padding: 7px 8px; background: var(--shelf); border: 1px solid var(--line); border-radius: 8px; overflow-wrap: anywhere; }
  .settings-metrics { grid-template-columns: minmax(0, 1fr); padding-block: 0; }

  @media (max-width: 800px) {
    .setup-workspace { grid-template-columns: minmax(0, 1fr); }
  }

  @media (max-width: 720px) {
    .replay-workspace, .replay-context { grid-template-columns: minmax(0, 1fr); }
    .replay-workspace .replay-chart, .replay-workspace .replay-record { grid-column: auto; grid-row: auto; }
  }
  @media (max-width: 420px) {
    .shared-dates .field-pair { grid-template-columns: minmax(0, 1fr); }
    .symbol-row { grid-template-columns: minmax(0, 1fr) auto; }
    .symbol-coverage { grid-row: 2; }
    .symbol-row button { grid-row: 1 / 3; grid-column: 2; }
  }
</style>
