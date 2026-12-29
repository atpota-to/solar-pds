//! What the store is put through to see that a card does as well as a disk. It knows
//! nothing of the chip, so the same is run on a computer (`examples/on_a_computer.rs`), and
//! `trials.py` compares. Every key, time and record in it is always the same, so every CID,
//! signature and byte has to be as well. The lines to compare begin with `= `.

use solarpds_drisl::{Cid, CidHasher, Codec, from_json};
use solarpds_repo::{Curve, PublicKey, SigningKey};
use solarpds_store::{BlobAdded, ImportOptions, Record, RecordWrite, Store};
use solarpds_syntax::Tid;
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;

/// The account that the trials write in.
const DID: &str = "did:plc:trialtrialtrialtrialtria";
/// Whose repo comes in as a file: what `repocheck make` makes.
const COMES_IN: &str = "did:plc:synthetic2222222222222222";
/// 1 December 2026, in microseconds. Step `n` of the writer is `n` seconds later.
const BEGIN: u64 = 1_796_083_200_000_000;

const POSTS: &str = "app.bsky.feed.post";
const SEVERAL: &str = "com.example.several";

type Outcome<T> = Result<T, String>;

fn said<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |error| format!("{what}: {error}")
}

/// Has SQLite keep to itself which of its connections may do what, where it would ask the
/// system: the chip has neither locks nor shared memory. On a computer it is the same, so
/// that both do the same.
#[cfg_attr(target_os = "espidf", expect(dead_code))]
pub fn one_program() -> Outcome<()> {
    crate::sqlite::one_program()
}

/// Everything once: a repo comes in and goes out, an account is made and written in, and
/// all of it is read back. `dir` is empty but for `repo.car`.
pub fn all(dir: &str) -> Outcome<()> {
    let mut store = open(dir)?;
    comes_in(&mut store, dir)?;
    for did in [COMES_IN, DID] {
        if did == DID {
            for step in 0..200 {
                write_step(&store, step)?;
            }
        }
        reads(&store, did)?;
        goes_out(&store, did, dir)?;
    }
    events(&store)?;
    // The other curve. Fewer apps use it, and its code is another.
    let other = "did:web:other.example.com";
    let key = SigningKey::from_bytes(Curve::P256, &[0x24; 32]).map_err(said("a key"))?;
    let made = store
        .create_account(other, &key, BEGIN)
        .map_err(said("an account"))?;
    println!("= p256: {} {}", made.rev, made.commit);
    whole(&store)?;
    drop(store);
    // And all of it again from the files as they are left.
    let store = open(dir)?;
    whole(&store)?;
    goes_out(&store, DID, dir)
}

/// Writes for ever, a step at a time, and says each once the store has it. It goes on where
/// the last one was cut off, and calls `ready` before the first. If a step fails, it says so,
/// asks the store how far it is and goes on from there. Only the chip does this.
#[cfg_attr(not(target_os = "espidf"), expect(dead_code))]
pub fn for_ever(dir: &str, ready: impl FnOnce() -> Outcome<()>) -> Outcome<()> {
    let store = open(dir)?;
    whole(&store)?;
    let next = |found: Option<u64>| found.map_or(0, |step| step + 1);
    let mut step = next(found(&store)?);
    ready()?;
    let mut failures = 0;
    while failures < 50 {
        match write_step(&store, step) {
            Ok(commit) => {
                println!("WROTE {step} {commit}");
                step += 1;
                failures = 0;
            }
            Err(error) => {
                println!("FAILED {step}: {error}");
                failures += 1;
                match found(&store) {
                    Ok(found) => step = next(found),
                    Err(error) => println!("FAILED to look: {error}"),
                }
            }
        }
    }
    Err("fifty failures in a row".into())
}

/// Looks at what a writer that was cut off has left: the database with its indexes, and
/// every record, blob and event. Only a computer does this.
#[cfg_attr(target_os = "espidf", expect(dead_code))]
pub fn left(dir: &str) -> Outcome<()> {
    let store = open(dir)?;
    if found(&store)?.is_some() {
        all_of_it(&store, dir)?;
    }
    drop(store);
    let database = rusqlite::Connection::open(format!("{dir}/solar.db"))
        .map_err(said("opening the database"))?;
    let wrong: String = database
        .query_row("PRAGMA integrity_check", (), |row| row.get(0))
        .map_err(said("SQLite's longer check"))?;
    if wrong != "ok" {
        return Err(format!("SQLite's longer check: {wrong}"));
    }
    Ok(())
}

/// Writes up to the step `to` without being cut off, and says what is there then, to know
/// what [`left`] has to say. Only a computer does this.
#[cfg_attr(target_os = "espidf", expect(dead_code))]
pub fn advance(dir: &str, to: u64) -> Outcome<()> {
    let store = open(dir)?;
    for step in found(&store)?.map_or(0, |step| step + 1)..=to {
        write_step(&store, step)?;
    }
    found(&store)?;
    all_of_it(&store, dir)
}

fn all_of_it(store: &Store, dir: &str) -> Outcome<()> {
    whole(store)?;
    reads(store, DID)?;
    goes_out(store, DID, dir)?;
    events(store)
}

/// Says how far the writer has come: its last step, and the commit after it.
fn found(store: &Store) -> Outcome<Option<u64>> {
    let account = store.account(DID).map_err(said("the account"))?;
    Ok(account.map(|account| {
        // The revision is the time of the last step.
        let step = (account.rev.timestamp_micros() - BEGIN) / 1_000_000;
        println!("FOUND {step} {}", account.commit);
        step
    }))
}

/// Says the commit after each of the first steps, to know what the writer has to have got to.
/// Only a computer does this.
#[cfg_attr(target_os = "espidf", expect(dead_code))]
pub fn steps(dir: &str, count: u64) -> Outcome<()> {
    let store = open(dir)?;
    for step in 0..count {
        println!("WROTE {step} {}", write_step(&store, step)?);
    }
    Ok(())
}

fn open(dir: &str) -> Outcome<Store> {
    Store::open(Path::new(&format!("{dir}/solar.db")))
        .and_then(Store::writable)
        .map_err(said("opening the store"))
}

fn comes_in(store: &mut Store, dir: &str) -> Outcome<()> {
    let key = SigningKey::from_bytes(Curve::K256, &[0x42; 32]).map_err(said("a key"))?;
    let key: PublicKey = key.public();
    let file = File::open(format!("{dir}/repo.car")).map_err(said("repo.car"))?;
    let report = store
        .import_repo(
            &mut BufReader::with_capacity(64 * 1024, file),
            &ImportOptions {
                expect_did: Some(COMES_IN),
                key: Some(&key),
                ..Default::default()
            },
        )
        .map_err(said("the import"))?;
    println!(
        "= came in: {} {} nodes {} records {}",
        report.account.rev, report.account.commit, report.nodes, report.records
    );
    Ok(())
}

/// A record shaped like a post, as an app would send it.
fn post(kind: &str, step: u64, more: &str) -> Outcome<Vec<u8>> {
    let words = "sunlight falls on the roof and the small board wakes ".repeat(step as usize % 6);
    let json = format!(
        r#"{{"$type":"{kind}","text":"step {step}: {words}","langs":["en"],
            "createdAt":"2026-12-01T00:00:00.000Z"{more}}}"#
    );
    let mut bytes = Vec::new();
    let value = from_json(json.as_bytes()).map_err(said("a record"))?;
    value
        .encode(&mut bytes)
        .then_some(bytes)
        .ok_or_else(|| "a record".into())
}

fn rkey(step: u64) -> Outcome<String> {
    Tid::from_parts(BEGIN + step * 1_000_000, 0)
        .map(|tid| tid.to_string())
        .ok_or_else(|| "a time out of range".into())
}

/// One step: the first makes the account, and the others write in it. Mostly it is a post;
/// now and then one is changed or taken out, or has an image, or there are several at once.
fn write_step(store: &Store, step: u64) -> Outcome<Cid> {
    let now = BEGIN + step * 1_000_000;
    if step == 0 {
        let key = SigningKey::from_bytes(Curve::K256, &[0x17; 32]).map_err(said("a key"))?;
        let made = store
            .create_account(DID, &key, now)
            .map_err(said("an account"))?;
        return Ok(made.commit);
    }
    let own = rkey(step)?;
    // Step 10n is there until step 10n + 7 takes it out, and 10n + 1 is changed by 10n + 3.
    let earlier = rkey(step - step % 10 + u64::from(step % 10 == 3))?;
    let mut record = post(POSTS, step, "")?;
    let write = match step % 10 {
        3 if step > 10 => RecordWrite::Update {
            collection: POSTS,
            rkey: &earlier,
            record: &record,
        },
        7 if step > 10 => RecordWrite::Delete {
            collection: POSTS,
            rkey: &earlier,
        },
        5 => {
            record = with_image(store, step, now)?;
            RecordWrite::Create {
                collection: POSTS,
                rkey: &own,
                record: &record,
            }
        }
        _ => RecordWrite::Create {
            collection: POSTS,
            rkey: &own,
            record: &record,
        },
    };
    let mut writes = vec![write];
    let likes: Vec<String> = if step % 10 == 9 {
        (1..20)
            .map(|n| rkey(step).map(|key| format!("{key}-{n}")))
            .collect::<Result<_, _>>()?
    } else {
        Vec::new()
    };
    let like = post(SEVERAL, step, r#","tags":["one of several"]"#)?;
    for rkey in &likes {
        writes.push(RecordWrite::Create {
            collection: SEVERAL,
            rkey,
            record: &like,
        });
    }
    let done = store.write(DID, &writes, now).map_err(said("a write"))?;
    Ok(done.commit)
}

fn with_image(store: &Store, step: u64, now: u64) -> Outcome<Vec<u8>> {
    let size = 3_000 + (step * 977 % 60_000) as usize;
    let image: Vec<u8> = (0..size)
        .map(|i| (i * 31 % 251) as u8 ^ step as u8)
        .collect();
    let account = store
        .account(DID)
        .map_err(said("the account"))?
        .ok_or("no account")?;
    let added = store
        .upload_blob(&account, &mut image.as_slice(), "image/jpeg", now)
        .map_err(said("a blob"))?;
    let (BlobAdded::Added(info) | BlobAdded::AlreadyHere(info)) = added;
    let cid = Cid::of_raw(&image);
    if info.cid != cid {
        return Err(format!("the blob became {} and not {cid}", info.cid));
    }
    post(
        POSTS,
        step,
        &format!(
            r#","embed":{{"$type":"app.bsky.embed.images","images":[{{"alt":"","image":
            {{"$type":"blob","ref":{{"$link":"{cid}"}},"mimeType":"image/jpeg","size":{size}}}}}]}}"#
        ),
    )
}

/// Reads the account's records and blobs, and says a digest of them.
fn reads(store: &Store, did: &str) -> Outcome<()> {
    let account = store
        .account(did)
        .map_err(said("the account"))?
        .ok_or("no account")?;
    let mut digest = CidHasher::new();
    let (mut records, mut blobs) = (0, 0);
    for collection in store
        .collections(&account)
        .map_err(said("the collections"))?
    {
        let mut after: Option<String> = None;
        loop {
            let mut page = Vec::new();
            store
                .list_records(
                    &account,
                    &collection,
                    after.as_deref(),
                    false,
                    50,
                    |rkey, cid, bytes| {
                        page.push((
                            rkey.to_owned(),
                            Record {
                                cid: *cid,
                                bytes: bytes.to_vec(),
                            },
                        ));
                        true
                    },
                )
                .map_err(said("a list"))?;
            let Some((last, _)) = page.last() else { break };
            after = Some(last.clone());
            for (rkey, record) in &page {
                let one = store
                    .record(&account, &collection, rkey)
                    .map_err(said("a record"))?
                    .ok_or_else(|| format!("{collection}/{rkey} is listed and not there"))?;
                if one != *record || Cid::of_drisl(&one.bytes) != one.cid {
                    return Err(format!("{collection}/{rkey} is not what its CID says"));
                }
                digest.update(rkey.as_bytes());
                digest.update(&one.bytes);
                records += 1;
            }
        }
    }
    let mut after = None;
    loop {
        let page = store
            .list_blobs(&account, None, after.as_ref(), 50)
            .map_err(said("the blobs"))?;
        let Some(last) = page.last() else { break };
        after = Some(*last);
        for cid in page {
            let info = store
                .blob(&account, &cid)
                .map_err(said("a blob"))?
                .ok_or_else(|| format!("the blob {cid} is listed and not there"))?;
            let mut bytes = Vec::new();
            File::open(&info.path)
                .and_then(|mut file| file.read_to_end(&mut bytes))
                .map_err(said("a blob's file"))?;
            if Cid::of_raw(&bytes) != cid {
                return Err(format!("the blob {cid} is not what its CID says"));
            }
            blobs += 1;
        }
    }
    println!(
        "= reads {did}: {} {} data {} records {records} blobs {blobs} digest {}",
        account.rev,
        account.commit,
        account.data,
        digest.finish(Codec::Raw)
    );
    Ok(())
}

/// Writes the repo out as a CAR file and says the file's digest.
fn goes_out(store: &Store, did: &str, dir: &str) -> Outcome<()> {
    let path = format!("{dir}/{}.car", did.rsplit(':').next().unwrap_or("out"));
    let mut file = std::io::BufWriter::with_capacity(
        64 * 1024,
        File::create(&path).map_err(said("a file to export to"))?,
    );
    let report = store
        .export_repo(did, &mut file)
        .map_err(said("the export"))?;
    file.flush().map_err(said("the export's end"))?;
    file.get_ref()
        .sync_all()
        .map_err(said("syncing the export"))?;
    drop(file);
    let mut digest = CidHasher::new();
    let mut file = File::open(&path).map_err(said("the export"))?;
    let mut piece = vec![0; 32 * 1024];
    loop {
        let got = file.read(&mut piece).map_err(said("the export"))?;
        if got == 0 {
            break;
        }
        digest.update(&piece[..got]);
    }
    println!(
        "= went out {did}: nodes {} records {} bytes {} digest {}",
        report.nodes,
        report.records,
        report.bytes,
        digest.finish(Codec::Raw)
    );
    Ok(())
}

/// A digest of every event, as the firehose would send them.
fn events(store: &Store) -> Outcome<()> {
    let mut digest = CidHasher::new();
    let (mut after, mut count, mut bytes) = (0, 0, 0);
    loop {
        let next = store
            .next_events(after, 256 * 1024)
            .map_err(said("the events"))?;
        let Some((last, _)) = next.events.last() else {
            break;
        };
        after = *last;
        for (_, frame) in &next.events {
            digest.update(frame);
            bytes += frame.len();
            count += 1;
        }
    }
    println!(
        "= events: {count} last {after} bytes {bytes} digest {}",
        digest.finish(Codec::Raw)
    );
    Ok(())
}

fn whole(store: &Store) -> Outcome<()> {
    match store.quick_check().map_err(said("SQLite's check"))? {
        None => {
            println!("= SQLite finds the store whole");
            Ok(())
        }
        Some(wrong) => Err(format!("SQLite's check: {wrong}")),
    }
}
