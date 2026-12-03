#!/usr/bin/env python3
# This software is in the public domain under CC0 1.0 Universal plus a Grant of Patent License.
"""A TCP relay that can lose the server's answers (plans/Mobile-Desktop-Exit-Checks.md MD5 check 1, "a relay between the
app and the server that lets a request through and drops its answer"), for scripts/android-md6.py:

    python3 -P android_drop_relay.py LISTEN_PORT TARGET_PORT MODE_FILE

It listens on 127.0.0.1:LISTEN_PORT (the app reaches it through `adb reverse`) and relays each connection to
127.0.0.1:TARGET_PORT. MODE_FILE holds the mode, read for every chunk: `pass` relays both ways; `drop` relays the
request to the server and throws its answer away (the connection then stays open with nothing coming back, as a lost
answer looks to the app, until the app gives up on it); `drop-posts` drops only the answers of POST requests (the sends
and changes), so the pages still load; `cut` closes every connection, new and open. Each connection's
bytes each way and the answers dropped are logged on standard output.
"""
import asyncio
import sys

LISTEN, TARGET, MODE_FILE = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
open_writers = set()


def mode():
    try:
        with open(MODE_FILE) as f:
            return f.read().strip() or "pass"
    except OSError:
        return "pass"


async def pipe(reader, writer, name, answers, last):
    """One direction of a connection. `last` is the connection's last request line, which the request side notes and
    the answer side reads (`drop-posts` drops the answer of a POST only)."""
    dropped = 0
    try:
        while True:
            data = await reader.read(65536)
            if not data:
                break
            now = mode()
            if now == "cut":
                break
            if not answers and data[:8].split(b" ")[0] in (b"GET", b"POST", b"PUT", b"DELETE", b"HEAD", b"PATCH", b"OPTIONS"):
                last["method"] = data[:8].split(b" ")[0].decode()
            if answers and (now == "drop" or (now == "drop-posts" and last.get("method") == "POST")):
                dropped += len(data)
                print(f"{name}: dropped {len(data)} bytes of the answer ({data[:60]!r})", flush=True)
                continue
            writer.write(data)
            await writer.drain()
    except (ConnectionError, OSError):
        pass
    finally:
        try:
            writer.close()
        except Exception:  # noqa: BLE001 - already closed
            pass
    return dropped


async def handle(client_reader, client_writer):
    if mode() == "cut":
        client_writer.close()
        return
    try:
        server_reader, server_writer = await asyncio.open_connection("127.0.0.1", TARGET)
    except OSError:
        client_writer.close()
        return
    peer = client_writer.get_extra_info("peername")
    name = f"{peer[1] if peer else '?'}"
    open_writers.update((client_writer, server_writer))
    last = {}
    await asyncio.gather(pipe(client_reader, server_writer, name + " request", False, last),
                         pipe(server_reader, client_writer, name + " answer", True, last))
    open_writers.discard(client_writer)
    open_writers.discard(server_writer)


async def watch_cut():
    while True:
        await asyncio.sleep(0.5)
        if mode() == "cut" and open_writers:
            for writer in list(open_writers):
                writer.close()
            open_writers.clear()
            print("cut: every open connection closed", flush=True)


async def main():
    server = await asyncio.start_server(handle, "127.0.0.1", LISTEN)
    print(f"relay 127.0.0.1:{LISTEN} -> 127.0.0.1:{TARGET}, mode file {MODE_FILE}", flush=True)
    asyncio.get_running_loop().create_task(watch_cut())
    async with server:
        await server.serve_forever()


asyncio.run(main())
