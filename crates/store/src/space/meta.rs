//! A space's own half as an archive, for a move: its policy, its members and
//! its writers. And what is left here of one that has moved away.
//!
//! The records are not in it. They are in repos, and move with whoever wrote
//! them: the authority's own with the authority.

use super::host::{latest, live, stored_space, take_on};
use super::members::{MAX_MEMBERS, put_member};
use super::repo::{digest_column, space_id};
use super::same::{SameAt, Settings, keep, nothing_written};
use super::writers::{AHEAD_MICROS, MAX_WRITERS, keep_writer};
use super::{Bound, Changed, Hosted, SpaceCommitted, SpaceError, SpaceHead, schema};
use crate::{Account, Error, Store, rev_column, rev_value};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};
use solarpds_space::Member;
use solarpds_space::meta::{self, Entry, MetaError, Reader};
use solarpds_syntax::{Did, SpaceRef, Tid};
use std::collections::BTreeSet;
use std::io::{ErrorKind, Read, Write};

/// How much of an archive is held at once, in bytes.
const PIECE: usize = 16 * 1024;

/// An archive on its way into the tables.
struct Importing<'t> {
    tx: &'t Transaction<'t>,
    account: &'t Account,
    space: SpaceRef<'t>,
    now_micros: u64,
    /// The store's number for the space, once its policy has been read.
    id: Option<i64>,
    /// How many members there have been.
    members: i64,
    /// How many writers.
    writers: i64,
    /// The highest of the space's revisions that a writer had.
    newest: Option<i64>,
    /// What the set of writers here said of the account's own repo.
    own: Option<WriterRow>,
}

/// What a set of writers says of one that is in it.
struct WriterRow {
    /// The revision its repo is at.
    repo_rev: i64,
    /// The digest of the repo at that revision.
    data: [u8; 32],
    /// The space's revision with which that came.
    space_rev: i64,
}

impl WriterRow {
    /// Whether the repo is still there.
    fn stands_at(&self, head: &SpaceHead) -> bool {
        Some(self.repo_rev) == rev_value(head.rev) && self.data == head.data
    }
}

impl Importing<'_> {
    /// Takes one part of the archive.
    fn take(&mut self, entry: Entry<'_>) -> Result<(), SpaceError> {
        let at = |id: Option<i64>| id.ok_or(SpaceError::Meta(MetaError::NoPolicy));
        match entry {
            Entry::Space(space) if space != self.space => return Err(SpaceError::OtherSpace),
            Entry::Space(_) | Entry::End => {}
            Entry::Policy(policy) => {
                let id = take_on(self.tx, self.account, self.space, &policy)?;
                self.own = writer_row(self.tx, id, &self.account.did)?;
                if !is_coming(self.tx, id)? {
                    judge_again(self.tx, id, self.account.id)?;
                }
                self.tx
                    .execute("DELETE FROM space_member WHERE space = ?1", [id])?;
                // That somebody with an account here was taken out stays known, or
                // what they wrote before would bring them back: `judge_from_now`.
                self.tx.execute(
                    "DELETE FROM space_writer AS w WHERE w.space = ?1 AND (w.removed IS NULL
                       OR NOT EXISTS (SELECT 1 FROM account a WHERE a.did = w.did))",
                    [id],
                )?;
                self.id = Some(id);
            }
            Entry::Member { did, member } => {
                self.members += 1;
                if self.members > MAX_MEMBERS {
                    return Err(SpaceError::TooMany(Bound::Members));
                }
                put_member(self.tx, at(self.id)?, &did, member)?;
            }
            Entry::Writer(writer) => {
                self.writers += 1;
                if self.writers > MAX_WRITERS {
                    return Err(SpaceError::TooMany(Bound::Writers));
                }
                let repo_rev = self.known(writer.repo_rev)?;
                let space_rev = self.known(writer.space_rev)?;
                self.newest = self.newest.max(Some(space_rev));
                keep_writer(
                    self.tx,
                    at(self.id)?,
                    writer.did.as_str(),
                    (repo_rev, &writer.data),
                    space_rev,
                )?;
            }
        }
        Ok(())
    }

    /// A revision as it is kept, if it is not from the future: nothing would
    /// come after it for as long.
    fn known(&self, rev: Tid) -> Result<i64, SpaceError> {
        if rev.timestamp_micros() > self.now_micros.saturating_add(AHEAD_MICROS) {
            return Err(SpaceError::FutureRev);
        }
        rev_value(rev).ok_or(SpaceError::FutureRev)
    }
}

/// Where an archive of a space's own half came from, for a move that looks after the
/// account's repo in it as well.
#[derive(Debug, Clone, Copy)]
pub struct CameFrom<'a> {
    /// The address of the server that gave it: see [`SameAt::server`].
    pub server: &'a str,
    /// Whether the account's repo in it is to come from there too, in the place of
    /// what is here of it, which stays until it does. If the account is not active
    /// here, that is kept until then. Without it what is known of the space is left
    /// as it is: that the settings are the same by now says nothing of the repo. See
    /// [`Store::space_same_keep`].
    pub repo_follows: bool,
    /// What [`Store::space_copy_since`] said before the archive was asked for.
    ///
    /// It is kept for when the account becomes active: whatever others here wrote
    /// from then on is judged here if the archive does not know of it, and what
    /// they wrote before is not, since they had been refused or taken out.
    pub since: Option<Tid>,
}

impl Store {
    /// Writes a space's policy, members and writers as an archive. Those taken
    /// out of the set of writers are not in it, and nor are the services that
    /// asked to be told: they ask the space's new host.
    pub fn space_meta_export(&self, space: &Hosted, out: &mut dyn Write) -> Result<(), SpaceError> {
        self.snapshot(|_| {
            let policy = live(&self.conn, space)?;
            let mut bytes = Vec::with_capacity(PIECE);
            meta::head(stored_space(&space.uri)?, &policy, &mut bytes);

            // By the key each has in the archive: see `solarpds_space::meta`.
            let mut stmt = self.conn.prepare_cached(
                "SELECT did, read, write FROM space_member WHERE space = ?1
                 ORDER BY replace(did, '%3A', ':')",
            )?;
            let mut found = stmt.query([space.id])?;
            while let Some(row) = found.next()? {
                let did = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
                let did = Did::new(did).map_err(|_| Error::Corrupt("a member's DID is not one"))?;
                let member = Member {
                    read: row.get(1)?,
                    write: row.get(2)?,
                };
                meta::member(did, member, &mut bytes);
                pass_on(&mut bytes, PIECE, out)?;
            }

            let mut stmt = self.conn.prepare_cached(
                "SELECT did, repo_rev, data, space_rev FROM space_writer
                 WHERE space = ?1 AND removed IS NULL ORDER BY did",
            )?;
            let mut found = stmt.query([space.id])?;
            while let Some(row) = found.next()? {
                let did = row.get_ref(0)?.as_str().map_err(rusqlite::Error::from)?;
                let writer = meta::Writer {
                    did: Did::new(did).map_err(|_| Error::Corrupt("a writer's DID is not one"))?,
                    repo_rev: rev_column(row.get(1)?)?,
                    data: digest_column(row.get_ref(2)?.as_blob().map_err(rusqlite::Error::from)?)?,
                    space_rev: rev_column(row.get(3)?)?,
                };
                meta::writer(&writer, &mut bytes);
                pass_on(&mut bytes, PIECE, out)?;
            }
            meta::end(&mut bytes);
            pass_on(&mut bytes, 0, out)
        })
    }

    /// Takes such an archive in, making the space the account's here, or giving
    /// the one that is here the archive's policy, members and writers in the
    /// place of its own. All or nothing.
    ///
    /// Others here who had written in the space since it came are judged again, by
    /// what the archive says of its policy and its members, or are told of again
    /// to the server it comes from while the account is not active here. That is
    /// so if what they wrote was judged here, and not by the server that an
    /// archive before this one came from. Whoever of them was taken out here and
    /// is not in the archive stays out until they write again.
    ///
    /// The space's revision is then later than any in the archive, than the one
    /// it had here, and than the clock. Services that asked to be told stay as
    /// they are. What of the space's state is published is written to the
    /// account's repo in it, whether or not that has been brought here yet.
    ///
    /// The account's own repo is in the set of writers afterwards if it has one
    /// here, whatever the archive says of it. If those who follow the space had
    /// been told where that repo is, it stays there without a step of its own. So
    /// an archive of what is here changes nothing, however often it is given.
    ///
    /// The account need not be active, nor its spaces on: this is how they come
    /// here, before it is. What the policy and the members are published as is no
    /// writing of its own, so a move that is run again sees by [`SameAt`] whether the
    /// repo has still to be brought. `archive` is read with the store locked for others'
    /// writes, so it has to be a file and not a connection.
    ///
    /// If the space is not here yet, and something is that the account wrote in one
    /// of its name before, that is deleted: see [`Store::begin_anew`]. Whoever gives
    /// this archive need not give one of the repo.
    ///
    /// Whoever asks for the archive themselves says where it came from, with
    /// [`Store::space_meta_import_from`]. This goes by the newest step of the space
    /// in it, where that goes by what was known just before it was asked for.
    pub fn space_meta_import(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        archive: &mut dyn Read,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        self.meta_import(account, space, archive, None, now_micros)
    }

    /// From which revision on word of a repo may not be in an archive of a space
    /// that is asked for after this: that of now, or that of the first an account
    /// here still owes the space's host, which may take it at any time.
    pub fn space_copy_since(&self, space: SpaceRef<'_>, now_micros: u64) -> Result<Tid, Error> {
        let now = Tid::from_parts(now_micros, 0)
            .and_then(rev_value)
            .ok_or(Error::Corrupt("a time out of range"))?;
        if !schema::present(&self.conn)? {
            return rev_column(now);
        }
        rev_column(or_first_owed(&self.conn, space, now)?)
    }

    /// The same as [`Store::space_meta_import`], for an archive that a move has
    /// asked another server for.
    pub fn space_meta_import_from(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        archive: &mut dyn Read,
        from: CameFrom<'_>,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        self.meta_import(account, space, archive, Some(from), now_micros)
    }

    /// Takes in an archive, with where it came from if this is a move that looks
    /// after the account's repo as well.
    fn meta_import(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        archive: &mut dyn Read,
        from: Option<CameFrom<'_>>,
        now_micros: u64,
    ) -> Result<Changed, SpaceError> {
        if space.authority().as_str() != account.did {
            return Err(SpaceError::NotTheAuthority);
        }
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        schema::ensure(&tx)?;
        let emptied = if from.is_none() && !self.is_live(space)? {
            self.begin_anew(&tx, account, space, now_micros)?
        } else {
            None
        };
        let CameFrom {
            server,
            repo_follows,
            since,
        } = from.unwrap_or(CameFrom {
            server: "",
            repo_follows: true,
            since: None,
        });
        let mut importing = Importing {
            tx: &tx,
            account,
            space,
            now_micros,
            id: None,
            members: 0,
            writers: 0,
            newest: None,
            own: None,
        };
        each_entry(archive, &mut |entry| importing.take(entry))?;
        let Importing {
            id, newest, own, ..
        } = importing;
        let id = id.ok_or(SpaceError::Meta(MetaError::NoPolicy))?;
        let had: Option<i64> =
            tx.query_row("SELECT rev FROM space WHERE id = ?1", [id], |row| {
                row.get(0)
            })?;
        if had.max(newest).is_some() {
            self.next_step(&tx, id, newest, now_micros)?;
        }
        let moving = self.account_status(account)?.is_some();
        if moving {
            // Word can have come since the archive was asked for, too.
            let since = since.and_then(rev_value).or(newest).unwrap_or(0);
            tx.prepare_cached(
                "INSERT INTO space_since (space, since, coming) VALUES (?1, ?2, 1)
                 ON CONFLICT (space) DO UPDATE SET since = excluded.since, coming = 1",
            )?
            .execute((id, or_first_owed(&tx, space, since)?))?;
        }
        let repo = self.publish_all(&tx, account, space, now_micros)?;
        if repo.is_none()
            && let Some(head) = self.space_head(account, space)?
        {
            match own.filter(|own| own.stands_at(&head)) {
                // Those who follow the space have been told of it.
                Some(own) => {
                    let of_repo = (own.repo_rev, &own.data);
                    keep_writer(&tx, id, &account.did, of_repo, own.space_rev)?;
                }
                // The archive says where the account's repo stood elsewhere, or
                // nothing of it, and here it stands somewhere else.
                None => {
                    let mut now = SpaceCommitted {
                        repo: head.repo,
                        rev: head.rev,
                        data: head.data,
                        cids: Vec::new(),
                        step: None,
                        told: false,
                        first: false,
                    };
                    self.note_writer(&tx, space, &account.did, &mut now, now_micros)?;
                }
            }
        }
        if repo_follows && moving {
            let same = SameAt {
                server: server.to_owned(),
                went: false,
                settings: self.space_settings(account, space)?,
                here: self.written_now(account, space)?,
                there: None,
            };
            keep(&tx, account.id, id, &same)?;
        }
        tx.commit()?;
        self.announce();
        self.clear_spare_rows(now_micros);
        Ok(Changed {
            repo: latest(emptied, repo),
            removed: Vec::new(),
        })
    }

    /// Deletes a space of an account that is on its way here, which has deleted it
    /// at `server`, where it comes from or went, since it was the same there. As
    /// [`Store::space_delete`], which is for an active account. It is the same at
    /// both again then.
    pub fn space_deleted_meanwhile(
        &self,
        space: &Hosted,
        server: &str,
        now_micros: u64,
    ) -> Result<(), SpaceError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        self.delete_in(&tx, space, now_micros)?;
        let same = nothing_at(server, Settings::Deleted);
        keep(&tx, space.account.id, space.id, &same)?;
        tx.commit()?;
        self.announce();
        self.clear_spare_rows(now_micros);
        Ok(())
    }

    /// Empties the repo in a space of an account that is on its way here, which
    /// has nothing in it any more at `server`, where it comes from or went. It is
    /// the same at both then. It says whether there was anything to delete. In a
    /// space of the account's own that is here, what the policy and the members
    /// are published as stays; one that is not has been deleted there.
    ///
    /// Nothing happens to a repo of an account that is active: what is here is
    /// what there is then.
    pub fn space_repo_gone(
        &self,
        account: &Account,
        space: SpaceRef<'_>,
        server: &str,
        now_micros: u64,
    ) -> Result<bool, SpaceError> {
        self.check_private()?;
        let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
        crate::power::open_for_writes(&tx)?;
        if !schema::present(&tx)? || self.account_status(account)?.is_none() {
            return Ok(false);
        }
        let mut done = self.clear_in(&tx, account, space, &|_| true, now_micros)?;
        if let Some(done) = &mut done
            && space.authority().as_str() == account.did
        {
            self.note_writer(&tx, space, &account.did, done, now_micros)?;
            // Of what is in a space that is not here, and whose authority is
            // about to be, nobody has to hear.
            tx.prepare_cached("UPDATE space_repo SET told = rev WHERE id = ?1")?
                .execute([done.repo])?;
        }
        if let Some(id) = space_id(&tx, space)? {
            let settings = match self.space_settings(account, space)? {
                Settings::Not if space.authority().as_str() == account.did => Settings::Deleted,
                settings => settings,
            };
            keep(&tx, account.id, id, &nothing_at(server, settings))?;
        }
        tx.commit()?;
        self.announce();
        self.clear_spare_rows(now_micros);
        Ok(done.is_some())
    }

    /// Lets go of the authority's half of every space the account is the
    /// authority of, once the account has moved away: the policy, the members,
    /// the writers, and the services that asked to be told. What is written in
    /// them by others here is told to their new host from now on, from the
    /// start, since that has heard nothing.
    ///
    /// The account's own repo in each stays.
    ///
    /// Not told of is a repo whose writer was taken out of the space after what
    /// it wrote last: at the new host too it would come back by that. One whose
    /// writer was taken out where the space was before is told of all the same,
    /// since nobody has said so here.
    ///
    /// The spaces' own revisions stay, so that they do not go back if the
    /// account comes home. If this is cut short, it goes on when it is called
    /// again.
    pub fn spaces_left(&self, account: &Account) -> Result<(), SpaceError> {
        self.spaces_left_but(account, &BTreeSet::new())
    }

    /// The same, but for the spaces in `keep`, of which all stays as it is but for
    /// what others here wrote in them: their host is at another server from now on
    /// whether or not they are let go of here.
    pub fn spaces_left_but(
        &self,
        account: &Account,
        keep: &BTreeSet<String>,
    ) -> Result<(), SpaceError> {
        if !schema::present(&self.conn)? {
            return Ok(());
        }
        self.check_private()?;
        let mut last = 0;
        loop {
            let tx = Transaction::new_unchecked(&self.conn, TransactionBehavior::Immediate)?;
            crate::power::open_for_writes(&tx)?;
            let next: Option<(i64, String, bool)> = tx
                .prepare_cached(
                    "SELECT id, uri, policy IS NOT NULL FROM space
                     WHERE host = ?1 AND id > ?2 ORDER BY id LIMIT 1",
                )?
                .query_row((account.id, last), |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                })
                .optional()?;
            let Some((id, uri, live)) = next else {
                break;
            };
            last = id;
            if live {
                tx.prepare_cached(
                    "UPDATE space_repo AS r SET told = NULL, owed_since = NULL, tries = 0
                     WHERE r.space = ?1 AND r.account IN (SELECT id FROM account WHERE id != ?2)
                       AND NOT EXISTS (
                         SELECT 1 FROM space_writer w JOIN account a ON a.did = w.did
                         WHERE w.space = r.space AND a.id = r.account
                           AND w.removed IS NOT NULL AND w.repo_rev >= r.rev)",
                )?
                .execute((id, account.id))?;
            }
            if keep.contains(&uri) {
                tx.commit()?;
                continue;
            }
            self.forget_listeners(&tx, id)?;
            for table in [
                "space_member",
                "space_writer",
                "space_listener",
                "space_since",
            ] {
                tx.execute(&format!("DELETE FROM {table} WHERE space = ?1"), [id])?;
            }
            tx.prepare_cached(
                "UPDATE space SET host = NULL, policy = NULL, deleted = NULL, was_personal = 0
                 WHERE id = ?1",
            )?
            .execute([id])?;
            tx.commit()?;
        }
        self.announce();
        Ok(())
    }
}

/// Reads an archive of a space's own half to its end, and gives each part of it
/// until one is refused.
pub(super) fn each_entry(
    archive: &mut dyn Read,
    each: &mut dyn FnMut(Entry<'_>) -> Result<(), SpaceError>,
) -> Result<(), SpaceError> {
    let mut reader = Reader::new();
    let mut piece = vec![0; PIECE];
    loop {
        let read = match archive.read(&mut piece) {
            Ok(read) => read,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(SpaceError::Store(Error::Io(e))),
        };
        if read == 0 {
            break;
        }
        reader.feed(piece.get(..read).unwrap_or_default());
        while let Some(entry) = reader.next().map_err(SpaceError::Meta)? {
            each(entry)?;
        }
    }
    reader.finish().map_err(SpaceError::Meta)
}

/// What a space's set of writers says of an account, if it is in it.
fn writer_row(tx: &Transaction<'_>, space: i64, did: &str) -> Result<Option<WriterRow>, Error> {
    let mut stmt = tx.prepare_cached(
        "SELECT repo_rev, data, space_rev FROM space_writer
         WHERE space = ?1 AND did = ?2 AND removed IS NULL",
    )?;
    let mut found = stmt.query((space, did))?;
    let Some(row) = found.next()? else {
        return Ok(None);
    };
    Ok(Some(WriterRow {
        repo_rev: row.get(0)?,
        data: digest_column(row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?)?,
        space_rev: row.get(2)?,
    }))
}

/// That the account has nothing in a space, here and at another server.
fn nothing_at(server: &str, settings: Settings) -> SameAt {
    SameAt {
        server: server.to_owned(),
        went: false,
        settings,
        here: nothing_written(),
        there: Tid::from_parts(0, 0).zip(Some(nothing_written())),
    }
}

/// Whether a space's set of writers here is one that a move has copied and that is
/// not finished, and not what this server heard as its host.
fn is_coming(tx: &Transaction<'_>, space: i64) -> Result<bool, Error> {
    Ok(tx
        .prepare_cached("SELECT 1 FROM space_since WHERE space = ?1 AND coming = 1")?
        .exists([space])?)
}

/// The lower of `rev` and the first revision that an account here still owes the
/// host of a space. One that was given up on is not told of by itself.
fn or_first_owed(conn: &Connection, space: SpaceRef<'_>, rev: i64) -> Result<i64, Error> {
    let owed: Option<i64> = conn
        .prepare_cached(
            "SELECT min(r.rev) FROM space_repo r JOIN account a ON a.id = r.account
             WHERE (r.told IS NULL OR r.told < r.rev) AND (r.tries < 8 OR r.owed_since IS NOT 0)
               AND a.status IS NULL AND r.space = (SELECT id FROM space WHERE uri = ?1)",
        )?
        .query_row([space.as_str()], |row| row.get(0))?;
    Ok(owed.map_or(rev, |owed| owed.min(rev)))
}

/// Has every writer of a space who is an account here, but for its authority,
/// judged again, before the set of writers is replaced with another that may
/// not know of what they wrote last.
fn judge_again(tx: &Transaction<'_>, space: i64, authority: i64) -> Result<(), Error> {
    tx.execute(
        "UPDATE space_repo AS r SET told = NULL, owed_since = NULL, tries = 0
         WHERE r.space = ?1 AND r.account IN (SELECT id FROM account WHERE id != ?2)
           AND EXISTS (
             SELECT 1 FROM space_writer w JOIN account a ON a.did = w.did
             WHERE w.space = r.space AND a.id = r.account AND w.removed IS NULL)",
        (space, authority),
    )?;
    Ok(())
}

/// Has what others here wrote in an account's spaces judged here, in the
/// transaction that makes the account active: until then the server it came from
/// was their host.
///
/// That is what no host has taken yet, one that was given up on included. And it
/// is what that server took after it was asked for the copy that came here, and
/// what is therefore not known here: see `space_since`. Whatever is of before that
/// and not known was refused, or its writer taken out, and would come back by this.
/// If the account was only away and no copy came, it is what is of later than the
/// space's own revision.
pub(crate) fn judge_from_now(tx: &Transaction<'_>, authority: i64) -> Result<(), Error> {
    if schema::present(tx)? {
        tx.execute(
            "UPDATE space_repo AS r SET told = NULL, owed_since = NULL, tries = 0
             WHERE EXISTS (
               SELECT 1 FROM space s LEFT JOIN space_since c ON c.space = s.id AND c.coming = 1
               WHERE s.id = r.space AND s.host = ?1 AND s.policy IS NOT NULL
                 AND (r.told IS NULL OR r.told < r.rev
                   OR r.rev >= ifnull(c.since, ifnull(s.rev, 0) + 1)
                   AND NOT EXISTS (
                     SELECT 1 FROM space_writer w JOIN account a ON a.did = w.did
                     WHERE w.space = s.id AND a.id = r.account AND w.repo_rev >= r.rev)))",
            [authority],
        )?;
        tx.execute(
            "UPDATE space_since SET coming = 0
             WHERE coming = 1 AND space IN (SELECT id FROM space WHERE host = ?1)",
            [authority],
        )?;
    }
    Ok(())
}

/// Writes out what there is of an archive once it is more than `least` bytes.
fn pass_on(bytes: &mut Vec<u8>, least: usize, out: &mut dyn Write) -> Result<(), SpaceError> {
    if bytes.len() > least {
        out.write_all(bytes).map_err(Error::Io)?;
        bytes.clear();
    }
    Ok(())
}
