<script lang="ts">
  import { onMount } from 'svelte'
  import { validateParameters, type Catalog, type Definition, type Parameters } from './strategy-settings'
  import { backtestRequest, runUrl, type Capabilities, type Input, type Run } from './backtests'
  import SnapshotImport from './SnapshotImport.svelte'
  import { marketDateRange, type SnapshotCatalogEntry } from './market-data'

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  const query = new URLSearchParams(location.search)
  const strategy = query.get('strategy')
  const version = query.get('version')
  const build = query.get('workerChecksum')
  let definition = $state<Definition>()
  let catalogFailed = $state(false)
  let capabilities = $state<Capabilities>()
  let submitting = $state(false)
  let launchError = $state('')
  const parameters = readParameters(query.get('parameters'))
  const legacyLookbacks = query.has('fast') && query.has('slow')
    ? { fastPeriod: Number(query.get('fast')), slowPeriod: Number(query.get('slow')) }
    : {}

  function readParameters(raw: string | null): Parameters {
    if (!raw) return {}
    try {
      const parsed: unknown = JSON.parse(raw)
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) {
        return Object.fromEntries(Object.entries(parsed).filter(([, value]) => typeof value === 'number' && Number.isFinite(value)))
      }
    } catch { /* An invalid draft has no displayable parameters. */ }
    return {}
  }

  const lifecycle = new AbortController()
  let snapshots = $state.raw<SnapshotCatalogEntry[]>()
  const stockPool = (query.get('symbols') ?? query.get('symbol') ?? '').split(',').map(symbol => symbol.trim()).filter(Boolean)
  const initialRevision = query.get('revision') ?? ''
  const savedRevisions = readRevisions()
  function readRevisions(): string[] {
    try {
      const values: unknown = JSON.parse(query.get('revisions') ?? '[]')
      if (Array.isArray(values) && values.every(value => typeof value === 'string')) return values
    } catch { /* No saved revision selection. */ }
    return []
  }
  let selections = $state<Record<string, string>>(Object.fromEntries(stockPool.map((symbol, index) =>
    [symbol, savedRevisions[index] ?? (index === 0 ? initialRevision : '')])))
  let symbols = $derived(stockPool.length ? stockPool : [''])
  let missing = $derived(symbols.filter(symbol => {
    const row = snapshots?.find(snapshot => snapshot.revision === selections[symbol] && (!symbol || snapshot.symbol === symbol))
    return !row || !usableSnapshot(row) || (from && from < row.firstDate) || (to && to > row.lastDate)
  }))
  let from = $state(query.get('sessionDate') ?? '')
  let to = $state(query.get('endSessionDate') ?? query.get('sessionDate') ?? '')
  let amount = $state<number | undefined>(query.has('amount') ? Number(query.get('amount')) : undefined)
  let charge = $state<number | undefined>(Number(query.get('charge') ?? 0))
  let profile = $state(query.get('costProfile') ?? (Number(query.get('charge')) ? 'fixed' : 'none'))
  const tariff = $derived(capabilities?.brokerTariffs?.find(item => item.id.type === profile))
  const validProfile = $derived(profile === 'none' || profile === 'fixed' || (!!tariff && supported?.supportsBrokerTariffs !== false))
  let slippage = $state<number | undefined>(Number(query.get('slippage') ?? 0))
  let effective = $derived(definition && validateParameters(definition, { ...legacyLookbacks, ...parameters }))
  let supported = $derived(definition && capabilities?.versions.find(item => item.strategy === definition?.id && item.version === definition.version))
  let observations = $state.raw<Input['observations']>()
  let observationName = $state('')
  let observationError = $state('')
  let loadingObservations = $state(false)
  const sourceRun = query.get('observationsFromRun')
  const readyForObservations = $derived(!supported?.observationFile || (!!observations && !loadingObservations))

  function usableSnapshot(snapshot: SnapshotCatalogEntry) {
    return !supported?.observationFile || (snapshot.adjustmentPolicy === 'raw' && !!snapshot.sessionDates?.length)
  }

  async function readObservations(file: File | undefined) {
    observations = undefined
    observationName = ''
    observationError = ''
    if (!file) return
    loadingObservations = true
    try {
      const parsed: unknown = JSON.parse(await file.text())
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error()
      observations = parsed as Input['observations']
      observationName = file.name
    } catch {
      observationError = 'Select a valid JSON observation file.'
    } finally { loadingObservations = false }
  }

  async function restoreObservations(id: string) {
    loadingObservations = true
    try {
      const saved = await backtestRequest<Run>('/' + encodeURIComponent(id), lifecycle.signal, onSignedOut)
      if (!saved.inputs.observations || saved.inputs.strategy !== strategy || String(saved.inputs.version) !== version) throw new Error()
      observations = saved.inputs.observations
      observationName = 'Copied from the saved run'
    } catch {
      if (!lifecycle.signal.aborted) observationError = 'Saved observations could not be loaded. Select the file again.'
    } finally { loadingObservations = false }
  }
  function validCost(value: number | undefined) {
    return capabilities && value !== undefined && Number.isFinite(value)
      && value >= 0 && Math.round(value * 100) <= capabilities.maxCostPaise
  }
  let costValid = $derived(validProfile && validCost(slippage) && (profile !== 'fixed' || validCost(charge)))

  async function start(event: SubmitEvent) {
    event.preventDefault()
    if (!definition || !effective || !supported || !stockPool.length || missing.length || !from || !to
      || to < from || !amount || !readyForObservations || slippage === undefined || !costValid || submitting) return
    const input: Input = {
      strategy: definition.id, version: definition.version, parameters: effective,
      stocks: stockPool.map(symbol => ({ symbol, revision: selections[symbol] })),
      ...(supported.observationFile ? { observations } : {}),
      from, to, startingCashPaise: Math.round(amount * 100),
      costs: {
        chargePaise: profile === 'fixed' ? Math.round((charge ?? 0) * 100) : 0,
        slippagePaise: Math.round(slippage * 100),
        ...(tariff ? { broker: tariff.id } : {}),
      },
    }
    submitting = true
    launchError = ''
    try {
      const result = await backtestRequest<{ id: number }>('', lifecycle.signal, onSignedOut, {
        method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(input),
      })
      location.assign(runUrl(result.id))
    } catch (error) {
      if (!lifecycle.signal.aborted) launchError = error instanceof Error ? error.message : 'Could not start the backtest.'
    } finally { submitting = false }
  }
  let failed = $state(false)

  async function load() {
    failed = false
    try {
      const response = await fetch('/api/market-data/snapshots', { signal: lifecycle.signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const result = await response.json()
      if (!lifecycle.signal.aborted) snapshots = result
    } catch {
      if (!lifecycle.signal.aborted) failed = true
    }
  }
  async function loadDefinition() {
    if (!strategy) return
    catalogFailed = false
    try {
      const response = await fetch('/api/strategies/catalog', { signal: lifecycle.signal, cache: 'no-store' })
      if (response.status === 401) onSignedOut()
      if (!response.ok) throw new Error()
      const catalog: Catalog = await response.json()
      definition = catalog.strategies.find(item => (item.id === strategy && String(item.version) === version)
        || (item.id === version && item.label.toLowerCase() === strategy.toLowerCase()))
      capabilities = await backtestRequest<Capabilities>('/capabilities', lifecycle.signal, onSignedOut)
      if (sourceRun && supported?.observationFile) void restoreObservations(sourceRun)
    } catch {
      if (!lifecycle.signal.aborted) catalogFailed = true
    }
  }
  onMount(() => {
    void load()
    void loadDefinition()
    return () => lifecycle.abort()
  })
</script>

<header class="bt-heading">
  <div><a class="text-action" href="/backtests">← Back to Backtests</a><h1>Backtest setup</h1></div>
</header>
<section class="card" aria-labelledby="draft-title">
  <div class="card-head"><div><h2 id="draft-title">Draft from Strategies</h2><p>Review the strategy configuration before setting up a backtest.</p></div></div>
  <dl class="allocation">
    <div><dt>Strategy</dt><dd>{definition?.label ?? strategy ?? 'No strategy selected'}</dd></div>
    <div><dt>Version</dt><dd>{version ?? 'No version selected'}</dd></div>
    <div><dt>Build</dt><dd class="build">{supported ? 'Current deployed build (pinned at launch)' : build || 'No build available'}</dd></div>
    <div><dt>Stock pool</dt><dd>{stockPool.length ? stockPool.join(', ') : 'No symbols selected'}</dd></div>
    {#each Object.entries(effective ?? parameters) as [key, value] (key)}
      {@const field = definition?.fields.find(item => item.key === key)}
      <div><dt>{field?.label ?? key}</dt><dd>{value}{field?.unit ? ' ' + field.unit : ''}</dd></div>
    {/each}
  </dl>
  {#if definition}<p>{definition.requires}</p>{/if}
  {#if catalogFailed}
    <p role="alert">The strategy definition could not load.</p>
    <button class="action" type="button" onclick={loadDefinition}>Retry</button>
  {/if}
  <div class="card-actions"><a class="action" href="/strategies">Back to Strategies</a></div>
</section>
<section class="card" aria-labelledby="inputs-title">
  <h2 id="inputs-title">Backtest inputs</h2>
  <form class="setup-form" onsubmit={start}>
    {#each symbols as symbol (symbol)}
      {@const choices = snapshots?.filter(snapshot => !symbol || snapshot.symbol === symbol) ?? []}
      <label>Candle snapshot revision{symbol ? ' · ' + symbol : ''}
        <select value={selections[symbol] ?? ''} onchange={event => { selections[symbol] = event.currentTarget.value }}>
          <option value="">Choose a snapshot</option>
          {#if selections[symbol] && !choices.some(item => item.revision === selections[symbol])}
            <option value={selections[symbol]} disabled>Unavailable revision · {selections[symbol].slice(0, 12)}</option>
          {/if}
          {#each choices as snapshot (snapshot.revision)}
            <option value={snapshot.revision} disabled={!usableSnapshot(snapshot)}>{snapshot.symbol} · {marketDateRange(snapshot.firstDate, snapshot.lastDate)} · {snapshot.source} · {usableSnapshot(snapshot) ? snapshot.revision.slice(0, 12) : 'Raw candles and range calendar required'}</option>
          {/each}
        </select>
      </label>
    {/each}
    {#if failed}
      <p role="alert">Candle snapshot revisions could not load.</p><button class="action" type="button" onclick={load}>Retry</button>
    {:else if !snapshots}
      <p role="status">Loading candle snapshot revisions…</p>
    {:else if !snapshots.length}
      <p role="status">No candle snapshot revisions are available. Import candles below.</p>
    {/if}
    <div class="order-range-fields">
      <label>From <input type="date" required bind:value={from} /></label>
      <label>To <input type="date" required bind:value={to} /></label>
    </div>
    {#if from && to && from > to}
      <p role="alert">To must be on or after From.</p>
    {:else if snapshots && missing.length}
      <p role="status">No selected candle snapshot covers the requested range{missing[0] ? ' for ' + missing.join(', ') : ''}.</p>
    {/if}
    {#if supported?.observationFile}
      <label>Historical observations (JSON)
        <input type="file" accept=".json,application/json" disabled={loadingObservations} onchange={event => void readObservations(event.currentTarget.files?.[0])} />
      </label>
      {#if supported.observationHelp}<p>{supported.observationHelp}</p>{/if}
      {#if observationName}<p role="status">{observationName}</p>{/if}
      {#if observationError}<p role="alert">{observationError}</p>{/if}
    {/if}
    <label>Starting capital (INR) <input type="number" required min="1" step="0.01" bind:value={amount} /></label>
    <label>Broker and transaction charges
      <select bind:value={profile}>
        <option value="none">None (no brokerage or transaction taxes)</option>
        {#each (supported?.supportsBrokerTariffs !== false ? capabilities?.brokerTariffs : []) ?? [] as item (item.id.type)}
          <option value={item.id.type}>{item.label} · NSE cash equity tariff</option>
        {/each}
        <option value="fixed">Custom fixed charge</option>
        {#if !validProfile}<option value={profile} disabled>Saved tariff unavailable</option>{/if}
      </select>
    </label>
    {#if tariff}
      <p>Uses the selected versioned tariff for simulated brokerage and transaction levies. No broker connection is needed. Buy-and-hold comparison and win rates are not available for this tariff.</p>
    {:else if profile === 'fixed'}
        <label>Fixed charge per fill (INR) <input type="number" required min="0" max={capabilities ? capabilities.maxCostPaise / 100 : undefined} step="0.01" bind:value={charge} /></label>
    {/if}
    <label>Adverse slippage per share (INR) <input type="number" required min="0" max={capabilities ? capabilities.maxCostPaise / 100 : undefined} step="0.01" bind:value={slippage} /></label>
    {#if launchError}<p role="alert">{launchError}</p>{/if}
    {#if capabilities && !supported}
      <p role="status">{definition?.label ?? 'This strategy version'} is research-only in Backtests. Changing dates, candle snapshots, or charges will not enable it. {definition?.requires ?? ''}</p>
      <a class="text-action" href="/strategies">Choose a strategy marked Ready to backtest</a>
    {/if}
    {#if supported && !effective}<p role="alert">The draft has invalid or missing strategy settings. Return to Strategies to choose them.</p>{/if}
    <div class="card-actions">
      <button class="action primary" type="submit" disabled={!supported || !effective || !stockPool.length || Boolean(missing.length) || !from || !to || to < from || !amount || !readyForObservations || !costValid || submitting}>
        {submitting ? 'Starting…' : 'Start backtest'}
      </button>
    </div>
  </form>
</section>
<details class="card">
  <summary>Import candle data</summary>
  <SnapshotImport onSessionExpired={onSignedOut} onImported={snapshot => {
    const symbol = stockPool.length ? snapshot.symbol : ''
    if (!stockPool.length || stockPool.includes(symbol)) selections[symbol] = snapshot.revision
    from ||= snapshot.sessionDate
    to ||= from
    void load()
  }} />
</details>

<style>
  .setup-form { display: grid; max-width: 32rem; gap: 12px; margin-top: 12px; }
  .build { overflow-wrap: anywhere; }
</style>
