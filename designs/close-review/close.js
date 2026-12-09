const main = document.querySelector('main')
const query = new URLSearchParams(location.search)
const from = ['paused','retained','reconciling','stale'].includes(query.get('from')) ? query.get('from') : 'running'
const started = query.get('sample') === 'started'
const retained = from === 'retained'
const name = retained && query.get('origin') !== 'opening' ? 'Slow trend confirmation' : 'INFY opening trend'
const statuses = ['ready','changed','pending','partial','complete']
const requested = query.get('state')
let state = statuses.includes(requested) ? requested : 'ready'
let mode = retained || query.get('mode') === 'square' || state === 'partial' ? 'square' : 'soft'
const filledBeforeCancel = !started && (query.get('fill') === '2' || !retained && state === 'changed')
const money = value => new Intl.NumberFormat('en-IN', {style:'currency', currency:'INR'}).format(value)
const updateText = {
  ready: 'Review the orders and shares affected by this close.',
  changed: '2 shares filled before cancellation. Review the updated position and reservation before confirming.',
  pending: 'Waiting for the buy cancellation to be confirmed. The unfilled quantity still reserves cash.',
  partial: 'The buy cancellation is confirmed. The square-off is still in progress.',
  complete: '',
}
const numberRow = (label, value) => `<div><dt>${label}</dt><dd>${value}</dd></div>`
const group = (heading, content) => `<section class="close-group"><h2>${heading}</h2>${content}</section>`

function render() {
  const activeOrders = !started && !retained && ['ready','changed','pending'].includes(state)
  const ordered = filledBeforeCancel ? 8 : 10
  const shares = started ? 0 : 5 + (filledBeforeCancel ? 2 : 0)
  const sold = mode === 'square' ? state === 'partial' ? Math.min(3, shares) : state === 'complete' ? shares : 0 : 0
  const remaining = shares - sold
  const reservation = activeOrders ? ordered * 120 : 0
  const review = state === 'ready' || state === 'changed'
  const confirmLabel = mode === 'square' ? 'Confirm square-off' : 'Confirm soft close'
  const effects = group('Open orders and cash', `<dl>${numberRow('Buy orders to cancel', activeOrders ? '1 order · ' + ordered + ' INFY shares' : 'None')}
    ${numberRow('Reserved cash', money(reservation))}
    ${numberRow('Cancellation', state === 'pending' ? 'Pending' : review && activeOrders ? 'Required' : ['partial', 'complete'].includes(state) && !started && !retained ? 'Confirmed' : 'No cancellation pending')}</dl>`)
  const holdings = group('Shares and progress', `<dl>${numberRow('Current position', remaining + ' INFY shares')}
    ${numberRow(mode === 'soft' ? state === 'complete' ? 'Shares retained' : 'Shares to retain' : 'Shares still to sell', remaining)}
    ${state === 'partial' || state === 'complete' ? numberRow('Shares sold', sold) : ''}</dl>`)
  const selection = group('Close type', review && !retained ? `<fieldset class="close-modes"><legend class="quiet">Choose what happens to the shares</legend>
    <label><input type="radio" name="mode" value="soft"${mode === 'soft' ? ' checked' : ''}><span><strong>Soft close</strong><small>Cancel open orders and keep the shares.</small></span></label>
    <label><input type="radio" name="mode" value="square"${mode === 'square' ? ' checked' : ''}><span><strong>Square-off</strong><small>Cancel open orders, then sell the shares.</small></span></label>
  </fieldset>` : `<strong>${mode === 'soft' ? 'Soft close' : 'Square-off'}</strong>`)
  const result = state === 'complete' ? mode === 'soft' ? 'Soft close complete. ' + remaining + ' shares retained.' : 'Square-off complete. The run is flat.' : updateText[state]
  const notice = `<p class="close-notice ${state === 'complete' ? 'positive' : state === 'ready' ? 'quiet' : 'warning'}" role="status">${result}</p>`
  const returnState = state === 'complete' ? mode === 'square' || !shares ? 'flat' : 'retained' : from
  const runLink = '../paper-run/a.html?' + new URLSearchParams({
    state: returnState, ...(started ? {from:'started'} : {}),
    origin: name === 'INFY opening trend' ? 'opening' : 'retained',
    ...(filledBeforeCancel ? {fill:'2'} : {}),
  })
  const actions = `<footer class="close-actions">
    ${review || state === 'complete' ? `<a class="text-link" href="${runLink}">${state === 'complete' ? 'Open run' : 'Back to run'}</a>` : ''}
    ${state === 'complete' ? '' : `<button type="button" class="primary" id="advance">${review ? confirmLabel
      : state === 'pending' ? 'Preview cancellation confirmation' : 'Preview final fill'}</button>`}
  </footer>`
  main.innerHTML = `<header class="page-heading"><div><h1>Close paper run</h1><p class="quiet">${name} · Example v1 · INFY</p></div></header>
    <div class="panel"><div class="close-grid">${selection}${effects}${holdings}${notice}</div>${actions}</div>
    <nav class="preview-tools" aria-label="Close preview states">${statuses.filter(key => (!started || !['changed','pending','partial'].includes(key)) && (!retained || !['changed','pending'].includes(key))).map(key => {
      const params = new URLSearchParams({state:key,from,mode,...(started ? {sample:'started'} : {}),...(query.has('origin') ? {origin:query.get('origin')} : {}),...(filledBeforeCancel ? {fill:'2'} : {})})
      return `<a class="text-link" href="?${params}"${key === state ? ' aria-current="true"' : ''}>${({ready:'Ready',changed:'Changed quantities',pending:'Pending cancellation',partial:'Partial square-off',complete:'Complete'})[key]}</a>`
    }).join('')}</nav>`
  main.querySelector('.close-modes')?.addEventListener('change', event => {
    mode = event.target.value
    render()
    main.querySelector('input:checked')?.focus()
  })
  main.querySelector('#advance')?.addEventListener('click', () => {
    if (review && activeOrders) state = 'pending'
    else if (state === 'partial' || mode === 'soft' || shares <= 3) state = 'complete'
    else state = 'partial'
    render()
    const nextAction = main.querySelector('#advance') ?? main.querySelector('.close-actions a')
    nextAction?.focus()
  })
}
render()
