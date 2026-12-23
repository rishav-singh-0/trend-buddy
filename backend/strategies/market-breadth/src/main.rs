fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_configured(
        env!("CARGO_PKG_NAME"),
        market_breadth::evaluate_configured,
    )
}
