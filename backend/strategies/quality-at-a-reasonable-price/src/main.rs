fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_configured(
        env!("CARGO_PKG_NAME"),
        quality_at_a_reasonable_price::evaluate_configured,
    )
}
