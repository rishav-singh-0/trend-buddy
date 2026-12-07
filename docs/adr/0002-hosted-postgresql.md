# Use managed PostgreSQL for hosted replay

Trend Buddy deploys one Docker web service on Render and uses managed Render Postgres through a private connection. PostgreSQL preserves candle revisions and committed replay progress across container replacements without tying deployment to a mounted database file. The Rust app owns migrations and storage through SQLx, and the local Python importer hands off candle snapshot JSON.
