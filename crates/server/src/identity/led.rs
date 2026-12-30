//! Whom a handle leads to now, asked the way other servers do.
//!
//! There are two places where a handle can say whose it is: a TXT record of the
//! name `_atproto.<handle>`, and the page `/.well-known/atproto-did` of the host
//! that the handle names. The record goes before the page.
//!
//! What is asked goes through [`Names`], so that the tests have names of their own
//! and none of them asks anybody.

use solarpds_syntax::Did;
use std::time::{Duration, Instant};

/// How long each of the two is waited for.
const WAIT: Duration = Duration::from_secs(10);

/// The most of a page that is taken, in bytes, its head included. There is one DID
/// on it.
const MAX_PAGE: usize = 64 * 1024;

/// How names are asked. The internet, but for a test.
pub trait Names {
    /// The TXT records of a name, each in one piece. An error means that nobody could
    /// say which there are.
    fn texts(&self, name: &str) -> Result<Vec<String>, String>;

    /// What is at this address: the status and the body. `None` if there is nobody to
    /// ask there, for others no more than for this program. An error means that this
    /// program could not ask, which others may.
    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String>;
}

/// The real ones.
pub struct Internet;

impl Names for Internet {
    fn texts(&self, name: &str) -> Result<Vec<String>, String> {
        solarpds_fetch::txt(name, Instant::now() + WAIT).map_err(|e| e.to_string())
    }

    fn page(&self, url: &str) -> Result<Option<(u16, Vec<u8>)>, String> {
        let limits = solarpds_fetch::Limits {
            max_answer: MAX_PAGE,
            deadline: Some(Instant::now() + WAIT),
            ..solarpds_fetch::Limits::default()
        };
        // As for any address that a stranger gives.
        match solarpds_fetch::request_public("GET", url, &[], &[], &limits) {
            Ok(answer) => Ok(Some((answer.status, answer.body))),
            Err(e) if e.is_nobody() => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }
}

/// Whom a handle leads to.
#[derive(Debug, PartialEq, Eq)]
pub enum Led {
    /// To this DID, or to these where there are records for several, and what says so.
    To(String, String),
    /// To nobody.
    Nowhere,
    /// Not known, and why: nobody could be asked, or not everybody.
    Unknown(String),
}

/// Finds out whom a handle leads to. Where it is this server's own host name, nothing is
/// made of a page that cannot be had, since it is this server's to give, and it is not
/// running yet as a rule.
pub fn led(names: &dyn Names, handle: &str, hostname: &str) -> Led {
    let record = format!("_atproto.{handle}");
    let mut unknown = Vec::new();
    match names.texts(&record) {
        Ok(texts) => {
            // Where there are several, other servers take none of them. They are
            // somebody's all the same.
            let dids: Vec<&str> = texts
                .iter()
                .filter_map(|text| text.trim().strip_prefix("did="))
                .map(str::trim)
                .filter(|did| Did::new(did).is_ok())
                .collect();
            if !dids.is_empty() {
                return Led::To(
                    dids.join(" and "),
                    format!("the DNS TXT record of {record}"),
                );
            }
        }
        Err(e) => unknown.push(format!("the DNS TXT records of {record}: {e}")),
    }
    let url = format!("https://{handle}/.well-known/atproto-did");
    let page = match names.page(&url) {
        Ok(Some((200, body))) => {
            let text = String::from_utf8_lossy(&body);
            let first = text.lines().next().unwrap_or_default().trim();
            if Did::new(first).is_ok() {
                return Led::To(first.to_owned(), url);
            }
            Ok(())
        }
        Ok(None | Some((404 | 410, _))) => Ok(()),
        // It may be on another page, be there again in a moment, or be kept from programs.
        Ok(Some((status, _))) => Err(format!("it answered {status}")),
        Err(e) => Err(e),
    };
    if let Err(e) = page
        && !handle.eq_ignore_ascii_case(hostname)
    {
        unknown.push(format!("{url}: {e}"));
    }
    if unknown.is_empty() {
        Led::Nowhere
    } else {
        Led::Unknown(unknown.join("; "))
    }
}

/// Whether a handle is the name of a server or one below it.
pub fn is_below(handle: &str, host: &str) -> bool {
    let (handle, host) = (handle.to_ascii_lowercase(), host.to_ascii_lowercase());
    handle
        .strip_suffix(host.as_str())
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}
