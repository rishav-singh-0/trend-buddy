# Compile Rust strategies into the replay worker

The first release builds trader-written Rust strategies with Cargo and runs several in one simulated account. Axum launches the compiled worker as a child process so a replay crash can leave the dashboard and committed history available. Native NautilusTrader strategy APIs remain the candidate, with adoption conditional on the replay fixtures.

This supersedes [the mixed-language strategy decision](0001-native-nautilustrader-strategies.md).
