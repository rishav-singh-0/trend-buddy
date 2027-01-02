//! NSE cash-equity tariffs for scheduled-close orders and paper accounts.

use std::collections::BTreeMap;

use anyhow::Context;
use nautilus_model::identifiers::InstrumentId;

use super::NativeSide;
use trend_buddy_strategy_core::replay::NativeChargeBreakdown;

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

#[derive(Clone, Copy)]
pub(crate) enum CashEquityTariff {
    Zerodha,
    Groww,
}

impl CashEquityTariff {
    // A partial square-off can attract brokerage on the full order. Keep
    // delivery taxes too, and cover crossing each account-day rounding boundary.
    pub(crate) fn reserve_buy(self, value: i128) -> anyhow::Result<i64> {
        let brokerage = self.brokerage(value, true);
        let exchange = value * EXCHANGE_WITH_IPFT;
        let sebi = value * SEBI;
        let ceil = |amount: i128, scale: i128| (amount + scale - 1) / scale;
        Ok(i64::try_from(
            ceil(brokerage, CRORE)
                + ceil(exchange, CRORE)
                + ceil(sebi, CRORE)
                + ceil((brokerage + exchange + sebi) * GST_PERCENT, 100 * CRORE)
                + ceil(value * DELIVERY_BUY_STAMP, CRORE)
                + ceil(value * DELIVERY_STT, 100 * CRORE) * 100,
        )?)
    }

    pub(crate) fn delivery_dp_paise(self, sale_paise: i128) -> i128 {
        match self {
            Self::Zerodha => DP_WITH_GST_PAISE,
            Self::Groww if sale_paise < 10_000 => 413,
            Self::Groww => 2_360,
        }
    }

    pub(crate) fn brokerage(self, price: i128, intraday: bool) -> i128 {
        let cap = BROKERAGE_CAP_PAISE * CRORE;
        match self {
            Self::Zerodha if intraday => (price * INTRADAY_BROKERAGE).min(cap),
            Self::Zerodha => 0,
            Self::Groww => (price * 10_000)
                .min(cap)
                .max((500 * CRORE).min(price * 250_000)),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Turnover {
    pub(crate) delivery_buy: i128,
    pub(crate) delivery_sell: i128,
    pub(crate) intraday_buy: i128,
    pub(crate) intraday_sell: i128,
    pub(crate) brokerage: i128,
    dp_paise: i128,
    pub(crate) stt: i128,
}

impl Turnover {
    pub(crate) fn value(self) -> i128 {
        self.delivery_buy + self.delivery_sell + self.intraday_buy + self.intraday_sell
    }

    pub(crate) fn stamp(self) -> i128 {
        self.delivery_buy * DELIVERY_BUY_STAMP + self.intraday_buy * INTRADAY_BUY_STAMP
    }

    pub(crate) fn stt_weight(self) -> i128 {
        (self.delivery_buy + self.delivery_sell) * DELIVERY_STT
            + self.intraday_sell * INTRADAY_SELL_STT
    }

    pub(crate) fn gst_weight(self) -> i128 {
        self.brokerage + self.value() * (EXCHANGE_WITH_IPFT + SEBI)
    }

    fn add_intraday(&mut self, tariff: CashEquityTariff, buy: i128, sell: i128) {
        self.intraday_buy += buy;
        self.intraday_sell += sell;
        self.brokerage += tariff.brokerage(buy, true) - tariff.brokerage(buy, false)
            + tariff.brokerage(sell, true)
            - tariff.brokerage(sell, false);
    }

    pub(crate) fn charges(self, tariff: CashEquityTariff) -> anyhow::Result<NativeChargeBreakdown> {
        fn round(amount: i128, scale: i128) -> anyhow::Result<i64> {
            Ok(i64::try_from((amount + scale / 2) / scale)?)
        }

        let turnover = self.value();
        // NSE/FA/73061 lists ₹306.99 exchange and ₹0.01 IPFT per crore.
        // Zerodha displays them as one line. Groww displays separate lines.
        let exchange = turnover * EXCHANGE_WITH_IPFT;
        let (exchange_paise, ipft_paise) = match tariff {
            CashEquityTariff::Zerodha => (round(exchange, CRORE)?, None),
            CashEquityTariff::Groww => {
                let ipft = round(turnover, 100 * CRORE)?;
                (round(exchange, CRORE)? - ipft, Some(ipft))
            }
        };
        let sebi = turnover * SEBI;
        let stamp = self.stamp();
        Ok(NativeChargeBreakdown {
            brokerage_paise: round(self.brokerage, CRORE)?,
            stt_paise: round(self.stt, 100 * CRORE)? * 100,
            exchange_paise,
            ipft_paise,
            sebi_paise: round(sebi, CRORE)?,
            gst_paise: round(self.gst_weight() * GST_PERCENT, 100 * CRORE)?,
            stamp_duty_paise: round(stamp, CRORE)?,
            dp_paise: i64::try_from(self.dp_paise)?,
        })
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct StockFills {
    pub(crate) turnover: i128,
    pub(crate) buys: i128,
    pub(crate) sells: i128,
}

impl StockFills {
    pub(crate) fn stt(self) -> i128 {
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
pub(super) struct BrokerLedger {
    day: Option<(usize, Turnover)>,
    shares: BTreeMap<InstrumentId, HeldShare>,
    sales: BTreeMap<InstrumentId, DeliverySale>,
    stock_fills: BTreeMap<InstrumentId, StockFills>,
}

#[derive(Debug)]
pub(super) struct BrokerQuote {
    pub(super) breakdown: NativeChargeBreakdown,
    session: usize,
    turnover: Turnover,
    stock_fills: StockFills,
    held: Option<HeldShare>,
    sale: Option<DeliverySale>,
}

impl BrokerLedger {
    pub(super) fn quote(
        &self,
        tariff: CashEquityTariff,
        session: usize,
        instrument: InstrumentId,
        side: NativeSide,
        price_paise: u64,
    ) -> anyhow::Result<BrokerQuote> {
        let active_day = self.day.filter(|&(day, _)| day == session);
        let previous = active_day.map(|(_, turnover)| turnover).unwrap_or_default();
        let mut turnover = previous;
        let price = i128::from(price_paise);
        turnover.brokerage += tariff.brokerage(price, false);
        let (held, sale) = match side {
            NativeSide::Buy => {
                if let Some(sale) = active_day.and_then(|_| self.sales.get(&instrument)) {
                    turnover.delivery_sell -= sale.price_paise;
                    turnover.dp_paise -= tariff.delivery_dp_paise(sale.price_paise);
                    turnover.add_intraday(tariff, price, sale.price_paise);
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
            NativeSide::Sell => {
                let share = *self
                    .shares
                    .get(&instrument)
                    .context("Missing broker purchase")?;
                if share.bought_session == session {
                    turnover.delivery_buy -= share.price_paise;
                    turnover.add_intraday(tariff, share.price_paise, price);
                    (None, None)
                } else {
                    turnover.delivery_sell += price;
                    turnover.dp_paise += tariff.delivery_dp_paise(price);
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
            NativeSide::Buy => stock_fills.buys += 1,
            NativeSide::Sell => stock_fills.sells += 1,
        }
        turnover.stt += stock_fills.stt() - previous_fills.stt();
        Ok(BrokerQuote {
            breakdown: turnover
                .charges(tariff)?
                .difference(previous.charges(tariff)?),
            session,
            turnover,
            stock_fills,
            held,
            sale,
        })
    }

    pub(super) fn record(&mut self, instrument: InstrumentId, quote: BrokerQuote) {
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
