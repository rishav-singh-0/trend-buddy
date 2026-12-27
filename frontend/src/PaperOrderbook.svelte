<script lang="ts">
  import { untrack } from 'svelte'
  import { marketDate } from './market-data'
  import { orderTypes, paperDate, paperMoney, paperTime, strategyLabels, type OrderRun, type PaperOrder } from './paper-runs'

  let { runs, dashboard = false, loading = false, scoped = false }: {
    runs: OrderRun[] | undefined
    dashboard?: boolean
    loading?: boolean
    scoped?: boolean
  } = $props()
  type Row = PaperOrder & { run: OrderRun; stamp?: string; date?: string }
  type Dates = { from: string; to: string }
  const toRow = (order: PaperOrder, run: OrderRun): Row => {
    const stamp = order.fills[0]?.quoteTime
    return { ...order, run, stamp, date: stamp ? paperDate(stamp) : undefined }
  }
  const orderStatus: Record<string, string> = {
    pending: 'Open', filled: 'Filled', partial: 'Partially filled', canceled: 'Canceled', rejected: 'Rejected',
  }
  const readable = (value: string) => value.charAt(0).toUpperCase() + value.slice(1)
  let rows = $derived(runs?.flatMap(run => run.orders.map(order => toRow(order, run))).sort((a, b) =>
    (b.stamp ?? '').localeCompare(a.stamp ?? '') || b.id - a.id) ?? [])
  let latest = $derived(rows.find(row => row.date)?.date ?? '')
  let applied = $state<Dates>()
  let draft = $state<Dates>({ from: '', to: '' })
  let dates = $derived(applied ?? { from: latest, to: latest })
  let dateError = $state('')
  const query = new URLSearchParams(location.search)
  const linkedOrder = location.hash.startsWith('#paper-order-')
  const savedPeriod = query.get('time')
  let period = $state(!linkedOrder && (savedPeriod === 'session' || savedPeriod === 'week') ? savedPeriod : 'all')
  let strategy = $state(untrack(() => scoped ? '' : query.get('strategy') ?? ''))

  function saveFilters(time: string, strategyId: string) {
    period = time
    strategy = strategyId
    const url = new URL(location.href)
    if (time === 'all') url.searchParams.delete('time')
    else url.searchParams.set('time', time)
    if (strategyId) url.searchParams.set('strategy', strategyId)
    else url.searchParams.delete('strategy')
    url.hash = ''
    history.replaceState(null, '', url)
  }
  let strategySearch = $state('')
  let strategyPopover = $state<HTMLDivElement>()
  let strategies = $derived([...new Set(runs?.map(run => run.strategy))].filter(item =>
    (strategyLabels[item] ?? item).toLowerCase().includes(strategySearch.trim().toLowerCase())))
  let selected = $state<Row>()
  let dateDialog: HTMLDialogElement
  let detailDialog: HTMLDialogElement
  let weekStart = $derived(latest ? new Date(Date.parse(latest) - 6 * 86_400_000).toISOString().slice(0, 10) : '')
  let matching = $derived(rows.filter(row => {
    if (dashboard) return !row.date ? !applied : row.date >= dates.from && row.date <= dates.to
    return (!strategy || row.run.strategy === strategy)
      && (period === 'all' || !!row.date && row.date >= (period === 'session' ? latest : weekStart))
  }))

  function openDates() {
    draft = { ...dates }
    dateError = ''
    dateDialog.showModal()
  }
  function applyDates(event: SubmitEvent) {
    event.preventDefault()
    if (draft.to < draft.from) {
      dateError = 'To must be on or after From.'
      return
    }
    applied = { ...draft }
    dateDialog.close()
  }
  function show(row: Row) {
    selected = row
    detailDialog.showModal()
  }
</script>

{#snippet entries()}
  <div class="entries">
    {#each matching as row (row.run.id + ':' + row.id)}
      <div class="entry">
        <div>
          <h3>{row.run.instrument} · {readable(row.side)} {row.requestedShares}</h3>
          <p>#{row.id} · {row.stamp && row.date ? `${!dashboard || dates.from !== dates.to ? marketDate(row.date) + ' · ' : ''}${paperTime.format(new Date(row.stamp))} IST (first fill)` : 'Order time unavailable'} · Run #{row.run.id}</p>
        </div>
        <div><span class="pill" class:green={row.status === 'filled'} class:amber={row.status !== 'filled'}>{readable(row.status)}</span>
          <button class="text-action" type="button" onclick={() => show(row)}>Order details <span aria-hidden="true">›</span></button>
        </div>
      </div>
    {:else}
      <p class="status-empty" role="status">{loading ? 'Loading paper orders…' : !runs ? 'Paper orders are unavailable.' : dashboard ? 'No paper orders in this date range.' : 'No matching paper orders.'}</p>
    {/each}
  </div>
{/snippet}

{#if dashboard}
  <section class="card" style:--span={7} aria-labelledby="dashboard-orders-title">
    <div class="card-head"><div><h2 id="dashboard-orders-title">Order Book</h2>
      <p role="status">{dates.from ? `Paper orders · ${marketDate(dates.from)}${dates.from === dates.to ? '' : ' – ' + marketDate(dates.to)} · IST` : 'Paper orders · IST'}</p></div>
      <button class="icon-button" type="button" disabled={!runs} aria-label="Filter orders by date" aria-haspopup="dialog" onclick={openDates}>
        <svg class="icon" aria-hidden="true"><use href="#i-filter" /></svg>
      </button>
    </div>
    {@render entries()}
  </section>
{:else}
  <div class="order-layout">
    <form class="card order-filters" onsubmit={event => event.preventDefault()}>
      <label>Time <select value={period} onchange={(event) => saveFilters(event.currentTarget.value, strategy)}>
        <option value="all">All dates</option>
        <option value="session" disabled={!latest}>Latest session{latest ? ' · ' + marketDate(latest) : ''}</option>
        <option value="week" disabled={!latest}>Last 7 days{latest ? ' · to ' + marketDate(latest) : ''}</option>
      </select></label>
      {#if !scoped}
        <div class="order-choice">
          <span id="order-strategy-label">Strategy</span>
          <button class="order-choice-trigger" type="button" popovertarget="order-strategies" aria-labelledby="order-strategy-label order-strategy-value">
            <span id="order-strategy-value">{strategy ? strategyLabels[strategy] ?? strategy : 'All strategies'}</span>
          </button>
          <div class="order-choice-popover" id="order-strategies" popover bind:this={strategyPopover}>
            <input type="search" aria-label="Search strategies" placeholder="Search strategies" bind:value={strategySearch} />
            <div class="order-choice-list">
              <button type="button" aria-pressed={!strategy} onclick={() => { saveFilters(period, ''); strategyPopover?.hidePopover() }}>All strategies</button>
              {#each strategies as item (item)}
                <button type="button" aria-pressed={item === strategy} onclick={() => { saveFilters(period, item); strategyPopover?.hidePopover() }}>{strategyLabels[item] ?? item}</button>
              {:else}<p role="status">No matching strategies.</p>{/each}
            </div>
          </div>
        </div>
        <label>Tag <select disabled><option>Tags unavailable</option></select></label>
      {/if}
      <button class="action" type="button" onclick={() => { saveFilters('all', ''); strategySearch = '' }}>Clear filters</button>
    </form>
    <section class="order-results" aria-label="Paper orders">
      <p class="result-count" role="status">{matching.length} of {rows.length} orders · IST</p>
      {#if matching.length}
        <!-- svelte-ignore a11y_no_noninteractive_tabindex (The table horizontally scrolls at narrow widths.) -->
        <div class="table-frame" role="region" aria-label="Orderbook" tabindex="0">
          <table>
            <caption class="sr-only">Orderbook</caption>
            <thead><tr>
              {#each ['Order', 'Time (IST)', 'Deployment', 'Tag', 'Symbol', 'Side / Qty', 'Price', 'Type', 'Status'] as column}
                <th scope="col">{column}</th>
              {/each}
            </tr></thead>
            <tbody>
              {#each matching as row (row.run.id + ':' + row.id)}
                {@const fill = row.fills[0]}
                {@const anchor = `paper-order-${row.id}`}
                <tr id={scoped ? anchor : undefined} tabindex={scoped ? -1 : undefined}>
                  <th scope="row"><button class="text-action" type="button" onclick={() => show(row)} aria-label={`Order details for #${row.id}`}>#{row.id}</button></th>
                  <td>{row.date ? marketDate(row.date) : '—'}{#if row.stamp}<small>{paperTime.format(new Date(row.stamp))} · first fill</small>{/if}</td>
                  <td>
                    {#if scoped}
                      <span class="run-name">{strategyLabels[row.run.strategy] ?? row.run.strategy}</span><small>Run #{row.run.id}</small>
                    {:else}
                      <a href={`/deploy/runs/${row.run.id}?view=orders#${anchor}`} aria-label={`Open order #${row.id} in run #${row.run.id}`}>
                        <span class="run-name">{strategyLabels[row.run.strategy] ?? row.run.strategy}</span><small>Run #{row.run.id}</small>
                      </a>
                    {/if}
                  </td>
                  <td>—</td><td>{row.run.instrument}</td>
                  <td>{readable(row.side)} · {row.requestedShares}<small>{row.filledShares} filled</small></td>
                  <td>{fill ? paperMoney.format(fill.pricePaise / 100) : '—'}{#if fill}<small>First fill</small>{/if}</td><td>{orderTypes[row.execution?.type ?? 'market']}</td>
                  <td><span class="pill dot" class:green={row.status === 'filled'} class:blue={row.status === 'pending'}
                    class:amber={row.status === 'partial' || row.status === 'rejected'}>{orderStatus[row.status] ?? readable(row.status)}</span></td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {:else}<p class="card empty-orders" role="status">{loading ? 'Loading paper orders…' : runs ? scoped && !rows.length ? 'No orders for this deployment yet.' : 'No orders match these filters.' : 'Paper orders are unavailable.'}</p>{/if}
    </section>
  </div>
{/if}

<dialog class="dialog" bind:this={dateDialog} aria-labelledby="order-filter-title">
  <header><h2 id="order-filter-title">Filter orders by date</h2></header>
  <form onsubmit={applyDates}>
    <div class="order-range-fields">
      <label>From <input type="date" required bind:value={draft.from} oninput={() => { dateError = '' }} /></label>
      <label>To <input type="date" required bind:value={draft.to} oninput={() => { dateError = '' }} aria-invalid={!!dateError} /></label>
    </div>
    {#if dateError}<p role="alert">{dateError}</p>{/if}
    <div class="filter-footer">
      <button class="action" type="button" disabled={!latest} onclick={() => { draft = { from: latest, to: latest }; dateError = '' }}>Latest session</button>
      <button class="action" type="button" onclick={() => dateDialog.close()}>Cancel</button>
      <button class="action primary" type="submit">Apply</button>
    </div>
  </form>
</dialog>

<dialog class="dialog" bind:this={detailDialog} aria-labelledby="order-detail-title">
  <header><h2 id="order-detail-title">Paper order #{selected?.id ?? ''}</h2></header>
  {#if selected}
    <p>{selected.run.instrument} · {readable(selected.side)} · {readable(selected.status)} · <a class="text-action" href={`/deploy/runs/${selected.run.id}#paper-order-${selected.id}`}>Run #{selected.run.id}</a></p>
    <dl class="allocation">
      <div><dt>Order type</dt><dd>{orderTypes[selected.execution?.type ?? 'market']}</dd></div>
      {#if selected.execution?.limitPaise !== undefined}
        <div><dt>Limit price</dt><dd>{paperMoney.format(selected.execution.limitPaise / 100)}</dd></div>
      {/if}
      {#if selected.execution?.triggerPaise !== undefined}
        <div><dt>Trigger price</dt><dd>{paperMoney.format(selected.execution.triggerPaise / 100)}</dd></div>
      {/if}
      <div><dt>Requested shares</dt><dd>{selected.requestedShares}</dd></div>
      <div><dt>Filled shares</dt><dd>{selected.filledShares}</dd></div>
      <div><dt>Canceled shares</dt><dd>{selected.canceledShares}</dd></div>
      <div><dt>Reserved</dt><dd>{paperMoney.format(selected.reservedPaise / 100)}</dd></div>
    </dl>
    {#each selected.fills as fill}
      <p>{fill.shares} at {paperMoney.format(fill.pricePaise / 100)} · {marketDate(paperDate(fill.quoteTime))} · {paperTime.format(new Date(fill.quoteTime))} IST</p>
    {/each}
  {/if}
  <footer><form method="dialog"><button class="action">Close</button></form></footer>
</dialog>
