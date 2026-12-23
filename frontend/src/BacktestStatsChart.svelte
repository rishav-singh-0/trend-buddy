<script lang="ts">
  import { onMount } from 'svelte'

  type Line = { values: (number | null)[]; color: string; dashed?: boolean; fill?: boolean }
  let { id, label, times, lines, format, includeZero = false }: {
    id: string; label: string; times: number[]; lines: Line[]
    format: (value: number) => string; includeZero?: boolean
  } = $props()
  let canvas = $state<HTMLCanvasElement>()
  let unavailable = $state(false)
  const date = new Intl.DateTimeFormat('en-IN', { day: 'numeric', month: 'short', timeZone: 'Asia/Kolkata' })

  function draw() {
    if (!canvas) return
    const { width, height } = canvas.getBoundingClientRect()
    if (width < 100 || height < 60) return
    const context = canvas.getContext('2d')
    if (!context) { unavailable = true; return }

    let min = includeZero ? 0 : Infinity
    let max = includeZero ? 0 : -Infinity
    for (const line of lines) {
      for (const value of line.values) {
        if (value === null) continue
        min = Math.min(min, value)
        max = Math.max(max, value)
      }
    }
    if (!Number.isFinite(min) || !Number.isFinite(max)) return
    const padding = (max - min || Math.max(Math.abs(max) * 0.01, 0.01)) * 0.12
    const low = min - padding
    const high = max + padding
    const ratio = window.devicePixelRatio || 1
    canvas.width = Math.round(width * ratio)
    canvas.height = Math.round(height * ratio)
    context.scale(ratio, ratio)
    context.font = '11px system-ui'
    const theme = getComputedStyle(canvas)
    const color = (token: string) => theme.getPropertyValue(token).trim()
    const left = Math.max(context.measureText(format(low)).width, context.measureText(format(high)).width) + 10
    const right = width - 12
    const top = 12
    const bottom = height - 31
    const spacing = right - left
    const x = (index: number) => times.length === 1 ? left + spacing / 2 : left + index / (times.length - 1) * spacing
    const y = (value: number) => top + (high - value) / (high - low) * (bottom - top)
    context.fillStyle = color('--muted')
    context.strokeStyle = color('--border')
    for (let tick = 0; tick <= 4; tick++) {
      const value = high - (high - low) * tick / 4
      const pos = y(value)
      context.beginPath()
      context.moveTo(left, pos)
      context.lineTo(right, pos)
      context.stroke()
      context.fillText(format(value), 0, pos + 4)
    }
    const ticks = Math.min(times.length, width < 430 ? 3 : 5)
    for (let tick = 0; tick < ticks; tick++) {
      const index = Math.round((times.length - 1) * tick / Math.max(1, ticks - 1))
      context.textAlign = ticks === 1 ? 'center' : tick === ticks - 1 ? 'right' : 'center'
      context.fillText(date.format(times[index] * 1000), x(index), height - 9)
    }
    for (const line of lines) {
      context.strokeStyle = context.fillStyle = color(line.color)
      context.lineWidth = 2
      context.setLineDash(line.dashed ? [5, 4] : [])
      // Missing rolling values break the line instead of implying a zero return.
      let start = 0
      while (start < line.values.length) {
        if (line.values[start] === null) { start++; continue }
        let end = start
        context.beginPath()
        context.moveTo(x(start), y(line.values[start]!))
        while (end + 1 < line.values.length && line.values[end + 1] !== null) {
          end++
          context.lineTo(x(end), y(line.values[end]!))
        }
        context.stroke()
        if (end === start) {
          context.beginPath()
          context.arc(x(start), y(line.values[start]!), 2.5, 0, Math.PI * 2)
          context.fill()
        } else if (line.fill) {
          context.lineTo(x(end), includeZero ? y(0) : bottom)
          context.lineTo(x(start), includeZero ? y(0) : bottom)
          context.closePath()
          context.globalAlpha = 0.1
          context.fill()
          context.globalAlpha = 1
        }
        start = end + 1
      }
    }
  }

  onMount(() => {
    if (!canvas) return
    const resize = new ResizeObserver(draw)
    resize.observe(canvas)
    const theme = new MutationObserver(draw)
    theme.observe(document.documentElement, { attributeFilter: ['data-theme'] })
    window.addEventListener('beforeprint', draw)
    return () => { resize.disconnect(); theme.disconnect(); window.removeEventListener('beforeprint', draw) }
  })
  $effect(draw)
</script>

{#if unavailable}<p role="status">Chart unavailable. The report values are listed below.</p>{/if}
<div role="img" aria-label={label}>
  <canvas class="stats-chart" {id} bind:this={canvas}>{label}</canvas>
</div>
