// Prototype fixture: deterministic daily candles and simulated fills, not historical quotes.
const dateFormat = new Intl.DateTimeFormat('en-GB', {
  day: 'numeric', month: 'short', timeZone: 'UTC',
});

const dates = Array.from({ length: 30 }, (_, index) => new Date(Date.UTC(2026, 10, index + 1)))
  .filter(date => date.getUTCDay() % 6 !== 0);

export const sessionTimes = dates.map(date => date.toISOString().slice(0, 10));
export const sessions = dates.map(date => dateFormat.format(date));

const universe = [
  ['RELIANCE', 1430, [[2, 6], [10, 16]]],
  ['HDFCBANK', 985, [[4, 8], [10, 14], [17, 19]]],
  ['INFY', 1515, [[1, 5], [7, 10], [13, 18]]],
  ['SBIN', 875, [[3, 7], [12, 15]]],
  ['TCS', 3100, []],
];
const round = value => Math.round(value * 100) / 100;

export const instruments = universe.map(([symbol, base, trades], index) => {
  const candles = sessions.map((_, day) => {
    const center = base * (1 + .0025 * day + .013 * Math.sin(day * .73 + index * 2));
    const open = round(center * (1 + .005 * Math.cos(day * 2.3 + index)));
    const close = round(center * (1 + .005 * Math.sin(day * 1.89 + index)));
    return { open, close, high: round(Math.max(open, close) * 1.004), low: round(Math.min(open, close) * .996) };
  });
  const quantity = Math.floor(40000 / base);
  const fills = trades.flatMap(([entry, exit]) => {
    const entryPrice = candles[entry].close;
    const exitPrice = candles[exit].close;
    return [
      { day: entry, side: 'Buy', price: entryPrice, quantity },
      { day: exit, side: 'Sell', price: exitPrice, quantity, pnl: round((exitPrice - entryPrice) * quantity) },
    ];
  });
  return { symbol, candles, fills };
});

const closed = instruments.flatMap(instrument => instrument.fills.filter(fill => fill.side === 'Sell'));
const pnl = round(closed.reduce((total, fill) => total + fill.pnl, 0));
export const multiRun = {
  id: 109, name: 'EMA basket crossover', version: 'v2', symbol: '5 NSE symbols', interval: '1 day',
  range: '2 Nov – 30 Nov 2026', saved: '20 Dec, 23:18', state: 'completed',
  pnl, return: `${pnl > 0 ? '+' : ''}${(pnl / 2500).toFixed(2)}%`, trades: closed.length,
};
