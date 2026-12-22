fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(quality_at_a_reasonable_price::evaluate)
}
