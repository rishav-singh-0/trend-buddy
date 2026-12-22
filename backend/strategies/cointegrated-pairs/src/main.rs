fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(cointegrated_pairs::evaluate)
}
