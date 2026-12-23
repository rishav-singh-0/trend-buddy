use serde::Deserialize;
use std::collections::BTreeSet;
use trend_buddy_strategy_core::events::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
struct Filing {
    symbol: String,
    // Earlier verifiable first consolidated announcement, not a correction.
    published: i64,
    reported_eps: f64,
    // Consecutive comparable EPS observations immediately before publication.
    prior_eps: Vec<f64>,
    turnover: f64,
}

#[derive(Deserialize)]
pub struct Earnings {
    now: i64,
    session: u32,
    opens: Vec<Opening>,
    filings: Vec<Filing>,
    positions: Vec<EarningsPosition>,
}

#[derive(Deserialize)]
struct EarningsPosition {
    symbol: String,
    entered: u32,
    next_result_published: Option<i64>,
}

const QUARTERS_PER_YEAR: usize = 4;

fn surprise(reported: f64, prior: &[f64], history: usize) -> Option<f64> {
    if prior.len() != history || !positive(reported) || !prior.iter().all(|eps| eps.is_finite()) {
        return None;
    }
    let errors: Vec<_> = prior[QUARTERS_PER_YEAR..]
        .iter()
        .zip(prior)
        .map(|(recent, old)| recent - old)
        .collect();
    let sigma = sd(&errors);
    let score = (reported - prior[history - QUARTERS_PER_YEAR]) / sigma;
    (positive(sigma) && score.is_finite()).then_some(score)
}

pub fn evaluate(input: Earnings) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: Earnings, settings: &Settings) -> Decision {
    if !input
        .opens
        .iter()
        .any(|o| o.timestamp == input.now && o.session == input.session)
    {
        return skip("evaluation must use the scheduled regular open");
    }
    let delay = settings.count(&EARNINGS_DELAY) as i64;
    let hold_sessions = settings.count(&EARNINGS_HOLD) as u32;
    let mut exits = Vec::new();
    for p in &input.positions {
        let new_result = p
            .next_result_published
            .and_then(|time| time.checked_add(delay))
            .and_then(|time| first_open(&input.opens, time))
            .is_some_and(|o| o.session <= input.session);
        if new_result || input.session >= p.entered.saturating_add(hold_sessions) {
            exits.push(p.symbol.clone());
        }
    }
    let mut scored: Vec<_> = input
        .filings
        .into_iter()
        .filter_map(|f| {
            let scheduled = first_open(&input.opens, f.published.checked_add(delay)?)?;
            if scheduled.session != input.session
                || !f.turnover.is_finite()
                || f.turnover < settings.number(&TURNOVER)
            {
                return None;
            }
            let score = surprise(f.reported_eps, &f.prior_eps, settings.count(&EPS_HISTORY))?;
            (score >= settings.number(&SURPRISE)).then_some((f.symbol, score, f.turnover))
        })
        .collect();
    scored.sort_by(|(a, x, _), (b, y, _)| y.total_cmp(x).then(a.cmp(b)));
    let mut held: BTreeSet<_> = input.positions.iter().map(|p| p.symbol.clone()).collect();
    let slots = settings.count(&EARNINGS_LIMIT).saturating_sub(held.len());
    let entries = scored
        .into_iter()
        .filter(|(symbol, _, _)| held.insert(symbol.clone()))
        .take(slots)
        .map(|(symbol, score, turnover)| Target {
            symbol,
            weight: settings.number(&EVENT_WEIGHT),
            score,
            max_notional: Some(turnover * settings.number(&PARTICIPATION)),
            exit_at: Some(Execution::SessionOpen(
                input.session.saturating_add(hold_sessions),
            )),
        })
        .collect();
    event_orders(exits, entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filing_buffer_is_strict_and_skips_closed_dates() {
        let opens = [
            Opening {
                session: 10,
                timestamp: 1000,
            },
            Opening {
                session: 11,
                timestamp: 100_000,
            },
        ];
        assert_eq!(first_open(&opens, 100 + 900).unwrap().session, 11);
    }

    #[test]
    fn surprise_uses_seasonal_eps_and_prior_errors() {
        let prior = [
            0.0, 0.0, 0.0, 0.0, 1.0, -1.0, 1.0, -1.0, 2.0, -2.0, 2.0, -2.0,
        ];
        let expected = 2.0 / (8_f64 / 7.0).sqrt();
        assert!(
            (surprise(4.0, &prior, EPS_HISTORY.default as usize).unwrap() - expected).abs() < 1e-12
        );
    }
}
