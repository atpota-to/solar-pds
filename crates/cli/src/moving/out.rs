//! The `move-out` command: an account goes from here to another PDS, in one run.

use super::leaving::{Leaving, LetGo, count};
use super::remote::{Remote, json, object, text_of};
use super::{
    Sent, Stop, a_few, current, handle_free, keep_identity, names, password_from_stdin,
    send_operation, space_given, unended, writes_open,
};
use crate::{USAGE, now_micros, open};
use solarpds_drisl::{Cid, Value, json_string};
use solarpds_repo::plc::{self, State};
use solarpds_server::plc_directory;
use solarpds_store::{Account, Store};
use solarpds_syntax::SpaceRef;
use std::collections::BTreeSet;
use std::fs::File;
use std::io::Seek;

/// The `move-out` command.
pub fn move_out(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut to, mut password, mut handle, mut email, mut invite) = (None, None, None, None, None);
    let mut directory = plc_directory::DEFAULT;
    let mut without_spaces = false;
    let mut let_go = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--without-spaces" => without_spaces = true,
            "--let-go" => let_go.push(space_given("--let-go", value("--let-go")?)?),
            "--to" => to = Some(value("--to")?),
            "--password" => password = Some(value("--password")?),
            "--handle" => handle = Some(value("--handle")?),
            "--email" => email = Some(value("--email")?),
            "--invite" => invite = Some(value("--invite")?),
            "--plc" => directory = value("--plc")?,
            _ => plain.push(arg.as_str()),
        }
    }
    let ([store_path, did], Some(to), Some(password)) = (plain.as_slice(), to, password) else {
        return Err(USAGE.into());
    };
    for space in &let_go {
        if SpaceRef::new(space).is_ok_and(|space| space.authority().as_str() != *did) {
            return Err(format!(
                "--let-go {space}: that is not a space of {did}'s own, and only those are let go of"
            ));
        }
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
    writes_open(&store)?;
    let (state, log) = current(directory, did)?;
    let rotation = store.plc_rotation_key().map_err(|e| e.to_string())?;
    let ours = rotation.public().to_did_key();
    let deactivated = store
        .account_status(&account)
        .map_err(|e| e.to_string())?
        .is_some();
    if deactivated && !state.rotation_keys.contains(&ours) && names(&state, to) {
        println!("the PLC directory names {to} for {did} already: finishing the move");
        let mut new = Remote::new(to);
        new.sign_in(did, password)?;
        let left = Finish {
            store: &store,
            path: store_path,
            account: &account,
            new: &new,
            without_spaces,
            let_go: &let_go,
        };
        return left.finish(&state, None);
    }
    if !state.rotation_keys.contains(&ours) {
        return Err(format!(
            "{did}'s rotation keys do not include this store's, {ours}: it cannot sign the move"
        ));
    }
    let handle = handle
        .map(str::to_owned)
        .or_else(|| state.handle().map(str::to_owned))
        .ok_or_else(|| format!("{did} has no handle: give one with --handle"))?;

    let mut new = Remote::new(to);
    let described = new.get("com.atproto.server.describeServer", &[])?;
    let server_did = text_of(&described, "did")
        .ok_or("the new server names no DID of its own")?
        .to_owned();
    // A token for the new server, signed with the account's own key, that
    // shows the new account is the DID's.
    let now = now_micros()? / 1_000_000;
    let mut claims = format!("{{\"iat\":{now},\"exp\":{},", now + 180).into_bytes();
    claims.extend_from_slice(b"\"iss\":");
    json_string(did, &mut claims);
    claims.extend_from_slice(b",\"aud\":");
    json_string(&server_did, &mut claims);
    claims.extend_from_slice(b",\"lxm\":\"com.atproto.server.createAccount\"}");
    let token = store
        .sign_service_token(&account, &claims)
        .map_err(|e| e.to_string())?
        .ok_or("the store holds no signing key for the account")?;
    let mut fields = vec![
        ("did", Value::Text(did.to_string())),
        ("handle", Value::Text(handle.clone())),
        ("password", Value::Text(password.to_owned())),
    ];
    if let Some(email) = email {
        fields.push(("email", Value::Text(email.to_owned())));
    }
    if let Some(invite) = invite {
        fields.push(("inviteCode", Value::Text(invite.to_owned())));
    }
    let body = json(&object(fields))?;
    // Moving back to where it was, the account is there already,
    // deactivated, and signing in finds it; otherwise it is made.
    if let Err(signing_in) = new.sign_in(did, password) {
        match new.call(
            "POST",
            "com.atproto.server.createAccount",
            &[],
            Some(("application/json", &body)),
            Some(&token),
        ) {
            Ok(made) => new.access = text_of(&made, "accessJwt").map(str::to_owned),
            Err(why) => {
                return Err(format!(
                    "{}; and signing in there as {did} failed too: {signing_in}",
                    why.words
                ));
            }
        }
        if new.access.is_none() {
            new.sign_in(did, password)?;
        }
    } else {
        println!("{did} has an account at {to} already, deactivated: it is brought up to date");
    }

    // Asked before anything here is touched, of a server that may be from before
    // spaces.
    let leaving = Leaving {
        store: &store,
        account: &account,
        new: &new,
    };
    let ready = || match count(&store, &account)? {
        0 => Ok(false),
        _ if without_spaces => Ok(false),
        spaces => leaving.ready(spaces).map(|()| true),
    };
    let asked = ready()?;

    // From here the account takes no writes, or one made while the repo
    // and blobs are on their way would be left behind. Should the move stop
    // while the directory still names this server, it is made active again.
    let was_active = store
        .account_status(&account)
        .map_err(|e| e.to_string())?
        .is_none();
    if was_active {
        store
            .deactivate(did, now_micros()?)
            .map_err(|e| e.to_string())?;
        println!(
            "{did} is deactivated here while it moves: writes are refused until it is done. \
             Should this command be stopped before the end, and the PLC directory still name \
             this server, run `solarpds activate {store_path} {did}`"
        );
    }
    let moved = (|| -> Result<(State, BTreeSet<String>), Stop> {
        let wanted = send_to_new(&store, &account, &state, &new, &ours)?;
        // An app may have made the first of them just before the account was
        // deactivated.
        if asked || ready()? {
            let sent = leaving.send()?;
            println!(
                "what {did} has in {} spaces is at {to} too, with {} blobs",
                sent.spaces, sent.blobs
            );
            leaving.send_again(&sent)?;
        }
        let deleted = if without_spaces {
            BTreeSet::new()
        } else {
            leaving.deleted_here()?
        };
        let prev = log
            .last()
            .and_then(plc::cid)
            .ok_or("the DID's chain has no last operation")?;
        let op = plc::sign(&wanted.operation(Some(&prev)), &rotation)
            .ok_or("the operation could not be signed")?;
        let now_state = send_operation(directory, did, &log, op, &wanted)?;
        Ok((now_state, deleted))
    })();
    let (now_state, deleted) = match moved {
        Ok(moved) => moved,
        Err(stop) => {
            stopped(&store, store_path, did, to, was_active, stop.sent);
            return Err(stop.why);
        }
    };
    let left = Finish {
        store: &store,
        path: store_path,
        account: &account,
        new: &new,
        without_spaces,
        let_go: &let_go,
    };
    left.finish(&now_state, Some(&deleted))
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
}

impl Finish<'_> {
    /// Makes the account active at the new server, and lets go of its spaces
    /// here. `now` is what its DID is; `deleted` is as in [`Leaving::let_go`].
    fn finish(&self, now: &State, deleted: Option<&BTreeSet<String>>) -> Result<(), String> {
        let (did, to) = (self.account.did.as_str(), self.new.base.as_str());
        let again = "run this same command again to finish the move";
        // The new server first: once the directory names it, the account is to
        // be active there whatever else happens. The document kept here is for
        // the record, and a store that will not take it (writes closed
        // meanwhile) is said, not a reason to stop.
        self.new
            .post_empty("com.atproto.server.activateAccount")
            .map_err(|e| {
                format!(
                    "{}. The PLC directory names {to} for {did}, where it is not active yet: \
                     {again}",
                    unended(&e.words)
                )
            })?;
        if let Err(e) = keep_identity(self.store, did, now) {
            println!("the new DID document was not kept here: {e}");
        }
        println!(
            "{did} has moved to {to}: the PLC directory names it, it is active there and \
             deactivated here"
        );
        if self.without_spaces {
            if count(self.store, self.account)? != 0 {
                println!(
                    "what {did} has in spaces is still here, as --without-spaces asks, and this \
                     run did not send it to {to}. Nobody is served it while {did} is not active \
                     here, and no command removes it: it goes only with {path}, {path}.blobs and \
                     every copy made of them",
                    path = self.path
                );
            }
            return Ok(());
        }
        let leaving = Leaving {
            store: self.store,
            account: self.account,
            new: self.new,
        };
        let LetGo { kept, named } = leaving.let_go(deleted, self.let_go).map_err(|e| {
            format!(
                "{did} has moved, but its spaces have not been let go of here: {}. What others on \
                 this server write in them does not reach {to} until they are: {again}",
                unended(&e)
            )
        })?;
        if kept != 0 {
            return Err(format!(
                "{did} has moved, but these of its spaces have not been let go of here: {}. {to} \
                 does not have all that is here of them, and what others on this server write in \
                 them does not reach it until they are. Any others have been let go of. If {did} \
                 deleted one there, run this same command again with `--let-go <space>`; if not, \
                 run it again as it is once {to} has them",
                a_few(&named, kept)
            ));
        }
        leaving.say_what_stays(self.path)
    }
}

/// After a `move-out` that stopped: the account is made active here again
/// only if the PLC directory cannot have taken the operation, and is left
/// deactivated, with what to do said, if it may have, so that it is never
/// active here while the directory names the new server.
fn stopped(store: &Store, store_path: &str, did: &str, to: &str, was_active: bool, sent: Sent) {
    match sent {
        Sent::No if was_active => {
            match now_micros().and_then(|now| store.activate(did, now).map_err(|e| e.to_string())) {
                Ok(()) => println!(
                    "{did} is active here again: the PLC directory did not take the operation"
                ),
                Err(e) => println!(
                    "the PLC directory did not take the operation, but {did} could not be made \
                 active here again ({e}): run `solarpds activate {store_path} {did}`"
                ),
            }
        }
        Sent::No => {}
        Sent::Maybe => println!(
            "{did} stays deactivated here: whether the PLC directory took the operation is not \
             known. Look at what it names for {did} once it answers: {to}, and the account is \
             to be activated there, which running this same command again does; this server, \
             and `solarpds activate {store_path} {did}` makes it active here again"
        ),
        Sent::Yes => println!(
            "{did} stays deactivated here: the PLC directory took the operation and names {to}, \
             where the account is to be activated, which running this same command again does"
        ),
    }
}

/// What `move-out` sends before the directory is told: the repo, the blobs
/// the new server is missing and the preferences. Returns the state the
/// DID is to have, with the new server's credentials and the owner's other
/// rotation keys ahead of them.
fn send_to_new(
    store: &Store,
    account: &Account,
    state: &State,
    new: &Remote,
    ours: &str,
) -> Result<State, String> {
    let (did, to) = (account.did.as_str(), new.base.as_str());
    // The repo, written to a file beside the store and sent from it.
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
    if let Some(bytes) = store.preferences(account).map_err(|e| e.to_string())? {
        let list = Value::decode(&bytes).map_err(|e| e.to_string())?;
        if let Err(e) = new.post(
            "app.bsky.actor.putPreferences",
            &object(vec![("preferences", list)]),
        ) {
            println!("the preferences were not sent: {}", e.words);
        }
    }

    // The state that names the new server, to be signed with this store's
    // rotation key. The owner's own keys stay, ahead of the new server's.
    let recommended = new.get("com.atproto.identity.getRecommendedDidCredentials", &[])?;
    let mut wanted = plc::state_of(&recommended)
        .map_err(|e| format!("the new server's recommended credentials: {e}"))?;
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
