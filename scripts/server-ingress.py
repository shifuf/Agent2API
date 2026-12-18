import asyncio
import json
import os
import pathlib
import sys

state_path = pathlib.Path(sys.argv[1])
socket_path = pathlib.Path(sys.argv[2])
state = json.loads(state_path.read_text())
available = None
active = 0
queued = 0
accepted = 0
failures = 0

def save_state():
    temporary = state_path.with_suffix('.part')
    temporary.write_text(json.dumps(state))
    temporary.chmod(0o600)
    os.replace(temporary, state_path)

async def relay(reader, writer):
    while True:
        data = await asyncio.wait_for(reader.read(65536), timeout=600)
        if not data:
            if writer.can_write_eof():
                writer.write_eof()
                await writer.drain()
            return
        writer.write(data)
        await writer.drain()

async def connection(reader, writer):
    global active, queued, accepted, failures
    accepted += 1
    counted_active = False
    counted_queued = False
    backend_writer = None
    try:
        if active + queued >= 512:
            failures += 1
            return
        queued += 1
        counted_queued = True
        await asyncio.wait_for(available.wait(), timeout=600)
        active += 1
        counted_active = True
        queued -= 1
        counted_queued = False
        backend_reader, backend_writer = await asyncio.wait_for(asyncio.open_connection(*state['backend'], limit=65536), timeout=10)
        await asyncio.gather(relay(reader, backend_writer), relay(backend_reader, writer))
    except (ConnectionError, asyncio.TimeoutError, OSError) as error:
        failures += 1
        print(json.dumps({'event': 'connection_error', 'kind': type(error).__name__}), flush=True)
    finally:
        if counted_active:
            active -= 1
        if counted_queued:
            queued -= 1
        if backend_writer is not None:
            backend_writer.close()
        writer.close()

async def control(reader, writer):
    try:
        request = json.loads(await asyncio.wait_for(reader.readline(), timeout=5))
        if 'paused' in request:
            state['paused'] = bool(request['paused'])
            available.clear() if state['paused'] else available.set()
        if 'backend' in request:
            assert not active, 'Drain the active backend before switching'
            host, port = request['backend']
            assert host == '127.0.0.1' or host.startswith('172.17.')
            assert isinstance(port, int) and 0 < port < 65536
            state['backend'] = [host, port]
        if request:
            save_state()
        writer.write(json.dumps({**state, 'active': active, 'queued': queued, 'accepted': accepted, 'failures': failures}).encode() + b'\n')
        await writer.drain()
    finally:
        writer.close()

async def main():
    global available
    available = asyncio.Event()
    if not state.get('paused', False):
        available.set()
    socket_path.unlink(missing_ok=True)
    tcp = await asyncio.start_server(connection, '127.0.0.1', int(sys.argv[3]) if len(sys.argv) > 3 else 13665, limit=65536)
    unix = await asyncio.start_unix_server(control, str(socket_path), limit=4096)
    socket_path.chmod(0o600)
    async with tcp, unix:
        await asyncio.gather(tcp.serve_forever(), unix.serve_forever())

asyncio.run(main())

