fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1).as_deref() {
        None => trend_buddy_strategy_core::settings::run_definition(
            &opening_range_breakout::DEFINITION,
            opening_range_breakout::evaluate_configured,
        ),
        Some("--exit") => {
            trend_buddy_strategy_core::run(trend_buddy_strategy_core::intraday::manage)
        }
        Some(_) => Err("expected no arguments or --exit".into()),
    }
}
