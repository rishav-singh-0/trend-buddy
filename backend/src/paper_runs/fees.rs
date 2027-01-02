use std::collections::BTreeMap;

use super::{Fill, OrderSide, StoredRun, Tariff};
use crate::backtests::native_costs::{CashEquityTariff, StockFills, Turnover};
use anyhow::{Context, ensure};

fn broker(tariff: Tariff) -> Option<CashEquityTariff> {
    match tariff {
        Tariff::None => None,
        Tariff::ZerodhaNseCashV1 => Some(CashEquityTariff::Zerodha),
        Tariff::GrowwNseCashV1 => Some(CashEquityTariff::Groww),
    }
}

pub(super) fn estimate(tariff: Tariff, shares: i64, price_paise: i64) -> anyhow::Result<i64> {
    ensure!(shares >= 0 && price_paise >= 0, "Invalid buy estimate");
    let value = shares
        .checked_mul(price_paise)
        .context("Buy value overflow")?;
    broker(tariff).map_or(Ok(0), |broker| broker.reserve_buy(value.into()))
}

// Preview only this IST day. A second delivery sale can share the first
// debit, and a same-day sale can change charges on earlier buys.
pub(super) fn sale_funded(
    runs: &[StoredRun],
    seller: &StoredRun,
    time: chrono::DateTime<chrono::Utc>,
    book: super::TopOfBook,
    available: i64,
) -> anyhow::Result<bool> {
    let view = &seller.view;
    let (id, requested) = if seller.pending() {
        let order = view.orders.last().unwrap();
        if order.side != OrderSide::Sell {
            return Ok(true);
        }
        (order.id, order.requested_shares)
    } else if view.status == super::RunStatus::Closing {
        (view.orders.len() as i64 + 1, view.position_shares)
    } else {
        return Ok(true);
    };
    let Some(tariff) = broker(seller.tariff()?) else {
        return Ok(true);
    };
    let shares = requested.min(book.bid_shares);
    if shares == 0 {
        return Ok(true);
    }
    let day = time.with_timezone(&crate::kite::ist()).date_naive();
    let mut fills = Vec::new();
    let mut budget = i128::from(available) + i128::from(shares) * i128::from(book.bid_paise);
    for run in runs.iter().filter(|run| !run.legacy()) {
        for order in &run.view.orders {
            for fill in &order.fills {
                if fill
                    .quote_time
                    .with_timezone(&crate::kite::ist())
                    .date_naive()
                    == day
                {
                    budget += i128::from(fill.charges_paise);
                    fills.push((
                        &run.view.instrument,
                        (run.view.id, order.id),
                        order.side,
                        fill.clone(),
                    ));
                }
            }
        }
    }
    fills.push((
        &view.instrument,
        (view.id, id),
        OrderSide::Sell,
        Fill {
            shares,
            price_paise: book.bid_paise,
            quote_time: time,
            book,
            available_shares_before: book.bid_shares,
            charges_paise: 0,
        },
    ));
    let mut legs: Vec<_> = fills
        .iter_mut()
        .map(|(stock, order, side, fill)| {
            fill.charges_paise = 0;
            Leg {
                stock,
                order: *order,
                side: *side,
                fill,
                basis: Turnover::default(),
            }
        })
        .collect();
    reconcile_day(tariff, &mut legs)?;
    Ok(legs
        .iter()
        .map(|leg| i128::from(leg.fill.charges_paise))
        .sum::<i128>()
        <= budget)
}

type OrderKey = (i64, i64);

struct Leg<'a> {
    stock: &'a str,
    order: OrderKey,
    side: OrderSide,
    fill: &'a mut Fill,
    basis: Turnover,
}

pub(super) fn reconcile(runs: &mut [StoredRun]) -> anyhow::Result<()> {
    let Some(first) = runs.iter().find(|run| !run.legacy()) else {
        return Ok(());
    };
    let tariff = first.tariff()?;
    let mut days = BTreeMap::<_, Vec<Leg>>::new();
    for run in runs.iter_mut().filter(|run| !run.legacy()) {
        let view = &mut run.view;
        ensure!(view.tariff == Some(tariff), "Mixed paper account tariffs");
        for order in &mut view.orders {
            for fill in &mut order.fills {
                fill.charges_paise = 0;
                if tariff == Tariff::None {
                    continue;
                }
                ensure!(
                    fill.shares > 0 && fill.price_paise > 0,
                    "Invalid paper fill"
                );
                let date = fill
                    .quote_time
                    .with_timezone(&crate::kite::ist())
                    .date_naive();
                days.entry(date).or_default().push(Leg {
                    stock: &view.instrument,
                    order: (view.id, order.id),
                    side: order.side,
                    fill,
                    basis: Turnover::default(),
                });
            }
        }
    }
    if let Some(broker) = broker(tariff) {
        for (_, mut legs) in days {
            reconcile_day(broker, &mut legs)?;
        }
    }
    for run in runs.iter_mut().filter(|run| !run.legacy()) {
        run.view.charges_paise = run
            .view
            .orders
            .iter()
            .flat_map(|o| &o.fills)
            .try_fold(0_i64, |sum, f| sum.checked_add(f.charges_paise))
            .context("Paper fees overflow")?;
    }
    Ok(())
}

// Round cumulative entitlement in stable execution order, so every last
// paisa is assigned once even if the account was reloaded in reverse order.
fn split(amount: i128, weights: impl Iterator<Item = i128> + Clone) -> anyhow::Result<Vec<i128>> {
    let total = weights.clone().sum::<i128>();
    ensure!(amount == 0 || total > 0, "Missing paper fee contributors");
    amount
        .checked_mul(total)
        .and_then(|n| n.checked_add(total / 2))
        .context("Paper allocation overflow")?;
    let mut cumulative = 0;
    let mut assigned = 0;
    Ok(weights
        .map(move |w| {
            cumulative += w;
            let next = (amount * cumulative + total / 2) / total.max(1);
            let part = next - assigned;
            assigned = next;
            part
        })
        .collect())
}

fn reconcile_day(tariff: CashEquityTariff, legs: &mut [Leg<'_>]) -> anyhow::Result<()> {
    legs.sort_by_key(|l| (l.fill.quote_time, l.order));
    let mut stocks = BTreeMap::<_, StockFills>::new();
    let mut orders = BTreeMap::<_, Vec<usize>>::new();
    for (i, l) in legs.iter().enumerate() {
        let stock = stocks.entry(l.stock).or_default();
        let shares = i128::from(l.fill.shares);
        let value = l
            .fill
            .shares
            .checked_mul(l.fill.price_paise)
            .context("Paper fill overflow")?;
        stock.turnover += i128::from(value);
        match l.side {
            OrderSide::Buy => stock.buys += shares,
            OrderSide::Sell => stock.sells += shares,
        }
        orders.entry(l.order).or_default().push(i);
    }
    let mut day = Turnover::default();
    for stock in stocks.values_mut() {
        day.stt += stock.stt();
        // Match the earliest executions on each side first, including buybacks.
        stock.buys = stock.buys.min(stock.sells);
        stock.sells = stock.buys;
    }
    let mut debits = BTreeMap::<_, Vec<usize>>::new();
    for (i, l) in legs.iter_mut().enumerate() {
        let stock = stocks.get_mut(l.stock).unwrap();
        let remaining = match l.side {
            OrderSide::Buy => &mut stock.buys,
            OrderSide::Sell => &mut stock.sells,
        };
        let shares = i128::from(l.fill.shares);
        let intraday = shares.min(*remaining);
        *remaining -= intraday;
        let price = i128::from(l.fill.price_paise);
        let delivery = (shares - intraday) * price;
        match l.side {
            OrderSide::Buy => {
                l.basis.delivery_buy = delivery;
                l.basis.intraday_buy = intraday * price;
            }
            OrderSide::Sell => {
                l.basis.delivery_sell = delivery;
                l.basis.intraday_sell = intraday * price;
                if delivery > 0 {
                    let transaction = match tariff {
                        CashEquityTariff::Zerodha => None,
                        CashEquityTariff::Groww => Some(l.order),
                    };
                    debits.entry((l.stock, transaction)).or_default().push(i);
                }
            }
        }
        day.delivery_buy += l.basis.delivery_buy;
        day.delivery_sell += l.basis.delivery_sell;
        day.intraday_buy += l.basis.intraday_buy;
        day.intraday_sell += l.basis.intraday_sell;
    }
    ensure!(
        day.value() <= i128::from(i64::MAX),
        "Paper turnover overflow"
    );
    for indices in orders.values() {
        let weights = indices.iter().map(|&i| legs[i].basis.value());
        let intraday = indices
            .iter()
            .any(|&i| legs[i].basis.intraday_buy + legs[i].basis.intraday_sell > 0);
        let brokerage = tariff.brokerage(weights.clone().sum(), intraday);
        day.brokerage += brokerage;
        let parts = split(brokerage, weights)?;
        for (&i, part) in indices.iter().zip(parts) {
            legs[i].basis.brokerage = part;
        }
    }
    for indices in debits.values() {
        let weights = indices.iter().map(|&i| legs[i].basis.delivery_sell);
        let dp = tariff.delivery_dp_paise(weights.clone().sum());
        let parts = split(dp, weights)?;
        for (&i, part) in indices.iter().zip(parts) {
            legs[i].fill.charges_paise = i64::try_from(part)?;
        }
    }
    let fees = day.charges(tariff)?;
    let mut allocate = |amount: i64, weight: fn(Turnover) -> i128| -> anyhow::Result<()> {
        let weights = legs.iter().map(|l| weight(l.basis));
        let parts = split(amount.into(), weights)?;
        for (l, part) in legs.iter_mut().zip(parts) {
            l.fill.charges_paise += i64::try_from(part)?;
        }
        Ok(())
    };
    allocate(fees.brokerage_paise, |t| t.brokerage)?;
    allocate(fees.stt_paise, Turnover::stt_weight)?;
    allocate(fees.exchange_paise, Turnover::value)?;
    allocate(fees.ipft_paise.unwrap_or_default(), Turnover::value)?;
    allocate(fees.sebi_paise, Turnover::value)?;
    allocate(fees.gst_paise, Turnover::gst_weight)?;
    allocate(fees.stamp_duty_paise, Turnover::stamp)
}

#[cfg(test)]
mod tests {
    use super::super::{
        Execution, Fill, Order, OrderSide, OrderStatus, Start, Strategy, TopOfBook,
    };
    use super::*;

    fn sale(id: i64, shares: i64, price_paise: i64) -> StoredRun {
        let mut run = StoredRun::new(Start {
            tariff: Tariff::ZerodhaNseCashV1,
            strategy: Strategy::EntryOne,
            allocation_paise: 5_000_000,
            shares,
        });

        run.view.id = id;
        run.view.orders.push(Order {
            id: 1,
            side: OrderSide::Sell,
            status: OrderStatus::Filled,
            requested_shares: shares,
            filled_shares: shares,
            canceled_shares: 0,
            reserved_paise: 0,
            execution: Execution::default(),
            fills: vec![Fill {
                shares,
                price_paise,
                quote_time: "2026-04-01T05:00:00Z".parse().unwrap(),
                book: TopOfBook {
                    bid_paise: price_paise,
                    ask_paise: price_paise,
                    bid_shares: shares,
                    ask_shares: shares,
                },
                available_shares_before: shares,
                charges_paise: 0,
            }],
        });
        run
    }

    #[test]
    fn share_one_stock_debit_and_one_rounded_tax_across_strategies() -> anyhow::Result<()> {
        let mut runs = [sale(1, 1, 20_000), sale(2, 2, 20_000)];
        reconcile(&mut runs)?;
        // ₹600 sold: ₹1 STT, 2p exchange, 1534p DP. Rounded cumulative thirds.
        assert_eq!(runs[0].view.charges_paise, 545);
        assert_eq!(runs[1].view.charges_paise, 1091);
        runs.reverse();
        reconcile(&mut runs)?;
        assert_eq!(runs[0].view.orders[0].fills[0].charges_paise, 1091);
        Ok(())
    }

    #[test]
    fn fund_a_multi_share_buy_as_one_executed_order() -> anyhow::Result<()> {
        // ₹9,000 turnover: allow ₹9 STT, 135p stamp and up to 270p
        // Zerodha brokerage even on a partial square-off.
        assert_eq!(estimate(Tariff::None, 10, 90_000)?, 0);
        assert_eq!(estimate(Tariff::ZerodhaNseCashV1, 10, 90_000)?, 1_388);
        assert_eq!(estimate(Tariff::GrowwNseCashV1, 10, 90_000)?, 2_132);
        Ok(())
    }

    #[test]
    fn account_buyback_replaces_delivery_charges_and_reverses_dp() -> anyhow::Result<()> {
        let mut runs = [sale(1, 10, 50_000), sale(2, 10, 90_000)];
        runs[1].view.orders[0].side = OrderSide::Buy;
        reconcile(&mut runs[..1])?;
        assert_eq!(runs[0].view.charges_paise, 2053);
        reconcile(&mut runs)?;
        // rc12 ₹9,000/₹5,000 round trip, split across strategies.
        assert_eq!(runs[0].view.charges_paise + runs[1].view.charges_paise, 775);
        Ok(())
    }

    #[test]
    fn groww_waives_only_the_broker_dp_component_below_one_hundred_rupees() -> anyhow::Result<()> {
        for (price, total) in [(9_900, 706), (10_000, 2655)] {
            let mut runs = [sale(1, 1, price)];
            runs[0].view.tariff = Some(Tariff::GrowwNseCashV1);
            reconcile(&mut runs)?;
            assert_eq!(runs[0].view.charges_paise, total);
        }
        Ok(())
    }

    #[test]
    fn two_small_buys_can_cross_the_daily_stt_boundary() -> anyhow::Result<()> {
        let mut runs = [sale(1, 1, 30_000), sale(2, 1, 30_000)];
        for run in &mut runs {
            run.view.orders[0].side = OrderSide::Buy;
        }
        reconcile(&mut runs)?;
        assert_eq!(runs[0].view.charges_paise + runs[1].view.charges_paise, 111);
        for run in runs {
            assert!(run.view.charges_paise <= estimate(run.tariff()?, 1, 30_000)?);
        }
        Ok(())
    }
}
