//! `solarpds serve` alone, for measuring beside the tokio variant.

use solarpds_server::{App, Config, Limits, serve};
use solarpds_store::Store;
use std::net::TcpListener;
use std::path::Path;

fn main() {
    // serve <store> --hostname <name> --listen <address:port>
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [command, store, _, hostname, _, listen] = args.as_slice() else {
        eprintln!("usage: serve <store> --hostname <name> --listen <address:port>");
        std::process::exit(2);
    };
    assert_eq!(command, "serve");
    let mut store = Store::open_existing(Path::new(store)).expect("the store");
    if let Some(kib) = std::env::var("SOLARPDS_CACHE_KIB").ok().and_then(|v| v.parse().ok()) {
        store.set_cache_kib(kib).expect("the cache size");
    }
    let app = App::new(store, Config { hostname: hostname.clone() }).expect("the host name");
    let listener = TcpListener::bind(listen.as_str()).expect("the address");
    println!("listening on {}", listener.local_addr().expect("an address"));
    let error = serve(listener, app, Limits::default());
    eprintln!("the listener stopped: {error}");
    std::process::exit(1);
}
