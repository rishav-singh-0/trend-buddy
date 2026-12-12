ALTER TABLE workspace_example
    ADD COLUMN end_session_date date CHECK (end_session_date > session_date);
