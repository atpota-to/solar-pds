//! What becomes of a session when a code or a refresh token is brought: the
//! rules, apart from any store.
//!
//! A session is one row. It begins as a code, at generation 0; exchanging
//! the code takes it to generation 1, and each refresh to the next. Only
//! numbers are kept, never a token, so the rules here are about those: the
//! generation the token brought is of, the one the row is at, and the one
//! that was last brought.
//!
//! A client whose answer was lost comes back with the token it brought
//! before. To the server that looks the same as a thief having come first
//! with a copy of it and the client now. So past the minute in which two
//! requests can cross, it is given a generation of its own and not the one
//! that went astray. If someone has that one, it is known for old when they
//! bring it.
//!
//! A request can also be so long on its way that others go past it: an app
//! refreshes twice within seconds, and then the server hears a third refresh,
//! which was sent before those two. That looks like theft as well. Whoever
//! brings such a token is told to come later and gets nothing, and if it comes
//! again once the minute is over the session ends.
//!
//! [`judge_code`] and [`judge_refresh`] say what to write and what to
//! answer. They have to be asked inside the transaction that writes, about
//! the row as it is there: two requests with one token are common, and the
//! second must be judged by what the first left.
//!
//! [`Seen`] is what is remembered between requests and not written down. It
//! tells a client that never got its answer from a second holder of its
//! token. When it has forgotten, or the server has just started, the first
//! is assumed: signing someone out for nothing cannot be undone, and a
//! thief is noticed one refresh later.
//!
//! Times of rows are in microseconds since 1970, as the store keeps them,
//! and `now` is what [`Hour`] makes of the clock, of what the store has
//! written down and of the session's own row. The times [`Seen`] goes by are
//! in milliseconds since the server started, by a clock that never jumps.

use crate::params::pkce_matches;
use crate::tokens::SessionId;
use alloc::collections::BTreeMap;

const SECOND: u64 = 1_000_000;
const MINUTE: u64 = 60 * SECOND;
const HOUR: u64 = 60 * MINUTE;
const DAY: u64 = 24 * HOUR;

/// How long a code can be exchanged for tokens.
pub const CODE_LIFE: u64 = 5 * MINUTE;

/// How long after it was made a code brought a second time ends the session.
/// Codes stay in browsers' histories and in clients' logs, so without an end
/// to this, whoever read one there could sign the person out months later.
const CODE_REPLAY: u64 = 10 * MINUTE;

/// How long an access token is good for. The specification says under 30
/// minutes.
const ACCESS_LIFE: u64 = 25 * MINUTE;

/// How long a session lasts from sign-in, for a client that has no key.
const PUBLIC_LIFE: u64 = 14 * DAY;

/// How long a session lasts from sign-in, for a client that has a key.
const KEYED_LIFE: u64 = 730 * DAY;

/// How long the session of a client that has a key lasts unused.
pub const KEYED_IDLE: u64 = 90 * DAY;

/// How long after a client's document was read it is read again, to see
/// whether the key the session is tied to is still in it.
const LOOK_AGAIN: u64 = 6 * HOUR;

/// How long a session goes on when the document cannot be read. A client's
/// site may be down for a weekend.
const LOOK_BLIND: u64 = 72 * HOUR;

/// How long after a generation was last given out the token before it is
/// taken without question, in milliseconds: longer than two requests sent
/// at the same moment can be apart.
const OVERLAP_MS: u64 = 60_000;

/// How many refreshes can overtake another on its way and that one still be
/// taken for late and not for stolen. Without an end to this, whoever has the
/// token and the key could refresh every few seconds, and the app would be told
/// to come later for as long as he did. With it he is known within minutes.
const OVERTAKING: u32 = 8;

/// The most sessions [`Seen`] remembers.
const MAX_SEEN: usize = 1024;

/// How far apart, at the least, the two times are at which [`Seen`] notes what
/// a session was given, in milliseconds. By those two, whatever was given in
/// the last ten minutes is known to have been.
const MARKS_MS: u64 = 10 * 60_000;

/// When a session that begins at `created` ends, however often it is
/// refreshed. `keyed` says whether the client has a key.
pub fn session_end(created: u64, keyed: bool) -> u64 {
    created.saturating_add(if keyed { KEYED_LIFE } else { PUBLIC_LIFE })
}

/// How long ago `then` was. A time still to come, left by a clock that ran
/// ahead, is no time ago.
fn age(now: u64, then: u64) -> u64 {
    now.saturating_sub(then)
}

/// How far ahead of the time it seems to be a session's last refresh may be
/// and still be believed.
const AHEAD: u64 = 30 * DAY;

/// The time it is for a session that was last refreshed at `refreshed`, when
/// all else says that it is `now`: no earlier than that refresh. An app comes
/// for tokens many times a day, so on a box that starts with its clock
/// behind, where nothing has been posted for weeks, its row can be what
/// knows best how late it is.
///
/// A refresh more than a month ahead is thought to be from a clock that was
/// once wrong. Nothing would grow older in that session until the right one
/// had caught up. Within the month that is so of all but its access tokens,
/// which [`access_is_over`] sees to.
pub const fn no_earlier(now: u64, refreshed: u64) -> u64 {
    if refreshed > now && refreshed - now <= AHEAD {
        refreshed
    } else {
        now
    }
}

/// The time it is by what is the same for all sessions. What a session's own
/// row says of it is for that session alone: one that was signed in to while
/// the clock was ahead would else take every other with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hour {
    /// The latest of the wall clock, and the newest commit or event with what
    /// has gone by since that was found.
    pub now: u64,
    /// Whether the wall clock is behind that commit or event.
    pub behind: bool,
}

impl Hour {
    /// The time it is for a session that was last refreshed at `refreshed`.
    ///
    /// Where the wall clock is behind, that refresh and what has gone by since
    /// count too: they are all that says how long the server has been up, over
    /// its restarts. Where it is not, a refresh that has yet to happen is from
    /// a clock that was once ahead or has gone back since, and in the first
    /// case the session would end early by as much if anything were added.
    pub fn for_session(self, refreshed: u64, recall: &Recall) -> u64 {
        if self.behind {
            let since = recall.given_ago.saturating_mul(1000);
            self.now.max(refreshed.saturating_add(since))
        } else {
            no_earlier(self.now, refreshed)
        }
    }

    /// The same for the code that `row` is, or was. Nothing was given for one
    /// that nobody has brought yet, so what has gone by since it was made is
    /// not known.
    ///
    /// One that was brought is at least as old as its session has got since,
    /// whatever the clock says. By the clock alone it would be new again at
    /// each start with the time not known, and whoever found it in a history
    /// could end the session with it. One that is taken for older than it is
    /// is refused as well, but its session goes on, whoever has that.
    pub fn for_code(self, row: &Row<'_>, recall: &Recall) -> u64 {
        if row.generation > 0 {
            let since = recall.given_ago.saturating_mul(1000);
            self.now.max(row.refreshed.saturating_add(since))
        } else if self.behind {
            self.now.max(row.created)
        } else {
            no_earlier(self.now, row.created)
        }
    }
}

/// Whether an access token of `generation` that was made to be good until
/// `expires`, in seconds, has run out. `row` is its session's, and `recall`
/// what [`Seen::recall`] says of that.
///
/// If the session was last given tokens longer ago than any of them is good
/// for, by a clock that nobody sets, then this one has run out whatever the
/// dates say. One that came with the refresh token that was brought last is
/// judged by when the session was last given that, or it would be good again
/// each time the app refreshes.
///
/// One that is older than that is taken only if it is known to have been given
/// less than 25 minutes ago. Where the clock was once ahead its date says too
/// little: when the clock comes to it, nothing in the token tells it from one
/// given just now, and in an app that comes for tokens all the time it is
/// never long since it was given any. But a page that asks for several things
/// at once, and is told that its token has run out because the clock was put
/// right, refreshes for each of them in turn. The first of the tokens is still
/// on its way then when the third is given, and an app that has one refused
/// that it got a moment ago throws its session away.
pub fn access_is_over(
    row: &Row<'_>,
    generation: u32,
    expires: u64,
    recall: &Recall,
    hour: Hour,
) -> bool {
    let now = hour.for_session(row.refreshed, recall);
    let ends = expires.saturating_mul(SECOND);
    let given_ago = if generation <= row.brought {
        recall.brought_ago
    } else {
        recall.given_ago
    };
    given_ago >= ACCESS_LIFE / 1000
        || (generation < row.brought && generation < recall.young_from)
        || ends <= now
        || row.expires <= now
}

/// What the rules look at in a session's row.
#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    /// The client it was given to.
    pub client_id: &'a str,
    /// The thumbprint of the DPoP key it is tied to. A row that is still a
    /// code has one only if the client showed it when it asked.
    pub jkt: Option<&'a str>,
    /// Where the code was sent.
    pub redirect_uri: Option<&'a str>,
    /// The PKCE challenge the code goes with.
    pub challenge: Option<&'a str>,
    /// Whether the client may refresh.
    pub refreshes: bool,
    /// The generation it is at. 0 is a code not yet exchanged.
    pub generation: u32,
    /// The generation of the refresh token that last moved it on. 0 if none
    /// has. Those between this and `generation` were given out and have not
    /// been brought.
    pub brought: u32,
    /// When the person approved it.
    pub created: u64,
    /// When the client last came for tokens.
    pub refreshed: u64,
    /// When it ends, whatever happens.
    pub expires: u64,
    /// When the client's key was last seen in its document. `None` for a
    /// client that has no key.
    pub key_checked: Option<u64>,
}

impl Row<'_> {
    /// Whether its code can still be exchanged. While it can, a second
    /// press of Allow is answered with the same code.
    pub fn code_is_open(&self, now: u64) -> bool {
        self.generation == 0 && age(now, self.created) <= CODE_LIFE
    }

    /// Whether the session is over: past its end or, for a client that has a
    /// key, too long unused. Whole seconds, which is what tokens count in.
    pub fn is_over(&self, now: u64) -> bool {
        self.expires / SECOND <= now / SECOND
            || (self.key_checked.is_some() && age(now, self.refreshed) >= KEYED_IDLE)
    }

    /// Whether the client's document has to be read again before a refresh.
    /// So too if it was read by a clock that has been put back since: a key
    /// its owner took away would else go unnoticed until that time came.
    ///
    /// The session's own time is asked, since by that [`judge_refresh`] says
    /// how long the document has not been readable. By another it could be
    /// three days there and an hour here, and the app would be stopped with
    /// nobody having tried. Where the clock is not behind, that time stands
    /// still in a session dated ahead, so there the clock is asked as well.
    pub fn look_is_due(&self, hour: Hour, recall: &Recall) -> bool {
        let own = hour.for_session(self.refreshed, recall);
        let due = |now: u64| {
            self.key_checked
                .is_some_and(|at| now.abs_diff(at) > LOOK_AGAIN)
        };
        due(own) || (!hour.behind && due(hour.now))
    }

    /// Whether someone who brings one of its tokens to be revoked may end
    /// it. The token is enough; but a client id or a proof that comes along
    /// and is not the session's own says it is in the wrong hands.
    pub fn may_be_ended_by(&self, client_id: Option<&str>, jkt: Option<&str>) -> bool {
        client_id.is_none_or(|id| id == self.client_id)
            && jkt.is_none_or(|jkt| Some(jkt) == self.jkt)
    }

    /// The tokens to answer with at `generation`, for a session that ends at
    /// `expires`.
    fn grant(&self, generation: u32, expires: u64, now: u64) -> Grant {
        Grant {
            generation,
            issued: now / SECOND,
            expires: now.saturating_add(ACCESS_LIFE).min(expires) / SECOND,
            refreshes: self.refreshes,
        }
    }
}

/// What to put in the row. Whichever grant it was, the redirect URI and the
/// challenge are of no more use, and can be cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change<'a> {
    /// The generation it goes to.
    pub generation: u32,
    /// The generation of the refresh token that was brought.
    pub brought: u32,
    /// The key it is tied to from now on.
    pub jkt: &'a str,
    /// When the client last came for tokens.
    pub refreshed: u64,
    /// When it ends.
    pub expires: u64,
    /// When the client's key was last seen in its document.
    pub key_checked: Option<u64>,
}

/// The tokens to answer with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Grant {
    /// The generation both are of.
    pub generation: u32,
    /// When the access token is made, in seconds since 1970.
    pub issued: u64,
    /// When it stops being good, in seconds since 1970. Never past the end
    /// of the session, and always after `issued`.
    pub expires: u64,
    /// Whether a refresh token goes with it.
    pub refreshes: bool,
}

impl Grant {
    /// The answer's `expires_in`.
    pub fn expires_in(&self) -> u64 {
        self.expires.saturating_sub(self.issued)
    }
}

/// What to write and what to answer. The texts are for the answer's
/// `error_description`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'a> {
    /// Write the change, then answer 200 with the tokens.
    Move(Change<'a>, Grant),
    /// Write nothing, and answer 200 with the tokens: the ones the row is
    /// already at.
    Again(Grant),
    /// Delete the row, and answer 400 `invalid_grant`.
    End(&'static str),
    /// Write nothing, and answer 400 `invalid_grant`.
    Refuse(&'static str),
    /// Write nothing, and answer 401 `invalid_dpop_proof`: the proof has
    /// been used before.
    Replayed,
    /// Write nothing, and answer 503 `temporarily_unavailable`: this may
    /// well be good, and cannot be told now.
    Later,
    /// Write nothing, and answer 503 `temporarily_unavailable`: the token was
    /// used before, and so lately that its request may have been on its way
    /// while others went past it.
    Overtaken,
}

/// The end of the session, unless the proof was used before. Whoever saw a
/// request go by can send it again without having the key, and that must not
/// be enough to sign anyone out.
fn end<'a>(replayed_proof: bool, why: &'static str) -> Verdict<'a> {
    if replayed_proof {
        Verdict::Replayed
    } else {
        Verdict::End(why)
    }
}

/// What came with a code. All of it is as the client sent it, but for the
/// key, which signed the request's proof.
#[derive(Debug, Clone, Copy)]
pub struct CodeBrought<'a> {
    /// The client that says it is asking.
    pub client_id: &'a str,
    /// The thumbprint of the key that signed the proof.
    pub jkt: &'a str,
    /// Where the client says the code was sent.
    pub redirect_uri: &'a str,
    /// The secret the challenge was made from. One that is too short or too
    /// long to be a verifier matches nothing here, and the code is spent. A
    /// caller that refuses it before, as malformed, spares the code.
    pub verifier: &'a str,
    /// Whether the proof has been used before.
    pub replayed_proof: bool,
}

/// Judges a code by the row it names. If there is no row the answer is
/// `invalid_grant`. `now` is [`Hour::for_code`]'s.
///
/// `awake` is whether the server is awake or thrifty. While it is not, its
/// clock may be wrong, and nothing is refused for its age alone.
pub fn judge_code<'a>(
    row: &Row<'_>,
    brought: &CodeBrought<'a>,
    awake: bool,
    now: u64,
) -> Verdict<'a> {
    if row.generation > 0 {
        // Two parties have the code, and either may be the thief.
        return if age(now, row.created) <= CODE_REPLAY {
            end(brought.replayed_proof, "the code was used before")
        } else {
            Verdict::Refuse("the code was used before")
        };
    }
    let wrong = if row.client_id != brought.client_id {
        Some("the code was given to another client")
    } else if row.redirect_uri != Some(brought.redirect_uri) {
        Some("redirect_uri is not the one the code was sent to")
    } else if !row
        .challenge
        .is_some_and(|challenge| pkce_matches(brought.verifier, challenge))
    {
        Some("code_verifier does not match the code_challenge")
    } else if row.jkt.is_some_and(|jkt| jkt != brought.jkt) {
        Some("the DPoP proof is by another key than the request's")
    } else {
        None
    };
    if let Some(why) = wrong {
        return end(brought.replayed_proof, why);
    }
    if !row.code_is_open(now) {
        return if awake {
            end(brought.replayed_proof, "the code has expired")
        } else {
            Verdict::Later
        };
    }
    // A client that may not refresh has nothing to come back with once its
    // first token has run out.
    let expires = if row.refreshes {
        row.expires
    } else {
        row.expires.min(now.saturating_add(ACCESS_LIFE))
    };
    let change = Change {
        generation: 1,
        brought: 0,
        jkt: brought.jkt,
        refreshed: now.max(row.refreshed),
        expires,
        key_checked: row.key_checked,
    };
    Verdict::Move(change, row.grant(1, expires, now))
}

/// What reading a client's document again said of the key a session is tied
/// to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Nothing: it was not due ([`Row::look_is_due`]), or the document could
    /// not be had.
    Nothing,
    /// The key is in it, in a copy fetched just now.
    There,
    /// The key is not in it, in a copy fetched just now.
    Gone,
}

/// What came with a refresh token. All of it is as the client sent it, but
/// for the key, which signed the request's proof, and the generation, which
/// this server's MAC vouches for.
#[derive(Debug, Clone, Copy)]
pub struct RefreshBrought<'a> {
    /// The client that says it is asking. If it has a key, the caller has
    /// checked that it showed it.
    pub client_id: &'a str,
    /// The thumbprint of the key that signed the proof.
    pub jkt: &'a str,
    /// The generation the refresh token is of.
    pub generation: u32,
    /// Whether the proof has been used before.
    pub replayed_proof: bool,
    /// What the client's document said of its key.
    pub look: Look,
}

/// Judges a refresh token by the row it names. If there is no row the answer
/// is `invalid_grant`. `now` is [`Hour::for_session`]'s.
///
/// `recall` is what [`Seen::recall`] says of the session, asked for inside
/// the transaction too. `awake` is as for [`judge_code`].
pub fn judge_refresh<'a>(
    row: &Row<'_>,
    brought: &RefreshBrought<'a>,
    recall: Recall,
    awake: bool,
    now: u64,
) -> Verdict<'a> {
    let now = no_earlier(now, row.refreshed);
    // Not the session's own client, so not its business to end it.
    if row.client_id != brought.client_id {
        return Verdict::Refuse("the refresh token was given to another client");
    }
    if row.jkt != Some(brought.jkt) {
        return Verdict::Refuse("the DPoP proof is by another key than the session's");
    }
    if !row.refreshes {
        return Verdict::Refuse("the client may not refresh");
    }
    if brought.look == Look::Gone {
        return end(
            brought.replayed_proof,
            "the client's key is no longer in its document",
        );
    }
    // The token that was brought last is taken again if this request crossed
    // the answer to it on its way, or if that answer was lost, which is what
    // it is if nobody has used what was in it.
    let last = brought.generation == row.brought && brought.generation < row.generation;
    let crossed = last && recall.given_ago < OVERLAP_MS;
    let lost = last && recall.seen <= row.brought;
    if brought.generation < row.generation && !crossed && !lost {
        // An app whose access tokens are refused refreshes for each request in
        // turn. If it is several programs, or its line is bad, one of those
        // refreshes can be heard after later ones. Whoever sent it is given
        // nothing. If the token comes again when no request can be that late
        // any more, it is stolen.
        let overtaken = recall.brought_ago < OVERLAP_MS
            && row.brought.saturating_sub(brought.generation) < OVERTAKING;
        if overtaken && !brought.replayed_proof {
            return Verdict::Overtaken;
        }
        return end(brought.replayed_proof, "the refresh token was used before");
    }
    if row.is_over(now) {
        return if awake {
            Verdict::Refuse("the session is over")
        } else {
            Verdict::Later
        };
    }
    let blind = |at: u64| age(now, at) > LOOK_BLIND;
    if brought.look != Look::There && row.key_checked.is_some_and(blind) {
        return Verdict::Later;
    }
    // A proof used before is by someone who sends again what was sent, and
    // that need not be whoever has the key. They are given what was given
    // last, and nothing moves for them.
    if crossed || (lost && brought.replayed_proof) {
        let grant = row.grant(row.generation, row.expires, now);
        // It came for tokens, and that is what the ninety days run from. Once
        // a day is enough to say so: this is asked by several tabs at once.
        if row.key_checked.is_none() || age(now, row.refreshed) < DAY {
            return Verdict::Again(grant);
        }
        let change = Change {
            generation: row.generation,
            brought: row.brought,
            jkt: brought.jkt,
            refreshed: now,
            expires: row.expires,
            key_checked: match brought.look {
                Look::There => Some(now),
                _ => row.key_checked,
            },
        };
        return Verdict::Move(change, grant);
    }
    if brought.replayed_proof {
        return Verdict::Replayed;
    }
    // Usually the token is of the row's own generation. One of a later
    // generation means that the store lost what it had written, or is a copy
    // put back: the row catches up. One that was brought before goes past
    // what went astray.
    let generation = brought.generation.max(row.generation).saturating_add(1);
    let change = Change {
        generation,
        brought: brought.generation,
        jkt: brought.jkt,
        // Never earlier than it was. A clock that is behind today would
        // otherwise leave a session that looks long unused tomorrow.
        refreshed: now.max(row.refreshed),
        expires: row.expires,
        key_checked: match brought.look {
            Look::There => Some(now),
            _ => row.key_checked,
        },
    };
    Verdict::Move(change, row.grant(generation, row.expires, now))
}

/// What [`Seen`] remembers of one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recall {
    /// The highest generation an access token was accepted of. 0 for none:
    /// no token is of generation 0.
    pub seen: u32,
    /// How many milliseconds ago the generation the session is at was last
    /// given out, at the least.
    pub given_ago: u64,
    /// The same of the generation that was brought last.
    pub brought_ago: u64,
    /// This generation and any after it were given out less than 25 minutes
    /// ago. The highest there could be if none is known to have been.
    pub young_from: u32,
}

/// What is remembered of the sessions in use: which generation each has been
/// seen to use, and when it was last given one.
///
/// Only a session's own client can put it here, with a token and a proof
/// that were both good, so a stranger adds nothing. Whoever holds an account
/// here could, by signing in over and over, so there is a most: 1,024
/// sessions, some 170 KB. Past that the one longest without a request is
/// forgotten. What is not remembered is taken for whatever is best for the
/// client, so that a second holder of its token may be noticed one refresh
/// later, but for one thing: a token from before the one that it brings next is
/// refused, as after a start.
#[derive(Debug, Default)]
pub struct Seen {
    sessions: BTreeMap<SessionId, Known>,
    /// The latest time a generation may have been given out that is not
    /// remembered: when the server started, until something is forgotten.
    unknown_until: u64,
    /// Counts the times anything was noted, to tell which was longest ago.
    count: u64,
}

/// What is remembered of a session, and when that was last added to.
#[derive(Debug, Clone, Copy)]
struct Known {
    seen: u32,
    given: u64,
    /// The generation that was brought last, and when it was last given that.
    brought: u32,
    before: u64,
    /// What it was given at two times that are ten minutes apart or more, the
    /// older of them first.
    marks: [Option<Mark>; 2],
    touched: u64,
}

/// When a generation was given out. Any after it was given out later.
#[derive(Debug, Clone, Copy)]
struct Mark {
    generation: u32,
    at: u64,
}

impl Seen {
    /// Nothing remembered, as when the server starts.
    pub fn new() -> Seen {
        Seen::default()
    }

    /// An access token of this session and generation was accepted, its
    /// proof too. An older one still on its way lowers nothing. There is no
    /// need to note a refresh token: the row has always gone past the
    /// generation of one that was accepted.
    pub fn note(&mut self, session: SessionId, generation: u32) {
        let known = self.known(session);
        known.seen = known.seen.max(generation);
    }

    /// The session was given the generation it is at, for the first time or
    /// again: after [`Verdict::Move`] and [`Verdict::Again`] alike, once
    /// what was to be written is written, and before the answer is sent.
    /// `generation` and `brought` are the row's, as it is then. The first time
    /// that one is brought, it is what the session had been given until now.
    ///
    /// Two requests can get here in the other order than they looked at the
    /// clock, so the time never goes back.
    pub fn gave(&mut self, session: SessionId, generation: u32, brought: u32, now_ms: u64) {
        let known = self.known(session);
        if brought > known.brought {
            known.brought = brought;
            known.before = known.given;
        }
        // The same generation given again counts as much as a new one: it is a
        // token made just now, though the first of them may be long gone.
        match &mut known.marks {
            [_, Some(newer)] if now_ms.saturating_sub(newer.at) < MARKS_MS => {
                newer.generation = newer.generation.min(generation);
            }
            [older, newer] => {
                *older = *newer;
                let at = now_ms;
                *newer = Some(Mark { generation, at });
            }
        }
        known.given = known.given.max(now_ms);
    }

    /// The session has been ended.
    pub fn forget(&mut self, session: &SessionId) {
        self.sessions.remove(session);
    }

    /// What is remembered of the session.
    pub fn recall(&self, session: &SessionId, now_ms: u64) -> Recall {
        let (seen, given, before, marks) = match self.sessions.get(session) {
            Some(known) => (known.seen, known.given, known.before, known.marks),
            None => (0, self.unknown_until, self.unknown_until, [None; 2]),
        };
        let young = marks
            .into_iter()
            .flatten()
            .filter(|mark| now_ms.saturating_sub(mark.at) < ACCESS_LIFE / 1000)
            .map(|mark| mark.generation)
            .min();
        Recall {
            seen,
            given_ago: now_ms.saturating_sub(given),
            brought_ago: now_ms.saturating_sub(before),
            young_from: young.unwrap_or(u32::MAX),
        }
    }

    /// The place of a session, made if it has none, and marked as just used.
    fn known(&mut self, session: SessionId) -> &mut Known {
        if self.sessions.len() >= MAX_SEEN && !self.sessions.contains_key(&session) {
            let oldest = self
                .sessions
                .iter()
                .min_by_key(|(_, known)| known.touched)
                .map(|(session, known)| (*session, known.given));
            if let Some((oldest, given)) = oldest {
                self.sessions.remove(&oldest);
                self.unknown_until = self.unknown_until.max(given);
            }
        }
        self.count += 1;
        let known = self.sessions.entry(session).or_insert(Known {
            seen: 0,
            given: self.unknown_until,
            brought: 0,
            before: self.unknown_until,
            marks: [None; 2],
            touched: 0,
        });
        known.touched = self.count;
        known
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solarpds_drisl::sha256;
    use solarpds_repo::token::base64url;

    const NOW: u64 = 1_798_000_000 * SECOND + 123_456;
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
    const CLIENT: &str = "https://app.example/client-metadata.json";
    /// Nothing seen of the session, and nothing given for an hour.
    const QUIET: Recall = Recall {
        seen: 0,
        given_ago: 3_600_000,
        brought_ago: 3_600_000,
        young_from: u32::MAX,
    };

    /// A code just made, for a client that has no key.
    fn code_row() -> Row<'static> {
        Row {
            client_id: CLIENT,
            jkt: None,
            redirect_uri: Some("https://app.example/callback"),
            challenge: Some(CHALLENGE),
            refreshes: true,
            generation: 0,
            brought: 0,
            created: NOW,
            refreshed: NOW,
            expires: session_end(NOW, false),
            key_checked: None,
        }
    }

    fn code() -> CodeBrought<'static> {
        CodeBrought {
            client_id: CLIENT,
            jkt: "key",
            redirect_uri: "https://app.example/callback",
            verifier: VERIFIER,
            replayed_proof: false,
        }
    }

    /// A session at `generation`, for a client that has no key.
    fn row(generation: u32) -> Row<'static> {
        Row {
            jkt: Some("key"),
            redirect_uri: None,
            challenge: None,
            generation,
            brought: generation.saturating_sub(1),
            ..code_row()
        }
    }

    /// The same for a client that has one.
    fn keyed_row(generation: u32) -> Row<'static> {
        Row {
            expires: session_end(NOW, true),
            key_checked: Some(NOW),
            ..row(generation)
        }
    }

    fn token(generation: u32) -> RefreshBrought<'static> {
        RefreshBrought {
            client_id: CLIENT,
            jkt: "key",
            generation,
            replayed_proof: false,
            look: Look::Nothing,
        }
    }

    /// The generation the tokens of a verdict are of.
    fn granted(verdict: Verdict<'_>) -> Option<u32> {
        match verdict {
            Verdict::Move(_, grant) | Verdict::Again(grant) => Some(grant.generation),
            _ => None,
        }
    }

    #[test]
    fn a_good_code_binds_the_key_and_goes_to_generation_1() {
        let verdict = judge_code(&code_row(), &code(), true, NOW + MINUTE);
        let now = (NOW + MINUTE) / SECOND;
        assert_eq!(
            verdict,
            Verdict::Move(
                Change {
                    generation: 1,
                    brought: 0,
                    jkt: "key",
                    refreshed: NOW + MINUTE,
                    expires: NOW + 14 * DAY,
                    key_checked: None,
                },
                Grant {
                    generation: 1,
                    issued: now,
                    expires: now + 1500,
                    refreshes: true,
                }
            )
        );
    }

    #[test]
    fn a_code_with_anything_wrong_is_spent() {
        let bound = Row {
            jkt: Some("key"),
            ..code_row()
        };
        assert_eq!(granted(judge_code(&bound, &code(), true, NOW)), Some(1));
        let wrong: [fn(&mut CodeBrought<'static>); 6] = [
            |b| b.client_id = "https://app.example/client-metadata.jso",
            |b| b.jkt = "another",
            |b| b.redirect_uri = "https://app.example/callback/",
            |b| b.verifier = CHALLENGE,
            |b| b.verifier = "",
            |b| b.redirect_uri = "",
        ];
        for change in wrong {
            let mut brought = code();
            change(&mut brought);
            for awake in [true, false] {
                let verdict = judge_code(&bound, &brought, awake, NOW);
                assert!(matches!(verdict, Verdict::End(_)), "{brought:?}");
            }
            brought.replayed_proof = true;
            let verdict = judge_code(&bound, &brought, true, NOW);
            assert_eq!(verdict, Verdict::Replayed);
        }
        // A row that lost either of these can be nobody's code.
        for row in [
            Row {
                redirect_uri: None,
                ..code_row()
            },
            Row {
                challenge: None,
                ..code_row()
            },
        ] {
            let verdict = judge_code(&row, &code(), true, NOW);
            assert!(matches!(verdict, Verdict::End(_)));
        }
    }

    #[test]
    fn a_verifier_short_enough_to_guess_is_refused_though_it_matches() {
        for (len, good) in [
            (0, false),
            (42, false),
            (43, true),
            (128, true),
            (129, false),
        ] {
            let verifier = "v".repeat(len);
            let challenge = base64url(&sha256(verifier.as_bytes()));
            let row = Row {
                challenge: Some(&challenge),
                ..code_row()
            };
            let brought = CodeBrought {
                verifier: &verifier,
                ..code()
            };
            let verdict = judge_code(&row, &brought, true, NOW);
            assert_eq!(granted(verdict), good.then_some(1), "{len}");
        }
    }

    #[test]
    fn a_code_is_good_for_five_minutes_and_age_alone_is_not_held_against_it_asleep() {
        let judge = |awake, now| judge_code(&code_row(), &code(), awake, now);
        assert_eq!(granted(judge(true, NOW + 5 * MINUTE)), Some(1));
        let late = NOW + 5 * MINUTE + 1;
        assert!(matches!(judge(true, late), Verdict::End(_)));
        assert_eq!(judge(false, late), Verdict::Later);
        // Made by a clock that ran ahead: no age at all.
        assert_eq!(granted(judge(true, NOW - DAY)), Some(1));
        let replayed = CodeBrought {
            replayed_proof: true,
            ..code()
        };
        let verdict = judge_code(&code_row(), &replayed, true, late);
        assert_eq!(verdict, Verdict::Replayed);
    }

    #[test]
    fn allow_pressed_again_gets_the_same_code_only_until_it_is_brought() {
        assert!(code_row().code_is_open(NOW + 5 * MINUTE));
        assert!(!code_row().code_is_open(NOW + 5 * MINUTE + 1));
        // A code already exchanged would end the session if it were given
        // out again.
        assert!(!row(1).code_is_open(NOW));
    }

    #[test]
    fn a_code_used_twice_ends_the_session_for_ten_minutes_and_not_later() {
        for generation in [1, 2, 900] {
            let row = row(generation);
            let replayed = CodeBrought {
                replayed_proof: true,
                ..code()
            };
            for now in [NOW, NOW + 10 * MINUTE] {
                let verdict = judge_code(&row, &code(), true, now);
                assert!(matches!(verdict, Verdict::End(_)));
                let verdict = judge_code(&row, &replayed, true, now);
                assert_eq!(verdict, Verdict::Replayed);
            }
            for now in [NOW + 10 * MINUTE + 1, NOW + 300 * DAY] {
                for brought in [code(), replayed] {
                    let verdict = judge_code(&row, &brought, true, now);
                    assert!(matches!(verdict, Verdict::Refuse(_)));
                }
            }
        }
    }

    #[test]
    fn a_client_that_may_not_refresh_has_a_session_as_long_as_its_token() {
        let once = Row {
            refreshes: false,
            ..code_row()
        };
        let now = NOW + MINUTE;
        let Verdict::Move(change, grant) = judge_code(&once, &code(), true, now) else {
            panic!()
        };
        assert_eq!(change.expires, now + 25 * MINUTE);
        assert_eq!(grant.expires, change.expires / SECOND);
        assert!(!grant.refreshes);
        let row = Row {
            refreshes: false,
            expires: change.expires,
            ..row(1)
        };
        assert!(!row.is_over(now + 25 * MINUTE - SECOND));
        assert!(row.is_over(now + 25 * MINUTE));
        let verdict = judge_refresh(&row, &token(1), QUIET, true, now);
        assert!(matches!(verdict, Verdict::Refuse(_)));
    }

    #[test]
    fn a_refresh_goes_to_the_next_generation_and_does_not_put_the_end_off() {
        let now = NOW + DAY;
        let verdict = judge_refresh(&row(7), &token(7), QUIET, true, now);
        assert_eq!(
            verdict,
            Verdict::Move(
                Change {
                    generation: 8,
                    brought: 7,
                    jkt: "key",
                    refreshed: now,
                    expires: NOW + 14 * DAY,
                    key_checked: None,
                },
                Grant {
                    generation: 8,
                    issued: now / SECOND,
                    expires: now / SECOND + 1500,
                    refreshes: true,
                }
            )
        );
    }

    #[test]
    fn a_refresh_whose_answer_was_never_used_gets_another_however_late() {
        let now = NOW + DAY;
        for seen in [0, 5, 7] {
            let recall = Recall { seen, ..QUIET };
            let Verdict::Move(change, grant) = judge_refresh(&row(8), &token(7), recall, true, now)
            else {
                panic!()
            };
            assert_eq!((change.generation, change.brought), (9, 7));
            assert_eq!((grant.generation, change.refreshed), (9, now));
            // As often as it is lost.
            let row = Row {
                generation: 9,
                ..row(8)
            };
            let verdict = judge_refresh(&row, &token(7), recall, true, now);
            assert_eq!(granted(verdict), Some(10));
            // Whoever has the one that went astray shows it by bringing it.
            let verdict = judge_refresh(&row, &token(8), recall, true, now);
            assert!(matches!(verdict, Verdict::End(_)));
            // And by using what came with it, once the client comes again.
            let used = Recall { seen: 8, ..QUIET };
            let verdict = judge_refresh(&row, &token(7), used, true, now);
            assert!(matches!(verdict, Verdict::End(_)));
        }
    }

    #[test]
    fn a_proof_used_before_moves_nothing() {
        let judge = |generation, given_ago| {
            let recall = Recall { given_ago, ..QUIET };
            let brought = RefreshBrought {
                replayed_proof: true,
                ..token(generation)
            };
            judge_refresh(&row(8), &brought, recall, true, NOW)
        };
        for given_ago in [0, 120_000] {
            // What was sent before is answered as it was before.
            let verdict = judge(7, given_ago);
            assert!(matches!(verdict, Verdict::Again(_)));
            assert_eq!(granted(verdict), Some(8));
            // What was in that answer is not taken with the same proof.
            assert_eq!(judge(8, given_ago), Verdict::Replayed);
            assert_eq!(judge(9, given_ago), Verdict::Replayed);
        }
    }

    #[test]
    fn once_the_answer_was_used_the_token_before_is_taken_for_a_minute() {
        let judge = |given_ago, replayed_proof| {
            let recall = Recall {
                seen: 8,
                given_ago,
                ..QUIET
            };
            let brought = RefreshBrought {
                replayed_proof,
                ..token(7)
            };
            judge_refresh(&row(8), &brought, recall, true, NOW)
        };
        for replayed in [false, true] {
            assert_eq!(granted(judge(0, replayed)), Some(8));
            assert_eq!(granted(judge(59_999, replayed)), Some(8));
        }
        assert!(matches!(judge(60_000, false), Verdict::End(_)));
        assert_eq!(judge(60_000, true), Verdict::Replayed);
    }

    #[test]
    fn a_token_two_generations_old_ends_the_session_once_the_minute_is_over() {
        for generation in [1, 5, 6] {
            for recall in [
                QUIET,
                Recall {
                    given_ago: 0,
                    ..QUIET
                },
            ] {
                let verdict = judge_refresh(&row(8), &token(generation), recall, true, NOW);
                assert!(matches!(verdict, Verdict::End(_)));
                let replayed = RefreshBrought {
                    replayed_proof: true,
                    ..token(generation)
                };
                let verdict = judge_refresh(&row(8), &replayed, recall, true, NOW);
                assert_eq!(verdict, Verdict::Replayed);
            }
        }
    }

    #[test]
    fn a_token_that_others_overtook_is_told_to_wait_for_a_minute_and_given_nothing() {
        let judge = |generation, given_ago, brought_ago, replayed_proof| {
            let recall = Recall {
                seen: 20,
                given_ago,
                brought_ago,
                ..QUIET
            };
            let brought = RefreshBrought {
                replayed_proof,
                ..token(generation)
            };
            judge_refresh(&row(20), &brought, recall, true, NOW)
        };
        // 19 was brought last, so 18 was overtaken by two and 12 by eight.
        for generation in 12..=18 {
            for (given_ago, brought_ago) in [(0, 0), (0, 59_999), (59_999, 59_999)] {
                let verdict = judge(generation, given_ago, brought_ago, false);
                assert_eq!(verdict, Verdict::Overtaken, "{generation}");
                let verdict = judge(generation, given_ago, brought_ago, true);
                assert_eq!(verdict, Verdict::Replayed, "{generation}");
            }
            let verdict = judge(generation, 0, 60_000, false);
            assert!(matches!(verdict, Verdict::End(_)), "{generation}");
        }
        for generation in 1..12 {
            let verdict = judge(generation, 0, 0, false);
            assert!(matches!(verdict, Verdict::End(_)), "{generation}");
        }
    }

    #[test]
    fn a_token_from_the_future_of_a_store_put_back_is_caught_up_with() {
        let verdict = judge_refresh(&row(3), &token(9), QUIET, true, NOW);
        assert_eq!(granted(verdict), Some(10));
        assert!(matches!(verdict, Verdict::Move(..)));
        // Put back to when it was a code whose key was known, and to when
        // it was not. Nothing but the key ties a refresh token to its
        // client, so the second is nobody's.
        let mut code = Row {
            jkt: Some("key"),
            ..code_row()
        };
        let verdict = judge_refresh(&code, &token(1), QUIET, true, NOW);
        assert_eq!(granted(verdict), Some(2));
        code.jkt = None;
        let verdict = judge_refresh(&code, &token(1), QUIET, true, NOW);
        assert!(matches!(verdict, Verdict::Refuse(_)));
    }

    #[test]
    fn the_last_generation_there_can_be_does_not_wrap_round() {
        let last = u32::MAX;
        let verdict = judge_refresh(&row(last), &token(last), QUIET, true, NOW);
        assert_eq!(granted(verdict), Some(last));
        let verdict = judge_refresh(&row(0), &token(last), QUIET, true, NOW);
        assert_eq!(granted(verdict), Some(last));
    }

    #[test]
    fn another_client_or_another_key_is_refused_and_ends_nothing() {
        // Even with a token so old that its own client would end it.
        for generation in [1, 7, 8, 9] {
            for look in [Look::Nothing, Look::Gone] {
                for (client_id, jkt) in [(CLIENT, "another"), ("https://evil.example/", "key")] {
                    let brought = RefreshBrought {
                        client_id,
                        jkt,
                        look,
                        ..token(generation)
                    };
                    let verdict = judge_refresh(&row(8), &brought, QUIET, true, NOW);
                    assert!(matches!(verdict, Verdict::Refuse(_)));
                }
            }
        }
    }

    #[test]
    fn a_session_past_its_end_is_over_and_nothing_is_written() {
        let end = NOW + 14 * DAY;
        for (generation, seen) in [(8, 0), (7, 0)] {
            let judge = |awake, now| {
                let recall = Recall { seen, ..QUIET };
                judge_refresh(&row(8), &token(generation), recall, awake, now)
            };
            assert_eq!(granted(judge(true, end - SECOND)), Some(9));
            assert!(matches!(judge(true, end), Verdict::Refuse(_)));
            assert_eq!(judge(false, end), Verdict::Later);
        }
        // Used twice is used twice, whatever the time.
        let verdict = judge_refresh(&row(8), &token(6), QUIET, false, end);
        assert!(matches!(verdict, Verdict::End(_)));
    }

    #[test]
    fn an_access_token_never_outlives_its_session() {
        let end = NOW + 14 * DAY;
        for left in [1, 2, 60, 1499, 1500, 1501] {
            let now = end - left * SECOND;
            for generation in [7, 8] {
                let verdict = judge_refresh(&row(8), &token(generation), QUIET, true, now);
                let (Verdict::Move(_, grant) | Verdict::Again(grant)) = verdict else {
                    panic!("{verdict:?}")
                };
                assert_eq!(grant.expires_in(), left.min(1500));
                assert!(grant.expires <= end / SECOND);
            }
        }
        // The part of a second at the end is too short for a token, so the
        // session is over with it.
        assert!(row(8).is_over(end - 123_456));
        assert!(!row(8).is_over(end - 123_457));
    }

    #[test]
    fn a_session_with_a_key_ends_after_two_years_or_ninety_days_unused() {
        let judge = |row: &Row<'static>, awake, now| {
            let brought = RefreshBrought {
                look: Look::There,
                ..token(8)
            };
            judge_refresh(row, &brought, QUIET, awake, now)
        };
        let row = keyed_row(8);
        assert_eq!(granted(judge(&row, true, NOW + 90 * DAY - 1)), Some(9));
        assert!(matches!(
            judge(&row, true, NOW + 90 * DAY),
            Verdict::Refuse(_)
        ));
        assert_eq!(judge(&row, false, NOW + 90 * DAY), Verdict::Later);
        let end = NOW + 730 * DAY;
        let used = Row {
            refreshed: end - DAY,
            ..row
        };
        assert_eq!(granted(judge(&used, true, end - SECOND)), Some(9));
        assert!(matches!(judge(&used, true, end), Verdict::Refuse(_)));
        // One without a key has fourteen days in all, used or not.
        assert!(!self::row(8).is_over(NOW + 14 * DAY - SECOND));
    }

    #[test]
    fn a_clock_that_is_behind_does_not_leave_the_session_looking_unused() {
        let row = keyed_row(8);
        let behind = NOW - 200 * DAY;
        let Verdict::Move(change, _) = judge_refresh(&row, &token(8), QUIET, false, behind) else {
            panic!()
        };
        assert_eq!(change.refreshed, NOW);
        let later = Row {
            generation: 9,
            refreshed: change.refreshed,
            ..row
        };
        assert!(!later.is_over(NOW + DAY));
    }

    #[test]
    fn the_clients_key_is_looked_at_again_after_six_hours() {
        let due = |row: Row<'_>, now| {
            let hour = Hour { now, behind: false };
            row.look_is_due(hour, &QUIET)
        };
        assert!(!due(keyed_row(8), NOW + 6 * HOUR));
        assert!(due(keyed_row(8), NOW + 6 * HOUR + 1));
        assert!(!due(row(8), NOW + 600 * DAY));
        // Read by a clock that was far ahead, and has been put right.
        assert!(due(keyed_row(8), NOW - 6 * HOUR - 1));
        assert!(!due(keyed_row(8), NOW - 6 * HOUR));
        let now = NOW + 7 * HOUR;
        let judge = |look| {
            let brought = RefreshBrought { look, ..token(8) };
            judge_refresh(&keyed_row(8), &brought, QUIET, true, now)
        };
        let checked = |verdict| match verdict {
            Verdict::Move(change, _) => change.key_checked,
            _ => panic!("{verdict:?}"),
        };
        assert_eq!(checked(judge(Look::There)), Some(now));
        assert_eq!(checked(judge(Look::Nothing)), Some(NOW));
        assert!(matches!(judge(Look::Gone), Verdict::End(_)));
    }

    #[test]
    fn a_document_is_read_again_before_the_app_is_stopped_for_it_whatever_the_clock_says() {
        // Every mix of how far off the newest post, the last refresh and the
        // last look are, and of how long ago the last tokens were given.
        let far = [0, 7 * HOUR, 3 * DAY, 4 * DAY, 29 * DAY, 31 * DAY, 80 * DAY];
        for behind in [false, true] {
            for post in far {
                for looked in far {
                    for used in far {
                        for ago in far {
                            let row = Row {
                                key_checked: Some(NOW + looked),
                                refreshed: NOW + looked + used,
                                ..keyed_row(8)
                            };
                            let recall = Recall {
                                given_ago: ago / 1000,
                                ..QUIET
                            };
                            let hour = Hour {
                                now: NOW + post,
                                behind,
                            };
                            let now = hour.for_session(row.refreshed, &recall);
                            let verdict = judge_refresh(&row, &token(8), recall, true, now);
                            if verdict == Verdict::Later {
                                assert!(row.look_is_due(hour, &recall), "{row:?} {hour:?} {ago}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_document_is_not_read_at_every_refresh_while_the_clock_is_behind() {
        // The post is dated 90 days ahead, and the document was read an hour
        // ago by the session's time, which is ten days past the post.
        let post = NOW + 90 * DAY;
        let hour = Hour {
            now: post,
            behind: true,
        };
        let row = Row {
            key_checked: Some(post + 10 * DAY),
            refreshed: post + 10 * DAY + HOUR,
            ..keyed_row(8)
        };
        let ago = |given_ago| Recall { given_ago, ..QUIET };
        assert!(!row.look_is_due(hour, &ago(0)));
        assert!(!row.look_is_due(hour, &ago(5 * 3_600_000)));
        assert!(row.look_is_due(hour, &ago(5 * 3_600_000 + 1)));
    }

    #[test]
    fn a_document_that_cannot_be_had_is_done_without_for_72_hours() {
        let judge = |generation, look, now| {
            let brought = RefreshBrought {
                look,
                ..token(generation)
            };
            judge_refresh(&keyed_row(8), &brought, QUIET, true, now)
        };
        for generation in [7, 8] {
            let on_time = judge(generation, Look::Nothing, NOW + 72 * HOUR);
            assert_eq!(granted(on_time), Some(9));
            let late = NOW + 72 * HOUR + 1;
            assert_eq!(judge(generation, Look::Nothing, late), Verdict::Later);
            assert_eq!(granted(judge(generation, Look::There, late)), Some(9));
        }
        // A client with no key has no document to look at.
        let verdict = judge_refresh(&row(8), &token(8), QUIET, true, NOW + 9 * DAY);
        assert_eq!(granted(verdict), Some(9));
    }

    #[test]
    fn a_proof_used_before_never_ends_a_session_whatever_else_is_wrong() {
        // Every mix of what can be wrong at once.
        for row in [row(0), row(8), keyed_row(8), code_row()] {
            for generation in 0..12 {
                for look in [Look::Nothing, Look::There, Look::Gone] {
                    for seen in [0, 7, 8, 9] {
                        for given_ago in [0, 60_000] {
                            for now in [0, NOW, NOW + 4 * DAY, NOW + 800 * DAY] {
                                for awake in [true, false] {
                                    let brought = RefreshBrought {
                                        generation,
                                        look,
                                        replayed_proof: true,
                                        ..token(0)
                                    };
                                    let recall = Recall {
                                        seen,
                                        given_ago,
                                        ..QUIET
                                    };
                                    let verdict = judge_refresh(&row, &brought, recall, awake, now);
                                    assert!(!matches!(verdict, Verdict::End(_)));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_token_is_revoked_by_its_own_client_or_by_one_that_says_nothing() {
        let row = row(3);
        assert!(row.may_be_ended_by(None, None));
        assert!(row.may_be_ended_by(Some(CLIENT), None));
        assert!(row.may_be_ended_by(None, Some("key")));
        assert!(row.may_be_ended_by(Some(CLIENT), Some("key")));
        assert!(!row.may_be_ended_by(Some("https://evil.example/"), Some("key")));
        assert!(!row.may_be_ended_by(Some(CLIENT), Some("another")));
        assert!(!row.may_be_ended_by(None, Some("another")));
        assert!(!code_row().may_be_ended_by(None, Some("key")));
    }

    fn id(number: u32) -> SessionId {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&number.to_be_bytes());
        SessionId::from_bytes(bytes)
    }

    #[test]
    fn the_highest_generation_is_remembered_whatever_order_requests_come_in() {
        let mut seen = Seen::new();
        for generation in [2, 5, 3, 4] {
            seen.note(id(1), generation);
        }
        assert_eq!(seen.recall(&id(1), 100_000).seen, 5);
        assert_eq!(seen.recall(&id(2), 100_000).seen, 0);
        seen.gave(id(1), 5, 4, 70_000);
        let recall = Recall {
            seen: 5,
            given_ago: 30_000,
            // It may have been given one just before the server started.
            brought_ago: 100_000,
            young_from: 5,
        };
        assert_eq!(seen.recall(&id(1), 100_000), recall);
        seen.forget(&id(1));
        assert_eq!(seen.recall(&id(1), 100_000).seen, 0);
    }

    #[test]
    fn when_the_one_brought_last_was_last_given_is_remembered_beside_the_last() {
        let mut seen = Seen::new();
        let ago = |seen: &Seen, now_ms| {
            let recall = seen.recall(&id(1), now_ms);
            (recall.given_ago, recall.brought_ago)
        };
        // Until something is known, it may be as late as the start.
        assert_eq!(ago(&seen, 5000), (5000, 5000));
        // 3 was brought and 4 given, and again, to another page.
        seen.gave(id(1), 4, 3, 10_000);
        seen.gave(id(1), 4, 3, 20_000);
        assert_eq!(ago(&seen, 25_000), (5000, 25_000));
        // 4 is brought. The answer is lost, and it is brought twice more.
        for (now, given_ago) in [(50_000, 0), (150_000, 0), (300_000, 0)] {
            seen.gave(id(1), 5, 4, now);
            assert_eq!(ago(&seen, now), (given_ago, now - 20_000));
        }
        // The last one given for it is, and then the time is that one's.
        seen.gave(id(1), 8, 7, 400_000);
        assert_eq!(ago(&seen, 400_000), (0, 100_000));
        // A request that looked at the clock first and came last.
        seen.gave(id(1), 9, 8, 390_000);
        assert_eq!(ago(&seen, 400_000), (0, 0));
    }

    #[test]
    fn what_was_given_in_the_last_ten_minutes_is_known_to_be_young() {
        const MINUTE_MS: u64 = 60_000;
        let mut seen = Seen::new();
        let from = |seen: &Seen, minutes| {
            let recall = seen.recall(&id(1), minutes * MINUTE_MS);
            recall.young_from
        };
        // Nothing is known of what was given before the start.
        assert_eq!(from(&seen, 1), u32::MAX);
        seen.note(id(1), 9);
        assert_eq!(from(&seen, 1), u32::MAX);
        // One that came with a sign-in is of generation 1, and that is known
        // from the first moment.
        seen.gave(id(1), 1, 0, 0);
        assert_eq!(from(&seen, 0), 1);
        assert_eq!(from(&seen, 24), 1);
        assert_eq!(from(&seen, 25), u32::MAX);
        // No other is noted for ten minutes.
        for (generation, minutes) in [(2, 1), (3, 5), (4, 9)] {
            seen.gave(id(1), generation, generation - 1, minutes * MINUTE_MS);
            assert_eq!(from(&seen, 9), 1);
        }
        // What is given again is noted as much as what is new.
        seen.gave(id(1), 4, 3, 10 * MINUTE_MS);
        // This is given for one that was brought before, its answer lost.
        seen.gave(id(1), 5, 3, 11 * MINUTE_MS);
        seen.gave(id(1), 6, 5, 19 * MINUTE_MS);
        assert_eq!(from(&seen, 24), 1);
        assert_eq!(from(&seen, 25), 4);
        // The oldest of three is let go of. It was twenty minutes old.
        seen.gave(id(1), 7, 6, 20 * MINUTE_MS);
        assert_eq!(from(&seen, 20), 4);
        assert_eq!(from(&seen, 34), 4);
        assert_eq!(from(&seen, 35), 7);
        assert_eq!(from(&seen, 45), u32::MAX);
        // One that comes to be noted after the next was is not forgotten.
        seen.gave(id(1), 6, 5, 20 * MINUTE_MS);
        assert_eq!(from(&seen, 35), 6);
        seen.forget(&id(1));
        assert_eq!(from(&seen, 20), u32::MAX);
    }

    #[test]
    fn a_request_that_looked_at_the_clock_first_and_came_last_does_not_shorten_the_minute() {
        // One was given 8 at 100 s. Another had looked at the clock at 45 s,
        // and waited its turn since. A third is still on its way.
        let mut seen = Seen::new();
        seen.gave(id(1), 8, 7, 100_000);
        seen.gave(id(1), 8, 7, 45_000);
        seen.note(id(1), 8);
        let recall = seen.recall(&id(1), 110_000);
        assert_eq!(recall.given_ago, 10_000);
        let verdict = judge_refresh(&row(8), &token(7), recall, true, NOW);
        assert_eq!(granted(verdict), Some(8));
    }

    #[test]
    fn a_session_not_remembered_may_have_moved_until_the_server_started() {
        // One request took the row on, the server started again, and the
        // new token was used. The other request of the pair is still on its
        // way, and must be answered as it would have been.
        let mut seen = Seen::new();
        seen.note(id(1), 8);
        let judge = |now_ms| {
            let recall = seen.recall(&id(1), now_ms);
            judge_refresh(&row(8), &token(7), recall, true, NOW)
        };
        assert_eq!(granted(judge(20_000)), Some(8));
        assert!(matches!(judge(60_000), Verdict::End(_)));
    }

    #[test]
    fn at_the_most_the_session_longest_without_a_request_is_forgotten() {
        let mut seen = Seen::new();
        for number in 0..1024 {
            seen.gave(id(number), 9, 8, 1000 + u64::from(number));
            seen.note(id(number), 9);
        }
        seen.note(id(0), 9);
        for number in 5000..5010 {
            seen.gave(id(number), 9, 8, 500_000);
        }
        assert_eq!(seen.sessions.len(), 1024);
        assert_eq!(seen.recall(&id(0), 0).seen, 9, "used since");
        for number in 1..=10 {
            // Forgotten, but not that something was.
            let recall = seen.recall(&id(number), 30_000);
            assert_eq!(recall.seen, 0);
            assert_eq!(recall.given_ago, 30_000 - 1010);
        }
        assert_eq!(seen.recall(&id(11), 0).seen, 9);
    }

    #[test]
    fn at_the_most_a_session_that_is_remembered_pushes_nobody_out() {
        let mut seen = Seen::new();
        for number in 0..1024 {
            seen.note(id(number), 9);
        }
        for number in (0..1024).rev() {
            seen.note(id(number), 9);
            seen.gave(id(number), 9, 8, 1000);
        }
        for number in 0..1024 {
            assert_eq!(seen.recall(&id(number), 0).seen, 9, "{number}");
        }
    }

    #[test]
    fn what_may_have_been_given_out_is_not_put_back_by_forgetting_an_earlier_one() {
        // The first to go was given its tokens at 90 s. The next has only
        // used what it had, and what is known of it is from before that.
        let mut seen = Seen::new();
        seen.gave(id(0), 9, 8, 90_000);
        for number in 1..=1025 {
            seen.note(id(number), 9);
        }
        assert_eq!(seen.recall(&id(0), 100_000).given_ago, 10_000);
        assert_eq!(seen.recall(&id(1), 100_000).given_ago, 10_000);
    }

    #[test]
    fn what_is_forgotten_signs_nobody_out() {
        let mut seen = Seen::new();
        seen.gave(id(0), 8, 7, 100_000);
        for number in 1..=1024 {
            seen.gave(id(number), 8, 7, 100_001);
        }
        // Its new token is used, and then the slow half of the pair comes.
        seen.note(id(0), 8);
        let recall = seen.recall(&id(0), 159_000);
        let verdict = judge_refresh(&row(8), &token(7), recall, true, NOW);
        assert_eq!(granted(verdict), Some(8));
        // A client that never got its answer is known by nothing at all.
        let recall = seen.recall(&id(9999), u64::MAX);
        let verdict = judge_refresh(&row(8), &token(7), recall, true, NOW);
        assert_eq!(granted(verdict), Some(9));
    }

    #[test]
    fn how_late_it_is_for_a_session_is_said_by_the_clock_or_by_its_own_row() {
        let ago = |ms| Recall {
            given_ago: ms,
            ..QUIET
        };
        let right = Hour {
            now: NOW,
            behind: false,
        };
        let behind = Hour {
            behind: true,
            ..right
        };
        // With the clock right the row counts only where it is later, and
        // then stands still.
        for (refreshed, now) in [(NOW - DAY, NOW), (NOW + DAY, NOW + DAY)] {
            assert_eq!(right.for_session(refreshed, &ago(5000)), now);
            // The row's last refresh is no matter to a code not yet brought.
            let code = Row {
                created: refreshed,
                refreshed: NOW + 2 * DAY,
                ..code_row()
            };
            assert_eq!(right.for_code(&code, &ago(5000)), now);
        }
        // With it behind, what has gone by since is added, unless what is
        // written down says that it is later still.
        for (refreshed, now) in [
            (NOW - DAY, NOW),
            (NOW - SECOND, NOW + 4 * SECOND),
            (NOW + 90 * DAY, NOW + 90 * DAY + 5 * SECOND),
        ] {
            assert_eq!(behind.for_session(refreshed, &ago(5000)), now);
        }
        // Not for a code that nobody has brought: of that it is not known.
        for (created, now) in [(NOW - DAY, NOW), (NOW + 90 * DAY, NOW + 90 * DAY)] {
            let code = Row {
                created,
                refreshed: created,
                ..code_row()
            };
            assert_eq!(behind.for_code(&code, &ago(5000)), now);
            // One that was brought is as old as the session has got.
            let used = Row {
                refreshed: created + 5 * DAY,
                generation: 1,
                ..code
            };
            let later = created + 5 * DAY + 5 * SECOND;
            for hour in [behind, right] {
                assert_eq!(hour.for_code(&used, &ago(5000)), later);
            }
        }
    }

    #[test]
    fn a_code_just_used_ends_its_session_and_an_old_one_does_not_whatever_the_clock_says() {
        // The newest post is a day older than the sign-in, or the clock says
        // so, or the sign-in was dated by one that was months ahead. The
        // server has just started.
        for (now, behind) in [
            (NOW - DAY, true),
            (NOW - DAY, false),
            (NOW - 90 * DAY, true),
            (NOW - 90 * DAY, false),
        ] {
            let hour = Hour { now, behind };
            let judge = |since: u64, ago: u64| {
                let used = Row {
                    generation: 1,
                    refreshed: NOW + since,
                    ..code_row()
                };
                let recall = Recall {
                    given_ago: ago / 1000,
                    ..QUIET
                };
                judge_code(&used, &code(), false, hour.for_code(&used, &recall))
            };
            assert!(matches!(judge(SECOND, 9 * MINUTE), Verdict::End(_)));
            assert!(matches!(judge(SECOND, 10 * MINUTE), Verdict::Refuse(_)));
            assert!(matches!(judge(5 * DAY, 0), Verdict::Refuse(_)));
        }
    }

    #[test]
    fn an_access_token_is_over_by_its_date_or_by_what_is_remembered() {
        let judge = |generation, ends: u64, (ago, before): (u64, u64), refreshed, young_from| {
            let recall = Recall {
                seen: 0,
                given_ago: ago / 1000,
                brought_ago: before / 1000,
                young_from,
            };
            let hour = Hour {
                now: NOW,
                behind: false,
            };
            let row = Row {
                refreshed,
                expires: NOW + 100 * DAY,
                ..row(4)
            };
            access_is_over(&row, generation, ends / SECOND, &recall, hour)
        };
        let over =
            |generation, ends, ago, refreshed| judge(generation, ends, ago, refreshed, u32::MAX);
        let life = ACCESS_LIFE;
        // By its date.
        let now = (0, 0);
        assert!(!over(4, NOW + SECOND, now, NOW - DAY));
        assert!(over(4, NOW, now, NOW - DAY));
        // By how long ago the session was last given any, whatever its date.
        assert!(!over(4, NOW + life, (life - SECOND, DAY), NOW));
        assert!(over(4, NOW + life, (life, DAY), NOW));
        assert!(over(4, NOW + 300 * DAY, (life, DAY), NOW));
        // One from before a refresh is good until its own end. It is judged by
        // when the session was last given the one it brought.
        assert!(!over(3, NOW + SECOND, now, NOW));
        assert!(!over(3, NOW + SECOND, (0, life - SECOND), NOW));
        assert!(over(3, NOW + SECOND, (0, life), NOW));
        assert!(over(3, NOW + 300 * DAY, (0, life), NOW));
        // Of those before that, however they are dated, only what is known to
        // have been given just now.
        for (ends, refreshed) in [
            (NOW + SECOND, NOW),
            (NOW + life + SECOND, NOW),
            (NOW + 20 * DAY + life, NOW + 20 * DAY),
        ] {
            assert!(!over(4, ends, now, refreshed));
            assert!(!over(3, ends, now, refreshed));
            for young_from in [3, 4, u32::MAX] {
                assert!(judge(2, ends, now, refreshed, young_from));
                assert!(!judge(3, ends, now, refreshed, young_from));
            }
            assert!(!judge(2, ends, now, refreshed, 2));
        }
        assert!(judge(2, NOW, now, NOW, 2));
        assert!(judge(2, NOW + SECOND, (0, life), NOW, 2));
        // Nor is any taken past the end of its session.
        let hour = Hour {
            now: NOW + 100 * DAY,
            behind: false,
        };
        let row = Row {
            expires: NOW + 100 * DAY,
            ..row(4)
        };
        let ends = (NOW + 100 * DAY) / SECOND + 1;
        let recall = Recall {
            given_ago: 0,
            ..QUIET
        };
        assert!(access_is_over(&row, 4, ends, &recall, hour));
    }

    #[test]
    fn it_is_no_earlier_than_a_sessions_last_refresh_unless_that_is_far_ahead() {
        assert_eq!(no_earlier(NOW, NOW - DAY), NOW);
        assert_eq!(no_earlier(NOW, NOW), NOW);
        assert_eq!(no_earlier(NOW, NOW + 20 * DAY), NOW + 20 * DAY);
        assert_eq!(no_earlier(NOW, NOW + 30 * DAY), NOW + 30 * DAY);
        assert_eq!(no_earlier(NOW, NOW + 30 * DAY + 1), NOW);
        assert_eq!(no_earlier(NOW, NOW + 365 * DAY), NOW);
        assert_eq!(no_earlier(0, NOW), 0);
        // What is given out then is dated by it, and it is not over before
        // its time or after it.
        let row = row(4);
        let quiet = |now| judge_refresh(&row, &token(4), QUIET, true, now);
        let Verdict::Move(change, grant) = quiet(NOW - 2 * DAY) else {
            panic!("not refreshed");
        };
        assert_eq!(change.refreshed, NOW);
        assert_eq!(grant.issued * SECOND, NOW - NOW % SECOND);
    }
}
