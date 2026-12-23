fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_configured(
        env!("CARGO_PKG_NAME"),
        nifty50_additions::evaluate_configured,
    )
}
