fn main() -> Result<(), Box<dyn std::error::Error>> {
    trend_buddy_strategy_core::run(risk_adjusted_momentum::evaluate)
}
