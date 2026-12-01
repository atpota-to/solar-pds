import sys, h11
MARK = b"GET /MARKER HTTP/1.1\r\nHost: m\r\n\r\n"
out = open(sys.argv[2], "w")
for line in open(sys.argv[1]):
    data = bytes.fromhex(line.strip())
    conn = h11.Connection(our_role=h11.SERVER, max_incomplete_event_size=64*1024)
    conn.receive_data(data)
    conn.receive_data(b"")
    res = []
    try:
        ev = conn.next_event()
        if isinstance(ev, h11.Request):
            body = 0
            seen_marker = False
            # which reader
            reader = type(conn._reader).__name__ if conn._reader is not None else "None"
            ka = conn.their_state
            try:
                while True:
                    e2 = conn.next_event()
                    if isinstance(e2, h11.Data):
                        body += len(e2.data)
                    elif isinstance(e2, h11.EndOfMessage):
                        break
                    else:
                        break
                framing = "none" if body == 0 and reader in ("None",) else "%s:%d" % (reader, body)
            except h11.RemoteProtocolError as e:
                framing = "%s:err" % reader
            keep = "close" if conn.their_state is h11.MUST_CLOSE or not ev.http_version == b"1.1" else "ka"
            # h11 keep-alive determination
            from h11._connection import _keep_alive
            keep = "ka" if _keep_alive(ev) else "close"
            res = ["ok", ev.method.decode("latin1"), ev.target.decode("latin1").encode("unicode_escape").decode(), ev.http_version.decode(), keep, framing]
        elif ev is h11.NEED_DATA or isinstance(ev, h11.ConnectionClosed):
            res = ["incomplete"]
        else:
            res = ["other", type(ev).__name__]
    except h11.RemoteProtocolError as e:
        res = ["err", str(e)[:60].replace("\t", " ").replace("\n", " ")]
    out.write("\t".join(res) + "\n")
