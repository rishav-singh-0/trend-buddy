<script lang="ts">
  import { tick } from 'svelte'
  import TradeExplorerChart, { type Activity, type SessionCandle } from './TradeExplorerChart.svelte'
  import { backtestRequest, dateTime, inr, type EventRow, type Run } from './backtests'

  let { run, result, onSignedOut }: { run: Run; result: NonNullable<Run['result']>; onSignedOut: () => void } = $props()
  const path = $derived('/' + run.id)
  const dayKey = new Intl.DateTimeFormat('en-CA', { timeZone: 'Asia/Kolkata', year: 'numeric', month: '2-digit', day: '2-digit' })
  const dayLabel = new Intl.DateTimeFormat('en-IN', { timeZone: 'UTC', day: 'numeric', month: 'short', year: 'numeric' })
  const shortDay = new Intl.DateTimeFormat('en-IN', { timeZone: 'UTC', day: 'numeric', month: 'short' })
  const displayDay = (date: string) => dayLabel.format(new Date(date))
  const signedMoney = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', signDisplay: 'exceptZero' })
  const fillCount = (count: number) => `${count} ${count === 1 ? 'fill' : 'fills'}`
  const sideName = (side: string) => side === 'buy' ? 'Buy' : 'Sell'
  const chargeLabels = {
    brokeragePaise: 'Brokerage', sttPaise: 'STT', exchangePaise: 'Exchange charges', ipftPaise: 'IPFT',
    sebiPaise: 'SEBI charges', gstPaise: 'GST', stampDutyPaise: 'Stamp duty', dpPaise: 'DP charges',
  } as const
  const timelineSize = 21
  type FillRow = EventRow & { event: { realizedPnlPaise?: number; decision: {
    side: 'buy' | 'sell'; shares: number; pricePaise: number; chargesPaise: number; chargeBreakdown?: Partial<Record<keyof typeof chargeLabels, number>>; cutoff: boolean; executionCandleTime?: number
  } } }

  const executionTime = (row: FillRow) => row.event.decision.cutoff
    ? row.event.time : row.event.decision.executionCandleTime ?? row.event.time

  let activity = $state<Activity[]>()
  let activityError = $state('')
  let activityAttempt = $state(0)
  let symbol = $state('')
  let date = $state('')
  let fills = $state<FillRow[]>([])
  let selectedSeq = $state<number>()
  let pending = $state(false)
  let more = $state(false)
  let fillError = $state('')
  let candleError = $state('')
  let candleAttempt = $state(0)
  let candles = $state<SessionCandle[]>()
  let timelineElement = $state<HTMLDivElement>()
  let fillRequest: AbortController | undefined

  const symbols = $derived(run.inputs.stocks.map(stock => stock.symbol))
  const sessions = $derived.by(() => {
    const byDate = new Map(result.equity.map(point => {
      const key = dayKey.format(point.time * 1000)
      return [key, { date: key, buys: 0, sells: 0, rows: [] as Activity[] }]
    }))
    for (const item of activity ?? []) {
      const day = byDate.get(item.date) ?? { date: item.date, buys: 0, sells: 0, rows: [] }
      day.rows.push(item)
      day.buys += item.buys
      day.sells += item.sells
      byDate.set(day.date, day)
    }
    return [...byDate.values()].sort((a, b) => a.date.localeCompare(b.date))
  })
  const count = (day: { buys: number; sells: number }) => day.buys + day.sells
  const current = $derived(sessions.find(day => day.date === date))
  const selectedIndex = $derived(sessions.findIndex(day => day.date === date))
  const timelineStart = $derived(Math.max(0, Math.min(selectedIndex - Math.floor(timelineSize / 2), sessions.length - timelineSize)))
  const timeline = $derived(sessions.slice(timelineStart, timelineStart + timelineSize))
  const peak = $derived(Math.max(1, ...timeline.map(count)))
  const symbolActivity = $derived(activity?.filter(item => item.symbol === symbol) ?? [])
  const selected = $derived(fills.find(row => row.seq === selectedSeq && row.event.decision.symbol === symbol)
    ?? fills.find(row => row.event.decision.symbol === symbol))

  function selectDate(next: string, keepSymbol = false) {
    const day = sessions.find(item => item.date === next)
    if (!day || next === date) return
    date = next
    selectedSeq = undefined
    if (!keepSymbol && day.rows.length && !day.rows.some(item => item.symbol === symbol)) symbol = day.rows[0].symbol
  }

  $effect(() => {
    activityAttempt
    const api = path
    const request = new AbortController()
    activityError = ''
    backtestRequest<Activity[]>(api + '/activity', request.signal, onSignedOut).then(items => {
      if (request.signal.aborted) return
      activity = items
      const busiest = sessions.reduce<(typeof sessions)[number] | undefined>((best, item) => !best || count(item) > count(best) ? item : best, undefined)
      symbol = busiest?.rows[0]?.symbol ?? symbols[0] ?? ''
      date = busiest?.date ?? ''
    }).catch(failure => {
      if (!request.signal.aborted) activityError = failure.message
    })
    return () => request.abort()
  })

  $effect(() => {
    candleAttempt
    const api = path
    const stock = symbol
    if (!stock) return
    const request = new AbortController()
    candles = undefined
    candleError = ''
    backtestRequest<SessionCandle[]>(api + '/candles/' + encodeURIComponent(stock), request.signal, onSignedOut)
      .then(items => { if (!request.signal.aborted) candles = items })
      .catch(failure => { if (!request.signal.aborted) candleError = failure.message })
    return () => request.abort()
  })

  $effect(() => {
    const container = timelineElement
    const selectedDay = date
    if (!container || !selectedDay) return
    void tick().then(() => {
      if (date !== selectedDay) return
      const button = container.querySelector('button[aria-pressed="true"]')
      if (!button) return
      const current = button.getBoundingClientRect()
      const viewport = container.getBoundingClientRect()
      if (current.left < viewport.left) container.scrollLeft -= viewport.left - current.left
      if (current.right > viewport.right) container.scrollLeft += current.right - viewport.right
    })
  })

  async function loadFills(api: string, day: string, append = false) {
    fillRequest?.abort()
    const controller = new AbortController()
    fillRequest = controller
    if (!append) {
      fills = []
      more = false
    }
    pending = true
    fillError = ''
    try {
      const after = append ? fills.at(-1)?.seq ?? 0 : 0
      const page = await backtestRequest<FillRow[]>(`${api}/events?fills=true&session=${day}&after=${after}`, controller.signal, onSignedOut)
      if (controller.signal.aborted) return
      fills = append ? [...fills, ...page] : page
      more = page.length === 200
    } catch (failure) {
      if (!controller.signal.aborted) fillError = failure instanceof Error ? failure.message : 'Could not load session fills.'
    } finally {
      if (!controller.signal.aborted) pending = false
    }
  }

  $effect(() => {
    const day = date
    const api = path
    if (day) {
      // Initial reads must not depend on pagination state.
      void loadFills(api, day)
    }
    return () => fillRequest?.abort()
  })
</script>

<section class="card explorer-activity" aria-labelledby="activity-title">
  <header class="explorer-header">
    <div><h2 id="activity-title">Fill activity</h2><p>Buy and sell fills across {symbols.length === 1 ? '1 symbol' : `all ${symbols.length} symbols`}, by session.</p></div>
    {#if activity && sessions.length}
      <label class="explorer-picker">Session <select value={date} onchange={event => selectDate(event.currentTarget.value)}>
        {#each sessions as day (day.date)}<option value={day.date}>{displayDay(day.date)} · {fillCount(count(day))}</option>{/each}
      </select></label>
    {/if}
  </header>
  {#if activityError}
    <p role="alert">{activityError}</p><button class="action" type="button" onclick={() => activityAttempt++}>Retry fill activity</button>
  {:else if !activity}
    <p role="status">Loading fill activity…</p>
  {:else if timeline.length}
    <div class="explorer-timeline" bind:this={timelineElement} style:--sessions={timeline.length} role="group" aria-label="Fills by session">
      {#each timeline as day, index (day.date)}
        {@const label = `${displayDay(day.date)}: ${day.buys} buy, ${day.sells} sell`}
        <button type="button" aria-pressed={day.date === date} aria-label={label} title={label} onclick={() => selectDate(day.date)}>
          <span class="explorer-bar" aria-hidden="true">
            <i class="explorer-sell" style:--bar-height={`${day.sells / peak * 90}%`}></i>
            <i class="explorer-buy" style:--bar-height={`${day.buys / peak * 90}%`}></i>
          </span>
          <span class="explorer-tick" aria-hidden="true">{index % 5 === 0 ? Number(day.date.slice(-2)) : ''}</span>
        </button>
      {/each}
    </div>
    <div class="explorer-axis">
      <span>{shortDay.formatRange(new Date(timeline[0].date), new Date(timeline.at(-1)!.date))}</span>
      <span><span><b class="explorer-buy">●</b> Buy</span><span><b class="explorer-sell">●</b> Sell</span></span>
    </div>
  {:else}
    <p class="explorer-empty">No sessions recorded for this run.</p>
  {/if}
</section>

{#if current}
  <div class="explorer-workspace">
    <section class="card explorer-fills" aria-labelledby="fill-title">
      <h2 id="fill-title">Session fills</h2>
      <p role="status">{displayDay(date)} · {fillCount(count(current))}</p>
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the fills list.) -->
      <div id="explorer-orders" role="region" tabindex="0" aria-label="Session fill list">
        {#each fills as row (row.seq)}
          {@const fill = row.event.decision}
          <button type="button" class="explorer-order" aria-pressed={selected?.seq === row.seq}
            aria-label={`${sideName(fill.side)} ${fill.shares} ${fill.symbol} at ${inr(fill.pricePaise)} · ${dateTime(executionTime(row))} IST`}
            onclick={() => { symbol = fill.symbol; selectedSeq = row.seq }}>
            <span><strong>{fill.symbol}</strong><small>{fill.shares} {fill.shares === 1 ? 'share' : 'shares'} · {inr(fill.pricePaise)}</small></span>
            <span class={`explorer-side explorer-${fill.side}`}>{sideName(fill.side)}</span>
          </button>
        {/each}
        {#if pending}<p role="status">Loading fills…</p>{/if}
        {#if fillError}
          <p role="alert">{fillError}</p><button class="action" type="button" onclick={() => loadFills(path, date, fills.length > 0)}>Retry fills</button>
        {:else if !pending && !fills.length}
          <p class="explorer-empty">No executions this session.</p>
        {/if}
        {#if more && !fillError}<button class="action" type="button" disabled={pending} onclick={() => loadFills(path, date, true)}>Load more fills</button>{/if}
      </div>
    </section>
    <section class="card explorer-price" aria-labelledby="price-title">
      <header class="explorer-header">
        <div><h2 id="price-title">Price &amp; fills</h2><p>NSE · Session OHLC · INR</p></div>
        <label class="explorer-picker">Symbol <select bind:value={symbol} onchange={() => { selectedSeq = undefined }}>
          {#each symbols as stock (stock)}<option value={stock}>{stock}</option>{/each}
        </select></label>
      </header>
      {#if candleError}
        <p role="alert">{candleError}</p><button class="action" type="button" onclick={() => candleAttempt++}>Retry price chart</button>
      {:else if !candles}
        <p class="explorer-price-message" role="status">Loading price chart…</p>
      {:else if candles.length}
        <TradeExplorerChart {candles} activity={symbolActivity} session={date} onSelect={picked => selectDate(picked, true)}
          label={`${symbol} session candlesticks with buy and sell markers. Select a session to inspect exact fills.`} />
        {#if !candles.some(candle => candle.time === date)}
          <p class="stats-subtitle" role="status">No recorded candle for {symbol} on {displayDay(date)}.</p>
        {/if}
      {:else}
        <p class="explorer-price-message" role="status">No recorded candles for {symbol} in this run.</p>
      {/if}
      <p class="explorer-detail" role="status">
        {#if selected}
          {@const fill = selected.event.decision}
          <strong class={`explorer-${fill.side}`}>{sideName(fill.side)} · {dateTime(executionTime(selected))} IST</strong>
          <span>{fill.shares} {fill.shares === 1 ? 'share' : 'shares'} at {inr(fill.pricePaise)} · Charges {inr(fill.chargesPaise)}{fill.cutoff ? ' · Square-off' : ''}{#if fill.cutoff && fill.executionCandleTime !== undefined && dayKey.format(fill.executionCandleTime * 1000) !== date} · Priced from {displayDay(dayKey.format(fill.executionCandleTime * 1000))}{/if}{#if selected.event.realizedPnlPaise !== undefined} · Realized P&amp;L {signedMoney.format(selected.event.realizedPnlPaise / 100)}{/if}</span>
        {:else if !pending && !fillError}
          {#if current.rows.some(item => item.symbol === symbol)}
            Load more session fills to inspect {symbol}.
          {:else if symbolActivity.length}
            No {symbol} fill on {displayDay(date)}.
          {:else}
            No fills for {symbol} in this run.
          {/if}
        {/if}
      </p>
      {#if selected?.event.decision.chargeBreakdown}
        <details>
          <summary>Itemized transaction charges</summary>
          <dl class="allocation">
            {#each Object.entries(chargeLabels) as [key, label] (key)}
              {@const cost = selected.event.decision.chargeBreakdown[key as keyof typeof chargeLabels]}
              {#if cost !== undefined}<div><dt>{label}</dt><dd>{inr(cost)}</dd></div>{/if}
            {/each}
          </dl>
        </details>
      {/if}
    </section>
  </div>
{/if}
