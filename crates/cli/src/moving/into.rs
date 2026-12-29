//! The `move-in` command: an account comes here from another PDS, in two runs.
//!
//! The first copies all of it, and can be run as often as there is something new. The second
//! has the old server sign the operation that names this one. The store keeps that before it
//! is sent, and has the account active in the same transaction in which the directory is seen
//! to have it ([`Settling`]). So whatever cuts a run short, the same command goes on.
//!
//! A `did:web` has no operation, and nothing for the old server to sign: the first run ends
//! with the document that its owner is to publish, and once that is there the same command
//! finishes.

use super::arriving::{Arriving, as_it_was, without_their_space};
use super::posts::{Posts, stand};
use super::remote::{Failed, Remote, object, text_of};
use super::{
    activates, address_given, either_goes_or_stays, handle_free, is_address, is_news, known_as,
    password_from_stdin, plain_address, plc_flag, said_by, space_given, typed, writes_open,
};
use crate::letting::{other_name, shown};
use crate::owner::{name_first, say_if_nobody};
use crate::plc::without_its_handle;
use crate::settling::{halted, settling};
use crate::{CLOCK_LEEWAY_MICROS, USAGE, new_kem_key, new_signing_key, now_micros, open};
use solarpds_drisl::{Cid, Key, Map, Value};
use solarpds_repo::plc::{self, State};
use solarpds_repo::token::from_base64url;
use solarpds_repo::{Curve, PublicKey, SigningKey, datetime};
use solarpds_server::identity::{
    End, Ending, Halt, KEYS_BEFORE, Part, Present, SPACES_METHOD, canonical, has_its_key,
    keys_before, names, same_address, told, unended,
};
use solarpds_server::plc_directory;
use solarpds_store::{
    Account, BlobAdded, BlobError, By, Here, ImportOptions, Maker, SPARE_BYTES, Settled, Stand,
    Store,
};
use solarpds_syntax::{Did, Handle, Tid};
use std::cell::OnceCell;

/// Whether a session is one of an app password, as its token says: with one nothing can be
/// moved, and it is seen only once much has been copied.
fn is_of_an_app(session: &Value) -> bool {
    let token = text_of(session, "accessJwt").and_then(|token| token.split('.').nth(1));
    let claims = token.and_then(from_base64url).unwrap_or_default();
    let scope = b"\"com.atproto.appPass";
    claims.windows(scope.len()).any(|it| it == scope)
}

/// How many of the accounts that are deactivated here the directory is asked
/// about, when the old server cannot say whose move is to be finished.
const MOST_LOOKED_AT: usize = 100;

/// How many of the accounts that may be meant are named, when it is not known which is.
const MOST_NAMED: usize = 5;

/// For how long a key above the one that signed an operation can undo it, in microseconds.
const WINDOW: u64 = 72 * 60 * 60 * 1_000_000;

/// An account that is active nowhere: it is here and deactivated, and the PLC directory names
/// this server and this store's key for it.
struct Asleep {
    /// The account.
    account: Account,
    /// What its DID is.
    state: State,
    /// How it came to be that.
    log: Vec<Value>,
}

/// What became of the operation that an earlier run has sent.
enum Earlier {
    /// There was none, or it is over and the account did not come by it.
    Nothing,
    /// The account is active here by it.
    Landed(Box<Ending>),
    /// It is on its way still, and why.
    Waits(String),
}

/// Those that may be meant where the old server cannot say whose move it is.
struct Candidates {
    /// Each of which there is a move to finish.
    those: Vec<Candidate>,
    /// Who else is here and goes by the name that was given, with the address of the server
    /// that the directory names for it: nothing is to be finished for it.
    elsewhere: Vec<(Candidate, String)>,
}

/// One of them.
struct Candidate {
    /// Its DID.
    did: String,
    /// The name that the directory has for it, if that is one, the one that it has in this
    /// store, if that is another, and whether it may live here already.
    known: Vec<String>,
}

impl Candidate {
    /// One that goes by what these two say. `lives_here` is whether the document that is kept
    /// here names this server already, as of one that is not on its way any more.
    fn new(account: &Account, state: &State, lives_here: bool) -> Candidate {
        // Its owner can have anything put into the directory.
        let there = state.handle().and_then(|it| Handle::new(it).ok());
        let there = there.map(|it| it.as_str().to_owned());
        let here = account
            .handle
            .clone()
            .filter(|it| Some(it) != there.as_ref());
        let here = here.map(|it| format!("{it} in this store"));
        let since =
            lives_here.then(|| "it may be one that lives here, deactivated on purpose".to_owned());
        Candidate {
            did: account.did.clone(),
            known: there.into_iter().chain(here).chain(since).collect(),
        }
    }

    /// It as it is shown.
    fn shown(&self) -> String {
        if self.known.is_empty() {
            return self.did.clone();
        }
        format!("{} ({})", self.did, self.known.join(", "))
    }
}

impl Candidates {
    /// What is said of them, if there are any.
    fn said(&self) -> Option<String> {
        let mut said = match self.those.as_slice() {
            [] => return None,
            [one] => format!(
                "{} is here and active nowhere, though the PLC directory names this server for it. \
                 If that is the account that moves, run this same command again with --handle {}",
                one.shown(),
                one.did
            ),
            all => format!(
                "These are here and active nowhere, though the PLC directory names this server for \
                 them: {}{}. If one of them is the account that moves, run this same command again \
                 with its DID for --handle",
                all.iter()
                    .take(MOST_NAMED)
                    .map(Candidate::shown)
                    .collect::<Vec<_>>()
                    .join(", "),
                match all.len().saturating_sub(MOST_NAMED) {
                    0 => String::new(),
                    more => format!(", and {more} more"),
                }
            ),
        };
        for (one, at) in self.elsewhere.iter().take(MOST_NAMED) {
            said.push_str(&format!(
                ". {} goes by that name too and is here, but the directory names {at:?} for it: if \
                 that is the account that moves, there is nothing to finish yet",
                one.shown()
            ));
        }
        Some(said)
    }
}

/// What `move-in` was given.
struct MoveIn<'a> {
    /// The path of the store the account comes to.
    store: &'a str,
    /// The address of the server it leaves.
    from: &'a str,
    /// The name it signs in by there.
    handle: &'a str,
    /// Its password there.
    password: &'a str,
    /// The name this server is reached by.
    hostname: &'a str,
    /// The address of the PLC directory.
    directory: &'a str,
    /// Whether the old server may be asked without TLS wherever it is.
    allow_http: bool,
    /// The owner's own rotation keys, the most powerful first.
    recovery: Vec<String>,
    /// The code that came by mail, which makes this the second run.
    token: Option<&'a str>,
    /// Whether the move may finish with blobs the records refer to not
    /// here, as when the old server has lost one for good.
    leave_missing_blobs: bool,
    /// Whether the repo there takes the place of a later one here.
    replace_posts: bool,
    /// Whether what the account has in spaces is left where it is.
    without_spaces: bool,
    /// The spaces in which what the old server has is to take the place of what
    /// is here.
    replace_space: Vec<String>,
    /// The spaces that are to stay as they are, at both.
    leave_space: Vec<String>,
}

/// Whether an account may be active at the server that made this session, which not every
/// one says.
fn may_be_active(session: &Value) -> bool {
    !matches!(session.get("active"), Some(Value::Bool(false)))
}

/// The `move-in` command.
pub fn move_in(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut from, mut handle, mut password, mut hostname, mut token) =
        (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let mut recovery = Vec::new();
    let (mut leave_missing_blobs, mut without_spaces) = (false, false);
    let (mut replace_posts, mut allow_http) = (false, false);
    let (mut replace_space, mut leave_space) = (Vec::new(), Vec::new());
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--leave-missing-blobs" => leave_missing_blobs = true,
            "--replace-posts" => replace_posts = true,
            "--without-spaces" => without_spaces = true,
            "--replace-space" => {
                replace_space.push(space_given("--replace-space", value("--replace-space")?)?);
            }
            "--leave-space" => {
                leave_space.push(space_given("--leave-space", value("--leave-space")?)?);
            }
            "--from" => from = Some(value("--from")?),
            "--handle" => handle = Some(value("--handle")?),
            "--password" => password = Some(value("--password")?),
            "--hostname" => hostname = Some(value("--hostname")?),
            "--plc" => directory = value("--plc")?,
            "--recovery-key" => recovery.push(value("--recovery-key")?.to_owned()),
            "--token" => token = Some(value("--token")?),
            "--allow-http" => allow_http = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store], Some(from), Some(handle), Some(password), Some(hostname)) =
        (plain.as_slice(), from, handle, password, hostname)
    else {
        return Err(USAGE.into());
    };
    let read;
    let password = match password {
        "-" => {
            read = password_from_stdin()?;
            read.as_str()
        }
        given => given,
    };
    let from = &address_given("--from", from, allow_http)?;
    crate::check_hostname(hostname)?;
    for key in &recovery {
        PublicKey::from_did_key(key).map_err(|_| format!("{key:?} is not a did:key"))?;
    }
    either_goes_or_stays(&replace_space, "--replace-space", &leave_space)?;
    if without_spaces && !replace_space.is_empty() {
        return Err(
            "--replace-space takes what the old server has in a space, and --without-spaces takes \
             nothing of any: give one of them"
                .into(),
        );
    }
    let moving = MoveIn {
        store,
        from,
        handle,
        password,
        hostname,
        directory,
        allow_http,
        recovery,
        token,
        leave_missing_blobs,
        replace_posts,
        without_spaces,
        replace_space,
        leave_space,
    };
    match moving.token {
        None => moving.copy(),
        Some(token) => moving.finish(token),
    }
}

impl MoveIn<'_> {
    /// The DID that the old server has signed in.
    fn who(&self, session: &Value) -> Result<String, String> {
        // Shown escaped if it is none: the old server wrote it.
        let did = text_of(session, "did").ok_or("the session names no DID")?;
        if !(did.starts_with("did:plc:") || did.starts_with("did:web:")) || Did::new(did).is_err() {
            return Err(format!("{did:?} is no DID that can have an account here"));
        }
        // What this program prints has the DID in it, so that it is for that account and
        // for no other, whatever the old server says.
        if self.has_did() && self.handle != did {
            return Err(format!(
                "{} was asked to sign {} in, and gave a session for {did}: nothing is done with it",
                self.from, self.handle
            ));
        }
        Ok(did.to_owned())
    }

    /// The DID as it is, once what an earlier run has sent is settled or sent again, and what
    /// became of that.
    fn settled(&self, store: &Store, did: &str) -> Result<(Box<Present>, Earlier), String> {
        writes_open(store, self.store)?;
        let settling = settling(store, Some(self.directory));
        let halted = |why| halted(did, why);
        let before = store.before(did).map_err(|e| halted(e.into()))?;
        let mut earlier = Earlier::Nothing;
        if before
            .operation
            .is_some_and(|kept| kept.maker == Maker::MoveIn)
        {
            match settling.go_on(did).map_err(halted)? {
                End::Settled(end) => {
                    println!("{}", told(did, &end.operation, &end.settled, &end.now.seen));
                    if matches!(end.settled, Settled::Landed(_)) {
                        earlier = Earlier::Landed(end);
                    }
                }
                End::Stays(why) | End::Refused(why) => earlier = Earlier::Waits(why),
                End::Nothing | End::LetGo(_) => {}
            }
        }
        let now = match earlier {
            Earlier::Waits(_) => settling.seen(did),
            _ => settling.ready(did),
        };
        let now = now.map_err(halted)?;
        if now.is_ended() {
            return Err(format!("{did} has been tombstoned"));
        }
        plain_address(&said_by(&now), did)?;
        Ok((now, earlier))
    }

    /// Says of an account that is not in this store, though its identity names this
    /// server, how that comes about and what is left to do. No command of this program
    /// makes it active anywhere.
    fn is_lost(&self, did: &str) -> String {
        format!(
            "the PLC directory names this server for {did}, and the account is not in this store, as \
             when the store was put back to a copy from before it came here. Put back a copy that \
             was made after it came, if there is one. {} still has the account as {did} left it, \
             deactivated, and does not make it active while the identity names this server: that \
             changes only with an operation signed by one of the identity's rotation keys, for which \
             this program has no command",
            self.from
        )
    }

    /// What there is to do for an account that is here and not active though its identity
    /// names this server: the one that counts, however it came to be deactivated. `why`
    /// is why the old server did not let it in, if it did not: it may only be asleep, and
    /// nothing but this brings what the account has in spaces there.
    ///
    /// The commands have the DID, and none of the keys that the identity has: they are for
    /// nobody else, and give nobody anything.
    fn way_on(
        &self,
        store: &Store,
        asleep: &Asleep,
        why: Option<&Failed>,
    ) -> Result<String, String> {
        let (did, from) = (&asleep.account.did, self.from);
        if !has_its_key(store, &asleep.account, &asleep.state)? {
            return Ok(format!(
                "the PLC directory names this server for {did}, not {from}: if a move here was \
                 under way, finish it by running move-in again with --token; if not, run \
                 `{}` to make the account active here again",
                activates(self.store, did, self.directory)
            ));
        }
        let mut begins = format!(
            "the PLC directory names this server for {did}, not {from}, and {did} is not active \
             here, as where a move here was not finished, where this store was put back to a copy \
             made while {did} was away, or where it was deactivated here"
        );
        let finishes = self.second_run(did);
        if !self.replace_space.is_empty() {
            begins = format!("{begins}. {}", self.not_replaced());
        }
        // Whoever gave a name may be somebody else.
        if !self.has_did() && !is_news(store, &asleep.account, &asleep.state)? {
            begins.push_str(
                ". It may be one that lives here already, and was deactivated on purpose: if it is \
                 not the account that moves, do nothing for it",
            );
        }
        if let Some(last) = self.last_of_several(&asleep.log) {
            let when = match why {
                None => "this finishes the move",
                Some(why) if why.is_refusal() => {
                    "run this same command again with the right name and password; and if it has no \
                     account there any more, this says what to do"
                }
                Some(_) => {
                    "run this same command again when it answers; and if it is gone for good, this \
                     says what to do"
                }
            };
            let one = format!("{when}, with any word for the code:\n  {finishes}");
            return Ok(format!("{begins}. {}", self.goes_on_with(did, &last, &one)));
        }
        let when = match why {
            None => "This finishes the move, with any word for the code".to_owned(),
            Some(why) if why.is_refusal() => format!(
                "If the name or the password was not right, or {from} is not the address of the \
                 server that {did} comes from, run this same command again with the right one. If \
                 it has no account there any more, this says what to do, with any word for the code"
            ),
            Some(_) => format!(
                "If {from} is only asleep, run this same command again when it answers, or with the \
                 right address if that is not the address of the server that {did} comes from. If \
                 that server is gone for good, this finishes the move without what was written there \
                 since the copy that is here, which nothing brings afterwards, with any word for the \
                 code"
            ),
        };
        Ok(format!("{begins}. {when}:\n  {finishes}"))
    }

    /// The address of the last server that an account was at before it came home, if the
    /// directory's log has another for it than was given. Whoever has been here twice came
    /// here twice, and may give the address that was right the first time.
    ///
    /// It may be the same server all the same, one of many behind a door or one that is
    /// reached by another name too. So this is only looked at where it can be told apart
    /// by who has been where, and is said and not taken for certain.
    fn another_was_last(&self, log: &[Value]) -> Option<String> {
        let is_here = |state: &State| names(state, &self.address());
        let mut states = log.iter().rev().filter_map(|op| plc::state_of(op).ok());
        states.find(|state| !is_here(state))?;
        let came_back = states.any(|state| is_here(&state));
        self.last_of_several(log).filter(|_| came_back)
    }

    /// The address that the directory's log has for the last server but this one, if it is not
    /// the one that was given and the account was at more servers than that by then, this one
    /// or others. That is so of many who were always behind one door, since the servers there
    /// have been given addresses of their own.
    fn last_of_several(&self, log: &[Value]) -> Option<String> {
        let mut states = log.iter().rev().filter_map(|op| plc::state_of(op).ok());
        let last = states.find(|state| !names(state, &self.address()))?;
        let last = last.pds()?.to_owned();
        let others = states.any(|state| state.pds().is_some_and(|pds| !same_address(pds, &last)));
        (others && is_address(&last) && !same_address(&last, self.from)).then_some(last)
    }

    /// What the DID was when it last named another server than this one, if it ever did.
    fn last_before(&self, log: &[Value]) -> Option<State> {
        let mut states = log.iter().rev().filter_map(|op| plc::state_of(op).ok());
        states.find(|was| !names(was, &self.address()))
    }

    /// What there is to do where the directory's log has another address for the last server
    /// than the one that was given: the command that goes on with that one, and `one`, what
    /// to do if it is the same server. What was given of spaces was meant for those at the
    /// server that was given, so it is not in that command, and is said not to be.
    fn goes_on_with(&self, did: &str, last: &str, one: &str) -> String {
        let mut given = Vec::new();
        if self.without_spaces {
            given.push("--without-spaces".to_owned());
        }
        for space in &self.leave_space {
            given.push(format!("--leave-space {}", typed(space)));
        }
        let again = if given.is_empty() {
            String::new()
        } else {
            format!(
                ". It does not have {}: without that, what is there can take the place of what is \
                 here, so add it if it is to hold for that server too",
                given.join(" ")
            )
        };
        format!(
            "The directory's log has {last} for the server that {did} was at last, and not {}. If \
             that is another server, what {did} wrote there is there still, and this goes on with \
             it{again}:\n  {}\nIf the two are one server, {one}",
            self.from,
            self.command(last, did)
        )
    }

    /// Why nothing is copied when the old server does not let the account in, and what
    /// there is to do if it is to be active here all the same: that server may be gone by
    /// then, or have the account no more.
    fn not_let_in(&self, why: Failed) -> String {
        let more = || {
            let store = open(self.store, false)?;
            if !self.has_did() {
                return Ok(self.candidates(&store)?.said());
            }
            let Some(asleep) = self.asleep(&store)? else {
                return Ok(None);
            };
            let way_on = self.way_on(&store, &asleep, Some(&why))?;
            Ok::<_, String>(Some(format!("But {way_on}")))
        };
        match more() {
            Ok(Some(more)) => format!("{}. {more}", unended(&why.words)),
            _ => why.words,
        }
    }

    /// Whether the account was named by its DID. Then it is that one and no other, whoever
    /// is asking; a name is whatever somebody had put into the directory.
    fn has_did(&self) -> bool {
        self.handle.starts_with("did:")
    }

    /// The first half: the copy, and the code asked for. Run again, it
    /// carries on where it left off: a copy cut short is finished, and a
    /// repo older than the old server's, as one moved away from here and
    /// written to since leaves, is copied again.
    fn copy(&self) -> Result<(), String> {
        let mut old = Remote::new(self.from);
        let session = old
            .sign_in(self.handle, self.password)
            .map_err(|why| self.not_let_in(why))?;
        let did = self.who(&session)?;
        let mut store = open(self.store, true)?;
        let (now, earlier) = self.settled(&store, &did)?;
        let state = said_by(&now);
        let goes_by = shown(state.handle(), "no handle");
        println!(
            "{} has signed in {did}, whose handle is {goes_by}",
            self.from
        );
        if let Earlier::Landed(end) = earlier {
            return self.arrived(&old, &mut store, &end, false);
        }
        if let Earlier::Waits(why) = earlier {
            println!("{why}. This run gets another, in the place of that one");
        }
        let here = store.account(&did).map_err(|e| e.to_string())?;
        if now.before.account == Here::Active {
            if self.leads_here(&now) && may_be_active(&session) {
                return self.look_again(&old, &mut store, &now);
            }
            return Err(format!("{did} is already here, and active"));
        }
        let is_web = now.state.is_none();
        if let Some(account) = here.as_ref().filter(|_| is_web && self.leads_here(&now)) {
            return self.finish_here(&old, &mut store, account.clone(), now);
        }
        // The directory naming this server, the account here is the one
        // that counts, however it came to be deactivated.
        if names(&state, &self.address()) {
            let Some(account) = here else {
                return Err(self.is_lost(&did));
            };
            let asleep = Asleep {
                account,
                state,
                log: now.log,
            };
            return Err(self.way_on(&store, &asleep, None)?);
        }
        // The old server says who it is. One who lived here, or was copied by an earlier run,
        // is not to get what another has.
        let is_it =
            |name: Option<&str>| name.is_some_and(|it| it.eq_ignore_ascii_case(self.handle));
        if let Some(account) = &here
            && !self.has_did()
            && !is_it(state.handle())
            && !is_it(account.handle.as_deref())
        {
            return Err(format!(
                "{did} is in this store already, and {} is not its handle, which is {goes_by}. If \
                 that is the account that is to come, run this same command again with --handle \
                 {did}",
                shown(Some(self.handle), "")
            ));
        }
        if is_of_an_app(&session) {
            return Err(format!(
                "that is an app password of {did}: it can read some of the account, and cannot move \
                 it. Give the account's own password at {}. Nothing was copied",
                self.from
            ));
        }
        let log = now.log;
        // For as long as this takes things in: whoever else lives here has that much left
        // whatever comes.
        let _room = store.some_room().map_err(|e| {
            format!(
                "there has to be room for more than {} MB on the disk before anything is copied: {e}",
                SPARE_BYTES / 1_000_000
            )
        })?;
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &did)])?;
        let latest_rev = revision(&latest).ok_or("the old server names no revision")?;
        let written = match &here {
            Some(account) => Some(store.repo_written_at(account).map_err(|e| e.to_string())?),
            None => None,
        };
        match &here {
            Some(account) if is_at(account, written, &latest) => {
                println!(
                    "{did}'s repo was copied here already, as the old server has it: last written to \
                     on {}",
                    datetime(latest_rev.timestamp_micros())
                );
            }
            // A repo here newer than the old server's has been written to
            // since it left there, and copying would lose that.
            Some(account) if written > Some(latest_rev) && !self.replace_posts => {
                return Err(format!(
                    "{did}'s repo here, at revision {}, is newer than {}'s, at {latest_rev}: \
                     moving in from there would lose what was written here. `solarpds export {} \
                     {did} <file.car>` keeps a copy of it, and --replace-posts has the one from \
                     there take its place",
                    account.rev,
                    self.from,
                    typed(self.store)
                ));
            }
            _ => {
                if let (Some(account), Some(now), false) =
                    (&here, stand(&latest), self.replace_posts)
                {
                    let posts = self.posts(&old, &store, account, &state);
                    self.nothing_only_here(&posts, now)?;
                }
                let key = state
                    .signing_key()
                    .and_then(|k| PublicKey::from_did_key(k).ok())
                    .ok_or_else(|| {
                        format!("{did}'s DID document names no key its repo is signed with")
                    })?;
                // The repo, taken in as it comes, checked whole and signed
                // with the key the DID names, or named before.
                let mut repo = old.open("com.atproto.sync.getRepo", &[("did", &did)])?;
                let options = ImportOptions {
                    expect_did: Some(&did),
                    key: Some(&key),
                    keys_before: &keys_before(&log, KEYS_BEFORE),
                    latest_rev_micros: Some(now_micros()? + CLOCK_LEEWAY_MICROS),
                    deactivated: true,
                };
                // A repo here already is older than the old server's: it
                // is replaced, and the account stays deactivated.
                let imported = if here.is_some() {
                    store.replace_repo(&mut repo.body, &options)
                } else {
                    store.import_repo(&mut repo.body, &options)
                };
                let report = imported.map_err(|e| {
                    repo.body
                        .failure()
                        .map_or_else(|| e.to_string(), |f| f.to_string())
                })?;
                println!(
                    "copied {did}'s repo: {} records, last written to on {}",
                    report.records,
                    datetime(latest_rev.timestamp_micros())
                );
                if report.gone != 0 {
                    println!(
                        "{} records that were here are not at {}, or not like this, and are gone",
                        report.gone, self.from
                    );
                }
            }
        }
        let account = store
            .account(&did)
            .map_err(|e| e.to_string())?
            .ok_or("the account was not kept")?;
        if store
            .signing_key_public(&account)
            .map_err(|e| e.to_string())?
            .is_none()
        {
            store
                .set_signing_key(&did, &new_signing_key()?)
                .map_err(|e| e.to_string())?;
        }
        // Its document is kept once it is active here.
        if store
            .did_doc(&account)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            store.end_sign_ins(&account).map_err(|e| e.to_string())?;
            println!(
                "{did} has been here before: its password here, its app passwords and all apps that \
                 were signed in from then are gone. `solarpds password {} {did}` makes a password",
                typed(self.store)
            );
        }
        self.keep_where_it_stands(&old, &store, &account, &state, latest)?;
        let copied = copy_blobs(&old, &store, &account)?;
        let spaces = self.copy_spaces(&old, &mut store, &account, &state)?;
        // The app's preferences are not part of the repo, and a server
        // without an AppView may not keep them: said, not fatal.
        if let Err(why) = self
            .posts(&old, &store, &account, &state)
            .bring_preferences(false)?
        {
            println!("the preferences were not copied: {why}");
        }
        let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
        println!(
            "{did} is here, deactivated, until the move is finished: {copied} blobs copied \
             this time, {} the records refer to not here",
            missing.len()
        );
        if !missing.is_empty() {
            println!(
                "run move-in again, without --token, to try for them again; the move will \
                 not finish without them unless --leave-missing-blobs is given"
            );
        }
        // A move that would leave some of it behind has to be asked for by name.
        if let Some(left) = spaces {
            return Err(left);
        }
        if is_web {
            return self.publish(&store, &account, &now.seen.document);
        }
        old.post_empty("com.atproto.identity.requestPlcOperationSignature")
            .map_err(|why| {
                if !why.no_such_method() {
                    return why.words;
                }
                format!(
                    "{}. If {} is a Solar PDS, the account comes from there another way: run \
                     `solarpds let-in {} {did} --hostname {}` here, and `solarpds move-out` at that \
                     machine with the pass that it prints",
                    unended(&why.words),
                    self.from,
                    typed(self.store),
                    typed(self.hostname)
                )
            })?;
        let keys = self.rotation_keys(&store)?;
        if let Some(dropped) = self.dropped(&did, &state, &keys) {
            println!("{dropped}. If one is yours, give it with --recovery-key when you finish");
        }
        let server = self.address();
        println!(
            "{did} is to say this then: handle {}, server {server}, rotation keys {}",
            shown(state.handle(), "none"),
            keys.join(" and below it ")
        );
        if let Some(other) = other_name(&store, &server) {
            println!("{other}");
        }
        if self.recovery.is_empty() {
            println!(
                "no --recovery-key is given: then this store alone can change the identity of \
                 {did}, and whoever loses the store and every copy of it loses the account. \
                 `solarpds plc key <file>` makes a key to keep elsewhere, and prints what to give"
            );
        }
        println!(
            "{} has been asked to send a code to the account's address by mail. Finish with:\n  {}",
            self.from,
            self.second_run(&did)
        );
        Ok(())
    }

    /// The end of the first run for a `did:web`: what its owner has to publish.
    fn publish(&self, store: &Store, account: &Account, present: &[u8]) -> Result<(), String> {
        let did = &account.did;
        let (signing, spaces) = self.keys(store, account)?;
        let part = Part {
            address: &self.address(),
            signing: &signing,
            spaces: Some(&spaces),
            rotation: &[],
            handle: None,
        };
        let present = Value::decode(present).ok();
        let (url, document) = part
            .document(did, present.as_ref())
            .ok_or_else(|| format!("the document of {did} could not be written"))?;
        println!(
            "{did} moves when its document says so. Publish this at {url}:\n{document}\nThen run \
             this same command again, which finishes the move. What is written at {} between the \
             two does not come along. Others may have the old document for a day.",
            self.from
        );
        Ok(())
    }

    /// The account's keys here: the one that signs its repo, and the one for its spaces.
    fn keys(&self, store: &Store, account: &Account) -> Result<(PublicKey, PublicKey), String> {
        let signing = store.signing_key_public(account);
        let signing = signing
            .map_err(|e| e.to_string())?
            .ok_or("the store holds no signing key for the account")?;
        // Ours in the place of the old server's: what the account writes in a
        // space from here on is read with it.
        Ok((signing, kem_key(store, account)?))
    }

    /// Notes where the repo that was copied stands at the old server, for a move back
    /// there to tell what has been written at which of the two since. `latest` is where it
    /// stood before it was copied.
    fn keep_where_it_stands(
        &self,
        old: &Remote,
        store: &Store,
        account: &Account,
        state: &State,
        mut latest: Value,
    ) -> Result<(), String> {
        let posts = self.posts(old, store, account, state);
        let written = store.repo_written_at(account).map_err(|e| e.to_string())?;
        if !is_at(account, Some(written), &latest) {
            latest = old.get("com.atproto.sync.getLatestCommit", &[("did", &account.did)])?;
        }
        // Written to since, it is copied once more before the move is finished.
        if is_at(account, Some(written), &latest)
            && let Some(now) = stand(&latest)
        {
            posts.since(now)?;
        }
        Ok(())
    }

    /// The account's public posts and preferences at the old server.
    fn posts<'a>(
        &'a self,
        old: &'a Remote,
        store: &'a Store,
        account: &'a Account,
        state: &State,
    ) -> Posts<'a> {
        Posts {
            store,
            path: self.store,
            account,
            at: old,
            // If it does not say, a move back there only asks more than it would have to.
            server: known_as(state, old).unwrap_or_default(),
        }
    }

    /// Sees that nothing is lost if the repo here is replaced by the one from the old
    /// server, which was written to later: something may have been written here alone,
    /// as by an app that did not know that the account had left, or have been at a server
    /// that is gone.
    fn nothing_only_here(&self, posts: &Posts<'_>, now: Stand) -> Result<(), String> {
        let did = &posts.account.did;
        let looked = posts.only_ever_here(now).map_err(|why| {
            format!(
                "{}. So it is not known whether something of {did}'s was only ever here, and what \
                 is there would take its place: nothing was changed. If this stays so, \
                 --replace-posts goes on without looking",
                unended(&why)
            )
        })?;
        let Some(names) = looked else {
            return Ok(());
        };
        Err(format!(
            "some of {did}'s records here are not at {}, or not like this, and are not known to \
             have been there: {names}. Moving in puts the repo from there in the place of the one \
             here, and no other server may have them. If they were there once, as after a move by \
             another program or before a copy of this store was put back, they were deleted or \
             changed there since. \
             `solarpds export {} {did} <file.car>` keeps a copy of what is here, and \
             --replace-posts has the one from there take its place",
            self.from,
            typed(self.store)
        ))
    }

    /// The first run, for the server at this address and with this name to sign in by there.
    fn command(&self, from: &str, handle: &str) -> String {
        let mut words = vec![
            "solarpds move-in".to_owned(),
            typed(self.store),
            "--from".to_owned(),
            typed(from),
            "--handle".to_owned(),
            typed(handle),
            "--password - --hostname".to_owned(),
            typed(self.hostname),
        ];
        for key in &self.recovery {
            words.extend(["--recovery-key".to_owned(), typed(key)]);
        }
        if self.allow_http {
            words.push("--allow-http".to_owned());
        }
        words.join(" ") + &plc_flag(self.directory)
    }

    /// The command that finishes the move, with all that this run was told and
    /// the second has to be told as well: it is run as it is printed, once the
    /// code is in it, and asks for the password. A space that `--replace-space` named is a
    /// copy like any other by then. `handle` is the name to sign in by.
    fn second_run(&self, handle: &str) -> String {
        let mut words = vec![
            self.command(self.from, handle),
            "--token '<code>'".to_owned(),
        ];
        if self.leave_missing_blobs {
            words.push("--leave-missing-blobs".to_owned());
        }
        if self.without_spaces {
            words.push("--without-spaces".to_owned());
        }
        for space in &self.leave_space {
            words.extend(["--leave-space".to_owned(), typed(space)]);
        }
        words.join(" ")
    }

    /// The rotation keys that the DID is to have, the most powerful first.
    fn rotation_keys(&self, store: &Store) -> Result<Vec<String>, String> {
        let ours = store.plc_rotation_key().map_err(|e| e.to_string())?;
        let mut keys = self.recovery.clone();
        keys.push(ours.public().to_did_key());
        Ok(keys)
    }

    /// Says which rotation keys the DID has that are not among those it is to
    /// have, so that an owner who had a recovery key of their own at the old
    /// server knows to give it again. The old server's own is one of them.
    fn dropped(&self, did: &str, state: &State, keys: &[String]) -> Option<String> {
        let dropped: Vec<&str> = state
            .rotation_keys
            .iter()
            .filter(|key| !keys.contains(key))
            .map(String::as_str)
            .collect();
        (!dropped.is_empty()).then(|| {
            format!(
                "the operation this move sends keeps none of these rotation keys of {did}, only \
                 this store's and any given with --recovery-key: {}",
                dropped.join(" ")
            )
        })
    }

    /// Says who can change the identity, where the operation is sent already and nothing more
    /// is signed: which keys were given that it does not have, and which it has that are
    /// neither this store's nor given. The old server signed that operation, and may have
    /// sent it itself with a key of its own.
    fn say_keys(&self, store: &Store, did: &str, state: &State) -> Result<(), String> {
        let (wanted, has) = (self.rotation_keys(store)?, &state.rotation_keys);
        let without = |all: &[String], those: &[String]| {
            let left = all.iter().filter(|key| !those.contains(key));
            left.cloned().collect::<Vec<_>>().join(" ")
        };
        let not_given = without(&self.recovery, has);
        if !not_given.is_empty() {
            println!(
                "the identity of {did} does not have these rotation keys that were given with \
                 --recovery-key, and is not given them now: {not_given}. It has {}",
                has.join(" ")
            );
        }
        let others = without(has, &wanted);
        if !others.is_empty() {
            println!(
                "the identity of {did} has rotation keys that are neither this store's nor given \
                 with --recovery-key: {others}. Whoever holds one of them can change it. If they are \
                 not {did}'s own, they may be of the server that it comes from"
            );
        }
        if wanted.last().is_some_and(|ours| !has.contains(ours)) {
            println!(
                "this store's rotation key is not among those of {did}, so that nothing here can \
                 change its identity, and it cannot move away from here with move-out"
            );
        }
        Ok(())
    }

    /// What the account has in spaces, to be copied as this was told to.
    fn arriving<'a>(
        &'a self,
        old: &'a Remote,
        store: &'a mut Store,
        account: &'a Account,
        state: &'a State,
    ) -> Arriving<'a> {
        Arriving {
            old,
            store,
            path: self.store,
            account,
            state,
            replace: &self.replace_space,
            leave: &self.leave_space,
            server: OnceCell::new(),
        }
    }

    /// Says which of the account's spaces are here from before, where nothing of them
    /// comes from the old server.
    fn say_as_it_was(&self, store: &Store, account: &Account) -> Result<(), String> {
        if let Some(said) = as_it_was(store, account, self.from)? {
            println!("{said}");
        }
        self.say_without_their_space(store, account)
    }

    /// Says what of the account's own spaces is here without the space.
    fn say_without_their_space(&self, store: &Store, account: &Account) -> Result<(), String> {
        if let Some(said) = without_their_space(store, account, self.store)? {
            println!("{said}");
        }
        Ok(())
    }

    /// Copies what the account has in spaces, unless it is to be left. Gives why
    /// the move is not to go on, if some of it could not be copied.
    fn copy_spaces(
        &self,
        old: &Remote,
        store: &mut Store,
        account: &Account,
        state: &State,
    ) -> Result<Option<String>, String> {
        let did = &account.did;
        if self.without_spaces {
            println!(
                "what {did} has in spaces is left at {}, as --without-spaces asks: nobody can read \
                 it there once the account is deactivated",
                self.from
            );
            self.say_as_it_was(store, account)?;
            return Ok(None);
        }
        let mut arriving = self.arriving(old, store, account, state);
        let copied = arriving.copy(false)?;
        match copied.spaces {
            None => {
                println!("{} is from before spaces, and has none", self.from);
                self.say_as_it_was(store, account)?;
            }
            Some(spaces) => {
                // Also of what is here and not there.
                let blobs = arriving.copy_blobs()?;
                let (missing, _) = arriving.missing()?;
                if spaces + blobs + missing != 0 {
                    let left = match copied.left {
                        0 => String::new(),
                        left => format!(", and {left} are left there, as --leave-space asks"),
                    };
                    println!(
                        "{did} has {spaces} spaces at {}, and {} of them are here{left}: {blobs} \
                         blobs copied this time, {missing} the records in them refer to not here",
                        self.from, copied.here
                    );
                }
                if missing != 0 {
                    println!(
                        "run move-in again, without --token, to try for those too; the move will \
                         not finish without them unless --leave-missing-blobs is given"
                    );
                }
            }
        }
        let failed = copied.failed;
        if failed.all == 0 && copied.spaces.is_some() {
            self.say_without_their_space(store, account)?;
        }
        Ok((failed.all != 0).then(|| {
            format!(
                "{} of {did}'s spaces could not be copied: {failed}. No code has been asked for. Run \
                 move-in again to try again, give --leave-space <space> for one that is to stay \
                 there, or --without-spaces to move without any of them",
                failed.all
            )
        }))
    }

    /// The second half: the operation, signed by the old server with the
    /// code, sent; the account active here by it and deactivated there.
    fn finish(&self, token: &str) -> Result<(), String> {
        let mut old = Remote::new(self.from);
        let session = match old.sign_in(self.handle, self.password) {
            Ok(session) => session,
            Err(why) => return self.finish_alone(why),
        };
        let did = &self.who(&session)?;
        if self.is_here(&old).unwrap_or(false) {
            return Err(self.is_itself(did));
        }
        let mut store = open(self.store, false)?;
        let (now, earlier) = self.settled(&store, did)?;
        let Some(account) = store.account(did).map_err(|e| e.to_string())? else {
            return Err(if names(&said_by(&now), &self.address()) {
                self.is_lost(did)
            } else {
                format!("{did} has not been copied here: run move-in without --token first")
            });
        };
        if let Earlier::Landed(end) = earlier {
            return self.arrived(&old, &mut store, &end, false);
        }
        if now.before.account == Here::Active {
            if !self.leads_here(&now) {
                return Err(format!("{did} is already here, and active"));
            }
            if may_be_active(&session) {
                return self.look_again(&old, &mut store, &now);
            }
            if !self.replace_space.is_empty() {
                println!("{}", self.not_replaced());
            }
            self.say_moved(did);
            say_if_nobody(&store, self.store, did);
            return self.let_go(&old, did);
        }
        // If the directory took the operation after all, or somebody else sent one, it names
        // this server with this store's key already, and only what follows it is left to do.
        // Before anything else is asked: once the directory names this
        // server the account must be active somewhere, and here is where it
        // can be, whatever the old server has taken since or lacks, and
        // whichever rotation keys the identity has been given since.
        if self.leads_here(&now) {
            return self.finish_here(&old, &mut store, account, now);
        }
        let Some(state) = &now.state else {
            return Err(format!(
                "there is no code for {did}: run this same command without --token, which says what \
                 its document has to say"
            ));
        };
        let (signing, spaces) = self.keys(&store, &account)?;
        let rotation_keys = self.rotation_keys(&store)?;
        if let Some(dropped) = self.dropped(did, state, &rotation_keys) {
            println!("{dropped}");
        }
        let address = self.address();
        if let Some(other) = other_name(&store, &address) {
            println!("{other}");
        }
        let part = Part {
            address: &address,
            signing: &signing,
            spaces: Some(&spaces),
            rotation: &rotation_keys,
            handle: None,
        };
        // Nothing written there since the copy, or it would be lost.
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", did)])?;
        let written = store.repo_written_at(&account).map_err(|e| e.to_string())?;
        if !is_at(&account, Some(written), &latest) {
            return Err(format!(
                "{did} has been written to at {} since it was copied here; \
                 the copy here would lose that: run move-in again without --token \
                 to copy it again",
                self.from
            ));
        }
        // Every blob the records refer to, or the records here would point
        // at images and videos that are nowhere once the old server is let
        // go.
        let missing = store.missing_blobs(&account).map_err(|e| e.to_string())?;
        if !missing.is_empty() && !self.leave_missing_blobs {
            return Err(format!(
                "{} blobs {did}'s records refer to are not here, {} among them: run move-in \
                 again without --token to copy them, or give --leave-missing-blobs to move \
                 without them",
                missing.len(),
                missing.first().map(Cid::to_string).unwrap_or_default()
            ));
        }
        self.check_spaces(&old, &mut store, &account, state)?;
        handle_free(&store, state.handle(), did)?;
        // A code is good for one use, so what it was given for is signed once, however often
        // this has to begin anew.
        let mut signed = None;
        let mut make = |now: &Present| {
            let state = now.state.as_ref();
            let wanted = part.put_in(state.ok_or_else(|| format!("{did} has been tombstoned"))?);
            let operation = match signed.take() {
                Some(operation) => operation,
                None => self.signed(&old, &wanted, token)?,
            };
            let made = plc::state_of(&operation).map_err(|e| format!("{did}: {e}"))?;
            if canonical(&made) != wanted {
                // A server that keeps its owner's keys has them in there unasked.
                return Err(format!(
                    "the operation for {did} does not say what was asked of it, and is not sent. \
                     It has these rotation keys: {}. If one is yours, give it with --recovery-key",
                    shown(Some(&made.rotation_keys.join(" ")), "none")
                ));
            }
            signed = Some(operation.clone());
            Ok(Some(operation))
        };
        let end = settling(&store, Some(self.directory)).carry_out(did, By::MoveIn, &mut make);
        match end.map_err(|why| halted(did, why)) {
            Ok(End::Settled(end)) if matches!(end.settled, Settled::Landed(_)) => {
                self.arrived(&old, &mut store, &end, true)
            }
            Ok(End::Settled(end)) => Err(told(did, &end.operation, &end.settled, &end.now.seen)),
            Ok(End::Stays(why) | End::Refused(why)) => {
                Err(self.not_known_yet(did, state.pds(), &why))
            }
            Ok(End::Nothing | End::LetGo(_)) => Err(format!("{did} has not moved")),
            Err(why) => Err(match earlier {
                Earlier::Waits(first) => {
                    let both = format!("{}. {why}", unended(&first));
                    self.not_known_yet(did, state.pds(), &both)
                }
                _ => why,
            }),
        }
    }

    /// Has the old server sign, with the code, the operation that makes a DID this.
    fn signed(&self, old: &Remote, wanted: &State, token: &str) -> Result<Value, String> {
        // It signs what is asked of it with its rotation key.
        let Value::Map(made) = wanted.operation(None) else {
            return Err("the operation could not be made".into());
        };
        let mut fields: Vec<(Key, Value)> = made
            .iter()
            .filter(|(key, _)| key.0 != "type" && key.0 != "prev")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        fields.push((Key("token".to_owned()), Value::Text(token.to_owned())));
        let fields = Map::from_entries(fields).map_err(|_| "the operation could not be made")?;
        // A code is good for one use, also where the answer to that is lost, and for a
        // quarter of an hour.
        let signed = old
            .post("com.atproto.identity.signPlcOperation", &Value::Map(fields))
            .map_err(|e| {
                format!(
                    "{}. This run moved nothing. The code may be wrong, spent or too old: run \
                     move-in without --token for a new one",
                    unended(&e.words)
                )
            })?;
        let operation = signed.get("operation").cloned();
        operation.ok_or_else(|| "the old server gave back no operation".into())
    }

    /// What there is to do while it is not known what became of the operation. `at` is the
    /// server that the DID named when it was last read.
    fn not_known_yet(&self, did: &str, at: Option<&str>, why: &str) -> String {
        format!(
            "{}. The PLC directory may have taken the operation that names this server for {did}, \
             and can be late to show it. It is kept: run this same command again in a few minutes, \
             which sends it once more, and finishes the move as soon as the directory names {}. \
             Until then {did} is where it was, at {}. If it never does, run move-in without --token \
             for a new code",
            unended(why),
            self.address(),
            shown(at, "no server")
        )
    }

    /// Whether a DID names this server and the account's key here.
    fn leads_here(&self, now: &Present) -> bool {
        names(&said_by(now), &self.address()) && now.before.is_named_by(&now.seen)
    }

    /// What is left once the operation has landed, by which the account became active here.
    /// `is_ours` is whether this run has sent it for the first time.
    fn arrived(
        &self,
        old: &Remote,
        store: &mut Store,
        end: &Ending,
        is_ours: bool,
    ) -> Result<(), String> {
        let did = &end.now.before.did;
        if !self.leads_here(&end.now) {
            // Somebody has the DID name this store's key and another address by now.
            return Err(format!(
                "{}, and not {}. {did} is active here, as its key says, and {} was not told: \
                 `solarpds plc change {} {did} --hostname {}{}` has the DID name this server, and \
                 this same command finishes the move then",
                told(did, &end.operation, &end.settled, &end.now.seen),
                self.address(),
                self.from,
                typed(self.store),
                self.hostname,
                plc_flag(self.directory)
            ));
        }
        // Whatever comes of the rest, whoever reads this knows where the move stands.
        if is_ours {
            println!(
                "the PLC directory names {} for {did} now, and it is active here. If this is \
                 stopped before {} is told, run this same command again",
                self.address(),
                self.from
            );
        } else {
            self.say_what_is_so(store, &end.now)?;
        }
        // The old server has taken word of what others wrote until now, and they
        // will not say it again. Nobody is signed in here yet who could write in between.
        self.look_back(old, store, &end.now, is_ours)?;
        self.say_moved(did);
        name_first(store, did);
        self.say_who_can_undo(end)?;
        if let Settled::Landed(done) = &end.settled {
            without_its_handle(store, self.store, did, done.handle_left_out.as_deref())?;
        }
        self.let_go(old, did)
    }

    /// Says until when the move can be undone, and by whom: whoever has a key that ranked
    /// above the one that signed it.
    fn say_who_can_undo(&self, end: &Ending) -> Result<(), String> {
        let place = usize::from(end.operation.signed.place());
        let before = self.last_before(&end.now.log);
        let keys = before
            .map(|before| before.rotation_keys)
            .unwrap_or_default();
        let above: Vec<&str> = keys.iter().take(place).map(String::as_str).collect();
        if !above.is_empty() {
            println!(
                "until {} whoever has one of these keys, which ranked above the one that signed the \
                 move, can undo it: {}",
                datetime(now_micros()? + WINDOW),
                above.join(" ")
            );
        }
        Ok(())
    }

    /// Finishes the move of an account that is here and not active, and whose DID, `now`,
    /// leads here already.
    fn finish_here(
        &self,
        old: &Remote,
        store: &mut Store,
        account: Account,
        now: Box<Present>,
    ) -> Result<(), String> {
        let did = &account.did.clone();
        let state = said_by(&now);
        // The old server has said whose name it is, and whoever runs it can say anything.
        // One who lives here already may have been deactivated by whoever runs this one.
        let lives_here = !is_news(store, &account, &state)?;
        if !self.has_did() && (lives_here || self.another_was_last(&now.log).is_some()) {
            let log = now.log;
            let asleep = Asleep {
                account,
                state,
                log,
            };
            return Err(self.way_on(store, &asleep, None)?);
        }
        self.say_what_is_so(store, &now)?;
        self.look_back(old, store, &now, false)?;
        self.take_up(store, did)?;
        // Whatever the old server says now, that is so.
        self.say_moved(did);
        name_first(store, did);
        let finished = self.let_go(old, did);
        // An older version of this program left the key for spaces as it
        // was, and a copy of the store may be from before the key was made. The
        // move is sound, and is not to be made twice for that.
        let with = |spaces| canonical(&state.clone().with_method(SPACES_METHOD, spaces));
        if now.state.is_some() && canonical(&state) != with(&kem_key(store, &account)?) {
            println!(
                "the identity of {did} names no key for spaces that this store has, as where the \
                 operation was sent by a version of this program from before spaces, or the \
                 store was put back to a copy from before the key was made. One thing is \
                 left to do, to turn them on: `solarpds spaces on {} {did}{}`",
                typed(self.store),
                plc_flag(self.directory)
            );
        }
        finished
    }

    /// Says how it stands with an account whose DID, `now`, leads here since before this run.
    fn say_what_is_so(&self, store: &Store, now: &Present) -> Result<(), String> {
        let did = &now.before.did;
        println!("the identity of {did} names this server already: finishing the move");
        if let Some(state) = &now.state {
            self.say_keys(store, did, state)?;
        }
        if !self.replace_space.is_empty() {
            println!("{}", self.not_replaced());
        }
        if let Some(last) = self.last_of_several(&now.log) {
            println!(
                "the directory's log has {last} for the server that {did} was at last, and not \
                 {}. If that is another server, what {did} wrote there does not come with this, \
                 and it may be active there still: run this same command once more then, with \
                 --from {}, which deactivates it there",
                self.from,
                typed(&last)
            );
        }
        Ok(())
    }

    /// What is left of a move whose account is active here, and may be at the old server
    /// still. An earlier run may not have come to the last look, or a server that runs here has
    /// seen that the operation landed. What was changed here since stays as it is.
    fn look_again(&self, old: &Remote, store: &mut Store, now: &Present) -> Result<(), String> {
        let did = &now.before.did;
        self.say_what_is_so(store, now)?;
        self.look_back(old, store, now, false)?;
        self.say_moved(did);
        say_if_nobody(store, self.store, did);
        self.let_go(old, did)
    }

    /// Looks at the old server once more for what was changed there until the DID, `now`,
    /// named this one. `is_last` is whether it is known to be the one that the account was at:
    /// it has signed the operation in this run.
    fn look_back(
        &self,
        old: &Remote,
        store: &mut Store,
        now: &Present,
        is_last: bool,
    ) -> Result<(), String> {
        let account = self.account(store, &now.before.did)?;
        // For whoever else lives here, if there is that much: this is made by now.
        let _room = store.some_room();
        // As it was while it was there.
        let before = self.last_before(&now.log);
        let before = before.unwrap_or_else(|| said_by(now));
        // Those of a server that the account was at before that may be older.
        if is_last || self.last_of_several(&now.log).is_none() {
            self.preferences_once_more(old, store, &account, &before);
        }
        self.look_once_more(old, store, &account, &before);
        // Whatever it could not take in for that is still there, and it can be had as long as
        // the account is active there too.
        writes_open(store, self.store).map_err(|why| {
            format!(
                "{}. The DID names {} for {} already. What was changed at {} meanwhile may not all \
                 be here, so it is active there still: once that is put right, run this same \
                 command again",
                unended(&why),
                self.address(),
                account.did,
                self.from
            )
        })
    }

    /// What there is to do when the old server does not let the account in. If its DID
    /// names this server the account is to be active here, whatever
    /// has become of that server. If not, or if nobody can say, nothing is
    /// done.
    fn finish_alone(&self, why: Failed) -> Result<(), String> {
        let store = open(self.store, false)?;
        // It is there, and may only have been given the wrong password. With the right
        // one it can be asked what was written there since.
        let refused = why.is_refusal();
        if !self.has_did() {
            return Err(match self.candidates(&store)?.said() {
                None => why.words,
                Some(said) if refused => format!("{}. {said}", unended(&why.words)),
                Some(said) => format!(
                    "{}. {said}. That can finish the move without {}, if it does not answer then: \
                     wait until it does, if it is only asleep",
                    unended(&why.words),
                    self.from
                ),
            });
        }
        let (did, from) = (self.handle, self.from);
        let also = |more: String| format!("{}. {more}", unended(&why.words));
        let Some(account) = store.account(did).map_err(|e| e.to_string())? else {
            return Err(why.words);
        };
        // Nothing is settled before it is known that nobody needs to be asked first.
        let now = settling(&store, Some(self.directory)).seen(did);
        let mut now = now.map_err(|why| also(halted(did, why)))?;
        if now.before.account == Here::Active {
            return Err(why.words);
        }
        if !self.leads_here(&now) {
            let kept = now.before.operation.as_ref();
            if !kept.is_some_and(|kept| kept.maker == Maker::MoveIn) {
                return Err(why.words);
            }
            if refused {
                return Err(also(format!(
                    "The operation that an earlier run has sent for {did} is on its way still. Run \
                     this same command again with the name and the password that it has at {from}"
                )));
            }
            now = match self.settled(&store, did).map_err(also)? {
                (now, Earlier::Waits(more)) => {
                    return Err(also(self.not_known_yet(did, said_by(&now).pds(), &more)));
                }
                (now, _) => now,
            };
            if !self.leads_here(&now) {
                return Err(why.words);
            }
        }
        let state = said_by(&now);
        let named = also(format!(
            "The identity of {did} names {} and this store's key for its repo already",
            self.address()
        ));
        // Also to whoever goes on with `activate`, which knows nothing of them.
        if now.state.is_some() {
            self.say_keys(&store, did, &state)?;
        }
        let last = self.last_of_several(&now.log);
        if refused || last.is_some() {
            let active = format!(
                "`{}` makes it active here, without what was written there since it was copied",
                activates(self.store, did, self.directory)
            );
            let again = if refused {
                format!("with the name and the password that it has at {from}")
            } else {
                "when it answers".to_owned()
            };
            let gone = if refused {
                "it has no account there any more"
            } else {
                "that server is gone for good"
            };
            let run = |run: &str| format!("{run} this same command again {again}");
            let what = match last {
                Some(last) => self.goes_on_with(
                    did,
                    &last,
                    &format!("{}; and if {gone}, {active}", run("run")),
                ),
                None => format!(
                    "{}. If that is not the address of the server that it comes from, begin with \
                     the right one again, without --token. If {gone}, {active}",
                    run("Run")
                ),
            };
            return Err(format!(
                "{named}, but {did} is still deactivated here. {what}"
            ));
        }
        println!("{named}: finishing the move without {from}");
        if !self.replace_space.is_empty() {
            println!("{}", self.not_replaced());
        }
        println!(
            "what was written to {did} there since it was copied here is not here, if anything was"
        );
        self.say_as_it_was(&store, &account)?;
        // An earlier run's operation goes first.
        self.settled(&store, did)?;
        self.take_up(&store, did)?;
        self.say_moved(did);
        name_first(&store, did);
        Err(format!(
            "one thing is left: {did} is not deactivated at {from}, which goes on serving what it has \
             of it once it answers. Run this same command again then"
        ))
    }

    /// The account that was named by its DID, if there is a move of it to finish here.
    fn asleep(&self, store: &Store) -> Result<Option<Asleep>, String> {
        let account = store.account(self.handle).map_err(|e| e.to_string())?;
        // Without the directory's word there is nothing to go by.
        let now = settling(store, Some(self.directory)).seen(self.handle);
        let (Some(account), Ok(now)) = (account, now) else {
            return Ok(None);
        };
        let is_so = now.before.account != Here::Active && self.leads_here(&now);
        Ok(is_so.then(|| Asleep {
            account,
            state: said_by(&now),
            log: now.log,
        }))
    }

    /// Says that a run which finishes a move leaves `--replace-space` out. What brings the
    /// other server's copy all the same is two more moves, which can cost what was posted in
    /// public there, so it is told in `docs/identity.md` with that, and not named here.
    fn not_replaced(&self) -> String {
        format!(
            "--replace-space is left out: a run that finishes a move leaves {} as it is here if it \
             may have been changed here, whatever {} has of it",
            self.replace_space.join(" and "),
            self.from
        )
    }

    /// Which accounts may be meant by a name that is not a DID: those that are active nowhere,
    /// and go by it in the directory or are not known here yet to have come. Any other lives
    /// here, and was deactivated since it came.
    ///
    /// Nothing is ever done for them by that name alone. Anybody can have any name put into
    /// the directory, and the old server, which knows whose it is there, has not said.
    fn candidates(&self, store: &Store) -> Result<Candidates, String> {
        let fault = |e: solarpds_store::Error| e.to_string();
        let settling = settling(store, Some(self.directory));
        let is_name = Handle::new(self.handle).is_ok();
        let (mut by_name, mut news) = (Vec::new(), Vec::new());
        let mut elsewhere = Vec::new();
        let (mut looked, mut failed) = (0, 0);
        for did in store.account_dids().map_err(fault)? {
            let account = self.account(store, &did)?;
            let idle = store.account_status(&account).map_err(fault)?.is_some();
            if !idle || !did.starts_with("did:plc:") {
                continue;
            }
            looked += 1;
            if looked > MOST_LOOKED_AT {
                println!(
                    "only the first {MOST_LOOKED_AT} of the accounts that are deactivated here were \
                     looked up in the PLC directory"
                );
                break;
            }
            let Ok(present) = settling.seen(&did) else {
                // One may be unknown there. If it is the directory that is ill, to go on
                // would take long and find nothing.
                failed += 1;
                if failed == 3 {
                    break;
                }
                continue;
            };
            let now = said_by(&present);
            let goes_by_it = is_name
                && now
                    .handle()
                    .is_some_and(|it| it.eq_ignore_ascii_case(self.handle));
            let is_news = is_news(store, &account, &now)?;
            if self.leads_here(&present) {
                let one = Candidate::new(&account, &now, !is_news);
                if goes_by_it {
                    by_name.push(one);
                } else if is_news {
                    news.push(one);
                }
            } else if goes_by_it {
                let one = Candidate::new(&account, &now, false);
                elsewhere.push((one, now.pds().unwrap_or_default().to_owned()));
            }
        }
        // The others only where nobody goes by it.
        let nobody = by_name.is_empty() && elsewhere.is_empty();
        let those = if nobody { news } else { by_name };
        Ok(Candidates { those, elsewhere })
    }

    /// An account that is here.
    fn account(&self, store: &Store, did: &str) -> Result<Account, String> {
        store
            .account(did)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| format!("{did} is not here any more"))
    }

    /// Refuses to go on if what the account has in spaces at the old server is
    /// not what is here of it, or some of its blobs are not, unless it is to be
    /// left there.
    fn check_spaces(
        &self,
        old: &Remote,
        store: &mut Store,
        account: &Account,
        state: &State,
    ) -> Result<(), String> {
        let did = &account.did;
        if self.without_spaces {
            println!(
                "what {did} has in spaces is left at {}, as --without-spaces asks",
                self.from
            );
            return self.say_as_it_was(store, account);
        }
        let mut arriving = self.arriving(old, store, account, state);
        arriving.check()?;
        match arriving.missing()? {
            (missing, Some((cid, space))) if !self.leave_missing_blobs => Err(format!(
                "{missing} blobs {did}'s records in spaces refer to are not here, {cid} in {space} \
                 among them: run move-in again without --token to copy them, or give \
                 --leave-missing-blobs to move without them"
            )),
            _ => self.say_without_their_space(store, account),
        }
    }

    /// Brings the preferences again if they were changed at the old server since they were
    /// copied, and not here. The account was in use there until now.
    fn preferences_once_more(&self, old: &Remote, store: &Store, account: &Account, state: &State) {
        let posts = self.posts(old, store, account, state);
        if let Err(why) = posts.bring_preferences(true).unwrap_or_else(Err) {
            println!(
                "the preferences were not brought once more: if {} changed any at {} since they \
                 were copied, that is not here: {why}",
                account.did, self.from
            );
        }
    }

    /// Looks back, and goes on whatever comes of it: once the directory names this
    /// server nothing but the store itself may keep the account from being active here.
    fn look_once_more(&self, old: &Remote, store: &mut Store, account: &Account, state: &State) {
        if let Err(why) = self.look_at_all(old, store, account, state) {
            println!(
                "what {} has at {} was not all looked at once more: {why}",
                account.did, self.from
            );
        }
    }

    /// Says what may be missing here of an account whose identity names this
    /// server already, and copies what it has in spaces once more. Nothing of
    /// it stops the move: the account must be active somewhere, and that can
    /// only be here.
    fn look_at_all(
        &self,
        old: &Remote,
        store: &mut Store,
        account: &Account,
        state: &State,
    ) -> Result<(), String> {
        let did = &account.did;
        let latest = old.get("com.atproto.sync.getLatestCommit", &[("did", did)]);
        let written = store.repo_written_at(account).map_err(|e| e.to_string())?;
        let has_all = latest.is_ok_and(|latest| {
            is_at(account, Some(written), &latest)
                || revision(&latest).is_some_and(|there| there < written)
        });
        if !has_all {
            println!(
                "{} may have taken writes to {did} since it was copied here, and they are \
                 not here",
                self.from
            );
        }
        let missing = store.missing_blobs(account).map_err(|e| e.to_string())?;
        if !missing.is_empty() {
            println!(
                "{} blobs {did}'s records refer to are not here",
                missing.len()
            );
        }
        if self.without_spaces {
            println!(
                "what {did} has in spaces is left at {}, as --without-spaces asks",
                self.from
            );
            return self.say_as_it_was(store, account);
        }
        let mut arriving = self.arriving(old, store, account, state);
        let copied = arriving.copy(true).and_then(|copied| {
            arriving.copy_blobs()?;
            Ok(copied)
        });
        match copied {
            Ok(copied) => {
                let (stale, absent) = (copied.stale, copied.absent);
                if stale.all != 0 {
                    println!(
                        "{} of {did}'s spaces could not be copied once more from {}. If anything was \
                         changed there since, it may not have come along: {stale}",
                        stale.all, self.from
                    );
                }
                if absent.all != 0 {
                    println!(
                        "what {did} has in {} of its spaces at {} is not here: {absent}",
                        absent.all, self.from
                    );
                }
            }
            Err(e) => println!(
                "what {did} has in spaces at {} may not all be here: {e}",
                self.from
            ),
        }
        let (missing, _) = arriving.missing()?;
        if missing != 0 {
            println!("{missing} blobs {did}'s records in spaces refer to are not here");
        }
        self.say_without_their_space(store, account)
    }

    /// Makes the account active here, whose DID leads here already.
    fn take_up(&self, store: &Store, did: &str) -> Result<(), String> {
        let may = |_: &Store, now: &Present| {
            let elsewhere = || Halt::Unfit(format!("{did} names another server by now"));
            self.leads_here(now).then_some(()).ok_or_else(elsewhere)
        };
        let taken = settling(store, Some(self.directory)).take_up(did, &may);
        let (_, done) = taken.map_err(|why| self.not_yet(store, did, halted(did, why)))?;
        without_its_handle(store, self.store, did, done.handle_left_out.as_deref())
    }

    /// Says of what kept the account from becoming active here that its identity leads
    /// here already, and that it is active nowhere until this is run again. If writes
    /// were closed meanwhile, that is said with the command that opens them in this store.
    fn not_yet(&self, store: &Store, did: &str, why: String) -> String {
        let why = writes_open(store, self.store).err().unwrap_or(why);
        format!(
            "{}. The DID names {} for {did} already, and it is not active here yet: once \
             that is put right, run this same command again",
            unended(&why),
            self.address()
        )
    }

    /// Says that the move is made. The run in which the account became active names it as the
    /// owner after that, if it is the first here. No later one does, since somebody may have named
    /// nobody since. It says that nobody is.
    fn say_moved(&self, did: &str) {
        println!(
            "{did} has moved here: its DID names {} and this store's key for its repo, and it is \
             active here",
            self.address()
        );
    }

    /// Has the old server deactivate the account, which is active here by now.
    fn let_go(&self, old: &Remote, did: &str) -> Result<(), String> {
        let why = match self.is_here(old) {
            Ok(true) => return Err(self.is_itself(did)),
            Ok(false) => match old.post("com.atproto.server.deactivateAccount", &object(vec![])) {
                Ok(_) => {
                    println!("it is deactivated at {}", self.from);
                    return Ok(());
                }
                Err(why) => why,
            },
            Err(why) => why,
        };
        Err(format!(
            "{}. {did} has moved here all the same. One thing is left: {} has not said that it is \
             deactivated there too, and goes on serving what it has until it is. Run this same \
             command again",
            unended(&why.words),
            self.from
        ))
    }

    /// The address of this server.
    fn address(&self) -> String {
        format!("https://{}", self.hostname)
    }

    /// Whether the old server is this one, asked for at this address or another.
    /// It would deactivate the account that has just come.
    fn is_here(&self, old: &Remote) -> Result<bool, Failed> {
        if same_address(self.from, &self.address()) {
            return Ok(true);
        }
        match old.get("com.atproto.server.describeServer", &[]) {
            Ok(described) => {
                Ok(text_of(&described, "did") == Some(&format!("did:web:{}", self.hostname)))
            }
            // This one has that method.
            Err(why) if why.no_such_method() => Ok(false),
            Err(why) => Err(why),
        }
    }

    /// Says that the old server is this one.
    fn is_itself(&self, did: &str) -> String {
        format!(
            "{} is this server itself: give the address of the one {did} comes from with --from",
            self.from
        )
    }
}

/// The revision that a server says an account's repo is at.
fn revision(latest: &Value) -> Option<Tid> {
    text_of(latest, "rev").and_then(|rev| Tid::parse(rev).ok())
}

/// Whether an account's repo here is as a server says that it is there, where it
/// was `written` here last at this revision: the commit here may have been signed
/// anew since. A server that took the repo in may have given it a revision of its
/// own, with the same commit.
fn is_at(account: &Account, written: Option<Tid>, latest: &Value) -> bool {
    let there = revision(latest);
    there == Some(account.rev)
        || (there.is_some() && there == written)
        || text_of(latest, "cid") == Some(account.commit.to_string().as_str())
}

/// The public half of the account's key for spaces, made and kept first if the
/// account has none here. It is on disk before any operation names it: an
/// identity that names a key nobody has would have every answer about the
/// account's repos in spaces refused.
pub(super) fn kem_key(store: &Store, account: &Account) -> Result<PublicKey, String> {
    if let Some(secret) = store.kem_key(account).map_err(|e| e.to_string())? {
        return SigningKey::from_bytes(Curve::P256, &secret)
            .map(|key| key.public())
            .map_err(|_| "the account's key for spaces in the store is not one".into());
    }
    let (secret, public) = new_kem_key()?;
    store
        .set_kem_key(account, &secret)
        .map_err(|e| e.to_string())?;
    Ok(public)
}

/// Copies the blobs the records here refer to that are not here yet, each
/// asked of the old server by its CID and taken in as it comes; returns how
/// many. The old server is not asked to list them: the records say which
/// are needed, and a list can hold blobs no record refers to any more, as
/// the reference's does after an import over a repo, or never end. Bytes
/// that are not the blob asked for, and a blob the old server will not
/// give, are said and passed over; a failure to ask stops the copy.
fn copy_blobs(old: &Remote, store: &Store, account: &Account) -> Result<usize, String> {
    let mut copied = 0;
    for wanted in store.missing_blobs(account).map_err(|e| e.to_string())? {
        let cid = wanted.to_string();
        let query = [("did", account.did.as_str()), ("cid", &cid)];
        let asked = ("com.atproto.sync.getBlob", &query[..]);
        copied += usize::from(take_blob(old, store, account, asked, &wanted)?);
    }
    Ok(copied)
}

/// Copies one blob, asked for by this method with these parameters; says whether
/// it is here now. If the old server will not give it, or gives other bytes,
/// that is said and it stays missing, so that the rest still come; a failure to
/// ask, or to keep it, is an error.
pub(super) fn take_blob(
    old: &Remote,
    store: &Store,
    account: &Account,
    (nsid, query): (&str, &[(&str, &str)]),
    wanted: &Cid,
) -> Result<bool, String> {
    let mut blob = match old.open(nsid, query) {
        Ok(blob) => blob,
        // One that says that it was asked too much may have it.
        Err(refused) if refused.status.is_some() && !refused.is_too_much() => {
            println!("{}: blob {wanted} stays missing", refused.words);
            return Ok(false);
        }
        Err(e) => return Err(e.words),
    };
    let other = |got: &Cid| {
        println!(
            "{} gave back other bytes for blob {wanted}: {got}",
            old.base
        );
    };
    match store.add_blob(account, &mut blob.body) {
        Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) if info.cid == *wanted => {
            return Ok(true);
        }
        Ok(BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) => other(&info.cid),
        Err(BlobError::NotReferenced(got)) => other(&got),
        Err(e) => {
            return Err(blob.body.failure().map_or_else(
                || format!("blob {wanted}: {e}"),
                |f| format!("blob {wanted}: {f}"),
            ));
        }
    }
    Ok(false)
}
