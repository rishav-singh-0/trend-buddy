<script module lang="ts">
  export interface CandleMarker {
    key: string
    time: number
    label: string
    text: string
    color: string
    selected: boolean
  }
</script>

<script lang="ts">
  import { onMount } from 'svelte'
  import {
    CandlestickSeries,
    createChart,
    type CandlestickData,
    type IChartApi,
    type ISeriesApi,
    type UTCTimestamp,
    type WhitespaceData,
  } from 'lightweight-charts'
  import { marketTime, SECONDS_PER_MINUTE, type Candle } from './market-data'

  let {
    candles,
    label = 'Candlestick chart. Candle prices are available in the table below.',
    fallback = 'The chart could not load. Candle prices are available in the table below.',
    intervalSeconds = SECONDS_PER_MINUTE,
    showTime = true,
    markers = [],
    onMarkerClick,
    scheduledTimes,
    fromTime,
    throughTime,
  }: {
    candles: Candle[]
    label?: string
    fallback?: string
    intervalSeconds?: number
    showTime?: boolean
    markers?: CandleMarker[]
    onMarkerClick?: (key: string) => void
    scheduledTimes?: number[]
    fromTime?: number
    throughTime?: number
  } = $props()
  let plot = $state<HTMLDivElement>()
  let failed = $state(false)
  let mounted = $state.raw<{ chart: IChartApi; series: ISeriesApi<'Candlestick'> }>()
  let visibleMarkers = $state.raw<(CandleMarker & { x: number })[]>([])
  let pointCount = 0
  let priorInterval: number | undefined

  function positionMarkers() {
    if (!mounted || !onMarkerClick) return
    const scale = mounted.chart.timeScale()
    const width = scale.width()
    const positions = markers.flatMap((marker) => {
      const x = scale.timeToCoordinate(marker.time as UTCTimestamp)
      return x !== null && x >= 0 && x <= width ? [{ ...marker, x: Math.max(15, Math.min(x, width - 15)) }] : []
    })
    const active = positions.find((marker) => marker.selected)
    const visible = []
    for (const marker of positions) {
      if (marker !== active && active && Math.abs(active.x - marker.x) < 32) continue
      const previous = visible.at(-1)
      if (!previous || marker.x - previous.x >= 32) visible.push(marker)
    }
    visibleMarkers = visible
  }

  onMount(() => {
    if (!plot) return
    let chart: IChartApi | undefined

    try {
      chart = createChart(plot, {
        autoSize: true,
        layout: {
          attributionLogo: false,
          textColor: '#526176',
          fontFamily: 'system-ui, sans-serif',
          fontSize: 12,
        },
        grid: { vertLines: { color: '#e8edf4' }, horzLines: { color: '#e8edf4' } },
        rightPriceScale: { borderColor: '#cfd8e5' },
        timeScale: {
          borderColor: '#cfd8e5',
          timeVisible: showTime,
          secondsVisible: false,
          ...(showTime ? { tickMarkFormatter: (time) => marketTime(Number(time)) } : {}),
        },
        localization: showTime ? { timeFormatter: (time) => marketTime(Number(time)) } : {},
        handleScroll: { vertTouchDrag: false },
      })

      const series = chart.addSeries(CandlestickSeries, {
        upColor: '#087d6f',
        downColor: '#c83b4b',
        wickUpColor: '#087d6f',
        wickDownColor: '#c83b4b',
        borderVisible: false,
        lastValueVisible: false,
        priceLineVisible: false,
      })

      if (onMarkerClick) {
        const scale = chart.timeScale()
        scale.subscribeSizeChange(positionMarkers)
        scale.subscribeVisibleLogicalRangeChange(positionMarkers)
      }
      mounted = { chart, series }
    } catch {
      chart?.remove()
      failed = true
      return
    }

    return () => chart?.remove()
  })

  $effect(() => {
    if (!mounted) return
    const { chart, series } = mounted
    const points: (CandlestickData<UTCTimestamp> | WhitespaceData<UTCTimestamp>)[] = []
    if (scheduledTimes) {
      const observed = new Map(candles.map((candle) => [candle.time, candle]))
      for (const time of scheduledTimes) {
        points.push({ ...observed.get(time), time: time as UTCTimestamp })
      }
    } else {
      for (const [index, candle] of candles.entries()) {
        const previous = candles[index - 1]
        const firstWhitespace = previous ? previous.time + intervalSeconds : fromTime
        if (firstWhitespace !== undefined) {
          for (let time = firstWhitespace; time < candle.time; time += intervalSeconds) {
            points.push({ time: time as UTCTimestamp })
          }
        }
        points.push({ ...candle, time: candle.time as UTCTimestamp })
      }
      const last = candles.at(-1)
      if (last && throughTime !== undefined) {
        for (let time = last.time + intervalSeconds; time <= throughTime; time += intervalSeconds) {
          points.push({ time: time as UTCTimestamp })
        }
      }
    }

    try {
      const timeScale = chart.timeScale()
      const previousRange = timeScale.getVisibleLogicalRange()
      series.setData(points)
      if (priorInterval !== intervalSeconds || !previousRange || (previousRange.from <= 0 && previousRange.to >= pointCount - 1)) {
        if (fromTime !== undefined && points.length) {
          // fitContent anchors its right edge to the last priced candle.
          timeScale.setVisibleLogicalRange({ from: -0.5, to: points.length - 0.5 })
        } else {
          timeScale.fitContent()
        }
      } else {
        const shift = previousRange.to >= pointCount - 1 ? points.length - pointCount : 0
        timeScale.setVisibleLogicalRange({ from: previousRange.from + shift, to: previousRange.to + shift })
      }
      pointCount = points.length
      priorInterval = intervalSeconds
    } catch {
      failed = true
    }
  })

  $effect(positionMarkers)
</script>

{#if failed}
  <p class="plot-message" role="status">{fallback}</p>
{:else}
  <div class="chart" bind:this={plot} role="img" aria-label={label}></div>
  {#if onMarkerClick}
    <div class="marker-lane" role="group" aria-label="Events on the visible chart">
      {#each visibleMarkers as marker (marker.key)}
        <button type="button" class="secondary" style:left={marker.x + 'px'} style:--marker-color={marker.color}
          aria-pressed={marker.selected} aria-label={marker.label} title={marker.label}
          onclick={() => onMarkerClick?.(marker.key)}>{marker.text}</button>
      {/each}
    </div>
  {/if}
{/if}

<style>
  .marker-lane {
    position: relative;
    height: 44px;
    border-top: 1px solid var(--grid);
    background: var(--shelf);
  }
  .marker-lane button {
    position: absolute;
    inset-block: 2px;
    min-height: 0;
    width: 30px;
    padding: 0;
    transform: translateX(-50%);
    color: var(--marker-color);
    font-size: 12px;
  }
  .marker-lane button[aria-pressed="true"] {
    border-color: var(--accent);
    background: var(--active);
  }
</style>
