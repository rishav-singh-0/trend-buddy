use serde::Deserialize;
use std::collections::BTreeMap;
use trend_buddy_strategy_core::portfolios::*;
use trend_buddy_strategy_core::settings::*;
use trend_buddy_strategy_core::*;

#[derive(Deserialize)]
struct Financials {
    #[serde(flatten)]
    member: Member,
    financial_sector: bool,
    // Latest four consecutive, comparable public consolidated quarters.
    quarterly_profit: [f64; 4],
    year_end_equity: [f64; 2],
    latest_equity: f64,
    debt: f64,
    raw_close: f64,
    shares: u64,
}

#[derive(Deserialize)]
pub struct Quality {
    quarter_end: bool,
    members: Vec<Financials>,
}

fn sector_scores<'a>(members: &[(&'a Member, [f64; 3])]) -> Vec<(&'a Member, f64)> {
    let n = members.len();
    let mut scores = vec![0.0; n];
    let mut indices: Vec<_> = (0..n).collect();
    for metric in 0..3 {
        indices.sort_by(|&a, &b| members[a].1[metric].total_cmp(&members[b].1[metric]));
        let mut start = 0;
        while start < n {
            let value = members[indices[start]].1[metric];
            let end = start + indices[start..].partition_point(|&i| members[i].1[metric] == value);
            let percentile = (start + end - 1) as f64 / (2.0 * (n - 1) as f64);
            for &i in &indices[start..end] {
                scores[i] += percentile / 3.0;
            }
            start = end;
        }
    }
    members
        .iter()
        .zip(scores)
        .map(|((m, _), score)| (*m, score))
        .collect()
}

pub fn evaluate(input: Quality) -> Decision {
    evaluate_configured(input, &Settings::default())
}

pub fn evaluate_configured(input: Quality, settings: &Settings) -> Decision {
    if !input.quarter_end {
        return hold("not a quarter-end close");
    }
    if !unique(input.members.iter().map(|m| &m.member)) {
        return skip("duplicate universe member");
    }
    let mut sectors = BTreeMap::<_, Vec<_>>::new();
    for row in &input.members {
        let profit: f64 = row.quarterly_profit.iter().sum();
        if !row.member.eligible(settings.number(&TURNOVER))
            || row.financial_sector
            || !positive(profit)
            || !prices(&row.year_end_equity)
            || !prices(&[row.latest_equity, row.raw_close])
            || !row.debt.is_finite()
            || row.debt < 0.0
            || row.shares == 0
        {
            continue;
        }
        let metrics = [
            profit / mean(&row.year_end_equity),
            profit / (row.raw_close * row.shares as f64),
            -row.debt / row.latest_equity,
        ];
        if metrics.iter().all(|v| v.is_finite()) {
            sectors
                .entry(&row.member.sector)
                .or_default()
                .push((&row.member, metrics));
        }
    }
    let scores = sectors
        .values()
        .filter(|members| members.len() >= settings.count(&SECTOR_SAMPLE))
        .flat_map(|members| sector_scores(members))
        .collect();
    select(
        scores,
        settings.count(&QUALITY_LIMIT),
        settings.count(&QUALITY_SECTOR),
        settings.number(&PARTICIPATION),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ties_get_average_fractional_rank() {
        let members: Vec<_> = (0..5)
            .map(|i| Member {
                symbol: i.to_string(),
                sector: "A".into(),
                turnover: CASH_MIN,
            })
            .collect();
        let values: Vec<_> = members
            .iter()
            .enumerate()
            .map(|(i, m)| (m, [i.min(3) as f64; 3]))
            .collect();
        let scores = sector_scores(&values);
        assert_eq!(scores[0].1, 0.0);
        assert!((scores[3].1 - 0.875).abs() < 1e-12);
        assert_eq!(scores[3].1, scores[4].1);
    }
}
