const preview = document.querySelector('#positions-preview');
const search = preview.querySelector('#positions-search');
const type = preview.querySelector('#positions-type');
const results = preview.querySelector('#positions-results');
const status = preview.querySelector('.position-status');

const labels = { all: 'All', stock: 'Stocks', etf: 'ETFs', fund: 'Mutual funds' };
const holdings = [
  { name: 'HDFCBANK', kind: 'stock', invested: 145000, current: 150000 },
  { name: 'INFY', kind: 'stock', invested: 130000, current: 125000 },
  { name: 'PERSISTENT', kind: 'stock', invested: 75000, current: 80000 },
  { name: 'GOLDBEES', kind: 'etf', invested: 14750, current: 18800 },
  { name: 'NIFTYBEES', kind: 'etf', invested: 13170, current: 14450 },
  { name: 'Sample broad-market equity fund — Direct plan', code: 'DEMO001', kind: 'fund', invested: 210000, current: 224550 },
  { name: 'Sample global technology ETF fund of funds — Direct plan', code: 'DEMO002', kind: 'fund', invested: 60000, current: 56500 },
];
const rupees = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0 });
const signed = new Intl.NumberFormat('en-IN', { style: 'currency', currency: 'INR', maximumFractionDigits: 0, signDisplay: 'exceptZero' });
const keys = { name: 'Holding', invested: 'Invested', current: 'Current value', pnl: 'P&L' };
let order = 'current';
let ascending = false;

type.innerHTML = Object.entries(labels).map(([key, label]) => `<option value="${key}">${label}</option>`).join('');

function comparison(rows) {
  return `<table class="position-table">
    <thead><tr>${Object.entries(keys).map(([key, label]) => `<th scope="col"${order === key ? ` aria-sort="${ascending ? 'ascending' : 'descending'}"` : ''}><button type="button" data-sort="${key}">${label}${order === key ? ` <span aria-hidden="true">${ascending ? '↑' : '↓'}</span>` : ''}</button></th>`).join('')}</tr></thead>
    <tbody>${rows.map(row => `<tr>
      <th scope="row" class="position-name"><strong>${row.name}</strong><small>${labels[row.kind]}</small></th>
      <td><span class="position-mobile-label" aria-hidden="true">Invested</span>${rupees.format(row.invested)}</td>
      <td><span class="position-mobile-label" aria-hidden="true">Current value</span>${rupees.format(row.current)}</td>
      <td><span class="position-mobile-label" aria-hidden="true">P&L</span><span class="${row.pnl < 0 ? 'position-loss' : 'position-gain'}">${signed.format(row.pnl)}</span></td>
    </tr>`).join('')}</tbody>
  </table>`;
}

function render() {
  const query = search.value.trim().toLowerCase();
  const asset = type.value;
  const rows = holdings
    .filter(row => (asset === 'all' || row.kind === asset) && `${row.name} ${row.code ?? ''}`.toLowerCase().includes(query))
    .map(row => ({ ...row, pnl: row.current - row.invested }))
    .sort((a, b) => (ascending ? 1 : -1) * (order === 'name' ? a.name.localeCompare(b.name) : a[order] - b[order]));

  status.textContent = rows.length ? `${rows.length} of ${holdings.length} holdings · ${rupees.format(rows.reduce((sum, row) => sum + row.current, 0))} current value` : 'No holdings match these filters.';

  results.innerHTML = rows.length ? comparison(rows) : '';
}

search.addEventListener('input', render);
type.addEventListener('change', render);
results.addEventListener('click', event => {
  const button = event.target.closest('button[data-sort]');
  if (!button) return;
  const key = button.dataset.sort;
  ascending = order === key ? !ascending : key === 'name';
  order = key;
  render();
  results.querySelector(`[data-sort="${order}"]`).focus();
});
render();
