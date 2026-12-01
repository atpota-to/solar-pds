#!/usr/bin/env python3
"""Generates a corpus of tricky request heads, one hex string per line."""
import random, sys, itertools
random.seed(20261201)
MARK = b"GET /MARKER HTTP/1.1\r\nHost: m\r\n\r\n"
cases = []
def add(b):
    cases.append(bytes(b))

def req(line=b"GET /p?q=1 HTTP/1.1", headers=(b"Host: a",), eol=b"\r\n", end=None):
    out = line + eol
    for h in headers:
        out += h + eol
    out += (eol if end is None else end)
    return out

# --- hand-written
lines = [b"GET /p HTTP/1.1", b"GET  /p HTTP/1.1", b"GET /p  HTTP/1.1", b"GET\t/p HTTP/1.1", b"GET /p\tHTTP/1.1",
 b" GET /p HTTP/1.1", b"GET /p HTTP/1.1 ", b"GET /p HTTP/1.0", b"GET /p HTTP/1.10", b"GET /p HTTP/01.1", b"GET /p http/1.1",
 b"GET /p HTTP/2.0", b"GET /p HTTP/0.9", b"GET /p", b"GET /p HTTP/1.1.1", b"GET /p HTTP/1,1", b"GET /p HTTP/1.", b"GET /p HTTP/1",
 b"GET http://a/p HTTP/1.1", b"GET //a/p HTTP/1.1", b"GET a:80 HTTP/1.1", b"CONNECT a:80 HTTP/1.1", b"OPTIONS * HTTP/1.1", b"GET * HTTP/1.1",
 b"get /p HTTP/1.1", b"G@T /p HTTP/1.1", b"G(T /p HTTP/1.1", b" /p HTTP/1.1", b"GET /p#f HTTP/1.1", b"GET /p q HTTP/1.1",
 b"GET /\xc3\xa9 HTTP/1.1", b"GET /\xff HTTP/1.1", b"GET /\x00 HTTP/1.1", b"GET /\x7f HTTP/1.1", b"GET /\x0b HTTP/1.1", b"GET /a\rb HTTP/1.1",
 b"GET /p?a=\"<>\\^`{|} HTTP/1.1", b"POST /p HTTP/1.1", b"HEAD /p HTTP/1.1", b"PRI * HTTP/2.0", b"GET / HTTP/1.1\r", b"GET /p HTTP/1.1\x00",
 b"GET /p\x00 HTTP/1.1", b"M-SEARCH /p HTTP/1.1", b"GET ? HTTP/1.1", b"GET /?a b HTTP/1.1", b"GET\x0b/p HTTP/1.1", b"GET /p\x0cHTTP/1.1",
]
hdrsets = [
 [b"Host: a"], [], [b"Host: a", b"Host: a"], [b"Host: a", b"Host: b"], [b"Host:"], [b"Host: a:80"], [b"Host: a b"], [b"host: a"], [b"HOST:a"],
 [b"Host: a", b"Connection: close"], [b"Host: a", b"Connection: keep-alive"], [b"Host: a", b"Connection: Close"],
 [b"Host: a", b"Connection: keep-alive, close"], [b"Host: a", b"Connection: close, keep-alive"], [b"Host: a", b"Connection: xclose"],
 [b"Host: a", b"Connection: close;x"], [b"Host: a", b"Connection: \"close\""], [b"Host: a", b"Connection: keep-alive", b"Connection: close"],
 [b"Host: a", b"Connection:close"], [b"Host: a", b"Connection: upgrade", b"Upgrade: h2c", b"HTTP2-Settings: AAMAAABkAAQCAAAAAAIAAAAA"],
 [b"Host: a", b"Connection: upgrade", b"Upgrade: websocket"], [b"Host: a", b"Proxy-Connection: close"],
 [b"Host: a", b"Expect: 100-continue"], [b"Host: a", b"Expect: 100-continue", b"Content-Length: 5"], [b"Host: a", b"Expect: other"],
]
cl_values = [b"5", b"0", b"05", b"+5", b"-5", b"5 ", b" 5", b"\t5", b"5\t", b"5,5", b"5, 5", b"5,6", b"0x5", b"5.0", b"", b" ", b"5 5", b"5a", b"a5",
 b"99999999999999999999", b"18446744073709551616", b"18446744073709551615", b"9223372036854775808", b"00000000000000000000005", b"5\x0b", b"\x0b5", b"5\x00", b"\"5\"", b"5;q=1", b"1e1", b"0,0", b"0, 0", b"00", b"\xef\xbc\x95", b"5\xa0", b"\xa05", b"5\x85", b"\xc2\xa05", b"5\xc2\xa0", b"\xc2\x855"]
te_values = [b"chunked", b"Chunked", b"CHUNKED", b"chunked ", b" chunked", b"\tchunked", b"chunked\t", b"xchunked", b"chunkedx", b"chunked, identity", b"identity, chunked",
 b"identity", b"gzip, chunked", b"gzip", b"chunked;q=1", b"\"chunked\"", b"chunked\x0b", b"\x0bchunked", b"\x0cchunked", b"chunked\x0c", b"chunked,", b",chunked", b", chunked", b"chunked ,",
 b"chunked, chunked", b"", b"chunk", b"chunked\x00", b"\x00chunked", b"ch\xc5\xbfnked", b"chun\xe2\x84\xaaed", b"deflate", b"x-chunked", b"chunked\xa0", b"\xa0chunked", b"chunked\x85", b"\xc2\xa0chunked", b"chunked\xc2\xa0", b"\xc2\x85chunked", b"\xe3\x80\x80chunked", b"chunked\xe2\x80\xa8", b"\xff chunked", b"chunked \xff"]
cl_names = [b"Content-Length", b"content-length", b"CONTENT-LENGTH", b"Content-Length ", b"Content-Length\t", b" Content-Length", b"\tContent-Length", b"Content_Length",
 b"Content-Length\x00", b"\x00Content-Length", b"Content-Length\x0b", b"\x0bContent-Length", b"Content-Length\xff", b"Content\xadLength", b"X: y\rContent-Length", b"X: y\nContent-Length", b"Content-Length:", b"Content\tLength", b"Content-Len\xc4\xa3th"]
te_names = [n.replace(b"Content-Length", b"Transfer-Encoding").replace(b"content-length", b"transfer-encoding").replace(b"CONTENT-LENGTH", b"TRANSFER-ENCODING").replace(b"Content_Length", b"Transfer_Encoding").replace(b"Content\xadLength", b"Transfer\xadEncoding").replace(b"Content\tLength", b"Transfer\tEncoding").replace(b"Content-Len\xc4\xa3th", b"Tran\xc5\xbffer-Encoding") for n in cl_names]

for l in lines:
    for hs in hdrsets[:6]:
        add(req(l, hs))
for hs in hdrsets:
    for l in (b"GET /p HTTP/1.1", b"GET /p HTTP/1.0", b"POST /p HTTP/1.1"):
        add(req(l, hs))
for method, ver in itertools.product((b"GET", b"POST", b"HEAD", b"OPTIONS"), (b"1.1", b"1.0")):
    l = method + b" /p HTTP/" + ver
    for v in cl_values:
        for n in cl_names[:3]:
            add(req(l, [b"Host: a", n + b": " + v]))
        add(req(l, [b"Host: a", b"Content-Length:" + v]))
    for v in te_values:
        for n in te_names[:3]:
            add(req(l, [b"Host: a", n + b": " + v]))
        add(req(l, [b"Host: a", b"Transfer-Encoding:" + v]))
        add(req(l, [b"Host: a", b"Transfer-Encoding: " + v, b"Content-Length: 5"]))
        add(req(l, [b"Host: a", b"Content-Length: 5", b"Transfer-Encoding: " + v]))
        add(req(l, [b"Host: a", b"Transfer-Encoding: " + v, b"Transfer-Encoding: chunked"]))
        add(req(l, [b"Host: a", b"Transfer-Encoding: chunked", b"Transfer-Encoding: " + v]))
    for n in cl_names:
        add(req(l, [b"Host: a", n + b": 5"]))
        add(req(l, [b"Host: a", n + b":5"]))
    for n in te_names:
        add(req(l, [b"Host: a", n + b": chunked"]))
    for a, b in itertools.product(cl_values[:8], repeat=2):
        add(req(l, [b"Host: a", b"Content-Length: " + a, b"Content-Length: " + b]))
    # obs-fold
    add(req(l, [b"Host: a", b"Content-Length:", b" 5"]))
    add(req(l, [b"Host: a", b"X: y", b" Content-Length: 5"]))
    add(req(l, [b"Host: a", b"X: y", b"\tTransfer-Encoding: chunked"]))
    add(req(l, [b"Host: a", b"Transfer-Encoding:", b" chunked"]))
    add(req(l, [b"Host: a", b"Transfer-Encoding: chun", b" ked"]))
    add(req(l, [b" Host: a", b"Content-Length: 5"]))
    add(req(l, [b"Host: a", b"X", b"Content-Length: 5"]))
    add(req(l, [b"Host: a", b": y", b"Content-Length: 5"]))
    add(req(l, [b"Host: a", b"X: \xff", b"Content-Length: 5"]))
    add(req(l, [b"Host: a", b"X: \x00", b"Content-Length: 5"]))
    add(req(l, [b"Host: a", b"X: a\x0bb", b"Content-Length: 5"]))

# line-ending variants
base_sets = [[b"Host: a"], [b"Host: a", b"Content-Length: 5"], [b"Host: a", b"Transfer-Encoding: chunked"], [b"Host: a", b"X: y", b"Content-Length: 5"]]
for hs in base_sets:
    for l in (b"GET /p HTTP/1.1", b"POST /p HTTP/1.1"):
        for eol in (b"\n", b"\r", b"\n\r", b"\r\r\n", b"\r\n\n", b"\r\n"):
            for end in (None, b"\n", b"\r\n", b"\r", b"\n\r\n", b"\r\n\r\n", b"\n\n"):
                add(req(l, hs, eol=eol, end=end))
        # mixed: one header line ends differently
        for i in range(len(hs) + 1):
            for odd in (b"\n", b"\r", b"\n\r", b"\r\r\n", b"\x0b\r\n", b"\x00\r\n", b" \r\n", b"\t\r\n"):
                parts = [l] + list(hs)
                out = b""
                for j, p in enumerate(parts):
                    out += p + (odd if j == i else b"\r\n")
                out += b"\r\n"
                add(out)
# leading junk
for pre in (b"\r\n", b"\n", b"\r\n\r\n", b"\r\n" * 10, b" ", b"\t", b"\r", b"\x00", b"\n\r\n", b"\r\n ", b"\r\n\n"):
    for hs in base_sets[:3]:
        add(pre + req(b"GET /p HTTP/1.1", hs))
# many headers
for n in (63, 64, 65, 100):
    add(req(b"GET /p HTTP/1.1", [b"Host: a"] + [b"X-%d: v" % i for i in range(n - 1)]))
    add(req(b"GET /p HTTP/1.1", [b"Host: a"] + [b"X-%d: v" % i for i in range(n - 2)] + [b"Content-Length: 5"]))

# --- mutation fuzz
seeds = [
  b"GET /p?q=1 HTTP/1.1\r\nHost: a\r\nContent-Length: 5\r\n\r\n",
  b"POST /p HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\n\r\n",
  b"GET /p HTTP/1.1\r\nHost: a\r\nX-A: b\r\nContent-Length: 5\r\nConnection: keep-alive\r\n\r\n",
  b"POST /p HTTP/1.0\r\nContent-Length: 5\r\n\r\n",
  b"GET /p HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nContent-Length: 5\r\n\r\n",
  b"GET /p HTTP/1.1\r\nHost: a\r\n\r\n",
]
interesting = [b"\r", b"\n", b"\r\n", b" ", b"\t", b"\x00", b"\x0b", b"\x0c", b":", b",", b";", b"\x7f", b"\x80", b"\xff", b"\xc2\xa0", b"\x1c", b"\x1f", b"\x85", b"0", b"+", b"-", b"\"", b"\\"]
for s in seeds:
    # every position x every interesting insert
    for i in range(len(s) + 1):
        for ins in interesting:
            add(s[:i] + ins + s[i:])
    # every position: delete one byte
    for i in range(len(s)):
        add(s[:i] + s[i+1:])
    # every position: replace by interesting single bytes
    for i in range(len(s)):
        for ins in (b"\r", b"\n", b" ", b"\t", b"\x00", b"\x0b", b"\xff"):
            add(s[:i] + ins + s[i+1:])
    # double random mutations
    for _ in range(3000):
        b = bytearray(s)
        for _ in range(random.randint(2, 3)):
            i = random.randint(0, len(b))
            op = random.random()
            if op < 0.6:
                b[i:i] = random.choice(interesting)
            elif op < 0.8 and i < len(b):
                del b[i]
            elif i < len(b):
                b[i] = random.choice(b"\r\n \t\x00\x0b\xff:,")
        add(bytes(b))

seen = set(); out = []
for c in cases:
    if c not in seen:
        seen.add(c); out.append(c)
with open(sys.argv[1], "w") as f:
    for c in out:
        f.write((c + MARK).hex() + "\n")
print(len(out), "cases", file=sys.stderr)
