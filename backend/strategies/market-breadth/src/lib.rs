use serde::Deserialize;
use std::collections::BTreeSet;
use trend_buddy_strategy_core::etf::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
pub struct Constituent {
    symbol: String,
    adjusted_closes: Vec<f64>,
}

#[derive(Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum Breadth {
    Close {
        week_end: bool,
        prior_invested: bool,
        held: bool,
        members: Vec<Constituent>,
    },
    Open {
        invested: bool,
        held: bool,
        buy_due: bool,
        opening: EtfOpen,
    },
}

pub fn evaluate(input: Breadth) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: Breadth, settings: &Settings) -> Decision {
    match input {
        Breadth::Close {
            week_end,
            prior_invested,
            held,
            members,
        } => {
            if !week_end {
                return hold("not the final regular session of the exchange week");
            }
            let mut seen = BTreeSet::new();
            if members.is_empty() || !members.iter().all(|m| seen.insert(&m.symbol)) {
                return skip("missing or duplicate membership");
            }
            let mut eligible = 0;
            let mut above = 0;
            for m in &members {
                let closes = &m.adjusted_closes;
                if closes.len() == settings.count(&BREADTH_LOOKBACK) && prices(closes) {
                    eligible += 1;
                    above += usize::from(closes[closes.len() - 1] > mean(closes));
                }
            }
            if eligible as f64 / (members.len() as f64) < settings.number(&COVERAGE) {
                return skip("breadth coverage below minimum; retain prior state");
            }
            let breadth = above as f64 / eligible as f64;
            let invested = if breadth >= settings.number(&BREADTH_ENTER) {
                true
            } else if breadth <= settings.number(&BREADTH_EXIT) {
                false
            } else {
                prior_invested
            };
            let order = (invested != held).then(|| {
                Box::new(Decision::Rebalance {
                    targets: if invested {
                        vec![Target {
                            symbol: ETF.into(),
                            weight: 1.0,
                            score: breadth,
                            max_notional: None,
                            exit_at: None,
                        }]
                    } else {
                        vec![]
                    },
                    when: Execution::NextOpen,
                })
            });
            Decision::Breadth {
                eligible,
                breadth,
                invested,
                order,
            }
        }
        Breadth::Open {
            invested,
            held,
            buy_due,
            opening,
        } => match (invested, held) {
            (true, false) if buy_due => buy(&opening, 1.0, None, settings.number(&PARTICIPATION)),
            (false, true) if opening.tradable => {
                exit(vec![ETF.into()], Execution::Now, "breadth target is cash")
            }
            _ => hold("no ETF order executable at this opening"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn breadth_keeps_invested_state_in_band_and_requires_coverage() {
        let frame = |missing| {
            let members = (0..10)
                .map(|i| {
                    let mut closes = vec![100.0; 200];
                    *closes.last_mut().unwrap() = if i < 5 { 101.0 } else { 99.0 };
                    if i < missing {
                        closes.clear();
                    }
                    Constituent {
                        symbol: i.to_string(),
                        adjusted_closes: closes,
                    }
                })
                .collect();
            Breadth::Close {
                week_end: true,
                prior_invested: true,
                held: true,
                members,
            }
        };
        assert!(matches!(
            evaluate(frame(0)),
            Decision::Breadth {
                breadth: 0.5,
                invested: true,
                order: None,
                ..
            }
        ));
        assert!(matches!(evaluate(frame(2)), Decision::Skip { .. }));
    }
}
