//! A DID's operations as the PLC directory gives them, and which of two such answers is
//! the later one.
//!
//! The directory can be a little late, and a store can be a copy that was put back. So an
//! answer is held against the newest one that this store has acted on, in the row
//! `known:<did>`, and is worth nothing if it is older. No clock is needed for that. An
//! operation is undone only by one that is signed with a higher key, so where two answers
//! part, the higher key says which came later.

use crate::row::{self, Row};
use crate::{Error, Store};
use rusqlite::Connection;
use solarpds_drisl::{Cid, Value};
use solarpds_repo::plc::{self, PlcError, State};
use solarpds_repo::{PublicKey, atproto_key};
use solarpds_syntax::Handle;

/// The kind of these rows.
pub(crate) const KNOWN: &str = "known:";

/// The rotation keys in them that a DID is to have.
const KEYS: &str = "keys";

/// An operation in a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// Its CID.
    pub cid: Cid,
    /// The place of the key that signed it in the list of rotation keys that the
    /// operation before it gives, from 0 for the most powerful. For the first operation,
    /// in its own list.
    pub place: u8,
}

/// Which of two chains of one DID is the later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// They are the same.
    Same,
    /// This one came before the other.
    Older,
    /// This one came after the other.
    Newer,
}

/// A DID's operations, checked, and what the last of them makes of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chain {
    links: Vec<Link>,
    /// The three of the last state that matter here, all empty if the DID has been ended.
    server: Option<String>,
    signing: Option<String>,
    rotation: Vec<String>,
}

/// The place in this list of the key that signed an operation.
fn place_of(keys: &[String], op: &Value) -> Result<u8, PlcError> {
    let by = plc::signed_by(keys, op)?;
    let place = keys.iter().position(|key| key == by);
    Ok(place
        .and_then(|place| u8::try_from(place).ok())
        .unwrap_or(u8::MAX))
}

/// The CID of an operation of a checked chain.
fn cid_of(op: &Value) -> Result<Cid, PlcError> {
    plc::cid(op).ok_or(PlcError::Malformed("an operation holds a bad link"))
}

/// What was read of a DID just now, checked: by the PLC directory, or for a `did:web` from
/// its own host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// Its operations.
    pub chain: Chain,
    /// The first of its names that is a valid handle, in lower case.
    pub handle: Option<String>,
    /// Its document as the store keeps it, in canonical DRISL. Empty if the DID was ended.
    pub document: Vec<u8>,
}

/// A document as the store keeps one.
fn encoded(document: &Value) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    document.encode(&mut bytes).then_some(bytes)
}

/// A name that is a handle, in lower case.
fn valid(handle: Option<&str>) -> Option<String> {
    handle
        .filter(|handle| Handle::new(handle).is_ok())
        .map(str::to_ascii_lowercase)
}

impl Seen {
    /// Checks a DID's operations, in the order in which the directory gives them at
    /// `/<did>/log`. Also gives what the last of them makes of the DID, and `None` if it
    /// ends it.
    pub fn checked(did: &str, log: &[Value]) -> Result<(Seen, Option<State>), PlcError> {
        let state = plc::check_log(did, log)?;
        let mut links = Vec::with_capacity(log.len());
        let mut before = log.first();
        for op in log {
            let keys = before.map(plc::rotation_keys).unwrap_or_default();
            links.push(Link {
                cid: cid_of(op)?,
                place: place_of(&keys, op)?,
            });
            before = Some(op);
        }
        let mut seen = Seen {
            chain: Chain {
                links,
                server: None,
                signing: None,
                rotation: Vec::new(),
            },
            handle: None,
            document: Vec::new(),
        };
        if let Some(state) = &state {
            seen.chain.server = state.pds().map(str::to_owned);
            seen.chain.signing = state.signing_key().map(str::to_owned);
            seen.chain.rotation.clone_from(&state.rotation_keys);
            seen.handle = valid(state.handle());
            seen.document = encoded(&plc::document(did, state))
                .ok_or(PlcError::Malformed("the document cannot be written"))?;
        }
        Ok((seen, state))
    }

    /// The same for a DID that has no operations, as a `did:web`: its document is all that
    /// there is of it, and what it says has to be believed as it is. `server` and `handle`
    /// are what the caller read in it. `None` if it cannot be kept.
    pub fn of_document(
        document: &Value,
        server: Option<&str>,
        handle: Option<&str>,
    ) -> Option<Seen> {
        Some(Seen {
            chain: Chain {
                links: Vec::new(),
                server: server.map(str::to_owned),
                signing: atproto_key(document).map(|key| key.to_did_key()),
                rotation: Vec::new(),
            },
            handle: valid(handle),
            document: encoded(document)?,
        })
    }
}

/// The most bytes that an operation has. The directory takes no longer ones.
const MAX_OPERATION: usize = 4000;

/// The most rotation keys that an operation has.
const MAX_ROTATION: usize = 5;

/// A signed operation that was held against the chain that it is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    /// It, in canonical DRISL.
    bytes: Vec<u8>,
    /// Its CID.
    cid: Cid,
    /// The operation that it follows.
    prev: Cid,
    /// The place of the key that signed it among the rotation keys of that one.
    place: u8,
    /// What it makes of the DID.
    state: State,
}

impl Signed {
    /// Checks an operation against the chain that it is for: it names one that is in there,
    /// a rotation key of that one signed it, and it is no tombstone. It need not be the
    /// last one, since an operation can undo those that came after the one it follows.
    ///
    /// Nor is one let by that the directory would refuse for what is in it, or that would
    /// leave nobody able to sign the next one: it has 4000 bytes at most, and
    /// from one to five rotation keys, each one a P-256 or K-256 `did:key`, and
    /// none of them twice.
    pub fn checked(log: &[Value], operation: &Value) -> Result<Signed, PlcError> {
        let mut signed = Signed::of(operation, 0)?;
        if signed.bytes.len() > MAX_OPERATION {
            return Err(PlcError::Malformed("it is too long"));
        }
        let keys = &signed.state.rotation_keys;
        let are_good = keys.iter().enumerate().all(|(n, key)| {
            PublicKey::from_did_key(key).is_ok() && !keys.iter().take(n).any(|k| k == key)
        });
        if keys.is_empty() || keys.len() > MAX_ROTATION || !are_good {
            return Err(PlcError::Malformed(
                "it needs one to five rotation keys, each a P-256 or K-256 did:key and none twice",
            ));
        }
        for op in log {
            if cid_of(op)? == signed.prev {
                signed.place = place_of(&plc::rotation_keys(op), operation)?;
                return Ok(signed);
            }
        }
        Err(PlcError::Misordered)
    }

    /// One from what is kept of it.
    pub(crate) fn kept(bytes: &[u8], place: u8) -> Option<Signed> {
        Signed::of(&Value::decode(bytes).ok()?, place).ok()
    }

    fn of(operation: &Value, place: u8) -> Result<Signed, PlcError> {
        // One of another kind can have all these fields too, and be taken for its kind.
        if !matches!(operation.get("type"), Some(Value::Text(kind)) if kind == "plc_operation") {
            return Err(PlcError::Malformed("type"));
        }
        let Some(Value::Text(prev)) = operation.get("prev") else {
            return Err(PlcError::Malformed("prev"));
        };
        Ok(Signed {
            bytes: encoded(operation).ok_or(PlcError::Malformed("an operation is an object"))?,
            cid: cid_of(operation)?,
            prev: Cid::parse(prev).map_err(|_| PlcError::Malformed("prev"))?,
            place,
            state: plc::state_of(operation)?,
        })
    }

    /// It, in canonical DRISL: `Value::decode` gives what is to be sent.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Its CID.
    pub fn cid(&self) -> &Cid {
        &self.cid
    }

    /// The CID of the operation that it follows.
    pub fn prev(&self) -> &Cid {
        &self.prev
    }

    /// The place of the key that signed it in the list of rotation keys that the
    /// operation before it gives, from 0 for the most powerful.
    pub fn place(&self) -> u8 {
        self.place
    }

    /// What it makes of the DID.
    pub fn state(&self) -> &State {
        &self.state
    }
}

impl Chain {
    /// The operations, the first one first.
    pub fn links(&self) -> &[Link] {
        &self.links
    }

    /// The server that the DID names now.
    pub fn server(&self) -> Option<&str> {
        self.server.as_deref()
    }

    /// The key that it names now for the account's repo, as a `did:key`.
    pub fn signing_key(&self) -> Option<&str> {
        self.signing.as_deref()
    }

    /// The keys that may sign its next operation, the most powerful first.
    pub fn rotation_keys(&self) -> &[String] {
        &self.rotation
    }

    /// Where an operation stands in it, from 0.
    pub(crate) fn position(&self, cid: &Cid) -> Option<usize> {
        self.links.iter().position(|link| link.cid == *cid)
    }

    /// How this one stands to another of the same DID. Two that begin otherwise are not of
    /// one DID, and then neither is the newer.
    pub fn order(&self, other: &Chain) -> Order {
        let pairs = self.links.iter().zip(&other.links);
        let parted = pairs.enumerate().find(|(_, (a, b))| a.cid != b.cid);
        let Some((at, (this, that))) = parted else {
            return match self.links.len().cmp(&other.links.len()) {
                std::cmp::Ordering::Less => Order::Older,
                std::cmp::Ordering::Equal => Order::Same,
                std::cmp::Ordering::Greater => Order::Newer,
            };
        };
        if at > 0 && this.place < that.place {
            Order::Newer
        } else {
            Order::Older
        }
    }

    /// Puts it into a row.
    pub(crate) fn put(&self, row: &mut Row) {
        let mut links = Vec::with_capacity(self.links.len() * (Cid::LEN + 1));
        for link in &self.links {
            links.extend_from_slice(link.cid.as_bytes());
            links.push(link.place);
        }
        row.put_bytes("chain", Some(&links));
        row.put_text("server", self.server());
        row.put_text("signing", self.signing_key());
        row.put_texts("rotation", &self.rotation);
    }

    /// The one in a row, if there is one.
    pub(crate) fn of(row: &Row) -> Option<Chain> {
        let mut links = Vec::new();
        for link in row.bytes("chain")?.chunks(Cid::LEN + 1) {
            let (&place, cid) = link.split_last()?;
            let Ok(cid) = Cid::from_bytes(cid) else {
                return row.odd();
            };
            links.push(Link { cid, place });
        }
        Some(Chain {
            links,
            server: row.text("server"),
            signing: row.text("signing"),
            rotation: row.texts("rotation"),
        })
    }
}

/// What this store knows of a DID from before.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Known {
    /// The newest chain that anything here was done by.
    pub chain: Option<Chain>,
    /// The rotation keys that the DID is to have: those that it had when it was first read
    /// here, and from then on those that whoever had the account arrive or changed the DID from
    /// here wanted. That it is read with others changes nothing about these. Empty if none are
    /// known.
    pub keys: Vec<String>,
    /// The commit that the last import of a repo kept. As long as it is the head of an
    /// account that is not active, that was not active since and nothing was written here. Once
    /// an account that was active is not any more, it is the commit of no repo.
    pub import: Option<Cid>,
    /// When the directory last answered a look, in microseconds since 1970.
    pub looked: Option<u64>,
    /// What that look found that somebody has to see to, in one line.
    pub found: Option<String>,
}

/// Refuses a chain that is older than the one that is known, and keeps it if it is not the
/// same. What a look found was of the one before, and goes. Of two without operations nobody
/// can say which is older, so this keeps any: that nobody else has read the DID meanwhile is
/// in [`Before`](crate::Before).
pub(crate) fn heard(conn: &Connection, did: &str, seen: &Chain) -> Result<(), Error> {
    let mut row = Row::read_or_new(conn, KNOWN, did)?;
    let known = Chain::of(&row);
    row.check()?;
    match known {
        Some(known) if known == *seen => Ok(()),
        Some(known) if seen.order(&known) == Order::Older => Err(Error::Behind),
        known => {
            if row.texts(KEYS).is_empty() {
                row.put_texts(KEYS, known.as_ref().unwrap_or(seen).rotation_keys());
            }
            seen.put(&mut row);
            row.put("found", Value::Null);
            row.write(conn, KNOWN, did)
        }
    }
}

/// Notes that a DID is to have these rotation keys, whichever it had.
pub(crate) fn is_to_have(conn: &Connection, did: &str, keys: &[String]) -> Result<(), Error> {
    let mut row = Row::read_or_new(conn, KNOWN, did)?;
    row.put_texts(KEYS, keys);
    row.write(conn, KNOWN, did)
}

/// Notes which key a DID names by this document, in canonical DRISL, which whoever gives it
/// has just read. Nothing is noted where nothing is known.
pub(crate) fn names(conn: &Connection, did: &str, document: &[u8]) -> Result<(), Error> {
    if known(conn, did)?.chain.is_none() {
        return Ok(());
    }
    let key = Value::decode(document).ok();
    let key = key.as_ref().and_then(atproto_key);
    let key = key.map_or(Value::Null, |key| Value::Text(key.to_did_key()));
    Row::set(conn, KNOWN, did, &[("signing", key)])
}

/// Whether what is known of a DID names another signing key than this one. Where nothing is
/// known it does not.
pub(crate) fn names_another(conn: &Connection, did: &str, key: &PublicKey) -> Result<bool, Error> {
    let chain = known(conn, did)?.chain;
    Ok(chain.is_some_and(|chain| chain.signing_key() != Some(&key.to_did_key())))
}

/// Notes in the transaction of an import which commit it keeps.
pub(crate) fn imported(conn: &Connection, did: &str, commit: &Cid) -> Result<(), Error> {
    let commit = Value::Bytes(commit.as_bytes().to_vec());
    Row::set(conn, KNOWN, did, &[("import", commit)])
}

/// Notes when the directory answered a look, and what was found.
pub(crate) fn looked(
    conn: &Connection,
    did: &str,
    found: Option<&str>,
    now_micros: u64,
) -> Result<(), Error> {
    let found = found.map_or(Value::Null, |found| Value::Text(found.to_owned()));
    let looked = row::number(now_micros);
    Row::set(conn, KNOWN, did, &[("looked", looked), ("found", found)])
}

/// What is known of a DID.
pub(crate) fn known(conn: &Connection, did: &str) -> Result<Known, Error> {
    let row = Row::read_or_new(conn, KNOWN, did)?;
    let known = Known {
        chain: Chain::of(&row),
        keys: row.texts(KEYS),
        import: row.cid("import"),
        looked: row.number("looked"),
        found: row.text("found"),
    };
    row.check()?;
    Ok(known)
}

impl Store {
    /// What this store knows of a DID from before, whether or not its account is here.
    pub fn known(&self, did: &str) -> Result<Known, Error> {
        known(&self.conn, did)
    }

    /// Notes that these are the rotation keys that a DID is to have, for whoever is at the
    /// machine and has seen them: also if somebody put them there with another program. If they
    /// are those that it had when it was read last, what a look found is settled with that.
    pub fn keys_are_right(&self, did: &str, keys: &[String]) -> Result<(), Error> {
        let tx = self.changing()?;
        is_to_have(&tx, did, keys)?;
        let chain = known(&tx, did)?.chain;
        if chain.is_some_and(|chain| chain.rotation_keys() == keys) {
            Row::set(&tx, KNOWN, did, &[("found", Value::Null)])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Notes what was read of a DID and nothing else, for an answer that nothing could be
    /// done by since something here had changed: which of two answers is the later does not
    /// hang on that. Of a DID without operations nobody can say it, and nothing is noted.
    /// Refused if it is older than one before ([`Error::Behind`]).
    pub fn heard(&self, did: &str, seen: &Seen) -> Result<(), Error> {
        if seen.chain.links().is_empty() {
            return Ok(());
        }
        let tx = self.beginning()?;
        heard(&tx, did, &seen.chain)?;
        tx.commit()?;
        Ok(())
    }
}
