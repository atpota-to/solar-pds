//! The `spaces` command: what the owner of a server can do about spaces, which
//! are where apps keep what is not public.
//!
//! `on` is apart, in `spaces::on`, since it alone asks and tells others. The
//! rest is about what is in the store: `list` shows it, `export` and `import`
//! take one repo out and in, `check` looks whether it is whole, and `renew`
//! puts right what a store that was put back from a copy has wrong. What is in
//! spaces is for apps to write: there is no command here to write one record.
//!
//! All of it works beside a running server, which sees what is done at once.

mod on;
pub(crate) use on::public_half;

use crate::{USAGE, account_of, now_micros, open};
use solarpds_fetch::printable;
use solarpds_space::{Commit, Policy};
use solarpds_store::space::{Fault, Hosted, Owed, SpaceError, SpaceHead, Word};
use solarpds_store::{Account, Error, Store};
use solarpds_syntax::{Did, SpaceRef};
use std::fs::File;
use std::io::{BufReader, BufWriter};
use std::path::PathBuf;
use std::process::ExitCode;

/// How many of an account's spaces are asked for at a time.
const PAGE: usize = 100;

/// How many things are said of one place before the rest are only counted. A
/// bad disk can have as many as there are records.
const SAID_OF_ONE: u64 = 20;

/// What `check` ends with when nothing is damaged, and blobs are not here.
const ONLY_BLOBS_MISSING: u8 = 2;

/// Runs one of the commands, and says what the program is to end with.
pub(crate) fn spaces(args: &[String]) -> Result<ExitCode, String> {
    let Some((command, rest)) = args.split_first() else {
        return Err(USAGE.into());
    };
    let done = |()| ExitCode::SUCCESS;
    match command.as_str() {
        "on" => on::on(rest).map(done),
        "list" => list(rest).map(done),
        "export" => export(rest).map(done),
        "import" => import(rest).map(done),
        "check" => check(rest),
        "renew" => renew(rest).map(done),
        _ => Err(USAGE.into()),
    }
}

/// A time as people read it.
fn time(micros: u64) -> String {
    solarpds_repo::datetime(micros)
}

/// The space with this reference.
fn space_named(text: &str) -> Result<SpaceRef<'_>, String> {
    SpaceRef::new(text).map_err(|_| {
        format!(
            "{text:?} is not a space, which is named like \
             at:space/did:web:forum.example.com/com.example.group/general"
        )
    })
}

/// One of a thing, or so many of them.
fn count(number: u64, one: &str, many: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { many })
}

/// Shows the spaces of one account or of all, and what is owed to others.
fn list(args: &[String]) -> Result<(), String> {
    let (path, only) = match args {
        [path] => (path, None),
        [path, did] => (path, Some(did)),
        _ => return Err(USAGE.into()),
    };
    let store = open(path, false)?;
    let failed = |e: Error| e.to_string();
    let mut last = match only {
        Some(did) => {
            show_account(&store, &account_of(&store, did)?)?;
            None
        }
        None => Some(String::new()),
    };
    while let Some(after) = last.take() {
        for account in store.accounts_page(Some(&after), PAGE).map_err(failed)? {
            show_account(&store, &account)?;
            last = Some(account.did);
        }
    }
    show_owed_to_services(&store, only.map(String::as_str))
}

/// Shows one account, and each space it has a repo in or is the authority of. A
/// space of its own that it took along to another server is there now, and what it
/// wrote in it is still here.
fn show_account(store: &Store, account: &Account) -> Result<(), String> {
    let failed = |e: Error| e.to_string();
    let handle = account.handle.as_deref().unwrap_or("(no handle)");
    let on = if store.spaces_on(account).map_err(failed)? {
        "on"
    } else {
        "not on"
    };
    let active = store.account_status(account).map_err(failed)?.is_none();
    let asleep = if active {
        ""
    } else {
        ", the account is not active"
    };
    println!("{}  {handle}  spaces {on}{asleep}", account.did);
    let mut all = Vec::new();
    store
        .spaces_here(account, &mut |space| all.push(space.to_owned()))
        .map_err(failed)?;
    for space in &all {
        show_space(store, account, space, active)?;
    }
    Ok(())
}

/// Shows one space: the account's repo in it, and what the space is if the
/// account is its authority. Of one that the account has deleted, or has nothing in,
/// nothing is shown. Whether the account is `active` says whether anybody is told
/// what it wrote.
fn show_space(store: &Store, account: &Account, uri: &str, active: bool) -> Result<(), String> {
    let failed = |e: Error| e.to_string();
    let space = space_named(uri)?;
    let hosted = store.hosted_space(space).map_err(failed)?;
    let own = space.authority().as_str() == account.did;
    let kept = hosted.as_ref().filter(|_| own);
    if kept.is_some_and(|kept| kept.policy().is_none()) {
        return Ok(());
    }
    // As of one moment, so that the size is that of the revision.
    let repo = store
        .snapshot(|store| {
            let Some(head) = store.space_head(account, space)? else {
                return Ok(None);
            };
            let (size, word) = (store.space_size(&head, u64::MAX)?, store.space_word(&head)?);
            Ok::<_, Error>(Some((head, size, word)))
        })
        .map_err(failed)?;
    let written = repo.as_ref().is_some_and(|(_, size, _)| size.records != 0);
    if kept.is_none() && (repo.is_none() || (own && !written)) {
        return Ok(());
    }
    println!("  {uri}");
    match kept {
        Some(kept) => println!("    {}", what_it_is(store, kept)?),
        None if own => println!(
            "    not a space here any more: what was written in it before the account left"
        ),
        None => {}
    }
    let Some((head, size, word)) = repo else {
        println!("    nothing written");
        return Ok(());
    };
    println!(
        "    {}, {}, revision {} of {}",
        count(size.records, "record", "records"),
        count(size.bytes, "byte", "bytes"),
        head.rev,
        time(head.rev.timestamp_micros())
    );
    // A space that is here is not judged here while its authority is not active.
    let here = match &hosted {
        Some(hosted) => store
            .account_status(&hosted.account)
            .map_err(failed)?
            .is_none(),
        None => false,
    };
    if let Some(word) = how_far(word, here).filter(|_| active) {
        println!("    {word}");
    }
    Ok(())
}

/// What a space here is, for its authority.
fn what_it_is(store: &Store, hosted: &Hosted) -> Result<String, String> {
    let failed = |e: Error| e.to_string();
    let Some(policy) = hosted.policy() else {
        return Ok("its own, and deleted".into());
    };
    let kind = match policy {
        Policy::Personal => return Ok("its own, for itself alone".into()),
        Policy::Member { .. } => {
            let mut members = 0;
            store
                .space_members(hosted, None, &mut |_, _| {
                    members += 1;
                    true
                })
                .map_err(failed)?;
            format!("for {} it has listed", count(members, "member", "members"))
        }
        Policy::Managed { app, .. } => {
            format!("for whoever {} lets in", printable(app.as_bytes(), 200))
        }
    };
    let mut writers = 0;
    store
        .space_writers(hosted, None, &mut |writer| {
            writers += u64::from(!writer.removed);
            true
        })
        .map_err(failed)?;
    Ok(format!(
        "its own, {kind}, with {}",
        count(writers, "writer", "writers")
    ))
}

/// What is owed to the space's host of a repo, if anything is. `here` is
/// whether that host is this server, which then has the app to ask that the
/// space leaves it to.
fn how_far(word: Word, here: bool) -> Option<String> {
    let host = if here {
        "the app that decides who may write in the space"
    } else {
        "the space's host"
    };
    let tries = |tries: u32| count(tries.into(), "try", "tries");
    Some(match word {
        Word::Settled => return None,
        Word::New => format!("{host} has still to hear of it for the first time"),
        Word::Under { last } => {
            format!("{host} has heard of revision {last}, and has still to hear of what came after")
        }
        Word::Failing { since, tries: n } => format!(
            "{host} has still to hear of it (no answer since {}, {})",
            time(since),
            tries(n)
        ),
        Word::GivenUp { tries: n } => format!(
            "{host} has not heard of it, and is told again at the next write (no answer to {})",
            tries(n)
        ),
    })
}

/// Shows what is owed to the services that asked to be told what happens in a
/// space: that it is no more, or that their registration has ended.
fn show_owed_to_services(store: &Store, only: Option<&str>) -> Result<(), String> {
    store
        .space_each_owed(&mut |owed| {
            if let Owed::Listener {
                space,
                authority,
                endpoint,
                deleted,
                owed_since,
                tries,
                ..
            } = owed
                && only.is_none_or(|only| only == authority)
            {
                let what = if deleted {
                    format!("{space} has been deleted")
                } else {
                    format!("what it asked to be told of {space} has ended")
                };
                let tried = if tries == 0 {
                    String::new()
                } else {
                    format!(", {}", count(tries.into(), "try", "tries"))
                };
                let since = owed_since.map_or("not yet tried".to_owned(), |at| {
                    format!("since {}{tried}", time(at))
                });
                println!(
                    "{} has still to hear that {what} ({since})",
                    printable(endpoint.as_bytes(), 300),
                );
            }
            true
        })
        .map_err(|e| e.to_string())
}

/// A file that is written beside another and takes its place once it is whole,
/// so that a failed export never leaves half a file, and never empties one that
/// was there. What is in a space is not public, so only the owner of the file
/// may read it.
struct Partial {
    at: PathBuf,
    target: PathBuf,
    done: bool,
}

impl Partial {
    fn new(target: &str) -> Result<(Partial, File), String> {
        let target = PathBuf::from(target);
        let mut at = target.clone().into_os_string();
        at.push(format!(".partial-{}", std::process::id()));
        let at = PathBuf::from(at);
        let mut options = File::options();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options
            .open(&at)
            .map_err(|e| format!("{}: {e}", at.display()))?;
        let partial = Partial {
            at,
            target,
            done: false,
        };
        Ok((partial, file))
    }

    /// Puts it in its place.
    fn finish(mut self, file: BufWriter<File>) -> Result<(), String> {
        let said = |e: std::io::Error| format!("{}: {e}", self.target.display());
        let file = file.into_inner().map_err(|e| said(e.into_error()))?;
        file.sync_all().map_err(said)?;
        std::fs::rename(&self.at, &self.target).map_err(said)?;
        self.done = true;
        Ok(())
    }
}

impl Drop for Partial {
    fn drop(&mut self) {
        if !self.done {
            let _ = std::fs::remove_file(&self.at);
        }
    }
}

/// The account's repo in a space, or what to say if it has none.
fn repo_in(store: &Store, account: &Account, space: SpaceRef<'_>) -> Result<SpaceHead, String> {
    store
        .space_head(account, space)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{} has written nothing in {space}", account.did))
}

/// Writes one repo in a space to a file.
fn export(args: &[String]) -> Result<(), String> {
    let [path, did, space, out] = args else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let account = account_of(&store, did)?;
    let space = space_named(space)?;
    let repo = Did::new(&account.did).map_err(|e| e.to_string())?;
    repo_in(&store, &account, space)?;
    let (partial, file) = Partial::new(out)?;
    let mut writer = BufWriter::new(file);
    // Somebody may write to it meanwhile: all of it is read as of one moment.
    let wrote = store
        .snapshot(|store| {
            let Some(head) = store.space_head(&account, space)? else {
                return Err(Error::Changed);
            };
            let meta = Commit {
                repo,
                space,
                rev: head.rev,
                data: head.data,
            }
            .star_meta();
            let bytes = store.space_archive(&head, &meta, &mut writer)?;
            let mut blobs = Blobs::default();
            store.space_blobs(&head, None, &mut |cid| {
                blobs.all += 1;
                if let Ok(Some(blob)) = store.space_blob(&head, cid) {
                    blobs.here += 1;
                    blobs.within = blob.path.parent().map(PathBuf::from);
                }
                true
            })?;
            Ok((head.rev, store.space_size(&head, u64::MAX)?, blobs, bytes))
        })
        .map_err(|e| format!("{out}: {e}"))?;
    partial.finish(writer)?;
    let (rev, size, blobs, bytes) = wrote;
    println!(
        "exported {did} in {space}: {}, revision {}, {}",
        count(size.records, "record", "records"),
        rev,
        count(bytes, "byte", "bytes")
    );
    if blobs.all != 0 {
        println!(
            "its records name {}, not in the file: {}",
            count(blobs.all, "blob", "blobs"),
            blobs.whereabouts()
        );
    }
    Ok(())
}

/// The blobs that the records of one repo name.
#[derive(Default)]
struct Blobs {
    /// How many there are.
    all: u64,
    /// How many of those are in this store.
    here: u64,
    /// The directory that those are in.
    within: Option<PathBuf>,
}

impl Blobs {
    /// Where to take them from, for whoever has only the records in a file.
    fn whereabouts(&self) -> String {
        let Some(within) = &self.within else {
            return "nor in this store".into();
        };
        let (within, away) = (within.display(), self.all - self.here);
        if away == 0 {
            return format!("copy them from {within}, where each is under its name");
        }
        format!(
            "copy those that are here from {within}, where each is under its name, and look \
             elsewhere for {}",
            count(away, "one", "others")
        )
    }
}

/// Takes one repo in a space in from a file.
fn import(args: &[String]) -> Result<(), String> {
    let replace = args.iter().any(|a| a == "--replace");
    let plain: Vec<&String> = args.iter().filter(|a| *a != "--replace").collect();
    let [path, did, space, from] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    // First, so that a mistyped name of it changes nothing.
    let mut input = BufReader::new(File::open(from).map_err(|e| format!("{from}: {e}"))?);
    let mut store = open(path, false)?;
    let account = account_of(&store, did)?;
    let space = space_named(space)?;
    if let Some(head) = store
        .space_head(&account, space)
        .map_err(|e| e.to_string())?
        && !replace
    {
        let there = store
            .space_size(&head, u64::MAX)
            .map_err(|e| e.to_string())?;
        if there.records != 0 {
            return Err(format!(
                "{did} has {} in {space} already, and what is in the file would take the place of \
                 all of it: --replace says that it may",
                count(there.records, "record", "records")
            ));
        }
    }
    let done = store
        .space_import_repo(&account, space, &mut input, now_micros()?)
        .map_err(|e| match e {
            SpaceError::NoSpace if space.authority().as_str() == account.did => format!(
                "{space} is the account's own space and is not here: make it first, with the app \
                 that it is for, and then run this again"
            ),
            SpaceError::Overtaken => format!("{e}. Run this again"),
            other => format!("{from}: {other}"),
        })?;
    let head = repo_in(&store, &account, space)?;
    let size = store
        .space_size(&head, u64::MAX)
        .map_err(|e| e.to_string())?;
    println!(
        "imported {did} in {space}: {}, revision {}",
        count(size.records, "record", "records"),
        done.rev
    );
    let (mut missing, mut said) = (0, Vec::new());
    store
        .space_blobs(&head, None, &mut |cid| {
            if store
                .space_blob(&head, cid)
                .is_ok_and(|blob| blob.is_none())
            {
                missing += 1;
                if missing <= SAID_OF_ONE {
                    said.push(cid.to_string());
                }
            }
            true
        })
        .map_err(|e| e.to_string())?;
    if missing != 0 {
        println!(
            "{} that its records name are not here: `solarpds blobs {path} {did} <file>...` takes \
             them in",
            count(missing, "blob", "blobs")
        );
        for cid in said {
            println!("  {cid}");
        }
        and_more(missing);
    }
    Ok(())
}

/// Says how many more there are than have been said.
fn and_more(all: u64) {
    if let Some(more @ 1..) = all.checked_sub(SAID_OF_ONE) {
        println!("  and {more} more");
    }
}

/// What a check has found so far, told as it is found.
#[derive(Default)]
struct Told {
    /// How many things are damaged.
    damaged: u64,
    /// How many blobs are not here.
    missing: u64,
    /// The place that is being told of, and how many things of it have been.
    at: Option<(String, u64)>,
}

impl Told {
    /// Tells of one more.
    fn tell(&mut self, place: String, fault: &Fault) {
        if self.at.as_ref().is_none_or(|(at, _)| *at != place) {
            self.leave();
            println!("{place}");
            self.at = Some((place, 0));
        }
        let missing = matches!(fault, Fault::BlobMissing(_));
        if missing {
            self.missing += 1;
        } else {
            self.damaged += 1;
        }
        if let Some((_, told)) = &mut self.at {
            *told += 1;
            if *told <= SAID_OF_ONE {
                let what = if missing { "missing" } else { "damaged" };
                // A damaged file may say anything.
                println!("  {what}: {}", printable(fault.to_string().as_bytes(), 600));
            }
        }
    }

    /// Ends with one place.
    fn leave(&mut self) {
        if let Some((_, told)) = self.at.take() {
            and_more(told);
        }
    }
}

/// Looks whether all there is of spaces is whole.
fn check(args: &[String]) -> Result<ExitCode, String> {
    let [path] = args else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    let mut told = Told::default();
    let checked = store
        .space_check(&mut |at, fault| {
            let place = match (at.did, at.space) {
                (Some(did), Some(space)) => format!("{did} in {space}"),
                (Some(who), None) | (None, Some(who)) => who.to_owned(),
                (None, None) => "the tables of spaces".to_owned(),
            };
            told.tell(printable(place.as_bytes(), 6_000), &fault);
        })
        .map_err(|e| {
            format!("the check could not be finished, and the store itself may be damaged: {e}")
        })?;
    told.leave();
    println!(
        "looked at {} in spaces, with {} that name {}",
        count(checked.repos, "repo", "repos"),
        count(checked.records, "record", "records"),
        count(checked.blobs, "blob", "blobs")
    );
    if told.damaged != 0 {
        return Err(format!(
            "{} damaged, by a bad disk or by this program. What is whole can be taken out with \
             `solarpds spaces export`. After an older copy of the store has been put back, it \
             needs `solarpds spaces renew`",
            count(told.damaged, "thing is", "things are")
        ));
    }
    if told.missing != 0 {
        println!(
            "nothing is damaged, and {} not here. While an account is being moved in that is as \
             it must be, and `solarpds blobs` takes in what is still missing afterwards",
            count(told.missing, "blob is", "blobs are")
        );
        return Ok(ExitCode::from(ONLY_BLOBS_MISSING));
    }
    println!("everything is whole");
    println!("if this store was put back from a copy, it needs `solarpds spaces renew` as well");
    Ok(ExitCode::SUCCESS)
}

/// Gives everything a new revision, in a store that was put back from a copy.
fn renew(args: &[String]) -> Result<(), String> {
    let trust_clock = args.iter().any(|a| a == "--trust-clock");
    let plain: Vec<&String> = args.iter().filter(|a| *a != "--trust-clock").collect();
    let [path] = plain.as_slice() else {
        return Err(USAGE.into());
    };
    let store = open(path, false)?;
    crate::moving::writes_open(&store, path)?;
    let now = now_micros()?;
    let newest = store.space_newest_micros().map_err(|e| e.to_string())?;
    let Some(newest) = newest else {
        println!("nothing has been written in a space here: there is nothing to renew");
        return Ok(());
    };
    if now < newest {
        let behind = format!(
            "the clock says {}, earlier than the newest revision here, {}",
            time(now),
            time(newest)
        );
        if !trust_clock {
            return Err(format!(
                "{behind}: nothing was changed. Set the time and run this again, with \
                 --trust-clock if the clock is right and was ahead before"
            ));
        }
        println!("{behind}: what is ahead of the clock goes on from where it is");
    } else if !trust_clock {
        return Err(format!(
            "this gives every repo in a space, and every space hosted here, a new revision by \
             this machine's clock, which says {}. That is needed once after the store has been put \
             back from a copy, and never otherwise: those who read later revisions than the copy \
             has take nothing from this server until it has passed them. With a clock that is \
             ahead, nobody would take anything from it until that time has come. Nothing was \
             changed: if the time is right, run this again with --trust-clock",
            time(now)
        ));
    }
    let renewed = store
        .space_renew(now)
        .map_err(|e| format!("{e}. Run this again: it begins from the start"))?;
    println!(
        "{} and {} have new revisions. Whoever follows them reads each of them once more as a \
         whole, and the server tells the hosts of spaces elsewhere",
        count(renewed.repos, "repo in a space", "repos in spaces"),
        count(renewed.spaces, "space hosted here", "spaces hosted here")
    );
    if renewed.repos != 0 {
        println!(
            "nothing in them was changed. If a move asks one day which of two is to stay, what is \
             here from the copy has the day of this renewal, and what was written at the other \
             server since the copy was made is later than that all the same"
        );
    }
    println!(
        "an account that has moved away since the copy was made and has not come home is active \
         here again, as it was then, and is not to be: run `solarpds deactivate {} <did>`, and then \
         the move-out that it left by once more. Do neither for one that has come home since: that \
         would put its public posts from the copy in the place of those it wrote there",
        crate::moving::typed(path)
    );
    if renewed.kept != 0 {
        println!(
            "{} of accounts that are not active here stay at the revision they have. If one of \
             those is made active here with `solarpds activate {} <did>`, run this once more",
            count(renewed.kept, "repo in a space", "repos in spaces"),
            crate::moving::typed(path)
        );
    }
    Ok(())
}
