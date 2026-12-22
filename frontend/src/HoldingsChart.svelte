<script module lang="ts">
  export type Slice = { name: string; value: number; color: string }
</script>

<script lang="ts">
  let { title, rings, expanded = $bindable(false) }: {
    title: string
    rings: { items: Slice[]; inside: number; outside: number }[]
    expanded?: boolean
  } = $props()
  const percent = new Intl.NumberFormat('en-IN', { style: 'percent', maximumFractionDigits: 2 })
  const point = (radius: number, angle: number) => {
    const radians = (angle - 90) * Math.PI / 180
    return [120 + radius * Math.cos(radians), 120 + radius * Math.sin(radians)]
  }
  const arc = (radius: number, from: number, to: number, sweep: number) =>
    `A ${radius} ${radius} 0 ${Math.abs(to - from) > 180 ? 1 : 0} ${sweep} ${point(radius, to).join(' ')}`
  function path(start: number, end: number, inside: number, outside: number) {
    const outer = `M ${point(outside, start).join(' ')}`
    const inner = `L ${point(inside, end).join(' ')}`
    const mid = (start + end) / 2
    if (end - start >= 359.9999) {
      return `${outer} ${arc(outside, start, mid, 1)} ${arc(outside, mid, end, 1)} ${inner} ${arc(inside, end, mid, 0)} ${arc(inside, mid, start, 0)} Z`
    }
    return `${outer} ${arc(outside, start, end, 1)} ${inner} ${arc(inside, end, start, 0)} Z`
  }
  let segments = $derived(rings.map(({ items, inside, outside }, ring) => {
    const total = items.reduce((sum, item) => sum + item.value, 0)
    let start = 0
    return items.filter(item => item.value > 0).map(item => {
      const end = Math.min(360, start + 360 * item.value / total)
      const offset = point(7, (start + end) / 2).map(value => value - 120).join(' ')
      const itemPath = path(start, end, inside, outside)
      start = end
      return { ...item, key: `${ring}:${item.name}`, percent: percent.format(item.value / total), itemPath, offset }
    })
  }))
  type Segment = (typeof segments)[number][number]
  let pinned = $state<string>()
  let hovered = $state<string>()
  let focused = $state<string>()
  let active = $derived(segments.flat().find(segment => segment.key === (hovered ?? focused ?? pinned)))
  function clear() { pinned = hovered = focused = undefined }
  function select(key: string) {
    const next = pinned === key ? undefined : key
    clear()
    pinned = next
  }
  function hover(event: PointerEvent, key: string) {
    if (event.pointerType !== 'touch') hovered = key
  }
</script>

{#snippet legend(items: Segment[])}
  {#each items as segment (segment.key)}
    <button class="chart-legend-row" type="button" class:highlighted={active?.key === segment.key}
      aria-pressed={pinned === segment.key} onclick={() => select(segment.key)}
      onpointerenter={event => hover(event, segment.key)} onpointerleave={() => { hovered = undefined }}
      onfocus={() => { focused = segment.key }} onblur={() => { focused = undefined }}>
      <span class="swatch" style:--swatch={segment.color}></span><span>{segment.name}</span><strong>{segment.percent}</strong>
    </button>
  {/each}
{/snippet}

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape clears the selection from any legend control.) -->
<div class="chart-interactive" role="group" aria-label={title} onkeydown={event => { if (event.key === 'Escape') clear() }}>
  <div class="chart-body">
    <div class="chart-graphic">
      <svg viewBox="0 0 240 240" aria-hidden="true" focusable="false">
        {#each segments.flat() as segment (segment.key)}
          <path class="chart-segment" class:highlighted={active?.key === segment.key} d={segment.itemPath} fill={segment.color}
            transform={active?.key === segment.key ? `translate(${segment.offset})` : undefined} />
        {/each}
        {#each segments.flat() as segment (segment.key)}
          <!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions (Each slice has an equivalent legend button.) -->
          <path class="chart-target" d={segment.itemPath} fill="transparent" onclick={() => select(segment.key)}
            onpointerenter={event => hover(event, segment.key)} onpointerleave={() => { hovered = undefined }} />
        {/each}
      </svg>
      <div class="chart-center" aria-hidden="true"><span data-chart-value>{active?.percent ?? ''}</span><span data-chart-name>{active?.name ?? title}</span></div>
    </div>
    <div class="chart-legend">{@render legend(segments[0] ?? [])}</div>
  </div>
  {#if segments[1]?.length}
    <details class="constituents" bind:open={expanded}>
      <summary>Individual stocks</summary>
      <div class="chart-legend stock-list">{@render legend(segments[1])}</div>
    </details>
  {/if}
</div>
