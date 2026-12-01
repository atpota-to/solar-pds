"""How long one connection can be kept, by various slow tricks (port 25830, default limits)."""
import socket, time, threading
PORT = 25830
results = {}
def run(name, fn):
    t0 = time.time()
    try:
        r = fn(t0)
    except Exception as e:
        r = "EXC %r" % e
    results[name] = (time.time() - t0, r)
    print("%-38s held %6.1fs -> %s" % (name, time.time() - t0, r), flush=True)

def wait_close(s, t0, limit=200):
    s.settimeout(limit)
    out = b""
    try:
        while True:
            b = s.recv(4096)
            if not b: break
            out += b
    except socket.timeout:
        return "STILL OPEN after %ds; got %r" % (limit, out[:60])
    except ConnectionResetError:
        return "reset; got %r" % out[:60]
    return "closed; got %r" % out.split(b"\r\n")[0]

def silent(t0):
    s = socket.create_connection(("127.0.0.1", PORT)); return wait_close(s, t0)
def one_byte(t0):
    s = socket.create_connection(("127.0.0.1", PORT)); s.sendall(b"G"); return wait_close(s, t0)
def drip(data, gap):
    def f(t0):
        s = socket.create_connection(("127.0.0.1", PORT))
        s.settimeout(0.001)
        out = b""
        for i in range(100000):
            try:
                s.sendall(data[i % len(data):i % len(data) + 1])
            except Exception as e:
                return "send failed (%r) after %d bytes; got %r" % (e, i, out.split(b"\r\n")[0])
            t_end = time.time() + gap
            while time.time() < t_end:
                try:
                    b = s.recv(4096)
                    if not b:
                        return "closed after %d bytes sent; got %r" % (i + 1, out.split(b"\r\n")[0])
                    out += b
                except socket.timeout:
                    pass
                except ConnectionResetError:
                    return "reset after %d bytes; got %r" % (i + 1, out.split(b"\r\n")[0])
        return "?"
    return f
def idle_then_drip(t0):
    # sit silent for just under the idle limit, then start a head and drip it
    s = socket.create_connection(("127.0.0.1", PORT))
    time.sleep(118)
    s.sendall(b"G")
    return wait_close(s, t0)
def crlf_after_request(t0):
    # a complete request, then a stray CRLF as some old clients send
    s = socket.create_connection(("127.0.0.1", PORT))
    s.sendall(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\n\r\n\r\n")
    s.settimeout(5); first = s.recv(4096)
    return wait_close(s, t0)
ths = [threading.Thread(target=run, args=a) for a in [
    ("silent", silent), ("one byte then silence", one_byte),
    ("head, 1 byte/s", drip(b"GET /xrpc/_health HTTP/1.1\r\nHost: a\r\nX: " + b"y" * 1000, 1.0)),
    ("CRLF, 1 byte/s", drip(b"\r\n", 1.0)),
    ("silent 118s, then one byte", idle_then_drip),
    ("request + stray CRLF, then silence", crlf_after_request),
]]
for t in ths: t.start()
for t in ths: t.join()
