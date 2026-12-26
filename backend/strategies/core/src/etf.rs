use super::*;

#[derive(Deserialize)]
pub struct EtfOpen {
    price: f64,
    available_cash: f64,
    turnover: f64,
    // Conservative total fee reserve for this opening order.
    fee_reserve: f64,
    pub tradable: bool,
}

impl EtfOpen {
    pub fn new(
        price: f64,
        available_cash: f64,
        turnover: f64,
        fee_reserve: f64,
        tradable: bool,
    ) -> Self {
        Self {
            price,
            available_cash,
            turnover,
            fee_reserve,
            tradable,
        }
    }

    fn quantity(&self, turnover_cap: f64) -> u64 {
        if !self.tradable
            || !prices(&[self.price, self.turnover, self.available_cash])
            || !self.fee_reserve.is_finite()
            || self.fee_reserve < 0.0
        {
            return 0;
        }
        units(
            ((self.available_cash - self.fee_reserve).min(self.turnover * turnover_cap))
                / self.price,
        )
    }
}

pub const ETF: &str = "NIFTYBEES";

pub fn buy(open: &EtfOpen, score: f64, exit_at: Option<Execution>, turnover_cap: f64) -> Decision {
    let quantity = open.quantity(turnover_cap);
    if quantity == 0 {
        return hold("ETF opening unavailable or no affordable units");
    }
    let mut trade = Trade::new(
        vec![Leg {
            symbol: ETF.into(),
            side: Side::Buy,
            quantity,
        }],
        Execution::Now,
        score,
    );
    trade.exit_at = exit_at;
    enter(trade)
}
