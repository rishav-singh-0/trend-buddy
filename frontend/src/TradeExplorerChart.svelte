<script module lang="ts">
  export type SessionCandle = { time: string; open: number; high: number; low: number; close: number }
  export type Activity = { date: string; symbol: string; buys: number; sells: number }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import {
    createChart, createSeriesMarkers, CandlestickSeries, ColorType,
    type IChartApi, type ISeriesApi, type ISeriesMarkersPluginApi, type SeriesMarker, type Time,
  } from 'lightweight-charts'
  import { inr } from './backtests'

  let { candles, activity, session, onSelect, label }: {
    candles: SessionCandle[]; activity: Activity[]; session: string; onSelect: (date: string) => void; label: string
  } = $props()
  let plot = $state<HTMLDivElement>()
  let failed = $state(false)
  let mounted = $state.raw<{ chart: IChartApi; series: ISeriesApi<'Candlestick'>; markers: ISeriesMarkersPluginApi<Time> }>()
  let theme = $state({ buy: '', sell: '' })

  onMount(() => {
    if (!plot) return
    const element = plot
    let chart: IChartApi | undefined
    let observer: MutationObserver | undefined
    try {
      chart = createChart(element, {
        autoSize: true,
        layout: { fontFamily: 'system-ui, sans-serif', fontSize: 11 },
        grid: { vertLines: { visible: false } },
        localization: { priceFormatter: price => inr(price * 100) },
        handleScroll: { vertTouchDrag: false },
      })
      const series = chart.addSeries(CandlestickSeries, {
        borderVisible: false, lastValueVisible: false, priceLineVisible: false,
      })
      const markers = createSeriesMarkers(series)
      chart.subscribeClick(({ time, hoveredObjectId }) => {
        if (typeof hoveredObjectId === 'string' && hoveredObjectId.startsWith('fill:')) {
          onSelect(hoveredObjectId.slice(5))
        } else if (typeof time === 'string') onSelect(time)
        else if (time && typeof time === 'object') {
          onSelect(`${time.year}-${String(time.month).padStart(2, '0')}-${String(time.day).padStart(2, '0')}`)
        }
      })
      const applyTheme = () => {
        const styles = getComputedStyle(element)
        const color = (token: string) => styles.getPropertyValue(token).trim()
        const border = color('--border')
        theme = { buy: color('--explorer-buy'), sell: color('--explorer-sell') }
        chart?.applyOptions({
          layout: { background: { type: ColorType.Solid, color: color('--surface') }, textColor: color('--muted') },
          grid: { horzLines: { color: border } },
          rightPriceScale: { borderColor: border },
          timeScale: { borderColor: border },
        })
        series.applyOptions({ upColor: theme.buy, wickUpColor: theme.buy, downColor: theme.sell, wickDownColor: theme.sell })
      }
      applyTheme()
      observer = new MutationObserver(applyTheme)
      observer.observe(document.documentElement, { attributeFilter: ['data-theme'] })
      mounted = { chart, series, markers }
    } catch {
      failed = true
    }
    return () => { observer?.disconnect(); chart?.remove() }
  })

  $effect(() => {
    if (!mounted) return
    mounted.series.setData(candles)
    mounted.chart.timeScale().fitContent()
  })

  $effect(() => {
    if (!mounted) return
    const dates = new Set(candles.map(candle => candle.time))
    const points: SeriesMarker<Time>[] = []
    for (const item of activity) {
      if (!dates.has(item.date)) continue
      if (item.buys) points.push({
        time: item.date, id: 'fill:' + item.date, position: 'belowBar', shape: 'arrowUp',
        color: theme.buy, text: item.date === session ? `Buy${item.buys > 1 ? ' ×' + item.buys : ''}` : undefined,
      })
      if (item.sells) points.push({
        time: item.date, id: 'fill:' + item.date, position: 'aboveBar', shape: 'arrowDown',
        color: theme.sell, text: item.date === session ? `Sell${item.sells > 1 ? ' ×' + item.sells : ''}` : undefined,
      })
    }
    mounted.markers.setMarkers(points)
  })

  $effect(() => {
    const chart = mounted?.chart
    const index = candles.findIndex(candle => candle.time === session)
    if (!chart || index < 0) return
    const range = chart.timeScale().getVisibleLogicalRange()
    if (!range || (index >= range.from && index <= range.to)) return
    const half = (range.to - range.from) / 2
    chart.timeScale().setVisibleLogicalRange({ from: index - half, to: index + half })
  })
</script>

{#if failed}<p role="status">Price chart unavailable. You can still inspect the session fills.</p>{/if}
<div id="explorer-candles" bind:this={plot} role="group" aria-label={label} hidden={failed}></div>
