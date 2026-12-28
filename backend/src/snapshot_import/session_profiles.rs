use std::{collections::BTreeSet, path::Path, time::Duration as Timeout};

use super::*;

// NSE/CMTR/74466 introduced the 15:15 auction; NSE/CMTR/77754 moved it to 15:30.
pub(super) const FIRST_EARLY_AUCTION: NaiveDate = NaiveDate::from_ymd_opt(2026, 8, 3).unwrap();
pub(super) const END_EARLY_AUCTION: NaiveDate = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();

fn early_auction_period() -> std::ops::Range<NaiveDate> {
    FIRST_EARLY_AUCTION..END_EARLY_AUCTION
}

pub(super) fn needs_instrument_profile(from: NaiveDate, to: NaiveDate) -> bool {
    let period = early_auction_period();
    from < period.end && to >= period.start
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct InstrumentMaster {
    source: String,
    instruments: Vec<Eligibility>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Eligibility {
    symbol: String,
    from: NaiveDate,
    to: NaiveDate,
    closing_auction: bool,
}

impl InstrumentMaster {
    pub(super) fn read(path: &Path) -> Result<Self, ApiError> {
        let bytes = std::fs::read(path).map_err(|_| {
            profile_error("The historical NSE instrument master could not be read.")
        })?;
        let master: Self = serde_json::from_slice(&bytes).map_err(|_| {
            profile_error("The historical NSE instrument master is not valid JSON.")
        })?;
        if !valid_label(&master.source)
            || master.instruments.iter().any(|record| {
                !crate::providers::symbol_valid(&record.symbol) || record.from > record.to
            })
        {
            return Err(profile_error(
                "The historical NSE instrument master has an invalid source or instrument record.",
            ));
        }
        Ok(master)
    }

    pub(super) async fn from_nse_reports(stock: &str, days: &[RangeDay]) -> Self {
        let mut instruments = Vec::new();
        for date in days.iter().filter_map(profile_date) {
            if nse_report_symbols(date)
                .await
                .is_some_and(|symbols| symbols.contains(stock))
            {
                instruments.push(Eligibility {
                    symbol: stock.into(),
                    from: date,
                    to: date,
                    closing_auction: true,
                });
            } else {
                // The report only proves eligibility for traded derivatives.
                break;
            }
        }
        Self {
            source: "NSE dated equity-derivatives UDiFF bhavcopy (traded stock contracts)".into(),
            instruments,
        }
    }

    fn auction_eligible(&self, stock: &str, date: NaiveDate) -> Result<bool, ApiError> {
        let mut matches = self
            .instruments
            .iter()
            .filter(|record| record.symbol == stock && (record.from..=record.to).contains(&date));
        let Some(record) = matches.next() else {
            return Err(unverified(stock, date));
        };
        if matches.next().is_some() {
            return Err(profile_error(format!(
                "{stock}: overlapping NSE instrument-master records for {date}."
            )));
        }
        Ok(record.closing_auction)
    }
}

fn profile_error(message: impl Into<String>) -> ApiError {
    // Trying a different candle provider cannot supply historical instrument metadata.
    api_error(StatusCode::BAD_REQUEST, message)
}

fn unverified(stock: &str, date: NaiveDate) -> ApiError {
    profile_error(format!(
        "{stock}: NSE closing-auction eligibility is unverified for {date}. Supply the dated NSE instrument master or choose a different period. No backtest was started."
    ))
}

fn auction_start(date: NaiveDate) -> DateTime<Utc> {
    date.and_hms_opt(9, 45, 0).unwrap().and_utc()
}

fn profile_date(day: &RangeDay) -> Option<NaiveDate> {
    let date = day.session_date;
    (early_auction_period().contains(&date)
        && day.ends_at.is_some_and(|end| end > auction_start(date)))
    .then_some(date)
}

async fn nse_report_symbols(date: NaiveDate) -> Option<std::sync::Arc<BTreeSet<String>>> {
    type Symbols = std::sync::Arc<BTreeSet<String>>;
    static CACHE: tokio::sync::Mutex<BTreeMap<NaiveDate, Symbols>> =
        tokio::sync::Mutex::const_new(BTreeMap::new());
    let mut cache = CACHE.lock().await;
    if let Some(symbols) = cache.get(&date) {
        return Some(symbols.clone());
    }
    let python = std::env::var_os("YFINANCE_PYTHON").unwrap_or_else(|| "python3".into());
    let output = tokio::time::timeout(
        Timeout::from_secs(12),
        tokio::process::Command::new(python)
            .kill_on_drop(true)
            .env_clear()
            .envs(std::env::vars_os().filter(|(key, _)| {
                matches!(
                    key.to_str(),
                    Some(
                        "PATH"
                            | "SSL_CERT_FILE"
                            | "SSL_CERT_DIR"
                            | "HTTPS_PROXY"
                            | "HTTP_PROXY"
                            | "NO_PROXY"
                    )
                )
            }))
            .args([
                "-c",
                include_str!("fetch_nse_auction_eligibility.py"),
                &date.to_string(),
            ])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let symbols: Symbols = std::sync::Arc::new(serde_json::from_slice(&output.stdout).ok()?);
    cache.insert(date, symbols.clone());
    Some(symbols)
}

/// Resolve continuous trading only. The venue day is never inferred from candles.
pub(super) fn resolve(
    stock: &str,
    days: &mut [RangeDay],
    master: Option<&InstrumentMaster>,
) -> Result<bool, ApiError> {
    let mut used_master = false;
    for day in days {
        let Some(date) = profile_date(day) else {
            continue;
        };
        let session = day.session().expect("open venue session");
        let auction_start = auction_start(date);
        let eligible = master
            .ok_or_else(|| unverified(stock, day.session_date))?
            .auction_eligible(stock, day.session_date)?;
        used_master = true;
        if !eligible {
            continue;
        }
        let mut windows = session.windows().filter_map(|window| {
            let end = window.end.min(auction_start.timestamp());
            (window.start < end).then_some(window.start..end)
        });
        let Some(first) = windows.next() else {
            return Err(profile_error(format!(
                "{stock}: the NSE exchange calendar does not define continuous trading before the auction on {}.",
                day.session_date
            )));
        };
        day.starts_at = DateTime::from_timestamp(first.start, 0);
        day.breaks.clear();
        let mut end = first.end;
        for window in windows {
            day.breaks.push(PgRange {
                start: Bound::Included(i32::try_from(end - first.start).expect("intraday offset")),
                end: Bound::Excluded(
                    i32::try_from(window.start - first.start).expect("intraday offset"),
                ),
            });
            end = window.end;
        }
        day.ends_at = DateTime::from_timestamp(end, 0);
    }
    Ok(used_master)
}

pub(super) fn provenance(master: &InstrumentMaster) -> String {
    format!(
        "NSE continuous trading (CMTR/74466, CMTR/77754); eligibility: {}",
        master.source
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(date: &str) -> RangeDay {
        RangeDay::open(&Session::regular(date.parse().unwrap()))
    }

    fn master() -> InstrumentMaster {
        serde_json::from_value(serde_json::json!({
            "source": "NSE MII fixture",
            "instruments": [
                {"symbol": "ASIANPAINT", "from": "2026-11-30", "to": "2026-12-04", "closingAuction": true},
                {"symbol": "OTHER", "from": "2026-11-30", "to": "2026-12-04", "closingAuction": false}
            ]
        }))
        .unwrap()
    }

    fn resolved(result: Result<bool, ApiError>) -> bool {
        result.unwrap_or_else(|(_, body)| panic!("{}", body.error))
    }

    fn minutes(day: &RangeDay) -> i64 {
        day.session()
            .unwrap()
            .windows()
            .map(|window| (window.end - window.start) / MINUTE)
            .sum()
    }

    #[test]
    fn same_venue_day_resolves_different_profiles_and_december_change() {
        let master = master();
        let base = [day("2026-11-30"), day("2026-12-04"), day("2026-12-07")];
        let mut auction = base.clone();
        let mut other = base;
        assert!(resolved(resolve("ASIANPAINT", &mut auction, Some(&master))));
        assert!(resolved(resolve("OTHER", &mut other, Some(&master))));
        assert_eq!(auction.each_ref().map(minutes), [360, 360, 375]);
        assert_eq!(other.each_ref().map(minutes), [375, 375, 375]);
    }

    #[test]
    fn unknown_eligibility_does_not_become_non_auction() {
        let master = master();
        let (status, body) =
            resolve("UNKNOWN", &mut [day("2026-12-04")], Some(&master)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(
            body.error
                .contains("UNKNOWN: NSE closing-auction eligibility is unverified")
        );
        assert!(!resolved(resolve(
            "UNKNOWN",
            &mut [day("2026-12-07")],
            None
        )));
    }

    #[test]
    fn shortened_session_accepts_360_candles_but_still_blocks_a_real_gap() {
        let mut days = [day("2026-12-04")];
        assert!(resolved(resolve("ASIANPAINT", &mut days, Some(&master()))));
        let start = days[0].starts_at.unwrap();
        let candles = |missing| {
            (0..360)
                .filter(|minute| Some(*minute) != missing)
                .map(|minute| StoredCandle {
                    starts_at: start + Duration::minutes(minute),
                    open_price: 100,
                    high_price: 100,
                    low_price: 100,
                    close_price: 100,
                    volume: 1,
                })
                .collect()
        };
        assert!(
            super::super::time_series::complete_observations("ASIANPAINT", &days, candles(None))
                .is_ok()
        );
        let (_, body) = super::super::time_series::complete_observations(
            "ASIANPAINT",
            &days,
            candles(Some(100)),
        )
        .err()
        .expect("a missing minute inside the session must block launch");
        assert_eq!(body.missing_history.as_ref().unwrap().missing_minutes, 1);
    }
}
