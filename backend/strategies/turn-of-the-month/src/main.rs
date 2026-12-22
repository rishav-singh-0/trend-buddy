fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(turn_of_the_month::evaluate)
}
