//! Spaces: places kept for a few, each with an account that decides who is
//! let in.
//!
//! What someone writes in a space is in a repo of theirs for that space, on
//! their own server, and the space's own account, its authority, keeps the
//! list of who writes there. So this server has two parts to play: the home
//! of the repos its accounts have in any space, and the host of the spaces
//! that are its accounts' own. The methods of both are in one table here,
//! [`METHODS`], which says what each takes and who may ask it.
//!
//! - [`writes`], [`reads`] and [`whole`] are the home's: a repo written to,
//!   and read, a [`page`] at a time or all of it. [`own`] is what an
//!   account's own apps ask besides.
//! - [`host`] and [`sync`] are the host's: a space made and looked after, and
//!   readers let in. [`managed`] asks the app that a space may leave that to.
//! - [`moving`] takes a repo or a space in from another server, or gives it.
//! - [`notify`] hears from other servers that something has changed, and
//!   [`notifier`] is the thread that tells them.
//! - [`caller`] checks what a stranger brought, a credential or a service
//!   token, and [`mac`] makes what a repo's server answers a reader with.
//! - [`identities`] says who other people are, and [`memory`] is what is
//!   remembered between requests.
//!
//! Every method goes the same way. [`call`] finds its row by the request's
//! path and copies what it needs of the head. [`admit`] refuses what can be
//! refused before the body has come, asking nobody. [`answer`] runs the
//! row's handler with the body, or with the connection to read it from, and
//! puts on the answer the headers every one of these has.
//!
//! A handler never holds the store while it waits: not for the rest of a
//! body, not for a turn to ask another server, not for that server.

mod caller;
mod host;
mod identities;
mod mac;
mod managed;
mod memory;
mod moving;
mod notifier;
mod notify;
mod own;
mod page;
mod permit;
mod reads;
mod sync;
mod whole;
mod writes;

pub(crate) use caller::ServiceToken;
pub(crate) use identities::{Unknown, identity};
pub(crate) use memory::{SpaceMemory, short};
pub(crate) use moving::{receive, rewind};
pub(crate) use notifier::{Lines, Notifier, Room};

use crate::busy::{self, to_write};
use crate::moving::{Turn, refuse};
use crate::oauth::{EXPOSED, Errand, Memory, Missing, NoTurn, Trouble, add, hold};
use crate::respond::auth::{auth_failure, authenticate};
use crate::respond::procedure::{MAX_SMALL_BODY, MAX_WRITE_BODY};
use crate::respond::{
    App, Auth, Credentials, Failure, Needs, Params, Response, failed, internal, invalid,
    not_implemented, private, refusal, writes_closed,
};
use solarpds_http::Request;
use solarpds_store::{Error, PowerState};
use solarpds_syntax::Nsid;
use std::io::Read;
use std::net::IpAddr;
use std::sync::{Mutex, MutexGuard};

/// What the methods' names begin with: the lexicons for spaces, and for the
/// ways there are of saying who may join one.
const PREFIXES: [&str; 4] = [
    "com.atproto.space.",
    "com.atproto.memberspace.",
    "com.atproto.managedspace.",
    "com.atproto.personalspace.",
];

/// The largest repo taken in from another server, in bytes. It goes to a
/// file as it comes, and is never in memory whole.
const MAX_REPO: u64 = 128 * 1024 * 1024;

/// The largest description of a space taken in, its members with it, in
/// bytes.
const MAX_META: u64 = 4 * 1024 * 1024;

/// The headers a script on another site may read of these answers, besides
/// [`EXPOSED`]: what says that a repo's own server answered. A browser hides
/// each one that is not named, and a client cannot check what it cannot see.
const PROOF: &str = "Atproto-Space-Commit, Atproto-Space-Record, Signature-Input, Signature";

/// How long someone is asked to wait when nothing better is known, in
/// seconds.
const SOON: &str = "60";

/// What a method takes besides its head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// Nothing.
    Nothing,
    /// JSON of at most this many bytes, read whole.
    Json(usize),
    /// A STAR archive of at most this many bytes, read as it comes.
    File(u64),
}

impl Takes {
    /// The type its body must say it is.
    fn content_type(self) -> Option<&'static str> {
        match self {
            Takes::Nothing => None,
            Takes::Json(_) => Some("application/json"),
            Takes::File(_) => Some("application/vnd.dasl.star"),
        }
    }
}

/// What came with a request besides its head.
pub(crate) enum Given<'a> {
    /// Nothing.
    Nothing,
    /// The whole of a JSON body.
    Json(&'a [u8]),
    /// A body still on its way. A client that waits to be told to send it is
    /// told when it is first read, so one refused before that never sends
    /// it. It ends where the body does, or fails, and then whatever the
    /// handler says is not what is answered.
    Body(&'a mut dyn Read),
}

/// Who may ask a method, as far as the head of a request can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// An account here.
    Account,
    /// An account here, for what is its own, or anyone with a credential for
    /// the space.
    Reader,
    /// Anyone with a credential for the space, and no one else.
    Credential,
    /// Another server, with a service token.
    Service,
    /// Anyone. What says who they are is in the body, and an
    /// `Authorization` header is not looked at.
    Anyone,
}

/// Who is asking.
#[derive(Debug, Clone)]
pub(crate) enum Caller {
    /// Nobody here, as far as is known. The handler checks what they brought
    /// with them.
    Stranger,
    /// An account here, by an OAuth session whose token has been checked, or
    /// by a session that brings the account here. What the person agreed to is
    /// still for the handler to look at.
    Account(Auth),
}

impl Caller {
    /// Whether it is an account here.
    pub(crate) fn is_account(&self) -> bool {
        matches!(self, Caller::Account(_))
    }

    /// The turn that a request through a door has, to be held until a long answer has been
    /// sent.
    pub(crate) fn turn(&self) -> Option<Turn> {
        match self {
            Caller::Account(auth) => auth.turn(),
            Caller::Stranger => None,
        }
    }
}

/// What answers a method.
///
/// It runs with the store free, and takes it with [`Office::app`] for as
/// long as it needs it. One that has let it go calls [`Auth::still_there`]
/// before it writes: the session may have been ended meanwhile.
pub(crate) type Handler = fn(Office<'_>, &Call, &Caller, Given<'_>) -> Result<Response, Failure>;

/// One of the methods.
pub(crate) struct Method {
    /// Whether it is a query, asked with `GET`, and not a procedure, asked
    /// with `POST`.
    pub reads: bool,
    /// What it takes.
    pub takes: Takes,
    /// Whether it is refused while writes are closed. Two that write are
    /// not: they can do part of their work without the store, and say
    /// themselves what they could not.
    pub writes: bool,
    /// Who may ask it.
    pub who: Who,
    /// Whether it makes a token that another server will read the time of.
    pub mints: bool,
    /// Whether its answer can come with a MAC, if a request asks for one in
    /// `Accept-Signature`.
    pub signs: bool,
    /// What answers it.
    pub handler: Handler,
}

impl Method {
    /// A query.
    const fn query(who: Who, handler: Handler) -> Method {
        Method {
            reads: true,
            takes: Takes::Nothing,
            writes: false,
            who,
            mints: false,
            signs: false,
            handler,
        }
    }

    /// A procedure that writes.
    const fn write(who: Who, takes: Takes, handler: Handler) -> Method {
        Method {
            reads: false,
            takes,
            writes: true,
            who,
            mints: false,
            signs: false,
            handler,
        }
    }

    /// The same, making a token.
    const fn minting(self) -> Method {
        Method {
            mints: true,
            ..self
        }
    }

    /// The same, with a MAC for who asks for one.
    const fn signing(self) -> Method {
        Method {
            signs: true,
            ..self
        }
    }

    /// The same, asked whether writes are open or not.
    const fn always(self) -> Method {
        Method {
            writes: false,
            ..self
        }
    }
}

/// Its handler is a number and says nothing.
impl std::fmt::Debug for Method {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Method")
            .field("reads", &self.reads)
            .field("takes", &self.takes)
            .field("writes", &self.writes)
            .field("who", &self.who)
            .finish_non_exhaustive()
    }
}

/// Records, in JSON.
const RECORDS: Takes = Takes::Json(MAX_WRITE_BODY);
/// Anything else in JSON. It is all a stranger may send.
const SMALL: Takes = Takes::Json(MAX_SMALL_BODY);

/// The methods. Those the lexicons have and this has not are asked of
/// others, never of a server like this one: `confirmRegistration` and
/// `notifySpaceUpdate` of whoever listens to a space, and `checkAccess` of
/// the app that manages one.
pub(crate) static METHODS: [(&str, Method); 29] = {
    use Who::{Account, Anyone, Credential, Reader, Service};
    [
        // A repo of an account here, written to.
        (
            "com.atproto.space.createRecord",
            Method::write(Account, RECORDS, writes::create_record),
        ),
        (
            "com.atproto.space.putRecord",
            Method::write(Account, RECORDS, writes::put_record),
        ),
        (
            "com.atproto.space.deleteRecord",
            Method::write(Account, SMALL, writes::delete_record),
        ),
        (
            "com.atproto.space.applyWrites",
            Method::write(Account, RECORDS, writes::apply_writes),
        ),
        (
            "com.atproto.space.clearRecords",
            Method::write(Account, SMALL, writes::clear_records),
        ),
        // The same, read.
        (
            "com.atproto.space.getRecord",
            Method::query(Reader, reads::get_record).signing(),
        ),
        (
            "com.atproto.space.listRecords",
            Method::query(Reader, reads::list_records),
        ),
        (
            "com.atproto.space.getLatestCommit",
            Method::query(Reader, reads::get_latest_commit).signing(),
        ),
        (
            "com.atproto.space.listRepoOps",
            Method::query(Reader, reads::list_repo_ops).signing(),
        ),
        (
            "com.atproto.space.getRepo",
            Method::query(Reader, whole::get_repo).signing(),
        ),
        (
            "com.atproto.space.listBlobs",
            Method::query(Reader, reads::list_blobs),
        ),
        (
            "com.atproto.space.getBlob",
            Method::query(Reader, reads::get_blob),
        ),
        (
            "com.atproto.space.listSpaces",
            Method::query(Account, own::list_spaces),
        ),
        (
            "com.atproto.space.getDelegationToken",
            Method::query(Account, own::get_delegation_token).minting(),
        ),
        // A space of an account here, looked after.
        (
            "com.atproto.space.createSpace",
            Method::write(Account, SMALL, host::create_space),
        ),
        (
            "com.atproto.space.updateSpace",
            Method::write(Account, SMALL, host::update_space),
        ),
        (
            "com.atproto.space.deleteSpace",
            Method::write(Account, SMALL, host::delete_space),
        ),
        (
            "com.atproto.space.getSpace",
            Method::query(Account, host::get_space),
        ),
        (
            "com.atproto.space.removeWriter",
            Method::write(Account, SMALL, host::remove_writer),
        ),
        (
            "com.atproto.memberspace.putMembers",
            Method::write(Account, SMALL, host::put_members),
        ),
        (
            "com.atproto.memberspace.removeMembers",
            Method::write(Account, SMALL, host::remove_members),
        ),
        (
            "com.atproto.memberspace.listMembers",
            Method::query(Account, host::list_members),
        ),
        // The same, for those who read all of it. While writes are closed a
        // reader is still given a credential, and one that wants to be told
        // of changes is asked to come back.
        (
            "com.atproto.space.authorizeSpaceSync",
            Method::write(Anyone, SMALL, sync::authorize_space_sync)
                .always()
                .minting(),
        ),
        (
            "com.atproto.space.listWriters",
            Method::query(Credential, sync::list_writers),
        ),
        // From one server to another.
        (
            "com.atproto.space.importRepo",
            Method::write(Account, Takes::File(MAX_REPO), moving::import_repo),
        ),
        (
            "com.atproto.space.importSpaceMeta",
            Method::write(Account, Takes::File(MAX_META), moving::import_space_meta),
        ),
        (
            "com.atproto.space.exportSpaceMeta",
            Method::query(Account, moving::export_space_meta),
        ),
        // Word of what has changed elsewhere. A credential that was taken
        // back is no longer honoured from the moment that is heard, whether
        // it can be written down or not.
        (
            "com.atproto.space.notifyRepoUpdate",
            Method::write(Service, SMALL, notify::repo_update),
        ),
        (
            "com.atproto.space.notifyCredentialsRevoked",
            Method::write(Service, SMALL, notify::credentials_revoked).always(),
        ),
    ]
};

/// Stands for a method that is not in [`METHODS`].
static UNKNOWN: (&str, Method) = ("", Method::query(Who::Anyone, not_here));

/// The method of this name, with its name.
fn method(name: &str) -> Option<&'static (&'static str, Method)> {
    // The tests make some up, to see what becomes of an answer of each kind
    // and who is let in.
    #[cfg(test)]
    let made_up = tests::MADE_UP.iter().chain(&caller::tests::MADE_UP);
    #[cfg(not(test))]
    let made_up = [].iter();
    METHODS.iter().chain(made_up).find(|(own, _)| *own == name)
}

/// Whether `name`, a method's, is one of those for spaces, here or not. The
/// part of it that is a domain name may be written in capitals.
pub(crate) fn is_ours(name: &str) -> bool {
    PREFIXES.iter().any(|prefix| {
        name.get(..prefix.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(prefix))
    })
}

/// What a request's head says that these need, copied out of it so that a
/// body can be read after.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// The method's name.
    pub name: &'static str,
    /// The method.
    pub method: &'static Method,
    /// Whether only the head of the answer is wanted.
    pub head_only: bool,
    /// What follows the `?`, as sent.
    pub query: Option<String>,
    /// Who it says it is from. An `Authorization` header sent more than once
    /// is all of them with commas between, which is no good as any of them.
    pub credentials: Credentials,
    /// The headers of the space's own signatures.
    pub headers: SpaceHeaders,
    /// The `Content-Type` header.
    pub content_type: Option<String>,
    /// The `Content-Encoding` header, all there are of it with commas between.
    pub content_encoding: Option<String>,
    /// Whether there is a body.
    pub has_body: bool,
    /// The network it came from, or `None` where that cannot be told.
    pub from: Option<IpAddr>,
    /// Why it is refused whoever asks: it is not here, or was asked for the
    /// wrong way.
    refused: Option<Failure>,
}

/// The headers that go with a space's credential, and ask for a MAC. Each is
/// all there are of that name with commas between, as a signature over them
/// is made, or `None` if there is none.
#[derive(Debug, Clone, Default)]
pub(crate) struct SpaceHeaders {
    /// `Atproto-Space-Audience`: which repo, or which space's host, the
    /// credential is shown to.
    pub audience: Option<String>,
    /// `Signature-Input`: what was signed.
    pub signature_input: Option<String>,
    /// `Signature`: the signature.
    pub signature: Option<String>,
    /// `Accept-Signature`: what MAC the answer is to have.
    pub accept_signature: Option<String>,
}

impl Call {
    /// What is taken besides the head.
    pub(crate) fn takes(&self) -> Takes {
        self.method.takes
    }

    /// The parameters.
    pub(crate) fn params(&self) -> Params<'_> {
        Params(self.query.as_deref().unwrap_or_default(), None)
    }
}

/// Everything a handler works with: the store, taken for a moment at a time,
/// what is remembered between requests, and whoever tells others.
#[derive(Clone, Copy)]
pub(crate) struct Office<'a> {
    /// The server, with the store.
    app: &'a Mutex<App>,
    /// What is remembered between requests, and the way to other servers.
    pub memory: &'a Memory,
    /// To be poked after a commit that someone has to be told of.
    pub notifier: &'a Notifier,
    /// Takes one of the places for long answers: see [`Office::long`].
    long: &'a dyn Fn(&App) -> bool,
}

/// The places for long answers an office has that answers nobody.
static NO_PLACES: fn(&App) -> bool = |_| false;

impl<'a> Office<'a> {
    /// An office over this server, which has no place for a long answer.
    pub(crate) fn new(
        app: &'a Mutex<App>,
        memory: &'a Memory,
        notifier: &'a Notifier,
    ) -> Office<'a> {
        Office {
            app,
            memory,
            notifier,
            long: &NO_PLACES,
        }
    }

    /// The same, with this to take a place with.
    pub(crate) fn with_places(self, long: &'a dyn Fn(&App) -> bool) -> Office<'a> {
        Office { long, ..self }
    }

    /// Where the store is, for whoever takes it more than once.
    pub(crate) fn mutex(&self) -> &'a Mutex<App> {
        self.app
    }

    /// Takes the store. Nobody else is answered until it is let go, so
    /// nothing that waits on another machine is done with it in hand. An
    /// [`Errand`] is let go of first, whose turn others wait for.
    pub(crate) fn app(&self) -> MutexGuard<'a, App> {
        hold(self.app)
    }

    /// The same for a write that comes after something else was waited for, such as a body or
    /// the directory: at a moment when no other program is writing to the store.
    pub(crate) fn app_to_write(&self) -> Result<MutexGuard<'a, App>, Error> {
        to_write(self.app, busy::REQUEST)
    }

    /// What `call` needs of other servers, with nothing asked yet.
    pub(crate) fn errand(&self, call: &Call) -> Errand<'a> {
        Errand::for_spaces(self.memory, call.from)
    }

    /// Takes one of the few places for long answers, for an answer that is
    /// about to be made and will take a while to send, such as an archive.
    /// To be asked before any of it is made: the disk and the processor's
    /// time are what the places are there to share out. It is kept until the
    /// answer has gone, and asking again is no harm.
    ///
    /// An answer of more than 2 MiB that comes from a file has to have one,
    /// and is refused, made or not, if no place is left for it by then.
    pub(crate) fn long(&self, app: &App) -> Result<(), Failure> {
        if (self.long)(app) {
            Ok(())
        } else {
            Err(no_place())
        }
    }
}

/// The refusal of a long answer when all the places for those are taken.
pub(crate) fn no_place() -> Failure {
    Failure::new(
        503,
        "ServiceUnavailable",
        "Too many repos or blobs are being sent at once; try again shortly",
    )
}

/// Whether a request is for one of the methods for spaces, and what it says.
///
/// One of [`METHODS`] is answered here whatever service an `atproto-proxy`
/// header names. For any other name that begins as theirs do, that header is
/// looked at: `known` says whether it names a service this server was given
/// the address of, and then the request is passed on there. If not, it is
/// refused here. It is not asked of the AppView, as an unknown name otherwise
/// is, and no service is looked up for it.
pub(crate) fn call(
    request: &Request<'_>,
    credentials: &Credentials,
    from: &dyn Fn() -> Option<IpAddr>,
    known: &dyn Fn(&str) -> bool,
) -> Option<Call> {
    let asked = request.path.strip_prefix("/xrpc/")?;
    // A browser's question before a script's request is answered where all
    // of those are.
    if request.method == "OPTIONS" || !is_ours(asked) {
        return None;
    }
    let found = method(asked);
    let refused = match found {
        None => {
            let named = request.header("atproto-proxy").map(str::trim);
            if Nsid::new(asked).is_ok() && named.is_some_and(known) {
                return None;
            }
            Some(not_implemented())
        }
        Some((_, method)) => {
            let right = match request.method {
                "GET" | "HEAD" => method.reads,
                "POST" => !method.reads,
                _ => false,
            };
            (!right).then(|| {
                invalid(format!(
                    "Incorrect HTTP method ({}) expected {}",
                    request.method,
                    if method.reads { "GET" } else { "POST" }
                ))
            })
        }
    };
    let (name, method) = found.unwrap_or(&UNKNOWN);
    let credentials = match (credentials, request.header_joined("authorization")) {
        (Credentials::Header(_), Some(all)) => Credentials::Header(all),
        _ => credentials.clone(),
    };
    Some(Call {
        name,
        method,
        head_only: request.method == "HEAD",
        query: request.query.map(str::to_owned),
        credentials,
        headers: SpaceHeaders {
            audience: request.header_joined("atproto-space-audience"),
            signature_input: request.header_joined("signature-input"),
            signature: request.header_joined("signature"),
            accept_signature: request.header_joined("accept-signature"),
        },
        content_type: request.header("content-type").map(str::to_owned),
        content_encoding: request.header_joined("content-encoding"),
        has_body: request.has_body(),
        from: from(),
        refused,
    })
}

/// Says who is asking, or refuses what can be refused before the body has
/// come: a method that is not here, a write while writes are closed, a token
/// that is no good, and a body of the wrong kind.
///
/// Nobody else is asked anything here. What a stranger brings, a credential
/// or a service token, is for the handler to check, once the body has come,
/// so that a request has one errand and waits for one turn.
pub(crate) fn admit(office: Office<'_>, call: &Call) -> Result<Caller, Box<Response>> {
    let admitted = admitted(&office.app(), call);
    let admitted = admitted.and_then(|caller| {
        let body = right_body(call).or_else(|why| match call.method.who {
            // What is wrong with their token comes first, as it does for
            // everybody else.
            Who::Service => caller::is_notice(office, call).and(Err(why)),
            _ => Err(why),
        });
        body.map_err(|failure| Box::new(failed(&failure)))?;
        Ok(caller)
    });
    admitted.map_err(|mut refused| {
        dress(call.name, &mut refused);
        refused
    })
}

/// [`admit`], but for the kind of body and for the headers of a refusal.
fn admitted(app: &App, call: &Call) -> Result<Caller, Box<Response>> {
    let failed = |failure: &Failure| Box::new(failed(failure));
    if let Some(refused) = &call.refused {
        refuse(app, &call.credentials, call.name).map_err(|failure| failed(&failure))?;
        return Err(failed(refused));
    }
    if call.method.writes
        && let Some(refused) = writes_closed(app, call.name)
    {
        return Err(Box::new(refused));
    }
    let caller = caller(app, call).map_err(|failure| failed(&failure))?;
    if (call.method.mints || !caller.is_account())
        && let Some(refused) = clock_is_doubted(app)
    {
        return Err(Box::new(refused));
    }
    Ok(caller)
}

/// Who is asking, by the token they brought.
fn caller(app: &App, call: &Call) -> Result<Caller, Failure> {
    let scheme = match &call.credentials {
        Credentials::Header(header) => header.split(' ').next().unwrap_or_default(),
        _ => "",
    };
    let credential = scheme.eq_ignore_ascii_case("atproto-space-credential");
    match call.method.who {
        Who::Anyone => return Ok(Caller::Stranger),
        Who::Reader | Who::Credential if credential => return Ok(Caller::Stranger),
        Who::Account | Who::Reader => {}
        // An app password is told that it is one here too. Whatever else is
        // brought is for the handler, or is not what this takes.
        Who::Service | Who::Credential => {
            refuse(app, &call.credentials, call.name)?;
            let session = match &call.credentials {
                Credentials::Header(_) => {
                    authenticate(app, call.name, &call.credentials, Needs::Access)
                }
                _ => Ok(None),
            };
            if let Ok(Some(_)) = session {
                return Err(app_password());
            }
            if call.method.who == Who::Service {
                return Ok(Caller::Stranger);
            }
            return Err(auth_failure(401, "MissingJwt", "missing space credential"));
        }
    }
    let auth = authenticate(app, call.name, &call.credentials, Needs::Access)?
        .ok_or_else(|| internal("a token was checked and gave no one"))?;
    // One that moves the account may ask what its table has, which has been looked at.
    if auth.is_oauth() || auth.moving().is_some() {
        Ok(Caller::Account(auth))
    } else {
        Err(app_password())
    }
}

/// The refusal of an app password, on every one of these methods. It was
/// made for an app that reads and writes what is public, and whoever made it
/// was not told that it would open this.
fn app_password() -> Failure {
    auth_failure(400, "InvalidToken", "Bad token scope")
}

/// The refusal of whatever goes by the time of a token, made here or
/// brought, while the clock may still be hours behind: a board that lost its
/// power has no other until the network tells it.
fn clock_is_doubted(app: &App) -> Option<Response> {
    let power = app.store().power().ok()?;
    if power.state != PowerState::Waking {
        return None;
    }
    let mut response = refusal(
        503,
        "ServiceUnavailable",
        "The server is waking, and makes and checks no tokens for spaces until it knows the time",
    );
    if let Some(wait) = power.retry_after {
        let wait = wait.to_string().into();
        response.headers.push(("retry-after", wait));
    }
    Some(response)
}

/// Checks that there is a body if the method takes one, and that it says it
/// is what the method takes, in the reference's words. One that is packed is
/// not unpacked here: a few kilobytes of it could come to gigabytes.
fn right_body(call: &Call) -> Result<(), Failure> {
    let Some(wanted) = call.method.takes.content_type() else {
        return Ok(());
    };
    if !call.has_body {
        return Err(invalid("A request body is expected but none was provided"));
    }
    let Some(given) = &call.content_type else {
        return Err(invalid(
            "Request encoding (Content-Type) required but not provided",
        ));
    };
    let kind = given.split(';').next().unwrap_or_default().trim();
    if !kind.eq_ignore_ascii_case(wanted) {
        return Err(invalid(format!(
            "Wrong request encoding (Content-Type): {kind}"
        )));
    }
    let how = call.content_encoding.as_deref().unwrap_or_default();
    let mut packed = how.split(',').map(str::trim);
    let plain = |how: &&str| how.is_empty() || how.eq_ignore_ascii_case("identity");
    match packed.find(|how| !plain(how)) {
        None => Ok(()),
        Some(how) => Err(Failure::new(
            415,
            "UnsupportedMediaTypeError",
            format!("unsupported content encoding \"{how}\""),
        )),
    }
}

/// Answers a request that [`admit`] let in.
pub(crate) fn answer(
    office: Office<'_>,
    call: &Call,
    caller: &Caller,
    given: Given<'_>,
) -> Response {
    let answer = (call.method.handler)(office, call, caller, given);
    let mut response = answer.unwrap_or_else(|failure| failed(&failure));
    dress(call.name, &mut response);
    response
}

/// Puts on an answer about the method `name`, a refusal or not, what every
/// one of these has: word to whatever is on the way that it is for whoever
/// asked and nobody else, leave for a page's script to read the headers a
/// client goes by, and, on one that says to come back, when.
pub(crate) fn dress(name: &str, response: &mut Response) {
    private(response);
    let headers = &mut response.headers;
    if method(name).is_some_and(|(_, method)| method.signs) {
        add(headers, "vary", "Accept-Signature");
    }
    add(headers, "access-control-expose-headers", EXPOSED);
    add(headers, "access-control-expose-headers", PROOF);
    if matches!(response.status, 429 | 503)
        && !headers.iter().any(|(there, _)| *there == "retry-after")
    {
        headers.push(("retry-after", SOON.into()));
    }
}

/// A refusal of the listener's own, of a request for one of these.
pub(crate) fn dressed(call: &Call, mut response: Response) -> Response {
    dress(call.name, &mut response);
    response
}

/// The refusal of a request that needed something of another server which did
/// not come and may yet, if that is why. It is never one that a client takes
/// for the last word: a server drops a notice that is refused with 400, and a
/// reader throws away a credential that is refused with 401.
///
/// `None` if asking again would change nothing, which is for the handler to
/// find words for.
pub(crate) fn passing(why: &Missing) -> Option<Failure> {
    let unavailable = |why: &'static str| Failure::new(503, "ServiceUnavailable", why);
    match why {
        Missing::NoTurn(NoTurn::Busy) => Some(unavailable(
            "too much is being asked of other servers: try again soon",
        )),
        Missing::NoTurn(NoTurn::TooOften) => Some(Failure::new(
            429,
            "RateLimitExceeded",
            "too much has been asked for you, or for others at your network: try again in a few \
             minutes",
        )),
        Missing::Theirs(Trouble::Unreachable(_)) => Some(unavailable(
            "a server this has to ask could not be reached: try again soon",
        )),
        Missing::Theirs(Trouble::Status(status)) if may_pass(*status) => Some(unavailable(
            "a server this has to ask could not answer: try again soon",
        )),
        Missing::Theirs(_) => None,
    }
}

/// Whether what a server answered with this status may be answered
/// otherwise in a while, with nothing changed on this side.
pub(crate) fn may_pass(status: u16) -> bool {
    matches!(status, 408 | 425 | 429 | 500 | 502..=599)
}

/// Answers a method that is not here.
fn not_here(_: Office<'_>, _: &Call, _: &Caller, _: Given<'_>) -> Result<Response, Failure> {
    Err(not_implemented())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod review31_reader_stale_key;

#[cfg(test)]
mod doors_tests;

#[cfg(test)]
mod review32_leaks_forged;

#[cfg(test)]
mod review32_leaks_answers;

#[cfg(test)]
mod review32_leaks_taken_back;

#[cfg(test)]
mod review32_leaks_new_key;

#[cfg(test)]
mod review32_leaks_apps;

#[cfg(test)]
mod review32_leaks_room;

#[cfg(test)]
mod review32_leaks_asked;

#[cfg(test)]
mod review33_turns_counts;
