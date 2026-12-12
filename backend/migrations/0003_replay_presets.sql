CREATE TABLE replay_presets (
    strategy text NOT NULL,
    name text NOT NULL CHECK (char_length(name) BETWEEN 1 AND 80 AND lower(name) <> 'defaults'),
    fast_period smallint NOT NULL CHECK (fast_period > 0),
    slow_period smallint NOT NULL CHECK (slow_period > fast_period AND slow_period <= 375)
);

CREATE UNIQUE INDEX replay_presets_strategy_name ON replay_presets (strategy, lower(name));
