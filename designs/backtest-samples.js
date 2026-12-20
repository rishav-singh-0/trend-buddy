import { multiRun } from './backtest-multi-sample.js';

export const runs = [
  multiRun,
  { id: 108, name: 'EMA crossover', version: 'v2', symbol: 'NIFTY 50 basket', interval: '5 min', range: '1 Oct – 18 Dec 2026', saved: '20 Dec, 23:12', state: 'running', progress: 68, step: 'Processing session 37 of 54' },
  { id: 107, name: 'Opening range breakout', version: 'v1', symbol: 'RELIANCE', interval: '15 min', range: '1 Nov – 18 Dec 2026', saved: '20 Dec, 23:10', state: 'running', progress: 24, step: 'Processing session 8 of 33' },
  { id: 106, name: 'VWAP mean reversion', version: 'v3', symbol: 'HDFCBANK', interval: '5 min', range: '1 Oct – 30 Nov 2026', saved: '20 Dec, 22:44', state: 'completed', pnl: 18460, return: '+7.38%', trades: 84 },
  { id: 105, name: 'EMA crossover', version: 'v2', symbol: 'INFY', interval: '5 min', range: '1 Oct – 30 Nov 2026', saved: '20 Dec, 22:12', state: 'completed', pnl: 9420, return: '+3.77%', trades: 62 },
  { id: 104, name: 'Opening range breakout', version: 'v1', symbol: 'TCS', interval: '15 min', range: '1 Oct – 30 Nov 2026', saved: '19 Dec, 18:04', state: 'completed', pnl: -3150, return: '−1.26%', trades: 37 },
  { id: 103, name: 'Donchian breakout', version: 'v1', symbol: 'NIFTY 50 basket', interval: '1 hour', range: '1 Jun – 30 Nov 2026', saved: '19 Dec, 17:31', state: 'ready', step: 'Configuration saved; backtest not started' },
  { id: 102, name: 'Donchian breakout', version: 'v1', symbol: 'SBIN', interval: '1 hour', range: '1 Jun – 30 Nov 2026', saved: '18 Dec, 20:42', state: 'completed', pnl: 12680, return: '+5.07%', trades: 41 },
  { id: 101, name: 'VWAP mean reversion', version: 'v2', symbol: 'AXISBANK', interval: '5 min', range: '1 Oct – 30 Nov 2026', saved: '18 Dec, 19:16', state: 'completed', pnl: -5840, return: '−2.34%', trades: 75 },
];
