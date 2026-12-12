CREATE TABLE workspace_example (
    singleton boolean PRIMARY KEY DEFAULT true CHECK (singleton),
    strategy text NOT NULL,
    symbol text NOT NULL,
    revision bytea NOT NULL CHECK (octet_length(revision) = 32),
    session_date date NOT NULL
);

