//! One who keeps copies of spaces for a few people, and does so as the
//! proposal for permissioned data has it: they are told of changes and see by
//! the revision before each whether they missed one, ask for a new credential
//! before the old one ends, ask who has written since they last heard, and
//! take from each writer's server what has changed, or the whole repo where
//! what has changed does not lead to what the server says there is.

use super::net::Notice;
use super::{NoAnswer, World, host, now};
use crate::home::{Mirror, commit_header};
use crate::space_support::oauth::{Reply, form};
use crate::space_support::syncer::{Mac, Syncer};
use serde_json::{Value, json};
use solarpds_drisl::Cid;
use solarpds_repo::token::from_base64url;
use solarpds_syntax::{SpaceRef, Tid};
use std::collections::{BTreeMap, BTreeSet};

/// For how long a host goes on saying who was taken out, in seconds. One who
/// has heard nothing for longer lists everybody.
const REMOVED_LASTS: u64 = 72 * 60 * 60;

/// How a credential is not had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    /// It is had.
    Open,
    /// Nobody this reader asks for may read the space, or it is not there.
    Shut,
    /// The space has been deleted.
    Gone,
    /// It is not known just now.
    Unsure(String),
}

/// What one reader has of one space.
#[derive(Debug, Default)]
pub struct Copy {
    /// The secret they are told of changes with.
    pub token: String,
    /// The credential, and when it ends.
    pub credential: Option<(String, u64)>,
    /// The space's revision that they have heard everything up to.
    pub rev: Option<String>,
    /// Whether they know that they missed something.
    pub gap: bool,
    /// Whose repos are to be looked at.
    pub dirty: BTreeSet<String>,
    /// The copies, by whose repo it is, with the revision each is at.
    pub repos: BTreeMap<String, (String, Mirror)>,
    /// Why the last look at a repo came to nothing.
    pub trouble: BTreeMap<String, String>,
    /// How the last asking for a credential went.
    pub gate: Option<Gate>,
    /// For whom the last credential was had.
    by: Option<usize>,
    /// The server that listed the writers last, and how often its people had
    /// moved then.
    host: Option<(usize, usize)>,
}

/// One thing a reader was given by a server.
#[derive(Debug, Clone)]
pub struct Got {
    pub at: u64,
    pub reader: usize,
    pub space: String,
    /// Whose repo, or nothing for what the space's host has.
    pub of: Option<String>,
    /// What revision it was at.
    pub rev: String,
}

/// One who keeps copies.
pub struct Reader {
    pub n: usize,
    /// For whom, by their numbers.
    pub people: Vec<usize>,
    pub keys: Syncer,
    pub copies: BTreeMap<String, Copy>,
    /// Everything they were given since this was last emptied.
    pub got: Vec<Got>,
    /// What a server did that it should not have.
    pub wrong: Vec<String>,
}

/// The claims of a token, unchecked.
fn claims(token: &str) -> Value {
    crate::space_support::oauth::claims(token)
}

/// The time in a revision, in seconds.
pub fn secs(rev: &str) -> u64 {
    Tid::parse(rev).unwrap().timestamp_micros() / 1_000_000
}

/// The authority of a space.
pub fn authority(space: &str) -> String {
    SpaceRef::new(space)
        .unwrap()
        .authority()
        .as_str()
        .to_owned()
}

/// What an answer calls the error, with its status.
fn error(reply: &Reply) -> String {
    let (status, name) = reply.error();
    format!("{status} {name}")
}

/// One field of the header a MAC is over.
fn field<'t>(over: &'t str, name: &str) -> &'t str {
    let start = over.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
    over[start..].split('"').next().unwrap()
}

impl Reader {
    /// One who has nothing yet.
    pub fn new(n: usize, people: Vec<usize>) -> Reader {
        Reader {
            n,
            people,
            keys: Syncer::new(n as u8 + 1),
            copies: BTreeMap::new(),
            got: Vec::new(),
            wrong: Vec::new(),
        }
    }

    /// Notes what they were given.
    fn note(&mut self, space: &str, of: Option<&str>, rev: &str) {
        self.got.push(Got {
            at: now(),
            reader: self.n,
            space: space.into(),
            of: of.map(str::to_owned),
            rev: rev.into(),
        });
    }

    /// Asks the space's host for a credential, for one after another of those
    /// they keep copies for and then for nobody.
    pub fn authorize(&mut self, world: &mut World, space: &str) -> Gate {
        let copy = self.copies.entry(space.into()).or_default();
        if copy.token.is_empty() {
            copy.token = format!(
                "secret-{}-{}",
                self.n,
                world.net.state().readers[self.n].tokens.len()
            );
        }
        world.net.state().readers[self.n]
            .tokens
            .insert(copy.token.clone(), space.into());
        let mut order: Vec<Option<usize>> = self.people.iter().copied().map(Some).collect();
        order.push(None);
        order.sort_by_key(|who| who.is_none() || *who != copy.by);
        let mut unsure = None;
        for who in order {
            match self.authorize_for(world, space, who) {
                Gate::Open => {
                    let copy = self.copies.get_mut(space).unwrap();
                    copy.by = who;
                    copy.gate = Some(Gate::Open);
                    return Gate::Open;
                }
                Gate::Shut => {}
                Gate::Gone => {
                    self.copies.get_mut(space).unwrap().gate = Some(Gate::Gone);
                    return Gate::Gone;
                }
                Gate::Unsure(why) => unsure = Some(why),
            }
        }
        let gate = unsure.map_or(Gate::Shut, Gate::Unsure);
        self.copies.get_mut(space).unwrap().gate = Some(gate.clone());
        gate
    }

    /// Asks for a credential for this one of them, or for nobody, whoever it was
    /// for before. Whoever is told is the same.
    pub fn ask_as(&mut self, world: &mut World, space: &str, who: Option<usize>) -> Gate {
        if self
            .copies
            .get(space)
            .is_none_or(|copy| copy.token.is_empty())
        {
            return self.authorize(world, space);
        }
        let gate = self.authorize_for(world, space, who);
        if gate == Gate::Open {
            let copy = self.copies.get_mut(space).unwrap();
            copy.by = who;
            copy.gate = Some(Gate::Open);
        }
        gate
    }

    /// The same for one of them.
    fn authorize_for(&mut self, world: &mut World, space: &str, who: Option<usize>) -> Gate {
        let mut input = json!({
            "space": space,
            "credentialKey": self.keys.credential_key(),
            "notify": {
                "endpoint": format!("https://reader{}.test/xrpc/com.atproto.space.notifySpaceUpdate", self.n),
                "token": self.copies[space].token,
            },
        });
        if let Some(who) = who {
            if !world.is_in(who) || !world.people[who].active {
                return Gate::Shut;
            }
            let token = match world.get(who, "space.getDelegationToken", &[("space", space)]) {
                Ok(reply) if reply.status == 200 => reply.json()["token"].clone(),
                Ok(reply) => return Gate::Unsure(format!("no delegation: {}", error(&reply))),
                Err(NoAnswer(why)) => return Gate::Unsure(why),
            };
            input["delegationToken"] = token;
        }
        let at = world.home(&authority(space));
        let reply = world.net.ask_server(
            at,
            40 + self.n,
            "POST",
            "/xrpc/com.atproto.space.authorizeSpaceSync",
            "Content-Type: application/json\r\n",
            input.to_string().as_bytes(),
        );
        let reply = match reply {
            Ok(reply) => reply,
            Err(NoAnswer(why)) => return Gate::Unsure(why),
        };
        match (reply.status, reply.error().1.as_str()) {
            (200, _) => {}
            (_, "SpaceDeleted") => return Gate::Gone,
            (_, "SpaceNotFound") => return Gate::Shut,
            _ => return Gate::Unsure(format!("{}: {}", error(&reply), reply.text())),
        }
        let said = reply.json();
        let credential = said["credential"].as_str().unwrap().to_owned();
        let rev = said["spaceRev"].as_str().map(str::to_owned);
        self.note(space, None, rev.as_deref().unwrap_or("-"));
        let ends = claims(&credential)["exp"].as_u64().unwrap();
        let copy = self.copies.get_mut(space).unwrap();
        copy.credential = Some((credential, ends));
        if rev > copy.rev {
            copy.gap = true;
        }
        Gate::Open
    }

    /// Asks with the credential for a space.
    fn ask(
        &mut self,
        world: &World,
        space: &str,
        at: usize,
        audience: &str,
        target: &str,
        mac: bool,
    ) -> Result<Reply, NoAnswer> {
        self.keys.credential = self.copies[space].credential.clone().unwrap().0;
        let mut headers = self.keys.headers(audience);
        if mac {
            headers += &self.keys.accept(Mac::Commit);
        }
        let path = format!("/xrpc/com.atproto.space.{target}");
        world
            .net
            .ask_server(at, 40 + self.n, "GET", &path, &headers, b"")
    }

    /// What was said to them of a space since they last looked.
    fn hear(&mut self, world: &mut World, notice: &Notice) {
        let space = notice.space.clone();
        let Some(copy) = self.copies.get_mut(&space) else {
            return;
        };
        let update = &notice.update;
        let text = |name: &str| update[name].as_str().map(str::to_owned);
        match update["$type"].as_str().unwrap() {
            "com.atproto.space.notifySpaceUpdate#registrationExpired" => {
                copy.credential = None;
                if text("spaceRev") > copy.rev {
                    copy.gap = true;
                }
            }
            // They make sure of it, as the word may be an old one.
            "com.atproto.space.notifySpaceUpdate#spaceDeleted" => {
                copy.credential = None;
                match self.authorize(world, &space) {
                    Gate::Gone | Gate::Shut => self.drop_all(world, &space),
                    Gate::Open => {
                        world.say(format!("  reader{} was told late of an end", self.n));
                        let copy = self.copies.get_mut(&space).unwrap();
                        copy.rev = None;
                        copy.repos.clear();
                        copy.dirty.clear();
                        copy.gap = true;
                    }
                    Gate::Unsure(_) => {}
                }
            }
            kind => {
                let (rev, prev) = (text("spaceRev"), text("prevSpaceRev"));
                if rev <= copy.rev {
                    return;
                }
                if copy.gap || prev != copy.rev {
                    copy.gap = true;
                    return;
                }
                copy.rev = rev;
                let of = text("repo").unwrap();
                if kind == "com.atproto.space.defs#repoWrite" {
                    copy.dirty.insert(of);
                } else {
                    copy.dirty.remove(&of);
                    copy.repos.remove(&of);
                }
            }
        }
    }

    /// Has nothing of a space any more.
    fn drop_all(&mut self, world: &World, space: &str) {
        let copy = self.copies.get_mut(space).unwrap();
        if !copy.repos.is_empty() {
            world.say(format!("  reader{} drops {space}", self.n));
        }
        let token = std::mem::take(&mut copy.token);
        let gate = copy.gate.clone();
        *copy = Copy {
            token,
            gate,
            ..Copy::default()
        };
    }

    /// Looks at what they were told, and does what there is to do. `ask` is
    /// whether they ask for a credential where they have none.
    pub fn sync(&mut self, world: &mut World, spaces: &[String], ask: bool) {
        let notices = std::mem::take(&mut world.net.state().readers[self.n].notices);
        for notice in &notices {
            self.hear(world, notice);
        }
        for space in spaces {
            self.sync_one(world, space, ask);
        }
    }

    /// The same for one space.
    fn sync_one(&mut self, world: &mut World, space: &str, ask: bool) {
        let copy = self.copies.entry(space.into()).or_default();
        let ends = copy.credential.as_ref().map_or(0, |(_, ends)| *ends);
        if ends <= now() + 60 {
            if ask {
                copy.credential = None;
                match self.authorize(world, space) {
                    Gate::Gone => self.drop_all(world, space),
                    Gate::Open | Gate::Shut | Gate::Unsure(_) => {}
                }
            } else if ends <= now() {
                copy.credential = None;
            }
        }
        let copy = self.copies.get_mut(space).unwrap();
        let at = world.homes(&authority(space));
        copy.gap |= copy.host.is_some_and(|before| before != at);
        if copy.credential.is_some() && copy.gap {
            self.list(world, space);
        }
        let dirty: Vec<String> = self.copies[space].dirty.iter().cloned().collect();
        for of in dirty {
            if self.copies[space].credential.is_none() {
                return;
            }
            match self.take(world, space, &of) {
                Ok(()) => {
                    let copy = self.copies.get_mut(space).unwrap();
                    copy.dirty.remove(&of);
                    copy.trouble.remove(&of);
                }
                Err(why) => {
                    let copy = self.copies.get_mut(space).unwrap();
                    if why.starts_with("401 ") {
                        copy.credential = None;
                    }
                    copy.trouble.insert(of, why);
                }
            }
        }
    }

    /// Asks who has written since they last heard.
    fn list(&mut self, world: &World, space: &str) {
        let of = authority(space);
        let at = world.home(&of);
        // At another host than before everybody begins again: who was taken
        // out where it was is not in what a move takes along.
        let copy = self.copies.get_mut(space).unwrap();
        if copy
            .host
            .replace(world.homes(&of))
            .is_some_and(|before| before != world.homes(&of))
        {
            copy.rev = None;
        }
        let since = self.copies[space].rev.clone();
        let since = since.filter(|rev| secs(rev) + REMOVED_LASTS > now());
        let whole = since.is_none();
        let mut cursor = since;
        let mut there = BTreeSet::new();
        loop {
            let mut parameters = vec![("space", space), ("limit", "2")];
            if let Some(cursor) = &cursor {
                parameters.push(("cursor", cursor));
            }
            let target = format!("listWriters?{}", form(&parameters));
            let reply = match self.ask(world, space, at, &of, &target, false) {
                Ok(reply) => reply,
                Err(NoAnswer(why)) => {
                    let copy = self.copies.get_mut(space).unwrap();
                    copy.trouble.insert("the list".into(), why);
                    return;
                }
            };
            if reply.status != 200 {
                let copy = self.copies.get_mut(space).unwrap();
                copy.trouble.insert("the list".into(), error(&reply));
                if reply.status == 401 {
                    copy.credential = None;
                }
                return;
            }
            let page = reply.json();
            for one in page["repos"].as_array().unwrap() {
                let did = one["repo"].as_str().unwrap().to_owned();
                let rev = one["spaceRev"].as_str().unwrap();
                self.note(space, None, rev);
                let copy = self.copies.get_mut(space).unwrap();
                if one["$type"] == "com.atproto.space.defs#repoRemoved" {
                    copy.repos.remove(&did);
                    copy.dirty.remove(&did);
                    there.remove(&did);
                } else {
                    copy.dirty.insert(did.clone());
                    there.insert(did);
                }
                if copy.rev.as_deref() < Some(rev) {
                    copy.rev = Some(rev.into());
                }
            }
            match page["cursor"].as_str() {
                Some(next) => cursor = Some(next.into()),
                None => break,
            }
        }
        let copy = self.copies.get_mut(space).unwrap();
        copy.trouble.remove("the list");
        copy.gap = false;
        if whole {
            copy.repos.retain(|did, _| there.contains(did));
            copy.dirty.retain(|did| there.contains(did));
        }
    }

    /// Takes what is new in one repo from its server.
    fn take(&mut self, world: &World, space: &str, of: &str) -> Result<(), String> {
        let at = world.home(of);
        let before = self.copies[space].repos.get(of).cloned();
        if let Some((rev, copy)) = &before
            && let Some(done) = self.take_changes(world, space, of, at, rev, copy)?
        {
            self.keep(space, of, done, before.as_ref());
            return Ok(());
        }
        let target = format!("getRepo?{}", form(&[("space", space), ("repo", of)]));
        let reply = self
            .ask(world, space, at, of, &target, true)
            .map_err(|NoAnswer(why)| why)?;
        if reply.status != 200 {
            return Err(error(&reply));
        }
        let over = self.over(world, &reply, of)?;
        let rev = field(&over, "rev").to_owned();
        self.note(space, Some(of), &rev);
        let (copy, _) = Mirror::of_archive(&reply.body);
        let data = copy.data();
        if !over.contains(&format!("data=:{}=:", data["$bytes"].as_str().unwrap())) {
            self.wrong
                .push(format!("an archive of {of} is not what it says"));
        }
        self.keep(space, of, (rev, copy), before.as_ref());
        Ok(())
    }

    /// Puts a copy in the place of the one before.
    fn keep(
        &mut self,
        space: &str,
        of: &str,
        new: (String, Mirror),
        before: Option<&(String, Mirror)>,
    ) {
        if let Some((rev, copy)) = before
            && (new.0 < *rev || new.0 == *rev && new.1 != *copy)
        {
            self.wrong.push(format!(
                "the repo of {of} in {space} went from {rev} to {}, with {:?} and then {:?}",
                new.0, copy.records, new.1.records
            ));
        }
        let copy = self.copies.get_mut(space).unwrap();
        copy.repos.insert(of.into(), new);
    }

    /// What a MAC is over, if it is the author's server's.
    fn over(&mut self, world: &World, reply: &Reply, of: &str) -> Result<String, String> {
        let person = world.people.iter().find(|one| one.did == of).unwrap();
        let over = self.keys.check(reply, &person.person, Mac::Commit);
        if let Err(why) = &over {
            self.wrong
                .push(format!("{} answers for {of}: {why}", host(person.home)));
        }
        over
    }

    /// Takes what has changed since the copy was made. Gives nothing if that
    /// does not lead to what the server says there is.
    fn take_changes(
        &mut self,
        world: &World,
        space: &str,
        of: &str,
        at: usize,
        since: &str,
        before: &Mirror,
    ) -> Result<Option<(String, Mirror)>, String> {
        let mut copy = before.clone();
        let mut cursor: Option<String> = None;
        loop {
            let mut parameters = vec![
                ("space", space),
                ("repo", of),
                ("since", since),
                ("limit", "3"),
            ];
            if let Some(cursor) = &cursor {
                parameters.push(("cursor", cursor));
            }
            let target = format!("listRepoOps?{}", form(&parameters));
            let reply = self
                .ask(world, space, at, of, &target, true)
                .map_err(|NoAnswer(why)| why)?;
            if reply.status != 200 {
                return Err(error(&reply));
            }
            let over = self.over(world, &reply, of)?;
            let page = reply.json();
            if over != commit_header(&page["commit"]) {
                self.wrong.push(format!(
                    "the MAC is over {over}, and not {}",
                    page["commit"]
                ));
            }
            let rev = page["commit"]["rev"].as_str().unwrap().to_owned();
            self.note(space, Some(of), &rev);
            for op in page["ops"].as_array().unwrap() {
                let text = |name: &str| op[name].as_str().map(str::to_owned);
                let path = format!("{}/{}", text("collection").unwrap(), text("rkey").unwrap());
                if !op["value"].is_null() {
                    let value = solarpds_drisl::from_json(op["value"].to_string().as_bytes());
                    let mut bytes = Vec::new();
                    assert!(value.unwrap().encode(&mut bytes));
                    if Some(Cid::of_drisl(&bytes).to_string()) != text("cid") {
                        self.wrong
                            .push(format!("a record is not what it says: {op}"));
                    }
                }
                let was = match text("cid") {
                    Some(cid) => copy.records.insert(path, cid),
                    None => copy.records.remove(&path),
                };
                if was != text("prev") {
                    return Ok(None);
                }
            }
            match page["cursor"].as_str() {
                Some(next) => cursor = Some(next.into()),
                None => {
                    if copy.data() != page["commit"]["data"] {
                        return Ok(None);
                    }
                    return Ok(Some((rev, copy)));
                }
            }
        }
    }
}

/// The bytes of a value in JSON that has some.
pub fn bytes(value: &Value) -> Vec<u8> {
    let text = value["$bytes"].as_str().unwrap();
    from_base64url(&text.replace('+', "-").replace('/', "_")).unwrap()
}
