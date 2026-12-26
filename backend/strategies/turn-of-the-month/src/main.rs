fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::settings::run_definition(
        &turn_of_the_month::DEFINITION,
        turn_of_the_month::evaluate_configured,
    )
}
