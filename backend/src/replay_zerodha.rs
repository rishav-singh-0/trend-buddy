//! Fixed NSE cash-equity tariff for the replay's one-share CNC orders.

use std::collections::BTreeMap;

use anyhow::Context;
use nautilus_model::identifiers::InstrumentId;
use serde::{Deserialize, Serialize};

use super::ReplaySide;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReplayChargeBreakdown {
    pub brokerage_paise: i64,
    pub stt_paise: i64,
    pub exchange_paise: i64,
    pub sebi_paise: i64,
    pub gst_paise: i64,
    pub stamp_duty_paise: i64,
    pub dp_paise: i64,
}

impl ReplayChargeBreakdown {
    pub(super) fn total(self) -> i64 {
        self.brokerage_paise
            + self.stt_paise
            + self.exchange_paise
            + self.sebi_paise
            + self.gst_paise
            + self.stamp_duty_paise
            + self.dp_paise
    }

    fn difference(self, previous: Self) -> Self {
        Self {
            brokerage_paise: self.brokerage_paise - previous.brokerage_paise,
            stt_paise: self.stt_paise - previous.stt_paise,
            exchange_paise: self.exchange_paise - previous.exchange_paise,
            sebi_paise: self.sebi_paise - previous.sebi_paise,
            gst_paise: self.gst_paise - previous.gst_paise,
            stamp_duty_paise: self.stamp_duty_paise - previous.stamp_duty_paise,
            dp_paise: self.dp_paise - previous.dp_paise,
        }
    }
}

// Rates in rupees per crore, applied to turnover measured in paise.
const CRORE: i128 = 10_000_000;
const INTRADAY_BROKERAGE: i128 = 3_000;
const BROKERAGE_CAP_PAISE: i128 = 2_000;
const DELIVERY_STT: i128 = 10_000;
const INTRADAY_SELL_STT: i128 = 2_500;
const EXCHANGE_WITH_IPFT: i128 = 307;
const SEBI: i128 = 10;
const GST_PERCENT: i128 = 18;
const DELIVERY_BUY_STAMP: i128 = 1_500;
const INTRADAY_BUY_STAMP: i128 = 300;
const DP_WITH_GST_PAISE: i128 = 1_534;

#[derive(Clone, Copy, Debug, Default)]
struct Turnover {
    delivery_buy: i128,
    delivery_sell: i128,
    intraday_buy: i128,
    intraday_sell: i128,
    intraday_brokerage: i128,
    delivery_sales: i128,
    stt: i128,
}

impl Turnover {
    fn add_intraday(&mut self, buy: i128, sell: i128) {
        self.intraday_buy += buy;
        self.intraday_sell += sell;
        self.intraday_brokerage += (buy * INTRADAY_BROKERAGE).min(BROKERAGE_CAP_PAISE * CRORE)
            + (sell * INTRADAY_BROKERAGE).min(BROKERAGE_CAP_PAISE * CRORE);
    }

    fn charges(self) -> anyhow::Result<ReplayChargeBreakdown> {
        fn round(amount: i128, scale: i128) -> anyhow::Result<i64> {
            Ok(i64::try_from((amount + scale / 2) / scale)?)
        }

        let turnover =
            self.delivery_buy + self.delivery_sell + self.intraday_buy + self.intraday_sell;
        let exchange = turnover * EXCHANGE_WITH_IPFT;
        let sebi = turnover * SEBI;
        let stamp = self.delivery_buy * DELIVERY_BUY_STAMP + self.intraday_buy * INTRADAY_BUY_STAMP;
        Ok(ReplayChargeBreakdown {
            brokerage_paise: round(self.intraday_brokerage, CRORE)?,
            stt_paise: round(self.stt, 100 * CRORE)? * 100,
            exchange_paise: round(exchange, CRORE)?,
            sebi_paise: round(sebi, CRORE)?,
            gst_paise: round(
                (self.intraday_brokerage + exchange + sebi) * GST_PERCENT,
                100 * CRORE,
            )?,
            stamp_duty_paise: round(stamp, CRORE)?,
            dp_paise: i64::try_from(self.delivery_sales * DP_WITH_GST_PAISE)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct StockFills {
    turnover: i128,
    buys: i128,
    sells: i128,
}

impl StockFills {
    fn stt(self) -> i128 {
        let shares = self.buys + self.sells;
        if shares == 0 {
            return 0;
        }
        // Rule 3(a): rounded average price of all of this stock's session fills.
        let vwap = (self.turnover + shares / 2) / shares;
        let delivery_shares = (self.buys - self.sells).abs();
        let intraday_sold = self.buys.min(self.sells);
        vwap * (delivery_shares * DELIVERY_STT + intraday_sold * INTRADAY_SELL_STT)
    }
}

#[derive(Clone, Copy, Debug)]
struct HeldShare {
    bought_session: usize,
    price_paise: i128,
}

#[derive(Clone, Copy, Debug)]
struct DeliverySale {
    share: HeldShare,
    price_paise: i128,
}

/// Orders start as delivery. Matching CNC legs within a session reclassifies them
/// to intraday and changes that day's cumulative liability. A same-session buyback
/// restores the original held share.
#[derive(Debug, Default)]
pub(super) struct ZerodhaLedger {
    day: Option<(usize, Turnover)>,
    shares: BTreeMap<InstrumentId, HeldShare>,
    sales: BTreeMap<InstrumentId, DeliverySale>,
    stock_fills: BTreeMap<InstrumentId, StockFills>,
}

#[derive(Debug)]
pub(super) struct ZerodhaQuote {
    pub(super) breakdown: ReplayChargeBreakdown,
    session: usize,
    turnover: Turnover,
    stock_fills: StockFills,
    held: Option<HeldShare>,
    sale: Option<DeliverySale>,
}

impl ZerodhaLedger {
    pub(super) fn quote(
        &self,
        session: usize,
        instrument: InstrumentId,
        side: ReplaySide,
        price_paise: u64,
    ) -> anyhow::Result<ZerodhaQuote> {
        let active_day = self.day.filter(|&(day, _)| day == session);
        let previous = active_day.map(|(_, turnover)| turnover).unwrap_or_default();
        let mut turnover = previous;
        let price = i128::from(price_paise);
        let (held, sale) = match side {
            ReplaySide::Buy => {
                if let Some(sale) = active_day.and_then(|_| self.sales.get(&instrument)) {
                    turnover.delivery_sell -= sale.price_paise;
                    turnover.delivery_sales -= 1;
                    turnover.add_intraday(price, sale.price_paise);
                    (Some(sale.share), None)
                } else {
                    turnover.delivery_buy += price;
                    (
                        Some(HeldShare {
                            bought_session: session,
                            price_paise: price,
                        }),
                        None,
                    )
                }
            }
            ReplaySide::Sell => {
                let share = *self
                    .shares
                    .get(&instrument)
                    .context("Missing Zerodha purchase")?;
                if share.bought_session == session {
                    turnover.delivery_buy -= share.price_paise;
                    turnover.add_intraday(share.price_paise, price);
                    (None, None)
                } else {
                    turnover.delivery_sell += price;
                    turnover.delivery_sales += 1;
                    (
                        None,
                        Some(DeliverySale {
                            share,
                            price_paise: price,
                        }),
                    )
                }
            }
        };
        let previous_fills = active_day
            .and_then(|_| self.stock_fills.get(&instrument).copied())
            .unwrap_or_default();
        let mut stock_fills = previous_fills;
        stock_fills.turnover += price;
        match side {
            ReplaySide::Buy => stock_fills.buys += 1,
            ReplaySide::Sell => stock_fills.sells += 1,
        }
        turnover.stt += stock_fills.stt() - previous_fills.stt();
        Ok(ZerodhaQuote {
            breakdown: turnover.charges()?.difference(previous.charges()?),
            session,
            turnover,
            stock_fills,
            held,
            sale,
        })
    }

    pub(super) fn record(&mut self, instrument: InstrumentId, quote: ZerodhaQuote) {
        if self.day.is_none_or(|(day, _)| day != quote.session) {
            self.sales.clear();
            self.stock_fills.clear();
        }
        self.day = Some((quote.session, quote.turnover));
        self.stock_fills.insert(instrument, quote.stock_fills);
        if let Some(held) = quote.held {
            self.shares.insert(instrument, held);
        } else {
            self.shares.remove(&instrument);
        }
        if let Some(sale) = quote.sale {
            self.sales.insert(instrument, sale);
        } else {
            self.sales.remove(&instrument);
        }
    }
}
