//! Moving an account over the network: who may ask for what, and for how long.
//!
//! Nothing of this answers anybody unless the owner has opened a door at the machine,
//! for one account, one way and a time: see [`solarpds_store::Door`]. A tool signs in at
//! it with the pass that `solarpds let-in` or `let-out` printed, and has a session that
//! may do what is in [`TABLE`] and nothing else. An app password and an app that somebody
//! signed in to with OAuth never may what is only there, whatever they were let do: they
//! are told what to do at the machine instead, as if there were no such method.
//!
//! There are no rows for these sessions. Their tokens are signed, with a secret that signs
//! nothing else, and carry the door's id and which way it leads. Those are held against
//! the door's row for each request, and once more when a body has come. So whoever closes
//! the door has ended them all.
//!
//! What only a move asks is answered in [`coming`] and [`going`]. [`asking`] is how both
//! go on with what a DID says.

mod asking;
mod coming;
mod going;

use crate::identity::Answers;
use crate::oauth::{hold, unix_micros, unix_secs};
use crate::respond::auth::bearer;
use crate::respond::procedure::{deactivated, json_body, text, turn_to_read};
use crate::respond::{
    App, Auth, Body, Credentials, Failure, Grant, Needs, Params, Response, auth_failure, failed,
    field, internal, invalid, log, not_here, procedure, writes_closed,
};
use crate::space::{Given, Office};
use solarpds_drisl::{Value, from_json};
use solarpds_http::Request;
use solarpds_repo::token;
use solarpds_store::{Account, Door, DoorId, Error, Intake};
use std::io::ErrorKind;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub(crate) use asking::settling_in;
pub(crate) use coming::has_repo;
pub(crate) use going::may_have_token;

/// Which way a door leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// An account comes here.
    In,
    /// An account goes to another server.
    Out,
}

impl Way {
    /// The way that a door leads.
    fn of(door: &Door) -> Way {
        if door.is_out() { Way::Out } else { Way::In }
    }

    /// What a token says of it.
    fn word(self) -> &'static str {
        match self {
            Way::In => "in",
            Way::Out => "out",
        }
    }
}

/// How long something may be asked through a door in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Until {
    /// For as long as the door is open.
    Closed,
    /// Until the account is active here, and for an hour after that: `move-out` compares
    /// the spaces at both servers once more before it lets go of its own.
    HourAfter,
    /// Until the account is active here.
    Active,
}

/// What a method that only a move asks takes besides its head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Takes {
    /// Nothing: it is a query, asked with `GET`.
    Nothing,
    /// JSON, or no body at all.
    Json,
    /// JSON of somebody who has no session yet. The pass is in it.
    Stranger,
    /// A repo as a CAR file, which may take its time and gives its place to nobody.
    Car,
}

impl Takes {
    /// The largest body, in bytes.
    pub(crate) fn most(self) -> u64 {
        match self {
            Takes::Nothing => 0,
            Takes::Json | Takes::Stranger => procedure::MAX_SMALL_BODY as u64,
            Takes::Car => MAX_REPO,
        }
    }
}

/// The largest repo that is taken in, in bytes: 1 GiB. It never is in memory whole.
const MAX_REPO: u64 = 1024 * 1024 * 1024;

/// What answers a method that only a move asks.
///
/// It runs with the store free, takes it with [`Office::app`] for as long as it needs
/// it, and reads its body itself, with [`json`] or a piece at a time. One that has let
/// the store go, to read a body or to ask the directory, calls [`door`] before it writes.
/// There is a session with every method but `createAccount`.
type Handler = fn(Office<'_>, &Call, Option<&Auth>, Given<'_>) -> Result<Response, Failure>;

/// One of the methods that a session of the move may ask.
pub(crate) struct Line {
    /// Its name.
    pub name: &'static str,
    /// Until when it may be asked through a door in, if it may.
    into: Option<Until>,
    /// Whether it may be asked through a door out.
    out: bool,
    /// What it takes and what answers it, if nobody but a move asks it. Any other is
    /// answered where it is for everybody.
    own: Option<(Takes, Handler)>,
}

impl Line {
    /// One that is answered where it is for everybody.
    const fn of(name: &'static str, into: Option<Until>, out: bool) -> Line {
        Line {
            name,
            into,
            out,
            own: None,
        }
    }

    /// One that nobody but a move asks.
    const fn by(self, takes: Takes, handler: Handler) -> Line {
        Line {
            own: Some((takes, handler)),
            ..self
        }
    }

    /// Whether it may be asked through this door at this moment.
    fn lets(&self, app: &App, account: &Account, door: &Door) -> Result<bool, Failure> {
        if door.is_out() {
            return Ok(self.out);
        }
        let hour = match self.into {
            None => return Ok(false),
            Some(Until::Closed) => return Ok(true),
            Some(Until::HourAfter) => solarpds_store::SPACES_AFTER_MICROS,
            Some(Until::Active) => 0,
        };
        if app.store().account_status(account)?.is_some() {
            return Ok(true);
        }
        let since = door.active.unwrap_or(0);
        Ok(app.store().latest_time(unix_micros())? < since.saturating_add(hour))
    }
}

/// Its handler is a number and says nothing.
impl std::fmt::Debug for Line {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name)
    }
}

/// What a tool asks at the old server when it is done.
const DEACTIVATE: &str = "com.atproto.server.deactivateAccount";

/// All that a session of the move may ask, which is what this server does for one. What
/// is not here is refused: whatever writes a record, passwords, OAuth, a token to be let
/// into a space with, the end of a space, and passing anything on. A method that is
/// answered to everybody does not look at who asks, and so is not here either.
pub(crate) static TABLE: [Line; 28] = {
    use Takes::{Car, Json, Nothing, Stranger};
    use Until::{Active, Closed, HourAfter};
    [
        // The public ones that look at a token: the account's own repo, active or not.
        Line::of("com.atproto.sync.getRepo", Some(Closed), true),
        Line::of("com.atproto.sync.getRecord", Some(Closed), true),
        Line::of("com.atproto.sync.getLatestCommit", Some(Closed), true),
        Line::of("com.atproto.sync.getBlob", Some(Closed), true),
        Line::of("com.atproto.sync.listBlobs", Some(Closed), true),
        // The session itself.
        Line::of("com.atproto.server.getSession", Some(Closed), true),
        Line::of("com.atproto.server.refreshSession", Some(Closed), true),
        Line::of("com.atproto.server.deleteSession", Some(Closed), true),
        // In, and how it stands.
        Line::of("com.atproto.server.createAccount", Some(Active), false)
            .by(Stranger, coming::create_account),
        Line::of("com.atproto.repo.importRepo", Some(Active), false).by(Car, coming::import_repo),
        Line::of("com.atproto.repo.listMissingBlobs", Some(Closed), false)
            .by(Nothing, coming::list_missing_blobs),
        Line::of("com.atproto.repo.uploadBlob", Some(Closed), false),
        Line::of("com.atproto.server.checkAccountStatus", Some(Closed), true)
            .by(Nothing, coming::check_account_status),
        Line::of("com.atproto.server.activateAccount", Some(Closed), false)
            .by(Json, coming::activate_account),
        Line::of(procedure::GET_PREFERENCES, Some(Active), true),
        Line::of(procedure::PUT_PREFERENCES, Some(Active), false),
        // The identity.
        Line::of(
            "com.atproto.identity.getRecommendedDidCredentials",
            Some(Active),
            true,
        )
        .by(Nothing, recommended),
        Line::of(
            "com.atproto.identity.submitPlcOperation",
            Some(Closed),
            false,
        )
        .by(Json, coming::submit_plc_operation),
        // Spaces: brought here, and looked at by the server that they came from.
        Line::of("com.atproto.space.importSpaceMeta", Some(Active), false),
        Line::of("com.atproto.space.importRepo", Some(Active), false),
        Line::of("com.atproto.space.listSpaces", Some(HourAfter), false),
        Line::of("com.atproto.space.getLatestCommit", Some(HourAfter), false),
        Line::of("com.atproto.space.exportSpaceMeta", Some(HourAfter), false),
        Line::of("com.atproto.space.getRepo", Some(HourAfter), false),
        // Out.
        Line::of("com.atproto.server.getServiceAuth", None, true),
        Line::of(
            "com.atproto.identity.requestPlcOperationSignature",
            None,
            true,
        )
        .by(Json, going::request_plc_operation_signature),
        Line::of("com.atproto.identity.signPlcOperation", None, true)
            .by(Json, going::sign_plc_operation),
        Line::of(DEACTIVATE, None, true).by(Json, going::deactivate_account),
    ]
};

/// Stands for a method that is not in [`TABLE`].
static NOT_THERE: Line = Line::of("", None, false);

/// The line of a method.
fn line(nsid: &str) -> &'static Line {
    TABLE
        .iter()
        .find(|line| line.name == nsid)
        .unwrap_or(&NOT_THERE)
}

/// What becomes of an account's keys at a door: what this server puts in its DID on the
/// way in, and what it is there on the way out.
fn recommended(
    office: Office<'_>,
    call: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Result<Response, Failure> {
    match auth.and_then(Auth::moving) {
        Some((Way::Out, _)) => going::recommended(office, call, auth, given),
        _ => coming::recommended(office, call, auth, given),
    }
}

/// The types of the tokens given out here. No other check takes one for its own: they are
/// words that nothing else uses, and [`Doors::secret`] signs nothing else.
pub(crate) const KINDS: [&str; 2] = ["move+jwt", "move-refresh+jwt"];

/// What is remembered of doors between requests.
#[derive(Debug)]
pub(crate) struct Doors {
    /// What the tokens of these sessions are signed with.
    secret: [u8; 32],
    /// The door of each request that is being answered.
    turns: Mutex<Vec<DoorId>>,
    /// What the PLC directory said last.
    asked: Answers,
    /// What was written to the log a moment ago, of which door, and when.
    said: Mutex<Vec<(DoorId, &'static str, Instant)>>,
}

/// How long something that a tool can ask for as often as it likes is not written to the log
/// again. That is on the SD card.
const SAID: Duration = Duration::from_secs(10);

/// How many requests of one door are answered at once. One tool needs no more, and
/// whoever got hold of a pass is not to have every place.
const MOST_TURNS: usize = 2;

/// In how many seconds a request that got no turn is to come back.
const SOON: u64 = 2;

impl Doors {
    /// With nobody at any of them.
    pub(crate) const fn new(secret: [u8; 32]) -> Doors {
        Doors {
            secret,
            turns: Mutex::new(Vec::new()),
            asked: Answers::new(),
            said: Mutex::new(Vec::new()),
        }
    }

    /// Whether something of this sort is to be written to the log of a door: not if it was
    /// a moment ago.
    fn is_news(&self, door: &DoorId, what: &'static str) -> bool {
        let mut said = hold(&self.said);
        said.retain(|(.., at)| at.elapsed() < SAID);
        let is_news = !said.iter().any(|(id, sort, _)| (id, *sort) == (door, what));
        if is_news {
            said.push((*door, what, Instant::now()));
        }
        is_news
    }

    /// One of the turns of a door, or word that it has to be waited for.
    fn turn(self: &Arc<Self>, door: DoorId) -> Result<Turn, Failure> {
        let mut turns = hold(&self.turns);
        if turns.iter().filter(|held| **held == door).count() >= MOST_TURNS {
            return Err(Failure::new(
                503,
                "ServiceUnavailable",
                "Two requests of this move are being answered already: try again shortly",
            )
            .after(SOON));
        }
        turns.push(door);
        Ok(Turn(Arc::new(Held {
            doors: self.clone(),
            door,
        })))
    }
}

/// The turn of a door for as long as an answer is sent. For one that is ready whole, or of
/// which only the head is wanted, there is none: nothing is read for it any more, and a tool that has it asks for the next thing
/// before it is known here that the last byte has come.
pub(crate) fn while_sent(turn: Option<Turn>, response: &Response) -> Option<Turn> {
    turn.filter(|_| !matches!(response.body, Body::Bytes(_) | Body::Length(_)))
}

/// One of the turns of a door, until the last copy of it is dropped.
#[derive(Debug, Clone)]
pub(crate) struct Turn(#[expect(dead_code, reason = "it is there to be dropped")] Arc<Held>);

/// What a [`Turn`] holds.
#[derive(Debug)]
struct Held {
    /// Where it is counted.
    doors: Arc<Doors>,
    /// The door.
    door: DoorId,
}

impl Drop for Held {
    fn drop(&mut self) {
        let mut turns = hold(&self.doors.turns);
        if let Some(at) = turns.iter().position(|held| *held == self.door) {
            turns.swap_remove(at);
        }
        if turns.is_empty() {
            *turns = Vec::new();
        }
    }
}

/// The name of a door in the log.
fn name(door: &DoorId) -> String {
    format!("{:032x}", u128::from_be_bytes(*door))
}

/// The refusal of whatever a session of the move may not ask. Never 401, on which a tool
/// signs in again, nor 501, on which it thinks that the server is too old.
pub(crate) fn not_for_a_move() -> Failure {
    auth_failure(
        403,
        "Forbidden",
        "This session is for moving the account, and may not ask this, or not any more",
    )
}

/// The refusal of a token that is no good.
fn bad_token() -> Failure {
    auth_failure(400, "InvalidToken", "Token could not be verified")
}

/// The session of the move that a request is from, if its token is one. `None` for any
/// other kind of token, good or not.
///
/// Refused if the door is closed or over, if it does not let anybody ask `nsid` at this
/// moment, and if it has as many requests as it may.
pub(crate) fn session(
    app: &App,
    credentials: &Credentials,
    nsid: &str,
    needs: Needs,
) -> Result<Option<Auth>, Failure> {
    let Credentials::Header(header) = credentials else {
        return Ok(None);
    };
    let doors = &app.doors;
    let Some(Ok((kind, claims))) = bearer(header).map(|it| token::verify(it, &doors.secret)) else {
        return Ok(None);
    };
    let [access, refresh] = KINDS;
    let wanted = match needs {
        Needs::Nothing | Needs::Access | Needs::AccessOrService => access,
        Needs::Refresh | Needs::RefreshAnyAge => refresh,
    };
    let claims = from_json(&claims).map_err(|_| bad_token())?;
    if kind != wanted || text(&claims, "aud") != Some(app.did()) {
        return Err(bad_token());
    }
    let way = [Way::In, Way::Out]
        .into_iter()
        .find(|way| text(&claims, "way") == Some(way.word()));
    let id = text(&claims, "door").and_then(token::from_base64url);
    let id = id.and_then(|id| DoorId::try_from(id).ok());
    let (Some(way), Some(id), Some(did)) = (way, id, text(&claims, "sub")) else {
        return Err(bad_token());
    };
    let account = app.store().account(did)?.ok_or_else(bad_token)?;
    let line = line(nsid);
    match stands(app, &account, (way, &id), line) {
        // Somebody else found out that the account has left, which closed the door. What the
        // tool asks for is so, and an error would have it say that the move failed.
        Err(_)
            if way == Way::Out
                && line.name == DEACTIVATE
                && app.store().account_status(&account)?.is_some() => {}
        door => drop(door?),
    }
    let turn = doors.turn(id)?;
    let grant = Grant::Moving {
        way,
        door: id,
        line,
        turn,
    };
    Ok(Some(Auth { account, grant }))
}

/// Refuses a request that is a session of the move's and may not be asked by one. Anyone
/// else goes by, to hear what is said to everybody.
pub(crate) fn refuse(app: &App, credentials: &Credentials, nsid: &str) -> Result<(), Failure> {
    session(app, credentials, nsid, Needs::Access).map(drop)
}

/// The door that a session came through, if it still is open and still lets it ask what
/// it asks.
pub(crate) fn stands(
    app: &App,
    account: &Account,
    (way, id): (Way, &DoorId),
    line: &Line,
) -> Result<Box<Door>, Failure> {
    let door = app.store().door(&account.did, unix_micros())?;
    let door = door.filter(|door| door.id == *id && Way::of(door) == way);
    let door = door.ok_or_else(|| {
        auth_failure(
            400,
            "InvalidToken",
            "The door that this session came through is closed",
        )
    })?;
    if line.lets(app, account, &door)? {
        Ok(door)
    } else {
        Err(not_for_a_move())
    }
}

/// Signs somebody in at the door of a DID with its pass. `None` if that is not its pass,
/// or there is no door.
///
/// From the first time at a door out on, nothing is written to the account.
pub(crate) fn sign_in(app: &App, did: &str, pass: &str) -> Result<Option<Box<Door>>, Failure> {
    let Some((door, first)) = app.store().enter_door(did, pass, unix_micros())? else {
        return Ok(None);
    };
    if first {
        let way = Way::of(&door).word();
        log(format_args!(
            "door {} ({way}) of {did}: somebody signed in with its pass, for the first time",
            name(&door.id)
        ));
    }
    Ok(Some(door))
}

/// The two tokens of a session at a door, the one it asks with first. Both last as long as
/// the door: there are tools that cannot refresh a session.
pub(crate) fn tokens(app: &App, did: &str, door: &Door) -> Result<(String, String), Failure> {
    // How long it lasts is for a client to read. Here the row says it.
    let end = door.end / 1_000_000;
    let mut claims = format!("{{\"iat\":{},\"exp\":{end},", unix_secs()).into_bytes();
    let door_id = token::base64url(&door.id);
    let all = [
        ("sub", did),
        ("aud", app.did()),
        ("door", &door_id),
        ("way", Way::of(door).word()),
    ];
    for (i, (name, value)) in all.into_iter().enumerate() {
        if i > 0 {
            claims.push(b',');
        }
        field(&mut claims, name, value);
    }
    claims.push(b'}');
    let sign = |kind| {
        token::sign(kind, &claims, &app.doors.secret)
            .ok_or_else(|| internal("a token could not be signed"))
    };
    let [access, refresh] = KINDS;
    Ok((sign(access)?, sign(refresh)?))
}

/// The door that a session came through, for a handler that has the store, or has it
/// again. It is refused as at the head of the request, if that is so by now.
pub(crate) fn door(app: &App, auth: &Auth) -> Result<Option<Box<Door>>, Failure> {
    match &auth.grant {
        Grant::Moving {
            way, door, line, ..
        } => stands(app, &auth.account, (*way, door), line).map(Some),
        Grant::AppPassword { .. } | Grant::Oauth { .. } | Grant::Refresh { .. } => Ok(None),
    }
}

/// Counts what is about to be kept of what came through a door, before it is. Nothing
/// is counted that came another way.
pub(crate) fn takes(app: &App, auth: &Auth, bytes: u64) -> Result<(), Failure> {
    if let Some((_, door)) = auth.moving() {
        app.store()
            .door_takes(&auth.account.did, door, bytes, unix_micros())?;
    }
    Ok(())
}

/// What the smallest file takes of a disk, in bytes, on nearly every file system.
const SMALLEST_FILE: u64 = 4096;

/// Checks a blob that has come through a door, before it is kept, and counts it, but for one
/// that is here already: a move that is run again brings all of them once more. An
/// account that is active here has what its owner writes: it gets what a record names, and
/// nothing else.
pub(crate) fn takes_blob(app: &App, auth: &Auth, intake: &Intake) -> Result<(), Failure> {
    if auth.moving().is_none() {
        return Ok(());
    }
    let store = app.store();
    if store.account_status(&auth.account)?.is_none() {
        let cid = intake.cid().ok_or_else(not_for_a_move)?;
        if !store.blob_needed(&auth.account, cid)? {
            return Err(not_for_a_move());
        }
    }
    if intake.is_here() {
        return Ok(());
    }
    takes(app, auth, intake.size().max(SMALLEST_FILE))
}

/// How many blobs the records of an account name that are not here. It may take seconds, as
/// a repo that somebody brings can name millions. So they are counted over a connection of its
/// own, and everybody else is answered meanwhile.
fn missing_blobs(office: Office<'_>, account: &Account) -> Result<usize, Error> {
    let store = office.app().store().another()?;
    store.missing_blob_count(account)
}

/// Refuses anything in the name of an account that an operation which names another
/// server is on its way for: a token of this server's would be good there until it
/// lands.
pub(crate) fn not_leaving(app: &App, account: &Account) -> Result<(), Failure> {
    let store = app.store();
    // The operation made it inactive, so an active one needs no second look.
    if store.account_status(account)?.is_some() && store.is_leaving(&account.did)? {
        return Err(deactivated());
    }
    Ok(())
}

/// A request for something that only a move asks.
#[derive(Debug, Clone)]
pub(crate) struct Call {
    /// Its line of the table.
    line: &'static Line,
    /// What it takes.
    pub takes: Takes,
    /// What answers it.
    handler: Handler,
    /// What follows the `?`, as sent.
    query: Option<String>,
    /// Who it says it is from.
    pub credentials: Credentials,
    /// Whether it was asked with the HTTP method that it is asked with.
    is_right: bool,
}

impl Call {
    /// The parameters.
    pub(crate) fn params(&self) -> Params<'_> {
        Params(self.query.as_deref().unwrap_or_default(), None)
    }

    /// The refusal of whoever has no business here: what everybody hears who asks this
    /// server for one of these.
    pub(crate) fn not_here(&self) -> Failure {
        not_here(self.line.name, &self.credentials)
    }
}

/// Whether a request is for something that only a move asks, and what it says.
pub(crate) fn call(request: &Request<'_>, credentials: &Credentials) -> Option<Call> {
    let line = line(request.path.strip_prefix("/xrpc/")?);
    let (takes, handler) = line.own.filter(|_| request.method != "OPTIONS")?;
    let is_right = match request.method {
        "GET" | "HEAD" => takes == Takes::Nothing,
        method => method == "POST" && takes != Takes::Nothing,
    };
    Some(Call {
        line,
        takes,
        handler,
        query: request.query.map(str::to_owned),
        credentials: credentials.clone(),
        is_right,
    })
}

/// Says who is asking, before anything of a body is read, or refuses.
///
/// Whoever has no session of the move is told that there is no such method here, whatever
/// else they have. So is whoever brings an account while no door in is open. While one
/// is, they are let send what they have, in which the pass has to be.
pub(crate) fn admit(office: Office<'_>, call: &Call) -> Result<Option<Auth>, Box<Response>> {
    let app = &*office.app();
    let auth = if call.takes == Takes::Stranger {
        is_any_open(app).and_then(|open| open.then_some(None).ok_or_else(|| call.not_here()))
    } else {
        session(app, &call.credentials, call.line.name, Needs::Access)
            .and_then(|auth| auth.map(Some).ok_or_else(|| call.not_here()))
    };
    let auth = auth.map_err(|failure| Box::new(failed(&failure)))?;
    if !call.is_right {
        return Err(Box::new(failed(&invalid("Incorrect HTTP method"))));
    }
    if call.takes != Takes::Nothing
        && let Some(refused) = writes_closed(app, call.line.name)
    {
        return Err(Box::new(refused));
    }
    Ok(auth)
}

/// Whether a door in is open for anybody.
fn is_any_open(app: &App) -> Result<bool, Failure> {
    let time = app.store().latest_time(unix_micros())?;
    let doors = app.store().doors()?;
    Ok(doors
        .iter()
        .filter_map(|(_, door)| door.as_ref())
        .any(|door| !door.is_out() && door.is_open(time)))
}

/// Answers a request that [`admit`] let in.
pub(crate) fn answer(
    office: Office<'_>,
    call: &Call,
    auth: Option<&Auth>,
    given: Given<'_>,
) -> Response {
    (call.handler)(office, call, auth, given).unwrap_or_else(|failure| {
        // Writes may have been closed since [`admit`]: when to come back is said as there.
        let closed = (failure.status == 503).then(|| writes_closed(&office.app(), call.line.name));
        closed.flatten().unwrap_or_else(|| failed(&failure))
    })
}

/// The whole of a body that is JSON, an object, with the turn that it was read in. The
/// listener has seen to it that there is not too much of it.
///
/// While a door in is open anybody may send one. In memory it can be fifty times as large,
/// and there may be as many as there are connections, each waiting for the store. So
/// whoever asks for it keeps the turn until they know that it comes from somebody with the
/// pass, and has let go of it before the turn if not. The turn is not to be kept while
/// another server is asked.
fn json(given: Given<'_>) -> Result<(MutexGuard<'static, ()>, Value), Failure> {
    let mut bytes = Vec::new();
    match given {
        Given::Nothing => {}
        Given::Json(all) => bytes.extend_from_slice(all),
        Given::Body(body) => {
            let mut piece = [0u8; 4096];
            loop {
                match body.read(&mut piece) {
                    Ok(0) => break,
                    Ok(n) => bytes.extend_from_slice(piece.get(..n).unwrap_or_default()),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    // Whoever sent it has gone, or sent too much: the listener knows.
                    Err(_) => return Err(invalid("The body did not come whole")),
                }
            }
        }
    }
    let turn = turn_to_read();
    let body = json_body(&bytes)?;
    Ok((turn, body))
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
#[path = "moving_tests.rs"]
mod tests;
