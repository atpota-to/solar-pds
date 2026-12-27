//! What a DID has to say for its account to be at a server: what it says now with that
//! server's part put in. For a `did:plc` that is the state that the next operation sets,
//! and for a `did:web` a document that its owner publishes.

use super::{address, same_address, web_address};
use solarpds_drisl::{Value, to_json};
use solarpds_repo::PublicKey;
use solarpds_repo::plc::{self, PDS_KIND, PDS_SERVICE, Service, State};

/// The name of the key for an account's spaces among a DID's keys.
pub const SPACES_METHOD: &str = "atproto_kem";

/// A server's part of an account's identity.
#[derive(Debug, Clone, Copy)]
pub struct Part<'a> {
    /// The server's address, with its `https://`.
    pub address: &'a str,
    /// The key that signs the account's repo there.
    pub signing: &'a PublicKey,
    /// The key for its spaces there. With none, the DID is to have none.
    pub spaces: Option<&'a PublicKey>,
    /// The rotation keys that the DID is to have, as `did:key`s, the most powerful first:
    /// the owner's own, and then the server's.
    pub rotation: &'a [String],
    /// The handle that the account is to have there, if it is to be another.
    pub handle: Option<&'a str>,
}

/// Puts a handle first among the other names of a DID, in the place of the one that is
/// first now.
fn put_handle(names: &mut Vec<String>, handle: &str) {
    let is_handle = |name: &String| name.starts_with("at://");
    if let Some(at) = names.iter().position(is_handle) {
        names.remove(at);
    }
    let mut name = String::from("at://");
    name.push_str(handle);
    names.retain(|other| *other != name);
    names.insert(0, name);
}

impl Part<'_> {
    /// What a DID says now with this part put in. Other names, other services and other keys
    /// stay. The rotation keys are those of this part and no others, each of them once.
    pub fn put_in(&self, state: &State) -> State {
        let mut wanted = state.clone();
        wanted.rotation_keys.clear();
        for key in self.rotation {
            if !wanted.rotation_keys.contains(key) {
                wanted.rotation_keys.push(key.clone());
            }
        }
        if self.spaces.is_none() {
            let methods = &mut wanted.verification_methods;
            methods.retain(|(name, _)| name != SPACES_METHOD);
        }
        wanted = wanted.with_method("atproto", self.signing);
        if let Some(spaces) = self.spaces {
            wanted = wanted.with_method(SPACES_METHOD, spaces);
        }
        let service = Service {
            kind: PDS_KIND.to_owned(),
            endpoint: address(self.address),
        };
        let services = &mut wanted.services;
        match services.iter_mut().find(|(name, _)| name == PDS_SERVICE) {
            Some((_, there)) => *there = service,
            None => services.push((PDS_SERVICE.to_owned(), service)),
        }
        if let Some(handle) = self.handle {
            put_handle(&mut wanted.also_known_as, handle);
        }
        super::canonical(&wanted)
    }

    /// Checks what an operation that somebody else has signed makes of a DID that says `now`
    /// at present: it names this server and its two keys for the account, and has the last of
    /// these rotation keys, which is the server's. It need not have the others, and must not
    /// have any besides, nor another service or key that the DID has not now.
    pub fn check(&self, state: &State, now: &State) -> Result<(), String> {
        let named = |name: &str| {
            let mut methods = state.verification_methods.iter();
            let found = methods.find(|(method, _)| method == name);
            found.map(|(_, key)| key.as_str())
        };
        if !state
            .pds()
            .is_some_and(|pds| same_address(pds, self.address))
        {
            return Err(format!(
                "the operation does not name this server, {}",
                self.address
            ));
        }
        let is_pds =
            |(name, service): &(String, Service)| name == PDS_SERVICE && service.kind == PDS_KIND;
        if !state.services.iter().any(is_pds) {
            return Err(
                "the operation names this server, and not as one that has accounts: nobody would \
                 look for the account here"
                    .to_owned(),
            );
        }
        let spaces = self.spaces.map(PublicKey::to_did_key);
        if named("atproto") != Some(&self.signing.to_did_key())
            || named(SPACES_METHOD) != spaces.as_deref()
        {
            return Err(
                "the operation does not name the keys that this server has for the account: \
                 com.atproto.identity.getRecommendedDidCredentials gives them"
                    .to_owned(),
            );
        }
        let mut methods = state.verification_methods.iter();
        let is_new = |one: &&(String, String)| {
            one.0 != "atproto" && one.0 != SPACES_METHOD && !now.verification_methods.contains(one)
        };
        let method = methods.find(is_new).map(|(name, _)| name);
        let mut services = state.services.iter();
        let is_new = |one: &&(String, Service)| one.0 != PDS_SERVICE && !now.services.contains(one);
        let service = services.find(is_new).map(|(name, _)| name);
        if let Some(name) = method.or(service) {
            return Err(format!(
                "the old server put something into the DID that it has not now, called {}: whoever \
                 has the key or the address of that could act for this account. Nothing was sent to \
                 the directory",
                solarpds_fetch::printable(name.as_bytes(), 200)
            ));
        }
        let keys = &state.rotation_keys;
        for (n, key) in keys.iter().enumerate() {
            if !self.rotation.contains(key) || keys.iter().take(n).any(|other| other == key) {
                let key = solarpds_fetch::printable(key.as_bytes(), 200);
                return Err(format!(
                    "the old server left the key {key} in: whoever has it can take the account. If \
                     it is yours: solarpds let-in ... --recovery-key {key}. Then run the tool again \
                     from its beginning, with a new code from the old server and the tool's own \
                     field for a recovery key left empty: what was copied stays, and nothing was \
                     sent to the directory"
                ));
            }
        }
        if self.rotation.last().is_none_or(|ours| !keys.contains(ours)) {
            return Err(
                "the operation does not have this server's rotation key, without which nothing \
                 could be changed from here any more"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// What has to be published for a `did:web`, and where: the address, and the document that
    /// is there now, if there is one, with this part put in. A `did:web` has no rotation
    /// keys. `None` if the DID is not one whose document can be found, or the one that is
    /// there cannot be written again.
    pub fn document(&self, did: &str, present: Option<&Value>) -> Option<(String, String)> {
        let nothing = State {
            rotation_keys: Vec::new(),
            verification_methods: Vec::new(),
            also_known_as: Vec::new(),
            services: Vec::new(),
        };
        let ours = plc::document(did, &self.put_in(&nothing));
        let mut whole = present.unwrap_or(&ours).clone();
        let (Value::Map(fields), Value::Map(ours)) = (&mut whole, &ours) else {
            return None;
        };
        for (key, ours) in ours {
            let there = fields.get(&key.0);
            let merged = match (key.0.as_str(), there, ours) {
                ("alsoKnownAs", ..) => names(there, self.handle),
                (
                    "verificationMethod" | "service",
                    Some(Value::Array(there)),
                    Value::Array(ours),
                ) => {
                    let is_kept =
                        |one: &&Value| self.spaces.is_some() || !is_called(one, did, SPACES_METHOD);
                    let mut all: Vec<Value> = there.iter().filter(is_kept).cloned().collect();
                    for one in ours {
                        put(&mut all, did, one);
                    }
                    Value::Array(all)
                }
                (_, Some(_), _) => continue,
                (_, None, ours) => ours.clone(),
            };
            fields.insert(key.clone(), merged);
        }
        let (mut bytes, mut json) = (Vec::new(), Vec::new());
        if !whole.encode(&mut bytes) || to_json(&bytes, &mut json).is_err() {
            return None;
        }
        Some((web_address(did)?, legible(&String::from_utf8(json).ok()?)))
    }
}

/// The other names in a document with this handle put first.
fn names(there: Option<&Value>, handle: Option<&str>) -> Value {
    let mut names: Vec<String> = match there {
        Some(Value::Array(names)) => names.iter().filter_map(as_text).collect(),
        _ => Vec::new(),
    };
    if let Some(handle) = handle {
        put_handle(&mut names, handle);
    }
    Value::Array(names.into_iter().map(Value::Text).collect())
}

fn as_text(value: &Value) -> Option<String> {
    match value {
        Value::Text(text) => Some(text.clone()),
        _ => None,
    }
}

/// Whether a key or a service of a document has this name.
fn is_called(one: &Value, did: &str, name: &str) -> bool {
    let Some(Value::Text(id)) = one.get("id") else {
        return false;
    };
    let fragment = id.strip_prefix(did).unwrap_or(id).strip_prefix('#');
    fragment == Some(name)
}

/// Puts a key or a service among those of a document, in the place of one of the same name.
fn put(all: &mut Vec<Value>, did: &str, one: &Value) {
    let name = one.get("id").and_then(as_text).unwrap_or_default();
    let name = name.rsplit('#').next().unwrap_or_default();
    match all.iter_mut().find(|there| is_called(there, did, name)) {
        Some(there) => *there = one.clone(),
        None => all.push(one.clone()),
    }
}

/// JSON written over lines, for a person to read and to save.
fn legible(json: &str) -> String {
    let mut out = String::with_capacity(json.len() * 2);
    let (mut depth, mut is_text, mut is_escaped) = (0usize, false, false);
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n("  ", depth));
    };
    let mut letters = json.chars().peekable();
    while let Some(c) = letters.next() {
        if is_text {
            is_text = is_escaped || c != '"';
            is_escaped = !is_escaped && c == '\\';
            out.push(c);
            continue;
        }
        match c {
            '{' | '[' => {
                out.push(c);
                depth += 1;
                if !matches!(letters.peek(), Some('}' | ']')) {
                    line(&mut out, depth);
                }
            }
            '}' | ']' => {
                depth = depth.saturating_sub(1);
                if !out.ends_with(['{', '[']) {
                    line(&mut out, depth);
                }
                out.push(c);
            }
            ',' => {
                out.push(c);
                line(&mut out, depth);
            }
            ':' => out.push_str(": "),
            _ => {
                is_text = c == '"';
                out.push(c);
            }
        }
    }
    out
}
