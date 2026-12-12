<script lang="ts">
  import { onMount } from 'svelte'
  import { createChart, LineSeries, type IChartApi, type ISeriesApi, type UTCTimestamp } from 'lightweight-charts'
  import { marketTime } from './market-data'

  let { frames }: { frames: { time: number; equityPaise: number }[] } = $props()
  let plot: HTMLDivElement
  let mounted = $state.raw<{ chart: IChartApi; series: ISeriesApi<'Line'> }>()
  let failed = $state(false)

  onMount(() => {
    let chart: IChartApi | undefined
    try {
      chart = createChart(plot, {
        autoSize: true,
        layout: { attributionLogo: false, textColor: '#526176', fontFamily: 'system-ui, sans-serif' },
        grid: { vertLines: { color: '#e8edf4' }, horzLines: { color: '#e8edf4' } },
        timeScale: {
          timeVisible: true,
          secondsVisible: false,
          tickMarkFormatter: (time) => marketTime(Number(time)),
        },
        localization: { timeFormatter: (time) => marketTime(Number(time)) },
        handleScroll: { vertTouchDrag: false },
      })
      const series = chart.addSeries(LineSeries, {
        color: '#2356bf', lastValueVisible: false, priceLineVisible: false, pointMarkersVisible: true,
      })
      mounted = { chart, series }
    } catch {
      failed = true
    }
    return () => chart?.remove()
  })

  $effect(() => {
    if (!mounted) return
    mounted.series.setData(frames.map(({ time, equityPaise }) => ({ time: time as UTCTimestamp, value: equityPaise / 100 })))
    mounted.chart.timeScale().fitContent()
  })
</script>

{#if failed}
  <p class="muted" role="status">The equity chart could not load. Equity values are available below.</p>
{/if}
<div class="equity-chart" bind:this={plot} hidden={failed} role="img" aria-label="Equity in INR at candle closes. Equity values are available below."></div>
<footer class="chart-credits">Charts by <a href="https://www.tradingview.com/">TradingView</a></footer>

<style>
  .equity-chart { height: 180px; }
</style>
