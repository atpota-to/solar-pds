"""Is a reader that never stalls, and keeps well above the documented floor
of 64 KiB per `write` (30 s: 2.2 kB/s), ever cut off?

One client asks for the 32 MB export and reads it at RATE bytes/s with the
kernel's default buffers. The server's side of the connection is watched in
/proc/net/tcp: the moment it leaves ESTABLISHED, the server has given up
(the client may go on reading what was already buffered for minutes).

usage: probe_steady_reader.py PORT RATE SECONDS [rcvbuf]
"""
import socket, sys, time, threading

PORT = int(sys.argv[1])
RATE = float(sys.argv[2])
LIMIT = float(sys.argv[3])
RCVBUF = int(sys.argv[4]) if len(sys.argv) > 4 else 0
B = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"
STATES = {"01": "ESTABLISHED", "04": "FIN_WAIT1", "05": "FIN_WAIT2", "06": "TIME_WAIT",
          "07": "CLOSE", "08": "CLOSE_WAIT", "09": "LAST_ACK", "0B": "CLOSING"}


def server_side(client_port):
    """State of the server's socket for this connection, and its send queue."""
    want_local = "%04X" % PORT
    want_remote = "%04X" % client_port
    for line in open("/proc/net/tcp").read().splitlines()[1:]:
        f = line.split()
        if f[1].endswith(":" + want_local) and f[2].endswith(":" + want_remote):
            tx = int(f[4].split(":")[0], 16)
            return STATES.get(f[3], f[3]), tx
    return "gone", 0


s = socket.socket()
if RCVBUF:
    s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, RCVBUF)
s.connect(("127.0.0.1", PORT))
port = s.getsockname()[1]
s.sendall(f"GET /xrpc/com.atproto.sync.getRepo?did={B} HTTP/1.1\r\nHost: a\r\n\r\n".encode())
s.settimeout(60)
t0 = time.time()
taken = 0
ended_at = None
last_report = 0
print("reading at %.0f B/s, %.0fx the floor of 65536 B per 30 s" % (RATE, RATE / (65536 / 30)), flush=True)
while time.time() - t0 < LIMIT:
    b = s.recv(4096)
    if not b:
        print("[%6.1fs] end of the connection after %d bytes" % (time.time() - t0, taken), flush=True)
        break
    taken += len(b)
    due = t0 + taken / RATE
    if due > time.time():
        time.sleep(due - time.time())
    state, queued = server_side(port)
    if ended_at is None and state != "ESTABLISHED":
        ended_at = time.time() - t0
        print("[%6.1fs] the server's side is now %s; the client had taken %d bytes, never once falling behind %.0f B/s"
              % (ended_at, state, taken, RATE), flush=True)
    if time.time() - last_report > 10:
        last_report = time.time()
        print("[%6.1fs] taken %d, server side %s, its send queue %d bytes" % (time.time() - t0, taken, state, queued), flush=True)
if ended_at is None:
    print("[%6.1fs] still served: %d bytes taken" % (time.time() - t0, taken), flush=True)
