fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(nifty50_additions::evaluate)
}
