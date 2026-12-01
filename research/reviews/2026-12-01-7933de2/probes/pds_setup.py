"""Shared by the probes: a store with one account, writer.test, an app
password, and the release server running on it. Plain Python, no packages."""
import json
import os
import socket
import subprocess
import time

DID = "did:plc:probeprobeprobeprobe2222"
HANDLE = "writer.test"


def setup(binary, scratch, name):
    os.makedirs(scratch, exist_ok=True)
    store = os.path.join(scratch, name + ".db")
    for suffix in ("", "-wal", "-shm"):
        try:
            os.remove(store + suffix)
        except FileNotFoundError:
            pass
    out = subprocess.run([binary, "create-account", store, DID], check=True,
                         capture_output=True, text=True).stdout
    key = next(l.split()[2] for l in out.splitlines() if l.startswith("signing key"))
    doc = {"id": DID, "alsoKnownAs": ["at://" + HANDLE],
           "verificationMethod": [{"id": DID + "#atproto", "type": "Multikey",
                                   "controller": DID,
                                   "publicKeyMultibase": key[len("did:key:"):]}]}
    doc_path = os.path.join(scratch, name + "-doc.json")
    with open(doc_path, "w") as f:
        json.dump(doc, f)
    subprocess.run([binary, "identity", store, doc_path], check=True, capture_output=True)
    out = subprocess.run([binary, "app-password", store, DID, "create", "probe"],
                         check=True, capture_output=True, text=True).stdout
    password = next(l.split(": ")[1] for l in out.splitlines() if l.startswith("app password"))
    return store, password


def serve(binary, store, extra=()):
    proc = subprocess.Popen([binary, "serve", store, "--hostname", "pds.test",
                             "--listen", "127.0.0.1:0", *extra],
                            stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    address = proc.stdout.readline().decode().split()[-1]
    host, port = address.rsplit(":", 1)
    return proc, (host, int(port))


def read_reply(sock, pending=b""):
    while b"\r\n\r\n" not in pending:
        piece = sock.recv(65536)
        if not piece:
            return None, pending
        pending += piece
    head, pending = pending.split(b"\r\n\r\n", 1)
    lines = head.decode().split("\r\n")
    status = int(lines[0][9:12])
    headers = {l.split(": ", 1)[0].lower(): l.split(": ", 1)[1] for l in lines[1:]}
    length = int(headers.get("content-length", "0"))
    while len(pending) < length:
        piece = sock.recv(65536)
        if not piece:
            return None, pending
        pending += piece
    return (status, headers, pending[:length]), pending[length:]


def call(address, method, nsid, token=None, body=None, timeout=20):
    data = b"" if body is None else json.dumps(body).encode()
    auth = f"Authorization: Bearer {token}\r\n" if token else ""
    with socket.create_connection(address, timeout=timeout) as s:
        s.sendall(f"{method} /xrpc/{nsid} HTTP/1.1\r\nHost: pds.test\r\n{auth}"
                  f"Content-Type: application/json\r\nContent-Length: {len(data)}\r\n\r\n"
                  .encode() + data)
        reply, _ = read_reply(s)
        return reply


def sign_in(address, password):
    status, _, body = call(address, "POST", "com.atproto.server.createSession",
                           body={"identifier": HANDLE, "password": password})
    assert status == 200, body
    return json.loads(body)
