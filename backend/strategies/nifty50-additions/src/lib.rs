use serde::Deserialize;
use std::collections::BTreeSet;
use trend_buddy_strategy_core::events::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
struct Notice {
    symbol: String,
    // Expand date-only notices to after the dated session before calling.
    published: i64,
    periodic: bool,
    cancelled: bool,
    effective_session: u32,
    implementation_session: Option<u32>,
    turnover: f64,
}

impl Notice {
    fn exit_session(&self) -> u32 {
        self.implementation_session
            .unwrap_or_else(|| self.effective_session.saturating_sub(1))
    }
}

#[derive(Deserialize)]
pub struct Additions {
    now: i64,
    session: u32,
    opens: Vec<Opening>,
    notices: Vec<Notice>,
    positions: Vec<AdditionPosition>,
}

#[derive(Deserialize)]
struct AdditionPosition {
    symbol: String,
    weight: f64,
    scheduled_exit: u32,
}

pub fn evaluate(input: Additions) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: Additions, settings: &Settings) -> Decision {
    if !input
        .opens
        .iter()
        .any(|o| o.timestamp == input.now && o.session == input.session)
    {
        return skip("evaluation must use the scheduled regular open");
    }
    let mut notices = std::collections::BTreeMap::<_, Notice>::new();
    for n in input
        .notices
        .into_iter()
        .filter(|n| n.periodic && n.published < input.now)
    {
        if let Some(prior) = notices.get(&n.symbol) {
            if prior.published == n.published {
                return skip("ambiguous notice version");
            }
            if prior.published > n.published {
                continue;
            }
        }
        notices.insert(n.symbol.clone(), n);
    }
    let mut held = BTreeSet::new();
    let mut exits = Vec::new();
    let mut exposure = 0.0;
    for p in input.positions {
        if !p.weight.is_finite() || p.weight < 0.0 || !held.insert(p.symbol.clone()) {
            return skip("invalid position weights");
        }
        exposure += p.weight;
        let notice = notices.get(&p.symbol);
        if notice.is_some_and(|n| n.cancelled)
            || input.session >= notice.map_or(p.scheduled_exit, Notice::exit_session)
        {
            exits.push(p.symbol);
        }
    }
    let eligible: Vec<_> = notices
        .into_values()
        .filter(|n| {
            !n.cancelled
                && !held.contains(&n.symbol)
                && n.turnover.is_finite()
                && n.turnover >= settings.number(&TURNOVER)
                && n.exit_session().saturating_sub(input.session)
                    >= settings.count(&ADDITIONS_LEAD) as u32
                && first_open(&input.opens, n.published).is_some_and(|o| o.session == input.session)
        })
        .collect();
    let weight = if eligible.is_empty() {
        0.0
    } else {
        ((settings.number(&ADDITIONS_CAP) - exposure).max(0.0) / eligible.len() as f64)
            .min(settings.number(&EVENT_WEIGHT))
    };
    let entries = if weight > 0.0 {
        eligible
            .into_iter()
            .map(|n| {
                let exit_session = n.exit_session();
                Target {
                    symbol: n.symbol,
                    weight,
                    score: 0.0,
                    max_notional: Some(n.turnover * settings.number(&PARTICIPATION)),
                    exit_at: Some(Execution::SessionOpen(exit_session)),
                }
            })
            .collect()
    } else {
        vec![]
    };
    event_orders(exits, entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_future_cancellation_does_not_change_the_entry() {
        let notice = |published, cancelled| Notice {
            symbol: "A".into(),
            published,
            periodic: true,
            cancelled,
            effective_session: 17,
            implementation_session: None,
            turnover: CASH_MIN,
        };
        let orders = evaluate(Additions {
            now: 1000,
            session: 11,
            opens: vec![Opening {
                session: 11,
                timestamp: 1000,
            }],
            notices: vec![notice(999, false), notice(1001, true)],
            positions: vec![],
        });
        assert!(matches!(orders, Decision::EventOrders { entries, .. }
            if entries.len() == 1 && matches!(entries[0].exit_at, Some(Execution::SessionOpen(16)))));
    }
}
