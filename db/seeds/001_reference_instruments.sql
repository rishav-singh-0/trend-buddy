INSERT INTO instruments (id, symbol, venue, asset_class, base_currency, quote_currency, tick_size, lot_size)
VALUES ('NSE:SBIN', 'SBIN', 'NSE', 'equity', 'INR', 'INR', '0.05', '1')
ON CONFLICT (id) DO NOTHING;
