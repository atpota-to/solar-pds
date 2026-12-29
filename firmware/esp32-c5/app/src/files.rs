//! Checks that the card's files behave as the store relies on, whatever FAT does: see
//! `main/files.c`. It uses only Rust's standard library, and what it checks is what a Unix
//! does, so all of it can be run on a computer as well.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{FileExt, MetadataExt};

/// Goes through all of it in a new folder at `dir`, which is gone afterwards.
pub fn check(dir: &str) -> Result<(), String> {
    let _ = fs::remove_dir_all(dir);
    fs::create_dir(dir).map_err(|error| format!("a new folder: {error}"))?;
    let steps: [(&str, fn(&str) -> std::io::Result<bool>); 11] = [
        ("writing anew leaves nothing of what was there", anew),
        ("adding to the end", at_the_end),
        ("one file open twice has one size and one content", twice),
        ("a file deleted while open can still be used", deleted),
        ("renaming onto a file replaces it", replaced),
        ("a file renamed while open is the same file", moved),
        (
            "each file has a number, and only its owner may read it",
            numbers,
        ),
        ("a DID can be a name", names),
        ("a file made longer holds zeros there", longer),
        ("a folder with something in it stays", folders),
        ("many random writes read back as written", many),
    ];
    for (what, step) in steps {
        match step(dir) {
            Ok(true) => {}
            Ok(false) => return Err(format!("files: not so: {what}")),
            Err(error) => return Err(format!("files: {what}: {error}")),
        }
    }
    a_few(dir)?;
    fs::remove_dir_all(dir).map_err(|error| format!("removing the folder: {error}"))?;
    match fs::metadata(dir) {
        Ok(_) => Err("files: the folder is still there".into()),
        Err(_) => Ok(()),
    }
}

fn both(path: &str) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

fn anew(dir: &str) -> std::io::Result<bool> {
    let path = format!("{dir}/anew");
    fs::write(&path, b"something long")?;
    fs::write(&path, b"short")?;
    let exists = OpenOptions::new().write(true).create_new(true).open(&path);
    Ok(fs::read(&path)? == b"short"
        && exists.is_err_and(|error| error.kind() == std::io::ErrorKind::AlreadyExists))
}

fn at_the_end(dir: &str) -> std::io::Result<bool> {
    let path = format!("{dir}/end");
    fs::write(&path, b"one")?;
    let mut end = OpenOptions::new().append(true).open(&path)?;
    end.write_all(b" two")?;
    both(&path)?.write_all_at(b"O", 0)?;
    end.write_all(b" three")?;
    Ok(fs::read(&path)? == b"One two three")
}

fn twice(dir: &str) -> std::io::Result<bool> {
    let path = format!("{dir}/twice");
    fs::write(&path, vec![1; 6000])?;
    let (mut a, b) = (both(&path)?, both(&path)?);
    a.seek(SeekFrom::End(0))?;
    a.write_all(&[2; 6000])?;
    b.write_all_at(&[3; 100], 5990)?;
    let mut seen = vec![0; 200];
    a.read_exact_at(&mut seen, 5950)?;
    let sizes = (a.metadata()?.len(), b.metadata()?.len());
    drop(a);
    drop(b);
    let whole = fs::read(&path)?;
    Ok(sizes == (12_000, 12_000)
        && whole.len() == 12_000
        && seen[..] == whole[5950..6150]
        && whole[5989..5991] == [1, 3]
        && whole[6089..6091] == [3, 2])
}

fn deleted(dir: &str) -> std::io::Result<bool> {
    let path = format!("{dir}/deleted");
    fs::write(&path, b"old")?;
    let mut old = both(&path)?;
    fs::remove_file(&path)?;
    let gone = fs::metadata(&path).is_err();
    fs::write(&path, b"new, and longer")?;
    old.write_all_at(b"still", 3)?;
    old.sync_all()?;
    let mut text = String::new();
    old.read_to_string(&mut text)?;
    let differ = old.metadata()?.ino() != fs::metadata(&path)?.ino();
    drop(old);
    Ok(gone && differ && text == "oldstill" && fs::read(&path)? == b"new, and longer")
}

fn replaced(dir: &str) -> std::io::Result<bool> {
    let (from, to) = (format!("{dir}/from"), format!("{dir}/to"));
    fs::write(&from, b"the new")?;
    fs::write(&to, b"the old")?;
    let mut held = File::open(&to)?;
    fs::rename(&from, &to)?;
    let mut old = String::new();
    held.read_to_string(&mut old)?;
    Ok(old == "the old" && fs::read(&to)? == b"the new" && fs::metadata(&from).is_err())
}

fn moved(dir: &str) -> std::io::Result<bool> {
    let (from, to) = (format!("{dir}/before"), format!("{dir}/after"));
    fs::write(&from, b"some")?;
    let held = both(&from)?;
    let before = held.metadata()?.ino();
    fs::rename(&from, &to)?;
    held.write_all_at(b"thing", 4)?;
    held.sync_data()?;
    Ok(fs::read(&to)? == b"something"
        && held.metadata()?.ino() == before
        && fs::metadata(&to)?.ino() == before)
}

/// Also for a test by itself, after a start that followed a cut: a few files are written, read again and
/// deleted.
pub fn a_few(dir: &str) -> Result<(), String> {
    let act = |n: usize| -> std::io::Result<bool> {
        let path = format!("{dir}/a-file-with-a-long-name-{n}");
        let bytes = vec![u8::try_from(n).unwrap_or_default(); 40_000 * n];
        fs::write(&path, &bytes)?;
        File::open(&path)?.sync_all()?;
        let same = fs::read(&path)? == bytes;
        fs::remove_file(&path)?;
        Ok(same)
    };
    for n in 1..4 {
        match act(n) {
            Ok(true) => {}
            Ok(false) => return Err(format!("file {n} reads as something else")),
            Err(error) => return Err(format!("file {n}: {error}")),
        }
    }
    Ok(())
}

/// Makes two files in `dir`, says so with `ready`, and then does one thing that changes a
/// name or what a name stands for: `kind` is one of `RENAMES` in `trials.py`, which cuts it
/// off everywhere in that and looks at what the card has then.
#[cfg_attr(not(target_os = "espidf"), expect(dead_code))]
pub fn renaming(
    dir: &str,
    kind: &str,
    ready: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("renaming, {kind}: {error}");
    let (from, to) = (format!("{dir}/from"), format!("{dir}/to"));
    let act = || -> std::io::Result<[Option<File>; 2]> {
        fs::write(&from, vec![b'n'; 70_000])?;
        File::open(&from)?.sync_all()?;
        if kind != "new" && kind != "open" {
            fs::write(&to, vec![b'o'; 90_000])?;
            File::open(&to)?.sync_all()?;
        }
        let from_open = matches!(kind, "open" | "both-open");
        let to_open = matches!(kind, "both-open" | "delete" | "shorten");
        Ok([
            from_open.then(|| both(&from)).transpose()?,
            to_open.then(|| both(&to)).transpose()?,
        ])
    };
    let held = act().map_err(failed)?;
    ready()?;
    match (kind, &held[1]) {
        ("delete", _) => fs::remove_file(&to),
        ("shorten", Some(file)) => file.set_len(40_000).and_then(|()| file.sync_all()),
        _ => fs::rename(&from, &to),
    }
    .map_err(failed)
}

fn numbers(dir: &str) -> std::io::Result<bool> {
    let (one, two) = (format!("{dir}/one"), format!("{dir}/two"));
    fs::write(&one, b"")?;
    fs::write(&two, b"")?;
    let (a, b) = (File::open(&one)?, File::open(&two)?);
    let (a, b) = (a.metadata()?, b.metadata()?);
    Ok(a.ino() != 0
        && a.ino() != b.ino()
        && a.ino() == fs::metadata(&one)?.ino()
        && a.mode() & 0o077 == 0
        && fs::metadata(dir)?.mode() & 0o077 == 0
        && a.is_file()
        && fs::metadata(dir)?.is_dir())
}

fn names(dir: &str) -> std::io::Result<bool> {
    let name = "did:plc:ewvi7nxzyoun6zhxrhs64oiz";
    let folder = format!("{dir}/{name}");
    fs::create_dir(&folder)?;
    fs::write(format!("{folder}/a"), b"")?;
    let names: Vec<_> = fs::read_dir(dir)?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let real = fs::canonicalize(&folder)?;
    Ok(names.iter().any(|found| found == name) && real.to_str() == Some(&folder))
}

fn longer(dir: &str) -> std::io::Result<bool> {
    // The room that this file had is what the next one is likely to get.
    let path = format!("{dir}/longer");
    fs::write(&path, vec![7; 70_000])?;
    fs::remove_file(&path)?;
    fs::write(&path, b"x")?;
    let file = both(&path)?;
    file.set_len(40_000)?;
    file.write_all_at(b"y", 60_000)?;
    let grown = fs::read(&path)?;
    file.set_len(3)?;
    let is = grown.len() == 60_001
        && grown[0] == b'x'
        && grown[60_000] == b'y'
        && grown[1..60_000].iter().all(|byte| *byte == 0);
    Ok(is && fs::read(&path)? == [b'x', 0, 0])
}

fn folders(dir: &str) -> std::io::Result<bool> {
    let folder = format!("{dir}/folder");
    fs::create_dir_all(format!("{folder}/within"))?;
    let kept = fs::remove_dir(&folder).is_err();
    File::open(&folder)?.sync_all()?;
    fs::remove_dir(format!("{folder}/within"))?;
    fs::remove_dir(&folder)?;
    Ok(kept && File::open(&folder).is_err())
}

/// Writes at random places through two openings of one file, does the same to a copy in
/// memory, and compares.
fn many(dir: &str) -> std::io::Result<bool> {
    let path = format!("{dir}/many");
    fs::write(&path, b"")?;
    let files = [both(&path)?, both(&path)?];
    let mut copy: Vec<u8> = Vec::new();
    let mut random = 1u32;
    let mut next = |below: usize| {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random as usize % below
    };
    for round in 0..300 {
        let file = &files[next(2)];
        let (at, size) = (next(90_000), next(9_000) + 1);
        if next(20) == 0 {
            file.set_len(at as u64)?;
            copy.resize(at, 0);
            continue;
        }
        // Its period divides no sector and no cluster, so nothing in the wrong place fits.
        let bytes: Vec<u8> = (0..size).map(|n| (n % 251) as u8 ^ round as u8).collect();
        file.write_all_at(&bytes, at as u64)?;
        if copy.len() < at + size {
            copy.resize(at + size, 0);
        }
        copy[at..at + size].copy_from_slice(&bytes);
        let from = next(copy.len());
        let mut back = vec![0; next(9_000).min(copy.len() - from)];
        files[next(2)].read_exact_at(&mut back, from as u64)?;
        if back != copy[from..from + back.len()] {
            return Ok(false);
        }
    }
    drop(files);
    Ok(fs::read(&path)? == copy)
}
