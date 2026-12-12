<script lang="ts">
  import { onMount } from 'svelte'
  import BacktestHistory from './BacktestHistory.svelte'
  import ReplayPresets from './ReplayPresets.svelte'
  import { marketDateRange, type SnapshotCatalogEntry } from './market-data'
  import { compiledBuildLabel, fetchCompiledBuilds, validateLookbacks, type CompiledBuild } from './replay-settings'

  type Preset = { name: string; fastPeriod: number; slowPeriod: number }
  type Presets = { strategy: string; presets: Preset[] }

  let { onSignedOut }: { onSignedOut?: () => void } = $props()

  const lifecycle = new AbortController()
  const slug = location.pathname.replace(/^\/strategies\/?|\/$/g, '')
  const params = new URLSearchParams(location.search)
  const presetName = params.get('preset') ?? 'Defaults'
  const requestedBuild = params.get('workerChecksum')
  const title = 'Infosys SMA crossover'
  const knownStrategy = 'infosys-sma-cross-v1'

  let catalog = $state.raw<Presets>()
  let builds = $state.raw<CompiledBuild[]>([])
  let workerChecksum = $state(requestedBuild ?? '')
  let selectedBuild = $derived(builds.find((build) => build.workerChecksum === workerChecksum))
  let missingBuild = $derived(Boolean(workerChecksum && !selectedBuild))
  let loading = $state(true)
  let error = $state('')
  let fastPeriod = $state<number>()
  let slowPeriod = $state<number>()
  let defaults = $derived(catalog?.presets.find(({ name }) => name === 'Defaults'))
  let customPresets = $derived(catalog?.presets.filter(({ name }) => name !== 'Defaults') ?? [])
  let validLookbacks = $derived(validateLookbacks(fastPeriod, slowPeriod))
  let snapshots = $state.raw<SnapshotCatalogEntry[]>()
  let snapshotError = $state('')
  let symbol = $state('')
  let revision = $state('')
  let symbols = $derived([...new Set(snapshots?.map(({ symbol }) => symbol))])
  let symbolSnapshots = $derived(snapshots?.filter((snapshot) => snapshot.symbol === symbol) ?? [])
  let selectedSnapshot = $derived(symbolSnapshots.find((snapshot) => snapshot.revision === revision) ?? symbolSnapshots[0])

  async function loadSnapshots() {
    snapshotError = ''
    try {
      const response = await fetch('/api/market-data/snapshots', { cache: 'no-store', signal: lifecycle.signal })
      if (lifecycle.signal.aborted) return
      if (response.status === 401) onSignedOut?.()
      if (!response.ok) throw new Error()
      const available: SnapshotCatalogEntry[] = await response.json()
      if (!lifecycle.signal.aborted) snapshots = available
    } catch {
      if (!lifecycle.signal.aborted) snapshotError = 'Could not load symbols from Market Data.'
    }
  }

  async function load() {
    loading = true
    error = ''
    try {
      const [response, compiled] = await Promise.all([
        fetch('/api/strategies/sma/presets', { cache: 'no-store', signal: lifecycle.signal }),
        fetchCompiledBuilds(lifecycle.signal),
      ])
      if ([response, compiled].some(({ status }) => status === 401) && !lifecycle.signal.aborted) onSignedOut?.()
      if (!response.ok || !compiled.ok) throw new Error('Strategy versions and presets could not load.')
      const [result, available]: [Presets, CompiledBuild[]] = await Promise.all([response.json(), compiled.json()])
      if (lifecycle.signal.aborted) return
      catalog = result
      builds = available.filter(({ strategyVersion }) => strategyVersion === result.strategy)
      if (!workerChecksum) workerChecksum = builds[0]?.workerChecksum ?? ''
      const selected = result.presets.find(({ name }) => name === presetName)
        ?? result.presets.find(({ name }) => name === 'Defaults')
      fastPeriod = selected?.fastPeriod
      slowPeriod = selected?.slowPeriod
    } catch {
      if (!lifecycle.signal.aborted) error = 'Strategy versions and presets could not load.'
    } finally {
      loading = false
    }
  }

  function detailLink(strategy: string, preset?: string, checksum?: string) {
    const query = new URLSearchParams()
    if (preset) query.set('preset', preset)
    if (checksum) query.set('workerChecksum', checksum)
    return `/strategies/${encodeURIComponent(strategy)}${query.size ? '?' + query : ''}`
  }

  function setupLink(fast: number, slow: number, snapshot?: SnapshotCatalogEntry) {
    const query = new URLSearchParams({ fast: String(fast), slow: String(slow) })
    if (selectedBuild) query.set('workerChecksum', selectedBuild.workerChecksum)
    if (snapshot) {
      query.set('symbol', snapshot.symbol)
      query.set('revision', snapshot.revision)
      query.set('sessionDate', snapshot.sessionDates?.at(-1) ?? snapshot.lastDate)
    }
    return '/backtests/setup?' + query
  }

  onMount(() => {
    void load()
    if (slug === knownStrategy) void loadSnapshots()
    return () => lifecycle.abort()
  })
</script>

{#snippet status()}
  {#if loading}
    <p class="body muted" role="status">Loading strategies…</p>
  {:else if error}
    <div class="body actions">
      <p class="warning" role="alert">{error}</p>
      <button type="button" class="secondary" onclick={load}>Retry</button>
    </div>
  {/if}
{/snippet}

{#snippet strategyCard(strategy: string, preset: Preset | undefined)}
  <article class="panel strategy-card">
    <div>
      <h3>{preset && preset.name !== 'Defaults' ? preset.name : title}</h3>
      <p class="muted">{strategy}</p>
    </div>
    {#if preset}
      <dl class="parameters">
        <div><dt>Fast average</dt><dd>{preset.fastPeriod} candles</dd></div>
        <div><dt>Slow average</dt><dd>{preset.slowPeriod} candles</dd></div>
      </dl>
    {/if}
    <div class="actions">
      <a class="button secondary-link" href={detailLink(strategy, preset?.name)}>Open strategy</a>
      {#if preset && selectedBuild}
        <a class="text-action" href={setupLink(preset.fastPeriod, preset.slowPeriod)}>Configure backtest</a>
      {/if}
    </div>
  </article>
{/snippet}

<header class="page-header">
  {#if slug}<a class="text-action" href="/strategies">All strategies</a>{/if}
  <h1>{slug === knownStrategy ? title : slug ? 'Strategy' : 'Strategies'}</h1>
</header>

{#if loading || error}
  <div class="panel">{@render status()}</div>
{:else if !slug && catalog}
  <section class="group" aria-labelledby="compiled-versions">
    <h2 id="compiled-versions">Compiled versions</h2>
    <div class="panel body">
      {#each builds as build (build.workerChecksum)}
        <p><a href={detailLink(build.strategyVersion, undefined, build.workerChecksum)}>{compiledBuildLabel(build)}</a> · {build.runtime}</p>
      {:else}
        <p role="status">No compiled versions are available on this deployment.</p>
      {/each}
      {#if missingBuild}<p class="warning" role="status">The selected compiled build is unavailable.</p>{/if}
    </div>
  </section>
  <section class="group" aria-labelledby="my-strategies">
    <h2 id="my-strategies">My strategies</h2>
    {#if customPresets.length}
      <div class="cards">
        {#each customPresets as preset (preset.name)}
          {@render strategyCard(catalog.strategy, preset)}
        {/each}
      </div>
    {:else}
      <p class="panel body muted">No saved presets. Open a built-in strategy to save your settings.</p>
    {/if}
  </section>
  <section class="group" aria-labelledby="built-in-strategies">
    <h2 id="built-in-strategies">Built-in strategies</h2>
    <div class="cards">{@render strategyCard(catalog.strategy, defaults)}</div>
  </section>
{:else if catalog && slug === catalog.strategy}
  <div class="detail">
    <div class="column">
      <section class="panel" aria-labelledby="compiled-version">
        <header class="panel-heading"><h2 id="compiled-version">Compiled version</h2></header>
        <div class="body">
          {#if builds.length}
            <label>Compiled build
              <select bind:value={workerChecksum}>
                {#if missingBuild}
                  <option value={workerChecksum} disabled>Unavailable build · {workerChecksum.slice(0, 12)}</option>
                {/if}
                {#each builds as build (build.workerChecksum)}
                  <option value={build.workerChecksum}>{compiledBuildLabel(build)}</option>
                {/each}
              </select>
            </label>
          {/if}
          {#if missingBuild}
            <p class="warning" role="status">The selected compiled build is unavailable.</p>
          {:else if !selectedBuild}
            <p role="status">No compiled build is available on this deployment.</p>
          {:else}
            <p class="muted">{selectedBuild.runtime} · {selectedBuild.target}</p>
          {/if}
        </div>
      </section>
      <section class="panel" aria-labelledby="preset-backtest">
        <header class="panel-heading"><h2 id="preset-backtest">Preset and backtest</h2></header>
        <div class="body configuration">
          <ReplayPresets {fastPeriod} {slowPeriod} {onSignedOut} initialPresets={catalog}
            initialPreset={presetName} showVersion={false}
            onSelect={(preset) => { fastPeriod = preset.fastPeriod; slowPeriod = preset.slowPeriod }} />
          <form onsubmit={(event) => {
            event.preventDefault()
            if (validLookbacks && selectedBuild) location.assign(setupLink(validLookbacks.fastPeriod, validLookbacks.slowPeriod, selectedSnapshot))
          }}>
            <div class="lookbacks">
              <label>Fast average
                {#if defaults}<small>Default {defaults.fastPeriod} candles</small>{/if}
                <input type="number" min="1" max="374" step="1" required bind:value={fastPeriod} />
              </label>
              <label>Slow average
                {#if defaults}<small>Default {defaults.slowPeriod} candles</small>{/if}
                <input type="number" min="2" max="375" step="1" required bind:value={slowPeriod} />
              </label>
            </div>
            <label>Backtest symbol
              <select value={symbol} onchange={(event) => { symbol = event.currentTarget.value; revision = '' }}>
                <option value="">Choose in backtest setup</option>
                {#each symbols as availableSymbol (availableSymbol)}
                  <option value={availableSymbol}>{availableSymbol}</option>
                {/each}
              </select>
            </label>
            {#if symbolSnapshots.length > 1}
              <label>Market data snapshot
                <select value={selectedSnapshot?.revision} onchange={(event) => revision = event.currentTarget.value}>
                  {#each symbolSnapshots as snapshot (snapshot.revision)}
                    <option value={snapshot.revision}>{marketDateRange(snapshot.firstDate, snapshot.lastDate)} · {snapshot.source} · {snapshot.adjustmentPolicy} · {snapshot.revision.slice(0, 12)}</option>
                  {/each}
                </select>
              </label>
            {/if}
            {#if snapshotError}
              <p class="warning" role="status">{snapshotError}</p>
              <button type="button" class="secondary" onclick={loadSnapshots}>Reload symbols</button>
            {:else if !snapshots}
              <p class="muted" role="status">Loading symbols…</p>
            {:else if !symbols.length}
              <a href="/market-data">Import candles to select a symbol</a>
            {/if}
            {#if !validLookbacks}
              <p class="warning" role="status">Enter two whole numbers with a fast lookback below the slow lookback and a slow lookback of at most 375.</p>
            {/if}
            <button type="submit" disabled={!validLookbacks || !selectedBuild}>Configure backtest</button>
          </form>
        </div>
      </section>
    </div>
    <div class="column">
      <section class="panel" aria-labelledby="strategy-rules">
        <header class="panel-heading"><h2 id="strategy-rules">Rules and required inputs</h2></header>
        <div class="body rules">
          <div><h3>Entry and exit</h3><p>The strategy buys on an upward crossover, sells on a downward crossover, and closes any remaining position at the session cutoff.</p></div>
          <div><h3>Hold or skip</h3><p>The strategy holds when there is no crossover that changes its position and skips evaluation when a required candle is missing.</p></div>
          <div><h3>Required data</h3><p>Consecutive one-minute closes for the selected symbol for both lookbacks.</p></div>
        </div>
      </section>
      <section class="panel" aria-labelledby="strategy-paper">
        <header class="panel-heading"><h2 id="strategy-paper">Paper trading</h2></header>
        <div class="body">
          <p class="muted">This version is available for backtesting. Paper runs use the recorded Infosys entry strategies.</p>
          <a class="text-action" href="/paper">Open Paper</a>
        </div>
      </section>
      <BacktestHistory {onSignedOut} strategy={catalog.strategy} />
    </div>
  </div>
{:else}
  <div class="panel body">
    <p role="status">No compiled version is available for this strategy.</p>
  </div>
{/if}

<style>
  .page-header { display: grid; justify-items: start; align-content: center; min-height: 42px; }
  .group, .column, .configuration, form, .rules { display: grid; gap: 12px; align-content: start; }
  .cards { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 270px), 1fr)); gap: 12px; }
  .strategy-card { display: grid; align-content: start; gap: 10px; padding: 14px; }
  .parameters, .actions, .lookbacks { display: flex; flex-wrap: wrap; gap: 8px 12px; align-items: center; }
  .parameters div, .lookbacks label { flex: 1 1 8rem; }
  dd { font-weight: 650; }
  .detail { display: grid; grid-template-columns: minmax(0, 1.35fr) minmax(0, 1fr); gap: 12px; }
  .body { padding: 12px 16px 16px; }
  h3 { margin: 0; font-size: 15px; }
  .text-action { display: inline-flex; align-items: center; min-height: 42px; font-weight: 650; }
  .secondary-link { color: var(--accent); background: var(--panel); border-color: var(--line); }
  label { display: grid; gap: 4px; font-size: 13px; font-weight: 650; }
  small { color: var(--quiet); font-size: 13px; font-weight: 400; }
  input { width: 100%; min-height: 42px; padding: 6px 9px; border: 1px solid var(--line); border-radius: 8px; background: var(--panel); color: inherit; font: inherit; }
  form { justify-items: start; }
  .lookbacks { width: 100%; }
  form > label { max-width: 100%; min-width: 0; }
  form select { max-width: 100%; }
  @media (max-width: 720px) {
    .detail { grid-template-columns: 1fr; }
  }
</style>
