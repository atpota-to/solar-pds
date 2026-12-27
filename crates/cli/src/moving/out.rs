//! The `move-out` command: an account goes from here to another PDS, in one run.
//!
//! The repo and the blobs go first, which can take long, and the account is in use here all
//! that while. Then no writes are taken for this run ([`Hold`]), and what has come since goes
//! as well, with what the account has in spaces. The operation is made last. The store keeps
//! it only if all is still as it was sent, and has the account inactive from that moment.
//! What becomes of it is for [`Settling`]. So whatever cuts a run short, the same command
//! goes on, and nothing has to be put back: before the operation the account is active, and
//! writes are taken again within the hour by themselves.

use super::leaving::{Leaving, Looked, count};
use super::posts::{Posts, Preferences};
use super::remote::{Remote, object, text_of};
use super::{
    activates, address_given, either_goes_or_stays, from_there, handle_free, is_named,
    keep_identity, password_from_stdin, plain_address, plc_flag, said_by, space_given, typed,
    writes_open,
};
use crate::letting::{MOST_KEYS, goes_along, host_of, is_below, shown};
use crate::recovering::asking::{UNCHANGED, agrees, lines};
use crate::settling::{halted, settling, taken_back};
use crate::{USAGE, account_of, now_micros, open, open_to_end};
use solarpds_drisl::{Cid, Value, json_string};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, PDS_SERVICE, State};
use solarpds_server::identity::{
    End, Halt, Part, Present, SPACES_METHOD, Settling, changed_by_others, key_of_ours, names,
    same_address, told, unended,
};
use solarpds_store::{
    Account, By, Copied, DoorId, Error, Maker, RUN_MICROS, Settled, Stand, Store,
};
use solarpds_syntax::{Did, SpaceRef};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::BTreeSet;
use std::fs::File;
use std::net::IpAddr;
use std::time::{Duration, Instant};

/// How often all of it is copied anew because something was changed here meanwhile.
const TRIES: u8 = 3;

/// What `move-out` is told.
#[derive(Default)]
struct Told<'a> {
    /// The address of the server that the account goes to.
    to: String,
    /// The address that the DID is to name, if that is another.
    in_did: Option<String>,
    /// The password there.
    password: String,
    /// The handle that it is to have there.
    handle: Option<&'a str>,
    /// Its e-mail address there.
    email: Option<&'a str>,
    /// An invitation to that server.
    invite: Option<&'a str>,
    /// Whether the public posts here take the place of what is there, whatever that is.
    replace_posts: bool,
    /// What is to be done where the preferences have been changed at both.
    preferences: Preferences,
    /// Whether what it has in spaces stays here.
    without_spaces: bool,
    /// Whether it goes without the blobs that are not here.
    leave_missing_blobs: bool,
    /// The spaces to let go of though the new server does not have them.
    let_go: Vec<String>,
    /// The spaces in which what is here is to take the place of what is there.
    replace: Vec<String>,
    /// The spaces that are to stay as they are, at both.
    leave: Vec<String>,
    /// Whether a yes was given beforehand.
    yes: bool,
}

/// The `move-out` command.
pub fn move_out(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let mut given = Told::default();
    let (mut to, mut in_did, mut password, mut directory) = (None, None, None, None);
    let (mut replace_preferences, mut leave_preferences, mut allow_http) = (false, false, false);
    let (mut close, mut forget, mut flags) = (false, false, 0);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = || {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{arg} needs a value"))
        };
        let mut space = || space_given(arg, value()?);
        flags += 1;
        match arg.as_str() {
            "--without-spaces" => given.without_spaces = true,
            "--leave-missing-blobs" => given.leave_missing_blobs = true,
            "--replace-posts" => given.replace_posts = true,
            "--replace-preferences" => replace_preferences = true,
            "--leave-preferences" => leave_preferences = true,
            "--allow-http" => allow_http = true,
            "--let-go" => given.let_go.push(space()?),
            "--replace-space" => given.replace.push(space()?),
            "--leave-space" => given.leave.push(space()?),
            "--to" => to = Some(value()?),
            "--address-in-did" => in_did = Some(value()?),
            "--password" => password = Some(value()?),
            "--handle" => given.handle = Some(value()?),
            "--email" => given.email = Some(value()?),
            "--invite" => given.invite = Some(value()?),
            // These go with `--close` as well.
            "--yes" => {
                given.yes = true;
                flags -= 1;
            }
            "--plc" => {
                directory = Some(value()?);
                flags -= 1;
            }
            "--close" => {
                close = true;
                flags -= 1;
            }
            "--forget" => {
                forget = true;
                flags -= 1;
            }
            _ => {
                plain.push(arg.as_str());
                flags -= 1;
            }
        }
    }
    let [path, did] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    if forget && !close {
        return Err("--forget goes with --close".into());
    }
    if close {
        if flags != 0 {
            return Err(USAGE.into());
        }
        return give_up(path, did, directory, forget);
    }
    let (Some(to), Some(password)) = (to, password) else {
        return Err(USAGE.into());
    };
    given.preferences = match (replace_preferences, leave_preferences) {
        (true, true) => {
            return Err(
                "--replace-preferences and --leave-preferences say the opposite: give one or the \
                 other"
                    .into(),
            );
        }
        (true, false) => Preferences::Replace,
        (false, true) => Preferences::Leave,
        (false, false) => Preferences::Ask,
    };
    for space in &given.let_go {
        if SpaceRef::new(space).is_ok_and(|space| space.authority().as_str() != *did) {
            return Err(format!(
                "--let-go {space}: that is not a space of {did}'s own, and only those are let go of"
            ));
        }
    }
    either_goes_or_stays(&given.replace, "--replace-space", &given.leave)?;
    either_goes_or_stays(&given.let_go, "--let-go", &given.leave)?;
    if given.without_spaces && !(given.replace.is_empty() && given.let_go.is_empty()) {
        return Err(
            "--replace-space and --let-go are for spaces that go along, and --without-spaces has all \
             of them stay as they are: give one or the other"
                .into(),
        );
    }
    given.to = address_given("--to", to, allow_http)?;
    let in_did = in_did.map(|it| address_given("--address-in-did", it, allow_http));
    given.in_did = in_did.transpose()?;
    given.password = match password {
        "-" => password_from_stdin()?,
        given => given.to_owned(),
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    let going = Going {
        store: &store,
        path,
        account: &account,
        given: &given,
        settling: settling(&store, directory),
        hold: Hold {
            store: &store,
            did,
            run: solarpds_store::random().map_err(|e| e.to_string())?,
            since: Cell::new(None),
        },
        said: RefCell::new(None),
    };
    going.run()
}

/// The command with `--close`: takes back what a run has sent, if the directory has not
/// taken it, and has writes taken here again.
fn give_up(path: &str, did: &str, directory: Option<&str>, forget: bool) -> Result<(), String> {
    let store = open_to_end(path)?;
    // A door is closed by the command that opened it. One that does not read is told of by
    // what comes next.
    let before = store.before(did).ok();
    if before.is_some_and(|before| before.door.is_some() && before.operation.is_none()) {
        return Err(halted(did, Error::DoorOpen.into()));
    }
    let end = settling(&store, directory).take_back(did, false, None, forget);
    let end = end.map_err(|why| halted(did, why))?;
    let is_nothing = matches!(end, End::Nothing);
    taken_back(path, did, end)?;
    if is_nothing {
        println!("no move of {did} is on its way, and writes to it are not held back for one");
    }
    Ok(())
}

/// That no writes to the account are taken here, for one run of the command.
pub(super) struct Hold<'a> {
    /// The store.
    store: &'a Store,
    /// The account.
    did: &'a str,
    /// The run.
    run: DoorId,
    /// Since when, or since it was last said that it goes on.
    since: Cell<Option<Instant>>,
}

impl Hold<'_> {
    /// Holds the writes back, from now for an hour.
    fn begins(&self) -> Result<(), String> {
        let again = self.since.get().is_some();
        self.store
            .hold_writes(self.did, &self.run, again, now_micros()?)
            .map_err(|why| match why {
                Error::Changed => format!(
                    "another move-out of {} has begun since, or this one was taken back with \
                     --close: it ends here",
                    self.did
                ),
                why => halted(self.did, why.into()),
            })?;
        self.since.set(Some(Instant::now()));
        Ok(())
    }

    /// Has that go on, if it has begun and half of the hour is over.
    pub(super) fn goes_on(&self) -> Result<(), String> {
        let half = Duration::from_micros(RUN_MICROS / 2);
        match self.since.get() {
            Some(since) if since.elapsed() > half => self.begins(),
            _ => Ok(()),
        }
    }
}

/// What was sent of the public repo.
struct Sent {
    /// The commit that it stood at here, once it was sent.
    commit: Option<Cid>,
    /// Where it stood there last, if that is known.
    stands: Option<Stand>,
}

/// What the new server would have the DID say of itself, checked and taken apart.
struct Its {
    /// Where it is.
    address: String,
    /// The key that signs the repo there.
    signing: PublicKey,
    /// The key for its spaces there.
    spaces: Option<PublicKey>,
    /// The rotation keys that the DID is to have: those that it has, with that server's in
    /// the place of this one's.
    rotation: Vec<String>,
    /// The handle.
    handle: Option<String>,
}

impl Its {
    /// That server's part of the identity.
    fn part(&self) -> Part<'_> {
        Part {
            address: &self.address,
            signing: &self.signing,
            spaces: self.spaces.as_ref(),
            rotation: &self.rotation,
            handle: self.handle.as_deref(),
        }
    }
}

/// An account on its way out.
struct Going<'a> {
    /// The store it leaves.
    store: &'a Store,
    /// The path of that store.
    path: &'a str,
    /// The account, as it was here when this run began.
    account: &'a Account,
    /// What the command was told.
    given: &'a Told<'a>,
    /// What goes on with its identity.
    settling: Settling<'a>,
    /// What holds its writes back.
    hold: Hold<'a>,
    /// What the DID is to say, once that was shown.
    said: RefCell<Option<State>>,
}

/// What is said where the new server found the token wrong that shows whose an account is.
const CLOCKS: &str = ". That is mostly the clock of one of the two machines, which is wrong: look at \
                      both";

/// How to have another pass, if a server refused somebody for who they are: the one of a
/// door may be over by now.
fn another_pass(why: &str, did: &str, named: &str) -> String {
    if !why.contains(" 401 ") && !why.contains(" 403 ") {
        return String::new();
    }
    format!(
        ". If the password is the pass of a door, it is good for one move and not for long: at the \
         new machine `solarpds let-in <store> {did} --hostname {} --new-pass` prints another to \
         give here",
        host_of(named)
    )
}

/// Whether a server says to anybody that it has an account, and that it is active.
fn is_active_at(server: &Remote, did: &str) -> bool {
    let status = server.get("com.atproto.sync.getRepoStatus", &[("did", did)]);
    status.is_ok_and(|status| status.get("active") == Some(&Value::Bool(true)))
}

/// Where an account's identity says that it is, with the address that server is
/// asked at if that is another.
fn place(state: &State, server: &Remote) -> String {
    match state.pds() {
        Some(named) if !same_address(named, &server.base) => {
            format!("{named} (at {})", server.base)
        }
        _ => server.base.clone(),
    }
}

/// The first thing in what a server would have a DID say with a [character that nobody
/// sees](solarpds_syntax::is_unseen) in it. All of it is shown before it is signed, and no
/// name, key or address has a use for one.
fn unseen(state: &State) -> Option<&str> {
    let methods = &state.verification_methods;
    let methods = methods.iter().flat_map(|(name, key)| [name, key]);
    let services = &state.services;
    let services = services
        .iter()
        .flat_map(|(name, it)| [name, &it.kind, &it.endpoint]);
    let names = state.also_known_as.iter().chain(&state.rotation_keys);
    let mut all = names.chain(methods).chain(services);
    all.find(|text| text.contains(solarpds_syntax::is_unseen))
        .map(String::as_str)
}

impl Going<'_> {
    /// All of it: goes on with what an earlier run has sent, finishes a move that is made, or
    /// makes one.
    fn run(&self) -> Result<(), String> {
        let did = self.account.did.as_str();
        let status = self.store.account_status(self.account);
        let was_active = status.map_err(|e| e.to_string())?.is_none();
        let has_left = Cell::new(false);
        let gone = writes_open(self.store, self.path).and_then(|()| {
            let now = self.goes_on()?;
            if !now.before.is_named_by(&now.seen) {
                has_left.set(true);
                return self.has_left(&now);
            }
            self.go(&now, was_active)
        });
        gone.map_err(|why| {
            // Writes may be closed by now, and then this is over by itself.
            let _ = self.store.let_writes(did, &self.hold.run);
            let kept = self
                .store
                .before(did)
                .ok()
                .and_then(|before| before.operation);
            if kept.is_some_and(|kept| kept.maker == Maker::MoveOut) {
                return format!(
                    "{}. {did} is inactive here until it is known what becomes of that. This same \
                     command goes on with it, and `solarpds move-out {} {did} --close{}` takes it \
                     back",
                    unended(&why),
                    typed(self.path),
                    plc_flag(self.settling.directory)
                );
            }
            if has_left.get() {
                return why;
            }
            // Whoever is told only what is wrong now does not know how it stands with the
            // account, which was to take no writes for this or was left by an earlier run so
            // that nobody can use it.
            if matches!(self.store.account_status(self.account), Ok(None)) {
                return format!("{}. {did} is active here", unended(&why));
            }
            if !was_active {
                println!(
                    "{did} is deactivated here, from before this run. If it is to stay, `{}` makes \
                     it active here again",
                    activates(self.path, did, self.settling.directory)
                );
            }
            why
        })
    }

    /// Settles what is on its way, and sends once more what an earlier run has sent. Gives the
    /// DID as it is then.
    fn goes_on(&self) -> Result<Box<Present>, String> {
        let did = self.account.did.as_str();
        let halted = |why| halted(did, why);
        let before = self.store.before(did).map_err(|e| halted(e.into()))?;
        if before
            .operation
            .is_some_and(|kept| kept.maker == Maker::MoveOut)
        {
            match self.settling.go_on(did).map_err(halted)? {
                End::Settled(end) => {
                    println!("{}", told(did, &end.operation, &end.settled, &end.now.seen));
                }
                End::Stays(why) | End::Refused(why) => return Err(why),
                End::Nothing | End::LetGo(_) => {}
            }
        }
        let now = self.settling.ready(did).map_err(halted)?;
        if now.is_ended() {
            return Err(format!("{did} has been tombstoned"));
        }
        plain_address(&said_by(&now), did)?;
        Ok(now)
    }

    /// What is left where the DID names another key than the account has here: it has moved,
    /// whoever sent the operation, and the new server is to have it active.
    fn has_left(&self, now: &Present) -> Result<(), String> {
        let did = self.account.did.as_str();
        let state = said_by(now);
        let named = state.pds().ok_or_else(|| {
            format!("{did} names no server, and another key for its repo than is here")
        })?;
        let mut new = Remote::new(&self.given.to);
        let is_idle = self
            .sign_in_where_named(&state, named, &mut new)
            .map_err(|why| {
                format!(
                    "{}. {}{}",
                    unended(&why),
                    if is_active_at(&new, did) {
                        format!("{did} has moved to {named} and is active there")
                    } else {
                        format!(
                            "{did} has left this server, and may not be active at the one it went \
                             to until this command has finished"
                        )
                    },
                    another_pass(&why, did, named)
                )
            })?;
        let place = place(&state, &new);
        println!("{did} names {place} already: finishing the move");
        let has_all = is_idle
            && self.send_what_lacks(&state, &new).map_err(|why| {
                format!(
                    "{}. {did} has left this server, and is not active yet at {place}: this same \
                     command goes on with that",
                    unended(&why)
                )
            })?;
        if !has_all {
            let leaving = Leaving {
                its: OnceCell::from(state.clone()),
                ..self.leaving(&new)
            };
            let said = self.posts(&leaving)?.say_what_is_only_here();
            if let Err(why) = said {
                println!("whether {place} has all the posts that are here is not known: {why}");
            }
        }
        // Nobody can write here since that is known. Until then somebody could.
        let known = self
            .store
            .elsewhere(self.account, &solarpds_server::identity::address(named));
        if known.is_ok_and(|known| known.sent.is_some_and(|sent| sent != self.account.commit)) {
            println!(
                "what was posted here since it was sent there last is in this store alone, and does \
                 not go along: its DID names another key by now"
            );
        }
        let left = self.settling.acting(did, &mut |now| {
            let time = now_micros().map_err(Halt::Unfit)?;
            self.store.left(&now.before, &now.seen, time)?;
            Ok(())
        });
        self.finish(&*left.map_err(|why| halted(did, why))?, &new, None)
    }

    /// Has the server that the account has moved to, and where it is not active yet, get what
    /// it does not have: it may have been put back to an older copy of itself since, and what is
    /// here may be all that there is. It may also have what has been deleted since, and that is
    /// not to be public again. That is looked at anew each time, and nothing noted counts
    /// for it, since an earlier run may have ended halfway. Says whether it has all of it then:
    /// what was written there since is left as it is.
    fn send_what_lacks(&self, state: &State, new: &Remote) -> Result<bool, String> {
        let leaving = Leaving {
            its: OnceCell::from(state.clone()),
            hold: None,
            ..self.leaving(new)
        };
        // First of all, as it may ask something, and says then that nothing was changed.
        let spaces = match self.given.without_spaces {
            true => None,
            false => Some(leaving.look(true)?),
        };
        let posts = self.posts(&leaving)?;
        let known = self.store.elsewhere(self.account, &posts.server);
        let known = known.map_err(|e| e.to_string())?.there;
        let stands = posts.stand()?;
        let is_later = matches!((stands, known), (Some(now), Some(known)) if now.rev > known.rev);
        let (mut told, mut sends) = (self.given.preferences, false);
        if told == Preferences::Ask {
            told = Preferences::AskOnceMoved;
        }
        if !is_later && stands.is_none_or(|now| now.commit != self.account.commit) {
            let found = match posts.look(true) {
                Err(why) if !self.given.replace_posts => return Err(why),
                found => found.ok(),
            };
            sends = found.as_ref().is_none_or(|found| found.differs);
            let lost = found.and_then(|found| found.lost);
            if let Some(lost) = lost.filter(|_| !self.given.replace_posts) {
                return Err(format!(
                    "{lost}. To leave all as it is there, have it active there, in an app or with \
                     `solarpds activate` at that machine. Nothing was changed"
                ));
            }
        }
        if sends {
            println!(
                "{} does not have what was sent there, as after it was put back to a copy from \
                 before: it is sent once more",
                new.base
            );
            if told == Preferences::AskOnceMoved {
                told = Preferences::Replace;
            }
        }
        if let Some(asked) = posts.ask_preferences(told)? {
            return Err(format!("{asked}. Nothing was changed"));
        }
        // Before the posts: as long as those lack something, a run that comes after this one
        // knows that the preferences there are the older ones too.
        posts.send_preferences(told)?;
        let commit = (!sends).then_some(self.account.commit);
        self.send_posts(&posts, Sent { commit, stands })?;
        let Some(what) = spaces else {
            return Ok(!is_later);
        };
        if what.gone.all != 0 {
            println!(
                "{} was let go of here once {} had moved, and {} does not have it: who is in it is \
                 not known any more. What {} wrote there is still here, and `solarpds spaces \
                 export` puts it into a file",
                what.gone, self.account.did, new.base, self.account.did
            );
        }
        if what.lacks {
            let went = leaving.send(&what)?;
            println!(
                "what {} has in {} spaces is sent there once more",
                self.account.did, went.spaces
            );
        }
        Ok(!is_later)
    }

    /// Signs in to the server that an account's identity names, where it has moved
    /// to, which may be asked at another address than it goes by. Refused if the one
    /// at this address is not that server. Says whether that server says that the account
    /// is not active there.
    fn sign_in_where_named(
        &self,
        state: &State,
        named: &str,
        new: &mut Remote,
    ) -> Result<bool, String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let is_idle = |session: Value| session.get("active") == Some(&Value::Bool(false));
        // Whoever gives both addresses says that they are the same server's.
        let in_did = self.given.in_did.as_deref();
        if names(state, to) || in_did.is_some_and(|in_did| names(state, in_did)) {
            return Ok(is_idle(new.sign_in(did, &self.given.password)?));
        }
        let give = "give the address of the one it moved to with --to";
        let unknown = |why: String| {
            format!(
                "{}. {did} names {named}, and whether {to} is that server cannot be told: {give}",
                unended(&why)
            )
        };
        let session = new.sign_in(did, &self.given.password);
        let session = session.map_err(|e| unknown(e.words))?;
        if is_named(state, new).map_err(|e| unknown(e.words))? {
            Ok(is_idle(session))
        } else {
            Err(format!(
                "{did} names {named}, and {to} is not that server: {give}"
            ))
        }
    }

    /// Refuses a move that cannot be made, or that would lose something, before anything is
    /// asked of the new server but who it is, and asks before one that nobody could take back,
    /// or that takes along what somebody else did with the DID.
    /// Gives the DID of that server.
    fn may_go(&self, now: &Present, new: &Remote) -> Result<String, String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let state = said_by(now);
        let us = state.pds().unwrap_or_default();
        let time = self.store.latest_time(now_micros()?);
        let time = time.map_err(|e| e.to_string())?;
        if now
            .before
            .door
            .as_ref()
            .is_some_and(|door| door.is_open(time))
        {
            return Err(halted(did, Error::DoorOpen.into()));
        }
        let ours = key_of_ours(self.store, &state.rotation_keys).map_err(|e| e.to_string())?;
        if now.state.is_some() && ours.is_none() {
            return Err(format!(
                "{did}'s rotation keys include none of this store's: it cannot sign the move"
            ));
        }
        if let (None, Some(handle)) = (self.given.handle, state.handle())
            && is_below(handle, host_of(us))
        {
            return Err(format!(
                "the handle {handle} belongs to this server and does not go along: give the one \
                 that {did} is to have there with --handle"
            ));
        }
        if !self.given.leave_missing_blobs {
            let missing = self.missing()?;
            if missing != 0 {
                return Err(format!(
                    "{missing} of the blobs that {did}'s records name are not here, and would be \
                     missing there: --leave-missing-blobs moves without them"
                ));
            }
        }

        let described = new.get("com.atproto.server.describeServer", &[])?;
        let server = text_of(&described, "did").filter(|did| Did::new(did).is_ok());
        let server = server.ok_or("the new server names no DID of its own")?;
        let is = |host: &str| server.eq_ignore_ascii_case(&format!("did:web:{host}"));
        let is_us = |address: &str| same_address(address, us);
        if is_us(to) || self.given.in_did.as_deref().is_some_and(is_us) || is(host_of(us)) {
            return Err(format!("{to} is this server"));
        }
        println!("{to} says that it is {server}");
        // Whoever is asked by a number goes by some name, and that is no news.
        let host = host_of(to);
        let has_name = host != "localhost" && host.parse::<IpAddr>().is_err();
        if self.given.in_did.is_none() && has_name && server.starts_with("did:web:") && !is(host) {
            return Err(format!(
                "that is the name of another server than {to}, and {did} would sign a word for it \
                 to make the account. If this is right, say so by giving the address that {did} is \
                 to name with --address-in-did"
            ));
        }
        // What that is has been said when the DID was read.
        let known = self.store.known(did).map_err(|e| e.to_string())?;
        let is_changed = changed_by_others(now, &known, None).is_some();
        if is_changed {
            println!("{}", goes_along(did));
        }
        let highest = state.rotation_keys.first();
        let is_alone = ours.is_some_and(|key| Some(&key.public().to_did_key()) == highest);
        if is_alone {
            println!(
                "{did} has no recovery key above this server's. Once it has moved, {to} alone can \
                 change its identity, and nobody can take the move back: not this server, and not \
                 you. For a key of your own stop here: `solarpds plc key <key-file>` makes one, and \
                 `solarpds plc change {} {did} --recovery-key <did:key>{}` puts it above this \
                 server's",
                typed(self.path),
                plc_flag(self.settling.directory)
            );
        }
        if (is_changed || is_alone) && !self.given.yes && !agrees() {
            return Err(UNCHANGED.into());
        }
        Ok(server.to_owned())
    }

    /// How many blobs are named by what the account has here and are not here.
    fn missing(&self) -> Result<usize, String> {
        let missing = self.store.missing_blobs(self.account);
        let mut missing = missing.map_err(|e| e.to_string())?.len();
        if !self.given.without_spaces {
            let leave = &self.given.leave;
            self.store
                .space_missing_blobs(self.account, &mut |_, space| {
                    missing += usize::from(!leave.iter().any(|left| left == space));
                })
                .map_err(|e| e.to_string())?;
        }
        Ok(missing)
    }

    /// Brings the account to the new server, has its identity name that one, and finishes.
    fn go(&self, now: &Present, was_active: bool) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let mut new = Remote::new(to);
        let server_did = self.may_go(now, &new)?;
        let spaces = || match self.given.without_spaces {
            true => Ok(0),
            false => count(self.store, self.account),
        };
        // Before an account is made there, which could not be taken back: one
        // from before spaces mostly says so to anybody.
        let some = spaces()?;
        if some != 0 {
            self.leaving(&new).can_go(some)?;
        }
        let there = self.sign_in_or_make(&mut new, &server_did, now)?;

        let leaving = self.leaving(&new);
        let made_there = |why: String| {
            if there {
                return why;
            }
            format!(
                "{}. An account for {did} was made at {to} and stays there, deactivated: the next \
                 move-out to it goes on with that one",
                unended(&why)
            )
        };
        // Whether it can go there at all, before all that takes long.
        let its = leaving.its().map_err(|why| made_there(why.words))?;
        self.wanted(now, its).map_err(made_there)?;
        let ready = || match spaces()? {
            0 => Ok(false),
            spaces => leaving.ready(spaces).map(|()| true).map_err(made_there),
        };
        let asked = ready()?;
        // And what it has from a time the account was there before: its public posts and
        // preferences first, and what it has in spaces.
        let posts = self.posts(&leaving)?;
        if !there {
            posts.forget()?;
        }
        let (stood, lost) = self.look_at_posts(&posts, there)?;
        let named = !(self.given.replace.is_empty() && self.given.leave.is_empty());
        let mut looked = None;
        if !self.given.without_spaces && (there || named) {
            // Whoever is asked about both is told of both at once.
            looked = Some(leaving.look(there).map_err(|why| match &lost {
                Some(lost) => format!("{}. And {lost}", unended(&why)),
                None => why,
            })?);
        }
        if let Some(lost) = lost {
            return Err(lost);
        }

        // All that takes long goes while the account is in use.
        let first = Sent {
            commit: None,
            stands: stood,
        };
        let mut sent = self.send_posts(&posts, first)?;
        if was_active {
            println!(
                "{did} takes no writes here from now on while the last of it is sent. Should this \
                 command be stopped, it takes them again within the hour"
            );
        }
        let mut tries = 0;
        loop {
            self.hold.begins()?;
            // An app may have changed something of its spaces until just now. Of an
            // account that was only made there now, the new server can have none
            // but what somebody else has made there meanwhile.
            let what = match looked.take() {
                Some(looked) if leaving.is_still(&looked)? => looked,
                None if self.given.without_spaces || leaving.deleted()?.is_empty() => {
                    Looked::default()
                }
                _ => leaving.look(there)?,
            };
            sent = self.send_posts(&posts, sent)?;
            // An account that was only made there now has none that anybody set.
            let preferences = posts.send_preferences(if there {
                self.given.preferences
            } else {
                Preferences::Replace
            })?;
            // An app may have made the first of them just before.
            if asked || ready()? {
                let went = leaving.send(&what)?;
                println!(
                    "what {did} has in {} spaces is at {to} too, with {} blobs",
                    went.spaces, went.blobs
                );
                leaving.send_again(&went)?;
            }
            let is_all = self.given.without_spaces || leaving.all_sent(&what)?;
            self.hold.begins()?;
            let end = match sent.commit.filter(|_| is_all) {
                None => Err(Error::Changed.into()),
                Some(_) if now.state.is_none() => return self.publish(now, its),
                Some(commit) => {
                    let copied = Copied {
                        run: self.hold.run,
                        commit,
                        preferences,
                    };
                    let mut make = |then: &Present| {
                        self.settling.is_as_agreed(now, then)?;
                        self.operation(then, its).map(Some)
                    };
                    self.settling
                        .carry_out(did, By::MoveOut(&copied), &mut make)
                }
            };
            match end {
                Err(Halt::Store(Error::Changed)) if tries < TRIES => {
                    tries += 1;
                    println!(
                        "something of {did} was changed here meanwhile, and is sent once more"
                    );
                    looked = Some(what);
                }
                Err(Halt::Store(Error::Changed)) => {
                    return Err(format!(
                        "{did} was written to here again and again while it was sent to {to}: run \
                         this same command again"
                    ));
                }
                Err(why) => return Err(halted(did, why)),
                Ok(end) => return self.ended(end, &new, &what.delete),
            }
        }
    }

    /// What follows once it is known what became of the operation.
    fn ended(&self, end: End, new: &Remote, delete: &BTreeSet<String>) -> Result<(), String> {
        let did = self.account.did.as_str();
        match end {
            End::Settled(end) if matches!(end.settled, Settled::Landed(_)) => {
                let state = said_by(&end.now);
                let sent_to = self.given.in_did.as_deref().unwrap_or(&self.given.to);
                if names(&state, sent_to) {
                    return self.finish(&end.now, new, Some(delete));
                }
                Err(format!(
                    "{did} has left this server, and is inactive here. But its DID names {} by now, \
                     and not {sent_to}: somebody who has one of its keys has changed it since",
                    shown(state.pds(), "no server")
                ))
            }
            End::Settled(end) => Err(told(did, &end.operation, &end.settled, &end.now.seen)),
            End::Refused(why) => Err(format!("{}. Nothing has moved", unended(&why))),
            End::Stays(why) => Err(why),
            End::Nothing | End::LetGo(_) => Err(format!("{did} has not moved")),
        }
    }

    /// The operation that names the new server, signed.
    fn operation(&self, now: &Present, its: &State) -> Result<Value, String> {
        let did = self.account.did.as_str();
        let state = now.state.as_ref();
        let state = state.ok_or_else(|| format!("{did} has been tombstoned"))?;
        if !now.before.is_named_by(&now.seen) {
            return Err(format!(
                "{did} names {} by now, and another key than is here: run this same command again",
                shown(now.seen.chain.server(), "no server")
            ));
        }
        let wanted = self.wanted(now, its)?.1;
        let key = key_of_ours(self.store, &state.rotation_keys);
        let key = key.map_err(|e| e.to_string())?;
        let key = key.ok_or("no key of this store's is among the rotation keys any more")?;
        let prev = now.log.last().and_then(plc::cid);
        let prev = prev.ok_or("the DID's chain has no last operation")?;
        plc::sign(&wanted.operation(Some(&prev)), &key)
            .ok_or_else(|| "the operation could not be signed".into())
    }

    /// What the DID is to say, and the new server's part of that. What it says now stays where
    /// that server says nothing, its part is put in, and what else it would have the DID say
    /// is added. All that is new is named, once: whoever runs that server chose it.
    fn wanted(&self, now: &Present, its: &State) -> Result<(Its, State), String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let was = said_by(now);
        if let Some(odd) = unseen(its) {
            return Err(format!(
                "{to} would have {did} say something with characters in it that nobody sees, or \
                 that a terminal could take for commands, and that is not signed: {}",
                shown(Some(odd), "")
            ));
        }
        let key = |key: Option<&str>| key.and_then(|key| PublicKey::from_did_key(key).ok());
        let address = its
            .pds()
            .ok_or_else(|| format!("{to} does not say where it is"))?;
        let expected = self.given.in_did.as_deref().unwrap_or(to);
        if !same_address(address, expected) {
            return Err(format!(
                "{to} says that {did} is to name {address}, and not {expected}: if that is right, \
                 give --address-in-did {}",
                typed(address)
            ));
        }
        let ours = self.store.plc_rotation_keys().map_err(|e| e.to_string())?;
        let ours: Vec<String> = ours.iter().map(|key| key.public().to_did_key()).collect();
        // Its keys take the place of ours, so whoever is above us is above it.
        let is_ours = |key: &String| ours.contains(key);
        let place = was.rotation_keys.iter().position(is_ours);
        let mut rotation = was.rotation_keys.clone();
        rotation.retain(|key| !is_ours(key));
        let new = its
            .rotation_keys
            .iter()
            .filter(|key| !rotation.contains(key));
        let new: Vec<String> = new.cloned().collect();
        let place = place.unwrap_or(rotation.len()).min(rotation.len());
        rotation.splice(place..place, new);
        if now.state.is_some() && rotation.is_empty() {
            return Err(format!(
                "{to} names no rotation key, and {did} would have none"
            ));
        }
        if rotation.len() > MOST_KEYS {
            return Err(format!(
                "{did} would have {} rotation keys, and the directory takes {MOST_KEYS}: take one \
                 out with `solarpds plc change {} {did} --drop-key <did:key>`",
                rotation.len(),
                typed(self.path)
            ));
        }
        let its_part = Its {
            address: address.to_owned(),
            signing: key(its.signing_key())
                .ok_or_else(|| format!("{to} names no key for {did}'s repo"))?,
            spaces: key(its
                .verification_methods
                .iter()
                .find(|(name, _)| name == SPACES_METHOD)
                .map(|(_, key)| key.as_str())),
            rotation,
            handle: its.handle().or(self.given.handle).map(str::to_owned),
        };
        let mut wanted = its_part.part().put_in(&was);
        for name in &its.also_known_as {
            if !wanted.also_known_as.contains(name) {
                wanted.also_known_as.push(name.clone());
            }
        }
        for (name, key) in &its.verification_methods {
            let is_part = name == "atproto" || name == SPACES_METHOD;
            match wanted
                .verification_methods
                .iter_mut()
                .find(|(it, _)| it == name)
            {
                Some(_) if is_part => {}
                Some((_, there)) => there.clone_from(key),
                None => wanted
                    .verification_methods
                    .push((name.clone(), key.clone())),
            }
        }
        for (name, service) in &its.services {
            match wanted.services.iter_mut().find(|(it, _)| it == name) {
                Some(_) if name == PDS_SERVICE => {}
                Some((_, there)) => *there = service.clone(),
                None => wanted.services.push((name.clone(), service.clone())),
            }
        }
        handle_free(self.store, wanted.handle(), did)?;
        if self.said.borrow().as_ref() != Some(&wanted) {
            self.say_what_is_new(&was, &wanted);
            *self.said.borrow_mut() = Some(wanted.clone());
        }
        Ok((its_part, wanted))
    }

    /// Names what the DID is to say that it does not say now, and the rotation keys that stay:
    /// one of them may be somebody else's.
    fn say_what_is_new(&self, was: &State, wanted: &State) {
        let did = &self.account.did;
        println!("{did} is to say this from then on, which it does not say now:");
        println!("  server  {}", shown(wanted.pds(), "none"));
        let (before, handle) = (was.handle(), wanted.handle());
        if before != handle {
            let (before, handle) = (shown(before, "none"), shown(handle, "none"));
            println!("  handle  {handle}, and not {before}");
        }
        // The first of the names is the handle.
        for name in wanted.also_known_as.iter().skip(1) {
            if !was.also_known_as.contains(name) {
                println!("  name  {name}");
            }
        }
        for key in &wanted.rotation_keys {
            if !was.rotation_keys.contains(key) {
                println!("  key  {key}, which can change all of this");
            }
        }
        for (name, key) in &wanted.verification_methods {
            let is_part = name == "atproto" || name == SPACES_METHOD;
            if !is_part
                && !was
                    .verification_methods
                    .iter()
                    .any(|it| it.0 == *name && it.1 == *key)
            {
                println!("  key #{name}  {key}");
            }
        }
        for (name, service) in &wanted.services {
            let mut before = was.services.iter();
            if name != PDS_SERVICE && !before.any(|(it, there)| it == name && there == service) {
                println!("  service #{name}  {}, {}", service.kind, service.endpoint);
            }
        }
        let stay = wanted.rotation_keys.iter();
        let stay = lines(stay.filter(|key| was.rotation_keys.contains(key)));
        if !stay.is_empty() {
            println!("These keys go along, and each can change all of this. Are they yours?{stay}");
        }
    }

    /// The end of a run for a `did:web`, whose owner has to publish what it is to say. Writes
    /// stay held back: what is written from now on is not at the new server.
    fn publish(&self, now: &Present, its: &State) -> Result<(), String> {
        let did = self.account.did.as_str();
        let part = self.wanted(now, its)?.0;
        let present = Value::decode(&now.seen.document).ok();
        let (url, document) = part
            .part()
            .document(did, present.as_ref())
            .ok_or_else(|| format!("the document of {did} could not be written"))?;
        println!(
            "All of {did} is at {} by now. It moves when its document says so. Publish this at \
             {url}:\n{document}\nThen run this same command again within the hour: until then no \
             writes are taken here. After that they are again, and what is written then goes along \
             only if this command is run once more before the document is published. Others may \
             have the old document for a day.",
            self.given.to
        );
        Ok(())
    }

    /// Looks at what the new server has of the account's public posts and preferences,
    /// if the account was there before this run. Gives where the repo stood there, and
    /// what the owner is to say or do first, if there is something that would be lost.
    fn look_at_posts(
        &self,
        posts: &Posts<'_>,
        there: bool,
    ) -> Result<(Option<Stand>, Option<String>), String> {
        if !there {
            return Ok((None, None));
        }
        let (stood, lost) = match self.given.replace_posts {
            true => (None, None),
            false => {
                let found = posts.look(false)?;
                (found.stand, found.lost)
            }
        };
        let asked = posts.ask_preferences(self.given.preferences)?;
        let mut lost: Vec<String> = lost.into_iter().chain(asked).collect();
        if lost.is_empty() {
            return Ok((stood, None));
        }
        lost.push("Nothing was changed".into());
        Ok((stood, Some(lost.join(". "))))
    }

    /// Its public posts and preferences, to be sent to the new server.
    fn posts<'b>(&'b self, leaving: &Leaving<'b>) -> Result<Posts<'b>, String> {
        Ok(Posts {
            store: self.store,
            path: self.path,
            account: self.account,
            at: leaving.new,
            server: leaving.server()?,
        })
    }

    /// What the account has in spaces, to be sent to the new server.
    fn leaving<'b>(&'b self, new: &'b Remote) -> Leaving<'b> {
        Leaving {
            store: self.store,
            account: self.account,
            new,
            its: OnceCell::new(),
            replace: &self.given.replace,
            leave: &self.given.leave,
            hold: Some(&self.hold),
        }
    }

    /// Signs in at the new server as the account, or makes it there if it cannot
    /// be signed in to; says whether it was there. Moving back to where it was,
    /// it is there already, deactivated. Refused if that server says that it is
    /// active, as after a move here whose last step failed: its apps may have gone on
    /// writing there, and the repo from here would take the place of that.
    fn sign_in_or_make(
        &self,
        new: &mut Remote,
        server_did: &str,
        now: &Present,
    ) -> Result<bool, String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let password = &self.given.password;
        let signing_in = match new.sign_in(did, password) {
            Err(why) => why,
            Ok(session) => {
                let there = session.get("active");
                if there == Some(&Value::Bool(true)) {
                    return Err(format!(
                        "{did} is active at {to} too, though its DID names this server. What was \
                         written there since it left is not here, and this move would put what is \
                         here in its place, so nothing was changed. Fetch what is only there with \
                         `solarpds bring-posts {} {did} {} --password -`, and have the \
                         account deactivated there: the last command of the move-in from there does \
                         that when it is run again, and so does an app. Then run this same command \
                         again",
                        typed(self.path),
                        from_there(to)
                    ));
                }
                let idle = match there {
                    Some(Value::Bool(false)) => ", deactivated",
                    _ => "",
                };
                println!("{did} has an account at {to} already{idle}: it is brought up to date");
                return Ok(true);
            }
        };
        let handle = self.given.handle.or(now.seen.handle.as_deref());
        let handle =
            handle.ok_or_else(|| format!("{did} has no handle: give one with --handle"))?;
        let mut fields = vec![
            ("did", did),
            ("handle", handle),
            ("password", password.as_str()),
        ];
        fields.extend(self.given.email.map(|email| ("email", email)));
        fields.extend(self.given.invite.map(|invite| ("inviteCode", invite)));
        let text = |(name, value): (&'static str, &str)| (name, Value::Text(value.to_owned()));
        let made = object(fields.into_iter().map(text).collect());
        // A token for the new server, signed with the account's own key, that
        // shows the new account is the DID's.
        let time = now_micros()? / 1_000_000;
        let mut claims = format!("{{\"iat\":{time},\"exp\":{},", time + 180).into_bytes();
        claims.extend_from_slice(b"\"iss\":");
        json_string(did, &mut claims);
        claims.extend_from_slice(b",\"aud\":");
        json_string(server_did, &mut claims);
        claims.extend_from_slice(b",\"lxm\":\"com.atproto.server.createAccount\"}");
        let token = self
            .store
            .sign_service_token(self.account, &claims)
            .map_err(|e| e.to_string())?
            .ok_or("the store holds no signing key for the account")?;
        let made = new
            .post_with("com.atproto.server.createAccount", &made, &token)
            .map_err(|why| {
                let hint = if why.no_such_method() {
                    format!(
                        ". If that is a Solar PDS, it takes an account only while a door is open for \
                         it: run `solarpds let-in <store> {did} --hostname <name>` at that machine, \
                         and give the pass that it prints as the password here"
                    )
                } else if why.is("JwtExpired") || why.is("BadJwt") {
                    CLOCKS.to_owned()
                } else if self.given.email.is_none() && why.words.contains("Email") {
                    ". Give one with --email".to_owned()
                } else {
                    String::new()
                };
                format!(
                    "{}; and signing in there as {did} failed too: {}{hint}",
                    why.words,
                    unended(&signing_in.words)
                )
            })?;
        match text_of(&made, "accessJwt") {
            Some(access) => new.keep_session(did, password, access.to_owned()),
            None => _ = new.sign_in(did, password)?,
        }
        Ok(false)
    }

    /// Sends the repo, unless it is there already as it stands here, and the blobs that the
    /// new server says it lacks. `last` is what was sent before in this run. If the repo there
    /// does not stand where it did then, somebody has written in it, and it is looked at first.
    fn send_posts(&self, posts: &Posts<'_>, last: Sent) -> Result<Sent, String> {
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let is_as_it_was = match last.stands {
            None => true,
            Some(_) => posts.stand().map_err(String::from)? == last.stands,
        };
        if !is_as_it_was && let (_, Some(lost)) = self.look_at_posts(posts, true)? {
            return Err(lost);
        }
        let here = self.store.account(did).map_err(|e| e.to_string())?;
        let here = here.ok_or_else(|| format!("{did} is not here any more"))?;
        let mut sent = last;
        if !is_as_it_was || sent.commit != Some(here.commit) {
            // The repo, written to a file beside the store and sent from it. What is sent is
            // kept first: the answer may not come.
            let commit = posts.sending()?;
            let mut car = self.store.scratch().map_err(|e| e.to_string())?;
            self.store
                .export_repo(did, &mut car)
                .map_err(|e| e.to_string())?;
            let length = car.metadata().map_err(|e| e.to_string())?.len();
            let method = "com.atproto.repo.importRepo";
            posts
                .at
                .send_file(method, "application/vnd.ipld.car", &mut car, length)?;
            drop(car);
            // It is there now, whatever comes of the next question. It may go by a revision of
            // its own from here on.
            posts.arrived()?;
            let stands = posts.stand().ok().flatten();
            if let Some(now) = stands.filter(|now| now.commit == commit) {
                posts.since(now)?;
            }
            sent = Sent {
                commit: Some(commit),
                stands,
            };
        }
        let blobs = self.send_blobs(posts.at)?;
        println!("{did}'s posts are at {to}, with {blobs} blobs sent this time");
        Ok(sent)
    }

    /// Sends the blobs that the new server says it lacks; gives how many.
    fn send_blobs(&self, new: &Remote) -> Result<usize, String> {
        let method = "com.atproto.repo.listMissingBlobs";
        let mut cursor: Option<String> = None;
        let mut listing = Listing::new(new, method, self.store, self.account)?;
        let mut blobs = 0;
        loop {
            let mut query = vec![("limit", "500")];
            if let Some(cursor) = &cursor {
                query.push(("cursor", cursor));
            }
            let page = new.get(method, &query)?;
            let missing: Vec<String> = match page.get("blobs") {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|b| text_of(b, "cid").map(str::to_owned))
                    .collect(),
                _ => Vec::new(),
            };
            listing.page(&missing)?;
            for cid in &missing {
                self.hold.goes_on()?;
                let parsed = Cid::parse(cid)
                    .map_err(|_| format!("{} listed {cid:?}, which is not a CID", new.base))?;
                let blob = self.store.blob(self.account, &parsed);
                let Some(blob) = blob.map_err(|e| e.to_string())? else {
                    println!("blob {cid} is not here either; it stays missing");
                    continue;
                };
                let mut file =
                    File::open(&blob.path).map_err(|e| format!("{}: {e}", blob.path.display()))?;
                let method = "com.atproto.repo.uploadBlob";
                new.send_file(method, &blob.mime, &mut file, blob.size)?;
                blobs += 1;
            }
            cursor = listing.cursor(&page)?;
            if missing.is_empty() || cursor.is_none() {
                return Ok(blobs);
            }
        }
    }

    /// What is left once the DID names the new server, `now`: the account is made active
    /// there, and its spaces are let go of here. If it is cut short, the same command does it.
    /// `deleted` is as in [`Leaving::let_go`].
    fn finish(
        &self,
        now: &Present,
        new: &Remote,
        deleted: Option<&BTreeSet<String>>,
    ) -> Result<(), String> {
        let state = said_by(now);
        let (did, to) = (self.account.did.as_str(), self.given.to.as_str());
        let place = place(&state, new);
        let named = state.pds().unwrap_or(to).to_owned();
        let again = "run this same command again to finish the move";
        // The new server first: once the DID names it, the account is to be active there
        // whatever else happens. It may be a little behind with what the directory has.
        let activate = &mut || new.post_empty("com.atproto.server.activateAccount");
        Remote::with_patience(activate).map_err(|e| {
            format!(
                "{}. {did} names {place}, and it may be that it is not active yet there: {again}",
                unended(&e.words)
            )
        })?;
        // The document kept here is for the record, and a store that will not take it (writes
        // closed meanwhile) is said, not a reason to stop.
        if let Err(e) = keep_identity(self.store, did, &now.seen) {
            println!("the new DID document was not kept here: {e}");
        }
        println!("{did} has moved to {place}: its DID names it, it is active there and not here");
        let leaving = Leaving {
            its: OnceCell::from(state),
            hold: None,
            ..self.leaving(new)
        };
        leaving.say_what_was_begun()?;
        if self.given.without_spaces {
            if count(self.store, self.account)? != 0 {
                self.tell_from_now_on().map_err(|e| {
                    format!(
                        "{did} has moved, but what others on this server had written in its spaces \
                         by then is not told to {to} yet: {}. Until it is, {again}",
                        unended(&e)
                    )
                })?;
                println!(
                    "what {did} has in spaces is still here, as --without-spaces asks, and this \
                     run did not send it to {to}: what that has of them from before is served \
                     there. Nobody is served what is here while {did} is not active here, and no \
                     command removes it: it goes only with {path}, {path}.blobs and every copy \
                     made of them",
                    path = self.path
                );
            }
            return Ok(());
        }
        let kept = leaving.let_go(deleted, &self.given.let_go).map_err(|e| {
            format!(
                "{did} has moved, but its spaces have not been let go of here: {}. What others on \
                 this server had written in them by then is not told to {to} until that is done: \
                 {again}{}",
                unended(&e),
                another_pass(&e, did, &named)
            )
        })?;
        if kept.all != 0 {
            let mut flags = Vec::new();
            for space in &kept.named {
                flags.push(format!("--let-go {}", typed(space)));
            }
            return Err(format!(
                "{did} has moved, but these of its spaces have not been let go of here: {kept}. Why \
                 is said of each above; any others have been let go of. Where {to} has something \
                 else of one because it was changed there after {did} left, as when this store was \
                 put back to a copy from before, or where {did} deleted it there, run this same \
                 command again with `--let-go <space>`, which lets go of it here all the same: what \
                 {did} wrote in it stays in this store, and what is at {to} stays as it is. That is \
                 `{}` for those named here. Only where {to} is to have one and does not have it, run \
                 this same command again as it is once it has",
                flags.join(" ")
            ));
        }
        leaving.say_what_stays(self.path)
    }

    /// Has what others here wrote in the account's spaces told to the server that it
    /// is at, where all of them stay here as they are. That server may have them from
    /// before, with these people in them.
    fn tell_from_now_on(&self) -> Result<(), String> {
        let mut all = BTreeSet::new();
        self.store
            .spaces_here(self.account, &mut |space| {
                all.insert(space.to_owned());
            })
            .map_err(|e| e.to_string())?;
        self.store
            .spaces_left_but(self.account, &all)
            .map_err(|e| e.to_string())
    }
}

/// A list of blobs read a page at a time from another server, bounded so
/// that a server, hostile or broken, can neither keep it going for ever
/// nor make it hold much: every page must name a blob the list has not
/// named before, the list may name at most twice the blobs the records
/// here refer to and a thousand more, each name at most 128 bytes, and a
/// cursor at most 1 KiB.
struct Listing<'a> {
    server: &'a Remote,
    nsid: &'a str,
    listed: std::collections::BTreeSet<String>,
    most: usize,
}

impl<'a> Listing<'a> {
    fn new(
        server: &'a Remote,
        nsid: &'a str,
        store: &Store,
        account: &Account,
    ) -> Result<Self, String> {
        let blobs = store
            .referenced_blob_count(account)
            .map_err(|e| e.to_string())?;
        Ok(Listing {
            server,
            nsid,
            listed: std::collections::BTreeSet::new(),
            most: blobs.saturating_mul(2).saturating_add(1000),
        })
    }

    fn refused(&self, why: &str) -> String {
        format!("{} gave {} {why}", self.server.base, self.nsid)
    }

    /// Takes a page's names of blobs.
    fn page(&mut self, cids: &[String]) -> Result<(), String> {
        if cids.iter().any(|c| c.len() > 128) {
            return Err(self.refused("a name longer than a CID"));
        }
        if self.listed.len().saturating_add(cids.len()) > self.most {
            return Err(self.refused("more blobs than the records here call for"));
        }
        let fresh = cids
            .iter()
            .filter(|c| self.listed.insert((*c).clone()))
            .count();
        if !cids.is_empty() && fresh == 0 {
            return Err(self.refused("a page with nothing it had not listed before"));
        }
        Ok(())
    }

    /// The cursor for the next page, if there is one.
    fn cursor(&self, page: &Value) -> Result<Option<String>, String> {
        match text_of(page, "cursor") {
            Some(cursor) if cursor.len() > 1024 => Err(self.refused("a cursor longer than 1 KiB")),
            found => Ok(found.map(str::to_owned)),
        }
    }
}
