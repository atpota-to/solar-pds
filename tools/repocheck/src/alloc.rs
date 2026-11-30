//! A global allocator that counts, so the tool can report how much memory a
//! piece of work needed without relying on the operating system's view.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

pub struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static CALLS: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    CALLS.fetch_add(1, Relaxed);
    TOTAL.fetch_add(by, Relaxed);
    let live = LIVE.fetch_add(by, Relaxed) + by;
    PEAK.fetch_max(live, Relaxed);
}

// SAFETY: every call is passed straight to the system allocator with the
// arguments it was given. The counters are only read and written atomically.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            grew(layout.size());
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let p = unsafe { System.realloc(ptr, layout, new_size) };
        if !p.is_null() {
            LIVE.fetch_sub(layout.size(), Relaxed);
            grew(new_size);
        }
        p
    }
}

/// A reading of the counters.
#[derive(Clone, Copy)]
pub struct Mark {
    live: usize,
    calls: usize,
    total: usize,
}

/// Starts a measurement: remembers the counters and resets the peak to the
/// current level.
pub fn mark() -> Mark {
    let live = LIVE.load(Relaxed);
    PEAK.store(live, Relaxed);
    Mark {
        live,
        calls: CALLS.load(Relaxed),
        total: TOTAL.load(Relaxed),
    }
}

/// What happened since a mark.
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    /// How far above the starting level the heap got at its highest.
    pub peak_bytes: usize,
    /// How many allocations were made.
    pub allocations: usize,
    /// How many bytes were allocated in all, including ones freed again.
    pub allocated_bytes: usize,
}

pub fn since(mark: Mark) -> Usage {
    Usage {
        peak_bytes: PEAK.load(Relaxed).saturating_sub(mark.live),
        allocations: CALLS.load(Relaxed) - mark.calls,
        allocated_bytes: TOTAL.load(Relaxed) - mark.total,
    }
}
