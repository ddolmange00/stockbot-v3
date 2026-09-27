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
const LAYOUT: [(&str, &str); 12] = [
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
        commit_bars(&root);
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

fn daily(market: &str, instrument: &str, date: NaiveDate, open_hour_utc: u32) -> BarRow {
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
        open: 100,
        high: 110,
        low: 90,
        close: 105,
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

/// KR: 005930 on three September sessions and one in August; US: NVDA on two.
fn commit_bars(root: &Path) {
    let lake = root.join("data").join(LAKE_CANONICAL);
    let day = |d: &str| NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap();
    let units: [(MarketId, &str, Vec<BarRow>); 3] = [
        (
            MarketId::Kr,
            "2026-08-31",
            vec![daily("KR", "005930", day("2026-08-31"), 0)],
        ),
        (
            MarketId::Kr,
            "2026-09-22",
            vec![
                daily("KR", "005930", day("2026-09-22"), 0),
                daily("KR", "005930", day("2026-09-23"), 0),
                daily("KR", "005930", day("2026-09-24"), 0),
                daily("KR", "000660", day("2026-09-24"), 0),
            ],
        ),
        (
            MarketId::Us,
            "2026-09-23",
            vec![
                daily("US", "NVDA", day("2026-09-23"), 13),
                daily("US", "NVDA", day("2026-09-24"), 13),
            ],
        ),
    ];
    for (market, date, rows) in units {
        let domain = bars_partition(market, Timeframe::D1, date).unwrap();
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

fn output_golden(name: &str, output: &ModelOutput, root: &Path) {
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
    let index = atlas.index();
    for (name, market, code, depth) in [
        ("relations_kr_005930", "KR", "005930", "2"),
        ("relations_us_nvda", "US", "nvda", "2"),
        ("relations_kr_088980", "KR", "088980", "1"),
    ] {
        let (data, files) =
            atlas::relations(&index, Some(market), Some(code), Some(depth)).unwrap();
        golden(
            name,
            &portable(
                &json!({"data": data, "files": files_json(&files)}),
                repo.root(),
            ),
        );
    }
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
    // No score, strength or day change exists anywhere; the gaps say so.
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
    assert!(gaps.contains(&"day_change") && gaps.contains(&"business_relations"));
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
    assert_eq!(kr["bot"]["lake"]["nodes_with_bars"], 2);
    assert_eq!(kr["bot"]["bound_count"], 1);
    assert_eq!(kr["bot"]["runtime_source"]["status"], "NOT_READY");
    let state = row(kr, "005930")[10].as_u64().unwrap() as usize;
    assert_eq!(kr["bot_states"][state]["bound"], true);
    assert_eq!(row(kr, "000660")[10], Value::Null);
    let index = atlas.index();
    let (samsung, _) = atlas::relations(&index, Some("KR"), Some("005930"), None).unwrap();
    assert_eq!(
        samsung["bot"]["lake"],
        json!({"status": "OK", "first_date": "2026-08-31", "last_date": "2026-09-24", "sessions": 4, "blank_reason": null})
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
    let names = names(&root);
    let mut atlas = Atlas::new(&root);
    let read = RuntimeRead::poll(&RuntimeConfig::default(), NOW_US);
    let started = std::time::Instant::now();
    let out = atlas.tick(NOW_US, &read, &names);
    let elapsed = started.elapsed();
    for (name, output) in [
        ("map_kr", &out.map_kr),
        ("map_us", &out.map_us),
        ("knowledge", &out.knowledge),
        ("library", &out.library),
    ] {
        let output = output.as_ref().unwrap();
        let published = Published::build(
            "x",
            &output.data,
            &output.files,
            NOW_US,
            String::new(),
            Effort::Published,
        );
        println!(
            "{name}: rows {} · body {} B · br {} B · gzip {} B · at cap {}",
            output.data["rows"].as_array().map_or(0, Vec::len),
            published.body.len(),
            published.encoded.br.as_ref().map_or(0, |b| b.len()),
            published.encoded.gzip.as_ref().map_or(0, |b| b.len()),
            published.body.len() >= MAX_BODY_BYTES - 4096,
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
}
