# Compile Rust strategies into the replay worker

Trend Buddy builds trader-written Rust strategies with Cargo and runs several in one simulated account. Axum launches the compiled worker as a child process so a replay crash can leave the dashboard and committed history available. The native strategy interface is now confirmed by [ADR 0012](0012-native-nautilus-first.md).

This supersedes [the mixed-language strategy decision](0001-native-nautilustrader-strategies.md).
