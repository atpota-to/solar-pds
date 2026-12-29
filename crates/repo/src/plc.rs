//! `did:plc`: the signed operations that make and change a DID, kept by the
//! PLC directory, and the DID document they describe.
//!
//! A DID's operations form a chain. The first, the genesis operation, names
//! the DID: `did:plc:` and the first 24 letters of the base32 SHA-256 of its
//! encoding, signature included. Each later operation names the one before by
//! its CID and is signed by one of the rotation keys the one before lists. The
//! last says where the account is hosted, its handle and the key its repo is
//! signed with. A tombstone ends the chain.
//!
//! This follows `@did-plc/lib` 1.0.0, the reference, which is checked against
//! it in `tests/oracles/reference-ts`. Like it, this checks a chain as the
//! directory gives it, and does not judge between rival operations: that is
//! the directory's work, with its rule that a higher rotation key may undo
//! a lower one's operation within 72 hours.

use crate::keys::{PublicKey, SigningKey, multibase_decode};
use crate::token::{base64url, from_base64url};
use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Cid, Key, Map, Value, sha256};

/// A service a DID names, such as its PDS.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// What kind of service it is: `AtprotoPersonalDataServer` for a PDS.
    pub kind: String,
    /// Where it is, as a URL.
    pub endpoint: String,
}

/// What a DID is, as its last operation has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    /// The keys that may sign its next operation, as `did:key`s, the most
    /// powerful first.
    pub rotation_keys: Vec<String>,
    /// Its other keys, by name, as `did:key`s: `atproto` signs its repo.
    pub verification_methods: Vec<(String, String)>,
    /// Its other names: `at://` and its handle, first.
    pub also_known_as: Vec<String>,
    /// Its services, by name: `atproto_pds` is where it is hosted.
    pub services: Vec<(String, Service)>,
}

/// The name of a DID's PDS among its services.
pub const PDS_SERVICE: &str = "atproto_pds";
/// The kind of service a PDS is.
pub const PDS_KIND: &str = "AtprotoPersonalDataServer";

/// Why an operation or a chain of them was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlcError {
    /// It is not an operation of a kind and shape the directory takes.
    Malformed(&'static str),
    /// No key that may sign it did.
    Signature,
    /// The genesis operation does not hash to the DID.
    GenesisHash(String),
    /// An operation does not follow the one before it, or something follows
    /// a tombstone, or the first operation is not a genesis operation.
    Misordered,
}

impl fmt::Display for PlcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlcError::Malformed(why) => write!(f, "a malformed operation: {why}"),
            PlcError::Signature => f.write_str("an operation's signature is not a rotation key's"),
            PlcError::GenesisHash(did) => {
                write!(f, "the genesis operation is the genesis of {did}")
            }
            PlcError::Misordered => f.write_str("the operations are not one chain"),
        }
    }
}

impl core::error::Error for PlcError {}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

fn map(entries: Vec<(&str, Value)>) -> Value {
    let entries = entries
        .into_iter()
        .map(|(key, value)| (Key(key.to_owned()), value))
        .collect();
    // The keys given here are fixed and differ.
    Value::Map(Map::from_entries(entries).unwrap_or_default())
}

impl State {
    /// A DID hosted at `pds`, with `handle`, its repo signed by `signing_key`
    /// and its operations by the first of `rotation_keys` that can.
    pub fn new(
        rotation_keys: Vec<String>,
        signing_key: &PublicKey,
        handle: &str,
        pds: &str,
    ) -> State {
        State {
            rotation_keys,
            verification_methods: vec![("atproto".to_owned(), signing_key.to_did_key())],
            also_known_as: vec![at_prefixed(handle)],
            services: vec![(
                PDS_SERVICE.to_owned(),
                Service {
                    kind: PDS_KIND.to_owned(),
                    endpoint: https_prefixed(pds),
                },
            )],
        }
    }

    /// The same with one more key, `key` by the name `name`, in the place of
    /// one of that name if there is one. The keys are left in the order an
    /// operation is written in, so that a state read back from the directory
    /// is equal to the one that was sent.
    pub fn with_method(mut self, name: &str, key: &PublicKey) -> State {
        let key = key.to_did_key();
        let methods = &mut self.verification_methods;
        match methods.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = key,
            None => {
                let is_before = |known: &str| (known.len(), known) < (name.len(), name);
                let place = methods.iter().position(|(known, _)| !is_before(known));
                methods.insert(place.unwrap_or(methods.len()), (name.to_owned(), key));
            }
        }
        self
    }

    /// The operation that sets this state, unsigned: after `prev`, or the
    /// genesis operation with none.
    pub fn operation(&self, prev: Option<&Cid>) -> Value {
        let methods = self
            .verification_methods
            .iter()
            .map(|(name, key)| (Key(name.clone()), text(key)))
            .collect();
        let services = self
            .services
            .iter()
            .map(|(name, service)| {
                (
                    Key(name.clone()),
                    map(vec![
                        ("type", text(&service.kind)),
                        ("endpoint", text(&service.endpoint)),
                    ]),
                )
            })
            .collect();
        map(vec![
            ("type", text("plc_operation")),
            (
                "rotationKeys",
                Value::Array(self.rotation_keys.iter().map(|k| text(k)).collect()),
            ),
            (
                "verificationMethods",
                Value::Map(Map::from_entries(methods).unwrap_or_default()),
            ),
            (
                "alsoKnownAs",
                Value::Array(self.also_known_as.iter().map(|a| text(a)).collect()),
            ),
            (
                "services",
                Value::Map(Map::from_entries(services).unwrap_or_default()),
            ),
            (
                "prev",
                prev.map_or(Value::Null, |cid| text(&cid.to_string())),
            ),
        ])
    }

    /// The handle, from the first `at://` name.
    pub fn handle(&self) -> Option<&str> {
        self.also_known_as
            .iter()
            .find_map(|name| name.strip_prefix("at://"))
    }

    /// The key the repo is signed with.
    pub fn signing_key(&self) -> Option<&str> {
        self.verification_methods
            .iter()
            .find(|(name, _)| name == "atproto")
            .map(|(_, key)| key.as_str())
    }

    /// Where the DID is hosted.
    pub fn pds(&self) -> Option<&str> {
        self.services
            .iter()
            .find(|(name, _)| name == PDS_SERVICE)
            .map(|(_, service)| service.endpoint.as_str())
    }
}

/// A tombstone after `prev`, unsigned: the end of a DID.
pub fn tombstone(prev: &Cid) -> Value {
    map(vec![
        ("type", text("plc_tombstone")),
        ("prev", text(&prev.to_string())),
    ])
}

/// `at://` and a handle, as the reference writes it.
fn at_prefixed(handle: &str) -> String {
    if handle.starts_with("at://") {
        return handle.to_owned();
    }
    let stripped = handle
        .replacen("http://", "", 1)
        .replacen("https://", "", 1);
    let mut out = String::from("at://");
    out.push_str(&stripped);
    out
}

/// A URL, `https://` unless it says otherwise, as the reference writes it.
fn https_prefixed(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        return url.to_owned();
    }
    let mut out = String::from("https://");
    out.push_str(url);
    out
}

/// The encoding of an operation without its signature: what is signed.
fn signed_bytes(op: &Map) -> Option<Vec<u8>> {
    let unsigned: Vec<(Key, Value)> = op
        .iter()
        .filter(|(key, _)| key.0 != "sig")
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut bytes = Vec::new();
    Value::Map(Map::from_entries(unsigned).ok()?)
        .encode(&mut bytes)
        .then_some(bytes)
}

/// Signs an operation with `key`: the operation with its `sig`. `None` if
/// it is not an object, or holds a link that is not a CID.
pub fn sign(unsigned: &Value, key: &SigningKey) -> Option<Value> {
    let Value::Map(op) = unsigned else {
        return None;
    };
    let bytes = signed_bytes(op)?;
    let mut signed = op.clone();
    signed.insert(Key("sig".to_owned()), text(&base64url(&key.sign(&bytes))));
    Some(Value::Map(signed))
}

/// An operation's CID, by which the next names it.
pub fn cid(signed: &Value) -> Option<Cid> {
    let mut bytes = Vec::new();
    signed.encode(&mut bytes).then(|| Cid::of_drisl(&bytes))
}

/// The DID a genesis operation makes.
pub fn did_for_genesis(signed: &Value) -> Option<String> {
    let mut bytes = Vec::new();
    if !signed.encode(&mut bytes) {
        return None;
    }
    let hash = base32(&sha256(&bytes));
    let mut did = String::from("did:plc:");
    did.push_str(hash.get(..24)?);
    Some(did)
}

/// Lowercase base32, RFC 4648, with no padding.
pub fn base32(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut acc, mut have) = (0u32, 0u32);
    for &byte in bytes {
        acc = (acc << 8) | u32::from(byte);
        have += 8;
        while have >= 5 {
            have -= 5;
            let index = ((acc >> have) & 31) as usize;
            out.push(char::from(ALPHABET.get(index).copied().unwrap_or(b'a')));
        }
        acc &= (1 << have) - 1;
    }
    if have > 0 {
        let index = ((acc << (5 - have)) & 31) as usize;
        out.push(char::from(ALPHABET.get(index).copied().unwrap_or(b'a')));
    }
    out
}

/// An operation taken apart.
enum Parsed {
    /// What it sets the DID to, and the operation it follows.
    Operation(State, Option<Cid>),
    /// The end, after this operation.
    Tombstone(Cid),
}

fn field_text<'a>(op: &'a Map, name: &'static str) -> Result<&'a str, PlcError> {
    match op.get(name) {
        Some(Value::Text(text)) => Ok(text),
        _ => Err(PlcError::Malformed(name)),
    }
}

fn texts(value: Option<&Value>, name: &'static str) -> Result<Vec<String>, PlcError> {
    let Some(Value::Array(items)) = value else {
        return Err(PlcError::Malformed(name));
    };
    items
        .iter()
        .map(|item| match item {
            Value::Text(text) => Ok(text.clone()),
            _ => Err(PlcError::Malformed(name)),
        })
        .collect()
}

/// The operation that this one follows. The directory compares CIDs and not how they are
/// written, so it takes one in any base that the reference's library reads, and with padding.
/// One that is not read here would hide from an account's owner what somebody did to its DID.
pub fn prev_of(op: &Map) -> Result<Option<Cid>, PlcError> {
    let text = match op.get("prev") {
        Some(Value::Null) => return Ok(None),
        Some(Value::Text(text)) => text,
        _ => return Err(PlcError::Malformed("prev")),
    };
    let usual = Cid::parse(text.trim_end_matches('=')).ok();
    usual
        .or_else(|| Cid::from_bytes(&multibase_decode(text)?).ok())
        .map(Some)
        .ok_or(PlcError::Malformed("prev"))
}

/// What a set of fields says a DID is: the four an operation sets, as a
/// PDS also gives them when it recommends what a DID moving to it should
/// say (`com.atproto.identity.getRecommendedDidCredentials`).
pub fn state_of(fields: &Value) -> Result<State, PlcError> {
    match fields {
        Value::Map(fields) => state_fields(fields),
        _ => Err(PlcError::Malformed("the fields are not an object")),
    }
}

fn state_fields(op: &Map) -> Result<State, PlcError> {
    let rotation_keys = texts(op.get("rotationKeys"), "rotationKeys")?;
    let also_known_as = texts(op.get("alsoKnownAs"), "alsoKnownAs")?;
    let Some(Value::Map(methods)) = op.get("verificationMethods") else {
        return Err(PlcError::Malformed("verificationMethods"));
    };
    let verification_methods = methods
        .iter()
        .map(|(name, key)| match key {
            Value::Text(key) => Ok((name.0.clone(), key.clone())),
            _ => Err(PlcError::Malformed("verificationMethods")),
        })
        .collect::<Result<_, _>>()?;
    let Some(Value::Map(found)) = op.get("services") else {
        return Err(PlcError::Malformed("services"));
    };
    let services = found
        .iter()
        .map(|(name, service)| {
            let Value::Map(service) = service else {
                return Err(PlcError::Malformed("services"));
            };
            Ok((
                name.0.clone(),
                Service {
                    kind: field_text(service, "type")?.to_owned(),
                    endpoint: field_text(service, "endpoint")?.to_owned(),
                },
            ))
        })
        .collect::<Result<_, _>>()?;
    Ok(State {
        rotation_keys,
        verification_methods,
        also_known_as,
        services,
    })
}

/// Takes an operation apart, the legacy `create` form among them, which
/// some early DIDs began with, and is read as the reference reads it.
fn parse(op: &Map) -> Result<Parsed, PlcError> {
    field_text(op, "sig")?;
    match field_text(op, "type")? {
        "plc_operation" => Ok(Parsed::Operation(state_fields(op)?, prev_of(op)?)),
        "create" => {
            let signing_key = field_text(op, "signingKey")?.to_owned();
            let recovery_key = field_text(op, "recoveryKey")?.to_owned();
            Ok(Parsed::Operation(
                State {
                    rotation_keys: vec![recovery_key, signing_key.clone()],
                    verification_methods: vec![("atproto".to_owned(), signing_key)],
                    also_known_as: vec![at_prefixed(field_text(op, "handle")?)],
                    services: vec![(
                        PDS_SERVICE.to_owned(),
                        Service {
                            kind: PDS_KIND.to_owned(),
                            endpoint: https_prefixed(field_text(op, "service")?),
                        },
                    )],
                },
                prev_of(op)?,
            ))
        }
        "plc_tombstone" => match prev_of(op)? {
            Some(prev) => Ok(Parsed::Tombstone(prev)),
            None => Err(PlcError::Malformed("prev")),
        },
        _ => Err(PlcError::Malformed("type")),
    }
}

/// The rotation keys that an operation of a checked chain gives, the most powerful first, the
/// oldest form of a first operation among them. A tombstone gives none.
pub fn rotation_keys(op: &Value) -> Vec<String> {
    let text = |value: &Value| match value {
        Value::Text(text) => Some(text.clone()),
        _ => None,
    };
    if let Some(Value::Array(keys)) = op.get("rotationKeys") {
        return keys.iter().filter_map(text).collect();
    }
    ["recoveryKey", "signingKey"]
        .into_iter()
        .filter_map(|name| op.get(name).and_then(text))
        .collect()
}

/// Checks that one of `keys` signed `op`, and says which.
pub fn signed_by<'k>(keys: &'k [String], op: &Value) -> Result<&'k str, PlcError> {
    let Value::Map(op) = op else {
        return Err(PlcError::Malformed("an operation is an object"));
    };
    // An older library of the reference takes the padding as well.
    let sig = field_text(op, "sig")?.trim_end_matches('=');
    let sig = from_base64url(sig).ok_or(PlcError::Signature)?;
    let bytes = signed_bytes(op).ok_or(PlcError::Malformed("an operation holds a bad link"))?;
    keys.iter()
        .find(|key| PublicKey::from_did_key(key).is_ok_and(|key| key.verify(&bytes, &sig).is_ok()))
        .map(String::as_str)
        .ok_or(PlcError::Signature)
}

/// Checks a DID's operations, as the directory gives them in order, and
/// returns what the last makes the DID: `None` if it is a tombstone.
pub fn check_log(did: &str, log: &[Value]) -> Result<Option<State>, PlcError> {
    let (first, rest) = log.split_first().ok_or(PlcError::Misordered)?;
    let Value::Map(first_op) = first else {
        return Err(PlcError::Malformed("an operation is an object"));
    };
    let Parsed::Operation(mut state, prev) = parse(first_op)? else {
        return Err(PlcError::Misordered);
    };
    signed_by(&state.rotation_keys, first)?;
    let made =
        did_for_genesis(first).ok_or(PlcError::Malformed("an operation holds a bad link"))?;
    if made != did {
        return Err(PlcError::GenesisHash(made));
    }
    if prev.is_some() {
        return Err(PlcError::Malformed("a genesis operation follows nothing"));
    }
    let mut last = cid(first).ok_or(PlcError::Malformed("an operation holds a bad link"))?;
    for (i, op) in rest.iter().enumerate() {
        let Value::Map(fields) = op else {
            return Err(PlcError::Malformed("an operation is an object"));
        };
        // The legacy form only ever began a chain.
        if field_text(fields, "type")? == "create" {
            return Err(PlcError::Malformed("type"));
        }
        let parsed = parse(fields)?;
        let follows = match &parsed {
            Parsed::Operation(_, prev) => *prev,
            Parsed::Tombstone(prev) => Some(*prev),
        };
        if follows != Some(last) {
            return Err(PlcError::Misordered);
        }
        signed_by(&state.rotation_keys, op)?;
        match parsed {
            Parsed::Operation(next, _) => state = next,
            Parsed::Tombstone(_) if i + 1 == rest.len() => return Ok(None),
            Parsed::Tombstone(_) => return Err(PlcError::Misordered),
        }
        last = cid(op).ok_or(PlcError::Malformed("an operation holds a bad link"))?;
    }
    Ok(Some(state))
}

/// The DID document a state describes, as the directory serves it.
pub fn document(did: &str, state: &State) -> Value {
    let mut context = vec![
        text("https://www.w3.org/ns/did/v1"),
        text("https://w3id.org/security/multikey/v1"),
    ];
    let mut methods = Vec::new();
    for (name, key) in &state.verification_methods {
        let suite = match PublicKey::from_did_key(key).map(|k| k.curve()) {
            Ok(crate::keys::Curve::K256) => {
                Some("https://w3id.org/security/suites/secp256k1-2019/v1")
            }
            Ok(crate::keys::Curve::P256) => Some("https://w3id.org/security/suites/ecdsa-2019/v1"),
            Err(_) => None,
        };
        if let Some(suite) = suite
            && !context.contains(&text(suite))
        {
            context.push(text(suite));
        }
        let mut id = String::from(did);
        id.push('#');
        id.push_str(name);
        methods.push(map(vec![
            ("id", Value::Text(id)),
            ("type", text("Multikey")),
            ("controller", text(did)),
            (
                "publicKeyMultibase",
                text(key.strip_prefix("did:key:").unwrap_or(key)),
            ),
        ]));
    }
    let services = state
        .services
        .iter()
        .map(|(name, service)| {
            let mut id = String::from("#");
            id.push_str(name);
            map(vec![
                ("id", Value::Text(id)),
                ("type", text(&service.kind)),
                ("serviceEndpoint", text(&service.endpoint)),
            ])
        })
        .collect();
    map(vec![
        ("@context", Value::Array(context)),
        ("id", text(did)),
        (
            "alsoKnownAs",
            Value::Array(state.also_known_as.iter().map(|a| text(a)).collect()),
        ),
        ("verificationMethod", Value::Array(methods)),
        ("service", Value::Array(services)),
    ])
}

#[cfg(test)]
mod tests {
    use super::base32;

    #[test]
    fn base32_as_rfc_4648_has_it() {
        // RFC 4648, section 10, lowercase and unpadded.
        for (input, want) in [
            ("", ""),
            ("f", "my"),
            ("fo", "mzxq"),
            ("foo", "mzxw6"),
            ("foob", "mzxw6yq"),
            ("fooba", "mzxw6ytb"),
            ("foobar", "mzxw6ytboi"),
        ] {
            assert_eq!(base32(input.as_bytes()), want);
        }
    }
}
