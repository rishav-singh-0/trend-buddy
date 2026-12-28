"""Local Kite WebSocket fixture for NSE cash-equity paper sessions."""

import asyncio
import json
import os
import struct
from datetime import datetime, timedelta, timezone
from pathlib import Path

from websockets.exceptions import ConnectionClosed
from websockets.legacy.server import serve

SCENARIO = Path(os.environ.get('MOCK_SCENARIO', '/scenario'))


async def ticks(socket, tokens):
    market = timezone(timedelta(hours=5, minutes=30))
    while True:
        try:
            liquidity = int((SCENARIO / 'liquidity').read_text())
        except (OSError, ValueError):
            await socket.close(code=1011, reason='Invalid mock liquidity fixture')
            return
        if liquidity < 0:
            await socket.close(code=1011, reason='Simulated feed interruption')
            return
        if tokens:
            now = datetime.now(market)
            timestamp = int(now.timestamp())
            frame = bytearray(struct.pack('!H', len(tokens)))
            for token in sorted(tokens):
                packet = bytearray(184)
                struct.pack_into('!II', packet, 0, token, 10450)
                struct.pack_into('!I', packet, 60, timestamp)
                struct.pack_into('!IIH', packet, 64, liquidity, 10400, 1)
                struct.pack_into('!IIH', packet, 124, liquidity, 10500, 1)
                frame.extend(struct.pack('!H', len(packet)))
                frame.extend(packet)
            await socket.send(bytes(frame))
        else:
            await socket.send(b'\x00')
        await asyncio.sleep(0.25)


async def connection(socket):
    subscribed = set()
    full = set()
    sender = asyncio.create_task(ticks(socket, full))
    try:
        async for message in socket:
            command = json.loads(message)
            action, value = command['a'], command['v']
            if action == 'subscribe':
                subscribed.update(value)
            elif action == 'unsubscribe':
                subscribed.difference_update(value)
                full.difference_update(value)
            elif action == 'mode' and value[0] == 'full':
                full.update(subscribed.intersection(value[1]))
    except ConnectionClosed:
        pass
    finally:
        sender.cancel()
        await asyncio.gather(sender, return_exceptions=True)


async def main():
    host = os.environ.get('MOCK_TICKER_HOST', '127.0.0.1')
    async with serve(connection, host, 8100):
        await asyncio.Future()


if __name__ == '__main__':
    asyncio.run(main())
