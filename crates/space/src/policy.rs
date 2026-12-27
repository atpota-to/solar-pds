//! Who may read a space and whose writes count in it: its policy.
//!
//! The authority of a space keeps its policy, and is asked about it in two
//! places: when someone wants a credential to read with, and when another
//! server says that one of its accounts has written. Proposal 0016 has three
//! policies that every server must know:
//!
//! - **personal**: the authority alone.
//! - **member**: those on a list, each of whom may read, write or both, and
//!   everyone else as far as the policy says so. It can also say which apps may
//!   read.
//! - **managed**: whoever an app says, which is asked each time.
//!
//! A policy is read as `com.atproto.space.createSpace` and `updateSpace` take
//! it, and is written with its defaults filled in, so that what is stored is
//! what holds. A policy this server does not know is refused, since nobody could
//! say who may do what under it. A field it does not know is dropped, as
//! lexicons have it: what must not be ignored comes as another policy.
//!
//! A policy can ask to be published to those who can read the space, and so can
//! the list of members. They are then records in the authority's own repo in the
//! space, which this server writes and nobody else may: [`reserved`]. The
//! archive of a space that moves to another server names its members the same
//! way: see [`crate::meta`].

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;
use solarpds_drisl::{Key, Map, Value};
use solarpds_syntax::{Did, Handle, Nsid};

/// The type of the policy for the authority alone.
const PERSONAL: &str = "com.atproto.personalspace.policy";
/// The type of the policy with a list of members.
const MEMBER: &str = "com.atproto.memberspace.policy";
/// The type of the policy that leaves it to an app.
const MANAGED: &str = "com.atproto.managedspace.policy";

/// The collection that a policy is published in.
pub const POLICY_COLLECTION: &str = "com.atproto.space.policy";
/// The record key it is published under.
pub const POLICY_RKEY: &str = "self";
/// The collection that members are published in, each under [`member_rkey`].
pub const MEMBER_COLLECTION: &str = "com.atproto.memberspace.member";

/// How long the client ids on a policy's list of apps may be, all together, in
/// bytes. That is some hundreds of them. The policy is read each time that
/// somebody asks for a credential, and it has to go into an archive when the
/// space moves, where [`crate::meta::MAX_KEPT`] is the most it may take.
pub const MAX_APPS_LEN: usize = 60_000;

/// How many characters of what somebody sent are said back to them.
const SAID_BACK: usize = 200;

/// What a member may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    /// Whether they may read the space.
    pub read: bool,
    /// Whether what they write in it counts.
    pub write: bool,
}

impl Member {
    /// The record that a member is published as.
    pub fn record(self) -> Value {
        object([
            ("$type", Value::Text(MEMBER_COLLECTION.to_string())),
            ("read", Value::Bool(self.read)),
            ("write", Value::Bool(self.write)),
        ])
    }

    /// Reads such a record. `None` if it is of another type, or does not say
    /// both.
    pub fn read(record: &Value) -> Option<Member> {
        let says = |name| match record.get(name) {
            Some(Value::Bool(says)) => Some(*says),
            _ => None,
        };
        if type_of(record) != Some(MEMBER_COLLECTION) {
            return None;
        }
        Some(Member {
            read: says("read")?,
            write: says("write")?,
        })
    }
}

/// Which apps may read a space with a list of members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Apps {
    /// Any.
    Any,
    /// Those with one of these client ids. With none, no app may, not even for
    /// the authority.
    Listed(Vec<String>),
}

/// A space's policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Policy {
    /// For the authority alone.
    Personal,
    /// For those on a list, which is kept apart from the policy.
    Member {
        /// Whether anyone at all may read.
        public_read: bool,
        /// Whether the writes of those who are not on the list count too.
        public_write: bool,
        /// Which apps may read.
        apps: Apps,
        /// Whether the policy is published in the space.
        publish_policy: bool,
        /// Whether the list is.
        publish_members: bool,
    },
    /// For whoever an app says.
    Managed {
        /// The app, as `did#service`.
        app: String,
        /// Whether the policy is published in the space.
        publish_policy: bool,
    },
}

/// What someone wants to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Read the space.
    Read,
    /// Have what they write in it count.
    Write,
}

/// Whether they may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// They may.
    Yes,
    /// They may not.
    No,
    /// It is the managing app's to say.
    AskManagingApp,
}

/// Why something is not a policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyError {
    /// It is one that this server does not know.
    Unsupported,
    /// It is not of the shape that its lexicon gives it. This says how.
    Invalid(String),
}

impl fmt::Display for PolicyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PolicyError::Unsupported => {
                f.write_str("This server does not know the policy that the space is to have.")
            }
            PolicyError::Invalid(why) => f.write_str(why),
        }
    }
}

impl core::error::Error for PolicyError {}

impl Policy {
    /// Reads a policy, as it comes in a call or as [`Policy::json`] wrote it.
    pub fn read(value: &Value) -> Result<Policy, PolicyError> {
        let kind = type_of(value).ok_or_else(|| {
            PolicyError::Invalid("A policy must be an object with a \"$type\".".to_string())
        })?;
        match kind {
            PERSONAL => Ok(Policy::Personal),
            MEMBER => Ok(Policy::Member {
                public_read: flag(value, "publicRead")?,
                public_write: flag(value, "publicWrite")?,
                apps: apps(value)?,
                publish_policy: flag(value, "publishPolicy")?,
                publish_members: flag(value, "publishMembers")?,
            }),
            MANAGED => Ok(Policy::Managed {
                publish_policy: flag(value, "publishPolicy")?,
                app: managing_app(value)?,
            }),
            _ => Err(PolicyError::Unsupported),
        }
    }

    /// The policy as it is answered with, stored and published: with every
    /// default said, and `allowedApps` only where there is a list.
    pub fn json(&self) -> Value {
        let text = |text: &str| Value::Text(text.to_string());
        match self {
            Policy::Personal => object([("$type", text(PERSONAL))]),
            Policy::Member {
                public_read,
                public_write,
                apps,
                publish_policy,
                publish_members,
            } => {
                let mut fields = Vec::from([
                    ("$type", text(MEMBER)),
                    ("publicRead", Value::Bool(*public_read)),
                    ("publicWrite", Value::Bool(*public_write)),
                    ("publishPolicy", Value::Bool(*publish_policy)),
                    ("publishMembers", Value::Bool(*publish_members)),
                ]);
                if let Apps::Listed(listed) = apps {
                    let listed = listed.iter().map(|app| text(app)).collect();
                    fields.push(("allowedApps", Value::Array(listed)));
                }
                object(fields)
            }
            Policy::Managed {
                app,
                publish_policy,
            } => object([
                ("$type", text(MANAGED)),
                ("managingApp", text(app)),
                ("publishPolicy", Value::Bool(*publish_policy)),
            ]),
        }
    }

    /// The record that the policy is to be published as, if it is to be: in
    /// [`POLICY_COLLECTION`], under [`POLICY_RKEY`].
    pub fn record(&self) -> Option<Value> {
        let published = match self {
            Policy::Personal => false,
            Policy::Member { publish_policy, .. } | Policy::Managed { publish_policy, .. } => {
                *publish_policy
            }
        };
        published.then(|| {
            object([
                ("$type", Value::Text(POLICY_COLLECTION.to_string())),
                ("policy", self.json()),
            ])
        })
    }

    /// Whether each member is to be published, as [`Member::record`].
    pub fn publishes_members(&self) -> bool {
        matches!(
            self,
            Policy::Member {
                publish_members: true,
                ..
            }
        )
    }

    /// Whether `other` is of the same type, whatever else it says. A space that
    /// gets a policy of another type loses its list of members.
    pub fn same_type(&self, other: &Policy) -> bool {
        core::mem::discriminant(self) == core::mem::discriminant(other)
    }

    /// Whether someone may read the space of `authority`, or have their writes
    /// count in it. `who` is `None` for someone who has not said who they are,
    /// and `member` is what the list has for `who`.
    ///
    /// The authority always may. It is the only one who can change the policy,
    /// and so must not be able to shut itself out. Someone on the list who may
    /// not write stays out even where everybody else may.
    pub fn may(
        &self,
        authority: Did<'_>,
        who: Option<Did<'_>>,
        member: Option<Member>,
        access: Access,
    ) -> Decision {
        if who == Some(authority) {
            return Decision::Yes;
        }
        let member = member.filter(|_| who.is_some());
        let may = match (self, access) {
            (Policy::Personal, _) => false,
            (Policy::Managed { .. }, _) => return Decision::AskManagingApp,
            (Policy::Member { public_read, .. }, Access::Read) => {
                *public_read || member.is_some_and(|member| member.read)
            }
            (Policy::Member { public_write, .. }, Access::Write) => {
                who.is_some() && member.map_or(*public_write, |member| member.write)
            }
        };
        if may { Decision::Yes } else { Decision::No }
    }

    /// Whether an app may read the space, whoever it does so for, by the client
    /// id that it has proved. An app that has proved none is not on any list.
    pub fn app_may(&self, client_id: Option<&str>) -> bool {
        match self {
            Policy::Member {
                apps: Apps::Listed(listed),
                ..
            } => client_id.is_some_and(|id| listed.iter().any(|app| app == id)),
            _ => true,
        }
    }
}

/// Whether nobody but this server may write records of a collection, in any
/// repo of a space.
pub fn reserved(collection: Nsid<'_>) -> bool {
    matches!(collection.as_str(), POLICY_COLLECTION | MEMBER_COLLECTION)
}

/// The record key that a member is published under: their DID. A record key has
/// no `%`, and a DID has one only before the port of a `did:web`, which is for
/// trying things out on one machine. Such a port is written with a plain colon.
pub fn member_rkey(did: Did<'_>) -> String {
    did.as_str().replace("%3A", ":")
}

/// The DID that [`member_rkey`] made a record key of. It is not checked.
pub fn rkey_member(rkey: &str) -> String {
    let port = rkey
        .strip_prefix("did:web:")
        .and_then(|rest| rest.split_once(':'))
        .filter(|(host, port)| {
            !host.is_empty() && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
        });
    match port {
        Some((host, port)) => format!("did:web:{host}%3A{port}"),
        None => rkey.to_string(),
    }
}

/// An object with these fields, no two of which have the same name.
fn object(fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let fields = fields.into_iter();
    Value::Map(Map::from_iter(fields.map(|(k, v)| (Key::from(k), v))))
}

/// The `$type` of an object, if it has one.
fn type_of(value: &Value) -> Option<&str> {
    match value.get("$type") {
        Some(Value::Text(kind)) => Some(kind),
        _ => None,
    }
}

/// The field called `name`, which is false unless it says otherwise.
fn flag(policy: &Value, name: &str) -> Result<bool, PolicyError> {
    match policy.get(name) {
        None => Ok(false),
        Some(Value::Bool(says)) => Ok(*says),
        Some(_) => Err(PolicyError::Invalid(format!(
            "{name} must be true or false."
        ))),
    }
}

/// The apps that a policy lists.
fn apps(policy: &Value) -> Result<Apps, PolicyError> {
    let wrong = || PolicyError::Invalid("allowedApps must be a list of client IDs.".to_string());
    let listed = match policy.get("allowedApps") {
        None => return Ok(Apps::Any),
        Some(Value::Array(listed)) => listed,
        Some(_) => return Err(wrong()),
    };
    let mut len = 0;
    let app = |app: &Value| match app {
        Value::Text(app) if is_uri(app) => {
            // Each has its length before it, too.
            len += app.len() + 3;
            if len > MAX_APPS_LEN {
                return Err(PolicyError::Invalid("allowedApps is too long.".to_string()));
            }
            Ok(app.clone())
        }
        _ => Err(wrong()),
    };
    listed
        .iter()
        .map(app)
        .collect::<Result<_, _>>()
        .map(Apps::Listed)
}

/// Whether this is a URI, as the format of that name in lexicons has it.
fn is_uri(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    text.len() <= MAX_URI
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
        && !rest.is_empty()
        && !rest.starts_with('/')
        && !rest.contains(char::is_whitespace)
}

/// The app that a policy leaves it to.
fn managing_app(policy: &Value) -> Result<String, PolicyError> {
    let Some(Value::Text(app)) = policy.get("managingApp") else {
        return Err(PolicyError::Invalid(
            "managingApp must be a did#serviceId reference.".to_string(),
        ));
    };
    if !is_service(app) {
        let said: String = app.chars().take(SAID_BACK).collect();
        return Err(PolicyError::Invalid(format!(
            "managingApp must be a did#serviceId reference, got: {said}"
        )));
    }
    Ok(app.clone())
}

/// The longest URI, by the format of that name in lexicons, in bytes. A service
/// that an app is asked at is held to it too, which has no limit of its own.
const MAX_URI: usize = 8_192;

/// Whether this names a service in the document of a DID that atproto uses. A
/// `did:web` has to be a plain host name, or this machine, with a port or
/// without.
fn is_service(text: &str) -> bool {
    let Some((did, service)) = text.split_once('#') else {
        return false;
    };
    let good = if let Some(id) = did.strip_prefix("did:plc:") {
        id.len() == 24 && id.bytes().all(|b| matches!(b, b'a'..=b'z' | b'2'..=b'7'))
    } else if let Some(host) = did.strip_prefix("did:web:") {
        let here = host.strip_prefix("localhost").is_some_and(|port| {
            port.is_empty()
                || port.strip_prefix("%3A").is_some_and(|port| {
                    port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
                })
        });
        here || Handle::new(host).is_ok()
    } else {
        false
    };
    good && text.len() <= MAX_URI && !service.is_empty() && is_fragment(service)
}

/// Whether RFC 3986 lets all of this follow a `#`.
fn is_fragment(text: &str) -> bool {
    let mut bytes = text.bytes();
    let hex =
        |bytes: &mut core::str::Bytes<'_>| bytes.next().is_some_and(|b| b.is_ascii_hexdigit());
    while let Some(byte) = bytes.next() {
        let good = match byte {
            b'%' => hex(&mut bytes) && hex(&mut bytes),
            _ => byte.is_ascii_alphanumeric() || b"-._~!$&'()*+,;=:@/?".contains(&byte),
        };
        if !good {
            return false;
        }
    }
    true
}
