<script lang="ts">
  import { assets, type Asset, type Holding } from './holdings'

  let { holdings }: { holdings: Holding[] } = $props()

  const labels = { ...assets, equity: 'Stocks', etf: 'ETFs' }
  const assetTypes: (Asset | 'etf')[] = ['equity', 'etf', 'fund', 'debt', 'cash', 'unknown']
  type AssetFilter = 'all' | Asset | 'etf'
  const columns = [
    { key: 'name', label: 'Holding' },
    { key: 'invested', label: 'Invested' },
    { key: 'current', label: 'Current value' },
    { key: 'pnl', label: 'P&L' },
  ] as const
  type Column = typeof columns[number]['key']
  const format = { style: 'currency', currency: 'INR', maximumFractionDigits: 0 } as const
  const money = new Intl.NumberFormat('en-IN', format)
  const signed = new Intl.NumberFormat('en-IN', { ...format, signDisplay: 'exceptZero' })

  let search = $state('')
  let asset = $state<AssetFilter>('all')
  let order = $state<Column>('current')
  let ascending = $state(false)
  let positions = $derived(holdings.map(holding => ({
    ...holding,
    name: holding.name ?? holding.symbol,
    kind: holding.listedFund ? 'etf' as const : holding.asset,
    pnl: holding.current - holding.invested,
  })))
  let availableAssets = $derived(new Set(positions.map(position => position.kind)))
  let query = $derived(search.trim().toLowerCase())
  let rows = $derived(positions.filter(position =>
    (asset === 'all' || position.kind === asset) &&
    (position.name.toLowerCase().includes(query) || position.symbol.toLowerCase().includes(query))
  ).sort((a, b) => (ascending ? 1 : -1) *
    (order === 'name' ? a.name.localeCompare(b.name) : a[order] - b[order])))
  let currentTotal = $derived(rows.reduce((sum, position) => sum + position.current, 0))

  function sortBy(column: Column) {
    ascending = order === column ? !ascending : column === 'name'
    order = column
  }
</script>

<section class="card positions" aria-labelledby="portfolio-positions-title">
  <div class="card-head"><h2 id="portfolio-positions-title">Positions</h2></div>
  <div class="position-controls">
    <label>Search holdings <input type="search" bind:value={search} placeholder="Name or symbol" /></label>
    <label>Asset type
      <select bind:value={asset}>
        <option value="all">All</option>
        {#each assetTypes as kind (kind)}
          {#if availableAssets.has(kind) || asset === kind}
            <option value={kind}>{labels[kind]}</option>
          {/if}
        {/each}
      </select>
    </label>
  </div>
  <p class="position-status" role="status">
    {#if rows.length}
      {rows.length} of {holdings.length} holdings · {money.format(currentTotal)} current value
    {:else}
      No holdings match these filters.
    {/if}
  </p>
  {#if rows.length}
    <table class="position-table">
      <thead>
        <tr>
          {#each columns as column (column.key)}
            <th scope="col" aria-sort={order === column.key ? (ascending ? 'ascending' : 'descending') : undefined}>
              <button type="button" onclick={() => sortBy(column.key)}>
                {column.label}{#if order === column.key} <span aria-hidden="true">{ascending ? '↑' : '↓'}</span>{/if}
              </button>
            </th>
          {/each}
        </tr>
      </thead>
      <tbody>
        {#each rows as position}
          <tr>
            <th scope="row" class="position-name"><strong>{position.name}</strong><small>{labels[position.kind]}</small></th>
            <td><span class="mobile-label" aria-hidden="true">Invested</span>{money.format(position.invested)}</td>
            <td><span class="mobile-label" aria-hidden="true">Current value</span>{money.format(position.current)}</td>
            <td><span class="mobile-label" aria-hidden="true">P&L</span><span class:loss={position.pnl < 0} class:gain={position.pnl > 0}>{signed.format(position.pnl)}</span></td>
          </tr>
        {/each}
      </tbody>
    </table>
  {/if}
</section>

<style>
  .positions { margin-top: 12px; container-type: inline-size; }
  .position-controls { display: flex; align-items: end; flex-wrap: wrap; gap: 10px; margin-block: 16px 10px; }
  .position-controls label { display: grid; min-width: 0; gap: 4px; font-size: 12px; color: var(--muted); }
  .position-controls label:first-child { flex: 1 1 210px; }
  .position-controls input {
    min-width: 0; width: 100%; min-height: var(--control-height); padding: 6px 10px;
    border: 1px solid var(--border); border-radius: var(--control-radius); color: var(--ink);
    background: var(--surface); font: inherit; font-size: 14px;
  }
  .position-status { margin: 12px 0 5px; }
  .position-table { width: 100%; table-layout: fixed; border-collapse: collapse; white-space: normal; }
  .position-table th, .position-table td {
    padding: 9px 6px; vertical-align: top; text-align: right; border-bottom: 1px solid var(--border);
  }
  .position-table tbody tr:last-child > * { border-bottom: 0; }
  .position-table tr > :first-child { text-align: left; width: 46%; }
  .position-name { font-size: 13px; overflow-wrap: anywhere; }
  .position-name small { display: block; color: var(--muted); font-weight: 400; }
  .position-table td { font-size: 13px; font-variant-numeric: tabular-nums; overflow-wrap: anywhere; }
  .position-table button {
    padding: 0 2px; min-height: var(--control-height); border: 0; color: var(--accent); background: transparent; font-size: 12px;
  }
  .mobile-label { display: none; }
  .loss { color: var(--alert-text); }
  .gain { color: var(--green-text); }
  @container (max-width: 540px) {
    .position-table thead tr { display: flex; flex-wrap: wrap; justify-content: space-between; }
    .position-table thead tr > :first-child { width: auto; }
    .position-table tbody tr {
      display: grid; grid-template-columns: repeat(3, minmax(0, 1fr));
      padding-block: 6px; border-bottom: 1px solid var(--border);
    }
    .position-table tbody tr > * { border: 0; text-align: left; padding: 4px; }
    .position-table tbody tr > :first-child { width: auto; grid-column: 1 / -1; }
    .mobile-label { display: block; font-size: 11px; color: var(--muted); }
  }
  @container (max-width: 360px) {
    .position-controls { display: grid; grid-template-columns: minmax(0, 1fr); }
  }
</style>
