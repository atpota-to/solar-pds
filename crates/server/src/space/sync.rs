//! Letting readers in: whoever keeps a copy of a space shows its authority
//! that someone in it has sent them, and is given a credential that every
//! server with a repo of the space takes.
//!
//! Anyone may ask, so what is said is as little as can be. First all that a
//! request claims is checked: for whom it asks, by a delegation token, and
//! which app it is, by an attestation. Only then is the space looked at. An
//! account that may not read it, a space that is another's alone and one that
//! was never there get one answer, after the same look-ups. The one thing that
//! is said before is that a space has been deleted, which whoever kept a copy
//! has to learn even if nobody will speak for them any more. Of a space that
//! was for its authority alone it is said to nobody else.
//!
//! A policy can leave it to an app who may read, and a reader can ask to be
//! told of what changes at an address of its own. Both are asked with the
//! store let go, and either can take a while. So what they said is noted, and
//! the space is looked at again from the start, until nothing is left to ask:
//! a credential is only ever given by the policy there is at that moment.

use super::caller::{available, host_reader, no_space, one_at_a_time, unused};
use super::host::{json, reference, space, spaces_off, text};
use super::identities::{Unsigned, origin, signed};
use super::managed::{self, Access as Said};
use super::memory::{Single, Used, short};
use super::page::PAGE_BYTES;
use super::{Call, Caller, Given, Office, passing};
use crate::oauth::clients::{self, SURE_MS};
use crate::oauth::{Ask, Errand, Fault, Missing, NoTurn, Trouble, gate, hold, random};
use crate::respond::procedure::{json_body, new_token_id};
use crate::respond::{
    App, Failure, JSON, Response, field, internal, invalid, log, named, with, writes_closed,
};
use solarpds_drisl::{Key, Map, Value, from_json};
use solarpds_lexicon::formats;
use solarpds_oauth::assertion::{AssertionError, Attested, check_attestation, read_attestation};
use solarpds_repo::{Curve, PublicKey};
use solarpds_space::{Access, CREDENTIAL_SECS, Decision, Kind, Policy, Token, credential_claims};
use solarpds_store::Error;
use solarpds_store::space::{Bound, Hosted, Listener, SpaceError, Writer};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::borrow::Cow;
use std::time::Duration;

/// The method by which an address is asked whether it wants to be told.
const CONFIRM: &str = "com.atproto.space.confirmRegistration";

/// How long it has to answer, as long as the reference gives it.
const PATIENCE: Duration = Duration::from_secs(10);

/// The longest secret a reader may give for its registration, in bytes, by the
/// lexicon.
const MAX_SECRET: usize = 512;

/// How often a space is looked at for one request, at most: once at first, once
/// after its app was asked and once after the reader's own address was, and
/// once more for a policy that changed meanwhile.
const MOST_LOOKS: usize = 4;

/// Gives a credential, to anyone whose delegation token is good. Asked while
/// writes are closed too: then nobody new is put on the list of those who are
/// told of changes, and is told to come back.
pub(super) fn authorize_space_sync(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    given: Given<'_>,
) -> Result<Response, Failure> {
    let Given::Json(body) = given else {
        return Err(internal("a method that takes JSON was given none"));
    };
    let input = {
        // Anyone can send one, from many connections at once.
        let _parsing = hold(&office.memory.parsing);
        json_body(body)?
    };
    let request = Request::read(&input)?;
    not_gone(office, request.space)?;

    let mut errand = office.errand(call);
    let who = request.who(office, &mut errand)?;
    let known = match who.as_ref().and_then(|token| Did::new(&token.iss).ok()) {
        Some(who) => is_known(office, request.space, who)?,
        None => false,
    };
    if known && let Some(token) = &who {
        errand.is_known(short(&[&token.iss]));
    }
    let client = request.client(office, &mut errand)?;
    // Both are good. Neither is used up before a credential is given for it,
    // so nobody can use up another's, nor does one go to waste for a fault in
    // the other, or for an app that does not answer.
    let delegation = who.as_ref().map(|token| Used {
        kind: Single::Delegation,
        issuer: &token.iss,
        jti: &token.jti,
        iat: token.iat,
        exp: token.exp,
    });
    let attestation = client.as_ref().map(|client| Used {
        kind: Single::Attestation,
        issuer: &client.client_id,
        jti: &client.jti,
        iat: client.iat.and_then(|iat| u64::try_from(iat).ok()),
        exp: u64::try_from(client.exp).unwrap_or(0),
    });
    let shown = [delegation, attestation];
    for token in shown.iter().flatten() {
        unused(office, token, known)?;
    }

    let reader = Reader {
        space: request.space,
        key: &request.key,
        who: who.as_ref().and_then(|token| Did::new(&token.iss).ok()),
        known,
        client: client.as_ref().map(|client| client.client_id.as_str()),
        notify: request.notify.as_ref(),
        shown,
    };
    let mut found = Found::default();
    for _ in 0..MOST_LOOKS {
        let app = office.app();
        let (hosted, next) = reader.look(office, &app, &found)?;
        if let Next::AskReader(Notify {
            origin: Some(_), ..
        }) = next
            && let Some(closed) = writes_closed(&app, call.name)
        {
            // It could not be put on the list, so it is not asked either.
            return Ok(closed);
        }
        drop(app);
        match next {
            Next::AskApp(policy, app) => {
                let said = managed::access(
                    office,
                    &mut errand,
                    &hosted,
                    &app,
                    reader.who.map(|who| who.as_str()),
                    reader.client,
                );
                let said = said.map_err(|missing| no_answer(&missing))?;
                found.app = Some((policy, said));
            }
            Next::AskReader(notify) => {
                confirm(&mut errand, request.space, notify)?;
                found.confirmed = true;
            }
            Next::Refuse(failure) => {
                // Others wait for the turn, and this may wait for the disk.
                drop(errand);
                reader.withdraw(office, call, &hosted);
                return Err(failure);
            }
            Next::Give => {
                drop(errand);
                return reader.give(office, call, &found);
            }
        }
    }
    Err(changed_meanwhile())
}

/// What a request for a credential says.
struct Request<'r> {
    /// The space it is for.
    space: SpaceRef<'r>,
    /// The key that whoever has the credential signs with.
    key: PublicKey,
    /// Whose word it brings that they are to be let in, if any.
    delegation: Option<&'r str>,
    /// Which app it says it is, if it does.
    attestation: Option<&'r str>,
    /// Where it wants to be told of changes, if it does.
    notify: Option<Notify<'r>>,
}

/// Where a reader wants to be told of changes.
struct Notify<'r> {
    /// The address, as far as this server goes by it: see [`origin`]. `None`
    /// if it is one that is never asked anything.
    origin: Option<String>,
    /// The secret that goes with everything it is told, by which it knows that
    /// it asked for that.
    token: &'r str,
}

impl<'r> Request<'r> {
    /// Reads the input, by its lexicon.
    fn read(input: &'r Value) -> Result<Request<'r>, Failure> {
        let maybe = |name| input.get(name).map(|_| text(input, name)).transpose();
        let space = space(input)?;
        let key = text(input, "credentialKey")?;
        let delegation = maybe("delegationToken")?;
        let attestation = maybe("clientAttestation")?;
        let notify = input.get("notify").map(Notify::read).transpose()?;
        let key = PublicKey::from_did_key(key).ok();
        let key = key.filter(|key| key.curve() == Curve::P256);
        Ok(Request {
            space,
            key: key.ok_or_else(|| invalid("credentialKey must be a P-256 did:key"))?,
            delegation,
            attestation,
            notify,
        })
    }

    /// Checks the delegation token, if there is one: that it is one, for this
    /// space and for now, and that whom it is from made it.
    fn who(
        &self,
        office: Office<'_>,
        errand: &mut Errand<'_>,
    ) -> Result<Option<Token<'r>>, Failure> {
        let Some(jwt) = self.delegation else {
            return Ok(None);
        };
        let refused = |why: String| named("InvalidDelegationToken", why);
        let token = {
            let _parsing = one_at_a_time(office.memory, jwt);
            Token::read(Kind::Delegation, jwt)
        };
        let token = token
            .and_then(|token| {
                token
                    .in_time(office.memory.spaces.now_secs())
                    .map(|()| token)
            })
            .map_err(|why| refused(why.to_string()))?;
        if token.sub != self.space.as_str() {
            return Err(refused("The token is for another space.".into()));
        }
        let iss = Did::new(&token.iss).map_err(internal)?;
        let good = |key: &PublicKey| token.signed_by(key).is_ok();
        signed(office, errand, iss, token.iat, &good).map_err(|why| match why {
            Unsigned::Nobody => refused(
                "The token's issuer has no DID document with a key to check it with.".into(),
            ),
            Unsigned::Not => refused("The token's signature is not its issuer's.".into()),
            Unsigned::NotNow(failure) => failure,
        })?;
        Ok(Some(token))
    }

    /// Checks the attestation, if there is one, in the same way. One that is no
    /// good is refused even where the policy asks for none, since whoever sent
    /// it means something by it.
    fn client(
        &self,
        office: Office<'_>,
        errand: &mut Errand<'_>,
    ) -> Result<Option<Attested>, Failure> {
        let Some(jwt) = self.attestation else {
            return Ok(None);
        };
        let refused = |why: Cow<'static, str>| Failure::new(400, "InvalidClientAttestation", why);
        let memory = office.memory;
        let audience = format!("{}#atproto_pds", self.space.authority());
        let check = |keys: &[_]| {
            let now = i64::try_from(memory.spaces.now_secs()).unwrap_or(i64::MAX);
            check_attestation(jwt, keys, &audience, now, gate::verify)
        };
        let malformed = || refused("The attestation is not one, or not a whole one.".into());
        let client = {
            let _parsing = one_at_a_time(memory, jwt);
            let client = read_attestation(jwt).map_err(|_| malformed())?.client_id;
            // With no keys at all, a key is what has to be missing. Whatever
            // else is wrong is found before anybody is asked for one.
            if !matches!(check(&[]), Err(AssertionError::UnknownKey)) {
                return Err(refused(
                    "The attestation is not for this space's authority, or not for now.".into(),
                ));
            }
            client
        };
        let no_keys = |why: Fault| match why.status {
            400 => refused(format!("The app's keys cannot be had: {}", why.description).into()),
            // It could not be found out just now, which is never the last word.
            429 => Failure::new(429, "RateLimitExceeded", why.description),
            _ => Failure::new(503, "ServiceUnavailable", why.description),
        };
        let mut at_most_ms = u64::MAX;
        loop {
            let found = clients::find(errand, &client, at_most_ms).map_err(no_keys)?;
            let app = &found.app;
            let keys = app.keys.as_deref().unwrap_or(&app.attests_with);
            if let Ok(attested) = check(keys) {
                return Ok(Some(attested));
            }
            // The app may have another key since its document was read.
            if at_most_ms == SURE_MS || found.age_ms <= SURE_MS {
                return Err(refused(if keys.is_empty() {
                    "The app's document lists no key that this server can use for it: a public \
                     P-256 key with a \"kid\", for ES256, in jwks, or at jwks_uri for an app that \
                     signs in with private_key_jwt."
                        .into()
                } else {
                    "The attestation is not signed with a key of the app that it names.".into()
                }));
            }
            at_most_ms = SURE_MS;
        }
    }
}

impl<'r> Notify<'r> {
    /// Reads where to tell of changes, by the lexicon.
    fn read(notify: &'r Value) -> Result<Notify<'r>, Failure> {
        if !matches!(notify, Value::Map(_)) {
            return Err(invalid("notify must be an object"));
        }
        let endpoint = text(notify, "endpoint")?;
        if !formats::uri(endpoint) {
            return Err(invalid("endpoint must be a valid URI"));
        }
        let token = text(notify, "token")?;
        if token.len() > MAX_SECRET {
            return Err(invalid(format!(
                "token must not be longer than {MAX_SECRET} bytes"
            )));
        }
        Ok(Notify {
            origin: origin(endpoint),
            token,
        })
    }
}

/// Refuses a space whose authority is not here or not active, and one that
/// has been deleted if anybody may know. Neither goes by who asks.
fn not_gone(office: Office<'_>, space: SpaceRef<'_>) -> Result<(), Failure> {
    let app = office.app();
    available(&app, space.authority(), &no_space)?;
    match app.store().hosted_space(space)? {
        Some(hosted) if hosted.policy().is_none() => {
            if app
                .store()
                .space_tells_deleted(&hosted, None, now_micros(office))?
            {
                Err(gone())
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

/// Whether whoever a good token is from is known in a space, for the turns
/// they have when others are asked. Nothing they are told goes by it. Whoever
/// is here is known also where there is no such space.
fn is_known(office: Office<'_>, space: SpaceRef<'_>, who: Did<'_>) -> Result<bool, Failure> {
    let app = office.app();
    let store = app.store();
    Ok(match store.hosted_space(space)? {
        Some(hosted) => store.space_knows(&hosted, who)?,
        None => store.account(who.as_str())?.is_some(),
    })
}

/// The time of day by which tokens are judged here, in microseconds.
fn now_micros(office: Office<'_>) -> u64 {
    office.memory.spaces.now_secs().saturating_mul(1_000_000)
}

/// Who asks for a credential, with nothing left to check of what they say.
struct Reader<'r> {
    /// The space.
    space: SpaceRef<'r>,
    /// The key it is to be bound to.
    key: &'r PublicKey,
    /// For whom they ask, if they have shown it.
    who: Option<Did<'r>>,
    /// Whether that is somebody known in the space: see [`is_known`].
    known: bool,
    /// The app they are, if they have shown it.
    client: Option<&'r str>,
    /// Where they want to be told of changes.
    notify: Option<&'r Notify<'r>>,
    /// The tokens they have shown it with, each good once.
    shown: [Option<Used<'r>>; 2],
}

/// What others have said, for as long as a request lasts.
#[derive(Default)]
struct Found {
    /// What the app said that manages the space, and the policy it was asked
    /// under, which has it in it.
    app: Option<(Policy, Said)>,
    /// Whether the reader's own address knows of its registration.
    confirmed: bool,
}

/// What a look at the space leaves to be done.
enum Next<'r> {
    /// To ask the app that manages it, which this policy names.
    AskApp(Policy, String),
    /// To ask the reader's own address whether it wants to be told.
    AskReader(&'r Notify<'r>),
    /// To refuse it, by the policy.
    Refuse(Failure),
    /// To give the credential.
    Give,
}

impl<'r> Reader<'r> {
    /// Looks at the space as it is at this moment, and says what that leaves
    /// to be done, with what has been found out. Every answer that is final
    /// comes from here.
    fn look(
        &self,
        office: Office<'_>,
        app: &App,
        found: &Found,
    ) -> Result<(Hosted, Next<'r>), Failure> {
        let store = app.store();
        let authority = self.space.authority();
        let account = available(app, authority, &no_space)?;
        let hosted = store.hosted_space(self.space)?.ok_or_else(no_space)?;
        let Some(policy) = hosted.policy().cloned() else {
            let told = store.space_tells_deleted(&hosted, self.who, now_micros(office))?;
            return Err(if told { gone() } else { no_space() });
        };
        let member = match self.who {
            Some(who) => store.space_member(&hosted, who)?,
            None => None,
        };
        let may = match policy.may(authority, self.who, member, Access::Read) {
            Decision::Yes => true,
            Decision::No => false,
            Decision::AskManagingApp => match (&found.app, &policy) {
                (Some((asked, said)), _) if *asked == policy => said.read,
                (_, Policy::Managed { app, .. }) => {
                    let app = app.clone();
                    return Ok((hosted, Next::AskApp(policy, app)));
                }
                _ => false,
            },
        };
        // The account first, so that somebody who may not read the space does
        // not learn from the answer to the app that it is there.
        if !may {
            return Ok((hosted, Next::Refuse(no_space())));
        }
        if !policy.app_may(self.client) {
            let refused = named(
                "AppNotAuthorized",
                "The space's policy names the apps that may read it, and this is none of them."
                    .into(),
            );
            return Ok((hosted, Next::Refuse(refused)));
        }
        if policy == Policy::Personal && !store.spaces_on(&account)? {
            return Err(spaces_off(office, &account.did));
        }
        let next = match self.notify {
            Some(notify) if !found.confirmed => {
                // Where there is no address to ask, the refusal is that of one
                // that does not answer.
                let known = match &notify.origin {
                    Some(origin) => store.space_has_listener(&hosted, origin, notify.token)?,
                    None => false,
                };
                if known {
                    Next::Give
                } else {
                    Next::AskReader(notify)
                }
            }
            _ => Next::Give,
        };
        Ok((hosted, next))
    }

    /// Gives the credential, if a last look finds nothing in its way, and puts
    /// the reader on the list of those who are told of changes for as long as
    /// the credential lasts. That uses up what they have shown. All of it is
    /// done with the store in hand, so of many who show one token one is let
    /// in.
    fn give(&self, office: Office<'_>, call: &Call, found: &Found) -> Result<Response, Failure> {
        let app = office.app();
        let (hosted, next) = self.look(office, &app, found)?;
        match next {
            Next::Give => {}
            Next::Refuse(failure) => {
                drop(app);
                self.withdraw(office, call, &hosted);
                return Err(failure);
            }
            Next::AskApp(..) | Next::AskReader(_) => return Err(changed_meanwhile()),
        }
        for token in self.shown.iter().flatten() {
            unused(office, token, self.known)?;
        }
        let store = app.store();
        let now_secs = office.memory.spaces.now_secs();
        let claims = credential_claims(
            self.space,
            self.key,
            &new_token_id()?,
            now_secs,
            CREDENTIAL_SECS,
        );
        let credential = store
            .space_sign(&hosted.account, Kind::Credential, &claims)?
            .ok_or_else(|| internal("the store holds no key for the account"))?;
        let rev = match self.notify {
            Some(Notify {
                origin: Some(origin),
                token,
            }) => {
                let ends = now_secs.saturating_add(CREDENTIAL_SECS);
                let listener = Listener {
                    endpoint: origin,
                    token,
                    who: &self.answers_for(call, origin),
                    expires_micros: ends.saturating_mul(1_000_000),
                };
                match store.space_listen(&hosted, listener, now_micros(office)) {
                    Ok(rev) => rev,
                    Err(SpaceError::Store(Error::WritesClosed)) => {
                        return writes_closed(&app, call.name)
                            .ok_or_else(|| Failure::from(Error::WritesClosed));
                    }
                    Err(SpaceError::TooMany(Bound::Listeners)) => {
                        return Err(unconfirmed(
                            "The space has as many services to tell of changes as it can have, or \
                             as many from you: one that asks to be told has to wait until \
                             another's time is over.",
                        ));
                    }
                    Err(SpaceError::NoSpace | SpaceError::Deleted) => {
                        return Err(changed_meanwhile());
                    }
                    Err(SpaceError::Store(why)) => return Err(why.into()),
                    Err(other) => return Err(internal(other)),
                }
            }
            _ => hosted.rev,
        };
        for token in self.shown.iter().flatten() {
            office.memory.spaces.use_up(token, self.known);
        }
        drop(app);
        let mut body = b"{".to_vec();
        field(&mut body, "credential", &credential);
        // Before anybody has written in it, a space has none.
        if let Some(rev) = rev {
            body.push(b',');
            field(&mut body, "spaceRev", &rev.to_string());
        }
        body.push(b'}');
        Ok(with(200, JSON, body))
    }

    /// Who answers for a registration, by which there is an end to how many
    /// one may have: the account that sent the reader, or else the network it
    /// asks from. Where that is not known it is the address that is told,
    /// which has said that it wants to be.
    fn answers_for(&self, call: &Call, origin: &str) -> String {
        match (self.who, call.from) {
            (Some(who), _) => who.to_string(),
            (None, Some(network)) => network.to_string(),
            (None, None) => origin.to_owned(),
        }
    }

    /// Takes a reader that has been refused off the list of those who are told
    /// of changes, if it is on it for the same person: it has asked for a
    /// credential again, and may not read the space any more. What an app was
    /// given for somebody else is not this one's to lose: see
    /// [`Store::space_unlisten`]. A refusal is not kept back because this could
    /// not be written down, since the registration ends by itself.
    fn withdraw(&self, office: Office<'_>, call: &Call, hosted: &Hosted) {
        let Some(Notify {
            origin: Some(origin),
            token,
        }) = self.notify
        else {
            return;
        };
        let who = self.answers_for(call, origin);
        let app = office.app();
        let done = app.store().space_unlisten(hosted, origin, token, &who);
        drop(app);
        if let Err(why) = done {
            log(format_args!(
                "taking a service off the list of those told of a space: {why}"
            ));
        }
    }
}

/// Asks a reader's own address whether it knows of a registration: it has to
/// have made its secret for this space, and to say back something it cannot
/// have known. Else anybody could have this server send word to anyone.
fn confirm(
    errand: &mut Errand<'_>,
    space: SpaceRef<'_>,
    notify: &Notify<'_>,
) -> Result<(), Failure> {
    let refused = || {
        unconfirmed(
            "The address that is to be told of changes did not confirm that it wants to be. It is \
             asked over HTTPS on port 443, and has to answer within ten seconds.",
        )
    };
    let Some(origin) = &notify.origin else {
        return Err(refused());
    };
    let challenge = challenge()?;
    let mut body = b"{".to_vec();
    field(&mut body, "space", space.as_str());
    body.push(b',');
    field(&mut body, "token", notify.token);
    body.push(b',');
    field(&mut body, "challenge", &challenge);
    body.push(b'}');
    let url = format!("{origin}/xrpc/{CONFIRM}");
    let ask = Ask {
        method: "POST",
        url: &url,
        authorization: None,
        headers: &[],
        json: &body,
    };
    // Whether the address has all the time it is to have, or most of that went
    // to other servers before.
    let mut fair = true;
    let asked = errand.begin().map_err(Missing::from).and_then(|_| {
        fair = errand.has_time();
        errand.ask(&ask, PATIENCE)
    });
    let told = match asked {
        Ok(told) => told,
        Err(mut missing) => {
            if let Missing::Theirs(Trouble::Unreachable(why)) = &missing {
                errand.unreachable(&url, why);
                if !fair {
                    missing = NoTurn::Busy.into();
                }
            }
            // Want of a turn, or of time, is this server's own. Anything else is
            // theirs.
            return Err(match missing {
                Missing::NoTurn(_) => passing(&missing).unwrap_or_else(refused),
                Missing::Theirs(_) => refused(),
            });
        }
    };
    let _parsing = hold(&errand.memory().parsing);
    let said = (told.status == 200)
        .then(|| from_json(&told.body).ok())
        .flatten();
    match said.as_ref().and_then(|said| said.get("challenge")) {
        Some(Value::Text(said)) if *said == challenge => Ok(()),
        _ => Err(refused()),
    }
}

/// Something nobody can guess, as the reference writes it: 26 characters of
/// base32, which are 130 bits.
fn challenge() -> Result<String, Failure> {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bytes = random::<26>().map_err(internal)?;
    let letters = bytes
        .iter()
        .filter_map(|byte| LETTERS.get(usize::from(byte % 32)));
    Ok(letters.map(|letter| char::from(*letter)).collect())
}

/// The refusal of a space that has been deleted, to whoever may know.
fn gone() -> Failure {
    named("SpaceDeleted", "Space has been deleted".into())
}

/// The refusal of a registration.
fn unconfirmed(why: &'static str) -> Failure {
    named("RegistrationNotConfirmed", why.into())
}

/// The refusal of a request that the space changed under again and again.
fn changed_meanwhile() -> Failure {
    Failure::new(
        503,
        "ServiceUnavailable",
        "The space was changed while this was looked at: try again.",
    )
}

/// What it comes to that the app which manages a space gave no answer. That is
/// not a refusal: a reader keeps its place, and asks again.
fn no_answer(missing: &Missing) -> Failure {
    match missing {
        Missing::NoTurn(_) => passing(missing),
        Missing::Theirs(_) => None,
    }
    .unwrap_or_else(|| Failure::new(502, "UpstreamFailure", "Managing app did not answer"))
}

/// Whose repos the space is made of, a page at a time, in the order in which
/// each was last heard of. Those that were taken out are among them, so that
/// whoever keeps a copy learns of it.
pub(super) fn list_writers(
    office: Office<'_>,
    call: &Call,
    _: &Caller,
    _: Given<'_>,
) -> Result<Response, Failure> {
    let params = call.params();
    let uri = params.required("space")?;
    let space = reference(&uri)?;
    let limit = params.integer("limit", 1, 1000, 100)?;
    let cursor = params.optional("cursor")?;
    host_reader(office, call, space)?;

    // The reference goes by the letters of whatever it is given. Of what is no
    // revision that is done here too. All of the space's writers may be gone
    // through for that: some 10,000 at the most, which is about twice the work
    // of a full page.
    let after = cursor.as_deref().and_then(|text| Tid::parse(text).ok());
    let letters = cursor.as_deref().filter(|_| after.is_none());
    let app = office.app();
    let hosted = app.store().hosted_space(space)?;
    let hosted = hosted.filter(|hosted| hosted.policy().is_some());
    let hosted = hosted.ok_or_else(no_space)?;
    let mut body = b"{\"repos\":[".to_vec();
    let (mut count, mut last) = (0, None);
    let mut broken = None;
    app.store().space_writers(&hosted, after, &mut |writer| {
        let rev = writer.space_rev;
        if letters.is_some_and(|letters| rev.to_string().as_str() <= letters) {
            return true;
        }
        if count > 0 {
            body.push(b',');
        }
        if let Err(why) = json(&written(writer), &mut body) {
            broken = Some(why);
            return false;
        }
        last = Some(rev);
        count += 1;
        count < limit && body.len() < PAGE_BYTES
    })?;
    drop(app);
    if let Some(why) = broken {
        return Err(why);
    }
    body.push(b']');
    if let Some(last) = last {
        body.push(b',');
        field(&mut body, "cursor", &last.to_string());
    }
    body.push(b'}');
    Ok(with(200, JSON, body))
}

/// A writer as the list has it.
fn written(writer: Writer) -> Value {
    let kind = if writer.removed {
        "com.atproto.space.defs#repoRemoved"
    } else {
        "com.atproto.space.defs#repoWrite"
    };
    let mut fields = vec![
        ("$type", Value::Text(kind.into())),
        ("repo", Value::Text(writer.did)),
        ("spaceRev", Value::Text(writer.space_rev.to_string())),
    ];
    if !writer.removed {
        fields.push(("repoRev", Value::Text(writer.repo_rev.to_string())));
        fields.push(("data", Value::Bytes(writer.data.to_vec())));
    }
    let fields = fields.into_iter();
    Value::Map(Map::from_iter(fields.map(|(k, v)| (Key::from(k), v))))
}

#[cfg(test)]
#[path = "sync_tests.rs"]
pub(super) mod tests;
