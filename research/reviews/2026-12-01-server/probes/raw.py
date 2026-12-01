#!/usr/bin/env python3
"""Sends raw bytes to the server and prints exactly what comes back."""
import socket, sys, time
def raw(data, port=25830, timeout=3.0, half_close=False, show=4000):
    s = socket.create_connection(("127.0.0.1", port))
    s.settimeout(timeout)
    s.sendall(data)
    if half_close:
        s.shutdown(socket.SHUT_WR)
    out = b""
    t0 = time.time()
    end = "timeout"
    try:
        while True:
            b = s.recv(65536)
            if not b:
                end = "eof"; break
            out += b
    except socket.timeout:
        end = "timeout(still open)"
    except ConnectionResetError:
        end = "reset"
    s.close()
    return out, end, time.time() - t0
if __name__ == "__main__":
    data = sys.argv[1].encode().decode("unicode_escape").encode("latin1")
    out, end, dt = raw(data)
    print(">>>", repr(data))
    print("<<<", repr(out[:4000]), "...[%d bytes]" % len(out) if len(out) > 4000 else "")
    print("--- connection:", end, "after %.2fs" % dt)
