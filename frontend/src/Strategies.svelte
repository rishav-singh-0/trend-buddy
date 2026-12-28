<script lang="ts">
  import { onMount, tick } from 'svelte'
  import { timeframes, validateParameters, type Catalog, type Definition, type Field, type Metadata, type Parameters, type Preset } from './strategy-settings'
  import type { Capabilities } from './backtests'
  import type { SnapshotCatalogEntry } from './market-data'

  type Basket = { name: string; symbols: string[] }
  type Card = { id: string; label: string; versions: Definition[] }

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  const request = new AbortController()
  const params = new URLSearchParams(location.search)
  const recordedEntry = 'recorded-infosys-entry'
  const slug = location.pathname.match(/^\/strategies\/([^/]+)\/?$/)?.[1]
  let catalog = $state.raw<Catalog>()
  let capabilities = $state.raw<Capabilities>()
  let snapshots = $state.raw<SnapshotCatalogEntry[]>()
  let failed = $state<string[]>([])
  let loading = $state(true)
  let scope = $state<'all' | 'favorite'>('all')
  let search = $state('')
  let announcement = $state('')
  let favorites = $state<string[]>([])
  let baskets = $state<Basket[]>([])
  let active = $state<Card>()
  let preset = $state('')
  let selectedVersion = $state<number>()
  let presets = $state<Preset[]>([])
  let loadingPresets = $state(false)
  let presetError = $state(false)
  let parameters = $state<Partial<Parameters>>({})
  let advancedFields = $state(false)
  let source = $state('symbols')
  let symbols = $state<string[]>([])
  let basket = $state('')
  let basketName = $state('')
  let namingBasket = $state(false)
  let namingPreset = $state(false)
  let presetName = $state('')
  let saving = $state(false)
  let message = $state('')
  let configuration: HTMLDialogElement

  let cards = $derived.by(() => {
    const groups = new Map<string, Card>()
    for (const item of catalog?.strategies ?? []) {
      const card = groups.get(item.id) ?? { id: item.id, label: item.label, versions: [] }
      card.versions.push(item)
      groups.set(item.id, card)
    }
    for (const card of groups.values()) card.versions.sort((a, b) => b.version - a.version)
    return [...groups.values()]
  })
  const facets = [
    { key: 'instruments', label: 'Instrument' },
    { key: 'directions', label: 'Direction' },
    { key: 'horizons', label: 'Holding period' },
    { key: 'runTimeframes', label: 'Run timeframe' },
    { key: 'marketCaps', label: 'Market cap' },
    { key: 'tags', label: 'Tag' },
  ] as const
  type Facet = typeof facets[number]['key']
  let filters = $state<Partial<Record<Facet, string[]>>>({})
  function facetValues(metadata: Metadata | undefined, key: Facet): readonly string[] {
    if (key === 'runTimeframes' && metadata?.runTimeframes === null) return timeframes
    return metadata?.[key] ?? []
  }
  const availableFacets = $derived(facets.map(facet => ({
    ...facet,
    options: [...new Set(catalog?.strategies.flatMap(item => facetValues(item.metadata, facet.key)))],
  })))
  const shown = $derived(cards
    .filter(card => scope === 'all' || favorites.includes(card.id))
    .map(card => ({
      ...card,
      versions: card.versions.filter(item =>
        `${item.label} ${item.id} ${item.summary} ${item.metadata?.tags.join(' ') ?? ''}`.toLowerCase().includes(search.trim().toLowerCase())
        && facets.every(({ key }) => {
          const selected = filters[key] ?? []
          const values = facetValues(item.metadata, key)
          return !selected.length || selected.some(value => values.includes(value))
        })),
    })).filter(card => card.versions.length))

  function setFilter(key: Facet, value: string, checked: boolean) {
    const selected = filters[key] ?? []
    filters[key] = checked ? [...selected, value] : selected.filter(option => option !== value)
  }

  function badges(metadata: Metadata | undefined) {
    if (!metadata) return []
    const run = metadata.runTimeframes === null ? ['Any timeframe'] : metadata.runTimeframes
    const signal = metadata.signalTimeframes
      .filter(interval => !run.includes(interval))
      .map(interval => `Signal: ${interval}`)
    return [...new Set([...metadata.instruments, ...metadata.directions, ...metadata.horizons,
      ...run, ...signal, ...metadata.marketCaps, ...metadata.tags])]
  }
  let definition = $derived(active?.versions.find(item => item.version === selectedVersion))
  let runnable = $derived(definition && capabilities?.versions.some(item =>
    item.strategy === definition?.id && item.version === definition.version))
  let defaultPreset = $derived(catalog?.defaultPreset ?? '')
  let availableSymbols = $derived([...new Set(snapshots?.map(item => item.symbol))].sort())
  let effectiveSymbols = $derived(definition?.fixedSymbol ? [definition.fixedSymbol]
    : source === 'group' ? (baskets.find(item => item.name === basket)?.symbols ?? []) : symbols)
  let effective = $derived(definition && validateParameters(definition, parameters))
  let modified = $derived(presets.some(item => item.name === preset &&
    definition?.fields.some(field => item.parameters[field.key] !== parameters[field.key])))

  function presetUrl(item: Definition) {
    return `/api/strategies/${encodeURIComponent(item.id)}/versions/${item.version}/presets`
  }

  function draftUrl(item: Definition, values: Parameters, path: string) {
    return path + '?' + new URLSearchParams({
      strategy: item.id, version: String(item.version),
      parameters: JSON.stringify(values), symbols: effectiveSymbols.join(','),
      ...(path === '/deploy/start' && item.id === recordedEntry ? { feed: 'replay' } : {}),
    })
  }

  function setField(field: Field, input: HTMLInputElement) {
    parameters[field.key] = Number.isFinite(input.valueAsNumber) ? input.valueAsNumber : undefined
  }

  async function read<T>(url: string): Promise<T> {
    const result = await fetch(url, { cache: 'no-store', signal: request.signal })
    if (result.status === 401) onSignedOut()
    if (!result.ok) throw new Error()
    return result.json()
  }

  async function load() {
    loading = true
    const loads = [
      ['Strategy catalog', async () => { catalog = await read<Catalog>('/api/strategies/catalog') }],
      ['Backtest availability', async () => { capabilities = await read<Capabilities>('/api/backtests/capabilities') }],
      ['Available symbols', async () => { snapshots = await read<SnapshotCatalogEntry[]>('/api/market-data/snapshots') }],
    ] as const
    const results = await Promise.allSettled(loads.map(([, run]) => run()))
    if (request.signal.aborted) return
    failed = loads.flatMap(([label], index) => results[index].status === 'rejected' ? [label] : [])
    loading = false
    const requested = cards.find(card => card.id === slug)
    if (requested && !active) {
      await tick()
      configure(requested, params.get('preset') ?? undefined)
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
    const record = presets.find(item => item.name === name)
    preset = name
    parameters = { ...record?.parameters }
    message = name && !record ? 'The requested preset is unavailable.' : ''
  }

  let presetLoad = 0
  async function loadVersion(item: Definition, name = defaultPreset) {
    const token = ++presetLoad
    selectedVersion = item.version
    presets = []
    preset = ''
    parameters = {}
    advancedFields = false
    namingPreset = false
    message = ''
    presetError = false
    loadingPresets = Boolean(item.fields.length)
    if (!loadingPresets) return
    try {
      const result = await read<Preset[]>(presetUrl(item))
      if (token !== presetLoad) return
      presets = result
      selectPreset(name)
    } catch {
      if (token === presetLoad && !request.signal.aborted) presetError = true
    } finally {
      if (token === presetLoad) loadingPresets = false
    }
  }

  function configure(card: Card, name?: string) {
    active = card
    symbols = []
    source = 'symbols'
    basket = ''
    namingBasket = false
    const item = card.versions.find(item => String(item.version) === params.get('version')) ?? card.versions[0]
    void loadVersion(item, name)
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

  async function savePreset(method: 'POST' | 'PUT' | 'DELETE') {
    const item = definition
    if (!item || saving || (method !== 'DELETE' && !effective)) return
    const name = method === 'POST' ? presetName.trim() : preset
    if (!name || (method !== 'POST' && name === defaultPreset)) return
    const token = presetLoad
    saving = true
    message = ''
    try {
      const url = presetUrl(item) + (method === 'POST' ? '' : '/' + encodeURIComponent(name))
      const response = await fetch(url, {
        method, headers: { 'Content-Type': 'application/json' },
        body: method === 'DELETE' ? undefined : JSON.stringify(method === 'POST' ? { name, parameters: effective } : effective),
        signal: request.signal,
      })
      if (response.status === 401) onSignedOut()
      if (!response.ok) {
        const result = await response.json().catch(() => ({}))
        throw new Error(result.error || 'Could not change the preset.')
      }
      const result: Preset | undefined = method === 'DELETE' ? undefined : await response.json()
      if (token !== presetLoad) return
      presets = result ? [...presets.filter(item => item.name !== result.name), result] : presets.filter(item => item.name !== name)
      selectPreset(result?.name ?? defaultPreset)
      namingPreset = false
      message = result ? `Saved ${result.name}.` : `Deleted ${name}.`
    } catch (error) {
      if (token === presetLoad) message = error instanceof Error ? error.message : 'Could not change the preset.'
    } finally { saving = false }
  }
</script>

<div class="strategy-preview">
  <header class="strategy-heading">
    <div><h1>Strategies</h1><p>Choose a strategy version and stock pool.</p></div>
  </header>
  <div class="library-tools">
    <div class="library-filters" role="group" aria-label="Filter strategies">
      <button type="button" aria-pressed={scope === 'all'} onclick={() => { scope = 'all' }}>All</button>
      <button type="button" aria-pressed={scope === 'favorite'} onclick={() => { scope = 'favorite' }}>Favorites</button>
    </div>
    <input type="search" aria-label="Search strategies" placeholder="Search strategies…" bind:value={search} />
  </div>
  {#if catalog?.strategies.some(item => item.metadata)}
    <div class="strategy-facets" role="group" aria-label="Strategy metadata filters">
      {#each availableFacets as { key, label, options } (key)}
        <details class="strategy-filter">
          <summary>{label}: {filters[key]?.join(', ') || 'Any'}</summary>
          <fieldset aria-label={label}>
            <button class="action" type="button" aria-pressed={!filters[key]?.length}
              onclick={() => { filters[key] = [] }}>Any</button>
            {#each options as option (option)}
              <label><input type="checkbox" checked={filters[key]?.includes(option) ?? false}
                onchange={event => setFilter(key, option, event.currentTarget.checked)} /> {option}</label>
            {/each}
          </fieldset>
        </details>
      {/each}
    </div>
  {/if}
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
            <h3><button class="open-preset" type="button" aria-haspopup="dialog" onclick={() => configure(card)}>{card.versions[0].label}</button></h3>
            <button class="favorite" type="button" aria-label={`Favorite ${card.label}`} aria-pressed={favorites.includes(card.id)} onclick={() => toggleFavorite(card)}>
              <svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="m12 2 3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z" /></svg>
            </button>
          </header>
          <p class="strategy-market">{card.versions[0].summary}</p>
          {#if card.versions[0].metadata}
            <ul class="strategy-badges" aria-label="Strategy metadata">
              {#each badges(card.versions[0].metadata) as badge (badge)}<li>{badge}</li>{/each}
            </ul>
          {/if}
          <p class="run-status">{capabilities?.versions.some(item => item.strategy === card.id && card.versions.some(version => version.version === item.version))
            ? 'Ready to backtest' : card.versions[0].research ? 'Research evaluator' : card.id === recordedEntry ? 'Synthetic quote playback' : 'Configuration only'}</p>
        </article>
      {:else}
        {#if !loading}<p class="library-empty" role="status">No matching strategies.</p>{/if}
      {/each}
    </div>
  </section>

  <dialog class="dialog" id="preset-dialog" bind:this={configuration} aria-labelledby="preset-title">
    <header class="preset-dialog-head">
      <div><h2 id="preset-title">{active?.label ?? 'Strategy'}</h2><p id="preset-context">{(definition?.fields.length || runnable) ? 'Configure a strategy version and stock pool' : 'Research strategy'}</p></div>
      <button class="action" id="close-preset" type="button" aria-label="Close dialog" onclick={() => configuration.close()}>×</button>
    </header>
    {#if active && definition}
      <div class="preset-periods">
        <label>Strategy version
          <select value={selectedVersion} disabled={saving} onchange={event => {
            const item = active?.versions.find(item => item.version === Number(event.currentTarget.value))
            if (item) void loadVersion(item)
          }}>
            {#each active.versions as item (item.version)}<option value={item.version}>Version {item.version}</option>{/each}
          </select>
        </label>
        {#if definition.fields.length && presets.length}
          <label>Preset <select value={preset} disabled={saving} onchange={event => selectPreset(event.currentTarget.value)}>
            {#if !presets.some(item => item.name === preset)}<option value={preset} disabled>Preset unavailable</option>{/if}
            {#each presets as item (item.name)}<option value={item.name}>{item.name}</option>{/each}
          </select></label>
        {/if}
      </div>
      {#if loadingPresets}
        <p role="status">Loading presets…</p>
      {:else if presetError}
        <p role="alert">Presets could not load.</p>
        <button class="action" type="button" onclick={() => definition && loadVersion(definition)}>Retry</button>
      {/if}
      {#if definition.fields.length || runnable || definition.fixedSymbol}
      <form onsubmit={event => event.preventDefault()}>
        <section class="preset-section" aria-labelledby="market-heading">
          <h3 id="market-heading">Symbols</h3>
          {#if definition.fixedSymbol}
            <p>This version trades {definition.fixedSymbol}.</p>
          {:else}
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
          {/if}
          <p id="symbol-summary" aria-live="polite">{effectiveSymbols.length ? effectiveSymbols.join(', ') : 'No symbols selected.'}</p>
        </section>
        <section class="preset-section" aria-labelledby="config-heading">
          <h3 id="config-heading">Configuration</h3>
          {#if presets.length}
            <div class="preset-periods">
              {#each definition.fields.filter(field => !field.advanced) as field (field.key)}
                {@render numericField(field)}
              {/each}
            </div>
            {#if definition.fields.some(field => field.advanced)}
              <details class="preset-section" bind:open={advancedFields}><summary>Advanced settings</summary>
                <div class="preset-periods">
                  {#each definition.fields.filter(field => field.advanced) as field (field.key)}
                    {@render numericField(field)}
                  {/each}
                </div>
              </details>
            {/if}
          {/if}
          <details class="preset-section"><summary>Rules and required data</summary><p>{definition.summary}</p><p>{definition.requires}</p></details>
        </section>
        {#if presets.length && preset && !effective}
          <p role="status">Check the allowed ranges and related settings before continuing.</p>
        {/if}
        {#if namingPreset}
          <label>Preset name <input maxlength="80" bind:value={presetName} /></label>
        {/if}
        {#if message}<p role="status">{message}</p>{/if}
        <footer>
          {#if preset && preset !== defaultPreset && presets.some(item => item.name === preset)}
            <button class="action" type="button" disabled={saving} onclick={() => {
              if (confirm(`Delete preset “${preset}”?`)) void savePreset('DELETE')
            }}>Delete</button>
            <button class="action" type="button" disabled={saving || !effective || !modified} onclick={() => savePreset('PUT')}>Update preset</button>
          {/if}
          {#if namingPreset}
            <button class="action" type="button" disabled={!effective || !presetName.trim() || saving} onclick={() => savePreset('POST')}>Save preset</button>
            <button class="action" type="button" disabled={saving} onclick={() => { namingPreset = false }}>Cancel</button>
          {:else if definition.fields.length}
            <button class="action" type="button" disabled={!effective || saving} onclick={() => { presetName = ''; namingPreset = true }}>Save as new preset</button>
          {/if}
          {#if definition.id !== recordedEntry}
            {#if effective && effectiveSymbols.length}
              <a class="action" href={draftUrl(definition, effective, '/backtests/setup')}>Continue to backtest</a>
            {:else}
              <button class="action" type="button" disabled>Continue to backtest</button>
            {/if}
          {/if}
          {#if effective && effectiveSymbols.length && !loadingPresets && !presetError}
            <a class="action primary" href={draftUrl(definition, effective, '/deploy/start')}>Continue to deploy</a>
          {:else}
            <button class="action primary" type="button" disabled>Continue to deploy</button>
          {/if}
        </footer>
      </form>
      {:else}
        <section class="generation-panel"><p>{definition.summary}</p><p>{definition.requires}</p><p>No configurable cash-equity version is available.</p></section>
      {/if}
    {/if}
  </dialog>
</div>

{#snippet numericField(field: Field)}
  <label>{field.label}{field.unit ? ` (${field.unit})` : ''}
    <input type="number" min={field.min} max={field.max} step={field.integer ? 1 : 'any'} required
      disabled={saving} value={parameters[field.key]} oninput={event => setField(field, event.currentTarget)} />
  </label>
{/snippet}

<style>
  .strategy-facets { display: flex; flex-wrap: wrap; align-items: start; gap: .5rem; margin: .75rem 0; }
  .strategy-filter { border: 1px solid var(--border, #888); border-radius: var(--control-radius); font-size: 13px; }
  .strategy-filter summary { cursor: pointer; padding: .45rem .65rem; }
  .strategy-filter fieldset { border: 0; margin: 0; padding: 0 .65rem .65rem; display: grid; gap: .35rem; }
  .strategy-filter input[type="checkbox"] { width: 1rem; min-height: 0; padding: 0; }
  .strategy-filter label { display:flex; align-items:center; gap:8px; min-height:var(--control-height); }
  .strategy-badges { display: flex; flex-wrap: wrap; gap: .25rem; list-style: none; margin: .4rem 0; padding: 0; }
  .strategy-badges li { border: 1px solid var(--border, #888); border-radius: var(--control-radius); padding: 3px 6px; font-size: 12px; }
</style>
