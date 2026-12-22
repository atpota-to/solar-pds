//! The server with a stand-in for the rest of the internet, for
//! `tools/compare-oauth.sh`. Test use only: it is never part of the program
//! people run.
//!
//! What an app is, and what a permission set holds, this server reads from
//! other servers, over TLS and at public addresses only. A test on one
//! machine has neither. Here every such request goes to one address
//! instead, which is told what was wanted:
//!
//! - `GET <stand-in>/get?<url>` for what is at a URL,
//! - `GET <stand-in>/txt?<name>` for TXT records, one to a line.
//!
//! Everything else is the server as it is.
//!
//!     oauth-standin <store.db> <hostname> <http:// stand-in> [<did#service>=<url> ...]
//!
//! Prints `listening on <address>` once it is.

use solarpds_fetch::{Limits as FetchLimits, request};
use solarpds_server::{App, Config, Limits, Outside, Trouble, Wanted, serve};
use solarpds_store::Store;
use std::net::TcpListener;
use std::path::Path;
use std::time::Instant;

/// The one address everything is asked of.
struct StandIn(String);

impl StandIn {
    /// Asks it for one thing.
    fn ask(&self, what: &str, most: usize) -> Result<Vec<u8>, Trouble> {
        let limits = FetchLimits {
            max_answer: most + 16 * 1024,
            ..FetchLimits::default()
        };
        let answer = request("GET", &format!("{}/{what}", self.0), &[], &[], &limits)
            .map_err(|e| Trouble::Unreachable(e.to_string()))?;
        match answer.status {
            200 if answer.body.len() > most => Err(Trouble::Unfit("it is too large")),
            200 => Ok(answer.body),
            status => Err(Trouble::Status(status)),
        }
    }
}

impl Outside for StandIn {
    fn get(&self, url: &str, wanted: Wanted, _: Instant) -> Result<Vec<u8>, Trouble> {
        self.ask(&format!("get?{url}"), wanted.most())
    }

    fn texts(&self, name: &str, _: Instant) -> Result<Vec<String>, Trouble> {
        let all = self.ask(&format!("txt?{name}"), 4096)?;
        let all = String::from_utf8_lossy(&all);
        Ok(all.lines().map(str::to_owned).collect())
    }
}

/// Starts the server, and returns only if it cannot.
fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let mut next = |what: &str| args.next().ok_or(format!("{what} is missing"));
    let store = next("the store")?;
    let hostname = next("the hostname")?;
    let stand_in = StandIn(next("the stand-in's address")?);
    let store = Store::open(Path::new(&store)).map_err(|e| e.to_string())?;
    let mut app = App::new(store, Config { hostname })?;
    if !app.set_outside(Box::new(stand_in)) {
        return Err("the stand-in was not taken".into());
    }
    for service in args {
        let (target, url) = service.split_once('=').ok_or("a service needs a URL")?;
        app.set_service(target, url)?;
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let address = listener.local_addr().map_err(|e| e.to_string())?;
    println!("listening on {address}");
    Err(serve(listener, app, Limits::default()).to_string())
}

fn main() {
    if let Err(why) = run() {
        eprintln!("oauth-standin: {why}");
        std::process::exit(1);
    }
}
