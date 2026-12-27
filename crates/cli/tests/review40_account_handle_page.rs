//! Review of how `create-account --handle` finds out whom a handle leads to, at 08e9473,
//! where it leads to somebody by its page, `https://<handle>/.well-known/atproto-did`, and
//! this program cannot ask for that page though others can.
//!
//! docs/identity.md has it that a run says so where it cannot find out. It does not in two
//! cases that people have: a web server that speaks TLS 1.2 and nothing newer, since this
//! program speaks 1.3 alone; and one on the same home network as this server, whose private
//! address the home's own name server gives for the name. (By reading, the same goes for one
//! at home that has a public IPv6 address next to this server's. The machine that this was
//! written on has no IPv6 to try it with.)
//! `Internet::page` in crates/cli/src/creating/led.rs takes `Error::Connect` and
//! `Error::NotPublic` for "there is nobody to ask, for others no more than for this program".
//! But crates/fetch says `Connect` of every handshake that fails too, and `NotPublic` of
//! what is next door. So the handle counts as nobody's, without a word, and the operation
//! that has it in the DID's history for good is sent.
//!
//! The run is in a network of its own, with nothing in it but this machine, a name server
//! and a web server, both of the test's own. Nobody outside can be asked, and the operation
//! gets nowhere, since that name server knows no plc.directory. That takes root, `unshare`
//! and `python3`; where they are not to be had, nothing is tried.
//!
//! The rest came with the mend: nothing is said where there is nobody to ask, nor of the
//! page of this server's own host, and it is said where the name servers cannot say. What
//! the C library calls each of these is known to crates/fetch by its words, so they are
//! asked for here and not made up.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use std::process::Command;

/// Whose handle it is, as its page says.
const THEIRS: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";

/// The network, and what runs in it: the address that the handle's name has, whether the web
/// server speaks TLS 1.2 alone, the folder with its certificate, one to write in, and the
/// command. It asks for the page itself first, as others do, and prints what it says.
const WORLD: &str = r#"
import base64, ctypes, fcntl, os, socket, ssl, struct, subprocess, sys, threading, time
address, old, certs, folder = sys.argv[1:5]
command = sys.argv[5:]
four = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
def link(name, rest): return struct.pack("16s", name) + rest.ljust(24, b"\0")
def up(name): fcntl.ioctl(four, 0x8914, link(name, struct.pack("h", 0x41)))
up(b"lo")
at = socket.inet_aton(address)
fcntl.ioctl(four, 0x8916, link(b"lo:1", struct.pack("hH4s", socket.AF_INET, 0, at)))
up(b"lo:1")
libc = ctypes.CDLL(None, use_errno=True)
def mount(what, where, flags):
    if libc.mount(what.encode(), where.encode(), None, flags, None): raise OSError(ctypes.get_errno(), where)
mount("none", "/", 0x4000 | 0x40000)
conf = folder + "/resolv.conf"
with open(conf, "w") as f: f.write("nameserver 127.0.0.1\n")
mount(conf, os.path.realpath("/etc/resolv.conf"), 0x1000)

def names():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind(("127.0.0.1", 53))
    while True:
        q, who = s.recvfrom(4096)
        i, labels = 12, []
        while q[i]: labels.append(q[i + 1:i + 1 + q[i]].decode()); i += 1 + q[i]
        name, kind = ".".join(labels).lower(), struct.unpack(">H", q[i + 1:i + 3])[0]
        ours = name == "me.example.com"
        hit = ours and kind == 1
        answer = b"\xc0\x0c" + struct.pack(">HHIH", kind, 1, 60, len(at)) + at if hit else b""
        code = 0x8180 if ours else 0x8182 if name == "ill.example.com" else 0x8183
        s.sendto(q[:2] + struct.pack(">HHHHH", code, 1, int(hit), 0, 0) + q[12:i + 5] + answer, who)
threading.Thread(target=names, daemon=True).start()

def pem(name, what):
    text = base64.encodebytes(open(certs + "/" + name, "rb").read()).decode()
    path = folder + "/" + name + ".pem"
    with open(path, "w") as f: f.write(f"-----BEGIN {what}-----\n{text}-----END {what}-----\n")
    return path
settings = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
settings.load_cert_chain(pem("server.der", "CERTIFICATE"), pem("server.key.der", "PRIVATE KEY"))
if old == "old": settings.maximum_version = ssl.TLSVersion.TLSv1_2
listener = socket.socket()
listener.bind((address, 443)); listener.listen(8)
def web():
    while True:
        one, _ = listener.accept()
        try:
            with settings.wrap_socket(one, server_side=True) as it:
                it.recv(4096)
                it.sendall(b"HTTP/1.1 200 OK\r\ncontent-length: 32\r\n\r\ndid:plc:aaaaaaaaaaaaaaaaaaaaaaaa")
        except OSError: pass
threading.Thread(target=web, daemon=True).start()

others = ssl.create_default_context(cafile=pem("authority.der", "CERTIFICATE"))
with others.wrap_socket(socket.create_connection(("me.example.com", 443)), server_hostname="me.example.com") as it:
    it.sendall(b"GET /.well-known/atproto-did HTTP/1.1\r\nhost: me.example.com\r\n\r\n")
    print("others read:", it.recv(4096).split(b"\r\n\r\n")[1].decode(), flush=True)
sys.exit(subprocess.run(command, stderr=subprocess.STDOUT).returncode)
"#;

/// What the command says of this handle, for a server at this host name, in a world where
/// the page of `me.example.com` is there for others, at this address. `None` if there can
/// be no such network here.
fn said(name: &str, address: &str, tls: &str, handle: &str, hostname: &str) -> Option<String> {
    let alone = ["-n", "-m"];
    let can = Command::new("unshare")
        .args(alone)
        .args(["python3", "-c", "import ssl"])
        .output();
    if !can.is_ok_and(|can| can.status.success()) {
        eprintln!("nothing was tried: no network of its own can be had here");
        return None;
    }
    let dir = TempDir::new(name);
    let certs = concat!(env!("CARGO_MANIFEST_DIR"), "/../fetch/tests/tls");
    let ran = Command::new("unshare")
        .args(alone)
        .args(["python3", "-c", WORLD, address, tls, certs])
        .arg(&dir.0)
        .arg(env!("CARGO_BIN_EXE_solarpds"))
        .args(["create-account", "s.db", "--handle", handle])
        .args(["--hostname", hostname])
        .current_dir(&dir.0)
        .output()
        .unwrap();
    let said = String::from_utf8([ran.stdout, ran.stderr].concat()).unwrap();
    assert!(
        said.contains(&format!("others read: {THEIRS}")),
        "the test's own world is not as it should be: {said}"
    );
    assert!(!ran.status.success(), "{said}");
    Some(said)
}

/// Either it stops, for the handle leads to somebody, or it says that it could not find out
/// whether it does.
fn is_said(name: &str, address: &str, tls: &str) {
    if let Some(said) = said(name, address, tls, "me.example.com", "pds.example.com") {
        assert!(
            said.contains("me.example.com leads to"),
            "nothing is said of whom the handle leads to: {said}"
        );
    }
}

#[test]
fn a_page_behind_tls_1_2_is_not_taken_for_none() {
    is_said("r40-page-tls12", "1.2.3.4", "old");
}

#[test]
fn a_page_at_home_that_goes_by_a_private_address_there_is_not_taken_for_none() {
    is_said("r40-page-private", "192.168.1.10", "new");
}

/// The way of docs/trying-it.md: the handle is the server's own name, and its page cannot
/// be had yet.
#[test]
fn nothing_is_said_of_the_page_of_this_servers_own_host() {
    let own = "me.example.com";
    if let Some(said) = said("r40-page-own", "1.2.3.4", "old", own, own) {
        assert!(!said.contains("leads to"), "{said}");
        assert!(said.contains("is begun for me.example.com"), "{said}");
    }
}

/// There is no such name, or the name servers fail at it.
#[test]
fn a_name_that_is_not_there_is_told_from_one_that_cannot_be_asked_for() {
    let of = |handle| said(handle, "1.2.3.4", "new", handle, "pds.example.com");
    if let Some(said) = of("nobody.example.com") {
        assert!(!said.contains("leads to"), "{said}");
    }
    if let Some(said) = of("ill.example.com") {
        assert!(said.contains("ill.example.com leads to"), "{said}");
        assert!(said.contains("could not be found out"), "{said}");
    }
}
