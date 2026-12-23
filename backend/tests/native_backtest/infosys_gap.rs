//! Synthetic one-minute Infosys candles for the 27 November 2026 backtest scenario.
//! The session and gap follow the product specification. Prices and volumes are generated.

pub const SYMBOL: &str = "INFY";
pub const SESSION_DATE: &str = "2026-11-27";
pub const SOURCE: &str = "trend-buddy-synthetic-infosys-gap-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candle {
    pub start_ns: u64,
    pub open_paise: u64,
    pub high_paise: u64,
    pub low_paise: u64,
    pub close_paise: u64,
    pub volume: u64,
}

const MINUTE_NS: u64 = 60_000_000_000;
const SESSION_OPEN_NS: u64 = 1_795_751_100_000_000_000; // 09:15 IST
const SESSION_CLOSE_NS: u64 = 1_795_773_600_000_000_000; // 15:30 IST
const GAP_START_NS: u64 = 1_795_772_760_000_000_000; // 15:16 IST
const GAP_END_NS: u64 = 1_795_773_540_000_000_000; // 15:29 IST, first candle after the gap

pub fn expected_starts() -> impl Iterator<Item = u64> {
    let scheduled_minutes = (SESSION_CLOSE_NS - SESSION_OPEN_NS) / MINUTE_NS;
    (0..scheduled_minutes).map(|minute| SESSION_OPEN_NS + minute * MINUTE_NS)
}

pub fn observed_candles() -> impl Iterator<Item = Candle> {
    expected_starts()
        .filter(|start_ns| !(GAP_START_NS..GAP_END_NS).contains(start_ns))
        .map(|start_ns| {
            let minute_of_session = (start_ns - SESSION_OPEN_NS) / MINUTE_NS;
            let open_paise = 150_000 + (minute_of_session % 20) * 5;
            Candle {
                start_ns,
                open_paise,
                high_paise: open_paise + 15,
                low_paise: open_paise - 10,
                close_paise: open_paise + 10,
                volume: 1_000 + minute_of_session,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_session_has_one_gap_of_thirteen_minutes() {
        assert_eq!(SYMBOL, "INFY");
        assert_eq!(SESSION_DATE, "2026-11-27");
        assert_eq!(SOURCE, "trend-buddy-synthetic-infosys-gap-v1");

        let expected: Vec<_> = expected_starts().collect();
        assert_eq!(expected.len(), 375);
        assert_eq!(expected.first(), Some(&1_795_751_100_000_000_000)); // 09:15 IST
        assert_eq!(expected.last(), Some(&1_795_773_540_000_000_000)); // 15:29 IST
        assert!(
            expected
                .windows(2)
                .all(|pair| pair[1] - pair[0] == 60_000_000_000)
        );

        let observed: Vec<_> = observed_candles().map(|candle| candle.start_ns).collect();
        assert_eq!(observed.len(), 362);
        assert_eq!(observed[..361], expected[..361]);
        assert_eq!(observed[360], 1_795_772_700_000_000_000); // 15:15 IST
        assert_eq!(expected[361], 1_795_772_760_000_000_000); // 15:16 IST
        assert_eq!(expected[373], 1_795_773_480_000_000_000); // 15:28 IST
        assert_eq!(observed[361], 1_795_773_540_000_000_000); // 15:29 IST
    }
}
