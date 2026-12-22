use serde::Deserialize;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
pub struct Candidate {
    cash: Quote,
    future: Quote,
    expiry_sessions: u32,
    expiry_days: u32,
    lot: u64,
    margin: f64,
    cost_per_share: f64,
    banned: bool,
    announced_action: bool,
}

#[derive(Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Input {
    Scan {
        now_ms: i64,
        equity: f64,
        funding_rate: f64,
        available_capital: f64,
        held: Vec<String>,
        candidates: Vec<Candidate>,
    },
    Manage {
        now_ms: i64,
        cash: Quote,
        future: Quote,
        lot: u64,
        funding_rate: f64,
        expiry_days: u32,
        expiry_sessions: u32,
        held_sessions: u32,
        entry_excess: f64,
        announced_action: bool,
    },
}

fn excess(cash: f64, future: f64, rate: f64, days: u32) -> f64 {
    future - cash - cash * (rate * days as f64 / 365.0).exp_m1()
}

fn scan(
    now: i64,
    equity: f64,
    rate: f64,
    mut capital: f64,
    mut held: Vec<String>,
    candidates: Vec<Candidate>,
) -> Decision {
    if !prices(&[equity, capital]) || !rate.is_finite() || rate < 0.0 {
        return skip("invalid equity, capital or funding rate");
    }
    let mut nearest = std::collections::BTreeMap::<_, Candidate>::new();
    for c in candidates {
        if !(8..=20).contains(&c.expiry_sessions) {
            continue;
        }
        let key = c.cash.symbol.clone();
        if let Some(prior) = nearest.get(&key) {
            if c.expiry_sessions == prior.expiry_sessions {
                return skip("duplicate nearest-contract candidate");
            }
            if c.expiry_sessions > prior.expiry_sessions {
                continue;
            }
        }
        nearest.insert(key, c);
    }
    let mut ranked = Vec::new();
    for c in nearest.into_values() {
        if c.banned
            || c.announced_action
            || !c.cash.valid(now)
            || !c.future.valid(now)
            || c.lot == 0
            || c.cash.ask_size < c.lot
            || c.future.bid_size < c.lot
            || !positive(c.margin)
            || !c.cost_per_share.is_finite()
            || c.cost_per_share < 0.0
        {
            continue;
        }
        let gross = excess(c.cash.ask, c.future.bid, rate, c.expiry_days);
        let margin_carry = c.margin * (rate * c.expiry_days as f64 / 365.0).exp_m1() / c.lot as f64;
        let score = (gross - c.cost_per_share - margin_carry) / c.cash.ask;
        let reserve = (c.cash.ask + c.future.bid * 0.10) * c.lot as f64 + c.margin;
        if score.is_finite() && score > 0.003 && reserve <= equity * 0.25 {
            ranked.push((c, score, gross, reserve));
        }
    }
    ranked.sort_by(|(a, x, _, _), (b, y, _, _)| {
        y.total_cmp(x).then(a.cash.symbol.cmp(&b.cash.symbol))
    });
    let mut trades = Vec::new();
    for (c, score, gross, reserve) in ranked {
        if held.len() >= 2 {
            break;
        }
        if held.contains(&c.cash.symbol) || reserve > capital {
            continue;
        }
        capital -= reserve;
        held.push(c.cash.symbol.clone());
        let mut trade = Trade::new(
            vec![
                Leg {
                    symbol: c.cash.symbol,
                    side: Side::Buy,
                    quantity: c.lot,
                },
                Leg {
                    symbol: c.future.symbol,
                    side: Side::Sell,
                    quantity: c.lot,
                },
            ],
            Execution::Now,
            score,
        );
        trade.entry_excess = Some(gross);
        trades.push(trade);
    }
    if trades.is_empty() {
        hold("no executable positive net basis within capital limits")
    } else {
        Decision::Enter { trades }
    }
}

pub fn evaluate(input: Input) -> Decision {
    match input {
        Input::Scan {
            now_ms,
            equity,
            funding_rate,
            available_capital,
            held,
            candidates,
        } => scan(
            now_ms,
            equity,
            funding_rate,
            available_capital,
            held,
            candidates,
        ),
        Input::Manage {
            now_ms,
            cash,
            future,
            lot,
            funding_rate,
            expiry_days,
            expiry_sessions,
            held_sessions,
            entry_excess,
            announced_action,
        } => {
            if !funding_rate.is_finite()
                || funding_rate < 0.0
                || !entry_excess.is_finite()
                || lot == 0
            {
                return skip("invalid held basis position");
            }
            if !cash.valid(now_ms)
                || !future.valid(now_ms)
                || cash.bid_size < lot
                || future.ask_size < lot
            {
                return skip("paired exit cannot execute at current quotes; keep exposure open");
            }
            let remaining = excess(cash.bid, future.ask, funding_rate, expiry_days);
            let reason = if announced_action {
                "new corporate action"
            } else if held_sessions >= 10 || expiry_sessions <= 3 {
                "holding or expiry limit"
            } else if remaining <= cash.bid * 0.0005 {
                "basis converged"
            } else if remaining >= entry_excess + cash.bid * 0.01 {
                "basis widened"
            } else {
                return hold("no basis exit trigger");
            };
            exit(vec![cash.symbol, future.symbol], Execution::Now, reason)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gross_basis_deducts_fair_carry() {
        let rate = 1.005_f64.ln() * 365.0 / 30.0;
        assert!((excess(1000.0, 1014.0, rate, 30) - 9.0).abs() < 1e-10);
    }
}
