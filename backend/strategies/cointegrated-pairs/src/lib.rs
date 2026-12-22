use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
pub struct FormationName {
    symbol: String,
    industry: String,
    turnover: f64,
    // Aligned to the same 252 consecutive sessions across the formation universe.
    closes: Vec<f64>,
}

#[derive(Deserialize)]
pub struct Contract {
    quote: Quote,
    underlying: String,
    expiry: u32,
    lot: u64,
    margin_per_lot: f64,
    banned: bool,
}

#[derive(Deserialize)]
pub struct OpenPair {
    side_a: Side,
    contracts: [String; 2],
}

#[derive(Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Input {
    Form {
        names: Vec<FormationName>,
    },
    Close {
        model: PairModel,
        prior: [f64; 2],
        current: [f64; 2],
        position: Option<OpenPair>,
    },
    Open {
        model: PairModel,
        side_a: Side,
        session: u32,
        now_ms: i64,
        contracts: Vec<Contract>,
        equity: f64,
        posted_margin: f64,
        open_underlyings: Vec<String>,
    },
    TimedExit {
        symbols: Vec<String>,
        session: u32,
        entered: u32,
        expiry: u32,
    },
}

fn cross(x: &[f64], y: &[f64]) -> f64 {
    let (mx, my) = (mean(x), mean(y));
    x.iter().zip(y).map(|(x, y)| (x - mx) * (y - my)).sum()
}

fn engle_granger_p(residuals: &[f64]) -> Option<f64> {
    // Δe[t] = gamma * e[t-1] + phi * Δe[t-1], without a second intercept.
    let differences: Vec<_> = residuals.windows(2).map(|w| w[1] - w[0]).collect();
    let y = &differences[1..];
    let x = &residuals[1..residuals.len() - 1];
    let lag = &differences[..differences.len() - 1];
    let dot = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let lag_ss = dot(lag, lag);
    if !positive(lag_ss) {
        return None;
    }
    let project = |values: &[f64]| {
        let coefficient = dot(values, lag) / lag_ss;
        values
            .iter()
            .zip(lag)
            .map(|(v, l)| v - coefficient * l)
            .collect::<Vec<_>>()
    };
    let x = project(x);
    let y = project(y);
    let x_ss = dot(&x, &x);
    if !positive(x_ss) {
        return None;
    }
    let gamma = dot(&x, &y) / x_ss;
    let rss = x
        .iter()
        .zip(&y)
        .map(|(x, y)| (y - gamma * x).powi(2))
        .sum::<f64>();
    let se = (rss / (y.len() - 2) as f64 / x_ss).sqrt();
    positive(se).then(|| mackinnon_p(gamma / se))
}

fn mackinnon_p(tau: f64) -> f64 {
    // MacKinnon (1994) response surface, intercept and two I(1) series.
    // Coefficients: statsmodels/tsa/adfvalues.py, tau_c row N=2.
    if tau < -18.86 {
        return 0.0;
    }
    if tau > 0.92 {
        return 1.0;
    }
    let z = if tau <= -2.62 {
        2.92 + tau * (1.5012 + tau * 0.039796)
    } else {
        2.1945 + tau * (0.64695 + tau * (-0.29198 - tau * 0.042377))
    };
    libm::erfc(-z / std::f64::consts::SQRT_2) * 0.5
}

fn fit(a: &FormationName, b: &FormationName) -> Option<PairModel> {
    let x: Vec<_> = b.closes.iter().map(|v| v.ln()).collect();
    let y: Vec<_> = a.closes.iter().map(|v| v.ln()).collect();
    let returns = |v: &[f64]| v.windows(2).map(|w| w[1] - w[0]).collect::<Vec<_>>();
    let (rx, ry) = (returns(&x), returns(&y));
    let correlation = cross(&rx, &ry) / (cross(&rx, &rx) * cross(&ry, &ry)).sqrt();
    let beta = cross(&x, &y) / cross(&x, &x);
    if !correlation.is_finite() || correlation < 0.70 || !(0.5..=2.0).contains(&beta) {
        return None;
    }
    let intercept = mean(&y) - beta * mean(&x);
    let residuals: Vec<_> = x
        .iter()
        .zip(&y)
        .map(|(x, y)| y - intercept - beta * x)
        .collect();
    let deviation = sd(&residuals);
    if !positive(deviation) {
        return None;
    }
    Some(PairModel {
        a: a.symbol.clone(),
        b: b.symbol.clone(),
        intercept,
        beta,
        center: mean(&residuals),
        deviation,
        p_value: engle_granger_p(&residuals).unwrap_or(1.0),
    })
}

fn form(mut names: Vec<FormationName>) -> Decision {
    names.retain(|n| n.turnover.is_finite() && n.turnover >= CASH_MIN);
    names.sort_by(|a, b| {
        b.turnover
            .total_cmp(&a.turnover)
            .then(a.symbol.cmp(&b.symbol))
    });
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    let mut seen = BTreeSet::new();
    for n in &names {
        if !seen.insert(&n.symbol) {
            return skip("duplicate formation symbol");
        }
        let group = groups.entry(&n.industry).or_default();
        if group.len() < 5 {
            group.push(n);
        }
    }
    let mut screened = Vec::new();
    for group in groups.values_mut() {
        group.sort_by_key(|n| &n.symbol);
        for (i, a) in group.iter().enumerate() {
            for b in &group[i + 1..] {
                if a.closes.len() != 252
                    || b.closes.len() != 252
                    || !prices(&a.closes)
                    || !prices(&b.closes)
                {
                    continue;
                }
                if let Some(model) = fit(a, b) {
                    screened.push(model);
                }
            }
        }
    }
    screened.sort_by(|a, b| {
        a.p_value
            .total_cmp(&b.p_value)
            .then(a.a.cmp(&b.a))
            .then(a.b.cmp(&b.b))
    });
    let count = screened
        .iter()
        .enumerate()
        .rposition(|(i, p)| p.p_value <= 0.05 * (i + 1) as f64 / screened.len() as f64)
        .map_or(0, |i| i + 1);
    let mut used = BTreeSet::new();
    let pairs = screened
        .into_iter()
        .take(count)
        .filter(|p| {
            if used.contains(&p.a) || used.contains(&p.b) {
                return false;
            }
            used.insert(p.a.clone());
            used.insert(p.b.clone());
            true
        })
        .take(3)
        .collect();
    Decision::Formation { pairs }
}

fn open(
    model: PairModel,
    side_a: Side,
    session: u32,
    now: i64,
    contracts: Vec<Contract>,
    equity: f64,
    posted: f64,
    existing: Vec<String>,
) -> Decision {
    if !positive(equity)
        || !posted.is_finite()
        || posted < 0.0
        || !(0.5..=2.0).contains(&model.beta)
        || model.a >= model.b
    {
        return skip("invalid pair or portfolio inputs");
    }
    if existing.len() >= 6 || existing.contains(&model.a) || existing.contains(&model.b) {
        return hold("pair limit or overlapping exposure");
    }
    let mut a_contracts: Vec<_> = contracts
        .iter()
        .filter(|c| c.underlying == model.a && c.expiry.saturating_sub(session) >= 13)
        .collect();
    a_contracts.sort_by_key(|c| c.expiry);
    let pair = a_contracts.into_iter().find_map(|a| {
        contracts
            .iter()
            .find(|b| b.underlying == model.b && b.expiry == a.expiry)
            .map(|b| (a, b))
    });
    let Some((a, b)) = pair else {
        return hold("no eligible shared expiry");
    };
    let side_b = match side_a {
        Side::Buy => Side::Sell,
        Side::Sell => Side::Buy,
    };
    let size = |c: &Contract, side, notional: f64| {
        let (price, depth) = match side {
            Side::Buy => (c.quote.ask, c.quote.ask_size),
            Side::Sell => (c.quote.bid, c.quote.bid_size),
        };
        let lots = units(notional / (price * c.lot as f64));
        (lots, lots.saturating_mul(c.lot), price, depth)
    };
    let a_target = 0.20 * equity / (1.0 + model.beta);
    let (al, aq, ap, ad) = size(a, side_a, a_target);
    let (bl, bq, bp, bd) = size(b, side_b, a_target * model.beta);
    if [a, b]
        .iter()
        .any(|c| c.banned || c.lot == 0 || !positive(c.margin_per_lot) || !c.quote.valid(now))
        || aq == 0
        || bq == 0
        || aq > ad
        || bq > bd
        || ((bq as f64 * bp) / (aq as f64 * ap) / model.beta - 1.0).abs() > 0.15
        || posted + al as f64 * a.margin_per_lot + bl as f64 * b.margin_per_lot > equity * 0.50
    {
        return hold("pair fails depth, lot ratio, quote or margin constraints");
    }
    let mut trade = Trade::new(
        vec![
            Leg {
                symbol: a.quote.symbol.clone(),
                side: side_a,
                quantity: aq,
            },
            Leg {
                symbol: b.quote.symbol.clone(),
                side: side_b,
                quantity: bq,
            },
        ],
        Execution::Now,
        model.beta,
    );
    trade.exit_at = Some(Execution::Session0920(
        session.saturating_add(9).min(a.expiry.saturating_sub(3)),
    ));
    enter(trade)
}

pub fn evaluate(input: Input) -> Decision {
    match input {
        Input::Form { names } => form(names),
        Input::Close {
            model,
            prior,
            current,
            position,
        } => {
            if !prices(&prior)
                || !prices(&current)
                || !positive(model.deviation)
                || !(0.5..=2.0).contains(&model.beta)
                || !model.intercept.is_finite()
                || !model.center.is_finite()
            {
                return skip("invalid model or adjusted closes");
            }
            let z = |p: [f64; 2]| {
                (p[0].ln() - model.intercept - model.beta * p[1].ln() - model.center)
                    / model.deviation
            };
            let (prior, current) = (z(prior), z(current));
            if let Some(position) = position {
                let reverted = match position.side_a {
                    Side::Buy => current >= 0.0,
                    Side::Sell => current <= 0.0,
                };
                if reverted || current.abs() >= 3.5 {
                    return exit(
                        position.contracts.into(),
                        Execution::Next0920,
                        if reverted {
                            "spread reverted"
                        } else {
                            "spread stop"
                        },
                    );
                }
            } else if prior.abs() < 2.0 && (2.0..3.5).contains(&current.abs()) {
                return Decision::PairSignal {
                    score: current,
                    side_a: if current > 0.0 { Side::Sell } else { Side::Buy },
                };
            }
            hold("no spread trigger")
        }
        Input::Open {
            model,
            side_a,
            session,
            now_ms,
            contracts,
            equity,
            posted_margin,
            open_underlyings,
        } => open(
            model,
            side_a,
            session,
            now_ms,
            contracts,
            equity,
            posted_margin,
            open_underlyings,
        ),
        Input::TimedExit {
            symbols,
            session,
            entered,
            expiry,
        } => {
            if session >= entered.saturating_add(9).min(expiry.saturating_sub(3)) {
                exit(symbols, Execution::Now, "holding or expiry limit")
            } else {
                hold("pair not due")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spread_cross_from_inside_emits_the_correct_orientation() {
        let model = PairModel {
            a: "A".into(),
            b: "B".into(),
            intercept: 0.0,
            beta: 1.2,
            center: 0.0,
            deviation: 0.1,
            p_value: 0.01,
        };
        let close = |z: f64| [(z * 0.1 + model.beta * 100_f64.ln()).exp(), 100.0];
        let (prior, current) = (close(1.8), close(2.3));
        assert!(
            matches!(evaluate(Input::Close { model, prior, current, position: None }),
            Decision::PairSignal { score, side_a: Side::Sell } if (score - 2.3).abs() < 1e-12)
        );
    }

    #[test]
    fn mac_kinnon_uses_cointegration_not_single_series_adf_distribution() {
        assert!((mackinnon_p(-3.0) - 0.1102054949706574).abs() < 1e-10);
    }
}
