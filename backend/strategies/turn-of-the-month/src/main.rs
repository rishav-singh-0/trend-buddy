fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_configured(
        env!("CARGO_PKG_NAME"),
        turn_of_the_month::evaluate_configured,
    )
}
