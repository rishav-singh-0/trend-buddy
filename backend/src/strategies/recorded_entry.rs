//! Compiled strategies for the synthetic paper feed, not real-market signals.
use sha2::{Digest, Sha256};
use std::sync::OnceLock;
use trend_buddy_strategy_core::settings::{Definition, Field, Metadata};

const CEILING: Field = Field {
    key: "entryCeilingPaise",
    label: "Entry offer ceiling",
    unit: "paise",
    default: 150_000.,
    min: 1.,
    max: 152_000.,
    integer: true,
    advanced: false,
};

const V1: Definition = Definition {
    id: "recorded-infosys-entry",
    version: 1,
    label: "Infosys recorded entry",
    summary: "Exercise paper deployment against a synthetic quote recording.",
    requires: "Synthetic INFY quote playback.",
    metadata: Metadata {
        instruments: &["Equity"],
        directions: &["Long"],
        horizons: &[],
        signal_timeframes: &[],
        run_timeframes: Some(&[]),
        market_caps: &[],
        tags: &[],
    },
    fields: &[CEILING],
    fixed_symbol: Some("INFY"),
    constraints: &[],
    strict_constraints: &[],
    research: false,
};

pub(crate) const DEFINITIONS: &[Definition] = &[
    V1,
    Definition {
        version: 2,
        fields: &[Field {
            default: 150_050.,
            ..CEILING
        }],
        ..V1
    },
];

pub(crate) fn build() -> &'static str {
    static HASH: OnceLock<String> = OnceLock::new();
    HASH.get_or_init(|| format!("{:x}", Sha256::digest(include_bytes!("recorded_entry.rs"))))
}

pub(crate) fn entry(
    version: u32,
    first_signal: bool,
    second_signal: bool,
    ask: i64,
    ceiling: i64,
) -> bool {
    let signal = match version {
        1 => first_signal,
        2 => second_signal,
        _ => false,
    };
    signal && ask <= ceiling
}
