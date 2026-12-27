//! Someone who keeps a copy of a space: they are given a credential by its
//! authority, show it to every server with a repo of the space with a
//! signature of their own, and check the MAC by which each repo's server
//! answers for it.
//!
//! This is written from the proposal for permissioned data and what the
//! reference's client sends, and shares no code with the server but
//! base64url, the hash and the keys: a mistake made on both sides would hold
//! no test up.

use super::oauth::Reply;
use super::{Person, Server, alg, other_signature, put_over};
use p256::elliptic_curve::sec1::ToEncodedPoint;
use ring::hmac;
use serde_json::{Value, json};
use solarpds_drisl::sha256;
use solarpds_repo::token::{base64url, from_base64url};
use solarpds_repo::{Curve, SigningKey};

/// What a MAC is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mac {
    /// The commit a repo is at.
    Commit,
    /// One record.
    Record,
}

impl Mac {
    /// The header that says what the MAC is over, which is its tag too.
    pub fn header(self) -> &'static str {
        match self {
            Mac::Commit => "atproto-space-commit",
            Mac::Record => "atproto-space-record",
        }
    }
}

/// Someone who keeps a copy of a space.
pub struct Syncer {
    /// The key a credential of theirs is bound to.
    pub key: SigningKey,
    /// The key a MAC is asked for with.
    pub share: SigningKey,
    /// The credential, once there is one.
    pub credential: String,
}

impl Syncer {
    /// One whose keys are made from `seed`, with no credential yet.
    pub fn new(seed: u8) -> Syncer {
        let key = |more: u8| SigningKey::from_bytes(Curve::P256, &sha256(&[seed, more])).unwrap();
        Syncer {
            key: key(1),
            share: key(2),
            credential: String::new(),
        }
    }

    /// The key to name in `authorizeSpaceSync`.
    pub fn credential_key(&self) -> String {
        self.key.public().to_did_key()
    }

    /// Asks a space's host for a credential, and keeps it if there is one.
    /// `more` is what goes with the space and the key: a delegation token,
    /// an attestation, where to tell of changes.
    pub fn authorize(&mut self, host: &Server, space: &str, more: Value) -> Reply {
        let mut input = json!({"space": space, "credentialKey": self.credential_key()});
        put_over(&mut input, more);
        let reply = host.ask(
            "POST",
            "com.atproto.space.authorizeSpaceSync",
            "Content-Type: application/json\r\n",
            &input.to_string(),
        );
        if let Some(credential) = reply.json()["credential"].as_str() {
            self.credential = credential.into();
        }
        reply
    }

    /// Makes itself a credential, signed by `authority`, as the authority's
    /// host would. `more` is put over the claims it would have, and null takes
    /// one out.
    ///
    /// One that a server is to refuse with 401 more than twice in a minute
    /// needs an `iat` of some time ago, such as `now() - 60`: a server that has
    /// just looked up its issuer, and finds that a newer credential is not
    /// signed with the key it knows, says 503 and asks to be asked again.
    pub fn forge(&mut self, authority: &Person, space: &str, more: Value) {
        let now = super::now();
        let mut claims = json!({
            "iss": authority.did,
            "sub": space,
            "cnf": {"kid": self.credential_key()},
            "iat": now,
            "exp": now + 600,
            "jti": super::oauth::unique(),
        });
        put_over(&mut claims, more);
        let header = json!({
            "alg": alg(&authority.key),
            "typ": "atproto-space-credential+jwt",
            "kid": "#atproto",
        });
        self.credential = super::oauth::sign(&authority.key, &header, &claims);
    }

    /// The header lines that show the credential to `audience`: the author
    /// of the repo that is read, or the space's authority.
    pub fn headers(&self, audience: &str) -> String {
        self.signed_headers(audience, &|signature| signature)
    }

    /// The same with the other of the two signatures there are, which a
    /// browser's keys make as often as not.
    pub fn headers_with_high_s(&self, audience: &str) -> String {
        self.signed_headers(audience, &|signature| {
            other_signature(Curve::P256, &signature)
        })
    }

    /// The same with what `change` makes of the signature.
    fn signed_headers(&self, audience: &str, change: &dyn Fn([u8; 64]) -> [u8; 64]) -> String {
        let authorization = format!("Atproto-Space-Credential {}", self.credential);
        let covered =
            r#"("authorization" "atproto-space-audience");tag="atproto-space-credential""#;
        let base = format!(
            "\"authorization\": {authorization}\n\
             \"atproto-space-audience\": {audience}\n\
             \"@signature-params\": {covered}"
        );
        let signature = base64(&change(self.key.sign(base.as_bytes())));
        format!(
            "Authorization: {authorization}\r\nAtproto-Space-Audience: {audience}\r\n\
             Signature-Input: sig={covered}\r\nSignature: sig=:{signature}:\r\n"
        )
    }

    /// The line that asks for a MAC.
    pub fn accept(&self, mac: Mac) -> String {
        format!("Accept-Signature: mac={}\r\n", self.covered(mac))
    }

    /// What a MAC covers and with which key, as it is asked for and as it is
    /// answered.
    fn covered(&self, mac: Mac) -> String {
        let (header, share) = (mac.header(), self.share.public().to_did_key());
        format!(r#"("{header}";sf);keyid="{share}";tag="{header}""#)
    }

    /// Reads from the server of `author` with the credential, and asks for
    /// a MAC if one is wanted. `target` is the method with its parameters.
    pub fn read(&self, server: &Server, author: &Person, target: &str, mac: Option<Mac>) -> Reply {
        let mut headers = self.headers(&author.did);
        if let Some(mac) = mac {
            headers += &self.accept(mac);
        }
        server.ask("GET", target, &headers, "")
    }

    /// Reads what only a space's host has.
    pub fn read_host(&self, host: &Server, authority: &Person, target: &str) -> Reply {
        host.ask("GET", target, &self.headers(&authority.did), "")
    }

    /// Checks the MAC of an answer against the author's key as their DID
    /// document has it, and gives what it is over. It fails if there is no
    /// MAC, or it is not the author's server's, or not over what is said.
    pub fn check(&self, reply: &Reply, author: &Person, mac: Mac) -> Result<String, String> {
        let header = |name: &str| reply.header(name).ok_or_else(|| format!("no {name}"));
        let over = header(mac.header())?;
        let covered = self.covered(mac);
        let input = header("signature-input")?;
        if input != format!("mac={covered}") {
            return Err(format!("it is over something else: {input}"));
        }
        let signature = header("signature")?;
        let given = signature
            .strip_prefix("mac=:")
            .and_then(|rest| rest.strip_suffix(':'))
            .and_then(from_base64)
            .ok_or_else(|| format!("not a MAC: {signature}"))?;
        let base = format!(
            "\"{}\";sf: {over}\n\"@signature-params\": {covered}",
            mac.header()
        );
        let secret = shared_secret(&self.share, &author.kem);
        let key = hmac::Key::new(hmac::HMAC_SHA256, &secret);
        hmac::verify(&key, base.as_bytes(), &given)
            .map(|()| over.to_owned())
            .map_err(|_| "it is not the author's".into())
    }

    /// The headers an author's server answers with, for a stand-in to say:
    /// see [`Syncer::check`].
    pub fn answer(&self, author: &Person, mac: Mac, over: &str) -> Vec<(String, String)> {
        let covered = self.covered(mac);
        let base = format!(
            "\"{}\";sf: {over}\n\"@signature-params\": {covered}",
            mac.header()
        );
        let secret = shared_secret(&self.share, &author.kem);
        let made = tag(&secret, base.as_bytes());
        vec![
            (mac.header().into(), over.into()),
            ("signature-input".into(), format!("mac={covered}")),
            ("signature".into(), format!("mac=:{}:", base64(&made))),
        ]
    }
}

/// Base64 with the signs and the padding a header has.
pub fn base64(bytes: &[u8]) -> String {
    let mut text = base64url(bytes).replace('-', "+").replace('_', "/");
    while !text.len().is_multiple_of(4) {
        text.push('=');
    }
    text
}

/// The bytes of such text.
fn from_base64(text: &str) -> Option<Vec<u8>> {
    let bare = text.trim_end_matches('=');
    let bytes = from_base64url(&bare.replace('+', "-").replace('/', "_"))?;
    (base64(&bytes) == text).then_some(bytes)
}

/// HMAC-SHA256.
fn tag(key: &[u8], message: &[u8]) -> [u8; 32] {
    let key = hmac::Key::new(hmac::HMAC_SHA256, key);
    hmac::sign(&key, message).as_ref().try_into().unwrap()
}

/// What two keys agree on by HPKE's export of a secret, as the proposal has
/// it: DHKEM on P-256 with HKDF-SHA256, nothing encrypted, the info
/// `atproto-mac` and the context `sec`. Either side has it from its own
/// private key, and a test has both. RFC 9180 has the names used here.
pub fn shared_secret(ephemeral: &SigningKey, author: &SigningKey) -> [u8; 32] {
    const KEM: &[u8] = b"KEM\x00\x10";
    const SUITE: &[u8] = b"HPKE\x00\x10\x00\x01\xff\xff";
    let extract = |id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]| {
        tag(salt, &[b"HPKE-v1", id, label, ikm].concat())
    };
    // 32 bytes of it are one block of HKDF, which ends with its number.
    let expand = |id: &[u8], key: &[u8], label: &[u8], info: &[u8]| {
        tag(
            key,
            &[b"\x00\x20HPKE-v1", id, label, info, b"\x01"].concat(),
        )
    };
    let whole = |key: &SigningKey| {
        let secret = p256::SecretKey::from_slice(&key.to_bytes()).unwrap();
        let point = secret.public_key().to_encoded_point(false);
        (secret, point)
    };
    let (own, enc) = whole(ephemeral);
    let (theirs, public) = whole(author);
    let point = theirs.public_key().to_projective() * *own.to_nonzero_scalar();
    let point = point.to_affine().to_encoded_point(false);
    let prk = extract(KEM, b"", b"eae_prk", point.x().unwrap());
    let both = [enc.as_bytes(), public.as_bytes()].concat();
    let agreed = expand(KEM, &prk, b"shared_secret", &both);
    let context = [
        &[0][..],
        &extract(SUITE, b"", b"psk_id_hash", b""),
        &extract(SUITE, b"", b"info_hash", b"atproto-mac"),
    ]
    .concat();
    let secret = extract(SUITE, &agreed, b"secret", b"");
    let exporter = expand(SUITE, &secret, b"exp", &context);
    expand(SUITE, &exporter, b"sec", b"")
}
