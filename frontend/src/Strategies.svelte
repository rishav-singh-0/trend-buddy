<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { fetchCompiledBuilds, compiledBuildLabel, validateLookbacks, type CompiledBuild, type Lookbacks } from './replay-settings'
  import type { SnapshotCatalogEntry } from './market-data'

  type Preset = Lookbacks & { name: string }
  type Catalog = { strategy: string; presets: Preset[] }
  type Definition = { id: string; version: number; requires: string }
  type Basket = { name: string; symbols: string[] }
  type Card = { id: string; label: string; version?: number; requires?: string }

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  const request = new AbortController()
  const params = new URLSearchParams(location.search)
  const slug = location.pathname.match(/^\/strategies\/([^/]+)\/?$/)?.[1]
  const sma = { id: 'infosys-sma-cross-v1', label: 'SMA crossover' }
  const title = (id: string) => id.replaceAll('_', ' ').replace(/^./, letter => letter.toUpperCase())
  let catalog = $state.raw<Catalog>()
  let research = $state.raw<Definition[]>()
  let builds = $state.raw<CompiledBuild[]>([])
  let snapshots = $state.raw<SnapshotCatalogEntry[]>()
  let failed = $state<string[]>([])
  let loading = $state(true)
  let scope = $state<'all' | 'favorite'>('all')
  let search = $state('')
  let announcement = $state('')
  let favorites = $state<string[]>([])
  let baskets = $state<Basket[]>([])
  let active = $state<Card>()
  let selectedBuild = $state('')
  let preset = $state('')
  let fast = $state<number>()
  let slow = $state<number>()
  let source = $state('symbols')
  let symbols = $state<string[]>([])
  let basket = $state('')
  let basketName = $state('')
  let namingBasket = $state(false)
  let namingPreset = $state(false)
  let presetName = $state('')
  let saving = $state(false)
  let message = $state('')
  let prompt = $state('')
  let generatingVersion = $state(false)
  let configuration: HTMLDialogElement
  let generate: HTMLDialogElement

  let cards = $derived([
    ...(catalog || builds.length ? [sma] : []),
    ...(research ?? []).map(item => ({ ...item, label: title(item.id) })),
  ])
  let shown = $derived(cards.filter(card => (scope === 'all' || favorites.includes(card.id)) &&
    `${card.label} ${card.id}`.toLowerCase().includes(search.trim().toLowerCase())))
  let availableSymbols = $derived([...new Set(snapshots?.map(item => item.symbol))].sort())
  let effectiveSymbols = $derived(source === 'group' ? baskets.find(item => item.name === basket)?.symbols ?? [] : symbols)
  let lookbacks = $derived(validateLookbacks(fast, slow))
  let build = $derived(builds.find(item => item.workerChecksum === selectedBuild))
  let canContinue = $derived(!!build && !!lookbacks && effectiveSymbols.length > 0
    && effectiveSymbols.every(symbol => availableSymbols.includes(symbol)))

  async function read<T>(url: string, response?: Response): Promise<T> {
    const result = response ?? await fetch(url, { cache: 'no-store', signal: request.signal })
    if (result.status === 401) onSignedOut()
    if (!result.ok) throw new Error()
    return result.json()
  }

  async function load() {
    loading = true
    const loads = [
      ['Strategy presets', async () => { catalog = await read<Catalog>('/api/strategies/sma/presets') }],
      ['Compiled builds', async () => { builds = await read<CompiledBuild[]>('', await fetchCompiledBuilds(request.signal)) }],
      ['Research catalog', async () => { research = await read<Definition[]>('/api/strategies/research') }],
      ['Available symbols', async () => { snapshots = await read<SnapshotCatalogEntry[]>('/api/market-data/snapshots') }],
    ] as const
    const results = await Promise.allSettled(loads.map(([, run]) => run()))
    if (request.signal.aborted) return
    failed = loads.flatMap(([label], index) => results[index].status === 'rejected' ? [label] : [])
    loading = false
    const requested = cards.find(card => card.id === slug)
    if (requested && !active) {
      await tick()
      configure(requested, params.get('preset') ?? 'Defaults', params.get('workerChecksum') ?? undefined)
    }
  }

  function readLocal(key: string): unknown[] {
    try {
      const value: unknown = JSON.parse(localStorage.getItem(key) ?? '[]')
      return Array.isArray(value) ? value : []
    } catch { return [] }
  }
  const favoriteKey = 'trend-buddy-strategy-favorites'
  const basketKey = 'trend-buddy-symbol-baskets'
  onMount(() => {
    favorites = readLocal(favoriteKey).filter((value): value is string => typeof value === 'string')
    baskets = readLocal(basketKey).filter((value): value is Basket => {
      if (!value || typeof value !== 'object' || !('name' in value) || !('symbols' in value)) return false
      return typeof value.name === 'string' && Array.isArray(value.symbols) && value.symbols.every(symbol => typeof symbol === 'string')
    })
    void load()
    return () => request.abort()
  })

  function toggleFavorite(card: Card) {
    favorites = favorites.includes(card.id) ? favorites.filter(id => id !== card.id) : [...favorites, card.id]
    try {
      localStorage.setItem(favoriteKey, JSON.stringify(favorites))
      announcement = favorites.includes(card.id) ? `Added ${card.label} to Favorites.` : `Removed ${card.label} from Favorites.`
    } catch { announcement = 'Favorites could not be saved on this browser.' }
  }

  function selectPreset(name: string) {
    const record = catalog?.presets.find(item => item.name === name)
    preset = name
    fast = record?.fastPeriod
    slow = record?.slowPeriod
    message = name && !record ? 'The requested preset is unavailable.' : ''
  }

  function configure(card: Card, name = 'Defaults', checksum = builds.find(item => item.strategyVersion === card.id)?.workerChecksum ?? '') {
    active = card
    selectedBuild = checksum
    selectPreset(name)
    symbols = []
    source = 'symbols'
    basket = ''
    namingBasket = namingPreset = false
    configuration.showModal()
  }

  function saveBasket() {
    const name = basketName.trim()
    if (!name || !symbols.length) return
    if (baskets.some(item => item.name.toLowerCase() === name.toLowerCase())) {
      message = 'A basket with that name already exists.'
      return
    }
    const next = [...baskets, { name, symbols: [...symbols] }]
    try {
      localStorage.setItem(basketKey, JSON.stringify(next))
      baskets = next
      basket = name
      source = 'group'
      namingBasket = false
      message = `Saved ${name} in this browser.`
    } catch { message = 'The basket could not be saved in this browser.' }
  }

  async function savePreset() {
    if (!lookbacks || !presetName.trim() || saving) return
    saving = true
    message = ''
    try {
      const response = await fetch('/api/strategies/sma/presets', {
        method: 'POST', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ name: presetName.trim(), ...lookbacks }), signal: request.signal,
      })
      if (response.status === 401) onSignedOut()
      const result = await response.json()
      if (!response.ok) throw new Error(result.error || 'Could not save the preset.')
      if (catalog) catalog = { ...catalog, presets: [...catalog.presets, result] }
      preset = result.name
      namingPreset = false
      message = `Saved ${result.name}.`
    } catch (error) {
      message = error instanceof Error ? error.message : 'Could not save the preset.'
    } finally { saving = false }
  }

  function continueToBacktest(event: SubmitEvent) {
    event.preventDefault()
    if (!canContinue || !build || !lookbacks) return
    const draft = new URLSearchParams({
      strategy: sma.label, version: build.strategyVersion, workerChecksum: build.workerChecksum,
      symbols: effectiveSymbols.join(', '), fast: String(lookbacks.fastPeriod), slow: String(lookbacks.slowPeriod),
    })
    location.assign('/backtests/setup?' + draft)
  }

  function generateStrategy(version = false) {
    generatingVersion = version
    prompt = ''
    generate.showModal()
  }
</script>

<div class="strategy-preview">
  <header class="strategy-heading">
    <div><h1>Strategies</h1><p>Choose a strategy, then configure a version and stock pool for your backtest.</p></div>
    <button class="action primary" type="button" aria-haspopup="dialog" onclick={() => generateStrategy()}>Generate strategy</button>
  </header>
  <div class="library-tools">
    <div class="library-filters" role="group" aria-label="Filter strategies">
      <button type="button" aria-pressed={scope === 'all'} onclick={() => { scope = 'all' }}>All</button>
      <button type="button" aria-pressed={scope === 'favorite'} onclick={() => { scope = 'favorite' }}>Favorites</button>
    </div>
    <input type="search" aria-label="Search strategies" placeholder="Search strategies…" bind:value={search} />
  </div>
  <p class="visually-hidden" role="status">{announcement}</p>
  {#if loading}<p class="library-empty" role="status">Loading strategies…</p>{/if}
  {#if failed.length}<div class="library-empty"><p role="alert">Unavailable: {failed.join(', ')}.</p><button class="action" type="button" onclick={load}>Retry</button></div>{/if}
  {#if slug && !loading && !cards.some(card => card.id === slug)}
    <p class="library-empty">The requested strategy is unavailable.</p>
  {/if}
  <section class="library-group" aria-labelledby="strategies-title">
    <h2 id="strategies-title">{scope === 'favorite' ? 'Favorites' : 'Strategy library'} <span class="total">{shown.length}</span></h2>
    <div class="strategy-cards">
      {#each shown as card (card.id)}
        <article class="preset-card">
          <header>
            <h3><button class="open-preset" type="button" aria-haspopup="dialog" onclick={() => configure(card)}>{card.label}</button></h3>
            <button class="favorite" type="button" aria-label={`Favorite ${card.label}`} aria-pressed={favorites.includes(card.id)} onclick={() => toggleFavorite(card)}>
              <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="m12 2 3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z" /></svg>
            </button>
          </header>
          <p class="strategy-market">NSE cash equity</p>
          <p class="run-status">{card.id === sma.id ? `${builds.length} compiled ${builds.length === 1 ? 'build' : 'builds'}` : 'Research only · No runnable build'}</p>
        </article>
      {:else}
        {#if !loading}<p class="library-empty" role="status">No matching strategies.</p>{/if}
      {/each}
    </div>
  </section>

  <dialog class="dialog" id="generate-dialog" bind:this={generate} aria-labelledby="generate-title">
    <header class="preset-dialog-head">
      <div><h2 id="generate-title">{generatingVersion ? 'Generate a new version' : 'Generate strategy'}</h2></div>
      <button type="button" class="action dialog-close" aria-label="Close dialog" onclick={() => generate.close()}>×</button>
    </header>
    <label>Trading rules or idea <textarea rows="3" maxlength="500" bind:value={prompt}></textarea></label>
    <section class="generation-panel"><h3>Generation unavailable</h3><p>This deployment cannot generate proposals or start builds.</p></section>
    <footer><button class="action primary" type="button" disabled>Generate</button></footer>
  </dialog>

  <dialog class="dialog" id="preset-dialog" bind:this={configuration} aria-labelledby="preset-title">
    <header class="preset-dialog-head">
      <div><h2 id="preset-title">{active?.label ?? 'Strategy'}</h2><p id="preset-context">{active?.id === sma.id ? 'Configure a strategy version and stock pool' : 'Research strategy'}</p></div>
      <button class="action" id="close-preset" type="button" aria-label="Close dialog" onclick={() => configuration.close()}>×</button>
    </header>
    <div class="version-tools"><button class="text-action" type="button" onclick={() => generateStrategy(true)}>Generate a new version</button></div>
    {#if active?.id === sma.id}
      <form onsubmit={continueToBacktest}>
        <div class="preset-periods">
          <label>Strategy version <select bind:value={selectedBuild}>
            {#if !build}<option value={selectedBuild} disabled>{selectedBuild ? 'Unavailable build · ' + selectedBuild.slice(0, 12) : 'No build available'}</option>{/if}
            {#each builds as item (item.workerChecksum)}<option value={item.workerChecksum}>{compiledBuildLabel(item)}</option>{/each}
          </select></label>
          <label>Preset <select value={preset} onchange={event => selectPreset(event.currentTarget.value)}>
            {#if !catalog?.presets.some(item => item.name === preset)}<option value={preset} disabled>Preset unavailable</option>{/if}
            {#each catalog?.presets ?? [] as item (item.name)}<option value={item.name}>{item.name}</option>{/each}
          </select></label>
        </div>
        <section class="preset-section" aria-labelledby="market-heading">
          <h3 id="market-heading">Symbols</h3>
          <label>Select from <select bind:value={source}><option value="symbols">Individual symbols</option><option value="group">Saved symbol basket</option></select></label>
          {#if source === 'symbols'}
            <fieldset id="symbol-choices"><legend>Available symbols</legend>
              <div class="symbol-options">
                {#each availableSymbols as symbol (symbol)}<label><input type="checkbox" value={symbol} bind:group={symbols} /> {symbol}</label>
                {:else}<p>No symbols with imported candles are available.</p>{/each}
              </div>
            </fieldset>
            {#if namingBasket}
              <label>Basket name <input maxlength="80" bind:value={basketName} /></label>
              <button class="action" type="button" disabled={!basketName.trim() || !symbols.length} onclick={saveBasket}>Save basket</button>
              <button class="action" type="button" onclick={() => { namingBasket = false }}>Cancel</button>
            {:else if symbols.length}
              <button class="text-action" type="button" onclick={() => { basketName = ''; namingBasket = true }}>Save selected as basket</button>
            {/if}
          {:else}
            <label>Basket <select bind:value={basket}><option value="">Choose a basket</option>
              {#each baskets as item (item.name)}<option value={item.name}>{item.name}</option>{/each}
            </select></label>
            {#if !baskets.length}<p>No baskets saved in this browser.</p>{/if}
          {/if}
          <p id="symbol-summary" aria-live="polite">{effectiveSymbols.length ? effectiveSymbols.join(', ') : 'No symbols selected.'}</p>
          {#if effectiveSymbols.some(symbol => !availableSymbols.includes(symbol))}<p class="warning">Some selected symbols no longer have an available candle snapshot.</p>{/if}
        </section>
        <section class="preset-section" aria-labelledby="config-heading">
          <h3 id="config-heading">Configuration</h3>
          <div class="preset-periods">
            <label>Fast average (candles) <input type="number" min="1" max="374" required bind:value={fast} /></label>
            <label>Slow average (candles) <input type="number" min="2" max="375" required bind:value={slow} /></label>
          </div>
          <details class="preset-section"><summary>Rules and required data</summary>
            <p>Buys on an upward crossover, sells on a downward crossover, and closes remaining shares at the session cutoff. Requires consecutive one-minute closes.</p>
          </details>
        </section>
        {#if !lookbacks}<p>Enter whole lookbacks with the fast average below the slow average (375 candles maximum).</p>{/if}
        {#if namingPreset}
          <label>Preset name <input maxlength="80" bind:value={presetName} /></label>
        {/if}
        {#if message}<p role="status">{message}</p>{/if}
        {#if preset && preset !== 'Defaults'}<p>Updating and deleting presets are unavailable on this deployment.</p>{/if}
        <footer>
          {#if preset && preset !== 'Defaults'}<button class="action" type="button" disabled>Delete</button><button class="action" type="button" disabled>Update preset</button>{/if}
          {#if namingPreset}
            <button class="action" type="button" disabled={!lookbacks || !presetName.trim() || saving} onclick={savePreset}>Save preset</button>
            <button class="action" type="button" disabled={saving} onclick={() => { namingPreset = false }}>Cancel</button>
          {:else}
            <button class="action" type="button" disabled={!lookbacks} onclick={() => { presetName = ''; namingPreset = true }}>Save as new preset</button>
          {/if}
          <button class="action primary" type="submit" disabled={!canContinue}>Continue to backtest</button>
        </footer>
      </form>
    {:else if active}
      <section class="generation-panel">
        <h3>Version {active.version} · Research only</h3>
        <p>Required inputs: {active.requires}.</p>
        <p>No verified runnable build is available.</p>
      </section>
    {/if}
  </dialog>
</div>
