use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Serialize)]
pub struct Field {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub default: f64,
    pub min: f64,
    pub max: f64,
    pub integer: bool,
    pub advanced: bool,
}

macro_rules! fields {
    ($($name:ident: $key:literal, $label:literal, $unit:literal, $default:expr, $min:expr, $max:expr, $integer:literal, $advanced:literal;)*) => {
        $(pub const $name: Field = Field {
            key: $key, label: $label, unit: $unit, default: $default, min: $min, max: $max,
            integer: $integer, advanced: $advanced,
        };)*
    };
}

fields! {
    TURNOVER: "minTurnover", "Minimum turnover", "INR", crate::CASH_MIN, 0., 1e15, true, true;
    PARTICIPATION: "turnoverCap", "Turnover cap", "fraction", 0.01, 0.000001, 1., false, true;
    GAP_BARS: "rangeBars", "Opening range", "5-minute bars", 3., 1., 74., true, false;
    GAP_LIMIT: "dailyEntries", "Maximum daily entries", "", 2., 1., 100., true, false;
    GAP_CUTOFF: "entryCutoff", "Signal cutoff", "IST minutes after midnight", 630., 560., 930., true, true;
    GAP_MIN: "minGap", "Minimum opening gap", "fraction of previous close", 0.015, 0., 1., false, false;
    GAP_MAX: "maxGap", "Maximum opening gap", "fraction of previous close", 0.04, 0., 1., false, false;
    VOLUME_LOOKBACK: "volumeLookback", "Same-slot volume lookback", "observations", 20., 1., 252., true, true;
    SLOT_CAP: "slotVolumeCap", "Slot volume cap", "fraction", 0.05, 0.000001, 1., false, true;
    TRADE_RISK: "tradeRisk", "Risk budget per trade", "fraction of equity", 0.0025, 0.000001, 1., false, true;
    TRADE_CAP: "tradeCap", "Notional cap per trade", "fraction of equity", 0.10, 0.000001, 1., false, true;
    ENTRY_BAND: "entryBand", "Maximum premium over breakout", "fraction", 0.005, 0., 1., false, true;
    REWARD: "targetReward", "Target reward", "times risk", 2., 0.01, 100., false, true;
    SHORT_REWARD: "minReward", "Minimum short reward", "times risk", 1., 0.01, 100., false, true;
    QUALITY_LIMIT: "portfolioSize", "Maximum positions", "", 25., 1., 500., true, false;
    QUALITY_SECTOR: "sectorLimit", "Maximum positions per sector", "", 5., 1., 500., true, true;
    SECTOR_SAMPLE: "sectorSample", "Minimum eligible names per sector", "", 5., 2., 500., true, true;
    MOMENTUM_LIMIT: "portfolioSize", "Maximum positions", "", 20., 1., 200., true, false;
    MOMENTUM_SECTOR: "sectorLimit", "Maximum positions per sector", "", 4., 1., 200., true, true;
    MOMENTUM_LOOKBACK: "lookback", "Momentum lookback", "sessions", 252., 3., 1500., true, false;
    MOMENTUM_SKIP: "skipRecent", "Skip recent sessions", "sessions", 21., 0., 1498., true, false;
    EARNINGS_DELAY: "publicationDelay", "Publication delay", "seconds", 900., 0., 86400., true, true;
    EARNINGS_HOLD: "holdSessions", "Maximum holding period", "sessions", 20., 1., 252., true, false;
    EPS_HISTORY: "epsHistory", "Comparable EPS history", "quarters", 12., 6., 100., true, true;
    SURPRISE: "minSurprise", "Minimum earnings surprise", "standard deviations", 1.5, 0., 100., false, false;
    EARNINGS_LIMIT: "positionLimit", "Maximum positions", "", 10., 1., 500., true, false;
    EVENT_WEIGHT: "positionWeight", "Maximum weight per position", "fraction", 0.05, 0.000001, 1., false, false;
    ADDITIONS_LEAD: "minLead", "Minimum time to scheduled exit", "sessions", 5., 1., 252., true, false;
    ADDITIONS_CAP: "exposureCap", "Total event exposure cap", "fraction", 0.20, 0.000001, 1., false, false;
    BREADTH_LOOKBACK: "lookback", "Constituent moving average", "sessions", 200., 2., 1500., true, false;
    COVERAGE: "minCoverage", "Minimum constituent coverage", "fraction", 0.90, 0.000001, 1., false, true;
    BREADTH_ENTER: "entryBreadth", "Enter at or above breadth", "fraction", 0.60, 0., 1., false, false;
    BREADTH_EXIT: "exitBreadth", "Exit at or below breadth", "fraction", 0.40, 0., 1., false, false;
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Timeframe {
    #[serde(rename = "1m")]
    Minute,
    #[serde(rename = "5m")]
    FiveMinutes,
    #[serde(rename = "15m")]
    FifteenMinutes,
    #[serde(rename = "1h")]
    Hour,
    #[serde(rename = "1d")]
    Day,
    #[serde(rename = "1w")]
    Week,
}
impl Timeframe {
    pub const ALL: [Self; 6] = [
        Self::Minute,
        Self::FiveMinutes,
        Self::FifteenMinutes,
        Self::Hour,
        Self::Day,
        Self::Week,
    ];
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Metadata {
    pub instruments: &'static [&'static str],
    pub directions: &'static [&'static str],
    pub horizons: &'static [&'static str],
    pub signal_timeframes: &'static [Timeframe],
    // None means unrestricted; an empty list means no selectable candle interval.
    pub run_timeframes: Option<&'static [Timeframe]>,
    pub market_caps: &'static [&'static str],
    pub tags: &'static [&'static str],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    pub id: &'static str,
    pub version: u32,
    pub label: &'static str,
    pub summary: &'static str,
    pub requires: &'static str,
    pub metadata: Metadata,
    pub fields: &'static [Field],
    pub fixed_symbol: Option<&'static str>,
    // (lower field, required gap, upper field); a zero gap allows equality.
    pub constraints: &'static [(&'static str, f64, &'static str)],
    pub strict_constraints: &'static [(&'static str, &'static str)],
    pub research: bool,
}

pub const DEFAULT_PRESET: &str = "Defaults";

macro_rules! definition {
    ($id:expr, $label:literal, $summary:literal, $requires:literal, $research:literal, $symbol:expr, $metadata:expr,
     [$($field:ident),*], [$($rule:expr),*]) => {
        Definition {
            id: $id, version: 1, label: $label, summary: $summary, requires: $requires, research: $research,
            fixed_symbol: $symbol, metadata: $metadata, strict_constraints: &[], fields: &[$($field),*], constraints: &[$($rule),*],
        }
    };
}

pub const CATALOG: &[Definition] = &[
    definition!(
        "failed_gap_up_short",
        "Failed gap-up short",
        "Short a stock that gaps up and breaks below its opening range before the gap fills.",
        "Point-in-time F&O-eligible EQ, five-minute bars, previous close, announcements and broker short eligibility.",
        true,
        None,
        Metadata {
            instruments: &["Equity"],
            directions: &["Short"],
            horizons: &["Intraday"],
            signal_timeframes: &[Timeframe::FiveMinutes],
            run_timeframes: Some(&[Timeframe::FiveMinutes]),
            market_caps: &[],
            tags: &["Gap Failure", "Breakout"]
        },
        [
            GAP_BARS,
            GAP_MIN,
            GAP_MAX,
            GAP_LIMIT,
            GAP_CUTOFF,
            TURNOVER,
            PARTICIPATION,
            VOLUME_LOOKBACK,
            SLOT_CAP,
            TRADE_RISK,
            TRADE_CAP,
            SHORT_REWARD
        ],
        [(GAP_MIN.key, 0., GAP_MAX.key)]
    ),
    definition!(
        "cointegrated_pairs",
        "Cointegrated pairs",
        "Trade convergence between two related stocks using paired futures legs.",
        "Industry and F&O universe, 252 split-adjusted closes, futures quotes and margin.",
        true,
        None,
        Metadata {
            instruments: &["Futures"],
            directions: &["Long", "Short"],
            horizons: &[],
            signal_timeframes: &[Timeframe::Day],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Pairs", "Mean Reversion"]
        },
        [],
        []
    ),
    definition!(
        "quality_at_a_reasonable_price",
        "Quality at a reasonable price",
        "Rank profitable companies by profitability, earnings yield, and leverage within each sector. Rebalance at quarter-end.",
        "Quarter-end Nifty 500 EQ, point-in-time sectors, filing vintages, shares and closing prices.",
        true,
        None,
        Metadata {
            instruments: &["Equity"],
            directions: &["Long"],
            horizons: &[],
            signal_timeframes: &[],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Fundamentals"]
        },
        [
            QUALITY_LIMIT,
            QUALITY_SECTOR,
            SECTOR_SAMPLE,
            TURNOVER,
            PARTICIPATION
        ],
        [(QUALITY_SECTOR.key, 0., QUALITY_LIMIT.key)]
    ),
    definition!(
        "risk_adjusted_momentum",
        "Risk-adjusted momentum",
        "At month-end, rank stocks by return relative to volatility, excluding the most recent sessions.",
        "Month-end Nifty 200 EQ, point-in-time sectors and total-return closes.",
        true,
        None,
        Metadata {
            instruments: &["Equity"],
            directions: &["Long"],
            horizons: &[],
            signal_timeframes: &[Timeframe::Day],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Momentum"]
        },
        [
            MOMENTUM_LOOKBACK,
            MOMENTUM_SKIP,
            MOMENTUM_LIMIT,
            MOMENTUM_SECTOR,
            TURNOVER,
            PARTICIPATION
        ],
        [
            (MOMENTUM_SKIP.key, 2., MOMENTUM_LOOKBACK.key),
            (MOMENTUM_SECTOR.key, 0., MOMENTUM_LIMIT.key)
        ]
    ),
    definition!(
        "post_earnings_drift",
        "Post-earnings drift",
        "Buy positive earnings surprises at the first eligible open and exit at the next result or the holding limit.",
        "Nifty 500 EQ, comparable EPS vintages, dissemination timestamps and exchange openings.",
        true,
        None,
        Metadata {
            instruments: &["Equity"],
            directions: &["Long"],
            horizons: &["Short term"],
            signal_timeframes: &[],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Event-driven", "Fundamentals"]
        },
        [
            SURPRISE,
            EARNINGS_HOLD,
            EVENT_WEIGHT,
            EARNINGS_LIMIT,
            EARNINGS_DELAY,
            EPS_HISTORY,
            TURNOVER,
            PARTICIPATION
        ],
        []
    ),
    definition!(
        "nifty50_additions",
        "Nifty 50 additions",
        "Buy eligible announced additions and exit by the implementation session or after a cancellation.",
        "Periodic notice vintages, effective and implementation sessions, liquidity and exchange openings.",
        true,
        None,
        Metadata {
            instruments: &["Equity"],
            directions: &["Long"],
            horizons: &["Short term"],
            signal_timeframes: &[],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Event-driven"]
        },
        [
            ADDITIONS_LEAD,
            EVENT_WEIGHT,
            ADDITIONS_CAP,
            TURNOVER,
            PARTICIPATION
        ],
        [(EVENT_WEIGHT.key, 0., ADDITIONS_CAP.key)]
    ),
    definition!(
        "cash_futures_basis",
        "Cash–futures basis",
        "Look for a futures premium over cash that exceeds financing and execution costs.",
        "Synchronized cash and futures quotes, contract history, costs, financing and margin.",
        true,
        None,
        Metadata {
            instruments: &["Equity", "Futures"],
            directions: &["Long", "Short"],
            horizons: &[],
            signal_timeframes: &[],
            run_timeframes: Some(&[]),
            market_caps: &[],
            tags: &["Basis Arbitrage"]
        },
        [],
        []
    ),
    Definition {
        strict_constraints: &[(BREADTH_EXIT.key, BREADTH_ENTER.key)],
        ..definition!(
            "market_breadth",
            "Market breadth",
            "Switch between the ETF and cash based on the share of constituents above their moving averages.",
            "Weekly point-in-time Nifty 500 membership, adjusted closes and ETF execution inputs.",
            true,
            Some(crate::etf::ETF),
            Metadata {
                instruments: &["ETF"],
                directions: &["Long"],
                horizons: &[],
                signal_timeframes: &[Timeframe::Day],
                run_timeframes: Some(&[]),
                market_caps: &[],
                tags: &["Market Breadth"]
            },
            [
                BREADTH_LOOKBACK,
                BREADTH_ENTER,
                BREADTH_EXIT,
                COVERAGE,
                PARTICIPATION
            ],
            []
        )
    },
];

pub fn definition(id: &str, version: u32) -> Option<&'static Definition> {
    CATALOG
        .iter()
        .find(|item| item.id == id && item.version == version)
}

#[derive(Default)]
pub struct Settings(Map<String, Value>);

impl Settings {
    pub fn resolve(
        definition: &Definition,
        overrides: Map<String, Value>,
    ) -> Result<Self, &'static str> {
        definition.resolve(overrides).map(Self)
    }

    pub fn number(&self, field: &Field) -> f64 {
        self.0
            .get(field.key)
            .and_then(Value::as_f64)
            .unwrap_or(field.default)
    }

    pub fn count(&self, field: &Field) -> usize {
        self.number(field) as usize
    }
}

impl Definition {
    pub fn resolve(
        &self,
        overrides: Map<String, Value>,
    ) -> Result<Map<String, Value>, &'static str> {
        let mut effective = self
            .fields
            .iter()
            .map(|field| (field.key.to_owned(), Value::from(field.default)))
            .collect::<Map<_, _>>();
        for (key, value) in overrides {
            let field = self
                .fields
                .iter()
                .find(|field| field.key == key)
                .ok_or("Unknown strategy setting")?;
            let number = value.as_f64().ok_or("Strategy settings must be numbers")?;
            if !(field.min..=field.max).contains(&number)
                || (field.integer && number.fract() != 0.0)
            {
                return Err("Strategy setting outside its allowed range");
            }
            effective.insert(key, value);
        }
        for &(lower, gap, upper) in self.constraints {
            if effective[lower].as_f64().unwrap() + gap > effective[upper].as_f64().unwrap() {
                return Err("Strategy settings do not satisfy their ordering constraint");
            }
        }
        for &(lower, upper) in self.strict_constraints {
            if effective[lower].as_f64().unwrap() >= effective[upper].as_f64().unwrap() {
                return Err("Strategy settings do not satisfy their ordering constraint");
            }
        }
        Ok(effective)
    }
}

/// Read observations and optional version settings from a single JSON object.
pub fn run_configured<Input: serde::de::DeserializeOwned>(
    package: &str,
    evaluate: impl FnOnce(Input, &Settings) -> crate::Decision,
) -> Result<(), Box<dyn std::error::Error>> {
    let id = package.replace('-', "_");
    let definition = definition(&id, 1).ok_or("Unknown compiled strategy")?;
    run_definition(definition, evaluate)
}

pub fn run_definition<Input: serde::de::DeserializeOwned>(
    definition: &Definition,
    evaluate: impl FnOnce(Input, &Settings) -> crate::Decision,
) -> Result<(), Box<dyn std::error::Error>> {
    crate::run_checked(|mut input: Map<String, Value>| {
        // Return validation/decoding errors via the CLI exit status, not as decisions.
        let overrides = input
            .remove("parameters")
            .map(serde_json::from_value)
            .transpose()?
            .unwrap_or_default();
        let settings = Settings(definition.resolve(overrides)?);
        Ok(evaluate(
            serde_json::from_value(Value::Object(input))?,
            &settings,
        ))
    })
}
