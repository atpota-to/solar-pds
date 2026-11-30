//! Links every part of the core into a bare-metal image, to measure how much
//! flash it needs.
//!
//! This is never run. It exists so that "the core needs no operating system"
//! is checked by a linker, and so the core's size on a microcontroller is a
//! number that can be tracked. Everything goes through `black_box`, so the
//! compiler cannot work out any answer ahead of time and drop the code.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::hint::black_box;
use core::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use solarpds_drisl::{Cid, Value};
use solarpds_mst::{MemoryStore, WalkOptions, walk};
use solarpds_repo::{
    CarReader, Commit, Curve, PublicKey, SigningKey, Write, apply_writes, write_block, write_header,
};
use solarpds_syntax::{AtIdentifier, Tid};

const HEAP_SIZE: usize = 64 * 1024;

struct Heap(UnsafeCell<[u8; HEAP_SIZE]>);
// SAFETY: the image has one thread and is never run.
unsafe impl Sync for Heap {}
static HEAP: Heap = Heap(UnsafeCell::new([0; HEAP_SIZE]));
static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The simplest allocator that links: hands out memory and never takes it back.
struct Bump;

// SAFETY: each call returns a distinct, aligned range inside HEAP, or null.
unsafe impl GlobalAlloc for Bump {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let start = (NEXT.load(Relaxed) + layout.align() - 1) & !(layout.align() - 1);
        let end = start + layout.size();
        if end > HEAP_SIZE {
            return core::ptr::null_mut();
        }
        NEXT.store(end, Relaxed);
        unsafe { HEAP.0.get().cast::<u8>().add(start) }
    }

    unsafe fn dealloc(&self, _: *mut u8, _: Layout) {}
}

#[global_allocator]
static ALLOCATOR: Bump = Bump;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

/// Reads a repo export, checks it, changes it and signs the result.
fn exercise(car: &[u8], text: &str, secret: &[u8], now: u64) -> Option<usize> {
    // Identifiers.
    let who = AtIdentifier::new(text).ok()?;

    // A CAR file into a block store, each block checked against its hash.
    let reader = CarReader::new(car).ok()?;
    let root = *reader.roots().first()?;
    let mut store = MemoryStore::new();
    for block in reader {
        let (cid, data) = block.ok()?;
        if cid.matches(data) {
            store.put(cid, data.to_vec());
        }
    }

    // The commit and its signature.
    let commit = Commit::decode(store.bytes(&root)?).ok()?;
    commit.verify(&PublicKey::from_did_key(text).ok()?).ok()?;

    // A full strict walk of the tree.
    let mut seen = 0usize;
    walk(&mut store, &commit.data, WalkOptions::default(), |_| {
        seen += 1;
        true
    })
    .ok()?;

    // Generic data, as the JSON layer will use it.
    let mut out = Vec::new();
    Value::decode(car).ok()?.encode(&mut out);

    // A batch of writes, with the reverse check.
    let record = Cid::of_drisl(car);
    let change = apply_writes(
        &mut store,
        Some(&commit.data),
        &[
            Write::Create { path: text, cid: record },
            Write::Update { path: who.as_str(), cid: record },
            Write::Delete { path: text },
        ],
    )
    .ok()?;

    // A new signed commit on each curve, and a CAR file to carry it.
    let rev = Tid::next(Some(commit.rev), now, 1)?;
    for curve in [Curve::K256, Curve::P256] {
        let key = SigningKey::from_bytes(curve, secret).ok()?;
        let next = Commit::sign(&commit.did, rev, change.root, None, &key);
        let mut bytes = Vec::new();
        next.encode(&mut bytes);
        let cid = Cid::of_drisl(&bytes);
        write_header(&mut out, &cid);
        write_block(&mut out, &cid, &bytes);
        out.extend_from_slice(key.public().to_did_key().as_bytes());
    }
    for (cid, bytes) in &change.added {
        write_block(&mut out, cid, bytes);
    }
    Some(out.len() + seen + change.proof.len() + change.removed.len())
}

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    let car: &[u8] = black_box(&[]);
    let text: &str = black_box("");
    let secret: &[u8] = black_box(&[]);
    let now: u64 = black_box(0);
    black_box(exercise(car, text, secret, now));
    loop {}
}
