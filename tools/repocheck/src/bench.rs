//! What one commit costs, measured on a real repo.
//!
//! Each scenario applies single commits on top of the repo as exported and
//! counts what the core did for each: blocks read, nodes written, bytes that
//! would go to disk and into the commit event, allocations, and the highest
//! the heap got. Those counts do not depend on the machine. The times do, and
//! are only a rough guide.

use crate::{CarStore, Rng, alloc};
use solarpds_drisl::Cid;
use solarpds_mst::BlockStore;
use solarpds_repo::{Commit, Curve, SigningKey, TreeChange, Write, apply_writes};
use solarpds_syntax::Tid;
use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::time::{Duration, Instant};

/// The exported repo with later commits laid over it.
struct Live<'a, 'b> {
    base: &'b CarStore<'a>,
    added: HashMap<Cid, Vec<u8>>,
    removed: HashSet<Cid>,
    reads: usize,
}

impl BlockStore for Live<'_, '_> {
    type Error = Infallible;

    fn get(&mut self, cid: &Cid, buf: &mut Vec<u8>) -> Result<bool, Infallible> {
        buf.clear();
        self.reads += 1;
        if let Some(bytes) = self.added.get(cid) {
            buf.extend_from_slice(bytes);
            return Ok(true);
        }
        if self.removed.contains(cid) {
            return Ok(false);
        }
        Ok(match self.base.blocks.get(cid) {
            Some(bytes) => {
                buf.extend_from_slice(bytes);
                true
            }
            None => false,
        })
    }
}

impl Live<'_, '_> {
    fn bytes_of(&self, cid: &Cid) -> usize {
        self.added
            .get(cid)
            .map(Vec::len)
            .or_else(|| self.base.blocks.get(cid).map(|b| b.len()))
            .unwrap_or(0)
    }

    fn commit(&mut self, change: &TreeChange) {
        for cid in &change.removed {
            if self.added.remove(cid).is_none() {
                self.removed.insert(*cid);
            }
        }
        for (cid, bytes) in &change.added {
            self.removed.remove(cid);
            self.added.insert(*cid, bytes.clone());
        }
    }
}

#[derive(Default)]
struct Samples {
    reads: Vec<usize>,
    nodes_written: Vec<usize>,
    bytes_written: Vec<usize>,
    nodes_deleted: Vec<usize>,
    event_nodes: Vec<usize>,
    event_bytes: Vec<usize>,
    peak: Vec<usize>,
    allocations: Vec<usize>,
    time: Vec<Duration>,
}

fn mean_max(v: &[usize]) -> String {
    let mean = v.iter().sum::<usize>() as f64 / v.len().max(1) as f64;
    format!("{mean:>8.1} {:>7}", v.iter().max().copied().unwrap_or(0))
}

fn mean(v: &[usize]) -> f64 {
    v.iter().sum::<usize>() as f64 / v.len().max(1) as f64
}

impl Samples {
    /// The same numbers in a form `tools/budget.py` reads.
    fn metrics(&self, name: &str) {
        println!("METRIC {name}_blocks_read_mean {:.2}", mean(&self.reads));
        println!(
            "METRIC {name}_bytes_written_mean {:.0}",
            mean(&self.bytes_written)
        );
        println!(
            "METRIC {name}_event_bytes_mean {:.0}",
            mean(&self.event_bytes)
        );
        println!(
            "METRIC {name}_allocations_mean {:.1}",
            mean(&self.allocations)
        );
        println!(
            "METRIC {name}_peak_heap_bytes_max {}",
            self.peak.iter().max().copied().unwrap_or(0)
        );
    }

    fn report(&self, name: &str) {
        let mut times = self.time.clone();
        times.sort();
        let median = times.get(times.len() / 2).copied().unwrap_or_default();
        println!(
            "  {name:<18} {} | {} {} | {} | {} {} | {} | {} | {median:>7.0?}",
            mean_max(&self.reads),
            mean_max(&self.nodes_written),
            mean_max(&self.bytes_written),
            mean_max(&self.nodes_deleted),
            mean_max(&self.event_nodes),
            mean_max(&self.event_bytes),
            mean_max(&self.peak),
            mean_max(&self.allocations),
        );
    }
}

fn one(
    live: &mut Live<'_, '_>,
    root: &mut Cid,
    writes: &[Write<'_>],
    samples: &mut Samples,
) -> Result<(), String> {
    live.reads = 0;
    let started = Instant::now();
    let mark = alloc::mark();
    let change = apply_writes(live, Some(root), writes).map_err(|e| e.to_string())?;
    let usage = alloc::since(mark);
    samples.time.push(started.elapsed());
    samples.reads.push(live.reads);
    samples.nodes_written.push(change.added.len());
    samples
        .bytes_written
        .push(change.added.iter().map(|(_, b)| b.len()).sum());
    samples.nodes_deleted.push(change.removed.len());
    samples
        .event_nodes
        .push(change.added.len() + change.proof.len());
    let proof_bytes: usize = change.proof.iter().map(|c| live.bytes_of(c)).sum();
    samples
        .event_bytes
        .push(change.added.iter().map(|(_, b)| b.len()).sum::<usize>() + proof_bytes);
    samples.peak.push(usage.peak_bytes);
    samples.allocations.push(usage.allocations);
    live.commit(&change);
    *root = change.root;
    Ok(())
}

pub fn run(
    base: &mut CarStore<'_>,
    commit: &Commit,
    leaves: &[(Vec<u8>, Cid)],
    commits: usize,
) -> Result<(), String> {
    let mut rng = Rng(0xbe9c);
    let mut live = Live {
        base,
        added: HashMap::new(),
        removed: HashSet::new(),
        reads: 0,
    };
    let mut root = commit.data;
    let record = |rng: &mut Rng| Cid::of_drisl(&rng.next_u64().to_be_bytes());
    // Record keys later than anything in the repo, as new posts would have.
    let mut clock = commit.rev.timestamp_micros();
    let mut tid = || {
        clock += 1_000_000;
        Tid::from_parts(clock, 0)
            .map(|t| t.to_string())
            .unwrap_or_default()
    };

    println!("cost per commit      {commits} commits per row; each cell is mean and max");
    println!(
        "  {:<18} {:>16} | {:>16} {:>16} | {:>16} | {:>16} {:>16} | {:>16} | {:>16} | {:>7}",
        "",
        "blocks read",
        "nodes written",
        "bytes written",
        "nodes deleted",
        "event nodes",
        "event bytes",
        "peak heap bytes",
        "allocations",
        "median"
    );

    for (name, collection) in [
        ("new post", "app.bsky.feed.post"),
        ("new like", "app.bsky.feed.like"),
    ] {
        let mut samples = Samples::default();
        for _ in 0..commits {
            let path = format!("{collection}/{}", tid());
            one(
                &mut live,
                &mut root,
                &[Write::Create {
                    path: &path,
                    cid: record(&mut rng),
                }],
                &mut samples,
            )?;
        }
        samples.report(name);
        samples.metrics(&name.replace(' ', "_"));
    }

    // Anywhere in the tree: replace, then delete, records picked at random.
    let mut picks: Vec<usize> = (0..leaves.len()).collect();
    for i in (1..picks.len()).rev() {
        picks.swap(i, rng.below(i + 1));
    }
    let take = commits.min(picks.len() / 2);
    let mut samples = Samples::default();
    for i in &picks[..take] {
        let path = String::from_utf8_lossy(&leaves[*i].0);
        one(
            &mut live,
            &mut root,
            &[Write::Update {
                path: &path,
                cid: record(&mut rng),
            }],
            &mut samples,
        )?;
    }
    samples.report("edit, random");
    samples.metrics("random_edit");
    let mut samples = Samples::default();
    for i in &picks[take..2 * take] {
        let path = String::from_utf8_lossy(&leaves[*i].0);
        one(
            &mut live,
            &mut root,
            &[Write::Delete { path: &path }],
            &mut samples,
        )?;
    }
    samples.report("delete, random");
    samples.metrics("random_delete");

    // Ten records in one commit, as a client batching writes would send.
    let mut samples = Samples::default();
    for _ in 0..commits.div_ceil(10) {
        let paths: Vec<String> = (0..10)
            .map(|_| format!("app.bsky.feed.like/{}", tid()))
            .collect();
        let writes: Vec<Write<'_>> = paths
            .iter()
            .map(|path| Write::Create {
                path,
                cid: record(&mut rng),
            })
            .collect();
        one(&mut live, &mut root, &writes, &mut samples)?;
    }
    samples.report("ten likes at once");

    // Signing, which every commit also pays for.
    let key = SigningKey::from_bytes(Curve::K256, &[7u8; 32]).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let rounds = 200u32;
    let mut last = None;
    for i in 0..rounds {
        let rev = Tid::from_parts(clock + u64::from(i), 0).ok_or("revision out of range")?;
        last = Some(Commit::sign(&commit.did, rev, root, None, &key));
    }
    let per = started.elapsed() / rounds;
    let mut bytes = Vec::new();
    if let Some(c) = &last {
        c.encode(&mut bytes);
    }
    println!(
        "  signing            {per:.0?} per commit on this machine (secp256k1); a signed commit is {} bytes",
        bytes.len()
    );
    Ok(())
}
