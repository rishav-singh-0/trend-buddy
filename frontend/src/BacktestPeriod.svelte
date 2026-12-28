<script lang="ts">
  import type { Snippet } from 'svelte'
  import SetupPicker from './SetupPicker.svelte'
  import { backtestCalendarDate, backtestPresetRange } from './backtest-period'
  import { marketDate } from './market-data'

  let { from = $bindable(), to = $bindable(), children }: { from: string; to: string; children?: Snippet } = $props()

  let presetClock = $state(new Date())
  const presets = [
    { label: '7 days', days: 7 },
    { label: '30 days', days: 30 },
    { label: '1 year', days: null },
  ]
  const iso = (date: Date) => date.toISOString().slice(0, 10)
  const utc = (value: string) => new Date(value + 'T12:00:00Z')
  const initialMonth = backtestCalendarDate(new Date()).slice(0, 7)
  const months = Array.from({ length: 12 }, (_, index) => ({
    value: String(index + 1).padStart(2, '0'),
    label: new Intl.DateTimeFormat('en-IN', { month: 'long', timeZone: 'UTC' }).format(Date.UTC(2000, index, 1)),
  }))
  const firstYear = $derived(Math.min(1900, Number(from.slice(0, 4)) || 1900, Number(to.slice(0, 4)) || 1900))
  const lastYear = $derived(Math.max(2100, Number(from.slice(0, 4)) || 2100, Number(to.slice(0, 4)) || 2100))
  const years = $derived(Array.from({ length: lastYear - firstYear + 1 }, (_, index) => {
    const value = String(firstYear + index).padStart(4, '0')
    return { value, label: value }
  }))
  let month = $state(initialMonth)
  let custom = $state(false)
  let choosingEnd = $state(false)
  const offset = $derived((utc(month + '-01').getUTCDay() + 6) % 7)
  const days = $derived.by(() => {
    const last = utc(month + '-01')
    last.setUTCMonth(last.getUTCMonth() + 1, 0)
    return Array.from({ length: last.getUTCDate() }, (_, index) => month + '-' + String(index + 1).padStart(2, '0'))
  })

  function moveMonth(direction: number) {
    const date = utc(month + '-01')
    date.setUTCMonth(date.getUTCMonth() + direction)
    month = iso(date).slice(0, 7)
  }

  function selectDay(day: string) {
    if (choosingEnd) {
      to = day < from ? from : day
      if (day < from) from = day
    } else {
      from = day
      to = ''
    }
    choosingEnd = !choosingEnd
  }
</script>

<section class="card setup-period" aria-labelledby="setup-period-label">
  <h2 id="setup-period-label">Test period</h2>
  <div class="setup-presets" role="group" aria-label="Date presets">
    {#each presets as { label, days } (label)}
      {@const range = backtestPresetRange(presetClock, days)}
      <button type="button" aria-pressed={!custom && from === range.from && to === range.to}
        onclick={() => {
          presetClock = new Date()
          const range = backtestPresetRange(presetClock, days)
          from = range.from
          to = range.to
          custom = false
        }}>{label}</button>
    {/each}
    <button type="button" data-custom-toggle aria-expanded={custom} aria-controls="setup-custom-calendar"
      onclick={() => {
        custom = !custom
        if (custom) {
          month = (from || to || initialMonth).slice(0, 7)
          choosingEnd = !!from && !to
        }
      }}>Custom</button>
  </div>
  <p class="setup-range" aria-live="polite">
    {from && to ? marketDate(from) + ' – ' + marketDate(to) : from ? marketDate(from) + ' – Choose an end date' : 'Choose a date range'}
  </p>
  {#if !custom}<small>Presets end yesterday (IST). To include today after market close, choose Custom.</small>{/if}
  <div id="setup-custom-calendar" hidden={!custom}>
    {#if custom}
      <div class="setup-month">
        <button type="button" aria-label="Previous month" disabled={month === firstYear + '-01'} onclick={() => moveMonth(-1)}>‹</button>
        <div data-picker="month">
          <SetupPicker label="Calendar month" options={months} value={month.slice(5)}
            display={months[Number(month.slice(5)) - 1]?.label.slice(0, 3)}
            onchange={value => { month = month.slice(0, 5) + value }} />
        </div>
        <SetupPicker label="Calendar year" options={years} value={month.slice(0, 4)} searchable
          onchange={value => { month = value + month.slice(4) }} />
        <button type="button" aria-label="Next month" disabled={month === lastYear + '-12'} onclick={() => moveMonth(1)}>›</button>
      </div>
      <div class="setup-days">
        {#each ['Mo', 'Tu', 'We', 'Th', 'Fr', 'Sa', 'Su'] as weekday (weekday)}
          <span>{weekday}</span>
        {/each}
        {#each { length: offset } as _, index (index)}
          <span></span>
        {/each}
        {#each days as day (day)}
          <button type="button" aria-label={marketDate(day)} aria-pressed={day === from || day === to}
            data-in-range={day > from && day < to ? '' : undefined} onclick={() => selectDay(day)}>{Number(day.slice(8))}</button>
        {/each}
      </div>
      <p aria-live="polite">Select the {choosingEnd ? 'end' : 'start'} date.</p>
    {/if}
  </div>
  {@render children?.()}
</section>
