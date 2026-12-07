<script lang="ts">
  import { candles, candleTime } from './sample'

  let { selected, onselect }: { selected: number; onselect: (time: number) => void } = $props()

  const lowest = Math.min(...candles.map(({ low }) => low))
  const highest = Math.max(...candles.map(({ high }) => high))
  const step = Math.max(1, Math.ceil((highest - lowest) / 4))
  const bottom = Math.floor(lowest / step) * step
  const top = Math.ceil(highest / step) * step
  const ticks = Array.from({ length: (top - bottom) / step + 1 }, (_, index) => top - index * step)

  function position(price: number) {
    return 8 + (84 * (top - price)) / Math.max(top - bottom, step)
  }
</script>

<div class="chart" role="group" aria-label="Candlestick chart, prices in INR">
  <div class="chart-scroll">
    <div class="plot" style:min-width={candles.length * 1.5 + 'rem'}>
      {#each ticks as tick}
        <span class="gridline" style:top={position(tick) + '%'}></span>
      {/each}
      {#each candles as candle, index (candle.time)}
        <button
          type="button"
          class:down={candle.close < candle.open}
          aria-label={candleTime(candle.time) + ' IST candle'}
          aria-pressed={candle.time === selected}
          onclick={() => onselect(candle.time)}
        >
          <span
            class="wick"
            style:top={position(candle.high) + '%'}
            style:height={position(candle.low) - position(candle.high) + '%'}
          ></span>
          <span
            class="body"
            style:top={position(Math.max(candle.open, candle.close)) + '%'}
            style:height={Math.abs(position(candle.open) - position(candle.close)) + '%'}
          ></span>
          {#if index % 4 === 0}<span class="time">{candleTime(candle.time)}</span>{/if}
        </button>
      {/each}
    </div>
  </div>
  <div class="prices" aria-hidden="true">
    {#each ticks as tick}
      <span style:top={position(tick) + '%'}>{tick}</span>
    {/each}
  </div>
</div>

<style>
  .chart {
    --height: 14rem;
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    color: var(--muted);
    font-size: .75rem;
    font-variant-numeric: tabular-nums;
  }

  .chart-scroll { overflow-x: auto; padding-bottom: 1.5rem; }

  .plot {
    position: relative;
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: 1fr;
    height: var(--height);
    border-bottom: 1px solid var(--rule);
  }

  .gridline {
    position: absolute;
    inset-inline: 0;
    border-top: 1px solid var(--rule);
    pointer-events: none;
  }

  button {
    position: relative;
    min-width: 0;
    border: 0;
    padding: 0;
    background: transparent;
    color: inherit;
    --candle: #087767;
  }

  button.down { --candle: #b54d44; }
  button:hover { background: #edf3f580; }
  button[aria-pressed='true'] { background: #dbece780; }
  button:focus-visible { outline-offset: -2px; }

  .wick, .body {
    position: absolute;
    left: 50%;
    min-height: 1px;
    transform: translateX(-50%);
    background: var(--candle);
  }

  .wick { width: 1px; }
  .body { width: clamp(.65rem, 24%, 1.4rem); }
  .time { position: absolute; top: calc(100% + .3rem); left: 50%; transform: translateX(-50%); }
  button:first-of-type .time { left: .15rem; transform: none; }
  button[aria-pressed='true'] .time { color: var(--accent); font-weight: 700; }

  .prices {
    position: relative;
    height: var(--height);
    min-width: 2rem;
    border-left: 1px solid var(--rule);
  }

  .prices span {
    position: absolute;
    left: .4rem;
    transform: translateY(-50%);
  }
</style>
