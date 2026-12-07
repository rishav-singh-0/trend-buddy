<script lang="ts">
  import { onMount } from 'svelte'
  import { CandlestickSeries, ColorType, createChart, createSeriesMarkers, type ISeriesMarkersPluginApi, type Time, type UTCTimestamp } from 'lightweight-charts'
  import { candles, candleTime } from './sample'

  let { selected, onselect }: { selected: UTCTimestamp; onselect: (time: UTCTimestamp) => void } = $props()
  let container: HTMLDivElement
  let markers = $state.raw<ISeriesMarkersPluginApi<Time>>()

  function formatChartTime(time: Time) {
    return typeof time === 'number' ? candleTime(time) : ''
  }

  $effect(() => {
    markers?.setMarkers([{ time: selected, position: 'aboveBar', shape: 'arrowDown', color: '#086b60' }])
  })

  onMount(() => {
    const chart = createChart(container, {
      autoSize: true,
      layout: {
        background: { type: ColorType.Solid, color: '#ffffff' },
        textColor: '#4b606b',
      },
      grid: { vertLines: { visible: false }, horzLines: { color: '#e6edf0' } },
      localization: { timeFormatter: formatChartTime },
      timeScale: {
        timeVisible: true,
        secondsVisible: false,
        tickMarkFormatter: formatChartTime,
      },
    })
    const series = chart.addSeries(CandlestickSeries, {
      upColor: '#087767',
      downColor: '#b54d44',
      wickUpColor: '#087767',
      wickDownColor: '#b54d44',
      borderVisible: false,
      priceLineVisible: false,
      lastValueVisible: false,
    })
    series.setData(candles)
    markers = createSeriesMarkers(series)
    chart.timeScale().fitContent()
    chart.subscribeClick(({ time }) => {
      if (typeof time === 'number') onselect(time)
    })
    return () => chart.remove()
  })
</script>

<div class="chart" bind:this={container}></div>
<p><a href="https://www.tradingview.com/">TradingView Lightweight Charts™</a> Copyright © 2025 TradingView, Inc.</p>

<style>
  .chart { height: 16rem; }
  p { margin: .35rem 0 0; font-size: .72rem; }
</style>
