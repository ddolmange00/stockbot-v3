//! The request path's kept peers (`score_formulas::peers`) against the full read it replaces: the
//! same instrument scored both ways — from the peers the batch kept, refreshed by the buckets that
//! moved, and from a full read of the market in a lake that has none — gives the same stored
//! document (every block, the verdict digest included) and the same peers; a key that moved, an
//! unreadable file, a stage 1 that moved during the refresh and `force` each read the market whole
//! and say why; a dry run keeps nothing.
//!
//! The analyses are `rust/stock-host/tests/fixtures/analysis/sources/company_analysis/KR_005930.json`
//! under other symbols and market caps (nine in one sector, so the market-cap verdicts are READY
//! and move with a peer's value). No stage 1 is committed in these lakes (every document is laid
//! alone); `tests/pipeline.rs` checks the scoped stage-1 read and the refresh over a committed one.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;
use stock_analysis::deep;
use stock_analysis::error::Result;
use stock_analysis::read;
use stock_analysis::score_formulas::batch::{self, Layer, Options, Outcome, Report};
use stock_analysis::score_formulas::{document, metric_evaluations, peers};
use stock_analysis::scores;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../stock-host/tests/fixtures/analysis/sources/company_analysis/KR_005930.json"
);

/// 2026-10-14T00:00:00Z and later run clocks.
const T0: i64 = 1_760_400_000_000_000_000;
const MINUTE: i64 = 60_000_000_000;

/// Nine instruments of one sector (the fixture's, `전기·전자`).
const SYMBOLS: [&str; 9] = [
    "000660", "005380", "005930", "035420", "051910", "068270", "105560", "207940", "373220",
];

struct Temp(PathBuf);
static SEQUENCE: AtomicU64 = AtomicU64::new(0);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "stock-analysis-scores-peers-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn lake(&self) -> PathBuf {
        self.0.join("lake").join("analysis")
    }

    fn peers_path(&self) -> PathBuf {
        peers::path(&self.0, "KR")
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The fixture analysis as `symbol`'s, with its own `analysis_id` and market cap.
fn analysis(symbol: &str, analysis_id: &str, market_cap: f64) -> Value {
    let text = std::fs::read_to_string(FIXTURE).unwrap_or_else(|e| panic!("{FIXTURE}: {e}"));
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    doc["identity"]["symbol"] = Value::from(symbol);
    doc["evidence"]["symbol"] = Value::from(symbol); // the contract ties them
    doc["identity"]["market_cap_krw"] = Value::from(market_cap);
    doc["analysis_id"] = Value::from(analysis_id);
    doc
}

/// Stores `doc` as the producer does (`deep::put`).
fn store(lake: &Path, doc: &Value, now_ns: i64) {
    let text = serde_json::to_string(doc).unwrap();
    let report = deep::put(lake, "KR", vec![text], "test", now_ns).unwrap();
    assert!(report.refused.is_empty(), "{:?}", report.refused);
}

/// The nine analyses, each its own market cap.
fn store_market(lake: &Path) {
    for (i, symbol) in SYMBOLS.iter().enumerate() {
        let cap = 1.0e15 + 1.0e14 * i as f64;
        store(
            lake,
            &analysis(symbol, &format!("{symbol}-a1"), cap),
            T0 + i as i64,
        );
    }
}

/// New analyses of the requested instrument and of a peer whose market cap now ranks above it.
fn store_changes(lake: &Path) {
    store(
        lake,
        &analysis("005930", "005930-a2", 1.25e15),
        T0 + 2 * MINUTE,
    );
    store(
        lake,
        &analysis("000660", "000660-a2", 3.0e15),
        T0 + 2 * MINUTE + 1,
    );
}

fn options(temp: &Temp, now_ns: i64, symbols: Option<&[&str]>) -> Options {
    Options {
        data_root: temp.0.clone(),
        lake: temp.lake(),
        markets: vec!["KR".to_string()],
        symbols: symbols.map(|asked| asked.iter().map(|s| (*s).to_string()).collect()),
        commit: true,
        force: false,
        now_ns,
    }
}

/// One run with the real stage-1 reader; its report and log lines.
fn run(options: &Options) -> (Report, Vec<String>) {
    let mut lines: Vec<String> = Vec::new();
    let report = batch::run(options, &Layer::load, &mut |line: &str| {
        lines.push(line.to_string())
    });
    (report, lines)
}

fn stored_score(temp: &Temp, symbol: &str) -> Value {
    let row = scores::get(&temp.lake(), "KR", symbol)
        .unwrap()
        .unwrap_or_else(|| panic!("no stored score of {symbol}"));
    serde_json::from_str(&row.document).unwrap()
}

fn kept(temp: &Temp) -> peers::Artifact {
    peers::read(&temp.peers_path())
        .unwrap()
        .expect("kept peers")
}

/// The peers of a full read of the market as of now (every analysis laid alone, summarised).
fn full_read(temp: &Temp) -> peers::Artifact {
    let layer = Layer::load(&temp.lake(), "KR", None).unwrap();
    peers::build(&temp.lake(), "KR", &layer, &[]).unwrap().0
}

fn logged(lines: &[String], text: &str) -> bool {
    lines.iter().any(|line| line.contains(text))
}

#[test]
fn a_request_scores_from_the_kept_peers_as_from_a_full_read() {
    let (kept_lake, bare_lake) = (Temp::new(), Temp::new());
    for temp in [&kept_lake, &bare_lake] {
        store_market(&temp.lake());
    }
    // The batch keeps the peers of the lake it scored.
    let (report, lines) = run(&options(&kept_lake, T0 + MINUTE, None));
    assert_eq!(
        (report.written, report.failed),
        (SYMBOLS.len(), 0),
        "{lines:?}"
    );
    let before = kept(&kept_lake);
    assert_eq!(before, full_read(&kept_lake));
    assert_eq!(before.stage1, None, "no stage 1 in this lake");
    assert_eq!(before.generations.len(), deep::DEEP_BUCKETS as usize);
    assert_eq!(before.summaries().len(), SYMBOLS.len());
    assert!(!bare_lake.peers_path().exists());

    // The same new analyses in both lakes; the instrument asked again in both, at the same clock.
    for temp in [&kept_lake, &bare_lake] {
        store_changes(&temp.lake());
    }
    let asked = options(&kept_lake, T0 + 3 * MINUTE, Some(&["005930"]));
    let (from_kept, kept_lines) = run(&asked);
    let asked = options(&bare_lake, T0 + 3 * MINUTE, Some(&["005930"]));
    let (from_full, full_lines) = run(&asked);
    for (report, lines) in [(&from_kept, &kept_lines), (&from_full, &full_lines)] {
        assert_eq!(
            report.outcomes,
            vec![("KR".to_string(), "005930".to_string(), Outcome::Written)],
            "{lines:?}"
        );
    }
    assert!(
        logged(&kept_lines, "KR 비교 동료 — 보관본 + 버킷"),
        "{kept_lines:?}"
    );
    assert!(
        logged(&full_lines, "KR 비교 동료 — 전체 다시 읽음 — 보관본 없음"),
        "{full_lines:?}"
    );

    // The same document, byte for byte, the verdict digest included.
    let (a, b) = (
        stored_score(&kept_lake, "005930"),
        stored_score(&bare_lake, "005930"),
    );
    assert_eq!(a, b);
    assert_eq!(document::document_text(&a), document::document_text(&b));
    assert_eq!(
        a["metric_evaluations"]["digest"],
        b["metric_evaluations"]["digest"]
    );
    assert_eq!(a["analysis"]["analysis_id"], "005930-a2");

    // Its verdicts are the whole market's now — the peer's new market cap among them.
    let mut docs = Vec::new();
    for symbol in SYMBOLS {
        let row = deep::get(&kept_lake.lake(), "KR", symbol, None)
            .unwrap()
            .expect("stored");
        let laid = read::lay_over(None, symbol, row.document).unwrap();
        docs.push(serde_json::from_str::<Value>(&laid).unwrap());
    }
    let summaries: Vec<_> = docs.iter().map(metric_evaluations::summarize).collect();
    let me = &docs[SYMBOLS.iter().position(|s| *s == "005930").unwrap()];
    assert_eq!(
        a["metric_evaluations"],
        metric_evaluations::evaluate(me, &summaries)
    );
    let cap = a["metric_evaluations"]["metrics"]
        .as_array()
        .unwrap()
        .iter()
        .find(|metric| metric["metric"] == "market_cap")
        .cloned()
        .expect("market_cap verdict");
    assert_eq!(cap["sector"]["status"], "READY", "{cap}");

    // Both lakes now keep the same peers: the refreshed ones are a full read's.
    let refreshed = kept(&kept_lake);
    assert_eq!(refreshed, kept(&bare_lake));
    assert_eq!(refreshed, full_read(&kept_lake));
    assert_ne!(refreshed.generations, before.generations);
    assert_ne!(refreshed.summaries(), before.summaries());

    // Asked again with nothing new: the kept peers as they are, the document unchanged.
    let asked = options(&kept_lake, T0 + 4 * MINUTE, Some(&["005930"]));
    let (again, lines) = run(&asked);
    assert_eq!(
        again.outcomes,
        vec![("KR".to_string(), "005930".to_string(), Outcome::Skipped)],
        "{lines:?}"
    );
    assert!(logged(&lines, "KR 비교 동료 — 보관본 그대로"), "{lines:?}");
}

#[test]
fn kept_peers_on_another_key_or_unreadable_are_read_again_and_kept_anew() {
    let temp = Temp::new();
    store_market(&temp.lake());
    let (_, lines) = run(&options(&temp, T0 + MINUTE, None));
    let good = kept(&temp);

    // Another stage-1 key.
    let mut moved = good.clone();
    moved.stage1 = Some("2026-10-13:1:1:-".to_string());
    peers::write(&temp.peers_path(), &moved).unwrap();
    let (_, lines_moved) = run(&options(&temp, T0 + 2 * MINUTE, Some(&["005930"])));
    assert!(
        logged(
            &lines_moved,
            "KR 비교 동료 — 전체 다시 읽음 — 1단 열쇠 다름(2026-10-13:1:1:- → None)"
        ),
        "{lines:?} {lines_moved:?}"
    );
    assert_eq!(kept(&temp), good, "kept anew on the current key");

    // Another formula revision.
    let mut old = good.clone();
    old.formula_revision = "0000000000000000".to_string();
    peers::write(&temp.peers_path(), &old).unwrap();
    let (_, lines_old) = run(&options(&temp, T0 + 3 * MINUTE, Some(&["005930"])));
    assert!(
        logged(&lines_old, "KR 비교 동료 — 전체 다시 읽음 — 공식 판본 다름"),
        "{lines_old:?}"
    );
    assert_eq!(kept(&temp), good);

    // An unreadable file.
    std::fs::write(temp.peers_path(), b"torn").unwrap();
    let (report, lines_torn) = run(&options(&temp, T0 + 4 * MINUTE, Some(&["005930"])));
    assert_eq!(report.exit_code(), 0, "{lines_torn:?}");
    assert!(
        logged(
            &lines_torn,
            "KR 비교 동료 — 전체 다시 읽음 — 보관본을 읽지 못함"
        ),
        "{lines_torn:?}"
    );
    assert_eq!(kept(&temp), good);

    // `force` never trusts the kept peers.
    let mut forced = options(&temp, T0 + 5 * MINUTE, Some(&["005930"]));
    forced.force = true;
    let (_, lines_forced) = run(&forced);
    assert!(
        logged(&lines_forced, "KR 비교 동료 — 전체 다시 읽음 — force"),
        "{lines_forced:?}"
    );
}

#[test]
fn a_stage1_that_moved_during_the_refresh_reads_the_market_whole() {
    let temp = Temp::new();
    store_market(&temp.lake());
    run(&options(&temp, T0 + MINUTE, None));
    store_changes(&temp.lake());
    // The scoped read (the refresh's) finds another snapshot than the kept peers rest on.
    let moved = |lake: &Path, market: &str, scope: Option<&[String]>| -> Result<Layer> {
        match scope {
            Some(_) => Ok(Layer::without_rows(Some("2026-10-14:2:2:2".to_string()))),
            None => Layer::load(lake, market, None),
        }
    };
    let mut lines: Vec<String> = Vec::new();
    let report = batch::run(
        &options(&temp, T0 + 3 * MINUTE, Some(&["005930"])),
        &moved,
        &mut |line: &str| lines.push(line.to_string()),
    );
    assert_eq!(
        report.outcomes,
        vec![("KR".to_string(), "005930".to_string(), Outcome::Written)],
        "{lines:?}"
    );
    assert!(
        logged(
            &lines,
            "KR 비교 동료 — 전체 다시 읽음 — 1단 스냅숏이 읽는 동안 바뀜"
        ),
        "{lines:?}"
    );
    assert_eq!(kept(&temp), full_read(&temp));
}

#[test]
fn a_dry_run_keeps_no_peers() {
    let temp = Temp::new();
    store_market(&temp.lake());
    let mut dry = options(&temp, T0 + MINUTE, None);
    dry.commit = false;
    run(&dry);
    let mut dry = options(&temp, T0 + 2 * MINUTE, Some(&["005930"]));
    dry.commit = false;
    let (report, lines) = run(&dry);
    assert_eq!(
        report.outcomes,
        vec![("KR".to_string(), "005930".to_string(), Outcome::Written)],
        "{lines:?}"
    );
    assert!(!temp.peers_path().exists());
}
