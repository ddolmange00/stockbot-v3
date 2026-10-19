//! The desk's kept report-data reads (`ui.company_report_data.v1`, desk saturation 2026-10-19).
//!
//! The desk asks for a report's sections a few at a time as they scroll into view
//! (`ui/desk/src/lib/pages/analysis/report/reportData.svelte.ts`), and every ask used to read the
//! instrument's sources again — the five-year D1 panel of the instrument and its indices
//! (≈ 62 month partitions, each sha256-verified and decoded), the listed-shares history, the
//! reference book, the peers. One read here serves the next asks of the same instrument:
//!
//! - **One instant.** A kept read is every source read at one instant `A`; a later ask is built
//!   from it **as of `A`** (`as_of` says so), never as of the ask's own instant. Every source
//!   filters by `A` the way it always did, so the answer is exactly what an ask at `A` gave —
//!   it is older, never mixed.
//! - **Invalidated by a new generation.** A read is kept under [`Print`] — the stage-1 snapshot's
//!   identity (date and committed generations), the generation of the instrument's deep-analysis
//!   bucket, and the committed generations of the D1 month partitions of `A`'s month and the one
//!   before. A new commit of any of them is a miss, and the ask reads afresh.
//! - **Bounded.** A read serves for [`KEPT_FOR`] at most (a source outside the print — a new
//!   statement, a filing — shows within that), and at most [`KEPT_MAX`] instruments are held,
//!   the least recently used dropped first.
//! - **Widened, not stacked.** An ask that needs a source the kept read did not read reads the
//!   union of both afresh and replaces it — one entry per instrument.
//!
//! The report worker ([`super::build`]) keeps nothing; this is the desk's alone.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use chrono::Datelike;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_lake::layout;

use super::sources::{Needs, Sources};

/// How long one read serves later asks at most.
pub const KEPT_FOR: Duration = Duration::from_secs(60);
/// Instruments held at most.
pub const KEPT_MAX: usize = 16;

/// What a kept read was taken under (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Print {
    /// The newest stage-1 snapshot: date, (universe, evaluations, periods) generations.
    pub stage1: Option<stock_analysis::read::Stage1Key>,
    /// The instrument's deep-analysis bucket generation.
    pub deep: Option<u64>,
    /// The D1 month partitions of the read instant's month and the one before, oldest first.
    pub bars: Vec<Option<u64>>,
}

/// The [`Print`] of `market:symbol` below the repository `root` at `as_of_ns` — a few `CURRENT`
/// files, nothing decoded. `None` when one of them cannot be read (the ask is then neither served
/// from nor kept in the cache).
pub fn fingerprint(root: &Path, market: &str, symbol: &str, as_of_ns: i64) -> Option<Print> {
    let market_id = MarketId::from_code(market).ok()?;
    let analysis = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let canonical = root.join("data").join(stock_analysis::CANONICAL_LAKE);
    let stage1 = stock_analysis::read::stage1_key(&analysis, market).ok()?;
    let deep_dir = layout::partition_dir(
        &analysis,
        stock_lake::analysis_schema::ANALYSIS_DEEP_DATASET,
        &stock_analysis::deep::deep_partition(market, stock_analysis::deep::bucket_of(symbol)),
    )
    .ok()?;
    let deep = layout::read_current(&deep_dir).ok()?;
    let day = chrono::DateTime::<chrono::Utc>::from_timestamp_nanos(as_of_ns).date_naive();
    let first = day.with_day(1)?;
    let mut bars = Vec::with_capacity(2);
    for back in [1u32, 0] {
        let month = first.checked_sub_months(chrono::Months::new(back))?;
        let domain =
            stock_domain::lake::bars_partition(market_id, Timeframe::D1, &month.to_string())
                .ok()?;
        let partition = layout::from_domain_partition(BARS, &domain).ok()?;
        let dir = layout::partition_dir(&canonical, BARS, &partition).ok()?;
        bars.push(layout::read_current(&dir).ok()?);
    }
    Some(Print { stage1, deep, bars })
}

/// Dataset of the daily bars (`stock_analysis::daily_view`'s).
const BARS: &str = "bars";

/// One kept read.
struct Kept<T> {
    root: PathBuf,
    market: String,
    symbol: String,
    needs: Needs,
    print: Print,
    read_at: Instant,
    used: Instant,
    value: Arc<T>,
}

/// Kept reads by instrument (module doc); `T` = [`Sources`] on the desk.
pub struct KeptReads<T> {
    held: Mutex<Vec<Kept<T>>>,
    kept_for: Duration,
    max: usize,
}

/// The answer of [`KeptReads::get`].
pub enum Lookup<T> {
    /// A kept read serves the ask.
    Hit(Arc<T>),
    /// Read these sources afresh (the ask's, or the kept read's and the ask's together).
    Read(Needs),
}

impl<T> KeptReads<T> {
    /// A cache serving a read for `kept_for` at most, holding `max` instruments at most.
    pub fn new(kept_for: Duration, max: usize) -> KeptReads<T> {
        KeptReads {
            held: Mutex::new(Vec::new()),
            kept_for,
            max: max.max(1),
        }
    }

    /// The kept read of `market:symbol` that serves `needs` under `print`, or what to read.
    pub fn get(
        &self,
        root: &Path,
        market: &str,
        symbol: &str,
        needs: Needs,
        print: &Print,
    ) -> Lookup<T> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let kept_for = self.kept_for;
        held.retain(|kept| kept.read_at.elapsed() < kept_for);
        let found = held
            .iter_mut()
            .find(|kept| kept.root == root && kept.market == market && kept.symbol == symbol);
        match found {
            Some(kept) if kept.print == *print && kept.needs.covers(needs) => {
                kept.used = Instant::now();
                Lookup::Hit(Arc::clone(&kept.value))
            }
            Some(kept) if kept.print == *print => Lookup::Read(kept.needs.union(needs)),
            _ => Lookup::Read(needs),
        }
    }

    /// Keeps `value`, read at `read_at` with `needs` under `print`, as `market:symbol`'s read —
    /// replacing the one held, dropping the least recently used past the bound.
    #[allow(clippy::too_many_arguments)]
    pub fn put(
        &self,
        root: &Path,
        market: &str,
        symbol: &str,
        needs: Needs,
        print: Print,
        read_at: Instant,
        value: Arc<T>,
    ) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.retain(|kept| !(kept.root == root && kept.market == market && kept.symbol == symbol));
        while held.len() >= self.max {
            let Some(oldest) = held
                .iter()
                .enumerate()
                .min_by_key(|(_, kept)| kept.used)
                .map(|(at, _)| at)
            else {
                break;
            };
            held.swap_remove(oldest);
        }
        held.push(Kept {
            root: root.to_path_buf(),
            market: market.to_owned(),
            symbol: symbol.to_owned(),
            needs,
            print,
            read_at,
            used: Instant::now(),
            value,
        });
    }

    /// Instruments held now.
    pub fn len(&self) -> usize {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// Whether nothing is held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// The desk's process-wide kept reads.
pub fn global() -> &'static KeptReads<Sources> {
    static KEPT: OnceLock<KeptReads<Sources>> = OnceLock::new();
    KEPT.get_or_init(|| KeptReads::new(KEPT_FOR, KEPT_MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn print(deep: u64) -> Print {
        Print {
            stage1: Some(("2026-10-19".into(), (3, 3, Some(21)))),
            deep: Some(deep),
            bars: vec![Some(10), Some(11)],
        }
    }

    fn needs(sections: &[&str]) -> Needs {
        Needs::of(sections)
    }

    /// A kept read serves an ask its sources cover under the same print; a new generation, a
    /// wider ask or another instrument reads afresh (the wider one the union).
    #[test]
    fn a_kept_read_serves_until_a_new_generation_or_a_wider_ask() {
        let cache: KeptReads<u32> = KeptReads::new(Duration::from_secs(60), 4);
        let root = Path::new("repo");
        let valuation = needs(&["valuation"]);
        assert!(matches!(
            cache.get(root, "KR", "005930", valuation, &print(1)),
            Lookup::Read(n) if n == valuation
        ));
        cache.put(
            root,
            "KR",
            "005930",
            valuation,
            print(1),
            Instant::now(),
            Arc::new(7),
        );
        assert!(matches!(
            cache.get(root, "KR", "005930", needs(&["statements"]), &print(1)),
            Lookup::Hit(v) if *v == 7
        ));
        // A new deep-analysis generation: not served from the old read.
        assert!(matches!(
            cache.get(root, "KR", "005930", valuation, &print(2)),
            Lookup::Read(n) if n == valuation
        ));
        // A section the kept read did not read: the union, afresh.
        let wider = needs(&["valuation", "risks"]);
        assert!(matches!(
            cache.get(root, "KR", "005930", needs(&["risks"]), &print(1)),
            Lookup::Read(n) if n == wider
        ));
        assert!(matches!(
            cache.get(root, "KR", "000660", valuation, &print(1)),
            Lookup::Read(_)
        ));
        // A put of the same instrument replaces, never stacks.
        cache.put(
            root,
            "KR",
            "005930",
            wider,
            print(1),
            Instant::now(),
            Arc::new(8),
        );
        assert_eq!(cache.len(), 1);
        assert!(matches!(
            cache.get(root, "KR", "005930", needs(&["risks"]), &print(1)),
            Lookup::Hit(v) if *v == 8
        ));
    }

    /// A read older than the bound is dropped; past the instrument bound the least recently used
    /// goes first.
    #[test]
    fn kept_reads_are_bounded_in_age_and_count() {
        let cache: KeptReads<u32> = KeptReads::new(Duration::from_millis(0), 4);
        let root = Path::new("repo");
        let n = needs(&["cover"]);
        cache.put(root, "KR", "A", n, print(1), Instant::now(), Arc::new(1));
        assert!(matches!(
            cache.get(root, "KR", "A", n, &print(1)),
            Lookup::Read(_)
        ));
        assert!(cache.is_empty());

        let cache: KeptReads<u32> = KeptReads::new(Duration::from_secs(60), 2);
        cache.put(root, "KR", "A", n, print(1), Instant::now(), Arc::new(1));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(root, "KR", "B", n, print(1), Instant::now(), Arc::new(2));
        std::thread::sleep(Duration::from_millis(2));
        // A is used again, so B is the least recently used when C arrives.
        assert!(matches!(
            cache.get(root, "KR", "A", n, &print(1)),
            Lookup::Hit(_)
        ));
        std::thread::sleep(Duration::from_millis(2));
        cache.put(root, "KR", "C", n, print(1), Instant::now(), Arc::new(3));
        assert_eq!(cache.len(), 2);
        assert!(matches!(
            cache.get(root, "KR", "B", n, &print(1)),
            Lookup::Read(_)
        ));
        assert!(matches!(
            cache.get(root, "KR", "A", n, &print(1)),
            Lookup::Hit(_)
        ));
        assert!(matches!(
            cache.get(root, "KR", "C", n, &print(1)),
            Lookup::Hit(_)
        ));
    }

    /// The print moves when a committed generation it names moves: the deep bucket's and the
    /// read month's D1 partition's `CURRENT`.
    #[test]
    fn the_print_moves_with_a_new_generation() {
        let root = std::env::temp_dir().join(format!("report-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // 2026-10-19T12:00:00Z.
        let as_of_ns = 1_792_411_200_000_000_000_i64;
        let analysis = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
        let canonical = root.join("data").join(stock_analysis::CANONICAL_LAKE);
        let deep_dir = layout::partition_dir(
            &analysis,
            stock_lake::analysis_schema::ANALYSIS_DEEP_DATASET,
            &stock_analysis::deep::deep_partition("KR", stock_analysis::deep::bucket_of("005930")),
        )
        .unwrap();
        let domain =
            stock_domain::lake::bars_partition(MarketId::Kr, Timeframe::D1, "2026-10-01").unwrap();
        let bars_dir = layout::partition_dir(
            &canonical,
            BARS,
            &layout::from_domain_partition(BARS, &domain).unwrap(),
        )
        .unwrap();
        let commit = |dir: &Path, generation: u64| {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join(layout::CURRENT_FILE), generation.to_string()).unwrap();
        };
        // Nothing committed yet is a print too (stage 1 never ran: `None`s).
        let empty = fingerprint(&root, "KR", "005930", as_of_ns).unwrap();
        assert_eq!(empty.deep, None);
        commit(&deep_dir, 1);
        commit(&bars_dir, 4);
        let first = fingerprint(&root, "KR", "005930", as_of_ns).unwrap();
        assert_eq!(first.deep, Some(1));
        assert_eq!(first.bars, vec![None, Some(4)]);
        assert_eq!(
            fingerprint(&root, "KR", "005930", as_of_ns),
            Some(first.clone())
        );
        commit(&deep_dir, 2);
        let deep_moved = fingerprint(&root, "KR", "005930", as_of_ns).unwrap();
        assert_ne!(deep_moved, first);
        commit(&bars_dir, 5);
        let bars_moved = fingerprint(&root, "KR", "005930", as_of_ns).unwrap();
        assert_ne!(bars_moved, deep_moved);
        assert_eq!(bars_moved.bars, vec![None, Some(5)]);
        let _ = std::fs::remove_dir_all(&root);
    }
}
