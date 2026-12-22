fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(post_earnings_drift::evaluate)
}
