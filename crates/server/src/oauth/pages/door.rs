//! The front door: what a person sees who opens this server's address in a browser, or an
//! address where nothing is kept.
//!
//! Anybody may see both, so they say nothing of who has an account here and nothing of the
//! box but whether it takes writes, which `/xrpc/_status` tells anybody as well. Programs
//! that ask for the same addresses get what they always got: see
//! [`respond`](mod@crate::respond).
//!
//! Both are drawn with the store in hand, so nothing here may make an
//! [`Office`](crate::oauth::Office), which would wait for it for ever.

use super::html::{Html, closed, day};
use super::power::{Said, tell};
use super::{anybodys, host_of};
use crate::respond::{App, Response};
use solarpds_store::Power;

/// What this is, in one sentence.
const WHAT_THIS_IS: &str = "A personal data server for atproto.";

/// The page at the server's own address.
pub(crate) fn front_door(app: &App) -> Response {
    let origin = &app.oauth().origin;
    // A store that cannot say how it is does not keep the door shut.
    let power = app.store().power().ok();
    let main = said(origin, power.as_ref(), crate::clock::is_ahead());
    anybodys(origin, power.as_ref(), 200, "Solar PDS", "/", main)
}

/// All that is on it.
fn said(origin: &str, power: Option<&Power>, ahead: bool) -> Html {
    let mut html = Html::new();
    if let Some(power) = power {
        closed(&mut html, power, ahead);
    }
    html.fill(
        "<h1>\u{1}</h1><p>\u{1}</p>",
        &[host_of(origin), WHAT_THIS_IS],
    );
    if let Some(power) = power {
        let state = power.state.name().replace('-', " ");
        let since = power.since_micros;
        html.put("<h2>Right now</h2><p>This server ");
        if since == 0 {
            // Nobody has set it since the store was made, so there is no date to give.
            html.fill("is <mark>\u{1}</mark>", &[&state]);
        } else {
            let secs = i64::try_from(since / 1_000_000).unwrap_or(0);
            tell(
                &mut html,
                "has been <mark>\u{1}</mark> since \u{1}, \u{1} UTC",
                &[
                    Said::Text(&state),
                    Said::Text(&day(since)),
                    Said::Clock(secs),
                ],
            );
        }
        html.put(if power.state.writes_open() && !ahead {
            ". Writes are open."
        } else {
            ". Writes are closed."
        })
        .put("</p><p>Programs can ask <code><a href=\"/xrpc/_status\">/xrpc/_status</a></code> for the same.</p>");
    }
    // With the server's own name: the page is there at the address of a handle too, and a
    // form that is sent from that is refused.
    html.fill(
        "<h2>What this is</h2><p>It keeps accounts for people. Their posts, likes and follows are kept here, and apps such as Bluesky read them from here.</p><h2>Signing in</h2><p>An app sends you here when you sign in to it. You can also <a href=\"\u{1}/account\">sign in by yourself</a>, to see the apps you let in and your app passwords.</p><p class=\"soft\">Accounts are made by whoever runs this server. Nobody can sign up here.</p>",
        &[origin],
    );
    html
}

/// The page at an address where nothing is kept. It does not say the address back, which
/// whoever made the link chose.
pub(crate) fn not_found(app: &App) -> Response {
    let mut html = Html::new();
    html.put("<h1>Not found</h1><p>Nothing is kept at this address. Posts and profiles are shown by apps, not by the server that keeps them.</p><p><a href=\"/\">Go to the front door</a></p>");
    let power = app.store().power().ok();
    let origin = &app.oauth().origin;
    anybodys(origin, power.as_ref(), 404, "Problem: Not found", "", html)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use solarpds_store::PowerState;

    #[test]
    fn it_says_how_the_server_is_and_since_when_if_that_is_known() {
        const SINCE: u64 = 1_797_240_000_000_000;
        for (state, since, ahead, says) in [
            (
                PowerState::Awake,
                0,
                false,
                "This server is <mark>awake</mark>. Writes are open.",
            ),
            (
                PowerState::Awake,
                SINCE,
                false,
                "This server has been <mark>awake</mark> since 14\u{a0}Dec\u{a0}2026, 09:20 UTC. \
                 Writes are open.",
            ),
            (
                PowerState::WindingDown,
                SINCE,
                false,
                "<mark>winding down</mark> since 14\u{a0}Dec\u{a0}2026, 09:20 UTC. Writes are \
                 closed.",
            ),
            (
                PowerState::Thrifty,
                0,
                true,
                "This server is <mark>thrifty</mark>. Writes are closed.",
            ),
            (
                PowerState::Thrifty,
                0,
                false,
                "This server is <mark>thrifty</mark>. Writes are open.",
            ),
        ] {
            let power = Power {
                state,
                retry_after: None,
                since_micros: since,
                set_this_boot: false,
            };
            let html = said("https://pds.test", Some(&power), ahead);
            let html = html.text();
            assert!(html.contains(says), "{html}");
            // How it is comes first where there is more to say of that.
            let open = state == PowerState::Awake && !ahead;
            assert_eq!(html.starts_with("<h1>pds.test</h1>"), open, "{html}");
            assert!(!html.contains('%'), "{html}");
        }
        let unread = said("https://pds.test", None, false);
        assert!(!unread.text().contains("Right now"));
        assert!(unread.text().contains(WHAT_THIS_IS));
    }
}
