//! The `move-out` command: an account goes from here to another PDS, in one run.

use super::leaving::{Leaving, Looked, count};
use super::posts::{Posts, Preferences};
use super::remote::{Remote, object, text_of};
use super::{
    either_goes_or_stays, handle_free, is_named, is_news, keep_identity, password_from_stdin, say,
    space_given, typed, writes_open,
};
use crate::{USAGE, not_made, now_micros, open};
use solarpds_drisl::{Cid, Value, json_string};
use solarpds_repo::SigningKey;
use solarpds_repo::plc::{self, State};
use solarpds_server::identity::{
    Sent, Stop, current, has_its_key, names, same_address, send_operation, unended,
};
use solarpds_server::plc_directory;
use solarpds_store::{Account, Stand, Store};
use solarpds_syntax::SpaceRef;
use std::cell::{Cell, OnceCell};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Seek;

/// The `move-out` command.
pub fn move_out(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut to, mut password, mut handle, mut email, mut invite) = (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let (mut without_spaces, mut replace_posts) = (false, false);
    let (mut replace_preferences, mut leave_preferences) = (false, false);
    let (mut let_go, mut replace, mut leave) = (Vec::new(), Vec::new(), Vec::new());
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--without-spaces" => without_spaces = true,
            "--replace-posts" => replace_posts = true,
            "--replace-preferences" => replace_preferences = true,
            "--leave-preferences" => leave_preferences = true,
            "--let-go" => let_go.push(space_given("--let-go", value("--let-go")?)?),
            "--replace-space" => {
                replace.push(space_given("--replace-space", value("--replace-space")?)?);
            }
            "--leave-space" => {
                leave.push(space_given("--leave-space", value("--leave-space")?)?);
            }
            "--to" => to = Some(value("--to")?),
            "--password" => password = Some(value("--password")?),
            "--handle" => handle = Some(value("--handle")?),
            "--email" => email = Some(value("--email")?),
            "--invite" => invite = Some(value("--invite")?),
            "--plc" => directory = value("--plc")?,
            "--close"
            | "--forget"
            | "--leave-missing-blobs"
            | "--address-in-did"
            | "--allow-http" => return Err(not_made(&format!("move-out {arg}"))),
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store_path, did], Some(to), Some(password)) = (plain.as_slice(), to, password) else {
        return Err(USAGE.into());
    };
    let preferences = match (replace_preferences, leave_preferences) {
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
    for space in &let_go {
        if SpaceRef::new(space).is_ok_and(|space| space.authority().as_str() != *did) {
            return Err(format!(
                "--let-go {space}: that is not a space of {did}'s own, and only those are let go of"
            ));
        }
    }
    either_goes_or_stays(&replace, "--replace-space", &leave)?;
    either_goes_or_stays(&let_go, "--let-go", &leave)?;
    if without_spaces && !(replace.is_empty() && let_go.is_empty()) {
        return Err(
            "--replace-space and --let-go are for spaces that go along, and --without-spaces has all \
             of them stay as they are: give one or the other"
                .into(),
        );
    }
    let read;
    let password = match password {
        "-" => {
            read = password_from_stdin()?;
            read.as_str()
        }
        given => given,
    };
    let store = open(store_path, false)?;
    let account = store
        .account(did)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account {did} in that store"))?;
    let was_active = is_active(&store, &account)?;
    // Whoever is told only what is wrong now does not know that an earlier run left
    // the account so that nobody can use it.
    let idle = |why: String| {
        if !was_active {
            println!(
                "{did} is deactivated here, from before this run, and may be active nowhere until \
                 this command has gone through. Only if the PLC directory still names this server \
                 for it is it to be made active here instead, with `solarpds activate {} {did}`",
                typed(store_path)
            );
        }
        why
    };
    writes_open(&store, store_path).map_err(idle)?;
    let (state, log) = current(directory, did).map_err(idle)?;
    let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
    let ours = rotation.public().to_did_key();
    let left = |now: State, new: Remote, deleted: Option<&BTreeSet<String>>| {
        let left = Finish {
            store: &store,
            path: store_path,
            account: &account,
            new: &new,
            without_spaces,
            let_go: &let_go,
            replace: &replace,
            leave: &leave,
        };
        left.finish(&now, deleted)
    };
    if !state.rotation_keys.contains(&ours) {
        // Once an account has moved away, that is how it is.
        if let (false, Some(named)) = (was_active, state.pds()) {
            let new = sign_in_where_named(&state, named, to, did, password).map_err(idle)?;
            println!(
                "the PLC directory names {} for {did} already: finishing the move",
                place(&state, &new)
            );
            return left(state, new, None);
        }
        let mut why = format!(
            "{did}'s rotation keys do not include this store's, {ours}: it cannot sign the move"
        );
        if let (true, Some(named)) = (was_moved(&store, &account, &state)?, state.pds()) {
            why.push_str(&format!(
                ". The PLC directory names {named} for it by now, with a key that is not here: it \
                 has moved there, and is not to be active here as well. Run `solarpds deactivate \
                 {} {did}`, and then this same command again to finish the move. What was posted \
                 here since it was sent is in this store alone",
                typed(store_path)
            ));
        }
        return Err(why);
    }
    let going = Going {
        store: &store,
        path: store_path,
        account: &account,
        directory,
        to,
        replace_posts,
        preferences,
        without_spaces,
        replace: &replace,
        leave: &leave,
        was_active,
        kept: store.did_doc(&account).map_err(|e| e.to_string())?,
        state: &state,
        stopped: Cell::new(false),
        named: OnceCell::new(),
    };
    let handle = handle
        .map(str::to_owned)
        .or_else(|| state.handle().map(str::to_owned))
        .ok_or_else(|| format!("{did} has no handle: give one with --handle"));
    let gone = handle.map_err(Stop::from).and_then(|handle| {
        let mut fields = vec![
            ("did", Value::Text(did.to_string())),
            ("handle", Value::Text(handle)),
            ("password", Value::Text(password.to_owned())),
        ];
        if let Some(email) = email {
            fields.push(("email", Value::Text(email.to_owned())));
        }
        if let Some(invite) = invite {
            fields.push(("inviteCode", Value::Text(invite.to_owned())));
        }
        going.go(password, &object(fields), &log, &rotation)
    });
    match gone {
        Ok((now, new, deleted)) => left(now, new, Some(&deleted)),
        Err(stop) => {
            going.stop(stop.sent);
            Err(stop.why)
        }
    }
}

/// Whether an account is active here.
fn is_active(store: &Store, account: &Account) -> Result<bool, String> {
    let status = store.account_status(account).map_err(|e| e.to_string())?;
    Ok(status.is_none())
}

/// Whether an account's identity names another server than the document that is
/// kept here, and a key for its repo that this store does not have.
fn was_moved(store: &Store, account: &Account, state: &State) -> Result<bool, String> {
    let has_key = has_its_key(store, account, state)?;
    Ok(!has_key && is_news(store, account, state)?)
}

/// Where an account's identity says that it is, with the address that server is
/// asked at if that is another.
fn place(state: &State, server: &Remote) -> String {
    match state.pds() {
        Some(named) if same_address(named, &server.base) => server.base.clone(),
        Some(named) => format!("{named} (at {})", server.base),
        None => server.base.clone(),
    }
}

/// Signs in to the server that an account's identity names, where it has moved
/// to, which may be asked at another address than it goes by. Refused if the one
/// at this address is not that server.
fn sign_in_where_named(
    state: &State,
    named: &str,
    to: &str,
    did: &str,
    password: &str,
) -> Result<Remote, String> {
    let mut new = Remote::new(to);
    if names(state, to) {
        new.sign_in(did, password)?;
        return Ok(new);
    }
    let named = format!("PLC directory names {named} for {did}");
    let give = "give the address of the one it moved to with --to";
    let unknown = |why: String| {
        format!(
            "{}. The {named}, and whether {to} is that server cannot be told: {give}",
            unended(&why)
        )
    };
    new.sign_in(did, password).map_err(|e| unknown(e.words))?;
    if is_named(state, &new).map_err(|e| unknown(e.words))? {
        Ok(new)
    } else {
        Err(format!("the {named}, and {to} is not that server: {give}"))
    }
}

/// An account on its way out, until the directory has taken the operation that
/// names the new server.
struct Going<'a> {
    /// The store it leaves.
    store: &'a Store,
    /// The path of that store.
    path: &'a str,
    /// The account, as it is here.
    account: &'a Account,
    /// The address of the PLC directory.
    directory: &'a str,
    /// The address of the server it moves to.
    to: &'a str,
    /// Whether the public posts here take the place of what is there, whatever that is.
    replace_posts: bool,
    /// What is to be done where the preferences have been changed at both.
    preferences: Preferences,
    /// Whether what it has in spaces stays here.
    without_spaces: bool,
    /// The spaces in which what is here is to take the place of what is there.
    replace: &'a [String],
    /// The spaces that are to stay as they are, at both.
    leave: &'a [String],
    /// Whether it was active here when this run began.
    was_active: bool,
    /// The DID document that was kept here when this run began.
    kept: Option<Vec<u8>>,
    /// What its DID was when this run began.
    state: &'a State,
    /// Whether this run has deactivated it here.
    stopped: Cell<bool>,
    /// Where the operation says that the account is, once that is known.
    named: OnceCell<String>,
}

impl Going<'_> {
    /// Brings the account to the new server and has the directory name that one.
    /// `made` is what the new server is asked for if the account is not there.
    /// Gives what the DID is now, the new server with a session there, and which
    /// of the spaces deleted here are to be deleted there.
    fn go(
        &self,
        password: &str,
        made: &Value,
        log: &[Value],
        rotation: &SigningKey,
    ) -> Result<(State, Remote, BTreeSet<String>), Stop> {
        let (store, account, to) = (self.store, self.account, self.to);
        let did = account.did.as_str();
        let mut new = Remote::new(to);
        let described = new
            .get("com.atproto.server.describeServer", &[])
            .map_err(String::from)?;
        let server_did =
            text_of(&described, "did").ok_or("the new server names no DID of its own")?;
        let spaces = || match self.without_spaces {
            true => Ok(0),
            false => count(store, account),
        };
        // Before an account is made there, which could not be taken back: one
        // from before spaces mostly says so to anybody.
        let some = spaces()?;
        if some != 0 {
            self.leaving(&new).can_go(some)?;
        }
        let there = self.sign_in_or_make(&mut new, server_did, password, made)?;

        // Asked before anything here is touched, of a server that may be from
        // before spaces.
        let leaving = self.leaving(&new);
        let ready = || match spaces()? {
            0 => Ok(false),
            spaces => leaving.ready(spaces).map(|()| true).map_err(|why| {
                if there {
                    why
                } else {
                    format!(
                        "{}. An account for {did} was made at {to} and stays there, deactivated: \
                         the next move-out to it goes on with that one",
                        unended(&why)
                    )
                }
            }),
        };
        let asked = ready()?;
        // And what it has from a time the account was there before: its public posts and
        // preferences first, and what it has in spaces.
        let posts = Posts {
            store,
            path: self.path,
            account,
            at: &new,
            server: leaving.server().map_err(String::from)?,
        };
        if !there {
            posts.forget()?;
        }
        let (stood, lost) = self.look_at_posts(&posts, there)?;
        let named = !(self.replace.is_empty() && self.leave.is_empty());
        let looked = if !self.without_spaces && (there || named) {
            // Whoever is asked about both is told of both at once.
            Some(leaving.look(there).map_err(|why| match &lost {
                Some(lost) => format!("{}. And {lost}", unended(&why)),
                None => why,
            })?)
        } else {
            None
        };
        if let Some(lost) = lost {
            return Err(lost.into());
        }

        // From here the account takes no writes, or one made while the repo
        // and blobs are on their way would be left behind. Should the move stop
        // while the directory still names this server, it is made active again.
        if self.was_active {
            store
                .deactivate(did, now_micros()?)
                .map_err(|e| e.to_string())?;
            self.stopped.set(true);
            println!(
                "{did} is deactivated here while it moves: writes are refused until it is done. \
                 Should this command be stopped before the end, and the PLC directory still name \
                 this server, run `solarpds activate {} {did}`",
                typed(self.path)
            );
        }
        // An app may have changed something of its spaces until just now. Of an
        // account that was only made there now, the new server can have none
        // but what somebody else has made there meanwhile.
        let looked = match looked {
            Some(looked) if leaving.is_still(&looked)? => looked,
            None if self.without_spaces || leaving.deleted()?.is_empty() => Looked::default(),
            _ => leaving.look(there)?,
        };
        // And that server may have taken another post until now.
        if there && !self.replace_posts && posts.stand().map_err(String::from)? != stood {
            let (_, lost) = self.look_at_posts(&posts, there)?;
            if let Some(lost) = lost {
                return Err(lost.into());
            }
        }
        let commit = || {
            let account = store.account(did).map_err(|e| e.to_string())?;
            Ok::<_, String>(account.map(|account| account.commit))
        };
        let sent = commit()?;
        let ours = rotation.public().to_did_key();
        // An account that was only made there now has none that anybody set.
        let preferences = if there {
            self.preferences
        } else {
            Preferences::Replace
        };
        let wanted = send_to_new(&posts, preferences, self.state, &leaving, &ours)?;
        self.named.get_or_init(|| place(&wanted, &new));
        // An app may have made the first of them just before the account was
        // deactivated.
        if asked || ready()? {
            let sent = leaving.send(&looked)?;
            println!(
                "what {did} has in {} spaces is at {to} too, with {} blobs",
                sent.spaces, sent.blobs
            );
            leaving.send_again(&sent)?;
        }
        let prev = log
            .last()
            .and_then(plc::cid)
            .ok_or("the DID's chain has no last operation")?;
        let op = plc::sign(&wanted.operation(Some(&prev)), rotation)
            .ok_or("the operation could not be signed")?;
        // Another run that failed may have made the account active here meanwhile. What
        // was written since would be left behind.
        if is_active(store, account)?
            || commit()? != sent
            || !(self.without_spaces || leaving.all_sent(&looked)?)
        {
            return Err(format!(
                "{did} was made active here, or written to, while it was sent to {to}: run this same \
                 command again"
            )
            .into());
        }
        let now = send_operation(
            self.directory,
            did,
            log,
            op,
            &wanted,
            &say,
            &std::thread::sleep,
        )?;
        Ok((now, new, looked.delete))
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
        let (stood, lost) = match self.replace_posts {
            true => (None, None),
            false => posts.look()?,
        };
        let asked = posts.ask_preferences(self.preferences)?;
        let mut lost: Vec<String> = lost.into_iter().chain(asked).collect();
        if lost.is_empty() {
            return Ok((stood, None));
        }
        lost.push(if self.was_active {
            "Nothing was changed".into()
        } else {
            format!(
                "{} is still deactivated here, from before this run, and whatever is to be written \
                 or changed here is to be done once it is active: if the PLC directory still names \
                 this server, `solarpds activate {} {}` makes it so",
                self.account.did,
                typed(self.path),
                self.account.did
            )
        });
        Ok((stood, Some(lost.join(". "))))
    }

    /// What the account has in spaces, to be sent to the new server.
    fn leaving<'b>(&'b self, new: &'b Remote) -> Leaving<'b> {
        Leaving {
            store: self.store,
            account: self.account,
            new,
            its: OnceCell::new(),
            replace: self.replace,
            leave: self.leave,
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
        password: &str,
        made: &Value,
    ) -> Result<bool, String> {
        let (did, to) = (self.account.did.as_str(), self.to);
        let signing_in = match new.sign_in(did, password) {
            Err(why) => why,
            Ok(session) => {
                let there = session.get("active");
                if there == Some(&Value::Bool(true)) {
                    return Err(format!(
                        "{did} is active at {to} too, though the PLC directory names this server \
                         for it. What was written there since it left is not here, and this move \
                         would put what is here in its place, so nothing was changed. Fetch what is \
                         only there with `solarpds bring-posts {} {did} --from {} --password -`, and \
                         have the account deactivated there: the last command of the move-in from \
                         there does that when it is run again, and so does an app. Then run this \
                         same command again",
                        typed(self.path),
                        typed(to)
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
        // A token for the new server, signed with the account's own key, that
        // shows the new account is the DID's.
        let now = now_micros()? / 1_000_000;
        let mut claims = format!("{{\"iat\":{now},\"exp\":{},", now + 180).into_bytes();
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
            .post_with("com.atproto.server.createAccount", made, &token)
            .map_err(|why| {
                format!(
                    "{}; and signing in there as {did} failed too: {}",
                    why.words, signing_in.words
                )
            })?;
        match text_of(&made, "accessJwt") {
            Some(access) => new.keep_session(did, password, access.to_owned()),
            None => _ = new.sign_in(did, password)?,
        }
        Ok(false)
    }

    /// Says how the account is left here after the move stopped, and makes it
    /// active here again if this run had deactivated it, but only if the
    /// directory cannot have taken the operation and names no other server by
    /// now: it is never to be active here while that names the new one.
    fn stop(&self, sent: Sent) {
        let (did, path) = (&self.account.did, typed(self.path));
        let to = self.named.get().map_or(self.to, String::as_str);
        match sent {
            // Nothing here was changed.
            Sent::No if self.was_active && !self.stopped.get() => {}
            Sent::No => self.stay(),
            Sent::Maybe => println!(
                "{did} stays deactivated here: whether the PLC directory took the operation is not \
                 known. Look at what it names for {did} once it answers: {to}, and the account is \
                 to be activated there, which running this same command again does; still this \
                 server after an hour, and `solarpds activate {path} {did}` makes it active here \
                 again"
            ),
            Sent::Yes => println!(
                "{did} stays deactivated here: the PLC directory took the operation that names {to}, \
                 where the account is to be activated, which running this same command again does"
            ),
            Sent::Changed => println!(
                "{did} stays deactivated here: the PLC directory took the operation that names {to}. \
                 Running this same command again goes by what it names by now"
            ),
        }
    }

    /// After a move that stopped before the directory took anything from this
    /// run. Another run may have gone past it meanwhile, and have moved the
    /// account: the directory is asked, or, if it gives no answer, the document
    /// that whoever finishes a move keeps here.
    fn stay(&self) {
        let (did, path) = (&self.account.did, typed(self.path));
        let unsure = match current(self.directory, did) {
            Ok((now, _)) if now.pds() == self.state.pds() => String::new(),
            Ok((now, _)) => {
                println!(
                    "{did} stays deactivated here: the PLC directory names {} for it by now. \
                     Running this same command again finishes the move",
                    now.pds().unwrap_or("no server")
                );
                return;
            }
            Err(_) if self.store.did_doc(self.account).ok() != Some(self.kept.clone()) => {
                println!(
                    "{did} stays deactivated here: another run has finished a move of it \
                     meanwhile. Running this same command again sees to what may be left of that"
                );
                return;
            }
            Err(why) => format!(
                ". The directory could not be asked what it names for {did} by now: {}",
                unended(&why)
            ),
        };
        if matches!(is_active(self.store, self.account), Ok(true)) {
            println!(
                "{did} is active here: another run made it so while this one was under way{unsure}"
            );
            return;
        }
        if !self.was_active {
            println!(
                "{did} is still deactivated here, from before this run, and takes no writes: run \
                 this same command again to go on with the move. If it is to stay, and the PLC \
                 directory still names this server after an hour, `solarpds activate {path} {did}` \
                 makes it active here again{unsure}"
            );
            return;
        }
        let active =
            now_micros().and_then(|now| self.store.activate(did, now).map_err(|e| e.to_string()));
        match active {
            Ok(()) => println!(
                "{did} is active here again: the PLC directory did not take the operation{unsure}"
            ),
            Err(e) => println!(
                "the PLC directory did not take the operation, but {did} could not be made active \
                 here again ({e}): run `solarpds activate {path} {did}`{unsure}"
            ),
        }
    }
}

/// What is left once the directory names the new server. If it is cut short,
/// running `move-out` again does it.
struct Finish<'a> {
    /// The store the account leaves.
    store: &'a Store,
    /// The path of that store.
    path: &'a str,
    /// The account, as it is here.
    account: &'a Account,
    /// The server it is at, with its session there.
    new: &'a Remote,
    /// Whether what it has in spaces stays here.
    without_spaces: bool,
    /// The spaces to let go of though the new server does not have them.
    let_go: &'a [String],
    /// The spaces in which what is here was to take the place of what is there.
    replace: &'a [String],
    /// The spaces that are to stay as they are, at both.
    leave: &'a [String],
}

impl Finish<'_> {
    /// Makes the account active at the new server, and lets go of its spaces
    /// here. `now` is what its DID is; `deleted` is as in [`Leaving::let_go`].
    fn finish(&self, now: &State, deleted: Option<&BTreeSet<String>>) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let place = place(now, self.new);
        let again = "run this same command again to finish the move";
        // The new server first: once the directory names it, the account is to
        // be active there whatever else happens. The document kept here is for
        // the record, and a store that will not take it (writes closed
        // meanwhile) is said, not a reason to stop.
        self.new
            .post_empty("com.atproto.server.activateAccount")
            .map_err(|e| {
                format!(
                    "{}. The PLC directory names {place} for {did}, and it may be that it is not \
                     active yet there: {again}",
                    unended(&e.words)
                )
            })?;
        if let Err(e) = keep_identity(self.store, did, now) {
            println!("the new DID document was not kept here: {e}");
        }
        // A run that this one went past may have made it active here meanwhile.
        if is_active(self.store, self.account)? {
            self.store.deactivate(did, now_micros()?).map_err(|e| {
                format!(
                    "{did} has moved to {place} and is active there, and here too, since it could \
                     not be deactivated: {e}. Run `solarpds deactivate {} {did}` first, and then \
                     {again}",
                    typed(self.path)
                )
            })?;
        }
        println!(
            "{did} has moved to {place}: the PLC directory names it, it is active there and \
             deactivated here"
        );
        let leaving = Leaving {
            store: self.store,
            account: self.account,
            new: self.new,
            its: OnceCell::from(now.clone()),
            replace: self.replace,
            leave: self.leave,
        };
        leaving.say_what_was_begun()?;
        if self.without_spaces {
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
        let kept = leaving.let_go(deleted, self.let_go).map_err(|e| {
            format!(
                "{did} has moved, but its spaces have not been let go of here: {}. What others on \
                 this server had written in them by then is not told to {to} until that is done: \
                 {again}",
                unended(&e)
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

/// What `move-out` sends before the directory is told: the repo, the blobs
/// the new server is missing and the preferences. Returns the state the
/// DID is to have, with the new server's credentials and the owner's other
/// rotation keys ahead of them.
fn send_to_new(
    posts: &Posts<'_>,
    preferences: Preferences,
    state: &State,
    leaving: &Leaving<'_>,
    ours: &str,
) -> Result<State, String> {
    let (store, account, new) = (posts.store, posts.account, leaving.new);
    let (did, to) = (account.did.as_str(), new.base.as_str());
    // The repo, written to a file beside the store and sent from it. What is sent is
    // kept first: the answer may not come.
    let sent = posts.sending()?;
    let mut car = store.scratch().map_err(|e| e.to_string())?;
    store
        .export_repo(did, &mut car)
        .map_err(|e| e.to_string())?;
    let length = car.metadata().map_err(|e| e.to_string())?.len();
    car.rewind().map_err(|e| e.to_string())?;
    new.send_file(
        "com.atproto.repo.importRepo",
        "application/vnd.ipld.car",
        &mut car,
        length,
    )?;
    drop(car);
    // It is there now, whatever comes of the next question. It may go by a revision of its
    // own from here on.
    posts.arrived()?;
    if let Ok(Some(now)) = posts.stand()
        && now.commit == sent
    {
        posts.since(now)?;
    }
    // The blobs the new server says it is missing.
    let mut cursor: Option<String> = None;
    let mut listing = Listing::new(new, "com.atproto.repo.listMissingBlobs", store, account)?;
    let mut blobs = 0;
    loop {
        let mut query = vec![("limit", "500")];
        if let Some(cursor) = &cursor {
            query.push(("cursor", cursor));
        }
        let page = new.get("com.atproto.repo.listMissingBlobs", &query)?;
        let missing: Vec<String> = match page.get("blobs") {
            Some(Value::Array(items)) => items
                .iter()
                .filter_map(|b| text_of(b, "cid").map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        listing.page(&missing)?;
        for cid in &missing {
            let parsed =
                Cid::parse(cid).map_err(|_| format!("{to} listed {cid:?}, which is not a CID"))?;
            let Some(info) = store.blob(account, &parsed).map_err(|e| e.to_string())? else {
                println!("blob {cid} is not here either; it stays missing");
                continue;
            };
            let mut file =
                File::open(&info.path).map_err(|e| format!("{}: {e}", info.path.display()))?;
            new.send_file(
                "com.atproto.repo.uploadBlob",
                &info.mime,
                &mut file,
                info.size,
            )?;
            blobs += 1;
        }
        cursor = listing.cursor(&page)?;
        if missing.is_empty() || cursor.is_none() {
            break;
        }
    }
    println!("{blobs} blobs sent to {to}");
    posts.send_preferences(preferences)?;

    // The state that names the new server, to be signed with this store's
    // rotation key. The owner's own keys stay, ahead of the new server's.
    let mut wanted = leaving.its()?.clone();
    let mut rotation_keys: Vec<String> = state
        .rotation_keys
        .iter()
        .filter(|k| **k != ours && !wanted.rotation_keys.contains(k))
        .cloned()
        .collect();
    rotation_keys.extend(wanted.rotation_keys.iter().cloned());
    wanted.rotation_keys = rotation_keys;
    handle_free(store, wanted.handle(), did)?;
    Ok(wanted)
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
