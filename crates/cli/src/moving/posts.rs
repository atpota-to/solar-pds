//! What another server has of an account's public posts, and of its preferences,
//! that a move out would put what is here in the place of: how `move-out` looks at
//! that and asks, and the `bring-posts` command, which fetches it.
//!
//! What has been written there since both servers were last known to have the same
//! is told by [`Store::compare_repo`]. For that, each move keeps here what both have:
//! `into` once the repo is copied, and `out` before it is sent and once it is there.

use super::remote::{Failed, Remote, object, text_of};
use super::{address_given, from_there, password_from_stdin, recommended, typed, writes_open};
use crate::letting::shown;
use crate::{USAGE, account_of, now_micros, open};
use solarpds_drisl::{Cid, Value};
use solarpds_fetch::Opened;
use solarpds_repo::blob_refs;
use solarpds_repo::plc::State;
use solarpds_server::age;
use solarpds_server::identity::{address, unended};
use solarpds_store::{
    Account, Compared, Difference, Differs, Elsewhere, Expect, ImportError, RecordWrite, Since,
    Stand, Store, WriteError, preferences_digest,
};
use solarpds_syntax::Tid;
use std::io::{Seek, copy};

/// How many records are named of those that differ in one way. The others are only
/// counted.
const TOLD: u32 = 5;
/// How many records are brought in one commit at most, and with how many bytes. A
/// relay takes twice as many, and four times the bytes.
const AT_ONCE: usize = 100;
/// See [`AT_ONCE`].
const BYTES_AT_ONCE: usize = 500_000;

/// An account's public repo and preferences at another server.
pub(super) struct Posts<'a> {
    /// The store here.
    pub(super) store: &'a Store,
    /// Its path, as it was given.
    pub(super) path: &'a str,
    /// The account.
    pub(super) account: &'a Account,
    /// The other server, with a session there.
    pub(super) at: &'a Remote,
    /// Its address, as the account's identity names it or would name it, by which it
    /// is known here. Empty if it does not say: then nothing is known of it.
    pub(super) server: String,
}

/// Why those there stay if the owner says so.
const ASKED: &str = "as --leave-preferences asks";

/// What a server has of an account's public posts, held against those here.
pub(super) struct Found {
    /// Where the repo stands there.
    pub(super) stand: Option<Stand>,
    /// What the owner is to say or do if what is here is to take its place, where something
    /// there would be lost by that.
    pub(super) lost: Option<String>,
    /// Whether it does not have just the records that are here.
    pub(super) differs: bool,
}

/// What `move-out` is told to do about preferences, where both have changed.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Preferences {
    /// Nothing: it asks.
    #[default]
    Ask,
    /// Nothing, and the account has moved: those there are later than those here, or they are
    /// from a copy that the server was put back to. It asks wherever they are others.
    AskOnceMoved,
    /// Those here take the place of those there.
    Replace,
    /// Those there stay.
    Leave,
}

/// What is to become of the preferences.
enum Way {
    /// Those here are sent, in the place of those there with this digest.
    Send(Vec<Value>, Option<Cid>),
    /// They are the same at both already, or there are none here.
    Same,
    /// Those there stay, and this is why.
    Stay(String),
    /// It cannot be seen what is there, for this reason.
    Unseen(String),
    /// Both have been changed, or it cannot be told which.
    Ask,
}

impl<'a> Posts<'a> {
    /// Where the repo stands there. `None` if there is none.
    pub(super) fn stand(&self) -> Result<Option<Stand>, Failed> {
        let did = self.account.did.as_str();
        let latest = match self
            .at
            .get("com.atproto.sync.getLatestCommit", &[("did", did)])
        {
            Err(why) if why.is("RepoNotFound") => return Ok(None),
            latest => latest?,
        };
        match stand(&latest) {
            None => Err(Failed::odd(format!(
                "{} names no commit of {did}'s repo",
                self.at.base
            ))),
            stand => Ok(stand),
        }
    }

    /// What can be told if the repo stands there like this. If all that it has is known here,
    /// that is noted.
    pub(super) fn since(&self, now: Stand) -> Result<Since, String> {
        let since = self.store.stands_elsewhere(self.account, &self.server, now);
        since.map_err(|e| e.to_string())
    }

    /// Holds the repo there against the one here. `None` if all that it has is known
    /// here.
    fn compare(&self, now: Stand) -> Result<Option<Compared<'a>>, String> {
        let (did, at) = (self.account.did.as_str(), &self.at.base);
        let method = "com.atproto.sync.getRepo";
        // What is new there goes to a file first, for only one of them to be read at a
        // time.
        let mut new = match self.since(now)? {
            Since::Nothing => return Ok(None),
            Since::Unknown => None,
            Since::Changed(there) => match self
                .at
                .open(method, &[("did", did), ("since", &there.to_string())])
            {
                Ok(mut new) => {
                    let mut file = self.store.scratch().map_err(|e| e.to_string())?;
                    copy(&mut new.body, &mut file)
                        .and_then(|_| file.rewind())
                        .map_err(|e| format!("reading {did}'s repo from {at}: {e}"))?;
                    Some(file)
                }
                // It does not know what it is asked. One that is busy is asked again.
                Err(e) if matches!(e.status, Some(400..=407 | 409..=428 | 501)) => None,
                Err(e) => return Err(e.words),
            },
        };
        let mut all = self.at.open(method, &[("did", did)])?;
        let new = new.as_mut().map(|file| file as _);
        let compared = self
            .store
            .compare_repo(self.account, &self.server, now, &mut all.body, new);
        compared.map(Some).map_err(|e| self.unread(&e, &mut all))
    }

    /// Why the repo there could not be held against the one here.
    fn unread(&self, why: &ImportError, answer: &mut Opened) -> String {
        let (did, at) = (&self.account.did, &self.at.base);
        if let ImportError::Changed = why {
            return format!(
                "{did} was written to at {at} while what is there was looked at: run this same \
                 command again"
            );
        }
        let cut = answer.body.failure().map(|f| f.to_string());
        format!(
            "{did}'s repo at {at}: {}",
            cut.unwrap_or_else(|| why.to_string())
        )
    }

    /// Holds the repo there against the one here, whatever is known of it.
    fn hold(&self, now: Stand) -> Result<Compared<'a>, String> {
        let did = self.account.did.as_str();
        let mut all = self.at.open("com.atproto.sync.getRepo", &[("did", did)])?;
        let compared =
            self.store
                .compare_repo(self.account, &self.server, now, &mut all.body, None);
        compared.map_err(|e| self.unread(&e, &mut all))
    }

    /// Says which records are here and not at the server that the account has moved to, or not
    /// like this.
    pub(super) fn say_what_is_only_here(&self) -> Result<(), String> {
        let Some(now) = self.stand()? else {
            return Err(format!("{} has no repo of it", self.at.base));
        };
        if now.commit == self.account.commit {
            return Ok(());
        }
        let only_here = self.hold(now)?.not_as_here(TOLD as usize);
        let (count, some) = only_here.map_err(|e| e.to_string())?;
        if count != 0 {
            let (did, at) = (&self.account.did, &self.at.base);
            println!(
                "{count} of {did}'s records are in this store and not at {at}, or not like this: \
                 {}. They were deleted or changed there, or it was put back to a copy from before it \
                 had them. For that `solarpds app-password {} {did} create <name>` makes a password \
                 here, and with it `solarpds bring-posts <store> {did} --from <this server> \
                 --password - --all` fetches at that machine those that are not there, if it is a \
                 Solar PDS, and names the others. Delete nothing here before",
                names(&some, count),
                typed(self.path)
            );
        }
        Ok(())
    }

    /// Whether a repo that is about to take the place of the one here lacks something that is
    /// not known to have been there. Says what, if so. `now` is where it stands.
    pub(super) fn only_ever_here(&self, now: Stand) -> Result<Option<String>, String> {
        let compared = self.hold(now)?;
        let (count, some) = compared
            .only_ever_here(TOLD as usize)
            .map_err(|e| e.to_string())?;
        Ok((count != 0).then(|| names(&some, count)))
    }

    /// Looks at what is there and would be gone if what is here took its place. Says
    /// all that there is to say of it. Nothing has been changed by then. To an account that
    /// `has_left` nothing can be brought, nor written.
    pub(super) fn look(&self, has_left: bool) -> Result<Found, String> {
        let (did, to) = (self.account.did.as_str(), self.at.base.as_str());
        let looked = || {
            let Some(now) = self.stand()? else {
                return Ok((None, None));
            };
            Ok::<_, String>((Some(now), self.compare(now)?))
        };
        let (stand, compared) = looked().map_err(|why| {
            format!(
                "{}. So it is not known what {to} has of {did}'s public posts, and this move would \
                 put what is here in their place: nothing was changed. If this stays so, and what \
                 is there is not needed, --replace-posts moves without looking",
                unended(&why)
            )
        })?;
        let mut found = Found {
            stand,
            lost: None,
            differs: stand.is_none_or(|now| now.commit != self.account.commit),
        };
        let Some(compared) = compared else {
            return Ok(found);
        };
        // It may have a record as it was here before, or one that has been deleted here since,
        // and nothing below tells of either.
        found.differs = compared.data != self.account.data;
        let mut brings = Vec::new();
        for how in [Differs::New, Differs::Changed, Differs::Only] {
            brings.push(self.tell(&compared, how)?);
        }
        let mut stay = 0;
        for how in [Differs::Deleted, Differs::Both] {
            stay += self.tell(&compared, how)?;
        }
        let only_here = self.tell(&compared, Differs::OnlyHere)?;
        let only = brings.pop().unwrap_or_default();
        let sure: u64 = brings.iter().sum();
        if sure + only + stay == 0 {
            // What may have been deleted there is said again if the move is not made.
            if only_here == 0 {
                compared.settle().map_err(|e| e.to_string())?;
            }
            return Ok(found);
        }
        let mut ways = Vec::new();
        if !has_left && sure + only != 0 {
            ways.push(format!(
                "`solarpds bring-posts {} {did} {} --password -{}` fetches here what was \
                 written there{}. ",
                typed(self.path),
                from_there(to),
                if only == 0 { "" } else { " --all" },
                if only == 0 {
                    ""
                } else {
                    ", and with --all also what may have been deleted here"
                }
            ));
        }
        if !has_left && stay != 0 {
            ways.push(
                "What is at both, or was deleted there, is for its owner to decide: it can be \
                 changed or deleted here, in an app, to be as it is there. "
                    .to_owned(),
            );
        }
        found.lost = Some(format!(
            "this move would put what is here in the place of what {to} has of {did}'s public posts, \
             and what is said of them above would be lost. {}If all is here as it is to be, \
             --replace-posts moves without looking at what is there",
            ways.concat()
        ));
        Ok(found)
    }

    /// Says how many records differ in one way, with the names of some, and gives how
    /// many they are.
    fn tell(&self, compared: &Compared<'_>, how: Differs) -> Result<u64, String> {
        let all = compared.count(how).map_err(|e| e.to_string())?;
        if all == 0 {
            return Ok(0);
        }
        let (did, at) = (&self.account.did, &self.at.base);
        let some = compared.some(how, None, TOLD).map_err(|e| e.to_string())?;
        let what = match how {
            Differs::New => format!(
                "were written at {at}, or changed there, since it last had the same as this server, \
                 and are not here"
            ),
            Differs::Changed => {
                format!("were changed at {at} since, and are here as they were before")
            }
            Differs::Deleted => {
                format!("were deleted at {at} since, and are still here")
            }
            Differs::Only => format!(
                "are at {at} and not here, and it is not known whether they were written there or \
                 deleted here"
            ),
            Differs::Both => format!(
                "are at {at} and here and do not say the same, and it is not known which of the two \
                 is to stay"
            ),
            Differs::OnlyHere => format!(
                "are here and not at {at}, and it is not known whether they were written here or \
                 deleted there. A move takes them there. Whatever is to be gone is to be deleted \
                 in an app: here before the move, or at {at} after it"
            ),
        };
        println!("{all} of {did}'s records {what}: {}", names(&some, all));
        Ok(all)
    }

    /// Notes that the repo is about to be sent there as it stands here, and gives its
    /// commit.
    pub(super) fn sending(&self) -> Result<Cid, String> {
        let sent = self.store.sending_elsewhere(self.account, &self.server);
        sent.map_err(|e| e.to_string())
    }

    /// Notes that what was sent is there: the server took it.
    pub(super) fn arrived(&self) -> Result<(), String> {
        let noted = self.store.arrived_elsewhere(self.account, &self.server);
        noted.map_err(|e| e.to_string())
    }

    /// Notes that nothing is known of what is there: the account was only made there
    /// now.
    pub(super) fn forget(&self) -> Result<(), String> {
        let forgot = self.store.forget_elsewhere(self.account, &self.server);
        forgot.map_err(|e| e.to_string())
    }

    /// The digest of the preferences that both had when they last had the same, and of
    /// those that came here since from somewhere: see [`Elsewhere::given`].
    fn last_preferences(&self) -> Result<(Option<Cid>, Option<Cid>), String> {
        let known = self.store.elsewhere(self.account, &self.server);
        let Elsewhere {
            preferences, given, ..
        } = known.map_err(|e| e.to_string())?;
        Ok((preferences, given))
    }

    /// Notes that both have these preferences.
    pub(super) fn same_preferences(&self, digest: Option<Cid>) -> Result<(), String> {
        self.store
            .same_preferences_elsewhere(self.account, &self.server, digest)
            .map_err(|e| e.to_string())
    }

    /// Puts the preferences that are there in the place of those here, for an account that
    /// is on its way here. If it is not the first time in this move, only where those here
    /// are not known to have been changed here since. The inner error is that server's.
    ///
    /// A birth date that is kept here stays if none comes, and that is said: it may have
    /// been given here, and the reference shows its own to a session of the main password
    /// only. One that comes is spoken of wherever preferences were kept here without it: it
    /// may have been changed here since an earlier run, or taken out.
    pub(super) fn bring_preferences(&self, again: bool) -> Result<Result<(), String>, String> {
        let fault = |e: solarpds_store::Error| e.to_string();
        let there = match self.theirs() {
            Ok(there) => there,
            Err(e) => return Ok(Err(e.words)),
        };
        let Some(Value::Array(list)) = there.get("preferences") else {
            return Ok(Ok(()));
        };
        let here = self.store.preferences(self.account).map_err(fault)?;
        let were_any = here.is_some();
        let here = match here.as_deref().map(Value::decode) {
            Some(Ok(Value::Array(here))) => here,
            _ => Vec::new(),
        };
        let (did, at) = (&self.account.did, &self.at.base);
        let (dates, theirs) = (age::dated(&here), age::dated(list));
        let is_news = were_any && !theirs.is_empty() && dates != theirs;
        let mut all = Vec::new();
        if theirs.is_empty() && !dates.is_empty() {
            println!(
                "the birth date kept here for {did} stays: none came from {at}, which may not show \
                 it to an app password"
            );
            all = dates;
        }
        all.extend_from_slice(list);
        let (digest, whole) = (preferences_digest(list), preferences_digest(&all));
        let here = preferences_digest(&here);
        let (last, given) = self.last_preferences()?;
        let copied = given.or(last);
        if again {
            // If it is not known what was copied, nothing may have been, and the account was
            // in use there. That there are none there is no reason to lose any then.
            if here == whole || (copied.is_none() && digest.is_none()) {
                return Ok(Ok(()));
            }
            if copied.is_some() && here != copied {
                return Ok(if digest == copied {
                    Ok(())
                } else {
                    Err("they were changed here as well, and those here stay".into())
                });
            }
        }
        let mut bytes = Vec::new();
        if Value::Array(all).encode(&mut bytes) {
            self.store
                .bring_preferences(self.account, &bytes)
                .map_err(fault)?;
            // If that server had just what is here, it had the birth date too.
            self.same_preferences(if here == last { whole } else { digest })?;
            if is_news {
                println!(
                    "the birth date kept here for {did} is the one from {at} now: \
                     `solarpds birth-date {} {did}` shows it, sets another with yyyy-mm-dd after \
                     it, and takes it out with remove after it",
                    typed(self.path)
                );
            }
        }
        Ok(Ok(()))
    }

    /// The digest of the preferences here.
    pub(super) fn preferences_here(&self) -> Result<Option<Cid>, String> {
        let here = self.store.preferences(self.account);
        let here = here.map_err(|e| e.to_string())?;
        Ok(match here.as_deref().map(Value::decode) {
            Some(Ok(Value::Array(here))) => preferences_digest(&here),
            _ => None,
        })
    }

    /// The preferences there, as that server answers.
    fn theirs(&self) -> Result<Value, Failed> {
        self.at
            .get_with_patience("app.bsky.actor.getPreferences", &[])
    }

    /// What is to become of the preferences.
    fn way(&self, told: Preferences) -> Result<Way, String> {
        let here = self.store.preferences(self.account);
        let here = match here.map_err(|e| e.to_string())? {
            Some(bytes) => Value::decode(&bytes).map_err(|e| e.to_string())?,
            None => return Ok(Way::Same),
        };
        let Value::Array(here) = here else {
            return Ok(Way::Same);
        };
        // What is there, and what that is with the birth date from here, if none is shown: a
        // server shows it to some only, and then it is not known whether it is another there.
        let (there, dated) = match self.theirs() {
            Ok(there) => match there.get("preferences") {
                Some(Value::Array(list)) => {
                    let mut all = match age::dated(list).is_empty() {
                        true => age::dated(&here),
                        false => Vec::new(),
                    };
                    all.extend_from_slice(list);
                    (preferences_digest(list), preferences_digest(&all))
                }
                _ => (None, None),
            },
            // A server that has no AppView may not keep any. That is seen when they are
            // sent.
            Err(why) if why.no_such_method() => return Ok(Way::Send(here, None)),
            Err(why) => {
                return Ok(match told {
                    Preferences::Ask | Preferences::AskOnceMoved => Way::Unseen(why.words),
                    Preferences::Replace => Way::Send(here, None),
                    Preferences::Leave => Way::Stay(ASKED.into()),
                });
            }
        };
        let ours = preferences_digest(&here);
        let (last, given) = self.last_preferences()?;
        let has_moved = told == Preferences::AskOnceMoved;
        // Without any there, and none that both ever had, there is nothing to be lost.
        let is_none = there.is_none() && (has_moved || last.is_none() && given.is_none());
        let is_known = [there, dated]
            .iter()
            .any(|it| *it == last || (given.is_some() && *it == given));
        Ok(if ours == there {
            if ours != last || given.is_some() {
                self.same_preferences(ours)?;
            }
            Way::Same
        } else if told == Preferences::Leave {
            Way::Stay(ASKED.into())
        } else if is_none || is_known || ours == dated || told == Preferences::Replace {
            Way::Send(here, there)
        } else if ours == last && given.is_none() && !has_moved {
            Way::Stay("they were changed there since, and not here".into())
        } else {
            Way::Ask
        })
    }

    /// Whether the owner is to say which preferences are to stay, and how.
    pub(super) fn ask_preferences(&self, told: Preferences) -> Result<Option<String>, String> {
        let (did, to) = (&self.account.did, &self.at.base);
        match self.way(told)? {
            Way::Ask => {}
            Way::Unseen(why) => {
                return Ok(Some(format!(
                    "it is not known which preferences {to} has for {did}, such as the feeds pinned \
                     and the words muted, and whether they are later than those here: {}. If this \
                     stays so, give --replace-preferences to put those from here in their place, or \
                     --leave-preferences to go on with those that are there",
                    unended(&why)
                )));
            }
            Way::Send(..) | Way::Same | Way::Stay(_) => return Ok(None),
        }
        let why = match self.last_preferences()? {
            (Some(_), None) if told == Preferences::Ask => {
                "both have been changed since they were last the same"
            }
            _ => "it is not known which of them are the later",
        };
        Ok(Some(format!(
            "{to} has other preferences for {did} than this server, such as the feeds pinned and the \
             words muted, and {why}: give --replace-preferences to put those from here in their \
             place, or --leave-preferences to go on with those that are there"
        )))
    }

    /// Sends the preferences, unless those there are to stay, and gives the digest of those
    /// that are here. If they cannot be sent that is an error, but for a server that has no
    /// such method: nobody else has them, and an account that has left is soon deleted here.
    pub(super) fn send_preferences(&self, told: Preferences) -> Result<Option<Cid>, String> {
        let to = &self.at.base;
        // Before it is seen what is to be done: what is changed after this has not been sent.
        let here = self.preferences_here()?;
        let (list, there) = match self.way(told)? {
            Way::Same => return Ok(here),
            Way::Stay(why) => {
                println!("the preferences at {to} stay as they are: {why}");
                return Ok(here);
            }
            Way::Ask => {
                println!(
                    "the preferences at {to} stay as they are: they were changed there while this \
                     was under way"
                );
                return Ok(here);
            }
            Way::Unseen(why) => {
                return Err(format!(
                    "it cannot be seen whether the preferences at {to} were changed while this was \
                     under way: {why}"
                ));
            }
            Way::Send(list, there) => (list, there),
        };
        let digest = preferences_digest(&list);
        // The answer may not come, and those that are there then are from here.
        self.store
            .sending_preferences_elsewhere(self.account, &self.server, there, digest)
            .map_err(|e| e.to_string())?;
        let sent = object(vec![("preferences", Value::Array(list))]);
        let send = &mut || self.at.post("app.bsky.actor.putPreferences", &sent);
        match Remote::with_patience(send) {
            Ok(_) => self.same_preferences(digest)?,
            Err(e) if e.no_such_method() => {
                println!("the preferences were not sent: {}", e.words);
            }
            Err(e) => {
                return Err(format!(
                    "the preferences were not sent, such as the feeds pinned and the words muted: \
                     {}. Run this same command again, or with --leave-preferences to go without them",
                    unended(&e.words)
                ));
            }
        }
        Ok(here)
    }

    /// Brings here what is there and not here, in commits of some records each, and
    /// gives how many were brought. What cannot be taken is said, and counted in `left`.
    fn bring(
        &self,
        compared: &Compared<'_>,
        how: Differs,
        left: &mut u64,
    ) -> Result<usize, String> {
        let fault = |e: solarpds_store::Error| e.to_string();
        let (mut brought, mut last) = (0, None);
        let mut waiting: Vec<(Difference, Vec<u8>)> = Vec::new();
        loop {
            let next = compared.some(how, last.as_ref(), 1).map_err(fault)?.pop();
            let there = next.as_ref().and_then(|one| one.there);
            let found = match &there {
                Some(cid) => compared.record(cid).map_err(fault)?,
                None => None,
            };
            let is_lost = there.is_some() && found.is_none();
            let bytes = found.unwrap_or_default();
            let size: usize = waiting.iter().map(|(_, bytes)| bytes.len()).sum();
            if next.is_none() || waiting.len() == AT_ONCE || size + bytes.len() > BYTES_AT_ONCE {
                self.write(&mut waiting, left)?;
                for (one, _) in waiting.drain(..) {
                    compared.brought(how, &one).map_err(fault)?;
                    brought += 1;
                }
            }
            let Some(one) = next else {
                return Ok(brought);
            };
            last = Some(one.clone());
            let why = if is_lost {
                Some(format!(
                    "{} has its name and not what it says, so nothing of it is lost with a move \
                     that is told --replace-posts",
                    self.at.base
                ))
            } else {
                self.fetch_blobs(&bytes)?
            };
            match why {
                None => waiting.push((one, bytes)),
                Some(why) => {
                    not_brought(&one, &why);
                    *left += 1;
                }
            }
        }
    }

    /// Fetches the blobs that a record names and that are not here. Gives why the record
    /// cannot be brought, if one of them cannot be had.
    fn fetch_blobs(&self, record: &[u8]) -> Result<Option<String>, String> {
        let did = self.account.did.as_str();
        for blob in blob_refs(record).unwrap_or_default() {
            let held = self.store.blob(self.account, &blob.cid);
            if held.map_err(|e| e.to_string())?.is_some() {
                continue;
            }
            let cid = blob.cid.to_string();
            let asked = [("did", did), ("cid", cid.as_str())];
            let mut body = match self.at.open("com.atproto.sync.getBlob", &asked) {
                Ok(opened) => opened.body,
                // One that is asked too much has not said that it does not have it.
                Err(refused) if refused.status.is_some() && !refused.is_too_much() => {
                    return Ok(Some(refused.words));
                }
                Err(e) => return Err(e.words),
            };
            let now = now_micros()?;
            let taken = self
                .store
                .upload_blob(self.account, &mut body, &blob.mime, now);
            // Whether it is the one that was asked for is seen when the record is written.
            if let Err(e) = taken {
                let why = body.failure().map(|f| f.to_string());
                let why = why.unwrap_or_else(|| e.to_string());
                return Err(format!("blob {cid}: {}", shown(Some(&why), "")));
            }
        }
        Ok(None)
    }

    /// Writes what is waiting in one commit, but for what this server does not take. What
    /// is waiting after that was written.
    fn write(
        &self,
        waiting: &mut Vec<(Difference, Vec<u8>)>,
        left: &mut u64,
    ) -> Result<(), String> {
        let did = self.account.did.as_str();
        while !waiting.is_empty() {
            let writes: Vec<RecordWrite<'_>> = waiting
                .iter()
                .map(|(one, record)| {
                    let (collection, rkey) = (one.collection.as_str(), one.rkey.as_str());
                    match one.here {
                        None => RecordWrite::Create {
                            collection,
                            rkey,
                            record,
                        },
                        Some(_) => RecordWrite::Update {
                            collection,
                            rkey,
                            record,
                        },
                    }
                })
                .collect();
            // An app may have written here since the two were held against each other.
            let expect = Expect {
                commit: None,
                records: waiting
                    .iter()
                    .map(|(one, _)| one.here)
                    .enumerate()
                    .collect(),
                // What came is what the other server has, doubles and all.
                is_only_one: false,
            };
            match self
                .store
                .write_expecting(did, &writes, now_micros()?, &expect)
            {
                Ok(_) => return Ok(()),
                Err(
                    ref why @ (WriteError::InvalidRecord(at, _)
                    | WriteError::BlobNotFound(at, _)
                    | WriteError::BlobDiffers(at, ..)),
                ) if at < waiting.len() => {
                    let (one, _) = waiting.remove(at);
                    not_brought(&one, &why.to_string());
                    *left += 1;
                }
                Err(WriteError::Swap(why)) => {
                    return Err(format!(
                        "{did} was written to here meanwhile ({why}): run this same command again"
                    ));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }
}

/// Where a server says that an account's repo stands.
pub(super) fn stand(latest: &Value) -> Option<Stand> {
    Some(Stand {
        commit: Cid::parse(text_of(latest, "cid")?).ok()?,
        rev: Tid::parse(text_of(latest, "rev")?).ok()?,
    })
}

/// Says why a record was not brought. That can have in it what the record says of itself.
fn not_brought(one: &Difference, why: &str) {
    println!("{} was not brought: {}", name(one), shown(Some(why), ""));
}

/// A record by its name in the repo.
fn name(one: &Difference) -> String {
    format!("{}/{}", one.collection, one.rkey)
}

/// The names of some records, of so many.
fn names(some: &[Difference], all: u64) -> String {
    let mut names: Vec<String> = some.iter().map(name).collect();
    if let Some(more) = all.checked_sub(some.len() as u64).filter(|more| *more != 0) {
        names.push(format!("and {more} more"));
    }
    names.join(", ")
}

/// The `bring-posts` command.
pub fn bring_posts(args: &[String]) -> Result<(), String> {
    let mut plain = Vec::new();
    let (mut from, mut password) = (None, None);
    let (mut everything, mut allow_http) = (false, false);
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .map(String::as_str)
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--from" => from = Some(value("--from")?),
            "--password" => password = Some(value("--password")?),
            "--all" => everything = true,
            "--allow-http" => allow_http = true,
            _ => plain.push(arg.as_str()),
        }
    }
    let ([path, did], Some(from), Some(password)) = (plain.as_slice(), from, password) else {
        return Err(USAGE.into());
    };
    let from = address_given("--from", from, allow_http)?;
    let read;
    let password = match password {
        "-" => {
            read = password_from_stdin()?;
            read.as_str()
        }
        given => given,
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    writes_open(&store, path)?;
    let status = store.account_status(&account).map_err(|e| e.to_string())?;
    if status.is_some() {
        return Err(format!(
            "{did} is deactivated here, and nothing can be written to it. If the PLC directory \
             names this server for it, as after a move away that stopped before the end, make it \
             active first with `solarpds activate {} {did}`",
            typed(path)
        ));
    }
    // For as long as this takes things in.
    let _room = store.some_room().map_err(|e| e.to_string())?;
    let mut at = Remote::new(&from);
    at.sign_in(did, password)?;
    // One that cannot say how it is named is not known here.
    let its = recommended(&at).ok();
    let named = its.as_ref().and_then(State::pds);
    let posts = Posts {
        store: &store,
        path,
        account: &account,
        at: &at,
        server: named.map(address).unwrap_or_default(),
    };
    let nothing = format!("{} has nothing of {did}'s to be brought here", at.base);
    let Some(now) = posts.stand()? else {
        println!("{nothing}");
        return Ok(());
    };
    let Some(compared) = posts.compare(now)? else {
        println!("{nothing}: all that is there is known here");
        return Ok(());
    };
    let (mut brought, mut left) = (0, 0);
    for how in [Differs::New, Differs::Changed] {
        brought += posts.bring(&compared, how, &mut left)?;
    }
    let only = if everything {
        brought += posts.bring(&compared, Differs::Only, &mut left)?;
        0
    } else {
        posts.tell(&compared, Differs::Only)?
    };
    left += only;
    for how in [Differs::Deleted, Differs::Both] {
        left += posts.tell(&compared, how)?;
    }
    posts.tell(&compared, Differs::OnlyHere)?;
    println!("{brought} records were brought here from {}", at.base);
    // The two are not the same for that: what was written here is not there. But what is
    // there is known here, and what becomes of it here is no more to be asked about.
    compared.settle().map_err(|e| e.to_string())?;
    if left == 0 {
        return Ok(());
    }
    Err(format!(
        "{left} records are not the same at both, as is said above, and were left as they are here. \
         {}What was deleted there or changed at both is to be deleted or changed here, in an app, if \
         it is to be as it is there",
        if only == 0 {
            ""
        } else {
            "What is only there is brought with --all. "
        }
    ))
}
