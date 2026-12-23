use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
pub struct Member {
    pub symbol: String,
    pub sector: String,
    pub turnover: f64,
}

impl Member {
    pub fn eligible(&self, min_turnover: f64) -> bool {
        !self.symbol.is_empty()
            && !self.sector.is_empty()
            && self.turnover.is_finite()
            && self.turnover >= min_turnover
    }
}

pub fn select(
    mut scored: Vec<(&Member, f64)>,
    limit: usize,
    sector_limit: usize,
    turnover_cap: f64,
) -> Decision {
    scored.sort_by(|(a, x), (b, y)| y.total_cmp(x).then(a.symbol.cmp(&b.symbol)));
    let mut sectors = BTreeMap::new();
    let targets = scored
        .into_iter()
        .filter_map(|(member, score)| {
            let count = sectors.entry(&member.sector).or_insert(0);
            if *count >= sector_limit {
                return None;
            }
            *count += 1;
            Some(Target {
                symbol: member.symbol.clone(),
                weight: 1.0 / limit as f64,
                score,
                max_notional: Some(member.turnover * turnover_cap),
                exit_at: None,
            })
        })
        .take(limit)
        .collect();
    Decision::Rebalance {
        targets,
        when: Execution::NextOpen,
    }
}

pub fn unique<'a>(members: impl Iterator<Item = &'a Member>) -> bool {
    let mut seen = BTreeSet::new();
    members
        .into_iter()
        .all(|member| seen.insert(&member.symbol))
}
