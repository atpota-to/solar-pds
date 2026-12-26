//! Whether a session may do something in a space, as far as what the person
//! agreed to goes. Whether the account may is another question, for whoever
//! keeps the space, and is asked after this one.

use crate::moving::{Way, not_for_a_move};
use crate::respond::{Auth, Failure, Grant, auth_failure, missing};
use solarpds_oauth::scope::{SpaceNeed, SpaceTarget, needed_space};

impl Auth {
    /// Checks that this is a session that can have anything to do with
    /// spaces: an OAuth one, or one that brings the account here, which its
    /// table has let ask what it asks. No app password reaches them. Whoever
    /// made one was not told that it would, and cannot say of which spaces.
    pub(crate) fn may_use_spaces(&self) -> Result<(), Failure> {
        match self.grant {
            Grant::Oauth { .. } | Grant::Moving { way: Way::In, .. } => Ok(()),
            // Spaces go to another server by `move-out`, or stay.
            Grant::Moving { way: Way::Out, .. } => Err(not_for_a_move()),
            Grant::AppPassword { .. } | Grant::Refresh { .. } => {
                Err(auth_failure(400, "InvalidToken", "Bad token scope"))
            }
        }
    }

    /// Whether the person agreed to this app writing anything in any space.
    /// One that may not is refused whatever it asks for.
    pub(crate) fn may_write_in_spaces(&self) -> bool {
        matches!(&self.grant, Grant::Oauth { scopes, .. } if scopes.any_space_writing())
    }

    /// Checks that the person agreed to this app doing `need` in `space`. The
    /// refusal names the least they would have had to agree to.
    ///
    /// For a list of spaces, `space` is [`SpaceTarget::listed`] and the need
    /// is [`SpaceNeed::ReadSelf`]: it says which spaces there are and nothing
    /// of what is in them.
    pub(crate) fn may_space<'s>(
        &self,
        space: impl Into<SpaceTarget<'s>>,
        need: SpaceNeed<'_>,
    ) -> Result<(), Failure> {
        self.may_use_spaces()?;
        let space = space.into();
        match &self.grant {
            Grant::Oauth { scopes, .. } if scopes.space(&self.account.did, space, need) => Ok(()),
            // All that the account has in spaces comes with it.
            Grant::Moving { .. } => Ok(()),
            Grant::Oauth { .. } | Grant::AppPassword { .. } | Grant::Refresh { .. } => {
                Err(missing(&needed_space(space, need)))
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;
    use crate::respond::{Body, failed};
    use solarpds_drisl::Cid;
    use solarpds_oauth::scope::{Action, Permissions};
    use solarpds_oauth::tokens::SessionId;
    use solarpds_store::Account;
    use solarpds_syntax::{SpaceRef, Tid};

    /// The account in these tests, and another.
    const ME: &str = "did:plc:aaaaaaaaaaaaaaaaaaaaaaaa";
    const KEEPER: &str = "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb";

    fn with(grant: Grant) -> Auth {
        Auth {
            account: Account {
                id: 1,
                did: ME.into(),
                commit: Cid::of_drisl(&[]),
                rev: Tid::from_parts(1, 0).unwrap(),
                data: Cid::of_drisl(&[]),
                handle: None,
            },
            grant,
        }
    }

    fn app(scopes: &str) -> Auth {
        with(Grant::Oauth {
            session: SessionId::from_bytes([0; 16]),
            scopes: Permissions::new(scopes.into()),
        })
    }

    /// The status and the body of a refusal.
    fn refusal(result: Result<(), Failure>) -> (u16, String) {
        let answer = failed(&result.unwrap_err());
        let Body::Bytes(body) = answer.body else {
            panic!("a refusal is a few bytes");
        };
        (answer.status, String::from_utf8(body).unwrap())
    }

    /// The body that says a scope is missing.
    fn lacks(scope: &str) -> (u16, String) {
        let message = format!("Missing required scope \\\"{scope}\\\"");
        let body = format!("{{\"error\":\"ScopeMissingError\",\"message\":\"{message}\"}}");
        (403, body)
    }

    #[test]
    fn an_app_does_in_a_space_what_was_agreed_to_and_is_told_the_least_it_lacks() {
        let space = format!("at:space/{KEEPER}/net.example.rooms/main");
        let space = SpaceRef::new(&space).unwrap();
        let write = |collection| SpaceNeed::Record(Action::Create, collection);
        let auth = app(&format!(
            "atproto space:net.example.rooms?authority={KEEPER}&collection=net.example.message"
        ));
        assert!(auth.may_space(space, SpaceNeed::Read).is_ok());
        assert!(auth.may_space(space, write("net.example.message")).is_ok());
        assert_eq!(
            refusal(auth.may_space(space, write("net.example.vote"))),
            lacks(&format!(
                "space:net.example.rooms?authority={KEEPER}&skey=main\
                 &collection=net.example.vote&action=create"
            ))
        );
        // `self` in a scope is the account the session is for.
        let own = app("atproto space:net.example.rooms");
        assert!(own.may_space(space, SpaceNeed::Read).is_err());
        let mine = SpaceTarget {
            authority: ME,
            ..space.into()
        };
        assert!(own.may_space(mine, SpaceNeed::Read).is_ok());
        // A list is a question of its own.
        let all = SpaceTarget::listed(None, None);
        assert_eq!(
            refusal(own.may_space(all, SpaceNeed::ReadSelf)),
            lacks("space:*?authority=*&action=read_self")
        );
    }

    #[test]
    fn no_app_password_reaches_a_space_and_nor_does_a_refresh_token() {
        let grants = [true, false].map(|privileged| Grant::AppPassword {
            privileged,
            key: "k".into(),
        });
        let refresh = Grant::Refresh { id: "x".into() };
        for grant in grants.into_iter().chain([refresh]) {
            let auth = with(grant);
            let want = r#"{"error":"InvalidToken","message":"Bad token scope"}"#;
            let want = (400, want.to_string());
            assert_eq!(refusal(auth.may_use_spaces()), want);
            let own = SpaceTarget::listed(None, Some(ME));
            assert_eq!(refusal(auth.may_space(own, SpaceNeed::ReadSelf)), want);
        }
        assert!(app("atproto").may_use_spaces().is_ok());
    }
}
