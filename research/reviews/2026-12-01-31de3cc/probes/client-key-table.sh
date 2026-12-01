#!/bin/sh
# What `client_key` (crates/server/src/serve.rs) makes of awkward
# X-Forwarded-For values. The functions are cut out of the source as they
# are (from `struct Client` to the end of `client_key`) and run on a table.
# Usage: client-key-table.sh <serve.rs> <scratch dir>
SRC=$1
W=$2
mkdir -p "$W"
{
  echo '#![allow(dead_code)]'
  echo 'use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};'
  sed -n '/^\/\/\/ A subscriber.s address, as far as it can be told/,/^\/\/\/ Who holds the places for firehose subscribers/p' "$SRC" | sed '$d'
  cat <<'EOF'
fn show(peer: &str, server: Option<&str>, xff: &str, note: &str) {
    let peer: IpAddr = peer.parse().unwrap();
    let server: Option<IpAddr> = server.map(|s| s.parse().unwrap());
    let shown = if xff.len() > 60 { format!("{}... ({} bytes)", &xff[..40], xff.len()) } else { xff.to_owned() };
    let key = match client_key(Some(peer), server, Some(xff)) {
        Some(c) => format!("address {}, group {}", c.address, c.group),
        None => "None (not told apart: no per-address or group limit)".to_owned(),
    };
    println!("{:<44} -> {}\n    {}", format!("{shown:?}"), key, note);
}
fn main() {
    let p = "127.0.0.1";
    println!("peer 127.0.0.1 (the proxy), server's own address not given:\n");
    show(p, None, "198.51.100.7, 203.0.113.9", "an appending proxy saw 203.0.113.9: what the client wrote is ignored");
    show(p, None, "203.0.113.9, 172.17.0.1", "an L4 hop (docker-proxy, stunnel, HAProxy mode tcp) then an appending proxy: the client wrote 203.0.113.9 and is believed");
    show(p, None, "203.0.113.9:4711", "port");
    show(p, None, "[2001:db8::1]:4711", "IPv6 with port");
    show(p, None, "2001:db8::1:4711", "IPv6 that looks as if it had a port: taken as an address");
    show(p, None, "fe80::1%eth0", "zone id written by the proxy for a link-local client");
    show(p, None, "[fe80::1%2]:80", "numeric zone id with port");
    show(p, None, "203.0.113.9, ::ffff:10.0.0.5", "IPv4-mapped private hop: skipped as local");
    show(p, None, "203.0.113.9, 0.0.0.0", "0.0.0.0 as the nearest entry: taken as the client");
    show(p, None, "203.0.113.9, ::", "the unspecified IPv6 address: taken as the client");
    show(p, None, "203.0.113.9, fec0::1", "deprecated site-local IPv6: taken as the client");
    show(p, None, "", "empty header");
    show(p, None, "203.0.113.9,", "trailing comma");
    show(p, None, "unknown", "as some proxies write for a hidden client");
    show(p, None, "64:ff9b::cb00:7109", "203.0.113.9 through NAT64/SIIT (well-known prefix)");
    show(p, None, "64:ff9b::c633:6407", "198.51.100.7 through the same translator: the same address key");
    show(p, None, &format!("{}203.0.113.9", "10.0.0.1, ".repeat(1600)), "a 16 KB header of local hops");
    println!("\npeer and server the same public address (a proxy on this host reached through it):\n");
    show("192.0.2.2", Some("192.0.2.2"), "203.0.113.9, 192.0.2.2", "server bound to 0.0.0.0: its own address is skipped");
    show("::ffff:192.0.2.2", Some("::ffff:192.0.2.2"), "203.0.113.9, 192.0.2.2", "server bound to [::] (dual stack): its own address, written plainly, is not recognised");
}
EOF
} > "$W/client_key_table.rs"
rustc --edition 2024 -O -o "$W/client_key_table" "$W/client_key_table.rs" && "$W/client_key_table"
