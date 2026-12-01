//! Checks a repo export against every rule the core enforces, and measures
//! what that costs.
//!
//! ```text
//! repocheck <export.car> [--key <multikey or did:key>] [--rebuild] [--bench <commits>]
//! ```
//!
//! `--rebuild` builds the tree again from the export's keys, in shuffled
//! order, and compares the root with the one in the commit. `--bench` applies
//! single-record commits on top of the repo and reports what each one costs.
//!
//! ```text
//! repocheck --make <records> <out.car> [--blobs <dir>]
//! ```
//!
//! writes a made-up repo, the same every time, for running all of the above
//! without a network. Lines starting with `METRIC` are for `tools/budget.py`.
//!
//! ```text
//! repocheck --script <seed> <operations> <ops.txt> <roots.txt>
//! ```
//!
//! writes a script of random tree operations and the root ours has at each
//! checkpoint, for `tools/compare-reference.sh` to run through the reference
//! implementation.
//!
//! An export from any PDS should pass. What this checks:
//!
//! - every block hashes to the CID that names it;
//! - the commit decodes strictly and encodes back to the same bytes, and if a
//!   key is given, its signature verifies;
//! - a strict walk of the tree passes, and every node encodes back to its
//!   own bytes;
//! - every key is a valid repo path and every record is present.
//!
//! Records are also run through the strict decoder. A record that fails is
//! counted and reported, not treated as a broken repo: records are whatever
//! their author's software wrote.

mod alloc;
mod bench;
mod make;
mod rebuild;
mod script;

use solarpds_drisl::{Cid, ErrorKind, validate};
use solarpds_mst::{BlockStore, Visit, WalkOptions, walk};
use solarpds_repo::{CarReader, Commit, PublicKey};
use solarpds_syntax::RepoPath;
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::process::ExitCode;
use std::time::Instant;

#[global_allocator]
static ALLOC: alloc::Counting = alloc::Counting;

/// The blocks of a CAR file, looked up in place.
pub struct CarStore<'a> {
    pub blocks: HashMap<Cid, &'a [u8]>,
    pub reads: usize,
}

/// A small seeded random source (SplitMix64), so runs can be repeated.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n as u64) as usize
    }
}

impl BlockStore for CarStore<'_> {
    type Error = Infallible;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Infallible> {
        buf.clear();
        self.reads += 1;
        Ok(match self.blocks.get(cid) {
            Some(bytes) => {
                buf.extend_from_slice(bytes);
                true
            }
            None => false,
        })
    }
}

pub fn mib(bytes: usize) -> String {
    format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|a| a == "--script") {
        args.next();
        let usage = "usage: repocheck --script <seed> <operations> <ops.txt> <roots.txt>";
        let seed = args
            .next()
            .ok_or(usage)?
            .parse::<u64>()
            .map_err(|e| e.to_string())?;
        let operations = args
            .next()
            .ok_or(usage)?
            .parse::<usize>()
            .map_err(|e| e.to_string())?;
        script::run(
            seed,
            operations,
            &args.next().ok_or(usage)?,
            &args.next().ok_or(usage)?,
        )?;
        return Ok(true);
    }
    if args.peek().is_some_and(|a| a == "--make") {
        args.next();
        let usage = "usage: repocheck --make <records> <out.car> [--blobs <dir>]";
        let records = args.next().ok_or(usage)?;
        let records = records
            .parse::<usize>()
            .map_err(|e| format!("{records}: {e}"))?;
        let out = args.next().ok_or(usage)?;
        let blobs = match args.next().as_deref() {
            Some("--blobs") => Some(args.next().ok_or(usage)?),
            Some(_) => return Err(usage.into()),
            None => None,
        };
        make::run(records, &out, blobs.as_deref())?;
        return Ok(true);
    }
    let mut path = None;
    let mut key = None;
    let mut rebuild = false;
    let mut bench = None;
    while let Some(arg) = args.next() {
        if arg == "--key" {
            key = Some(args.next().ok_or("--key needs a value")?);
        } else if arg == "--rebuild" {
            rebuild = true;
        } else if arg == "--bench" {
            let n = args.next().ok_or("--bench needs a number of commits")?;
            bench = Some(
                n.parse::<usize>()
                    .map_err(|e| format!("--bench {n}: {e}"))?,
            );
        } else if path.is_none() {
            path = Some(arg);
        } else {
            return Err(format!("unexpected argument {arg:?}"));
        }
    }
    let path = path.ok_or("usage: repocheck <export.car> [--key <multikey or did:key>] [--rebuild] [--bench <commits>]")?;
    let file = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
    println!("file                 {path}");
    println!(
        "size                 {} bytes ({})",
        file.len(),
        mib(file.len())
    );
    let mut problems = 0usize;
    let mut problem = |what: String| {
        problems += 1;
        if problems <= 20 {
            println!("PROBLEM              {what}");
        }
    };

    // Pass 1: read every block and check it against its CID.
    let started = Instant::now();
    let reader = CarReader::new(&file).map_err(|e| e.to_string())?;
    let roots = reader.roots().to_vec();
    let mut store = CarStore {
        blocks: HashMap::new(),
        reads: 0,
    };
    let (mut duplicates, mut block_bytes) = (0usize, 0usize);
    for block in reader {
        let (cid, data) = block.map_err(|e| e.to_string())?;
        if !cid.matches(data) {
            problem(format!("block {cid} does not match its hash"));
        }
        block_bytes += data.len();
        if store.blocks.insert(cid, data).is_some() {
            duplicates += 1;
        }
    }
    println!(
        "blocks               {} ({} duplicates), {} of content, hashed in {:.0?}",
        store.blocks.len(),
        duplicates,
        mib(block_bytes),
        started.elapsed()
    );

    // The commit.
    let root = *roots.first().ok_or("the CAR header lists no root")?;
    let commit_bytes = *store
        .blocks
        .get(&root)
        .ok_or("the commit block is missing")?;
    let commit = Commit::decode(commit_bytes).map_err(|e| e.to_string())?;
    let mut again = Vec::new();
    commit.encode(&mut again);
    if again != commit_bytes {
        problem("the commit does not encode back to its own bytes".into());
    }
    println!("commit               {root}");
    println!("  did                {}", commit.did);
    println!("  rev                {}", commit.rev);
    println!("  data               {}", commit.data);
    match key {
        Some(key) => {
            let key = key.trim();
            let parsed = match key.strip_prefix("did:key:") {
                Some(_) => PublicKey::from_did_key(key),
                None => PublicKey::from_multikey(key),
            }
            .map_err(|e| e.to_string())?;
            match commit.verify(&parsed) {
                Ok(()) => println!("  signature          valid ({:?})", parsed.curve()),
                Err(_) => problem("the commit signature does not verify".into()),
            }
        }
        None => println!("  signature          not checked (no --key)"),
    }

    // Pass 2a: walk the tree with every check on and a visitor that keeps
    // nothing, to measure what the walk itself needs.
    let before = alloc::mark();
    let mut visited = 0usize;
    let measured = walk(&mut store, &commit.data, WalkOptions::default(), |_| {
        visited += 1;
        true
    });
    let usage = alloc::since(before);
    store.reads = 0;

    // Pass 2b: walk again, this time collecting what the report needs.
    let mut nodes = 0usize;
    let mut node_bytes = 0usize;
    let mut max_entries = 0usize;
    let mut layers: BTreeMap<u32, usize> = BTreeMap::new();
    let mut leaves: Vec<(Vec<u8>, Cid)> = Vec::new();
    let mut scratch = Vec::new();
    let mut node_mismatch = 0usize;
    let started = Instant::now();
    let walked = walk(&mut store, &commit.data, WalkOptions::default(), |v| {
        match v {
            Visit::Node {
                layer, bytes, node, ..
            } => {
                nodes += 1;
                node_bytes += bytes.len();
                max_entries = max_entries.max(node.entries.len());
                *layers.entry(layer).or_default() += 1;
                scratch.clear();
                node.encode(&mut scratch);
                if scratch != bytes {
                    node_mismatch += 1;
                }
            }
            Visit::Leaf { key, value } => leaves.push((key.to_vec(), *value)),
        }
        true
    });
    let walk_time = started.elapsed();
    if let Err(e) = walked {
        problem(format!("tree: {e}"));
    }
    if measured.is_ok() && visited != nodes + leaves.len() {
        problem("two walks of the same tree saw different things".into());
    }
    if node_mismatch > 0 {
        problem(format!(
            "{node_mismatch} tree nodes do not encode back to their own bytes"
        ));
    }
    println!(
        "tree                 {nodes} nodes, {}, walked and checked in {walk_time:.0?}",
        mib(node_bytes)
    );
    println!(
        "  layers             {}",
        layers
            .iter()
            .rev()
            .map(|(l, n)| format!("L{l}:{n}"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    println!("  largest node       {max_entries} keys");
    println!("  records            {}", leaves.len());
    println!(
        "  walk heap          peak {} bytes above where it started",
        usage.peak_bytes
    );
    println!("METRIC walk_peak_heap_bytes {}", usage.peak_bytes);
    println!(
        "METRIC walk_allocations_per_node {:.2}",
        usage.allocations as f64 / nodes.max(1) as f64
    );
    println!(
        "  walk allocations   {} ({:.1} per node), {} in all",
        usage.allocations,
        usage.allocations as f64 / nodes.max(1) as f64,
        mib(usage.allocated_bytes)
    );

    // Pass 3: the records.
    let started = Instant::now();
    let mut missing = 0usize;
    let mut bad_paths = 0usize;
    let mut record_bytes = 0usize;
    let mut not_canonical: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for (key, cid) in &leaves {
        let path = std::str::from_utf8(key)
            .ok()
            .filter(|p| RepoPath::new(p).is_ok());
        if path.is_none() {
            bad_paths += 1;
            if bad_paths <= 5 {
                println!("  odd path           {:?}", String::from_utf8_lossy(key));
            }
        }
        let Some(bytes) = store.blocks.get(cid) else {
            missing += 1;
            continue;
        };
        record_bytes += bytes.len();
        if let Err(e) = validate(bytes) {
            let kind = match e.kind {
                ErrorKind::Float => "contains a float".to_owned(),
                other => format!("{other:?}"),
            };
            let entry = not_canonical
                .entry(kind)
                .or_insert((0, String::from_utf8_lossy(key).into_owned()));
            entry.0 += 1;
        }
    }
    if missing > 0 {
        problem(format!(
            "{missing} records are named by the tree but not in the file"
        ));
    }
    if bad_paths > 0 {
        problem(format!("{bad_paths} keys are not valid repo paths"));
    }
    println!(
        "records              {} of content, checked in {:.0?}",
        mib(record_bytes),
        started.elapsed()
    );
    if not_canonical.is_empty() {
        println!("  strict decoding    every record is canonical DRISL without floats");
    } else {
        for (kind, (count, example)) in &not_canonical {
            println!("  strict decoding    {count} refused: {kind} (for example {example})");
        }
    }

    // What is in the file but not part of the repo.
    let reachable = 1 + nodes + leaves.len() - missing;
    let extra = store.blocks.len().saturating_sub(reachable);
    println!("unreferenced blocks  {extra}");
    println!("block reads          {} for the walk", store.reads);

    if rebuild && let Err(e) = rebuild::run(&leaves, &commit.data) {
        problem(e);
    }
    if let Some(commits) = bench {
        bench::run(&mut store, &commit, &leaves, commits)?;
    }

    if problems == 0 {
        println!("result               ok");
    } else {
        println!("result               {problems} problems");
    }
    Ok(problems == 0)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("repocheck: {e}");
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    //! Checks that need the counting allocator, which only this crate has:
    //! the core forbids the `unsafe` an allocator takes.

    use crate::alloc;
    use solarpds_drisl::Value;
    use solarpds_mst::Node;
    use solarpds_repo::CarReader;

    /// A decoder must not set memory aside on the strength of a count the
    /// input merely claims. Each input here claims far more items than it
    /// holds and then turns to garbage, so decoding fails at the first item.
    /// Before it fails, almost nothing may have been reserved.
    ///
    /// This is one test on purpose: the counters are shared by the whole
    /// process, and a second test running alongside would disturb them.
    #[test]
    fn claimed_counts_do_not_reserve_memory() {
        const CLAIM: u32 = 2_000_000;
        const LIMIT: usize = 64 * 1024;

        // A tree node whose entry list claims two million entries.
        let mut node = vec![0xa2, 0x61, 0x65, 0x9a];
        node.extend_from_slice(&CLAIM.to_be_bytes());
        node.resize(node.len() + CLAIM as usize, 0);
        let mark = alloc::mark();
        assert!(Node::decode(&node).is_err());
        let peak = alloc::since(mark).peak_bytes;
        assert!(
            peak < LIMIT,
            "decoding a node reserved {peak} bytes for a {} byte input",
            node.len()
        );

        // Thirty-one arrays, one inside the next, each claiming a million items.
        let mut nested = Vec::new();
        for _ in 0..31 {
            nested.push(0x9a);
            nested.extend_from_slice(&1_000_000u32.to_be_bytes());
        }
        nested.resize(nested.len() + 1_000_000, 0xff);
        let mark = alloc::mark();
        assert!(Value::decode(&nested).is_err());
        let peak = alloc::since(mark).peak_bytes;
        assert!(
            peak < LIMIT,
            "decoding a value reserved {peak} bytes for a {} byte input",
            nested.len()
        );

        // A CAR header that claims a million roots.
        let mut header = vec![0xa2, 0x65];
        header.extend_from_slice(b"roots");
        header.push(0x9a);
        header.extend_from_slice(&1_000_000u32.to_be_bytes());
        header.resize(header.len() + 1_000_000, 0);
        let mut car = Vec::new();
        solarpds_drisl::varint::write(header.len() as u64, &mut car);
        car.extend_from_slice(&header);
        let mark = alloc::mark();
        assert!(CarReader::new(&car).is_err());
        let peak = alloc::since(mark).peak_bytes;
        assert!(
            peak < LIMIT,
            "reading a CAR header reserved {peak} bytes for a {} byte input",
            car.len()
        );

        // Real, wide input still decodes: a list of 100,000 small integers.
        let mut wide = vec![0x9a];
        wide.extend_from_slice(&100_000u32.to_be_bytes());
        wide.resize(wide.len() + 100_000, 0x01);
        assert!(matches!(Value::decode(&wide), Ok(Value::Array(items)) if items.len() == 100_000));
    }
}
