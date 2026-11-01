//! `plan/UI.md` §21 — the 지도·자료실 read models over a repository laid out
//! the way the legacy producers write it, a lake with committed `D1` bars and
//! a deployment configuration naming two instruments.
//!
//! The synthetic sources (`tests/fixtures/atlas/sources/`) carry the hostile
//! rows the producers' own readers refuse: a master row that is not a 5-list,
//! a code listed on two boards, a sector code without a published name, an
//! instrument KIS did not classify, a cap that is not an integer, a ticker
//! repeated in the universe, a blank screener sector, a ticker held by two
//! SPDR funds, a link whose other end is on no roster and whose evidence is
//! not https, an inactive link, a knowledge item that breaks its contract and
//! a report record of another schema.
//!
//! Goldens live in `tests/fixtures/atlas/golden/` (the desk's vitest and its
//! FIXTURE mode read them — nothing on the UI side is hand-written); set
//! `STOCK_HOST_UPDATE_GOLDEN=1` to rewrite them, then review the diff by eye.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use chrono::NaiveDate;
use serde_json::{Value, json};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::{LAKE_CANONICAL, bars_partition};
use stock_domain::market::MarketId;
use stock_host::legacy_import::Importer;
use stock_host::surface_http::analysis::{self, quick};
use stock_host::surface_http::atlas::{self, Atlas, AtlasTick, Refused};
use stock_host::surface_http::briefing::NameIndex;
use stock_host::surface_http::models::ModelOutput;
use stock_host::surface_http::runtime::{RuntimeConfig, RuntimeRead};
use stock_host::surface_http::{ServeConfig, parse_bind, start};
use stock_stream::pipeline::{BarRow, CommitUnit, LakeWriter, SOURCE_ID};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// 2026-09-26T00:00:00Z.
const NOW_US: i64 = 1_790_380_800_000_000;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/atlas")
}

/// Where each fixture goes under the repository root (the repository
/// `.gitignore` ignores `data/`, so the fixtures are stored flat).
const LAYOUT: [(&str, &str); 15] = [
    ("atlas_taxonomy.v1.json", "config/atlas_taxonomy.v1.json"),
    // The repository's declared theme table, copied verbatim (tri2 2026-10-18): the theme
    // baskets are read here — without the ETP master, the KR holdings or N-PORT, every declared
    // fund is a receipt with its cause.
    ("theme_etfs.v1.json", "config/theme_etfs.v1.json"),
    (
        "benchmarks.v1.json",
        "python/stockbot_io/universe/benchmarks.v1.json",
    ),
    (
        "kr_sector_etf_holdings.json",
        "data/state/kr_sector_etf_holdings.json",
    ),
    (
        "kis_sector_master.json",
        "data/state/kis_sector_master.json",
    ),
    ("kis_sector_names.json", "data/state/kis_sector_names.json"),
    ("kis_value_master.json", "data/state/kis_value_master.json"),
    (
        "us_universe_master.json",
        "data/state/us_universe_master.json",
    ),
    (
        "nasdaq_screener.json",
        "data/us/observe/universe/nasdaq_screener.json",
    ),
    (
        "us_sector_etf_holdings.json",
        "data/us/state/us_sector_etf_holdings.json",
    ),
    ("linked_ideas.json", "data/state/linked_ideas.json"),
    ("knowledge", "data/knowledge"),
    ("broker_reports", "data/observe/broker_reports"),
    ("shadow_config.json", "deploy/shadow_config.json"),
    ("inbox", "data/inbox/reports"),
];

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A temporary repository root, removed on drop.
struct Repo(PathBuf);

impl Repo {
    fn new(tag: &str) -> Repo {
        Repo::with_bars(tag, commit_bars)
    }

    /// A repository whose lake holds what `bars` commits.
    fn with_bars(tag: &str, bars: impl Fn(&Path)) -> Repo {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "atlas-{tag}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let sources = fixtures().join("sources");
        for (name, rel) in LAYOUT {
            let target = root.join(rel);
            if name == "inbox" {
                // One PDF waiting, one already processed (a directory: not counted).
                std::fs::create_dir_all(target.join("processed")).unwrap();
                std::fs::write(target.join("waiting.pdf"), b"%PDF-1.4").unwrap();
                std::fs::write(target.join(".hidden"), b"").unwrap();
                continue;
            }
            let source = sources.join(name);
            if source.is_dir() {
                copy_tree(&source, &target);
            } else {
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::copy(&source, &target).unwrap();
            }
        }
        bars(&root);
        Repo(root)
    }

    fn root(&self) -> &Path {
        &self.0
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn daily(
    market: &str,
    instrument: &str,
    date: NaiveDate,
    open_hour_utc: u32,
    close: i64,
) -> BarRow {
    let label = date
        .and_hms_opt(open_hour_utc, 30, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap();
    BarRow {
        instrument_id: instrument.to_string(),
        market: market.to_string(),
        ts_ns: label,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: 0,
        volume: 1_000,
        turnover: None,
        pit_available_at_ns: label + 8 * 3_600_000_000_000,
        quality: "HEALTHY".to_string(),
        source_id: SOURCE_ID.to_string(),
        revision: 0,
        ingested_at_ns: Some(label + 8 * 3_600_000_000_000),
    }
}

/// Sessions of the synthetic lake: the 65 weekdays ending 2026-09-24.
const SESSIONS: usize = 65;

fn sessions() -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2026, 9, 24).unwrap();
    while out.len() < SESSIONS {
        if !matches!(day.format("%a").to_string().as_str(), "Sat" | "Sun") {
            out.push(day);
        }
        day = day.pred_opt().unwrap();
    }
    out.reverse();
    out
}

/// Closes `base + step·i` on session `i` (hand-checkable window returns);
/// `skip` drops sessions.
const KR_SERIES: [(&str, i64, i64, &[usize]); 7] = [
    ("KOSPI", 2_500, 5, &[]),
    ("005930", 60_000, 300, &[]),
    ("000660", 150_000, -500, &[]),
    ("042700", 80_000, 500, &[]),
    ("247540", 100_000, 1_000, &[]),
    ("005380", 200_000, 0, &[]),
    // No close on the 60-session window's first session (index 64 − 60).
    ("000270", 90_000, 100, &[4]),
];
const US_SERIES: [(&str, i64, i64, &[usize]); 5] = [
    ("SPY", 400, 1, &[]),
    ("AAPL", 200, 1, &[]),
    ("MSFT", 400, -1, &[]),
    ("NVDA", 100, 2, &[]),
    ("XOM", 110, 0, &[]),
];

/// 2026-09-26T06:00:00Z — after [`NOW_US`]: rows available then are not
/// knowable at `NOW_US`.
const LATER_NS: i64 = (NOW_US + 6 * 3_600_000_000) * 1_000;

/// The lake: every instrument of [`KR_SERIES`]/[`US_SERIES`] on its
/// sessions, plus rows knowable only at [`LATER_NS`] — a 2026-09-25 session
/// for KOSPI and 005930 and a correction of 000660's last close.
fn commit_bars(root: &Path) {
    let lake = root.join("data").join(LAKE_CANONICAL);
    let days = sessions();
    let mut units: BTreeMap<(&str, String), Vec<BarRow>> = BTreeMap::new();
    let mut add = |market: &'static str, row: BarRow, date: NaiveDate| {
        units
            .entry((market, date.format("%Y-%m").to_string()))
            .or_default()
            .push(row);
    };
    for (code, hour, series) in KR_SERIES
        .iter()
        .map(|s| ("KR", 0, *s))
        .chain(US_SERIES.iter().map(|s| ("US", 13, *s)))
    {
        let (instrument, base, step, skip) = series;
        for (i, day) in days.iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            let close = base + step * i64::try_from(i).unwrap();
            add(code, daily(code, instrument, *day, hour, close), *day);
        }
    }
    let late_day = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
    for (instrument, close) in [("KOSPI", 9_999), ("005930", 99_999)] {
        let mut row = daily("KR", instrument, late_day, 0, close);
        row.pit_available_at_ns = LATER_NS;
        add("KR", row, late_day);
    }
    let last = *days.last().unwrap();
    let mut correction = daily("KR", "000660", last, 0, 1);
    correction.revision = 1;
    correction.pit_available_at_ns = LATER_NS;
    add("KR", correction, last);
    for ((code, month), rows) in units {
        let market = if code == "KR" {
            MarketId::Kr
        } else {
            MarketId::Us
        };
        let domain = bars_partition(market, Timeframe::D1, &format!("{month}-01")).unwrap();
        let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
        LakeWriter::new(&lake, "atlas-golden")
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    }
}

fn runtime_config(root: &Path) -> RuntimeConfig {
    RuntimeConfig {
        // A deployment directory with nothing in it: the runner reads NOT_READY.
        state_dirs: vec![root.join("deploy").join("state")],
        shadow_configs: vec![root.join("deploy").join("shadow_config.json")],
    }
}

fn names(root: &Path) -> Arc<NameIndex> {
    let mut importer = Importer::new(root);
    importer.poll_at(NOW_US);
    Arc::new(NameIndex::build(
        &importer.sources.kr_master.outcome,
        &importer.sources.us_master.outcome,
    ))
}

fn tick(atlas: &mut Atlas, root: &Path, names: &Arc<NameIndex>, now: i64) -> AtlasTick {
    let read = RuntimeRead::poll(&runtime_config(root), now);
    atlas.tick(now, &read, names)
}

/// Temp paths out of a golden: `<repo>` for the repository root.
fn portable(value: &Value, root: &Path) -> Value {
    let mut text = serde_json::to_string(value).unwrap();
    for form in [
        root.display().to_string(),
        root.display().to_string().replace('\\', "/"),
    ] {
        let escaped = serde_json::to_string(&form).unwrap();
        text = text.replace(&escaped[1..escaped.len() - 1], "<repo>");
    }
    // Windows separators in the runner's own paths read the same as elsewhere.
    serde_json::from_str(&text.replace("\\\\", "/")).unwrap()
}

fn golden(name: &str, actual: &Value) {
    let path = fixtures().join("golden").join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(actual).unwrap() + "\n").unwrap();
        return;
    }
    let text = std::fs::read_to_string(&path).unwrap_or_else(|_| {
        panic!(
            "missing golden {} — run with STOCK_HOST_UPDATE_GOLDEN=1 and review it",
            path.display()
        )
    });
    let expected: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual, &expected, "golden {name} differs");
}

fn files_json(files: &[stock_host::surface_http::envelope::SourceFile]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|f| {
                json!({"name": f.name, "path": f.path, "status": f.status.code(), "blank_reason": f.blank_reason})
            })
            .collect(),
    )
}

/// SB-52: every blank of an atlas model carries its reason (`blank::reasonless_nulls`).
fn assert_reasoned(name: &str, data: &Value) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
}

fn output_golden(name: &str, output: &ModelOutput, root: &Path) {
    assert_reasoned(name, &output.data);
    golden(
        name,
        &portable(
            &json!({"data": output.data, "files": files_json(&output.files)}),
            root,
        ),
    );
}

fn row<'a>(map: &'a Value, code: &str) -> &'a Vec<Value> {
    map["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap())
        .find(|r| r[0] == code)
        .unwrap_or_else(|| panic!("no row {code}"))
}

#[test]
fn golden_atlas_models_for_both_markets() {
    let repo = Repo::new("golden");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let map_kr = first
        .map_kr
        .as_ref()
        .expect("first tick publishes the KR map");
    let map_us = first
        .map_us
        .as_ref()
        .expect("first tick publishes the US map");
    output_golden("market_map_kr", map_kr, repo.root());
    output_golden("market_map_us", map_us, repo.root());
    output_golden("knowledge", first.knowledge.as_ref().unwrap(), repo.root());
    output_golden(
        "report_library",
        first.library.as_ref().unwrap(),
        repo.root(),
    );
    output_golden(
        "sector_tree",
        first
            .sectors
            .as_ref()
            .expect("first tick publishes the tree"),
        repo.root(),
    );
    output_golden(
        "sector_graph_kr",
        first
            .graph_kr
            .as_ref()
            .expect("first tick publishes the graph"),
        repo.root(),
    );
    output_golden(
        "sector_graph_us",
        first
            .graph_us
            .as_ref()
            .expect("first tick publishes the graph"),
        repo.root(),
    );
    let index = atlas.index();
    for (name, market, code, depth) in [
        ("relations_kr_005930", "KR", "005930", "2"),
        ("relations_us_nvda", "US", "nvda", "2"),
        ("relations_kr_088980", "KR", "088980", "1"),
        ("relations_kr_005380", "KR", "005380", "1"),
        ("relations_kr_005930_d1", "KR", "005930", "1"),
        ("relations_us_nvda_d1", "US", "NVDA", "1"),
        ("relations_kr_105560", "KR", "105560", "1"),
    ] {
        let (data, files) =
            atlas::relations(&index, Some(market), Some(code), Some(depth)).unwrap();
        assert_reasoned(name, &data);
        golden(
            name,
            &portable(
                &json!({"data": data, "files": files_json(&files)}),
                repo.root(),
            ),
        );
    }
    for (name, market, id) in [
        ("field_kr_elec", "KR", "KR:ELEC"),
        ("field_us_semis", "US", "US:Technology|Semiconductors"),
    ] {
        let (data, files) =
            atlas::field_members(&index, Some(market), Some(id), None, None).unwrap();
        assert_reasoned(name, &data);
        golden(
            name,
            &portable(
                &json!({"data": data, "files": files_json(&files)}),
                repo.root(),
            ),
        );
    }
}

fn close_at(base: i64, step: i64, index: usize) -> f64 {
    (base + step * i64::try_from(index).unwrap()) as f64
}

fn window_pct(base: i64, step: i64, window: usize) -> f64 {
    let last = SESSIONS - 1;
    (close_at(base, step, last) / close_at(base, step, last - window) - 1.0) * 100.0
}

fn near(value: &Value, expected: f64) {
    let got = value
        .as_f64()
        .unwrap_or_else(|| panic!("not a number: {value}"));
    assert!((got - expected).abs() < 0.0006, "{got} vs {expected}");
}

fn rs_at(rs: &Value, window: u64) -> &Value {
    rs.as_array()
        .unwrap()
        .iter()
        .find(|r| r["window"] == window)
        .unwrap()
}

/// §21.1: sector → field → instrument from the producers' classes and the
/// declared taxonomy; leaders by cap; an undeclared KIS code is its own field
/// without a sector; the declared KR ↔ US pairs become edges only where both
/// ends have members; the relation kinds with nothing to draw say why.
#[test]
fn the_tree_is_sector_field_instrument_from_declared_and_produced_classes() {
    let repo = Repo::new("tree");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let tree = &first.sectors.as_ref().unwrap().data;
    assert_eq!(tree["status"], "READY");
    assert_eq!(tree["taxonomy"]["review"]["state"], "PROPOSED");
    let field = |id: &str| -> &Value {
        tree["fields"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["id"] == id)
            .unwrap_or_else(|| panic!("no field {id}"))
    };
    // KOSPI 0013 and KOSDAQ 1028 are one field; the cap-less member is no leader.
    let elec = field("KR:ELEC");
    assert_eq!(elec["sector"], "TECH");
    assert_eq!(elec["count"], 4);
    let leaders: Vec<&str> = elec["leaders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["code"].as_str().unwrap())
        .collect();
    assert_eq!(leaders, ["005930", "000660", "247540"]);
    // An undeclared KIS code: its own field, no sector, the reason.
    let service = field("KR:KIS:0026");
    assert_eq!(service["sector"], Value::Null);
    assert!(
        service["sector_blank_reason"]
            .as_str()
            .unwrap()
            .contains("선언 매핑")
    );
    // US fields are (screener sector, industry).
    assert_eq!(field("US:Technology|Semiconductors")["sector"], "TECH");
    assert_eq!(
        field("US:Energy|Integrated oil Companies")["sector"],
        Value::Null
    );
    let counts = |m: usize| &tree["markets"][m]["counts"];
    assert_eq!(counts(0)["unassigned"], 1, "088980");
    assert_eq!(counts(1)["unassigned"], 2, "TINY, SPCX");
    // Pairs become edges only where both ends exist.
    let edges: Vec<(&str, &str)> = tree["field_edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["a"].as_str().unwrap(), e["b"].as_str().unwrap()))
        .collect();
    assert_eq!(
        edges,
        [
            ("KR:ELEC", "US:Technology|Semiconductors"),
            ("KR:ELEC", "US:Technology|Computer Manufacturing"),
        ]
    );
    assert!(
        tree["defects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["key"] == "US:Technology|Electronic Components")
    );
    // Relation kinds with nothing to draw are stated, never filled. Supply and customer have a
    // producer in both markets (supply::SOURCES), but this lake holds no relations rows: NOT_READY,
    // naming the market's sources — never NO_PRODUCER (tri2 2026-10-18). The theme table is the
    // repository's, but no declared fund's holdings can be read here (no ETP master, no KR
    // holdings, no N-PORT): NOT_READY with the receipts' pointer.
    let kinds = tree["edge_kinds"].as_array().unwrap();
    for kind in ["SUPPLY_CHAIN", "CUSTOMER", "THEME"] {
        let row = kinds.iter().find(|k| k["kind"] == kind).unwrap();
        for market in row["markets"].as_array().unwrap() {
            assert_eq!(market["status"], "NOT_READY", "{kind}: {market}");
            let why = market["blank_reason"].as_str().unwrap();
            let want = match (kind, market["market"].as_str().unwrap()) {
                ("THEME", _) => {
                    "선언된 테마 ETF 의 보유를 아직 하나도 읽지 못함 — theme_receipts 참고"
                }
                (_, "KR") => "원천은 있음 — 레이크에 relations source=dart_business_table 행 없음",
                _ => {
                    "원천은 있음 — 레이크에 relations source=sampoq_sc · source=sec_xbrl_concentration 행 없음"
                }
            };
            assert_eq!(why, want, "{kind}");
            assert!(!why.contains("os error"), "{why}");
        }
    }
    let etf = kinds.iter().find(|k| k["kind"] == "SECTOR_ETF").unwrap();
    assert_eq!(etf["markets"][0]["status"], "OK", "KR from the P5 file");
    // The declared file of the repository parses whole.
    let real = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../config/atlas_taxonomy.v1.json"),
    )
    .unwrap();
    let parsed = atlas::taxonomy::parse_taxonomy(&real).unwrap();
    assert_eq!(parsed.sectors.len(), 12);
    assert!(parsed.kr_field("0013").is_some() && parsed.kr_field("1028").is_some());
}

/// §21.1 relative strength: two fixed sessions on the benchmark axis,
/// cap-weighted groups with a floor of three, nothing that was not knowable at
/// the computing instant (a later session, a later correction) — until it is.
#[test]
fn relative_strength_uses_fixed_sessions_and_only_what_was_knowable() {
    let repo = Repo::new("rs");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let tree = &first.sectors.as_ref().unwrap().data;
    let kr = &tree["markets"][0];
    // The 2026-09-25 rows become knowable only later: the axis ends 09-24.
    assert_eq!(kr["as_of"], "2026-09-24");
    assert_eq!(kr["benchmark"]["instrument_id"], "KOSPI");
    near(
        &rs_at(&kr["windows"], 20)["market_return_pct"],
        window_pct(2_500, 5, 20),
    );
    near(
        &rs_at(&kr["windows"], 60)["market_return_pct"],
        window_pct(2_500, 5, 60),
    );
    let index = atlas.index();
    let (samsung, _) = atlas::relations(&index, Some("KR"), Some("005930"), Some("1")).unwrap();
    let w20 = rs_at(&samsung["rs"]["windows"], 20);
    let own = window_pct(60_000, 300, 20);
    near(&w20["return_pct"], own);
    // Field = cap-weighted over the three members with a return and a cap
    // (042700 has no cap); 000660 is measured on its revision-0 close (the
    // correction is not yet knowable).
    let hynix = window_pct(150_000, -500, 20);
    let ecopro = window_pct(100_000, 1_000, 20);
    let field = (4_500_000.0 * own + 1_500_000.0 * hynix + 120_000.0 * ecopro) / 6_120_000.0;
    near(&w20["field_return_pct"], field);
    near(&w20["vs_field_pct"], own - field);
    near(&w20["vs_market_pct"], own - window_pct(2_500, 5, 20));
    assert_eq!(w20["rank_in_field"], json!({"rank": 3, "of": 4}));
    // The KR part of TECH is the same members: field vs sector = 0.
    near(&w20["field_vs_sector_pct"], 0.0);
    // Two members only: no field return, the reason; a missing start: none.
    let (kia, _) = atlas::relations(&index, Some("KR"), Some("000270"), Some("1")).unwrap();
    assert_eq!(
        rs_at(&kia["rs"]["windows"], 20)["field_return_pct"],
        Value::Null
    );
    let w60 = rs_at(&kia["rs"]["windows"], 60);
    assert_eq!(w60["return_pct"], Value::Null);
    assert!(w60["blank_reason"].as_str().unwrap().contains("시작일"));
    // SECTOR_RS.MAP on the legacy axis over 21 sessions, not bound to the runner.
    let map = &kr["sector_rs_map"];
    assert_eq!(map["capability"], "SECTOR_RS.MAP");
    assert_eq!(map["horizon_sessions"], 21);
    assert_eq!(map["runtime_binding"], "NOT_BOUND");
    // Later, the rows become knowable: the axis moves and the tree republishes.
    let later_us = LATER_NS / 1_000 + 1;
    let quiet = tick(&mut atlas, repo.root(), &names, NOW_US + 1_000_000);
    assert!(quiet.sectors.is_none(), "nothing became knowable yet");
    let moved = tick(&mut atlas, repo.root(), &names, later_us);
    let tree = &moved.sectors.as_ref().expect("republished").data;
    assert_eq!(tree["markets"][0]["as_of"], "2026-09-25");
    let (hynix_now, _) =
        atlas::relations(&atlas.index(), Some("KR"), Some("000660"), Some("1")).unwrap();
    assert!(
        rs_at(&hynix_now["rs"]["windows"], 20)["blank_reason"]
            .as_str()
            .unwrap()
            .contains("기준일")
    );
}

/// §21.1 on the relationship graph: the path, the memberships and the
/// sectors they span, the field's leaders and the names under them, and the
/// other market's corresponding fields — an instrument's information without
/// moving the centre.
#[test]
fn the_relationship_graph_carries_path_memberships_peers_and_counterparts() {
    let repo = Repo::new("extras");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    tick(&mut atlas, repo.root(), &names, NOW_US);
    let index = atlas.index();
    // 현대차: 운송장비·부품 (산업재) and TIGER 200 경기소비재 — two sectors.
    let (hyundai, _) = atlas::relations(&index, Some("KR"), Some("005380"), Some("1")).unwrap();
    assert_eq!(hyundai["path"]["sector"]["id"], "INDUSTRIALS");
    assert_eq!(hyundai["path"]["field"]["id"], "KR:TRANSEQ");
    assert_eq!(
        hyundai["sectors_spanned"],
        json!(["INDUSTRIALS", "DISCRETIONARY"])
    );
    assert_eq!(hyundai["field_peers"]["leaders"], json!([]), "depth 1");
    let (samsung, _) = atlas::relations(&index, Some("KR"), Some("005930"), Some("2")).unwrap();
    let peers = &samsung["field_peers"];
    assert_eq!(peers["leaders"][0]["is_center"], true);
    assert_eq!(peers["below"][0]["code"], "042700");
    let other: Vec<&str> = samsung["counterparts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["field"]["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        other,
        [
            "US:Technology|Semiconductors",
            "US:Technology|Computer Manufacturing"
        ]
    );
    assert_eq!(samsung["counterparts"][0]["leaders"][0]["code"], "NVDA");
    let (nvda, _) = atlas::relations(&index, Some("US"), Some("NVDA"), Some("2")).unwrap();
    assert_eq!(nvda["counterparts"][0]["field"]["id"], "KR:ELEC");
    assert_eq!(nvda["counterparts"][0]["review_state"], "PROPOSED");
    // The unclassified instrument has no path, no peers — with the reason.
    let (unclassified, _) =
        atlas::relations(&index, Some("KR"), Some("088980"), Some("2")).unwrap();
    assert_eq!(unclassified["path"]["field"], Value::Null);
    assert!(unclassified["field_peers"]["blank_reason"].is_string());
    // Field pages.
    let (page, _) =
        atlas::field_members(&index, Some("KR"), Some("KR:ELEC"), Some("1"), Some("2")).unwrap();
    assert_eq!(page["total"], 4);
    assert_eq!(page["members"].as_array().unwrap().len(), 2);
    assert_eq!(page["members"][0]["code"], "000660");
    assert_eq!(page["next_offset"], 3);
    assert!(matches!(
        atlas::field_members(
            &index,
            Some("KR"),
            Some("US:Technology|Semiconductors"),
            None,
            None
        ),
        Err(Refused::NotFound(_))
    ));
    assert!(matches!(
        atlas::field_members(&index, Some("KR"), Some("KR:ELEC"), None, Some("0")),
        Err(Refused::Invalid("INVALID_LIMIT", _))
    ));
    assert!(matches!(
        atlas::field_members(&index, Some("KR"), Some("KR:ELEC"), Some("x"), None),
        Err(Refused::Invalid("INVALID_OFFSET", _))
    ));
}

/// A graph row as `column → value`.
fn graph_row<'a>(graph: &'a Value, code: &str) -> BTreeMap<&'a str, &'a Value> {
    let columns: Vec<&str> = graph["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c.as_str().unwrap())
        .collect();
    let row = graph["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_array().unwrap())
        .find(|r| r[0] == code)
        .unwrap_or_else(|| panic!("no graph row {code}"));
    columns.into_iter().zip(row.iter()).collect()
}

/// §21.2 `ui.sector_graph.v1`: every classified instrument once, in its
/// field's cluster order, with the tree's numbers, its standing in the sector
/// by return (ties by code), weights of the current cap source, the sectors it
/// spans through a fund, and only declared or produced edges — a missing value
/// is null with a reason, never zero.
#[test]
fn the_sector_graph_ranks_every_member_in_its_sector_once() {
    let repo = Repo::new("graph");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let kr = &first.graph_kr.as_ref().unwrap().data;
    let us = &first.graph_us.as_ref().unwrap().data;
    assert_eq!(kr["status"], "READY");
    assert_eq!(kr["counts"]["unassigned"], 1, "088980 is placed nowhere");
    let codes: Vec<&str> = kr["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap())
        .collect();
    assert!(!codes.contains(&"088980"));
    let unique: std::collections::BTreeSet<&&str> = codes.iter().collect();
    assert_eq!(unique.len(), codes.len(), "each instrument once");

    // The KR part of TECH: 005930 · 000660 · 042700 · 247540 by 20-session return
    // (ranks are the card's — the relations model's `standing`).
    let index = atlas.index();
    let rank = |code: &str| {
        let (card, _) = atlas::relations(&index, Some("KR"), Some(code), Some("1")).unwrap();
        card["standing"][0]["rank"].as_u64()
    };
    let returns: Vec<(f64, &str)> = [
        ("005930", 60_000, 300),
        ("000660", 150_000, -500),
        ("042700", 80_000, 500),
        ("247540", 100_000, 1_000),
    ]
    .iter()
    .map(|&(c, b, s)| (window_pct(b, s, 20), c))
    .collect();
    let mut sorted = returns.clone();
    sorted.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    for (i, (_, code)) in sorted.iter().enumerate() {
        assert_eq!(rank(code), Some(i as u64 + 1), "{code}");
    }
    let top = graph_row(kr, sorted[0].1);
    assert_eq!(top["pct_20"], 100);
    assert_eq!(graph_row(kr, sorted[3].1)["pct_20"], 0);
    // Four ranked members < the marking floor: ranks, no marks.
    assert_eq!(*top["marks"], Value::Null);
    // The tree's own numbers, rounded to 1 place in the rows.
    let samsung = graph_row(kr, "005930");
    assert!((samsung["ret_20"].as_f64().unwrap() - window_pct(60_000, 300, 20)).abs() < 0.05);
    // Weight of the current cap source: 4,500,000 of the field's known caps.
    let field_caps = 4_500_000.0 + 1_500_000.0 + 120_000.0;
    assert_eq!(
        samsung["w_field_bp"].as_i64().unwrap(),
        (4_500_000.0 / field_caps * 10_000.0_f64).round() as i64
    );
    // No cap: no weight (null, not 0).
    assert_eq!(*graph_row(kr, "042700")["w_field_bp"], Value::Null);
    // §21.3 I: one name at every level — the row's share_of_parent_bp is its
    // w_field_bp; a parent's known shares sum to 10,000 (largest remainder).
    assert_eq!(
        graph_row(kr, "005930")["share_of_parent_bp"],
        graph_row(kr, "005930")["w_field_bp"]
    );
    assert_eq!(*graph_row(kr, "042700")["share_of_parent_bp"], Value::Null);
    let shares = |items: &[&Value]| -> i64 {
        items
            .iter()
            .filter_map(|v| v["share_of_parent_bp"].as_i64())
            .sum()
    };
    let sectors: Vec<&Value> = kr["sectors"].as_array().unwrap().iter().collect();
    assert_eq!(shares(&sectors), 10_000, "sectors of the market");
    for sector in &sectors {
        let fields: Vec<&Value> = kr["fields"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["sector"] == sector["id"])
            .collect();
        let known = fields
            .iter()
            .filter(|f| f["share_of_parent_bp"].is_i64())
            .count();
        assert_eq!(sector["share_coverage"]["count"], fields.len());
        assert_eq!(sector["share_coverage"]["known"], known);
        if known > 0 {
            assert_eq!(shares(&fields), 10_000, "fields of {}", sector["id"]);
        }
        if sector["share_of_parent_bp"].is_null() {
            assert!(
                sector["share_blank_reason"]
                    .as_str()
                    .unwrap()
                    .contains("시총")
            );
        }
    }
    let elec = kr["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "KR:ELEC")
        .unwrap();
    assert_eq!(
        elec["share_coverage"],
        json!({"known": 3, "count": 4}),
        "042700 has no cap"
    );
    let elec_rows: Vec<Value> = ["005930", "000660", "042700", "247540"]
        .iter()
        .map(|c| graph_row(kr, c)["share_of_parent_bp"].clone())
        .collect();
    assert_eq!(
        elec_rows.iter().filter_map(Value::as_i64).sum::<i64>(),
        10_000
    );
    assert_eq!(kr["share_coverage"]["count"], sectors.len());
    // 현대차 is in 운송장비·부품 (산업재) and a TIGER 200 경기소비재 fund.
    assert_eq!(graph_row(kr, "005380")["spans"], &json!(["DISCRETIONARY"]));
    assert_eq!(*samsung["spans"], Value::Null, "its fund is its own sector");
    // A member without bars has no return, no rank and the reason.
    let kb = graph_row(kr, "105560");
    assert_eq!(*kb["ret_20"], Value::Null);
    assert_eq!(*kb["pct_20"], Value::Null);
    let why = kb["why"][0].as_u64().unwrap() as usize;
    assert!(kr["reasons"][why].as_str().unwrap().contains("일봉"));
    assert_eq!(*samsung["why"], Value::Null, "both windows measured");
    // Coordinates: members inside their field circle, fields inside their cluster.
    let fields = kr["fields"].as_array().unwrap();
    for code in &codes {
        let row = graph_row(kr, code);
        let field = &fields[row["field"].as_u64().unwrap() as usize];
        let (x, y, r) = (
            row["x"].as_i64().unwrap() as f64,
            row["y"].as_i64().unwrap() as f64,
            row["r"].as_i64().unwrap() as f64,
        );
        assert!(
            x.hypot(y) + r <= field["r"].as_f64().unwrap() + 2.0,
            "{code} leaves its field"
        );
    }
    for cluster in kr["clusters"].as_array().unwrap() {
        for f in cluster["fields"].as_array().unwrap() {
            let field = &fields[f.as_u64().unwrap() as usize];
            let (x, y, r) = (
                field["x"].as_f64().unwrap(),
                field["y"].as_f64().unwrap(),
                field["r"].as_f64().unwrap(),
            );
            assert!(x.hypot(y) + r <= cluster["r"].as_f64().unwrap() + 2.0);
        }
    }
    // Edges: the declared same issuer (both documents), the active link; the
    // field pair; relation kinds with nothing to draw are stated.
    let kinds = |g: &Value| -> Vec<String> {
        g["edges"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["kind"].as_str().unwrap().to_string())
            .collect()
    };
    assert!(kinds(kr).contains(&"SAME_ISSUER".to_string()));
    assert!(kinds(us).contains(&"SAME_ISSUER".to_string()));
    assert!(kinds(kr).contains(&"LINKED".to_string()));
    let issuer = kr["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["kind"] == "SAME_ISSUER")
        .unwrap();
    assert_eq!(
        (issuer["a"]["code"].as_str(), issuer["b"]["code"].as_str()),
        (Some("105560"), Some("KB"))
    );
    assert!(
        issuer["evidence_url"]
            .as_str()
            .unwrap()
            .starts_with("https://www.sec.gov/")
    );
    assert_eq!(kr["field_edges"][0]["kr"], "KR:ELEC");
    let edge_kinds = kr["edge_kinds"].as_array().unwrap();
    let same = edge_kinds
        .iter()
        .find(|k| k["kind"] == "SAME_ISSUER")
        .unwrap();
    assert!(
        same["markets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["status"] == "OK")
    );
    // No logo store: every row 0, the reason once.
    assert_eq!(kr["logos"]["status"], "MISSING");
    assert!(codes.iter().all(|c| *graph_row(kr, c)["logo"] == 0));
    // US caps are published in millions of dollars (the unit says so).
    assert_eq!(us["mcap_unit"], "USD_1M");
    assert_eq!(*graph_row(us, "NVDA")["mcap"], 4_200_000);
    // The relations model carries the same standing for the card.
    let (card, _) = atlas::relations(&index, Some("KR"), Some("005930"), Some("1")).unwrap();
    assert_eq!(card["standing"][0]["percentile"], samsung["pct_20"].clone());
    assert_eq!(card["weights"]["field_bp"], samsung["w_field_bp"].clone());
    assert!(
        card["position52"]["blank_reason"].is_string(),
        "no stage-1 analysis in the fixture"
    );
    let (kb_card, _) = atlas::relations(&index, Some("KR"), Some("105560"), Some("1")).unwrap();
    assert_eq!(kb_card["issuers"][0]["code"], "KB");
    assert_eq!(kb_card["issuers"][0]["market"], "US");
    // No score, strength or correlation anywhere.
    let text = serde_json::to_string(kr).unwrap();
    for word in ["score", "correlation", "strength"] {
        assert!(!text.contains(word), "{word} in the graph");
    }
}

/// The lake's US customer·supplier claims (`relations` source=sampoq_sc, 4f
/// 2026-10-08): the symbol master lists NVDA·MSFT·AAPL under minted ids and
/// the partition holds an NVDA `CUSTOMER` → MSFT row, an AAPL `SUPPLIER` →
/// NVDA row and a claim whose counterparty no master resolves. The two
/// resolved claims are projected as `a` sells, `b` buys, with whose filing
/// said it, the third-party provenance and the row's quality; the unresolved
/// one draws nothing; KR, with no rows of its producer (`dart_business_table`), is `NOT_READY`
/// and names that source.
fn commit_supply_claims(root: &Path) {
    use sha2::{Digest, Sha256};
    use stock_domain::canonical::{RelationRow, relations_batch};
    use stock_lake::commit::{CommitRequest, commit_partition};
    use stock_symbol::arrow_io::{self, CommitLedger};
    use stock_symbol::{Alias, EventKind, ListingEvent, NewListingEvent, SymbolMaster, Venue};

    let lake = root.join("data").join(LAKE_CANONICAL);
    // 2025-01-02T00:00:00Z.
    let listed_ns: i64 = 1_735_776_000_000_000_000;
    let mut master = SymbolMaster::new();
    let mut ids = BTreeMap::new();
    let mut events = Vec::new();
    for ticker in ["NVDA", "MSFT", "AAPL"] {
        let id = master
            .mint(MarketId::Us, "supply-fixture", "supply-fixture-rev")
            .expect("mint");
        events.push(
            ListingEvent::new(NewListingEvent {
                event_id: format!("nas-{ticker}"),
                revision: 0,
                kind: EventKind::Listed,
                instrument: id.clone(),
                provider_id: "kis".into(),
                alias: Alias::Venue {
                    venue: Venue::Nas,
                    provider_symbol: ticker.into(),
                },
                valid_from_ns: listed_ns,
                valid_to_ns: None,
                source_id: "symbol-master-fixture".into(),
                source_revision: "universe-1".into(),
                occurred_at_ns: listed_ns,
                available_at_ns: listed_ns,
                ingested_at_ns: listed_ns,
                supersedes: None,
            })
            .expect("listing"),
        );
        ids.insert(ticker, id.as_str().to_string());
    }
    arrow_io::commit(&CommitLedger {
        root: &lake,
        market: MarketId::Us,
        period: "2025",
        events: &events,
        writer_id: "supply-fixture",
        source_revisions: &[stock_symbol::id_scheme_marker("canonical")],
        expected_prev: 0,
    })
    .expect("the symbol master");

    // 2026-09-01T00:00:00Z — before NOW_US.
    let known_ns: i64 = 1_788_220_800_000_000_000;
    let attrs = [
        r#"{"filing_accession":"0001045810-26-000024","source_name":"NVIDIA CORP","source_ticker":"NVDA"}"#,
        r#"{"filing_accession":"0000320193-26-000011","source_name":"Apple Inc.","source_ticker":"AAPL"}"#,
    ];
    let digests: Vec<Vec<u8>> = attrs
        .iter()
        .map(|a| Sha256::digest(a.as_bytes()).to_vec())
        .collect();
    // NVDA's 10-K names MSFT a customer.
    let customer = RelationRow {
        edge_id: "sampoq_sc:nvda-msft:0",
        source_id: "sampoq_sc",
        source_edge_id: "nvda-msft",
        relation_kind: "CUSTOMER",
        source_relation_kind: Some("customer"),
        src_node: "ticker:NVDA",
        src_instrument_id: Some(ids["NVDA"].as_str()),
        dst_node: "ticker:MSFT",
        dst_instrument_id: Some(ids["MSFT"].as_str()),
        period: "2026-02-25",
        weight_raw: None,
        weight_scale: None,
        occurred_at_ns: None,
        available_at_ns: Some(known_ns),
        available_date: None,
        availability_policy: "EXACT",
        ingested_at_ns: known_ns + 1_000_000_000,
        revision: 0,
        supersedes: None,
        attrs_json: attrs[0],
        attrs_sha256: &digests[0],
        quality: "DEGRADED",
    };
    // AAPL's 10-K names NVDA a supplier.
    let supplier = RelationRow {
        edge_id: "sampoq_sc:aapl-nvda:0",
        source_edge_id: "aapl-nvda",
        relation_kind: "SUPPLIER",
        source_relation_kind: Some("supplier"),
        src_node: "ticker:AAPL",
        src_instrument_id: Some(ids["AAPL"].as_str()),
        dst_node: "ticker:NVDA",
        dst_instrument_id: Some(ids["NVDA"].as_str()),
        attrs_json: attrs[1],
        attrs_sha256: &digests[1],
        ..customer.clone()
    };
    // A counterparty without a listing: no line.
    let unresolved = RelationRow {
        edge_id: "sampoq_sc:nvda-private:0",
        source_edge_id: "nvda-private",
        dst_node: "name:A PRIVATE CLOUD CO",
        dst_instrument_id: None,
        ..customer.clone()
    };
    let batch = relations_batch(&[customer, supplier, unresolved]).expect("valid claims");
    commit_partition(&CommitRequest {
        root: &lake,
        dataset: "relations",
        partition: "source=sampoq_sc/period=2026",
        batches: &[batch],
        schema_version: stock_lake::schema::RELATIONS_V1,
        key_columns: &["edge_id"],
        expected_prev: 0,
        writer_id: "ingest-relations",
        source_revisions: &[],
        heartbeat_rows: None,
    })
    .expect("the relations partition");
}

#[test]
fn lake_supply_claims_are_projected_as_third_party_edges_of_their_market_only() {
    let repo = Repo::new("supply");
    commit_supply_claims(repo.root());
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let us = &first.graph_us.as_ref().unwrap().data;
    let kr = &first.graph_kr.as_ref().unwrap().data;
    // The map documents carry no supply line (2026-11-01: the market's every supply line pushed
    // the graph over the 1 MB envelope and the cut broke the map); the relationship graph of
    // the instrument in focus carries the lines touching it.
    for (market, doc) in [("US", us), ("KR", kr)] {
        assert!(
            doc["edges"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["kind"] != "CUSTOMER" && e["kind"] != "SUPPLY_CHAIN"),
            "{market} map document carries a supply line"
        );
    }
    let index = atlas.index();
    let (nvda, _) = atlas::relations(&index, Some("US"), Some("NVDA"), Some("1")).unwrap();
    let supply: Vec<&Value> = nvda["supply_edges"].as_array().unwrap().iter().collect();
    let (msft, _) = atlas::relations(&index, Some("US"), Some("MSFT"), Some("1")).unwrap();
    assert_eq!(
        msft["supply_edges"].as_array().unwrap().len(),
        1,
        "MSFT touches only NVDA's customer line"
    );
    assert_eq!(
        supply.len(),
        2,
        "the unresolved counterparty draws nothing: {supply:?}"
    );
    let ends = |e: &Value| {
        (
            e["kind"].as_str().unwrap().to_string(),
            e["a"]["code"].as_str().unwrap().to_string(),
            e["b"]["code"].as_str().unwrap().to_string(),
            e["disclosed_by"].as_str().unwrap().to_string(),
        )
    };
    let mut got: Vec<_> = supply.iter().map(|e| ends(e)).collect();
    got.sort();
    let want = |k: &str, a: &str, b: &str, by: &str| {
        (k.to_string(), a.to_string(), b.to_string(), by.to_string())
    };
    assert_eq!(
        got,
        [
            // NVDA's 10-K: MSFT buys from it.
            want("CUSTOMER", "NVDA", "MSFT", "a"),
            // AAPL's 10-K: NVDA sells to it.
            want("SUPPLY_CHAIN", "NVDA", "AAPL", "b"),
        ]
    );
    for e in &supply {
        assert_eq!(e["provenance"], "THIRD_PARTY_EXTRACTION");
        assert_eq!(e["quality"], "DEGRADED");
        assert_eq!(e["source_id"], "sampoq_sc");
        assert_eq!(e["period"], "2026-02-25");
        assert!(
            e["available_at"]
                .as_str()
                .unwrap()
                .starts_with("2026-09-01T00:00:00")
        );
        assert!(e["basis"].as_str().unwrap().contains("제3자 언어모델 추출"));
        assert_eq!(e["evidence_url"], Value::Null);
    }
    let customer = supply.iter().find(|e| e["kind"] == "CUSTOMER").unwrap();
    assert_eq!(customer["filing_id"], "0001045810-26-000024");
    assert!(
        customer["basis"]
            .as_str()
            .unwrap()
            .starts_with("NVIDIA CORP 10-K(2026-02-25)")
    );
    // The kinds: US is OK now; KR has its producer (fc3e63653) but no dart_business_table rows in
    // this lake: NOT_READY, naming that source — not NO_PRODUCER (tri2 2026-10-18).
    let kinds = us["edge_kinds"].as_array().unwrap();
    for kind in ["SUPPLY_CHAIN", "CUSTOMER"] {
        let markets = kinds.iter().find(|k| k["kind"] == kind).unwrap()["markets"]
            .as_array()
            .unwrap();
        let of = |m: &str| markets.iter().find(|r| r["market"] == m).unwrap();
        assert_eq!(of("US")["status"], "OK", "{kind}");
        assert_eq!(of("US")["blank_reason"], Value::Null);
        assert_eq!(of("KR")["status"], "NOT_READY", "{kind}");
        assert_eq!(
            of("KR")["blank_reason"],
            "원천은 있음 — 레이크에 relations source=dart_business_table 행 없음"
        );
    }
}

/// What a relationship graph shares with every other instrument's (`edge_kinds`, the supply
/// lines on the roster — DESK-1101 P0-2) is kept from tick to tick while its parts stand and
/// built again when one moves: claims committed after the first tick are on the next answers
/// once the lake is looked at again, in the relationship graph, the sector tree and the graph
/// document alike.
#[test]
fn the_relations_parts_follow_the_supply_set_from_tick_to_tick() {
    let repo = Repo::new("supply-later");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let status = |kinds: &Value, kind: &str, market: &str| -> Value {
        let row = kinds
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["kind"] == kind)
            .unwrap();
        row["markets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["market"] == market)
            .unwrap()["status"]
            .clone()
    };
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let (before, _) =
        atlas::relations(&atlas.index(), Some("US"), Some("NVDA"), Some("1")).unwrap();
    assert_eq!(before["supply_edges"], json!([]));
    assert_eq!(
        status(&before["edge_kinds"], "SUPPLY_CHAIN", "US"),
        "NOT_READY"
    );
    assert_eq!(
        status(
            &first.sectors.as_ref().unwrap().data["edge_kinds"],
            "SUPPLY_CHAIN",
            "US"
        ),
        "NOT_READY"
    );
    // A tick before the lake is due again: the same answer.
    tick(&mut atlas, repo.root(), &names, NOW_US + 1_000_000);
    let (quiet, _) = atlas::relations(&atlas.index(), Some("US"), Some("NVDA"), Some("1")).unwrap();
    assert_eq!(quiet, before);
    commit_supply_claims(repo.root());
    let later = tick(
        &mut atlas,
        repo.root(),
        &names,
        NOW_US + atlas::lake::LAKE_POLL_US,
    );
    let index = atlas.index();
    let (after, _) = atlas::relations(&index, Some("US"), Some("NVDA"), Some("1")).unwrap();
    assert_eq!(after["supply_edges"].as_array().unwrap().len(), 2);
    for kind in ["SUPPLY_CHAIN", "CUSTOMER"] {
        assert_eq!(status(&after["edge_kinds"], kind, "US"), "OK", "{kind}");
        for (doc, data) in [
            ("sector tree", &later.sectors.as_ref().unwrap().data),
            ("US graph", &later.graph_us.as_ref().unwrap().data),
        ] {
            assert_eq!(
                status(&data["edge_kinds"], kind, "US"),
                "OK",
                "{doc} {kind}"
            );
            assert_eq!(data["edge_kinds"], after["edge_kinds"], "{doc}");
        }
    }
    // Every US instrument's lines are the full scan's lines touching it.
    let all = atlas::graph::instrument_edges(&index, "US");
    for code in ["NVDA", "MSFT", "AAPL", "AMZN"] {
        let Ok((data, _)) = atlas::relations(&index, Some("US"), Some(code), Some("1")) else {
            continue;
        };
        let mine = |end: &Value| end["market"] == "US" && end["code"] == code;
        let scanned: Vec<&Value> = all
            .iter()
            .filter(|e| e["kind"] == "SUPPLY_CHAIN" || e["kind"] == "CUSTOMER")
            .filter(|e| mine(&e["a"]) || mine(&e["b"]))
            .collect();
        let served: Vec<&Value> = data["supply_edges"].as_array().unwrap().iter().collect();
        assert_eq!(served, scanned, "{code}");
    }
}

/// Sessions of the rotation lake: warm-up 108 + lag 10 + k 60 + 120 published
/// and room to spare (§21.3).
const LONG_SESSIONS: usize = 330;

/// The weekdays ending 2026-09-24, `count` of them, oldest first.
fn weekdays(count: usize) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let mut day = NaiveDate::from_ymd_opt(2026, 9, 24).unwrap();
    while out.len() < count {
        if !matches!(day.format("%a").to_string().as_str(), "Sat" | "Sun") {
            out.push(day);
        }
        day = day.pred_opt().unwrap();
    }
    out.reverse();
    out
}

/// A KR lake of [`LONG_SESSIONS`] for the rotation (§21.3): each instrument a
/// drift and a cycle of its own so the relative trends turn; 000660 misses one
/// session (a short gap the EMAs carry) and, with `late`, 005930 gets a
/// 2026-09-25 bar knowable only after `NOW_US` (it must change nothing).
fn commit_rotation_bars(root: &Path, late: bool) {
    let lake = root.join("data").join(LAKE_CANONICAL);
    let days = weekdays(LONG_SESSIONS);
    // (code, base, drift per session, cycle amplitude, cycle sessions, phase)
    let series: [(&str, f64, f64, f64, f64, f64); 7] = [
        ("KOSPI", 2_500.0, 0.0004, 0.03, 90.0, 0.0),
        ("005930", 60_000.0, 0.0008, 0.08, 70.0, 0.5),
        ("000660", 150_000.0, 0.0002, 0.10, 55.0, 2.0),
        ("042700", 80_000.0, 0.0010, 0.12, 40.0, 4.0),
        ("247540", 100_000.0, -0.0003, 0.09, 80.0, 1.0),
        ("005380", 200_000.0, 0.0001, 0.05, 60.0, 3.0),
        ("000270", 90_000.0, 0.0005, 0.06, 50.0, 5.0),
    ];
    let mut units: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for (code, base, drift, amp, cycle, phase) in series {
        for (i, day) in days.iter().enumerate() {
            if code == "000660" && i == 250 {
                continue;
            }
            let x = i as f64;
            let close = base
                * (drift * x).exp()
                * (1.0 + amp * (std::f64::consts::TAU * x / cycle + phase).sin());
            units
                .entry(day.format("%Y-%m").to_string())
                .or_default()
                .push(daily("KR", code, *day, 0, close.round() as i64));
        }
    }
    if late {
        let late_day = NaiveDate::from_ymd_opt(2026, 9, 25).unwrap();
        let mut row = daily("KR", "005930", late_day, 0, 1);
        row.pit_available_at_ns = LATER_NS;
        units.entry("2026-09".to_string()).or_default().push(row);
    }
    for (month, rows) in units {
        let domain = bars_partition(MarketId::Kr, Timeframe::D1, &format!("{month}-01")).unwrap();
        let partition = stock_lake::layout::from_domain_partition("bars", &domain).unwrap();
        LakeWriter::new(&lake, "atlas-rotation")
            .commit(&CommitUnit {
                partition,
                rows,
                source_revisions: Vec::new(),
            })
            .unwrap();
    }
}

fn rotation_of(repo: &Repo, parent: &str, days: Option<&str>) -> Value {
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    tick(&mut atlas, repo.root(), &names, NOW_US);
    let index = atlas.index();
    atlas::rotation::rotation(&index, Some("KR"), Some(parent), days, None)
        .unwrap()
        .0
}

/// §21.3 `ui.rs_rotation.v1` over a lake long enough to warm up: the field's
/// level is its cap-weighted members (three with a cap), every child's relative
/// trend and its change are published with a trailing k, quadrants are the
/// signs, the short gap is marked and carried, a bar knowable only later
/// changes nothing, and a group under three priced members has no level.
#[test]
fn the_rotation_is_published_against_its_parent_and_ignores_what_was_not_yet_knowable() {
    let repo = Repo::with_bars("rotation", |root| commit_rotation_bars(root, false));
    let field = rotation_of(&repo, "FIELD:KR:ELEC", None);
    output_golden_value("rotation_kr_field_elec", &field, repo.root());
    assert_eq!(field["status"], "READY");
    assert_eq!(field["axis"].as_array().unwrap().len(), 120);
    assert_eq!(field["axis"][119], "2026-09-24");
    assert_eq!(field["weight_basis"]["rule"], "FIXED_ASOF_CAP");
    assert_eq!(field["weight_basis"]["scan_input"], false);
    assert_eq!(field["params"]["k_basis"], "TRAILING_252");
    assert_eq!(field["share_coverage"], json!({"known": 3, "count": 4}));
    assert_eq!(field["truncated"], false);
    let children = field["children"].as_array().unwrap();
    assert_eq!(children.len(), 4);
    let ks = field["k"].as_array().unwrap();
    assert!(
        ks.iter().all(Value::is_number),
        "k warm over the whole published window"
    );
    for child in children {
        assert_eq!(child["blank_reason"], Value::Null, "{}", child["code"]);
        let ratio = child["ratio"].as_array().unwrap();
        let momentum = child["momentum"].as_array().unwrap();
        let quadrant = child["quadrant"].as_array().unwrap();
        assert_eq!(
            (ratio.len(), momentum.len(), quadrant.len()),
            (120, 120, 120)
        );
        for t in 0..120 {
            let (r, m) = (ratio[t].as_f64(), momentum[t].as_f64());
            let expect = match (r, m) {
                (Some(r), Some(m)) => json!(match (r >= 100.0, m >= 100.0) {
                    (true, true) => "LEAD",
                    (true, false) => "WEAK",
                    (false, false) => "LAG",
                    (false, true) => "IMPR",
                }),
                _ => Value::Null,
            };
            assert_eq!(quadrant[t], expect, "{} session {t}", child["code"]);
        }
        assert_eq!(child["rel"][0], 100.0, "relative line rebased");
        assert_eq!(
            child["level"],
            Value::Null,
            "an instrument's level is its chart"
        );
        assert_eq!(child["windows"].as_array().unwrap().len(), 3);
    }
    // Several quadrants occur — the cycles turn.
    let seen: std::collections::BTreeSet<&str> = children
        .iter()
        .flat_map(|c| {
            c["quadrant"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
        })
        .collect();
    assert!(seen.len() >= 3, "{seen:?}");
    // 000660's missing session: marked, carried (not restarted), null that day.
    let hynix = children.iter().find(|c| c["code"] == "000660").unwrap();
    let gap = &hynix["gaps"][0];
    assert_eq!(gap["restarted"], false);
    let at = field["axis"]
        .as_array()
        .unwrap()
        .iter()
        .position(|d| *d == gap["from"])
        .unwrap();
    assert_eq!(hynix["ratio"][at], Value::Null);
    assert!(hynix["ratio"][at + 1].is_number());
    // That day the field has two priced capped members (< 3): no level, so no child has a ratio.
    assert_eq!(field["parent_level"][at], Value::Null);
    assert!(field["parent_level"][at + 1].is_number());
    // No cap, no share (null with the reason), but a series all the same.
    let no_cap = children.iter().find(|c| c["code"] == "042700").unwrap();
    assert_eq!(no_cap["share_of_parent_bp"], Value::Null);
    assert!(no_cap["share_blank_reason"].is_string());
    assert_eq!(
        children
            .iter()
            .filter_map(|c| c["share_of_parent_bp"].as_i64())
            .sum::<i64>(),
        10_000
    );
    // The field's own level is the parent line, rebased.
    assert_eq!(field["parent_level"][0], 100.0);

    // The market: TECH has three capped members and a level; the others fewer.
    let market = rotation_of(&repo, "MARKET", Some("60"));
    output_golden_value("rotation_kr_market", &market, repo.root());
    assert_eq!(market["axis"].as_array().unwrap().len(), 60);
    let tech = market["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "TECH")
        .unwrap();
    assert_eq!(tech["blank_reason"], Value::Null);
    assert_eq!(tech["level"][0], 100.0);
    let industrials = market["children"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "INDUSTRIALS")
        .unwrap();
    assert!(
        industrials["blank_reason"]
            .as_str()
            .unwrap()
            .contains("3 미만")
    );
    assert!(
        industrials["level"]
            .as_array()
            .unwrap()
            .iter()
            .all(Value::is_null)
    );

    // A bar knowable only after the computing instant changes nothing.
    let later = Repo::with_bars("rotation-late", |root| commit_rotation_bars(root, true));
    let with_late = rotation_of(&later, "FIELD:KR:ELEC", None);
    assert_eq!(
        portable(&with_late, later.root()),
        portable(&field, repo.root()),
        "a row available after NOW_US must not move any value"
    );

    // The 65-session fixture cannot warm up: every child null with the reason, still READY.
    let short = Repo::new("rotation-short");
    let warm = rotation_of(&short, "FIELD:KR:ELEC", Some("40"));
    for child in warm["children"].as_array().unwrap() {
        assert!(
            child["blank_reason"].as_str().unwrap().contains("tail_max"),
            "{}",
            child["code"]
        );
        assert!(
            child["ratio"]
                .as_array()
                .unwrap()
                .iter()
                .all(Value::is_null)
        );
    }

    // Refusals.
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    tick(&mut atlas, repo.root(), &names, NOW_US);
    let index = atlas.index();
    let refused = |market, parent, days| {
        atlas::rotation::rotation(&index, Some(market), Some(parent), days, None).err()
    };
    assert!(matches!(
        refused("KR", "SECTOR:NOPE", None),
        Some(Refused::NotFound(_))
    ));
    assert!(matches!(
        refused("KR", "FIELD:US:Technology|Semiconductors", None),
        Some(Refused::NotFound(_))
    ));
    assert!(matches!(
        refused("KR", "THEME:AI", None),
        Some(Refused::Invalid("INVALID_PARENT", _))
    ));
    assert!(matches!(
        refused("KR", "MARKET", Some("10")),
        Some(Refused::Invalid("INVALID_DAYS", _))
    ));
    assert!(matches!(
        refused("JP", "MARKET", None),
        Some(Refused::Invalid("INVALID_MARKET", _))
    ));
}

/// The KRX boards of the rotation lake's sessions in the analysis lake
/// (`instrument_reference`, source `krx_openapi_daily`, through the job's own
/// ingest): the ELEC members with a cap that changes by session, 042700 with
/// none, and `skip` sessions without a board, all received at `received_ns`.
fn commit_krx_caps(root: &Path, skip: &[NaiveDate], received_ns: i64) {
    use stock_analysis::staging::ReferenceRow;
    use stock_lake::analysis_schema::{REFERENCE_NUMBER_COLUMNS, REFERENCE_TEXT_COLUMNS};

    let cap_at = REFERENCE_NUMBER_COLUMNS
        .iter()
        .position(|c| *c == "market_cap")
        .unwrap();
    let mut rows = Vec::new();
    for (i, day) in weekdays(LONG_SESSIONS).iter().enumerate() {
        if skip.contains(day) {
            continue;
        }
        let as_of = stock_analysis::time::date32(*day);
        // 005930 grows from a tenth of the field to most of it; the others stay flat.
        for (code, cap) in [
            ("005930", Some(1_000.0 + 50.0 * i as f64)),
            ("000660", Some(5_000.0)),
            ("247540", Some(2_000.0)),
            ("042700", None),
        ] {
            let mut numbers = vec![None; REFERENCE_NUMBER_COLUMNS.len()];
            numbers[cap_at] = cap;
            rows.push(ReferenceRow {
                instrument_id: code.to_string(),
                market: "KR".to_string(),
                as_of_date: as_of,
                source_id: "krx_openapi_daily".to_string(),
                source_revision: format!("krx:{code}:{day}"),
                texts: vec![None; REFERENCE_TEXT_COLUMNS.len()],
                numbers,
                shares_basis: None,
                shares_as_of: None,
                equity_as_of: None,
                fiscal_month: None,
                available_at_ns: Some(received_ns),
                ingested_at_ns: received_ns,
                quality: "HEALTHY".to_string(),
                revision: 0,
            });
        }
    }
    let lake = root.join("data").join("lake").join("analysis");
    stock_analysis::ingest::ingest_reference(&lake, "KR", &rows).expect("reference ingest");
}

/// §21.3 C with the KRX boards (97 2026-10-09): when a board covers every
/// session of the axis, the KR field level weighs each step by that day's cap
/// (`PIT_CAP`) — a different level from the current-cap one — and one missing
/// board keeps the whole series on `FIXED_ASOF_CAP` (no mixing).
#[test]
fn kr_group_levels_take_the_cap_of_each_session_once_the_boards_cover_the_axis() {
    let fixed = Repo::with_bars("rotation-fixed", |root| commit_rotation_bars(root, false));
    let pit = Repo::with_bars("rotation-pit", |root| {
        commit_rotation_bars(root, false);
        commit_krx_caps(root, &[], NOW_US * 1_000 - 1);
    });
    let gap = Repo::with_bars("rotation-gap", |root| {
        commit_rotation_bars(root, false);
        commit_krx_caps(root, &[weekdays(LONG_SESSIONS)[200]], NOW_US * 1_000 - 1);
    });
    // Every board there, but received after the computing instant (a backfill run later).
    let late = Repo::with_bars("rotation-late-caps", |root| {
        commit_rotation_bars(root, false);
        commit_krx_caps(root, &[], LATER_NS);
    });
    let before = rotation_of(&fixed, "FIELD:KR:ELEC", None);
    let after = rotation_of(&pit, "FIELD:KR:ELEC", None);
    let holed = rotation_of(&gap, "FIELD:KR:ELEC", None);
    assert_eq!(before["weight_basis"]["rule"], "FIXED_ASOF_CAP");
    assert_eq!(after["weight_basis"]["rule"], "PIT_CAP");
    assert_eq!(after["weight_basis"]["availability"], "RECEIPT");
    // A board's cap is the official value of its date: known at decision time in live use (97).
    assert_eq!(after["weight_basis"]["scan_input"], true);
    assert_eq!(before["weight_basis"]["scan_input"], false);
    assert!(after["rule"].as_str().unwrap().contains("PIT_CAP"));
    assert!(!after["rule"].as_str().unwrap().contains("FIXED_ASOF_CAP"));
    // The field's level moved with its members' caps of each session.
    assert_ne!(after["parent_level"], before["parent_level"]);
    assert!(
        after["parent_level"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| v.is_number())
            .count()
            > 100
    );
    // One session without a board: the whole series keeps the current caps.
    assert_eq!(holed["weight_basis"]["rule"], "FIXED_ASOF_CAP");
    assert_eq!(holed["weight_basis"]["pit_source"]["missing_sessions"], 1);
    assert_eq!(holed["parent_level"], before["parent_level"]);
    // An as-of read before the caps were received keeps the current caps, with the reason.
    let replay = rotation_of(&late, "FIELD:KR:ELEC", None);
    assert_eq!(replay["weight_basis"]["rule"], "FIXED_ASOF_CAP");
    assert_eq!(replay["weight_basis"]["scan_input"], false);
    assert_eq!(
        replay["weight_basis"]["pit_source"]["status"],
        "NOT_YET_AVAILABLE"
    );
    assert_eq!(
        replay["weight_basis"]["pit_source"]["blank_reason"],
        "PIT 시총이 그 시점에 아직 없었다"
    );
    assert_eq!(replay["parent_level"], before["parent_level"]);
    // The US never takes the KR boards.
    let names = names(pit.root());
    let mut atlas = Atlas::new(pit.root());
    tick(&mut atlas, pit.root(), &names, NOW_US);
    let index = atlas.index();
    let (us, _) =
        atlas::rotation::rotation(&index, Some("US"), Some("MARKET"), None, None).unwrap();
    assert_eq!(us["weight_basis"]["rule"], "FIXED_ASOF_CAP");
}

/// The rotation cache (§21.3): a body is kept per checked arguments and the
/// index parts it was built from — a quiet tick serves the kept body, a new
/// cap set (a new tree at a new instant) is a miss whose body is the one the
/// new index computes, and the older bodies go.
#[test]
fn a_kept_rotation_is_served_until_a_part_it_read_is_rebuilt() {
    use stock_host::surface_http::atlas::rotation::{Args, Cache, ROTATION, rotation_of};
    use stock_host::surface_http::envelope::{Effort, Published};

    let repo = Repo::with_bars("rotation-cache", |root| commit_rotation_bars(root, false));
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let build = |index: &atlas::AtlasIndex, args: &Args| {
        let (data, files) = rotation_of(index, args).unwrap();
        Arc::new(Published::build(
            ROTATION,
            &data,
            &files,
            NOW_US,
            String::new(),
            Effort::Dynamic,
        ))
    };
    let field = Args::parse(Some("KR"), Some("FIELD:KR:ELEC"), None, None).unwrap();
    // An omitted argument and its default are one request.
    assert_eq!(
        Args::parse(Some("KR"), Some("FIELD:KR:ELEC"), Some("120"), Some("30")).unwrap(),
        field
    );
    let market = Args::parse(Some("KR"), None, Some("60"), None).unwrap();
    let cache = Cache::default();

    tick(&mut atlas, repo.root(), &names, NOW_US);
    let first = atlas.index();
    assert!(cache.get(&first, &field).is_none());
    let kept = build(&first, &field);
    cache.put(&first, field.clone(), Arc::clone(&kept));
    cache.put(&first, market.clone(), build(&first, &market));
    assert_eq!(cache.len(), 2);

    // A quiet tick: nothing the rotation reads moved, the kept body is served as it was built.
    let hour = 3_600_000_000;
    tick(&mut atlas, repo.root(), &names, NOW_US + hour);
    let quiet = atlas.index();
    let served = cache.get(&quiet, &field).expect("kept over a quiet tick");
    assert!(Arc::ptr_eq(&served, &kept));
    assert_eq!(build(&quiet, &field).body, kept.body);

    // The boards arrive (received before the next tick): the tree is rebuilt at the new instant.
    commit_krx_caps(repo.root(), &[], (NOW_US + hour) * 1_000);
    tick(&mut atlas, repo.root(), &names, NOW_US + 2 * hour);
    let moved = atlas.index();
    assert!(!Arc::ptr_eq(&moved.tree, &quiet.tree));
    assert!(cache.get(&moved, &field).is_none());
    assert!(cache.get(&moved, &market).is_none());
    let rebuilt = build(&moved, &field);
    assert_ne!(rebuilt.snapshot_id, kept.snapshot_id);
    let body: Value = serde_json::from_slice(&rebuilt.body).unwrap();
    assert_eq!(body["data"]["weight_basis"]["rule"], "PIT_CAP");
    cache.put(&moved, field.clone(), Arc::clone(&rebuilt));
    // The bodies of the replaced parts are gone, not only unreachable.
    assert_eq!(cache.len(), 1);
    assert!(Arc::ptr_eq(&cache.get(&moved, &field).unwrap(), &rebuilt));
    // Another parent of the same index is its own entry.
    assert!(cache.get(&moved, &market).is_none());
}

fn output_golden_value(name: &str, value: &Value, root: &Path) {
    assert_reasoned(name, value);
    golden(name, &portable(value, root));
}

/// A 10+ member sector part gets `LEAD`/`LAG` marks with the kernel's cut, and
/// a stored logo is served sandboxed; an absent one is 404.
#[test]
fn a_stored_logo_is_flagged_and_marks_need_ten_ranked_members() {
    use stock_data::relative_strength::standing;
    use stock_host::surface_http::atlas::graph::{MARK_MIN_RANKED, MARK_QUANTILE};
    // The marking rule the model publishes, on eleven members.
    let values: Vec<Option<f64>> = (0..11).map(|i| Some(f64::from(i))).collect();
    let keys: Vec<String> = (0..11).map(|i| format!("{i:02}")).collect();
    let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    let out = standing(&values, &keys, MARK_QUANTILE, MARK_MIN_RANKED);
    assert!(out[10].unwrap().leading, "top one of eleven");
    assert!(out[0].unwrap().lagging, "bottom one of eleven");
    assert_eq!(
        out.iter()
            .flatten()
            .filter(|s| s.leading || s.lagging)
            .count(),
        2
    );

    let repo = Repo::new("logo");
    let db = repo.root().join(atlas::logos::LOGO_DB);
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(
        "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
         INSERT INTO meta VALUES ('schema', 'instrument_logos.v1');
         CREATE TABLE logos (market TEXT NOT NULL, code TEXT NOT NULL, source TEXT NOT NULL, source_url TEXT NOT NULL,
           content_type TEXT NOT NULL, bytes BLOB NOT NULL, sha256 TEXT NOT NULL, fetched_at_us INTEGER NOT NULL,
           PRIMARY KEY (market, code)) WITHOUT ROWID;",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO logos VALUES ('KR', '005930', 'test', 'https://example.invalid/a.png', 'image/png', ?1, 'abc', 1)",
        [b"\x89PNG\r\n\x1a\nfake".to_vec()],
    )
    .unwrap();
    drop(conn);
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let kr = &first.graph_kr.as_ref().unwrap().data;
    assert_eq!(kr["logos"]["status"], "OK");
    assert_eq!(*graph_row(kr, "005930")["logo"], 1);
    assert_eq!(*graph_row(kr, "000660")["logo"], 0);
    let logo = atlas::logos::fetch(repo.root(), "KR", "005930")
        .unwrap()
        .unwrap();
    assert_eq!(logo.content_type, "image/png");
    assert!(
        atlas::logos::fetch(repo.root(), "KR", "000660")
            .unwrap()
            .is_none()
    );
}

/// The contract the desk's highlight relies on (bug #13): a connection is a
/// membership the producer assigned, stated per market in `link_kinds`, and
/// an instrument the producer did not classify connects nothing.
#[test]
fn connections_are_producer_memberships_only() {
    let repo = Repo::new("links");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let kr = &first.map_kr.as_ref().unwrap().data;
    let us = &first.map_us.as_ref().unwrap().data;
    // Same kinds, same order, both markets; KR states what it lacks.
    let kinds = |map: &Value| -> Vec<(String, String)> {
        map["link_kinds"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| {
                (
                    k["kind"].as_str().unwrap().to_string(),
                    k["status"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(
        kinds(kr),
        vec![
            ("SECTOR".into(), "OK".into()),
            ("INDUSTRY".into(), "UNSUPPORTED".into()),
            ("SECTOR_ETF".into(), "OK".into()),
            ("LINKED".into(), "OK".into()),
        ]
    );
    // KR sector ETFs (the producer's own file, `fixtures/refdata/gen_refdata.py`):
    // a stock in one fund joins it, one held by two funds joins neither.
    let fund_code = |map: &Value, code: &str| {
        row(map, code)[5].as_u64().map(|i| {
            map["funds"][i as usize]["code"]
                .as_str()
                .unwrap()
                .to_string()
        })
    };
    assert_eq!(fund_code(kr, "005930").as_deref(), Some("139260"));
    assert_eq!(fund_code(kr, "005380").as_deref(), Some("139290"));
    assert_eq!(fund_code(kr, "000660"), None, "held by two funds");
    assert_eq!(kinds(us).iter().filter(|k| k.1 == "OK").count(), 4);
    // The unclassified KR instrument and the US blank-sector one sit in an
    // UNASSIGNED group that does not connect.
    for (map, code) in [(kr, "088980"), (us, "SPCX"), (us, "TINY")] {
        let sector = row(map, code)[3].as_u64().unwrap() as usize;
        let group = &map["sectors"][sector];
        assert_eq!(group["name_status"], "UNASSIGNED", "{code}");
        assert_eq!(group["connects"], false, "{code}");
    }
    // A named code resolves; a code without a published name stays a code.
    let sector_of = |code: &str| &kr["sectors"][row(kr, code)[3].as_u64().unwrap() as usize];
    assert_eq!(sector_of("005930")["name"], "전기·전자");
    assert_eq!(sector_of("247540")["name"], Value::Null);
    assert_eq!(sector_of("247540")["name_status"], "UNRESOLVED");
    assert_eq!(
        sector_of("035720")["code"],
        "0026",
        "large classification fallback"
    );
    // Refused rows are reported, not placed.
    let defects: Vec<&str> = kr["row_defects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert!(
        defects.contains(&"999999") && defects.contains(&"123450"),
        "{defects:?}"
    );
    assert!(
        kr["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r[0] != "123450" && r[0] != "999999")
    );
    // An unknown cap is null, never zero.
    assert_eq!(row(kr, "042700")[6], Value::Null);
    // A ticker in two funds joins neither; the universe's repeated ticker is one node.
    assert_eq!(
        us["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r[0] == "AAPL")
            .count(),
        1
    );
    assert_eq!(row(us, "AAPL")[5], row(us, "MSFT")[5]);
    // Links: only the active, rostered, https one; the other side resolved by roster.
    let links = kr["links"].as_array().unwrap();
    assert_eq!(links.len(), 2, "{links:?}");
    let good = links
        .iter()
        .find(|l| l["relation_id"] == "005930-NVDA-SEMI_DEMAND")
        .unwrap();
    assert_eq!(good["b"]["market"], "US");
    let orphan = links
        .iter()
        .find(|l| l["relation_id"] == "000660-XYZ")
        .unwrap();
    assert_eq!(orphan["b"]["market"], Value::Null);
    assert_eq!(
        orphan["evidence_url"],
        Value::Null,
        "http evidence is dropped"
    );
    // The US map carries the cross-market link too, the orphan not.
    assert_eq!(us["links"].as_array().unwrap().len(), 1);
    // No score, strength or correlation exists anywhere; the day change is built from the
    // closes (FIX-1021 B6 (a)), so it is no gap any more.
    let text = serde_json::to_string(kr).unwrap();
    for word in ["strength", "score", "correlation", "change_pct"] {
        assert!(!text.contains(word), "{word} in the map");
    }
    let gaps: Vec<&str> = kr["gaps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["field"].as_str().unwrap())
        .collect();
    assert!(!gaps.contains(&"day_change"), "{gaps:?}");
}

/// P-01 "관계 상위 3" (`ui.symbol_quick.v1.relations`, plan/UI.md §19/§21):
/// the first three members of each group exactly as the relations model
/// selects them (cap descending, unknown last, then code) — no cross-group
/// ranking, no score; a group that does not connect carries none, and an
/// instrument off the roster is `null` with the reason.
#[test]
fn the_quick_drawer_takes_the_relations_models_first_three_per_group() {
    let repo = Repo::new("quick");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    tick(&mut atlas, repo.root(), &names, NOW_US);
    let index = atlas.index();
    for (name, market, code) in [
        ("quick_relations_kr_005930", "KR", "005930"),
        ("quick_relations_us_nvda", "US", "nvda"),
    ] {
        let inst = analysis::instrument(Some(market), Some(code)).unwrap();
        let (block, reason, files) = quick::related(&index, &inst);
        assert_eq!(reason, None, "{code}");
        golden(
            name,
            &portable(
                &json!({"data": block, "files": files_json(&files)}),
                repo.root(),
            ),
        );
        let (full, _) = atlas::relations(&index, Some(market), Some(code), Some("2")).unwrap();
        let groups = block["groups"].as_array().unwrap();
        assert_eq!(groups.len(), full["groups"].as_array().unwrap().len());
        for (cut, whole) in groups.iter().zip(full["groups"].as_array().unwrap()) {
            let members = whole["members"].as_array().unwrap();
            let want: Vec<&Value> = members.iter().take(quick::RELATED_PER_GROUP).collect();
            let got: Vec<&Value> = cut["top"].as_array().unwrap().iter().collect();
            assert_eq!(got, want, "{code} {}", whole["kind"]);
            assert_eq!(cut["peer_count"], whole["peer_count"]);
        }
        let text = serde_json::to_string(&block).unwrap();
        for word in ["strength", "score", "correlation", "rank"] {
            assert!(!text.contains(word), "{word} in P-01 relations");
        }
    }
    // An unclassified instrument is placed but connects nothing.
    let spcx = analysis::instrument(Some("US"), Some("SPCX")).unwrap();
    let (block, reason, _) = quick::related(&index, &spcx);
    assert_eq!(reason, None);
    assert_eq!(block["groups"][0]["connects"], false);
    assert_eq!(block["groups"][0]["top"], json!([]));
    // Off the roster: null + the reason, never an empty list that reads "no relations".
    let absent = analysis::instrument(Some("KR"), Some("000001")).unwrap();
    let (block, reason, _) = quick::related(&index, &absent);
    assert_eq!(block, Value::Null);
    assert!(reason.unwrap().contains("000001"));
}

#[test]
fn what_the_bot_knows_is_the_lake_and_the_deployment() {
    let repo = Repo::new("bot");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let kr = &first.map_kr.as_ref().unwrap().data;
    // 005930 000660 042700 247540 005380 000270 (KOSPI is no map node).
    assert_eq!(kr["bot"]["lake"]["nodes_with_bars"], 6);
    assert_eq!(kr["bot"]["bound_count"], 1);
    assert_eq!(kr["bot"]["runtime_source"]["status"], "NOT_READY");
    let state = row(kr, "005930")[10].as_u64().unwrap() as usize;
    assert_eq!(kr["bot_states"][state]["bound"], true);
    assert_eq!(row(kr, "000660")[10], Value::Null);
    let index = atlas.index();
    let (samsung, _) = atlas::relations(&index, Some("KR"), Some("005930"), None).unwrap();
    // What the lake holds (its 2026-09-25 row included — relative strength,
    // not coverage, waits until a row is knowable).
    let first_session = sessions()[0].format("%Y-%m-%d").to_string();
    assert_eq!(
        samsung["bot"]["lake"],
        json!({"status": "OK", "first_date": first_session, "last_date": "2026-09-25", "sessions": SESSIONS + 1, "blank_reason": null})
    );
    assert_eq!(samsung["bot"]["runtime"]["bound"], true);
    assert_eq!(samsung["depth"], 1);
    assert!(
        samsung["groups"][0]["members"]
            .as_array()
            .unwrap()
            .is_empty(),
        "depth 1 lists no members"
    );
    let (kakao, _) = atlas::relations(&index, Some("KR"), Some("035720"), Some("1")).unwrap();
    assert_eq!(kakao["bot"]["lake"]["status"], "NO_BARS");
    assert_eq!(kakao["bot"]["runtime"]["bound"], false);
    // Refusals.
    assert!(matches!(
        atlas::relations(&index, Some("JP"), Some("1"), None),
        Err(Refused::Invalid("INVALID_MARKET", _))
    ));
    assert!(matches!(
        atlas::relations(&index, Some("KR"), Some("005930"), Some("3")),
        Err(Refused::Invalid("INVALID_DEPTH", _))
    ));
    assert!(matches!(
        atlas::relations(&index, Some("KR"), None, None),
        Err(Refused::Invalid("INVALID_CODE", _))
    ));
    assert!(matches!(
        atlas::relations(&index, Some("KR"), Some("NVDA"), None),
        Err(Refused::NotFound(_))
    ));
}

#[test]
fn a_quiet_tick_publishes_nothing_and_a_changed_source_republishes_its_market_only() {
    let repo = Repo::new("quiet");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let _ = tick(&mut atlas, repo.root(), &names, NOW_US);
    let quiet = tick(&mut atlas, repo.root(), &names, NOW_US + 1_000_000);
    assert!(quiet.map_kr.is_none() && quiet.map_us.is_none());
    assert!(quiet.knowledge.is_none() && quiet.library.is_none());
    assert!(quiet.sectors.is_none());
    // A new value master (another length): only the KR map moves.
    let path = repo.root().join("data/state/kis_value_master.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    doc["rows"]["042700"][2] = json!(300000);
    std::fs::write(&path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();
    let moved = tick(&mut atlas, repo.root(), &names, NOW_US + 2_000_000);
    let kr = moved.map_kr.expect("the KR map republishes");
    assert!(moved.map_us.is_none());
    assert_eq!(row(&kr.data, "042700")[6], 300000);
    // A missing master is NOT_READY with the reason, not an empty READY map.
    std::fs::remove_file(repo.root().join("data/state/kis_sector_master.json")).unwrap();
    let gone = tick(&mut atlas, repo.root(), &names, NOW_US + 3_000_000);
    let kr = gone.map_kr.expect("the KR map republishes");
    assert_eq!(kr.data["status"], "NOT_READY");
    assert!(
        kr.data["blank_reason"]
            .as_str()
            .unwrap()
            .contains("kis_sector_master.json")
    );
    assert_eq!(kr.data["link_kinds"][0]["status"], "NOT_READY");
}

#[test]
fn the_library_and_knowledge_keep_broken_records_apart() {
    let repo = Repo::new("library");
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);
    let knowledge = &first.knowledge.as_ref().unwrap().data;
    assert_eq!(knowledge["total"], 2);
    assert_eq!(knowledge["broken"].as_array().unwrap().len(), 1);
    assert_eq!(
        knowledge["items"][0]["kind"], "STRATEGY_NOTE",
        "newest first"
    );
    assert_eq!(knowledge["items"][1]["name"], "삼성전자");
    let library = &first.library.as_ref().unwrap().data;
    assert_eq!(library["count"], 2);
    assert_eq!(
        library["inbox"]["pending"], 1,
        "one PDF; the processed directory and dot-files are not counted"
    );
    assert_eq!(library["broken"][0]["file"], "broken.json");
    let text = serde_json::to_string(library).unwrap();
    assert!(
        !text.contains("원문 발췌"),
        "the text excerpt is not carried"
    );
}

/// The status of a GET with one extra header.
async fn status_with(addr: SocketAddr, path: &str, (name, value): (&str, &str)) -> u16 {
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\n{name}: {value}\r\nConnection: close\r\n\r\n"
    );
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    String::from_utf8_lossy(&raw)
        .split(' ')
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

async fn get(addr: SocketAddr, path: &str) -> (u16, Value) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut raw = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut raw))
        .await
        .expect("response within 10 s")
        .unwrap();
    let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let mut body = raw[split + 4..].to_vec();
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        let mut data = &body[..];
        loop {
            let end = data.windows(2).position(|w| w == b"\r\n").unwrap();
            let size = usize::from_str_radix(std::str::from_utf8(&data[..end]).unwrap().trim(), 16)
                .unwrap();
            data = &data[end + 2..];
            if size == 0 {
                break;
            }
            out.extend_from_slice(&data[..size]);
            data = &data[size + 2..];
        }
        body = out;
    }
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_routes_serve_the_atlas() {
    let repo = Repo::new("http");
    let running = start(ServeConfig {
        bind: parse_bind("127.0.0.1:0").unwrap(),
        repo_root: repo.root().to_path_buf(),
        assets: repo.root().join("dist"),
        poll: Duration::from_millis(100),
        runtime: runtime_config(repo.root()),
    })
    .await
    .unwrap();
    let addr = running.addr;
    for market in ["KR", "US"] {
        let (status, body) = get(addr, &format!("/api/v1/atlas/map?market={market}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["schema"], "ui.market_map.v1");
        assert_eq!(body["data"]["market"], market);
    }
    let (status, _) = get(addr, "/api/v1/atlas/map?market=JP").await;
    assert_eq!(status, 422);
    let (status, body) = get(
        addr,
        "/api/v1/atlas/relations?market=KR&code=005930&depth=2",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["schema"], "ui.relationship_graph.v1");
    assert_eq!(body["data"]["center"]["name"], "삼성전자");
    let (status, _) = get(addr, "/api/v1/atlas/relations?market=KR&code=000000").await;
    assert_eq!(status, 404);
    let (status, body) = get(addr, "/api/v1/atlas/sectors").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.sector_tree.v1"))
    );
    let (status, body) = get(
        addr,
        "/api/v1/atlas/field?market=US&id=US%3ATechnology%7CSemiconductors&limit=5",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["schema"], "ui.field_members.v1");
    assert_eq!(body["data"]["members"][0]["code"], "NVDA");
    let (status, _) = get(addr, "/api/v1/atlas/field?market=KR&id=KR%3ANOPE").await;
    assert_eq!(status, 404);
    let (status, _) = get(addr, "/api/v1/atlas/field?market=KR&id=KR%3AELEC&limit=500").await;
    assert_eq!(status, 422);
    let (status, body) = get(
        addr,
        "/api/v1/atlas/rotation?market=KR&parent=FIELD%3AKR%3AELEC&days=40",
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(body["schema"], "ui.rs_rotation.v1");
    assert_eq!(body["data"]["parent"]["id"], "KR:ELEC");
    // The same request again (the default `limit` spelled out) is the kept body, not a rebuild,
    // and its ETag answers 304.
    let path = "/api/v1/atlas/rotation?market=KR&parent=FIELD%3AKR%3AELEC&days=40&limit=30";
    let (status, again) = get(addr, path).await;
    assert_eq!(status, 200);
    assert_eq!(again["generated_at"], body["generated_at"]);
    assert_eq!(again["snapshot_id"], body["snapshot_id"]);
    let tag = format!("W/\"{}\"", body["snapshot_id"].as_str().unwrap());
    assert_eq!(status_with(addr, path, ("If-None-Match", &tag)).await, 304);
    let (status, _) = get(
        addr,
        "/api/v1/atlas/rotation?market=KR&parent=SECTOR%3ANOPE",
    )
    .await;
    assert_eq!(status, 404);
    let (status, _) = get(addr, "/api/v1/atlas/rotation?market=KR&days=500").await;
    assert_eq!(status, 422);
    for market in ["KR", "US"] {
        let (status, body) = get(addr, &format!("/api/v1/atlas/graph?market={market}")).await;
        assert_eq!(status, 200);
        assert_eq!(body["schema"], "ui.sector_graph.v1");
        assert_eq!(body["data"]["market"], market);
    }
    let (status, _) = get(addr, "/api/v1/atlas/graph?market=JP").await;
    assert_eq!(status, 422);
    let (status, body) = get(addr, "/api/v1/atlas/logo?market=KR&code=005930").await;
    assert_eq!(
        (status, body["error_code"].as_str()),
        (404, Some("LOGO_NOT_FOUND"))
    );
    let (status, _) = get(addr, "/api/v1/atlas/logo?market=KR&code=..%2Fx").await;
    assert_eq!(status, 422);
    let (status, body) = get(addr, "/api/v1/atlas/knowledge").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.knowledge.v1"))
    );
    let (status, body) = get(addr, "/api/v1/atlas/library").await;
    assert_eq!(
        (status, body["schema"].as_str()),
        (200, Some("ui.report_library.v1"))
    );
    running.stop().await.unwrap();
}

/// Size and time of the atlas over a real repository, read only:
/// `STOCK_ATLAS_REAL_ROOT=<repo> cargo test -p stock-host --test surface_atlas -- --ignored --nocapture`.
#[test]
#[ignore = "reads a real repository named by STOCK_ATLAS_REAL_ROOT"]
fn measure_a_real_repository() {
    use stock_host::surface_http::envelope::{Effort, MAX_BODY_BYTES, Published};
    let Some(root) = std::env::var_os("STOCK_ATLAS_REAL_ROOT").map(PathBuf::from) else {
        return;
    };
    // This process's working set (Windows `tasklist`, KB) — where the memory goes, step by step.
    let ws = |step: &str| {
        let pid = std::process::id().to_string();
        let out = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let kb: String = out
            .rsplit(",\"")
            .next()
            .unwrap_or_default()
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        println!("working set {step}: {kb} KB");
    };
    ws("start");
    let names = names(&root);
    ws("after names");
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    for market in ["KR", "US"] {
        let started = std::time::Instant::now();
        let snap = stock_analysis::read::UniverseCache::global()
            .snapshot(&lake, market)
            .unwrap();
        println!(
            "stage-1 snapshot {market}: {} instruments in {:?}",
            snap.as_ref().map_or(0, |s| s.len()),
            started.elapsed()
        );
        ws(&format!("after stage-1 snapshot {market}"));
    }
    let mut atlas = Atlas::new(&root);
    // The wall clock: which lake rows are knowable is decided against it.
    let now_us = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap();
    let read = RuntimeRead::poll(&RuntimeConfig::default(), now_us);
    let started = std::time::Instant::now();
    let out = atlas.tick(now_us, &read, &names);
    let elapsed = started.elapsed();
    ws("after first atlas tick (tree + graph facts + models)");
    for (name, output) in [
        ("map_kr", &out.map_kr),
        ("map_us", &out.map_us),
        ("knowledge", &out.knowledge),
        ("library", &out.library),
        ("sectors", &out.sectors),
        ("graph_kr", &out.graph_kr),
        ("graph_us", &out.graph_us),
    ] {
        let output = output.as_ref().unwrap();
        let built = std::time::Instant::now();
        let published = Published::build(
            "x",
            &output.data,
            &output.files,
            NOW_US,
            String::new(),
            Effort::Published,
        );
        println!(
            "{name}: rows {} · body {} B · br {} B · gzip {} B · at cap {} · serialize+compress {:?}",
            output.data["rows"].as_array().map_or(0, Vec::len),
            published.body.len(),
            published.encoded().br.as_ref().map_or(0, |b| b.len()),
            published.encoded().gzip.as_ref().map_or(0, |b| b.len()),
            published.body.len() >= MAX_BODY_BYTES - 4096,
            built.elapsed(),
        );
    }
    ws("after publishing every atlas model (br + gzip)");
    // The graph facts alone (standing, weights, spans, layout) over the built tree.
    let index = atlas.index();
    let started = std::time::Instant::now();
    let facts = atlas::graph::build(&atlas::graph::FactInputs {
        tree: &index.tree,
        kr: &index.kr,
        us: &index.us,
        analysis: [
            (index.analysis[0].clone(), None),
            (index.analysis[1].clone(), None),
        ],
    });
    println!(
        "graph facts rebuild {:?} · KR clusters {} · US clusters {} · KR 52w {} · US 52w {}",
        started.elapsed(),
        facts.market("KR").map_or(0, |f| f.clusters.len()),
        facts.market("US").map_or(0, |f| f.clusters.len()),
        facts.market("KR").map_or(0, |f| f.positions.len()),
        facts.market("US").map_or(0, |f| f.positions.len()),
    );
    for market in ["KR", "US"] {
        let started = std::time::Instant::now();
        let data = atlas::graph::model(&index, market, &index.logos, index.logos_blank.as_deref());
        let rows = data["rows"].as_array().map_or(0, Vec::len);
        let with = |name: &str| {
            let col = atlas::graph::COLUMNS
                .iter()
                .position(|c| *c == name)
                .unwrap();
            data["rows"].as_array().map_or(0, |r| {
                r.iter()
                    .filter(|r| !r[col].is_null() && r[col] != 0)
                    .count()
            })
        };
        println!(
            "graph {market} model {:?} · rows {rows} · ret20 {} · ret60 {} · pct20 {} · marked {} · w52 {} · spans {} · logos {} · edges {} · field_edges {}",
            started.elapsed(),
            with("ret_20"),
            with("ret_60"),
            with("pct_20"),
            with("marks"),
            with("w52"),
            with("spans"),
            with("logo"),
            data["edges"].as_array().map_or(0, Vec::len),
            data["field_edges"].as_array().map_or(0, Vec::len),
        );
        // Bytes per column (what the 1 MB envelope cap spends on).
        let columns = data["columns"].as_array().cloned().unwrap_or_default();
        let mut sizes: Vec<(String, usize)> = columns
            .iter()
            .enumerate()
            .map(|(c, name)| {
                let bytes = data["rows"].as_array().map_or(0, |rows| {
                    rows.iter().map(|r| r[c].to_string().len() + 1).sum()
                });
                (name.as_str().unwrap_or_default().to_string(), bytes)
            })
            .collect();
        sizes.sort_by_key(|s| std::cmp::Reverse(s.1));
        let rest: usize = [
            "sectors",
            "clusters",
            "fields",
            "reasons",
            "field_edges",
            "edges",
            "edge_kinds",
            "rules",
        ]
        .iter()
        .map(|k| data[*k].to_string().len())
        .sum();
        println!(
            "graph {market} column bytes {sizes:?} · non-row blocks {rest} B · whole {} B",
            data.to_string().len()
        );
    }
    let started = std::time::Instant::now();
    let (relations, _) =
        atlas::relations(&atlas.index(), Some("KR"), Some("005930"), Some("2")).unwrap();
    println!(
        "first tick {elapsed:?} · relations 005930 depth 2 {:?} · {} B",
        started.elapsed(),
        relations.to_string().len()
    );
    let index = atlas.index();
    for (market, code) in [("KR", "005930"), ("US", "NVDA")] {
        let (one, _) = atlas::relations(&index, Some(market), Some(code), Some("1")).unwrap();
        let (two, _) = atlas::relations(&index, Some(market), Some(code), Some("2")).unwrap();
        println!(
            "{market} {code}: depth 1 {} B · depth 2 {} B · rs {}",
            one.to_string().len(),
            two.to_string().len(),
            one["rs"]
        );
        let field = one["path"]["field"]["id"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if let Ok((page, _)) = atlas::field_members(&index, Some(market), Some(&field), None, None)
        {
            println!(
                "field {field}: page {} B · total {}",
                page.to_string().len(),
                page["total"]
            );
        }
    }
    if let Some(sectors) = &out.sectors {
        let d = &sectors.data;
        println!(
            "tree: fields {} · edges {} · defects {} · KR {} · US {}",
            d["fields"].as_array().map_or(0, Vec::len),
            d["field_edges"].as_array().map_or(0, Vec::len),
            d["defects"].as_array().map_or(0, Vec::len),
            d["markets"][0]["counts"],
            d["markets"][1]["counts"],
        );
        for m in d["markets"].as_array().into_iter().flatten() {
            println!(
                "{} as_of {} · windows {} · SECTOR_RS.MAP rows {} ({})",
                m["market"],
                m["as_of"],
                m["windows"],
                m["sector_rs_map"]["rows"].as_array().map_or(0, Vec::len),
                m["sector_rs_map"]["blank_reason"]
            );
        }
        for defect in d["defects"].as_array().into_iter().flatten() {
            println!("defect {defect}");
        }
    }
}

/// The runner's sector cross-section (`runtime.sqlite` generation 17) is
/// projected as the runner published it: a graph carries its market's
/// section with the basis session and the computation instant, the tree both
/// markets', an instrument its row read as the grade reads it, a NO_MAP
/// section the runner's own why — and the desk's relative strength keeps
/// saying it is the desk's.
#[test]
fn the_runner_sector_section_is_projected_as_published() {
    use stock_data::sector_rs::{SectorMemberReturn, SectorRsLookup, SectorRsParams};
    use stock_domain::sqlite::{self, WriterId};
    use stock_strategy::runner_facts::{
        RUNNER_SECTOR_RS_SCHEMA, RunnerSectorRsDoc, SectionBasis, SectionParams, SectionStatus,
        SectorRow, member_rows,
    };

    let repo = Repo::new("runner-sector");
    let state = repo.root().join("deploy").join("state");
    std::fs::create_dir_all(&state).unwrap();
    let members = vec![
        SectorMemberReturn::new("KR:005930", "전기·전자", 4.0e14, 6.0),
        SectorMemberReturn::new("KR:000660", "전기·전자", 1.2e14, 9.5),
        SectorMemberReturn::new("KR:009150", "전기·전자", 1.5e13, 2.0),
        SectorMemberReturn::new("KR:005380", "운송장비", 5.0e13, -1.5),
        SectorMemberReturn::new("KR:000270", "운송장비", 4.0e13, 0.5),
        SectorMemberReturn::new("KR:012330", "운송장비", 2.0e13, -3.0),
    ];
    let lookup = SectorRsLookup::new(&members, SectorRsParams::default());
    // 2026-09-25 15:30 KST, computed an hour later, published a minute after.
    let as_of = 1_790_317_800_000_000_000_i64;
    let kr = RunnerSectorRsDoc {
        schema: RUNNER_SECTOR_RS_SCHEMA.to_owned(),
        market: "KR".to_owned(),
        status: SectionStatus::Built,
        basis: SectionBasis::BenchmarkSession,
        why: None,
        as_of_ns: as_of,
        computed_at_ns: as_of + 3_600_000_000_000,
        published_at_ns: as_of + 3_660_000_000_000,
        params: SectionParams::of(SectorRsParams::default(), 21),
        universe: 8,
        with_bar: 7,
        members: members.len(),
        left_out: 1,
        sectors: lookup
            .sector_signals()
            .iter()
            .map(|signal| SectorRow::of(signal, members.len(), false))
            .collect(),
    };
    let why = "섹터 소속 스냅샷 없음(이 시각에 알 수 있는 분류 없음)";
    let us = RunnerSectorRsDoc {
        market: "US".to_owned(),
        status: SectionStatus::NoMap,
        basis: SectionBasis::GradeLastHeld,
        why: Some(why.to_owned()),
        universe: 4,
        with_bar: 3,
        members: 0,
        left_out: 0,
        sectors: Vec::new(),
        ..kr.clone()
    };
    kr.validate().unwrap();
    us.validate().unwrap();
    let rows = member_rows(
        &members,
        &BTreeMap::from([("KR:035720".to_owned(), "시총 없음")]),
    );
    {
        let mut writer = sqlite::open_with_wal(
            &state.join("runtime.sqlite"),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .unwrap();
        writer
            .write_transaction(|tx| {
                for doc in [&kr, &us] {
                    let status = serde_json::to_value(doc.status).unwrap();
                    tx.execute(
                        "INSERT INTO runner_sector_rs
                           (market, status, as_of_ns, computed_at_ns, published_at_ns, map_json)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        rusqlite::params![
                            doc.market,
                            status.as_str().unwrap(),
                            doc.as_of_ns,
                            doc.computed_at_ns,
                            doc.published_at_ns,
                            serde_json::to_string(doc).unwrap(),
                        ],
                    )?;
                }
                for row in &rows {
                    tx.execute(
                        "INSERT INTO runner_sector_member
                           (market, instrument_id, sector, return_pct, market_cap, left_out)
                         VALUES ('KR', ?1, ?2, ?3, ?4, ?5)",
                        rusqlite::params![
                            row.instrument_id,
                            row.sector,
                            row.return_pct,
                            row.market_cap,
                            row.left_out,
                        ],
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }
    let names = names(repo.root());
    let mut atlas = Atlas::new(repo.root());
    let first = tick(&mut atlas, repo.root(), &names, NOW_US);

    let graph_kr = &first.graph_kr.as_ref().unwrap().data;
    assert!(
        graph_kr["rs_desk"]
            .as_str()
            .unwrap()
            .contains("러너는 읽지 않음")
    );
    let section = &graph_kr["rs_runner"];
    assert_eq!(section["status"], "READY", "{section}");
    assert_eq!(section["used"], true);
    assert_eq!(section["section"], "BUILT");
    assert_eq!(section["basis"], "BENCHMARK_SESSION");
    assert_eq!(section["as_of"], "2026-09-25", "the basis session");
    assert!(
        section["computed_at"]
            .as_str()
            .unwrap()
            .starts_with("2026-09-25T07:30:00")
    );
    assert!(
        section["published_at"]
            .as_str()
            .unwrap()
            .starts_with("2026-09-25T07:31:00")
    );
    assert_eq!(
        (
            &section["universe"],
            &section["with_bar"],
            &section["members"],
            &section["left_out"]
        ),
        (&json!(8), &json!(7), &json!(6), &json!(1))
    );
    assert_eq!(section["horizon_sessions"], 21);
    assert_eq!(
        section["sectors"],
        serde_json::to_value(&kr.sectors).unwrap(),
        "every ranked sector as published"
    );
    let graph_us = &first.graph_us.as_ref().unwrap().data;
    assert_eq!(graph_us["rs_runner"]["status"], "READY");
    assert_eq!(graph_us["rs_runner"]["section"], "NO_MAP");
    assert_eq!(graph_us["rs_runner"]["basis"], "GRADE_LAST_HELD");
    assert_eq!(graph_us["rs_runner"]["why"], why, "the runner's own why");
    assert_eq!(graph_us["rs_runner"]["sectors"], json!([]));
    let tree = &first.sectors.as_ref().unwrap().data;
    assert_eq!(tree["rs_runner_by_market"]["KR"]["section"], "BUILT");
    assert_eq!(tree["rs_runner_by_market"]["US"]["section"], "NO_MAP");

    // An instrument: the sector the runner matched it to, read as the grade reads it.
    let index = atlas.index();
    let (samsung, _) = atlas::relations(&index, Some("KR"), Some("005930"), Some("1")).unwrap();
    let runner = &samsung["rs"]["runner"];
    let grade = kr.reading("전기·전자").unwrap();
    let stock_strategy::candidate_grade::SectorReading::Rated {
        rank, n_sectors, ..
    } = &grade
    else {
        panic!("a ranked sector: {grade:?}");
    };
    assert_eq!(runner["status"], "READY", "{runner}");
    assert_eq!(runner["sector"], "전기·전자");
    assert_eq!(runner["reading"]["state"], "RATED");
    assert_eq!(runner["reading"]["rank"], *rank);
    assert_eq!(runner["reading"]["n_sectors"], *n_sectors);
    assert_eq!(runner["as_of"], "2026-09-25");
    assert!(
        samsung["rs"]["desk"]
            .as_str()
            .unwrap()
            .contains("데스크 관측")
    );
    // A NO_MAP market: no reading, the runner's why.
    let (nvda, _) = atlas::relations(&index, Some("US"), Some("NVDA"), Some("1")).unwrap();
    assert_eq!(nvda["rs"]["runner"]["status"], "READY");
    assert!(nvda["rs"]["runner"]["reading"].is_null());
    assert_eq!(nvda["rs"]["runner"]["blank_reason"], why);
}
