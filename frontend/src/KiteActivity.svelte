<script lang="ts">
  import { onMount } from 'svelte'

  let { onSignedOut }: { onSignedOut: () => void } = $props()
  type Row = {
    order_id: string
    tradingsymbol: string
    exchange: string
    transaction_type: string
    quantity: number
    average_price: number
  }
  type Order = Row & { filled_quantity: number; status: string }
  type Trade = Row & { trade_id: string }
  let orders = $state<Order[]>([])
  let trades = $state<Trade[]>([])
  let error = $state('')
  let loading = $state(false)
  const lifecycle = new AbortController()
  const price = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR' })

  async function read<T>(resource: 'orders' | 'trades'): Promise<T> {
    const response = await fetch(`/api/broker/zerodha-kite-cli/${resource}`, {
      cache: 'no-store', signal: lifecycle.signal,
    })
    if (response.status === 401) onSignedOut()
    if (response.status === 409 || response.status === 503) {
      throw new Error('Run kite auth login on the backend host, then refresh.')
    }
    if (!response.ok) throw new Error('Could not load Kite CLI orders and trades.')
    return response.json()
  }

  async function load() {
    if (loading) return
    loading = true
    error = ''
    try {
      [orders, trades] = await Promise.all([read<Order[]>('orders'), read<Trade[]>('trades')])
    } catch (cause) {
      if (!lifecycle.signal.aborted) error = cause instanceof Error ? cause.message : 'Could not load Kite CLI activity.'
    } finally {
      loading = false
    }
  }

  onMount(() => {
    void load()
    return () => lifecycle.abort()
  })
</script>

<section class="card">
  <header class="card-head"><h2>Zerodha Kite CLI orders and trades</h2>
    <button class="action" type="button" onclick={load} disabled={loading}>Refresh</button>
  </header>
  {#if error}<p role="alert">{error}</p>
  {:else if loading}<p role="status">Loading Kite CLI activity…</p>
  {:else}
    <h3>Today's orders</h3>
    {#if orders.length}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
      <div class="table-frame" role="region" aria-label="Kite CLI orders" tabindex="0">
        <table>
          <thead><tr><th>Order ID</th><th>Instrument</th><th>Side</th><th>Filled / ordered</th><th>Average price</th><th>Status</th></tr></thead>
          <tbody>
            {#each orders as order (order.order_id)}
              <tr><td>{order.order_id}</td><td>{order.exchange}:{order.tradingsymbol}</td><td>{order.transaction_type}</td><td>{order.filled_quantity} / {order.quantity}</td><td>{price.format(order.average_price)}</td><td>{order.status}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}<p>No orders today.</p>{/if}
    <h3>Today's trades</h3>
    {#if trades.length}
      <!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard scrolling for the table.) -->
      <div class="table-frame" role="region" aria-label="Kite CLI trades" tabindex="0">
        <table>
          <thead><tr><th>Trade ID</th><th>Order ID</th><th>Instrument</th><th>Side</th><th>Quantity</th><th>Price</th></tr></thead>
          <tbody>
            {#each trades as trade (`${trade.order_id}:${trade.trade_id}`)}
              <tr><td>{trade.trade_id}</td><td>{trade.order_id}</td><td>{trade.exchange}:{trade.tradingsymbol}</td><td>{trade.transaction_type}</td><td>{trade.quantity}</td><td>{price.format(trade.average_price)}</td></tr>
            {/each}
          </tbody>
        </table>
      </div>
    {:else}<p>No trades today.</p>{/if}
  {/if}
</section>
