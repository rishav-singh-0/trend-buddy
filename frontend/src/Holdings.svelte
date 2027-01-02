<script lang="ts">
  import type { ProviderSettings } from './provider-settings'
  import { untrack } from 'svelte'
  import HoldingsChart from './HoldingsChart.svelte'
  import PortfolioPositions from './PortfolioPositions.svelte'
  import { assets, horizons, brokerHoldingQuantity, holdingsView, type Asset, type Basis, type BrokerHolding, type Filters, type PortfolioSnapshot } from './holdings'
  import { marketDate } from './market-data'

  let { totals = false, onSignedOut, providers }: { totals?: boolean; onSignedOut: () => void; providers: ProviderSettings | null | undefined } = $props()
  type BrokerHoldings = {
    broker: string
    fetchedAt: string
    cached: boolean
    fundsUnavailable?: boolean
    holdings: BrokerHolding[]
    accountId?: string | null
    savedDates?: string[]
  }
  type Classifications = {
    instruments: Record<string, { asset: Asset; cap?: string; sector?: string }>
    symbols?: Record<string, string>
  }
  const assetKeys = Object.keys(assets) as Asset[]
  const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0 })
  const signed = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0, signDisplay: 'exceptZero' })
  const percent = new Intl.NumberFormat('en-IN', { style: 'percent', maximumFractionDigits: 2 })
  const dateIST = new Intl.DateTimeFormat('en-CA', { timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit' })
  const syncTime = new Intl.DateTimeFormat('en-IN', { timeZone: 'Asia/Kolkata', dateStyle: 'medium', timeStyle: 'short' })
  const tones = ['large', 'mid', 'small', 'sector-4', 'sector-5', 'sector-6', 'sector-7'].map(name => `var(--chart-${name})`)
  type SavedHoldings = { fetchedAt: string; holdings: BrokerHolding[] }
  let savedDates = $state.raw<string[]>([])
  let accountId: string | null | undefined
  let catalog: Classifications = { instruments: {} }
  let snapshotRequest: AbortController | undefined
  let applying = $state(false)
  let snapshotError = $state('')
  let snapshots = $state.raw<(PortfolioSnapshot & { fetchedAt: string })[]>([])
  let source = $state.raw<Pick<BrokerHoldings, 'broker' | 'fetchedAt' | 'cached' | 'fundsUnavailable'>>()
  let pending = $state(true)
  let unavailable = $state('')
  let basis = $state<Basis>('current')
  let lookThrough = $state(false)
  let constituentsOpen = $state(false)
  let dialog: HTMLDialogElement
  const initialFilters = (date = ''): Filters => ({ date, assets: [...assetKeys], horizon: 'all' })
  let filters = $state(initialFilters())
  let draft = $state(initialFilters())
  let latest = $derived(snapshots[0])
  let snapshot = $derived(snapshots.find(item => item.date === filters.date))
  let view = $derived(holdingsView(snapshot, filters, basis, lookThrough))
  let noStockExposure = $derived(view.hasUnclassifiedExposure
    ? 'Classifications are missing for holdings in this snapshot.'
    : 'No stock exposure for these filters.')
  let more = $derived(filters.assets.filter(asset => asset !== 'equity' && asset !== 'debt').length)
  let invested = $derived(latest?.holdings.reduce((sum, row) => sum + row.invested, 0) ?? 0)
  let current = $derived(latest?.holdings.reduce((sum, row) => sum + row.current, 0) ?? 0)
  let pnl = $derived(current - invested)
  let groups = $derived(['Large cap', 'Mid cap', 'Small cap', 'Unclassified'].map((name, index) => {
    const stocks = view.stocks.filter(stock => stock.cap === name)
    return { name, stocks, value: stocks.reduce((sum, stock) => sum + stock.value, 0), color: tones[index] }
  }))
  let request: AbortController | undefined

  async function load(choice: ProviderSettings['broker']) {
    request?.abort()
    const controller = request = new AbortController()
    const { signal } = controller
    cancelSnapshotRead()
    snapshots = []
    savedDates = []
    accountId = undefined
    source = undefined
    pending = true
    unavailable = ''
    try {
      const broker = choice === 'zerodhaKiteCli' ? 'zerodha-kite-cli' : 'zerodha'
      const [response, classifications] = await Promise.all([
        fetch(`/api/broker/${broker}/holdings`, { cache: 'no-store', signal }),
        fetch('/api/broker/portfolio/classifications', { cache: 'no-store', signal })
          .then(async (response): Promise<Classifications> => response.ok ? await response.json() as Classifications : { instruments: {} })
          .catch((): Classifications => ({ instruments: {} })),
      ])
      if (response.status === 401) onSignedOut()
      if (response.status === 409 || response.status === 503) {
        unavailable = broker === 'zerodha-kite-cli'
          ? 'Sign in with kite auth login on the backend host to load Kite CLI holdings.'
          : 'Connect Zerodha in Settings to load your current holdings.'
        return
      }
      if (!response.ok) throw new Error()
      const result: BrokerHoldings = await response.json()
      if (signal.aborted) return
      const date = dateIST.format(new Date(result.fetchedAt))
      source = { broker: result.broker, fetchedAt: result.fetchedAt, cached: result.cached, fundsUnavailable: result.fundsUnavailable }
      catalog = classifications
      accountId = result.accountId
      savedDates = [date, ...(result.savedDates ?? [])]
      snapshots = [normalizeSnapshot(date, result)]
      filters = { ...filters, date }
    } catch {
      if (!signal.aborted) unavailable = 'Could not load the portfolio snapshot.'
    } finally {
      if (!signal.aborted) pending = false
    }
  }

  function normalizeSnapshot(date: string, item: SavedHoldings) {
    return {
      date,
      fetchedAt: item.fetchedAt,
      holdings: item.holdings.flatMap(row => {
        const quantity = brokerHoldingQuantity(row)
        const key = `${row.exchange}:${row.symbol}`.toUpperCase()
        const isin = row.isin?.trim().toUpperCase() || catalog.symbols?.[key]
        const classification = isin ? catalog.instruments[isin] : undefined
        const asset = row.coinFund ? 'fund' : classification?.asset ?? 'unknown'
        return quantity > 0 ? [{
          symbol: row.symbol, name: row.fundName ?? undefined, asset, horizon: 'untagged' as const,
          listedFund: asset === 'fund' && !row.coinFund && /^(NSE|BSE)$/i.test(row.exchange),
          cap: classification?.cap, sector: classification?.sector,
          invested: quantity * row.averagePrice, current: quantity * row.lastPrice,
        }] : []
      }),
    }
  }

  function cancelSnapshotRead() {
    snapshotRequest?.abort()
    snapshotRequest = undefined
    applying = false
    snapshotError = ''
  }

  async function applyFilters(event: SubmitEvent) {
    event.preventDefault()
    if (applying) return
    const selection = { ...draft, assets: [...draft.assets] }
    if (!snapshots.some(item => item.date === selection.date)) {
      if (!accountId) {
        snapshotError = 'Could not load this snapshot. Try again.'
        return
      }
      const controller = snapshotRequest = new AbortController()
      const { signal } = controller
      applying = true
      snapshotError = ''
      try {
        const query = new URLSearchParams({ accountId })
        const response = await fetch(`/api/broker/portfolio/snapshots/${encodeURIComponent(selection.date)}?${query}`, { cache: 'no-store', signal })
        if (signal.aborted) return
        if (response.status === 401) onSignedOut()
        if (!response.ok) throw new Error()
        const saved: SavedHoldings = await response.json()
        if (signal.aborted) return
        snapshots = [...snapshots, normalizeSnapshot(selection.date, saved)]
      } catch {
        if (!signal.aborted) snapshotError = 'Could not load this snapshot. Try again.'
        return
      } finally {
        if (snapshotRequest === controller) {
          applying = false
          snapshotRequest = undefined
        }
      }
    }
    filters = selection
    dialog.close()
  }

  $effect(() => {
    const settings = providers
    if (settings === undefined) return
    if (settings === null) {
      unavailable = 'Could not load the portfolio snapshot.'
      pending = false
      return
    }
    untrack(() => { void load(settings.broker) })
    return () => {
      request?.abort()
      cancelSnapshotRead()
    }
  })

  function openFilters() {
    snapshotError = ''
    draft = { ...filters, assets: [...filters.assets] }
    dialog.showModal()
  }
  function toggle(asset: Asset) {
    filters.assets = filters.assets.includes(asset) ? filters.assets.filter(item => item !== asset) : [...filters.assets, asset]
  }
</script>

{#if totals}
  <section class="card mint holdings-summary" aria-label="Total portfolio value">
    <p class="overview-label">Portfolio totals{latest ? ' · ' + marketDate(latest.date) : ''}</p>
    <dl class="total-row">
      <div><dt>Invested</dt><dd class="amount">{latest ? money.format(invested) : '—'}</dd></div>
      <div><dt>Current</dt><dd class="amount">{latest ? money.format(current) : '—'}</dd></div>
      <div><dt>P&amp;L</dt><dd class="amount" class:profit={pnl > 0} class:loss={pnl < 0}>{latest ? signed.format(pnl) : '—'}{#if invested > 0}<small> ({percent.format(pnl / invested)})</small>{/if}</dd></div>
    </dl>
  </section>
{/if}

<section class="insights" aria-labelledby="holdings-title">
  <div class="insights-heading">
    <h2 id="holdings-title">Holdings breakdown</h2>
    {#if snapshot}
      <div class="filter-bar" aria-label="Holdings filters">
        <button class="filter-chip active" type="button" aria-haspopup="dialog" onclick={openFilters}>{marketDate(filters.date)}</button>
        {#each ['equity', 'debt'] as asset}
          <button class="filter-chip" type="button" aria-pressed={filters.assets.includes(asset as Asset)} onclick={() => toggle(asset as Asset)}>{assets[asset as Asset]}</button>
        {/each}
        <button class="filter-chip" type="button" aria-haspopup="dialog" aria-label={more ? `${more} additional asset types selected` : 'Choose more asset types'} onclick={openFilters}>{more ? '+' + more : 'More assets'}</button>
        <button class="filter-chip" type="button" aria-haspopup="dialog" onclick={openFilters}><svg class="icon" aria-hidden="true"><use href="#i-filter" /></svg>Filter</button>
      </div>
    {/if}
  </div>
  {#if snapshot}
    {#if source}
      <p class="filter-caption">
        {source.broker} · Last synced <time datetime={source.fetchedAt}>{syncTime.format(new Date(source.fetchedAt))} IST</time>{source.cached ? ' · Saved snapshot' : ''}
      </p>
      {#if source.fundsUnavailable}<p class="filter-caption">Coin mutual fund holdings could not sync.</p>{/if}
      {#if snapshot !== latest}
        <p class="filter-caption">Selected snapshot · <time datetime={snapshot.fetchedAt}>{syncTime.format(new Date(snapshot.fetchedAt))} IST</time></p>
      {/if}
    {/if}
    <p class="filter-caption" role="status">{view.count} {view.count === 1 ? 'holding' : 'holdings'} · {horizons[filters.horizon]} · {filters.assets.length === assetKeys.length ? 'All asset types' : filters.assets.map(asset => assets[asset]).join(', ') || 'No asset types selected'}</p>
    <div class="basis-tools">
      <fieldset>
        <legend>Allocation basis</legend>
        <label><input name="basis" type="radio" value="current" bind:group={basis} /> Current</label>
        <label><input name="basis" type="radio" value="invested" bind:group={basis} /> Invested</label>
      </fieldset>
      <label class="look-through"><input type="checkbox" disabled={!view.hasFundWeights} bind:checked={lookThrough} /> <span>Include stocks from mutual funds</span></label>
      <span class="valuation-label">Breakdowns by {basis} value</span>
    </div>
    {#if view.hasFunds && !view.hasFundWeights}<p class="filter-caption">Constituent weights are unavailable for these funds.</p>{/if}
  {:else}
    <p class="status-empty" role="status">{pending ? 'Loading portfolio snapshot…' : unavailable}</p>
    {#if !pending}<button type="button" class="action" onclick={() => void load(providers?.broker ?? 'zerodha')}>Retry</button>{/if}
  {/if}
  <div class="grid analysis-grid">
    <div class="card" id="cap-panel">
      <div class="card-head"><div><h2>Stocks</h2><p>{lookThrough && view.hasFunds ? 'Includes stocks from selected mutual funds' : 'Direct equity by market cap'}</p></div></div>
      {#if view.stockTotal}
        <HoldingsChart title="Stocks" bind:expanded={constituentsOpen} rings={[
          { items: groups, inside: 53, outside: 79 },
          { items: groups.flatMap(group => group.stocks.map(stock => ({ ...stock, name: stock.symbol, color: group.color }))), inside: 81, outside: 103 },
        ]} />
      {:else}<p class="status-empty">{snapshot ? noStockExposure : 'Stock exposure unavailable.'}</p>{/if}
    </div>
    <div class="card" id="sector-panel">
      <div class="card-head"><div><h2>Sectors</h2><p>{lookThrough && view.hasFunds ? 'Includes stocks from selected mutual funds' : 'Share of direct equity'}</p></div></div>
      {#if view.sectors.length}
        <HoldingsChart title="Sectors" rings={[{ items: view.sectors.map(([name, value], index) => ({ name, value, color: tones[index % tones.length] })), inside: 60, outside: 103 }]} />
      {:else}<p class="status-empty">{snapshot ? noStockExposure : 'Sector exposure unavailable.'}</p>{/if}
    </div>
    <div class="summary-stack">
      <details class="card compact-card lavender" name="holdings-summaries" open>
        <summary>Asset allocation</summary>
        <div class="compact-content">
          <p>Share of filtered holdings</p>
          {#if view.total}
            <dl class="allocation">
              {#each view.allocation.filter(([, value]) => value > 0) as [name, value] (name)}
                <div><dt>{name}</dt><dd>{percent.format(value / view.total)}</dd></div>
              {/each}
            </dl>
          {:else}<p class="status-empty">{snapshot ? 'No holdings match these filters or have a usable value.' : 'Allocation unavailable.'}</p>{/if}
        </div>
      </details>
      <details class="card compact-card peach" name="holdings-summaries">
        <summary>Concentration</summary>
        <div class="compact-content">
          <p>Share of filtered holdings</p>
          {#if view.total}
            {@const largestSector = view.sectors.find(([name]) => name !== 'Unclassified')}
            <dl class="allocation">
              <div><dt>Largest position</dt><dd>{percent.format(view.largest / view.total)}</dd></div>
              <div><dt>Top five positions</dt><dd>{percent.format(view.topFive / view.total)}</dd></div>
              <div><dt>Largest stock sector</dt><dd>{largestSector ? percent.format(largestSector[1] / view.stockTotal) + ' of stocks' : '—'}</dd></div>
            </dl>
            <p class="card-note">Funds count as single positions in the first two measures.</p>
          {:else}<p class="status-empty">{snapshot ? 'No holdings match these filters or have a usable value.' : 'Concentration unavailable.'}</p>{/if}
        </div>
      </details>
    </div>
  </div>
  {#if !totals && snapshot}
    <PortfolioPositions holdings={view.rows} />
  {/if}
</section>

<dialog class="dialog" bind:this={dialog} oncancel={cancelSnapshotRead} aria-labelledby="holdings-filter-title">
  <header><h2 id="holdings-filter-title">Filter holdings</h2></header>
  <form onsubmit={applyFilters}>
    <div class="filter-fields" inert={applying}>
      <label>Snapshot <select bind:value={draft.date}>{#each savedDates as date (date)}<option value={date}>{marketDate(date)}</option>{/each}</select></label>
      <fieldset><legend>Asset types</legend><div>
        {#each assetKeys as asset}<label><input type="checkbox" value={asset} bind:group={draft.assets} /> {assets[asset]}</label>{/each}
      </div></fieldset>
      <fieldset><legend>Holding horizon</legend><div>
        {#each Object.entries(horizons) as [value, label]}<label><input type="radio" {value} bind:group={draft.horizon} /> {label}</label>{/each}
      </div></fieldset>
    </div>
    {#if snapshotError}<p role="alert">{snapshotError}</p>{/if}
    <div class="filter-footer">
      <button class="action" type="button" disabled={applying} onclick={() => { draft = initialFilters(latest?.date); snapshotError = '' }}>Reset</button>
      <button class="action" type="button" onclick={() => { cancelSnapshotRead(); dialog.close() }}>Cancel</button>
      <button class="action primary" type="submit" disabled={applying}>{applying ? 'Loading snapshot…' : 'Apply filters'}</button>
    </div>
  </form>
</dialog>
