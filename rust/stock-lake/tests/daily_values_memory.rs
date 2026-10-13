//! Measurement harness (SB-70, lead 46 2026-10-13): the heap a `DailyValueBook` holds once it has
//! read a market's `daily_values` partitions, and its peak while reading — the desk's setups
//! overlay keeps one book per lake (`stock-host` `chart/setups.rs` `lane_turnover`). A counting
//! global allocator measures the heap exactly (no OS working-set noise).
//!
//! Ignored by default; run against a lake, read-only:
//!
//! ```text
//! set DAILY_VALUES_LAKE=C:\...\data\lake\canonical
//! cargo test -p stock-lake --test daily_values_memory -- --ignored --nocapture
//! ```

use std::alloc::{GlobalAlloc, Layout, System};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use stock_domain::market::MarketId;
use stock_lake::daily_values::DailyValueBook;

struct Counting;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grew(by: usize) {
    let now = CURRENT.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

// SAFETY: every call is forwarded to the system allocator unchanged; the counters only observe.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's layout contract is the system allocator's.
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grew(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` was allocated by `alloc` above with `layout`.
        unsafe { System.dealloc(ptr, layout) };
        CURRENT.fetch_sub(layout.size(), Ordering::Relaxed);
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let moved = unsafe { System.realloc(ptr, layout, new_size) };
        if !moved.is_null() {
            if new_size >= layout.size() {
                grew(new_size - layout.size());
            } else {
                CURRENT.fetch_sub(layout.size() - new_size, Ordering::Relaxed);
            }
        }
        moved
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

/// Each market's book read whole from `DAILY_VALUES_LAKE`: the heap it holds and the peak while
/// reading, per partition read.
#[test]
#[ignore = "measurement harness: reads the lake named by DAILY_VALUES_LAKE"]
fn the_daily_value_book_heap() {
    let Some(root) = std::env::var_os("DAILY_VALUES_LAKE") else {
        eprintln!("DAILY_VALUES_LAKE is not set: nothing measured");
        return;
    };
    for market in [MarketId::Kr, MarketId::Us] {
        let base = CURRENT.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let mut book = DailyValueBook::from_lake(Some(PathBuf::from(&root)));
        let read = book.refresh(&[market]).expect("the lake reads");
        let held = CURRENT.load(Ordering::Relaxed).saturating_sub(base);
        let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
        eprintln!(
            "{}: partitions {read:?} held {:.1} MiB peak while reading {:.1} MiB",
            market.code(),
            mib(held),
            mib(peak)
        );
        drop(book);
    }
    // The desk's read (SB-70): the floor window's years only — this year's KR partition.
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let mut book = DailyValueBook::from_lake(Some(PathBuf::from(&root)));
    let read = book
        .refresh_years(&[MarketId::Kr], 2026..=2026)
        .expect("the lake reads");
    eprintln!(
        "KR 2026 only: partitions {read:?} held {:.1} MiB peak while reading {:.1} MiB",
        mib(CURRENT.load(Ordering::Relaxed).saturating_sub(base)),
        mib(PEAK.load(Ordering::Relaxed).saturating_sub(base))
    );
    drop(book);
    // The runner's read (lead 46 2026-10-13): the sessions from `since` on — 114 sessions before
    // 2026-10-13 is about 2026-04-17 (`stock-host` `runner_values_since`); a date is enough here.
    let since = chrono::NaiveDate::from_ymd_opt(2026, 4, 17).expect("a date");
    let base = CURRENT.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let mut book = DailyValueBook::from_lake(Some(PathBuf::from(&root)));
    let read = book
        .refresh_since(&[MarketId::Kr, MarketId::Us], |_| Some(since))
        .expect("the lake reads");
    eprintln!(
        "runner window from {since}: partitions {read:?} held {:.1} MiB peak while reading {:.1} MiB",
        mib(CURRENT.load(Ordering::Relaxed).saturating_sub(base)),
        mib(PEAK.load(Ordering::Relaxed).saturating_sub(base))
    );
}
