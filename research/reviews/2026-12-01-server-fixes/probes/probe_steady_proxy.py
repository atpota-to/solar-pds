"""The same as probe_steady_reader.py, but through a reverse proxy: one
client reads the 32 MB export from the proxy at RATE bytes/s, and the
server's own socket (local port SERVER_PORT, the one holding the export's
send queue) is watched in /proc/net/tcp.

usage: probe_steady_proxy.py PROXY_PORT SERVER_PORT RATE SECONDS
"""
import socket, sys, time

PROXY = int(sys.argv[1])
SERVER = int(sys.argv[2])
RATE = float(sys.argv[3])
LIMIT = float(sys.argv[4])
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
STATES = {"01": "ESTABLISHED", "04": "FIN_WAIT1", "05": "FIN_WAIT2", "06": "TIME_WAIT",
          "07": "CLOSE", "08": "CLOSE_WAIT", "09": "LAST_ACK", "0B": "CLOSING", "0A": "LISTEN"}


def server_sockets():
    """(state, send queue) of every server-side socket on SERVER that is
    sending something."""
    want = ":%04X" % SERVER
    out = []
    for line in open("/proc/net/tcp").read().splitlines()[1:]:
        f = line.split()
        if f[1].endswith(want) and f[3] != "0A":
            tx = int(f[4].split(":")[0], 16)
            out.append((STATES.get(f[3], f[3]), tx))
    return out


s = socket.create_connection(("127.0.0.1", PROXY))
s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
s.settimeout(60)
t0 = time.time()
taken = 0
seen = None
last = 0
print("through the proxy, reading at %.0f B/s, %.0fx the floor of 65536 B per 30 s" % (RATE, RATE / (65536 / 30)), flush=True)
while time.time() - t0 < LIMIT:
    b = s.recv(16384)
    if not b:
        print("[%6.1fs] end of the connection after %d bytes" % (time.time() - t0, taken), flush=True)
        break
    taken += len(b)
    due = t0 + taken / RATE
    if due > time.time():
        time.sleep(due - time.time())
    socks = [x for x in server_sockets() if x[1] > 0 or x[0] != "ESTABLISHED"]
    state = ",".join(sorted(set(x[0] for x in socks))) or "nothing queued"
    if state != seen:
        print("[%6.1fs] taken %d; the server's sockets: %s" % (time.time() - t0, taken, socks), flush=True)
        seen = state
    if time.time() - last > 15:
        last = time.time()
        print("[%6.1fs] taken %d; the server's sockets: %s" % (time.time() - t0, taken, socks), flush=True)
print("[%6.1fs] done reading slowly: %d bytes taken" % (time.time() - t0, taken), flush=True)
if len(sys.argv) > 5:
    # Then everything else as fast as it comes: does the export end whole?
    tail = b""
    s.settimeout(10)
    try:
        while True:
            b = s.recv(1 << 20)
            if not b:
                how = "the proxy closed the connection"
                break
            taken += len(b)
            tail = (tail + b)[-7:]
    except Exception as e:
        how = "%s" % type(e).__name__
    print("[%6.1fs] then %s after %d bytes in all; ends with the last chunk: %s"
          % (time.time() - t0, how, taken, tail == b"\r\n0\r\n\r\n"), flush=True)
