//! The codes of an authenticator app, for whoever has switched them on: what a sign-in takes
//! beside the account password, so that nobody comes in with the password alone.
//!
//! They are asked for where somebody types the password for the first time, and not again on
//! a page that has a ticket. Nor are they for apps that ask for a password themselves: those
//! have app passwords.
//!
//! A few wrong ones shut an account's codes for an hour. It is counted only for somebody who
//! had the password right, so a stranger can shut nobody out. The count is in memory: to have
//! it go, somebody would have to start the server again.

use super::html::Html;
use super::{Field, Stop, Wrong};
use crate::oauth::{Office, hold, unix_micros};
use crate::respond::log;
use solarpds_oauth::codes::{Code, KEY_BYTES, address, key_to_type, read};
use solarpds_store::{Account, Store};

/// How many wrong codes there may be before none is looked at for a while.
const MOST_WRONG: u32 = 5;

/// How long that is, from the first of them.
const SHUT_MS: u64 = 60 * 60 * 1000;

/// For how long the same form is taken for the same press of its button. A browser drops the
/// answer to the first of two and waits for the second, which has to be as good.
const SAME_PRESS_MS: u64 = 10 * 1000;

/// What is remembered of the codes that were typed.
#[derive(Default)]
pub(in crate::oauth) struct Tries(Vec<Try>);

/// The same for one account.
struct Try {
    account: i64,
    /// How many were wrong since the first that counts, and when that was.
    wrong: (u32, u64),
    /// What was sent with the last good one, not to be read, and when.
    good: ([u8; 32], u64),
}

impl Tries {
    /// Those of an account. There is one for each that signs in with codes at the most.
    fn of(&mut self, account: i64) -> &mut Try {
        let there = self.0.iter().position(|one| one.account == account);
        let at = there.unwrap_or_else(|| {
            self.0.push(Try {
                account,
                wrong: (0, 0),
                good: ([0; 32], 0),
            });
            self.0.len() - 1
        });
        #[allow(clippy::indexing_slicing)] // It was found there, or has just been put there.
        &mut self.0[at]
    }
}

/// Whether a code is as good as it has to be, for an account whose password was right.
/// `form` is everything that came with it. One that signs in without codes needs none.
pub(super) fn check_code(
    office: Office<'_>,
    store: &Store,
    account: &Account,
    typed: &str,
    form: &str,
) -> Result<Result<(), Wrong>, Stop> {
    let Some(codes) = store.codes(account)? else {
        return Ok(Ok(()));
    };
    let wrong = |says: String| Ok(Err(Wrong::new(Field::Code, says)));
    if typed.trim().is_empty() {
        return wrong("Type the code that your authenticator app shows for this account.".into());
    }
    let sent = office.memory.start.sent(form);
    let now_ms = office.memory.now_ms();
    let now_secs = unix_micros() / 1_000_000;
    let step = {
        let mut tries = hold(&office.memory.codes);
        let tries = tries.of(account.id);
        if tries.good.0 == sent && now_ms.saturating_sub(tries.good.1) < SAME_PRESS_MS {
            return Ok(Ok(()));
        }
        let shut_for = (tries.wrong.1 + SHUT_MS).saturating_sub(now_ms);
        if shut_for == 0 {
            tries.wrong.0 = 0;
        }
        if tries.wrong.0 >= MOST_WRONG {
            let minutes = shut_for.div_ceil(60_000);
            return wrong(format!(
                "There were {MOST_WRONG} wrong codes, so none is looked at for another \
                 {minutes} min. Whoever runs this server can make a new password, which needs \
                 no code."
            ));
        }
        match read(&codes.key, typed, now_secs, codes.used) {
            Code::Good(step) => step,
            Code::Used => {
                return wrong(
                    "That code was used already. The app shows another within half a minute."
                        .into(),
                );
            }
            Code::Wrong => {
                if tries.wrong.0 == 0 {
                    tries.wrong.1 = now_ms;
                }
                tries.wrong.0 += 1;
                log(format_args!(
                    "a wrong sign-in code was typed for {}, with the right password",
                    account.did
                ));
                return wrong(not_now(now_secs));
            }
        }
    };
    // Before anything is done with it, so that it is not good again whatever comes.
    store.code_used(account, step)?;
    hold(&office.memory.codes).of(account.id).good = (sent, now_ms);
    Ok(Ok(()))
}

/// Forgets what was typed for an account, whose key is another from now on. Not for another
/// password, which is made without a code: whoever tries codes would have five more with each.
pub(super) fn forget(office: Office<'_>, account: &Account) {
    let mut tries = hold(&office.memory.codes);
    tries.0.retain(|one| one.account != account.id);
}

/// What is said of a code that is not one for now. The time is there because a clock that is
/// wrong, here or on the phone, makes every code a wrong one.
fn not_now(now_secs: u64) -> String {
    let [hours, minutes, seconds] = [now_secs / 3600 % 24, now_secs / 60 % 60, now_secs % 60];
    format!(
        "That is not the code for now. It has six digits, and there is another every half a \
         minute. This server's clock says {hours:02}:{minutes:02}:{seconds:02} UTC: if that is \
         wrong, or your phone's clock is, no code will do until it is right."
    )
}

/// Writes the field for one on a page where somebody signs in. Whether they use codes is not
/// known there yet.
pub(super) fn code_field(html: &mut Html, wrong: Option<&Wrong>) {
    html.put("<label for=\"code\">Code from your authenticator app</label>");
    let marked = super::say_wrong(html, Field::Code, wrong);
    html.put("<input id=\"code\" name=\"code\" ")
        .put(CODE_INPUT)
        .put(if marked.is_empty() {
            " aria-describedby=\"codes\""
        } else {
            marked
        })
        .put("><p class=\"soft\" id=\"codes\">Leave this empty if you have not switched codes on.</p>");
}

/// What a field for a code has, for a phone to show the right keys and to fill it in.
pub(super) const CODE_INPUT: &str = "inputmode=\"numeric\" autocomplete=\"one-time-code\"";

/// The step of a code that shows that an app has this key, or what is wrong with it.
pub(super) fn has_key(key: &[u8; KEY_BYTES], typed: &str) -> Result<u64, String> {
    let now_secs = unix_micros() / 1_000_000;
    match read(key, typed, now_secs, 0) {
        Code::Good(step) => Ok(step),
        Code::Used | Code::Wrong => Err(not_now(now_secs)),
    }
}

/// Writes a key for somebody to give their app: to scan, to open, and to type.
pub(super) fn key(html: &mut Html, key: &[u8; KEY_BYTES], account: &str, server: &str) {
    let address = address(key, account, server);
    // White around it and black on that, whatever the colours of the page are: some apps
    // read nothing else.
    html.put("<p>Scan this with an authenticator app on your phone:</p>");
    if let Some(path) = super::qr::path(&address) {
        html.fill(
            "<svg viewBox=\"-4 -4 49 49\" width=\"245\" role=\"img\" aria-label=\"QR code with the key that is below\" shape-rendering=\"crispEdges\"><path fill=\"#fff\" fill-opacity=\"1\" d=\"M-4-4h49v49h-49z\"/><path fill=\"#000\" fill-opacity=\"1\" d=\"\u{1}\"/></svg>",
            &[&path],
        );
    }
    html.fill(
        "<p>If the app is on this device, <a href=\"\u{1}\">open it from here</a>. Or type this key in the app, as one that goes by the time:</p><pre>\u{1}</pre>",
        &[&address, &key_to_type(key)],
    );
}
