//! What is to be done with a space of which both servers have something, or one
//! of them. Moving in and moving out go by the same rule, and by nothing else.
//!
//! The store keeps of each space with which server it was last the same, and
//! what stood here and there then ([`SameAt`]). What still stands as it did then
//! has not been changed since, and gives way to what has. If neither has been
//! changed there is nothing to do; if both have, or nothing is known, nobody but
//! the account's owner can tell which is to stay. Changed is told by digests,
//! and never by which revision is the later: two servers that do not know of
//! each other each count on.
//!
//! What stands here is only then as it was if it was the same at this very
//! server, since it may never have been given to another. What stands there is
//! known by what was the same anywhere: it is no more than what came by here.
//! But the store is not told when another server fetches what is here. What is
//! there may be as it was because something of here was deleted there again: a
//! repo then has a later revision than it had there, and settings have nothing
//! to tell it by.

use super::listed::Head;
use solarpds_server::identity::address;
use solarpds_store::space::{ON_ITS_WAY, SameAt, Settings, nothing_written};
use solarpds_store::{Account, Store};
use solarpds_syntax::{SpaceRef, Tid};

/// A repo in a space, at one of the two servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Repo {
    /// Its revision there.
    pub(super) rev: Tid,
    /// The digest of all that is in it.
    pub(super) all: [u8; 32],
    /// The digest without the records that each server writes itself of the
    /// space's settings, if it is known: see [`Store::space_written_data`].
    pub(super) written: Option<[u8; 32]>,
}

impl Repo {
    /// Whether the account has written nothing in it.
    fn is_empty(&self) -> bool {
        let nothing = nothing_written();
        self.all == nothing || self.written == Some(nothing)
    }

    /// Whether the account has written the same in both. What a server writes
    /// itself may be left out of either.
    fn is(&self, other: &Repo) -> bool {
        self.all == other.all
            || self.written == Some(other.all)
            || other.written == Some(self.all)
            || (self.written.is_some() && self.written == other.written)
    }
}

/// What an account has in a space at one of the two servers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Side {
    /// The settings, if the space is the account's own; [`Settings::Not`] of any
    /// other. Of its own the other server says that it is there or that it is
    /// gone, and never which of the two reasons there are for that: see
    /// [`Side::is_left_over`].
    pub(super) settings: Settings,
    /// The account's repo in it, if there is one.
    pub(super) repo: Option<Repo>,
}

impl Side {
    /// What the other server has: its settings, and where the repo is there.
    pub(super) fn there(settings: Settings, head: Option<Head>) -> Side {
        Side {
            settings,
            repo: head.map(|(rev, all)| Repo {
                rev,
                all,
                written: None,
            }),
        }
    }

    /// What is here of a space, with what is known of when it was the same
    /// elsewhere.
    pub(super) fn here(
        store: &Store,
        account: &Account,
        space: SpaceRef<'_>,
    ) -> Result<(Side, Option<SameAt>), String> {
        let fault = |e: solarpds_store::Error| e.to_string();
        let repo = match store.space_head(account, space).map_err(fault)? {
            Some(head) => Some(Repo {
                rev: head.rev,
                all: head.data,
                written: Some(store.space_written_data(&head).map_err(fault)?),
            }),
            None => None,
        };
        let settings = store.space_settings(account, space).map_err(fault)?;
        let known = store.space_same(account, space).map_err(fault)?;
        // A space of the account's own that was deleted here and is forgotten, or was
        // let go of, leaves a repo with nothing in it. That is nothing the account
        // has here, and nothing that could be newer than what is there.
        let own = space.authority().as_str() == account.did;
        let left = own && settings == Settings::Not;
        let repo = repo.filter(|repo| !left || !repo.is_empty());
        Ok((Side { settings, repo }, known))
    }

    /// Whether the space is the account's own and there.
    pub(super) fn is_live(&self) -> bool {
        matches!(self.settings, Settings::Live(_))
    }

    /// Whether the account has written anything in it that is there.
    pub(super) fn is_written(&self) -> bool {
        self.repo.is_some_and(|repo| !repo.is_empty())
    }

    /// Whether this, which is there, is from before `known`, when it was the same as here. A
    /// server whose repo is at an earlier revision than it was has been put back
    /// to a copy of itself, and knows nothing of what came after. So may one be that
    /// has the account's own space and no repo in it, where there was something in one:
    /// a repo that the account has emptied is still there.
    pub(super) fn is_behind(&self, known: &SameAt) -> bool {
        known.there.is_some_and(|(then, all)| match self.repo {
            Some(now) => now.rev < then,
            None => self.is_live() && all != nothing_written(),
        })
    }

    /// Whether this, which is there, is what is left of a space of the account's own
    /// that has gone on from there to another server with it. One that was deleted
    /// has nothing in it.
    pub(super) fn is_left_over(&self) -> bool {
        self.settings == Settings::Deleted && self.repo.is_some()
    }

    /// Whether there is nothing of it at all.
    pub(super) fn is_nothing(&self) -> bool {
        !self.is_live() && self.repo.is_none()
    }

    /// Whether this, which is here, is as it was when it was `known` to be the same
    /// at a server. What was let go of since is as good as it was. Nothing is where
    /// something else may have got there since.
    pub(super) fn is_as(&self, known: &SameAt) -> bool {
        known.here != ON_ITS_WAY
            && (self.settings == Settings::Not || self.settings == known.settings)
            && (self.repo.is_none() || self.digest() == known.here)
    }

    /// Whether the account has written the same here as `there`, where `known` is
    /// what is known of the space. If anything is, no repo is as good as one with
    /// nothing in it.
    pub(super) fn has_written_as(&self, there: &Side, known: Option<&SameAt>) -> bool {
        match (&self.repo, &there.repo) {
            (None, None) => true,
            (Some(here), Some(there)) => {
                here.is(there)
                    || known.is_some_and(|known| {
                        here.written == Some(known.here)
                            && known.there.is_some_and(|(_, then)| there.all == then)
                    })
            }
            (Some(one), None) | (None, Some(one)) => known.is_some() && one.is_empty(),
        }
    }

    /// The digest of the repo by which it is known when it was the same: here of
    /// what the account wrote, and there of all.
    fn digest(&self) -> [u8; 32] {
        self.repo
            .map_or_else(nothing_written, |repo| repo.written.unwrap_or(repo.all))
    }
}

/// Which way the account goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Going {
    /// It comes here.
    In,
    /// It leaves.
    Out,
}

/// What is to be done with a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    /// It is the same at both.
    Same,
    /// What the other server has is to be had: it is brought, or it stays there.
    Theirs,
    /// What is here is to be had: it stays here, or it is sent.
    Ours,
    /// Its owner is to say which.
    Ask,
}

/// What is to be done with a space of which this is here and that is there.
/// `known` is when it was last the same at another server, and `server` the
/// address of the one that is asked, as the account's identity names it; empty if
/// the identity names another.
pub(super) fn way(
    going: Going,
    here: &Side,
    there: &Side,
    known: Option<&SameAt>,
    server: &str,
) -> Way {
    let nothing = nothing_written();
    let with_it = known
        .filter(|known| !server.is_empty() && known.server == server && !there.is_behind(known));

    // What was about to be sent need not have got there. Or it may have, and what was
    // here before it is not what is there any more.
    let half = with_it.filter(|known| known.went && known.there.is_none());
    let was_there = with_it.filter(|known| half.is_none() && known.here != ON_ITS_WAY);

    let settings = here.settings == there.settings;
    let repo = here.has_written_as(there, known);
    // What the other server has seen of what is here, settings and repo.
    let seen_there = (
        settings
            || here.settings == Settings::Not
            || was_there.is_some_and(|known| here.settings == known.settings),
        repo || here.repo.is_none() || was_there.is_some_and(|known| here.digest() == known.here),
    );
    // What a move that was stopped was about to send, and what is there now: it got there.
    let arrived = half.is_some_and(|known| {
        let there = there.repo.map(|repo| repo.written.unwrap_or(repo.all));
        there == Some(known.here)
    });
    // And what has been here of what is there.
    let been_here = (
        settings
            || match known {
                None => !there.is_live(),
                // An account that comes here has left here, and may have had what
                // was changed here with it.
                Some(known) => {
                    there.settings == known.settings && (going == Going::Out || !here.is_live())
                }
            },
        repo || arrived
            || match known {
                None => there.repo.is_none(),
                Some(known) => known.there.is_some_and(|(rev, then)| {
                    // Another server than the one it was the same at counts on from where
                    // it stands itself. Is that later than what is here, what was written
                    // here since may have been there, and been taken back.
                    let counts = known.server.is_empty() || known.server == server;
                    let rev = if counts {
                        Some(rev)
                    } else {
                        here.repo.map(|repo| repo.rev)
                    };
                    let later = |repo: Repo| rev.is_some_and(|rev| repo.rev > rev);
                    !there.repo.is_some_and(later)
                        && (there.repo.map_or(nothing, |repo| repo.all) == then
                            || there.repo.and_then(|repo| repo.written) == Some(known.here))
                }),
            },
    );
    // One that is there and was let go of here is still to be brought, or to be
    // left there, however well it is known.
    let comes_back = there.is_live() && here.settings == Settings::Not;
    let here_is = seen_there == (true, true);
    let there_is = been_here == (true, true) && !comes_back;

    match (here_is, there_is) {
        // What is left there of one that went on from there is not to be brought,
        // and tells nothing of what became of it. To send one there is to have it
        // take the place of that.
        _ if there.is_left_over() => {
            if going == Going::In || !here.is_live() || been_here.1 {
                Way::Ours
            } else {
                Way::Ask
            }
        }
        (true, true) => Way::Same,
        // It comes back with what was written in it here since it was let go of.
        _ if going == Going::In && comes_back && been_here == (true, true) && !seen_there.1 => {
            Way::Ours
        }
        // Where there is nothing, nothing is lost by sending it.
        _ if going == Going::Out && there.is_nothing() => Way::Ours,
        // A move that was stopped had sent the settings, and not the repo yet. That is
        // known only from `half_sent`: a repo with nothing in it may be one that the
        // account has emptied there.
        _ if going == Going::Out
            && !there.is_written()
            && half.is_some_and(|known| there.settings == known.settings) =>
        {
            Way::Ours
        }
        // What went along to one server is not deleted because it is not at
        // another. It may be, on the one it went to.
        (false, _) if going == Going::In && there.is_nothing() => {
            if with_it.is_none() && known.is_some_and(|known| known.went && here.is_as(known)) {
                Way::Ask
            } else {
                Way::Ours
            }
        }
        (true, false) => Way::Theirs,
        (false, true) => Way::Ours,
        (false, false) => Way::Ask,
    }
}

/// What is known of a space once it is the same here and at the server of this
/// address, which has `there` of it.
pub(super) fn same_now(here: &Side, there: &Side, server: &str, went: bool) -> SameAt {
    let nowhere = Tid::from_parts(0, 0).zip(Some(nothing_written()));
    SameAt {
        server: address(server),
        went,
        settings: here.settings,
        here: here.digest(),
        there: there.repo.map(|repo| (repo.rev, repo.all)).or(nowhere),
    }
}

/// Whether the repo in a space was still to come from elsewhere when the account was
/// made active here without it: see [`ON_ITS_WAY`].
pub(super) fn never_came(known: &SameAt) -> bool {
    !known.went && known.there.is_none() && known.here == ON_ITS_WAY
}

/// What is known of a space from before it is sent to a server at which nothing of it is
/// known, until the repo is there as well.
pub(super) fn half_sent(here: &Side, server: &str) -> SameAt {
    SameAt {
        there: None,
        ..same_now(here, here, server, true)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::panic)]
mod tests {
    use super::*;

    const THIS: &str = "https://other.test";
    const THIRD: &str = "https://third.test";

    /// A digest by its letter; `-` is that of nothing.
    fn digest(of: u8) -> [u8; 32] {
        if of == b'-' {
            nothing_written()
        } else {
            [of; 32]
        }
    }

    fn at(rev: u64) -> Tid {
        Tid::from_parts(rev, 0).unwrap()
    }

    fn settings(of: u8) -> Settings {
        match of {
            b'.' => Settings::Not,
            b'x' => Settings::Deleted,
            of => Settings::Live([of; 32]),
        }
    }

    /// A side by two letters: its settings, `.` if it has none and `x` if it is
    /// deleted, and its repo, `.` if there is none.
    fn side(of: &str, rev: u64, known: bool) -> Side {
        let &[one, two] = of.as_bytes() else {
            panic!("{of}")
        };
        let repo = Repo {
            rev: at(rev),
            all: digest(two),
            written: known.then(|| digest(two)),
        };
        Side {
            settings: settings(one),
            repo: (two != b'.').then_some(repo),
        }
    }

    /// What is known, by the server and three letters: the settings, and the
    /// repo here and there; there `?` if it is still to come.
    fn known(server: &str, went: bool, of: &str) -> SameAt {
        let &[one, here, there] = of.as_bytes() else {
            panic!("{of}")
        };
        SameAt {
            server: server.to_owned(),
            went,
            settings: settings(one),
            here: digest(here),
            there: (there != b'?').then(|| {
                let rev = if there == b'-' { 0 } else { 7 };
                (at(rev), digest(there))
            }),
        }
    }

    use Going::{In, Out};
    use Way::{Ask, Ours, Same, Theirs};

    #[track_caller]
    fn is(here: &str, there: &str, known: Option<&SameAt>, expected: [Way; 2]) {
        let (one, other) = (side(here, 9, true), side(there, 7, false));
        let found = [In, Out].map(|going| way(going, &one, &other, known, THIS));
        assert_eq!(
            found, expected,
            "{here} here, {there} there, known {known:?}"
        );
    }

    #[test]
    fn of_what_nothing_is_known_only_the_same_and_the_only_one_need_no_question() {
        for (here, there, expected) in [
            // Somebody else's space.
            ("..", "..", [Same, Same]),
            ("..", ".a", [Theirs, Theirs]),
            (".a", "..", [Ours, Ours]),
            (".a", ".a", [Same, Same]),
            (".a", ".b", [Ask, Ask]),
            // A repo with nothing in it is something that was made.
            (".-", ".a", [Ask, Ask]),
            (".a", ".-", [Ask, Ask]),
            ("..", ".-", [Theirs, Theirs]),
            // One of the account's own. There it is gone when it is not there.
            ("..", "sa", [Theirs, Theirs]),
            ("sa", "x.", [Ours, Ours]),
            ("sa", "sa", [Same, Same]),
            ("sa", "ta", [Ask, Ask]),
            ("sa", "sb", [Ask, Ask]),
            ("x.", "x.", [Same, Same]),
            ("x.", "sa", [Ask, Ask]),
            // What is left of it here, which is another than what is there.
            (".b", "sa", [Ask, Ask]),
            (".a", "sa", [Theirs, Theirs]),
        ] {
            is(here, there, None, expected);
        }
    }

    #[test]
    fn whoever_has_changed_nothing_since_gives_way() {
        for went in [false, true] {
            let far = known(THIS, went, ".aA");
            for (here, there, expected) in [
                (".a", ".A", [Same, Same]),
                (".a", ".b", [Theirs, Theirs]),
                (".b", ".A", [Ours, Ours]),
                (".b", ".c", [Ask, Ask]),
                // Both have come to the same by themselves.
                (".b", ".b", [Same, Same]),
                // Emptied at one of them, or gone.
                (".-", ".A", [Ours, Ours]),
                (".a", ".-", [Theirs, Theirs]),
                (".b", ".-", [Ask, Ask]),
                (".-", ".b", [Ask, Ask]),
                (".-", ".-", [Same, Same]),
                (".-", "..", [Same, Same]),
                // It is sent again where it is gone, and it is no question where
                // it is newer here.
                (".a", "..", [Theirs, Ours]),
                (".b", "..", [Ours, Ours]),
            ] {
                is(here, there, Some(&far), expected);
            }
            let own = known(THIS, went, "saA");
            for (here, there, expected) in [
                ("sa", "sA", [Same, Same]),
                ("sa", "tA", [Theirs, Theirs]),
                // It may have gone along when the account left here, and been taken
                // back there: nothing tells of that.
                ("ta", "sA", [Ask, Ours]),
                ("ta", "uA", [Ask, Ask]),
                ("ta", "tA", [Same, Same]),
                ("sb", "tA", [Ask, Ask]),
                ("ta", "sb", [Ask, Ask]),
                // Let go of here. What was written in what was left of it stays.
                (".a", "sA", [Theirs, Theirs]),
                (".b", "sA", [Ours, Ask]),
                (".b", "tA", [Ask, Ask]),
                (".b", "sc", [Ask, Ask]),
                // Deleted at one of them.
                ("sa", "x.", [Theirs, Ours]),
                ("sb", "x.", [Ours, Ours]),
                ("x.", "sA", [Ours, Ours]),
                ("x.", "tA", [Ask, Ask]),
                ("x.", "x.", [Same, Same]),
                // Let go of here: it is there, and nowhere else.
                (".a", "sA", [Theirs, Theirs]),
                (".a", "tb", [Theirs, Theirs]),
                (".a", "x.", [Theirs, Ours]),
            ] {
                is(here, there, Some(&own), expected);
            }
        }
    }

    /// It was the same at another server, or one that nobody named. What is
    /// there is known all the same, if it is what came by here. What is here is
    /// not: this one may never have seen it.
    #[test]
    fn what_was_the_same_elsewhere_tells_of_what_is_there_and_not_of_what_is_here() {
        for server in [THIRD, ""] {
            for went in [false, true] {
                let far = known(server, went, ".aA");
                // What went along is asked about where nobody has it, and what
                // was brought is kept.
                let gone = if went { Ask } else { Ours };
                for (here, there, expected) in [
                    (".a", ".A", [Same, Same]),
                    (".b", ".A", [Ours, Ours]),
                    (".a", ".a", [Same, Same]),
                    (".a", ".b", [Ask, Ask]),
                    (".a", ".-", [Ask, Ask]),
                    (".a", "..", [gone, Ours]),
                    (".b", "..", [Ours, Ours]),
                ] {
                    is(here, there, Some(&far), expected);
                }
                let own = known(server, went, "saA");
                for (here, there, expected) in [
                    ("sa", "sA", [Same, Same]),
                    ("sb", "sA", [Ours, Ours]),
                    ("sa", "tA", [Ask, Ask]),
                    ("sa", "x.", [gone, Ours]),
                    (".a", "x.", [gone, Ours]),
                    ("ta", "x.", [Ours, Ours]),
                    ("x.", "sA", [Ours, Ours]),
                ] {
                    is(here, there, Some(&own), expected);
                }
            }
        }
        // It was the same elsewhere, and at the one that is asked it has been written to
        // since it was here last.
        let far = known(THIRD, true, ".aA");
        let (here, there) = (side(".b", 9, true), side(".A", 10, false));
        for going in [In, Out] {
            assert_eq!(way(going, &here, &there, Some(&far), THIS), Ask);
        }
        // An identity that names another server than the one that is asked.
        let far = known(THIS, true, ".aA");
        let (here, there) = (side(".a", 9, true), side(".b", 7, false));
        assert_eq!(way(In, &here, &there, Some(&far), ""), Ask);
        let unnamed = known("", true, ".aA");
        assert_eq!(way(In, &here, &there, Some(&unnamed), ""), Ask);
    }

    /// One of the account's own that went on to another server from there: what was
    /// written in it is there still, and the space is not. It was not deleted.
    #[test]
    fn what_is_left_there_of_a_space_that_went_on_is_not_brought_and_not_replaced_unasked() {
        for server in [THIS, THIRD] {
            let own = known(server, true, "saA");
            for (here, there, out) in [
                ("sa", "xA", Ours),
                ("tb", "xA", Ours),
                ("sb", "xb", Ours),
                ("sa", "xb", Ask),
                ("tb", "xc", Ask),
                // Nothing is sent of what is not here.
                (".a", "xA", Ours),
                (".a", "xb", Ours),
                ("x.", "xb", Ours),
            ] {
                is(here, there, Some(&own), [Ours, out]);
            }
        }
        is("sa", "xa", None, [Ours, Ours]);
        is("sa", "xb", None, [Ours, Ask]);
    }

    #[test]
    fn a_server_that_was_put_back_to_an_older_copy_is_not_believed() {
        let far = known(THIS, true, ".aA");
        let here = side(".a", 9, true);
        for (rev, expected) in [(6, Ask), (7, Theirs), (8, Theirs)] {
            let there = side(".b", rev, false);
            for going in [In, Out] {
                assert_eq!(way(going, &here, &there, Some(&far), THIS), expected);
            }
        }
    }

    /// Another server has fetched what is here, and something of it was deleted there
    /// again. Only the revision tells that the repo has been written to.
    #[test]
    fn what_is_there_as_it_was_and_was_written_to_since_is_asked_about() {
        for (server, later) in [(THIS, Ask), ("", Ask), (THIRD, Ours)] {
            let far = known(server, false, ".aA");
            for (rev, expected) in [(6, Ours), (7, Ours), (8, later)] {
                // One that was put back knows nothing, and is known all the same.
                let (here, there) = (side(".b", 9, true), side(".A", rev, false));
                for going in [In, Out] {
                    assert_eq!(way(going, &here, &there, Some(&far), THIS), expected);
                }
                // Nobody has to be asked where what is here has not been changed.
                let here = side(".a", 9, true);
                assert_eq!(way(In, &here, &there, Some(&far), THIS), Same);
            }
        }
    }

    /// The settings have come, and the repo has not: what is there of it is not
    /// known, and what is here is what was here before.
    #[test]
    fn of_half_a_copy_the_other_half_is_still_to_come() {
        let half = known(THIS, false, "sa?");
        is("sa", "sb", Some(&half), [Theirs, Theirs]);
        is("sa", "sa", Some(&half), [Same, Same]);
        is("sb", "sc", Some(&half), [Ask, Ask]);
    }

    /// A move out that was stopped after the settings were sent: there is no repo
    /// there, or one of what that server writes itself.
    #[test]
    fn a_space_that_was_made_there_and_not_filled_yet_is_filled() {
        let here = side("sa", 9, true);
        let half = half_sent(&here, THIS);
        assert_eq!(half, known(THIS, true, "sa?"));
        let mut own = side("sp", 7, false);
        assert_eq!(way(Out, &here, &own, Some(&half), THIS), Ask);
        own.repo.as_mut().unwrap().written = Some(nothing_written());
        for mut there in [side("s.", 7, false), side("s-", 7, false), own] {
            assert_eq!(way(Out, &here, &there, Some(&half), THIS), Ours);
            // What was changed here since goes along, also that it was deleted.
            for since in ["sb", "tb", "x."] {
                let since = side(since, 9, true);
                assert_eq!(way(Out, &since, &there, Some(&half), THIS), Ours);
            }
            // Without that it may have been emptied there. But an emptied repo is still
            // there, so where there is none that server may have been put back to a copy.
            let filled = known(THIS, true, "saA");
            let expected = if there.repo.is_some() { Theirs } else { Ask };
            for going in [In, Out] {
                assert_eq!(way(going, &here, &there, Some(&filled), THIS), expected);
            }
            if there.repo.is_some() {
                assert_eq!(way(Out, &here, &there, None, THIS), Ask);
            }
            // Who is in it is another there: that is not of this move.
            there.settings = settings(b't');
            assert_eq!(way(Out, &here, &there, Some(&half), THIS), Ask);
        }
        // Nothing of it need have got there, so what is here is not known there.
        is("sa", "sb", Some(&half), [Ask, Ask]);
        is("sa", "tb", Some(&half), [Ask, Ask]);
        is("sa", "..", Some(&half), [Ours, Ours]);
        is("sa", "sa", Some(&half), [Same, Same]);
    }

    /// A move out that was stopped, to a server that had the space before. What was
    /// changed here for it may be there, and may have been taken back here since.
    #[test]
    fn what_was_here_before_something_was_sent_is_not_known_to_be_there() {
        let mut going = known(THIS, true, "saA");
        going.here = ON_ITS_WAY;
        for (here, there, expected) in [
            // Nothing had got there. What is there is known as well as it was.
            ("sa", "sA", [Ours, Ours]),
            ("sb", "sA", [Ours, Ours]),
            // Something had.
            ("sa", "sb", [Ask, Ask]),
            ("sa", "tA", [Ask, Ask]),
            ("sb", "sb", [Same, Same]),
            ("tb", "tb", [Same, Same]),
        ] {
            is(here, there, Some(&going), expected);
        }
        assert!(!side("s.", 9, true).is_as(&going));
    }

    /// Each server writes some of a repo itself, and need not write it alike.
    #[test]
    fn what_a_server_writes_itself_makes_no_difference() {
        let mut here = side("sa", 9, true);
        here.repo.as_mut().unwrap().all = digest(b'h');
        let mut there = side("st", 7, false);
        assert_eq!(way(Out, &here, &there, None, THIS), Ask);
        there.repo.as_mut().unwrap().written = Some(digest(b'a'));
        assert_eq!(way(Out, &here, &there, None, THIS), Same);
        // One that writes none of it.
        assert_eq!(way(In, &here, &side("sa", 7, false), None, THIS), Same);
        // What is there is what went, though the settings are written there in
        // another way now.
        let went = known(THIS, true, "saA");
        here.repo.as_mut().unwrap().written = Some(digest(b'b'));
        assert_eq!(way(Out, &here, &there, Some(&went), THIS), Ours);
    }

    #[test]
    fn what_is_known_afterwards_is_what_makes_it_the_same() {
        for (here, there) in [("sa", "sa"), (".a", ".b"), (".-", ".."), ("x.", "x.")] {
            let (here, there) = (side(here, 9, true), side(there, 7, false));
            let known = same_now(&here, &there, "HTTPS://Other.test/", true);
            assert_eq!(known.server, THIS);
            for going in [In, Out] {
                assert_eq!(way(going, &here, &there, Some(&known), THIS), Same);
            }
        }
    }
}
