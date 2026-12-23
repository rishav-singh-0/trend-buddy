use serde::Deserialize;
use trend_buddy_strategy_core::portfolios::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
struct PriceHistory {
    #[serde(flatten)]
    member: Member,
    total_return_closes: Vec<f64>,
}

#[derive(Deserialize)]
pub struct Momentum {
    month_end: bool,
    members: Vec<PriceHistory>,
}

pub fn evaluate(input: Momentum) -> Decision {
    evaluate_configured(input, &Settings::default())
}

const TRADING_SESSIONS_PER_YEAR: f64 = 252.0;

pub fn evaluate_configured(input: Momentum, settings: &Settings) -> Decision {
    if !input.month_end {
        return hold("not a month-end close");
    }
    if !unique(input.members.iter().map(|m| &m.member)) {
        return skip("duplicate universe member");
    }
    let lookback = settings.count(&MOMENTUM_LOOKBACK);
    let end = lookback - settings.count(&MOMENTUM_SKIP);
    let mut scored = Vec::new();
    for row in &input.members {
        let closes = &row.total_return_closes;
        if !row.member.eligible(settings.number(&TURNOVER))
            || closes.len() != lookback + 1
            || !prices(closes)
        {
            continue;
        }
        let returns: Vec<_> = closes[..=end]
            .windows(2)
            .map(|w| w[1].ln() - w[0].ln())
            .collect();
        let volatility = sd(&returns) * TRADING_SESSIONS_PER_YEAR.sqrt();
        let score = (closes[end] / closes[0] - 1.0) / volatility;
        if positive(volatility) && positive(score) {
            scored.push((&row.member, score));
        }
    }
    select(
        scored,
        settings.count(&MOMENTUM_LIMIT),
        settings.count(&MOMENTUM_SECTOR),
        settings.number(&PARTICIPATION),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn momentum_ignores_returns_in_the_last_21_sessions() {
        let mut closes: Vec<_> = (0..253)
            .map(|i| 100.0 + i as f64 + (i % 2) as f64)
            .collect();
        closes[232..].fill(1.0);
        let result = evaluate(Momentum {
            month_end: true,
            members: vec![PriceHistory {
                member: Member {
                    symbol: "A".into(),
                    sector: "A".into(),
                    turnover: CASH_MIN,
                },
                total_return_closes: closes,
            }],
        });
        assert!(
            matches!(result, Decision::Rebalance { targets, .. } if targets.len() == 1 && targets[0].weight == 0.05)
        );
    }
}
