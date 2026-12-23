//! The check of a request to `/xrpc/` that can be made without the store:
//! that its token was made here, is not past its time, and comes with a
//! proof for this very request from whoever holds the token's key.
//!
//! Checking a signature is the slowest part of most requests, and a small
//! board has other cores to do it on while the store answers someone else.

use super::{Memory, Proofs, proofs, unix_secs};
use crate::respond::{Credentials, Failure, Proved};
use solarpds_http::Request;
use solarpds_oauth::dpop;

/// A refusal of the token or of its proof.
fn refused(error: &'static str, message: impl Into<std::borrow::Cow<'static, str>>) -> Failure {
    Failure::new(401, error, message)
}

impl Memory {
    /// What a request's head says of who sent it, checked as far as it can
    /// be without the store. It costs nothing where there is nothing to
    /// check. What is refused here is refused aloud only by a method that
    /// needs a token.
    pub(crate) fn credentials(&self, request: &Request<'_>) -> Credentials {
        if request.method == "OPTIONS" || !request.path.starts_with("/xrpc/") {
            return Credentials::None;
        }
        let Some(authorization) = request.header("authorization") else {
            return Credentials::None;
        };
        let token = authorization
            .split_once(' ')
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("dpop"))
            .map(|(_, token)| token.trim());
        match token {
            None => Credentials::Header(authorization.to_owned()),
            Some(token) => self
                .prove(request, token)
                .map_or_else(Credentials::Refused, Credentials::Proved),
        }
    }

    /// Checks an OAuth token and the proof it came with, the token first:
    /// that takes one hash, where a proof takes a signature, so a stranger
    /// with no token costs the least there is.
    ///
    /// A function of its own in the program too, so that a connection which
    /// never brings a token does not keep room for one on its stack.
    #[inline(never)]
    fn prove(&self, request: &Request<'_>, token: &str) -> Result<Proved, Failure> {
        let access = self
            .kept
            .read_access(token)
            .ok_or_else(|| refused("invalid_token", "Malformed token"))?;
        access
            .check(&self.origin, &self.audience, unix_secs())
            .map_err(|why| refused("invalid_token", why.to_string()))?;
        let proof = match proofs(request) {
            Proofs::None => return Err(refused("invalid_dpop_proof", "DPoP proof required")),
            Proofs::Several => {
                return Err(refused(
                    "invalid_dpop_proof",
                    "there must be one DPoP header",
                ));
            }
            Proofs::One(proof) => proof,
        };
        let proof = self
            .check_proof(&proof, request.method, request.path, Some(token))
            .map_err(|e| refused(e.code(), e.to_string()))?;
        if proof.jkt != access.jkt {
            return Err(refused("invalid_token", "Invalid DPoP key binding"));
        }
        Ok(Proved {
            session: access.session,
            generation: access.generation,
            did: access.did,
            jkt: access.jkt,
            expires: access.expires,
            jti: proof.jti,
            counter: proof.counter,
        })
    }

    /// Checks a proof made for a request to `path` here, but for whether it
    /// has been used before.
    pub(super) fn check_proof(
        &self,
        proof: &str,
        method: &str,
        path: &str,
        token: Option<&str>,
    ) -> Result<dpop::Proof, dpop::ProofError> {
        let url = format!("{}{path}", self.origin);
        // An app's own is some six hundred bytes. A longer one can come to two
        // hundred kilobytes of small pieces, and strangers can send them from
        // many connections at once. Then the threads wait for each other at
        // the allocator, and each proof takes several times as long. So those
        // are read one at a time, as other JSON is.
        let _parsing = (proof.len() > 1024).then(|| super::hold(&self.parsing));
        dpop::check(
            proof,
            method,
            &url,
            &self.nonces,
            self.now_ms(),
            token,
            verify,
        )
    }
}

/// Whether `signature` is the P-256 key's of `message`. The library TLS uses
/// already does it in a fifth of the time the one the repos are signed with
/// takes, and this is asked at every request of a signed-in app.
pub(crate) fn verify(key: &[u8; 65], message: &[u8], signature: &[u8; 64]) -> bool {
    use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, key)
        .verify(message, signature)
        .is_ok()
}
