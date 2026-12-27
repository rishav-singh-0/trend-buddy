<script lang="ts">
  import { onMount } from 'svelte'
  import { validateParameters, type Catalog, type Definition, type Parameters } from './strategy-settings'
  import { backtestRequest, inr, runUrl, type Capabilities, type Input, type Run } from './backtests'
  import SnapshotImport from './SnapshotImport.svelte'
  import BacktestPeriod from './BacktestPeriod.svelte'
  import SetupPicker from './SetupPicker.svelte'
  import { marketDate } from './market-data'
  import './design/backtest-setup.css'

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
  const stockPool = (query.get('symbols') ?? query.get('symbol') ?? '').split(',').map(symbol => symbol.trim()).filter(Boolean)
  let from = $state(readDate(query.get('sessionDate')))
  let to = $state(readDate(query.get('endSessionDate') ?? query.get('sessionDate')))
  function readDate(value: string | null) {
    if (!value || !/^\d{4}-\d{2}-\d{2}$/.test(value) || value.startsWith('0000')) return ''
    const date = new Date(value + 'T12:00:00Z')
    return Number.isFinite(date.getTime()) && date.toISOString().slice(0, 10) === value ? value : ''
  }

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

  const brokerOptions = $derived([
    { value: 'none', label: 'No charges', detail: 'No brokerage or transaction taxes' },
    ...(supported?.supportsBrokerTariffs !== false ? capabilities?.brokerTariffs ?? [] : []).map(item => ({
      value: item.id.type, label: item.label, detail: 'NSE cash equity tariff',
    })),
    { value: 'fixed', label: 'Custom fixed charge', detail: 'Set a charge per fill' },
  ])
  const validAmount = $derived(amount !== undefined && amount >= 1 && Number.isFinite(amount))
  const inputError = $derived(from && to && from > to ? 'The end date must be on or after the start date.'
    : amount !== undefined && !validAmount ? 'Enter starting capital of at least ₹1.'
    : capabilities && !validProfile ? 'The saved tariff is unavailable. Choose another option.'
    : capabilities && !validCost(slippage) ? 'Enter slippage between ₹0 and ' + inr(capabilities.maxCostPaise) + '.'
    : capabilities && profile === 'fixed' && !validCost(charge) ? 'Enter a fixed charge between ₹0 and ' + inr(capabilities.maxCostPaise) + '.' : '')
  const canStart = $derived(!!(supported && effective && stockPool.length && from && to && to >= from
    && validAmount && readyForObservations && costValid && !submitting))
  const summary = $derived([
    from && to ? marketDate(from) + ' – ' + marketDate(to) : 'Choose a date range',
    validAmount && amount !== undefined ? inr(Math.round(amount * 100)) : 'Enter starting capital',
    profile === 'fixed' && charge !== undefined ? inr(Math.round(charge * 100)) + '/fill'
      : brokerOptions.find(option => option.value === profile)?.label,
    slippage ? inr(Math.round(slippage * 100)) + '/share slippage' : 'No slippage',
  ].filter(Boolean).join(' · '))

  async function start(event: SubmitEvent) {
    event.preventDefault()
    if (!canStart || !definition || !effective || !supported || amount === undefined || slippage === undefined) return
    const input: Input = {
      strategy: definition.id, version: definition.version, parameters: effective,
      stocks: stockPool.map(symbol => ({ symbol })),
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
<form class="setup-preview-form" onsubmit={start} oninput={() => { launchError = '' }}>
  <BacktestPeriod bind:from={() => from, value => { from = value; launchError = '' }}
    bind:to={() => to, value => { to = value; launchError = '' }} />
  <section class="card setup-costs" aria-labelledby="setup-costs-label">
    <h2 id="setup-costs-label">Capital &amp; costs</h2>
    <label class="setup-number">Starting capital (INR)
      <input type="number" required min="1" step="0.01" inputmode="decimal" bind:value={amount} />
    </label>
    <div class="setup-number setup-broker">
      <span>Broker and transaction charges</span>
      <SetupPicker label="Broker and transaction charges" options={brokerOptions} value={profile}
        onchange={value => { profile = value; launchError = '' }} />
    </div>
    {#if profile === 'fixed'}
      <label class="setup-number">Fixed charge per fill (INR)
        <input type="number" required min="0" max={capabilities ? capabilities.maxCostPaise / 100 : undefined} step="0.01" inputmode="decimal" bind:value={charge} />
      </label>
    {/if}
    <label class="setup-number">Adverse slippage per share (INR)
      <input type="number" required min="0" max={capabilities ? capabilities.maxCostPaise / 100 : undefined} step="0.01" inputmode="decimal" aria-describedby="setup-slippage-hint" bind:value={slippage} />
      <small id="setup-slippage-hint">Use 0 for no slippage.</small>
    </label>
    {#if tariff}
      <p class="setup-wide">Uses the selected versioned tariff for simulated brokerage and transaction levies. No broker connection is needed. Buy-and-hold comparison and win rates are not available for this tariff.</p>
    {/if}
  </section>
  {#if supported?.observationFile}
    <section class="card setup-observations" aria-label="Historical observations">
      <label class="setup-number">Historical observations (JSON)
        <input type="file" accept=".json,application/json" disabled={loadingObservations} onchange={event => void readObservations(event.currentTarget.files?.[0])} />
      </label>
      {#if supported.observationHelp}<p>{supported.observationHelp}</p>{/if}
      {#if observationName}<p role="status">{observationName}</p>{/if}
      {#if observationError}<p role="alert">{observationError}</p>{/if}
    </section>
  {/if}
  {#if capabilities && !supported}
    <p role="status">{definition?.label ?? 'This strategy version'} is research-only in Backtests. Changing dates or charges will not enable it. {definition?.requires ?? ''}</p>
    <a class="text-action" href="/strategies">Choose a strategy marked Ready to backtest</a>
  {/if}
  {#if supported && !effective}<p role="alert">The draft has invalid or missing strategy settings. Return to Strategies to choose them.</p>{/if}
  <footer class="setup-summary">
    <output aria-live="polite" data-error={launchError || inputError ? '' : undefined}>{launchError || inputError || summary}</output>
    <button class="action primary" type="submit" disabled={!canStart}>
      {submitting ? 'Checking and fetching market data…' : 'Start backtest'}
    </button>
  </footer>
</form>
<details class="card">
  <summary>Import candle data</summary>
  <SnapshotImport allowHistoryAssignment onSessionExpired={onSignedOut} onImported={snapshot => {
    if (!stockPool.includes(snapshot.symbol)) return
    launchError = ''
    from ||= snapshot.sessionDate
    to ||= from
  }} />
</details>

<style>
  .build { overflow-wrap: anywhere; }
</style>
