fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_configured(
        env!("CARGO_PKG_NAME"),
        risk_adjusted_momentum::evaluate_configured,
    )
}
