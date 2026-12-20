// Sample data for the approved Backtests ledger.
import { runs } from './backtest-samples.js';


const labels = { all: 'All runs', running: 'Running', completed: 'Completed', ready: 'Ready' };
const money = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0, signDisplay: 'exceptZero' });
const params = new URLSearchParams(location.search);
const isDraft = ['strategy', 'build', 'symbols'].every(key => params.has(key));
const prototype = document.querySelector('#backtest-prototype');
const layout = document.querySelector('#run-layout');
const dialog = document.querySelector('#run-dialog');
let status = 'all';
let query = '';

const count = state => runs.filter(run => state === 'all' || run.state === state).length;
const statusPill = run => `<span class="pill dot ${{ running: 'blue', completed: 'green', ready: 'amber' }[run.state]}">${labels[run.state]}</span>`;
const profit = run => run.pnl === undefined ? '—' :
  `<strong class="${run.pnl < 0 ? 'bt-loss' : 'positive'}">${money.format(run.pnl)}</strong>`;
const progress = run => `<div class="bt-progress"><div><span>${run.step}</span><strong>${run.progress}%</strong></div><progress value="${run.progress}" max="100" aria-label="Backtest #${run.id} progress"></progress></div>`;
function reportHref(run) {
  const query = new URLSearchParams({ run: run.id });
  if (params.has('theme')) query.set('theme', params.get('theme'));
  return `./backtest-stats.html?${query}`;
}
const openRun = run => run.state === 'completed'
  ? `<a class="text-action bt-open" href="${reportHref(run)}" aria-label="View stats for run #${run.id}">View stats <span aria-hidden="true">→</span></a>`
  : `<button class="text-action bt-open" type="button" data-run="${run.id}" aria-label="View run #${run.id}">Details <span aria-hidden="true">↗</span></button>`;
const search = '<label class="bt-search"><span class="bt-sr">Search backtests</span><span aria-hidden="true">⌕</span><input type="search" id="run-search" placeholder="Search strategy, symbol, or run ID"></label>';
function ledger() {
  return `<div class="bt-metrics" aria-label="Run counts">${['all', 'running', 'completed', 'ready'].map(state =>
    `<button class="bt-metric" type="button" data-status="${state}"><span>${labels[state]}</span><strong>${count(state)}</strong></button>`).join('')}</div>
    <section class="bt-panel" aria-labelledby="ledger-title">
      <div class="bt-toolbar"><h2 id="ledger-title">Run history</h2>${search}</div>
      <div id="run-results"></div>
    </section>`;
}

function ledgerRows(items) {
  return `<div class="bt-table-scroll" role="region" aria-label="Backtest run table" tabindex="0">
    <table class="bt-table"><thead><tr><th scope="col">Strategy</th><th scope="col">Market data</th><th scope="col">Status</th><th scope="col">Net P&amp;L</th><th scope="col">Run details</th></tr></thead>
    <tbody>${items.map(run => `<tr>
      <th scope="row">${run.name}<small>#${run.id} · ${run.version} · ${run.saved}</small></th>
      <td>${run.symbol} · ${run.interval}<small>${run.range}</small></td>
      <td>${statusPill(run)}${run.progress ? `<small>${run.progress}% complete</small>` : ''}</td>
      <td class="amount">${profit(run)}</td><td>${openRun(run)}</td>
    </tr>`).join('')}</tbody></table></div>`;
}

function runSummary(run, titleId) {
  return `<header class="bt-summary-head"><div><small>Backtest #${run.id} · ${run.version}</small>
    <h2 id="${titleId}">${run.name}</h2></div>${statusPill(run)}</header>
    ${run.progress ? progress(run) : `<p class="bt-ready-note">${run.step}.</p>`}
    <dl class="allocation bt-run-facts">
      <div><dt>Instrument</dt><dd>${run.symbol}</dd></div>
      <div><dt>Candle interval</dt><dd>${run.interval}</dd></div>
      <div><dt>Market range</dt><dd>${run.range}</dd></div>
      <div><dt>Session saved</dt><dd>${run.saved} IST</dd></div>
    </dl>`;
}

function renderResults() {
  const needle = query.trim().toLowerCase();
  const items = runs.filter(run =>
    (status === 'all' || run.state === status) &&
    `${run.name} ${run.symbol} #${run.id}`.toLowerCase().includes(needle)
  );
  layout.querySelectorAll('[data-status]').forEach(button => {
    button.setAttribute('aria-pressed', button.dataset.status === status);
  });
  layout.querySelector('#run-results').innerHTML = items.length
    ? ledgerRows(items)
    : '<p class="bt-empty" role="status">No matching backtests.</p>';
}

if (!isDraft) {
  prototype.hidden = false;
  layout.innerHTML = ledger();
  const strategies = new URL(document.querySelector('#new-backtest').href);
  if (params.has('theme')) strategies.searchParams.set('theme', params.get('theme'));
  document.querySelector('#new-backtest').href = strategies.href;
  renderResults();

  layout.addEventListener('input', event => {
    query = event.target.value;
    renderResults();
  });
  prototype.addEventListener('click', event => {
    const button = event.target.closest('button');
    if (button?.dataset.status) {
      status = button.dataset.status;
      renderResults();
    }
    if (button?.dataset.run) {
      const run = runs.find(run => run.id === Number(button.dataset.run));
      dialog.querySelector('#run-dialog-content').innerHTML = runSummary(run, 'run-dialog-title');
      dialog.showModal();
    }
  });
}
