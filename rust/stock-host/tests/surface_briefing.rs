//! `plan/UI.md` §15 briefing read models over the legacy importer: Python
//! parity for the rules they port, goldens over the synthetic stage-1 sources
//! (`tests/fixtures/legacy/gen_stage1_sources.py`), and the cases §15 names —
//! unknown, damaged, stale and empty inputs, the top-5 rule, the two-date
//! comparisons, the report cap, the facts page and the alert occurrence ids.
//!
//! `python_expected.json` `stage1` was produced by `gen_python_expected.py`
//! calling the real Python readers on the same `sources/` (both generators are
//! frozen since the Python dashboard was deleted, STR-25). Goldens live in
//! `tests/fixtures/legacy/golden/`; set `STOCK_HOST_UPDATE_GOLDEN=1` to
//! rewrite them, then review the diff by eye.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use legacy_repo::{FixedProcess, LegacyRepo, fixtures, now_a, now_b};
use serde_json::{Value, json};
use stock_host::legacy_import::ledger;
use stock_host::legacy_import::py::{kst_date, parse_iso_text, rfc3339_micros};
use stock_host::legacy_import::reports::{self, ReadError};
use stock_host::legacy_import::{Importer, SourceId};
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::hub::Hub;
use stock_host::surface_http::materializer::{Materializer, ProcessFacts, now_us};
use stock_host::surface_http::models::{self, Context, ModelOutput};
use stock_host::surface_http::session_briefs::{self, SessionBriefs};
use stock_host::surface_http::system_ext::{self, SystemReader};

fn python() -> Value {
    let text = std::fs::read_to_string(fixtures().join("python_expected.json")).unwrap();
    let mut value: Value = serde_json::from_str(&text).unwrap();
    value["stage1"].take()
}

fn at(text: &str) -> i64 {
    parse_iso_text(text).unwrap()
}

fn imported_at(repo: &LegacyRepo, now: i64) -> Importer {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now);
    importer
}

/// Every §15 model of one tick.
struct Built {
    briefing: ModelOutput,
    sector_flow: ModelOutput,
    calendar: ModelOutput,
    events: ModelOutput,
    automation: ModelOutput,
    top5: ModelOutput,
    full: ModelOutput,
    index: ModelOutput,
}

/// The runner's KR interest the calendar shows earnings for: every symbol of the fixture's
/// `kr_earnings.by_symbol` (the materializer reads it from the runner's statements).
fn kr_interest() -> Vec<String> {
    ["005930", "000660", "035720"].map(String::from).to_vec()
}

fn build(importer: &Importer, now: i64) -> Built {
    let ctx = Context::new(importer, &FixedProcess::gone(), now);
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let mut briefing_out = briefing::briefing(&view);
    session_briefs::apply(
        &mut briefing_out,
        &SessionBriefs::read(importer.root()),
        now,
    );
    Built {
        briefing: briefing_out,
        sector_flow: briefing::sector_flow(&view),
        calendar: briefing::calendar(&view, &kr_interest()),
        events: briefing::event_radar(&view),
        automation: briefing::automation(&view),
        top5: briefing::candidates(&view, Some(briefing::TOP_CANDIDATES)),
        full: briefing::candidates(&view, None),
        index: briefing::report_index(&view),
    }
}

/// A materializer over `repo` that nothing serves (the ticks are driven by the test).
fn materializer(repo: &LegacyRepo) -> Materializer {
    Materializer::new(
        repo.root(),
        Arc::new(Hub::default()),
        ProcessFacts {
            bind: "127.0.0.1:0".to_string(),
            started_at_us: now_a(),
            poll: Duration::from_secs(1),
            assets: repo.root().join("dist"),
            runtime: Default::default(),
        },
    )
}

fn files_json(files: &[SourceFile]) -> Value {
    Value::Array(
        files
            .iter()
            .map(|file| {
                json!({
                    "name": file.name, "path": file.path,
                    "status": file.status.code(), "blank_reason": file.blank_reason,
                })
            })
            .collect(),
    )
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

fn model_golden(name: &str, output: &ModelOutput) {
    golden(
        name,
        &json!({"data": output.data, "files": files_json(&output.files)}),
    );
}

fn reason(value: &Value) -> &str {
    value["blank_reason"].as_str().unwrap_or("")
}

/// SB-52: every `null` a model publishes carries its reason.
fn reasoned(name: &str, data: &Value) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
}

// ------------------------------------------------------------ Python parity

#[test]
fn scan_freshness_matches_python_case_by_case() {
    let cases = python()["scan_freshness"].as_array().unwrap().clone();
    assert!(cases.len() >= 10);
    for case in cases {
        let now = at(case["now"].as_str().unwrap());
        let asof = (!case["asof"].is_null()).then(|| case["asof"].clone());
        let age = briefing::age_minutes(asof.as_ref(), now);
        assert_eq!(json!(age), case["age_minutes"], "age {}", case["asof"]);
        assert_eq!(
            briefing::scan_freshness(age),
            case["freshness"],
            "freshness {}",
            case["asof"]
        );
    }
}

#[test]
/// Was `re_evaluated_freshness_and_expiry_match_python_at_both_clocks`: its only Python pin left
/// was `sector_flows.freshness` (`python_expected.json` `section_freshness`), retired below.
fn re_evaluated_freshness_and_expiry_at_both_clocks() {
    let repo = LegacyRepo::full("s1-freshness");
    for (tag, now) in [("A", now_a()), ("B", now_b())] {
        let built = build(&imported_at(&repo, now), now);
        let flow = &built.sector_flow.data;
        // Not the Python pin for `sector_flows`: the retired Python reference re-evaluated it from
        // the age of `asof`. The contract is Rust's now (sector_flow is a live projection) — the
        // same verdict as the section's health (`data_date` against the completed session), so
        // it never reads `fresh` beside `STALE`. The fixture's section is STALE at both clocks.
        assert_eq!(flow["sector_flows"]["state"]["health"], "STALE", "{tag}");
        assert_eq!(flow["sector_flows"]["freshness"], "stale", "{tag}");
        // The retired scan's KR sector RS is no block any more (FIX-1021 B6).
        assert!(flow.get("kr_rs").is_none(), "{tag}");
    }
}

#[test]
fn automation_counts_match_the_python_readers() {
    let expected = python();
    let repo = LegacyRepo::full("s1-automation");
    let importer = imported_at(&repo, now_a());
    let built = build(&importer, now_a());
    let kr = &built.automation.data["markets"]["KR"];
    // The KR holdings and lanes were the retired Python runner's export (`positions`/`auto`):
    // no cells at all (FIX-1021 B6) — the runner's own summary is `ui.runtime_auto.v1`.
    for key in [
        "holding_count",
        "waiting_count",
        "lane_counts",
        "lane_status",
    ] {
        assert!(kr.get(key).is_none(), "{key}");
    }
    assert_eq!(kr["as_of_basis"], "EXPORT_CUTOFF");
    assert_eq!(kr["as_of"], "2026-09-23T03:00:00.250000Z");
    let partitions = &expected["partitions"];
    let today = &partitions["kr_trade_events/trade_events-2026-09-23.jsonl"];
    assert_eq!(kr["today_fill_count"], today["fills"]);
    assert_eq!(kr["fill_partition_date"], "2026-09-23");
    assert!(reason(kr).contains("체결 원장 2행 판독 불가"));
    for (name, python) in partitions.as_object().unwrap() {
        let bytes = std::fs::read(fixtures().join("sources").join(name)).unwrap();
        let events = ledger::parse_trade_events(&bytes).unwrap();
        assert_eq!(
            json!({"rows": events.rows, "fills": events.fills, "malformed": events.malformed, "error": null}),
            *python,
            "{name}"
        );
    }
    let us = &built.automation.data["markets"]["US"];
    let book = &expected["us_book"];
    assert_eq!(book["book_status"], "LOADED");
    assert_eq!(us["waiting_count"], book["pending"]);
    assert_eq!(us["lane_counts"], book["band_states"]);
    for band in book["band_states"].as_object().unwrap().keys() {
        let lane = &us["lane_status"][band];
        assert_eq!(lane["status"], "SUPPORTED", "{band}");
        assert_eq!(lane["missing_capability"], Value::Null, "{band}");
        // SB-52: a supported lane misses no capability — said beside the blank.
        assert_eq!(
            lane["missing_capability_blank_reason"]["code"], "NOT_APPLICABLE",
            "{band}"
        );
        let mut keys: Vec<&str> = lane
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "missing_capability",
                "missing_capability_blank_reason",
                "status"
            ]
        );
    }
    // The book has no write time of its own: its as_of is the file's mtime.
    assert_eq!(us["as_of_basis"], "FILE_MTIME");
    assert_eq!(us["holding_count"], book["open_positions"]);
    // Today's US partition (KST 2026-09-23) does not exist: 0, with the newest partition named.
    assert_eq!(us["today_fill_count"], 0);
    assert!(
        reason(us)
            .contains("2026-09-23 체결 원장 파티션 없음 — 체결 0건(마지막 파티션 2026-09-22)")
    );
    for (tag, now) in [("A", now_a()), ("B", now_b())] {
        for market in ["KR", "US"] {
            assert_eq!(
                json!(briefing::market_trading_date(market, now)),
                expected["trading_date"][tag][market],
                "{tag} {market}"
            );
        }
    }
    let edge = &expected["trading_date"]["US_DST_EDGE"];
    assert_eq!(
        json!(briefing::market_trading_date(
            "US",
            at("2026-11-01T04:30:00Z")
        )),
        edge["US"]
    );
    assert_eq!(
        json!(briefing::market_trading_date(
            "US",
            at("2026-11-01T03:29:00Z")
        )),
        edge["US_BEFORE"]
    );
}

#[test]
fn the_report_index_matches_the_python_catalog_heads() {
    let expected = python();
    let repo = LegacyRepo::full("s1-index");
    let importer = imported_at(&repo, now_a());
    let catalog = importer
        .sources
        .market_briefs
        .outcome
        .loaded()
        .expect("the store is loaded");
    let python = &expected["briefs"];
    let python_errors: BTreeMap<String, String> = python["errors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["file"].as_str().unwrap().to_string(),
                row["error"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    // Every Python brief is indexed with the same head (the cutoff re-spelled RFC 3339).
    for brief in python["briefs"].as_array().unwrap() {
        let entry = catalog
            .find(
                brief["session_date"].as_str().unwrap(),
                brief["kind"].as_str().unwrap(),
                brief["sequence"].as_i64(),
            )
            .unwrap_or_else(|| panic!("{brief} not indexed"));
        assert_eq!(entry.head.briefing_id, brief["briefing_id"]);
        assert_eq!(
            Some(entry.head.data_cutoff.clone()),
            rfc3339_micros(at(brief["data_cutoff"].as_str().unwrap()))
        );
    }
    // A head defect is an index error with Python's message.
    for (file, error) in &catalog.errors {
        assert_eq!(python_errors.get(file), Some(error), "{file}");
    }
    // A defect inside `sections` is invisible to a head-only index (§15:
    // "파일 앞머리만 읽는다"): the file is listed, and its body is refused with
    // the message Python's catalog gives it.
    let (body_only, python_error) = python_errors
        .iter()
        .find(|(file, _)| !catalog.errors.iter().any(|(known, _)| known == *file))
        .expect("one body-only defect");
    let entry = catalog
        .entries
        .iter()
        .find(|entry| entry.rel.ends_with(body_only.as_str()))
        .unwrap();
    assert_eq!(
        reports::read_body(&entry.path, &entry.head).unwrap_err(),
        ReadError::Invalid(python_error.clone())
    );
    assert_eq!(
        catalog.entries.len(),
        python["briefs"].as_array().unwrap().len() + 1
    );
}

// ------------------------------------------------------------------ goldens

#[test]
fn briefing_models_match_their_goldens() {
    let repo = LegacyRepo::full("s1-golden");
    let importer = imported_at(&repo, now_a());
    let built = build(&importer, now_a());
    // SB-52: no null without its reason in any §15 model of the tick (the sector flow as this
    // builder writes it — the materializer's reference-data blocks are refdata.rs').
    for (name, output) in [
        ("briefing", &built.briefing),
        ("sector_flow", &built.sector_flow),
        ("calendar", &built.calendar),
        ("event_radar", &built.events),
        ("automation", &built.automation),
        ("candidates top5", &built.top5),
        ("candidates full", &built.full),
        ("session report index", &built.index),
    ] {
        reasoned(name, &output.data);
    }
    model_golden("briefing_now_a", &built.briefing);
    // The materializer adds the reference-data producers' sector-flow blocks
    // (plan/UI.md §23): the KR market investor totals and the US FINRA axis,
    // from files the producers themselves wrote (`fixtures/refdata`).
    let refdata =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/refdata/sources");
    for (name, target) in [
        (
            "KR_market.json",
            "data/observe/investor_flow/KR_market.json",
        ),
        (
            "US_2026-09-02.json",
            "data/us/observe/finra_short_volume/US_2026-09-02.json",
        ),
    ] {
        let to = repo.root().join(target);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(refdata.join(name), to).unwrap();
    }
    let mut files = stock_host::surface_http::refdata::RefFiles::new(repo.root());
    files.poll();
    let mut sector_flow = built.sector_flow.clone();
    files.augment_sector_flow(&mut sector_flow);
    assert_eq!(sector_flow.data["investor_market"]["status"], "OK");
    assert_eq!(
        sector_flow.data["us_short_volume"]["trade_date"],
        "2026-09-02"
    );
    assert!(
        sector_flow.data["us_flows"].is_null(),
        "the US has no flows — never filled"
    );
    model_golden("sector_flow_now_a", &sector_flow);
    // SB-52 on the materialized model too: the reference-data blocks (the KR market board's
    // investor groups, the FINRA totals and sector source) say why each blank is blank —
    // asserted after the golden so a regeneration still writes it.
    reasoned("sector_flow (materialized)", &sector_flow.data);
    model_golden("calendar_now_a", &built.calendar);
    model_golden("event_radar_now_a", &built.events);
    // The US book carries no write time: its `as_of` is the file's mtime,
    // which a checkout does not pin; nor are file sizes (line endings).
    let mut automation = built.automation.clone();
    let us_as_of = automation.data["markets"]["US"]["as_of"].take();
    assert!(us_as_of.as_str().is_some_and(|at| at.ends_with('Z')));
    automation.data["markets"]["US"]["as_of"] = json!("<book mtime>");
    model_golden("automation_now_a", &automation);
    model_golden("candidates_top5_now_a", &built.top5);
    let mut index = built.index.clone();
    for date in index.data["dates"].as_array_mut().unwrap() {
        for entries in date["kinds"].as_object_mut().unwrap().values_mut() {
            for entry in entries.as_array_mut().unwrap() {
                assert!(entry["bytes"].as_u64().unwrap() > 0);
                entry["bytes"] = json!("<file size>");
            }
        }
    }
    model_golden("session_report_index", &index);
    let later = build(&imported_at(&repo, now_b()), now_b());
    model_golden("candidates_full_now_b", &later.full);
    let catalog = importer.sources.market_briefs.outcome.loaded().unwrap();
    let latest = catalog.find("2026-09-23", "INTRADAY", None).unwrap();
    let (body, files) = briefing::report_body(latest).unwrap();
    reasoned("session report", &body);
    golden(
        "session_report_intraday_latest",
        &json!({"data": body, "files": files_json(&files)}),
    );
    let (page, files) = briefing::report_facts(
        latest,
        "scenario_changes",
        "scenario_transition_events",
        100,
        50,
    )
    .unwrap();
    golden(
        "session_report_facts_page",
        &json!({"data": page, "files": files_json(&files)}),
    );
}

// ------------------------------------------------------------ §15 rules

#[test]
fn briefing_header_reports_and_external() {
    let repo = LegacyRepo::full("s1-summary");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let data = &built.briefing.data;
    assert_eq!(data["header"]["session_date"], "2026-09-22");
    assert_eq!(data["header"]["status"], "OBSERVED");
    assert_eq!(
        data["header"]["export_as_of"],
        "2026-09-23T03:00:00.250000Z"
    );
    let stale: Vec<&str> = data["header"]["stale_sources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["section"].as_str().unwrap())
        .collect();
    assert_eq!(stale, ["sector_flow"]);
    // The retired interpretation brief's session summary went with its section (FIX-1021 B6).
    assert!(data.get("session_summary").is_none());
    assert_eq!(data["gap_forecast"]["state"]["health"], "UNSUPPORTED");
    assert_eq!(data["gap_forecast"]["authority"], "OBSERVE_ONLY");
    assert_eq!(data["reports"]["status"], "VALID");
    assert_eq!(data["reports"]["kinds"]["INTRADAY"]["item_count"], 2);
    assert_eq!(
        data["reports"]["kinds"]["POSTMARKET"]["last_successful_at"],
        "2026-09-22T07:40:00.000000Z"
    );
    // §15 section state: a section with its own time is SECTION, a date-only one is a date.
    assert_eq!(data["gap_forecast"]["state"]["as_of_basis"], "SECTION");
    assert_eq!(data["reports"]["state"]["as_of_basis"], "EXPORT_CUTOFF");
    let external = &data["external"];
    // No tokenized-markets block since the Bybit reads went (2026-10-18), though the legacy
    // export still carries the section.
    assert!(external.get("tokenized_markets").is_none());
    assert!(
        external["position_consensus"]["rows"][0]
            .get("top_positions")
            .is_none()
    );
    assert_eq!(external["position_consensus"]["registered_count"], 2);
    // The retired export's context signals and the interpretation's product summary went with
    // their sections, though the legacy export still carries them (FIX-1021 B6).
    assert!(external.get("context_signals").is_none());
    assert!(external.get("products_ai").is_none());
}

/// The retired Python display scans are no source (③, lead 6e 2026-10-14):
/// the candidate rows carry no scan block in either view, even when the
/// export still holds the KR seed — each market is the runner's block alone
/// (joined by the materializer), and the surface export is not read.
#[test]
fn the_candidate_rows_are_the_runners_alone() {
    let repo = LegacyRepo::full("s1-candidates");
    let built = build(&imported_at(&repo, now_a()), now_a());
    assert_eq!(built.top5.data["view"], "top5");
    for output in [&built.top5, &built.full] {
        assert_eq!(output.data["markets"], json!({"KR": {}, "US": {}}));
        assert!(
            output
                .files
                .iter()
                .all(|file| file.name != "surface_snapshot")
        );
    }
}

#[test]
fn the_event_radar_top5_and_source_based_interpretation() {
    let repo = LegacyRepo::full("s1-events");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let data = &built.events.data;
    assert_eq!(data["today_kst"], "2026-09-23");
    // The watchlist disclosures were the retired Python collector's: none of
    // its rows is an event here, and it is no source any more (FIX-1021 B6).
    assert_eq!(data["top5"], json!(["FIGURE:p-high", "FIGURE:p-medium"]));
    let items = data["items"].as_array().unwrap();
    assert!(
        items.iter().all(|item| item["type"] != "DISCLOSURE"),
        "a retired producer's disclosure is listed"
    );
    assert!(data["sources"].get("watchlist_disclosures").is_none());
    assert!(data.get("ai_notes").is_none());
    let item = |id: &str| items.iter().find(|item| item["id"] == id).unwrap();
    // Newest first by instant (§15 review): `at`, else `seen_at`, else the
    // KST midnight of `date` — not by the text of mixed times and dates.
    let instants: Vec<i64> = items
        .iter()
        .map(|item| {
            item["at"]
                .as_str()
                .or(item["seen_at"].as_str())
                .map(|at| at.to_string())
                .or_else(|| {
                    item["date"]
                        .as_str()
                        .map(|date| format!("{date}T00:00:00+09:00"))
                })
                .and_then(|text| parse_iso_text(&text))
                .unwrap()
        })
        .collect();
    let mut sorted = instants.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(instants, sorted);
    // `date` is the KST date of `at`; the producer's filing date is `filed_date`.
    for event in items {
        if let Some(at) = event["at"].as_str() {
            assert_eq!(
                event["date"].as_str(),
                kst_date(parse_iso_text(at).unwrap()).as_deref(),
                "{}",
                event["id"]
            );
        }
        assert!(event.get("filed_date").is_some(), "{}", event["id"]);
    }
    // LOW posts are the producer's screen exclusion.
    assert!(items.iter().all(|item| item["id"] != "FIGURE:p-low"));
    // Templates are not carried; the document-based digest is.
    let text = data.to_string();
    assert!(!text.contains("템플릿"), "template sentences leaked");
    let figure = item("FIGURE:p-high");
    assert_eq!(figure["market"], Value::Null);
    assert_eq!(
        figure["interpretation"]["direction_risk"]["stance"],
        "판단 불가"
    );
    // The digest's key points are `{topic, point}` objects (the producer's shape).
    assert_eq!(
        figure["interpretation"]["key_changes"],
        json!([{"topic": "물가", "point": "관세 25%"}, {"topic": "기타", "point": "시행일 미정"}])
    );
    // A trade-policy post declares no confirmation axes: there is no reading.
    assert_eq!(figure["reaction"], Value::Null);
    assert_eq!(
        figure["interpretation"]["direction_risk"]["confirmation"],
        Value::Null
    );
    assert_eq!(figure["symbols"][1]["name"], "애플");
    assert_eq!(figure["symbols"][2]["name"], Value::Null);
    let pending = item("FIGURE:p-medium");
    assert_eq!(pending["interpretation"]["meaning"], Value::Null);
    assert!(reason(&pending["interpretation"]).contains("원문 AI 해석 PENDING"));
    // Its reading's verdict code, not the rule sentence (§15 review) — in the
    // four steps and in the passed-through reading alike.
    assert_eq!(
        pending["interpretation"]["direction_risk"]["confirmation"],
        "POSITIVE_CONFIRMED"
    );
    assert!(
        pending["interpretation"]["direction_risk"]
            .get("confirmation_ko")
            .is_none()
    );
    let reading = &pending["reaction"];
    assert_eq!(reading["confirmation"], "POSITIVE_CONFIRMED");
    assert!(reading.get("confirmation_ko").is_none());
    assert!(
        reading.get("blank_reason").is_none(),
        "a verdict has no reason"
    );
    assert_eq!(reading["as_of"], "2026-09-23T01:10:00.000000Z");
    // Axis rows as the producer writes them: +5/+30 min % change per axis,
    // the axis without its +30 min bar says so in `gap`.
    let rows = reading["axis_rows"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    let first = &rows[0];
    assert_eq!(first["axis"], "US2Y");
    assert_eq!(first["label_ko"], "미국 2년물");
    assert_eq!(first["p5"], -0.0102);
    assert_eq!(first["p30"], -0.0305);
    assert_eq!(
        first["basis"],
        "ZT=F 2년물 국채선물 가격 %변화 부호반전 — 수익률 방향 프록시(bp 아님)"
    );
    assert_eq!(first["gap"], Value::Null);
    // SB-52: both windows observed, so no gap — said beside the blank, nothing else added.
    assert_eq!(first["gap_blank_reason"]["code"], "NOT_APPLICABLE");
    let mut keys: Vec<&str> = first
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "axis",
            "basis",
            "gap",
            "gap_blank_reason",
            "label_ko",
            "p30",
            "p5"
        ]
    );
    assert_eq!(rows[3]["axis"], "USDKRW");
    assert_eq!(rows[3]["p5"], Value::Null);
    assert_eq!(rows[3]["p30"], Value::Null);
    assert_eq!(rows[3]["gap"], "확인 창(+30분)을 커버하는 봉 없음");
    // A window without its bar says why with the axis' own gap.
    assert_eq!(rows[3]["p30_blank_reason"]["code"], "UNJUDGEABLE");
    assert!(
        rows[3]["p30_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("확인 창(+30분)을 커버하는 봉 없음")
    );
    // News: no AI title memo (the retired interpretation brief's, FIX-1021 B6).
    let kr_news = items
        .iter()
        .find(|item| {
            item["type"] == "NEWS"
                && item["market"] == "KR"
                && item["title"].as_str().unwrap().starts_with("코스피")
        })
        .unwrap();
    assert_eq!(kr_news["interpretation"], Value::Null);
    assert!(kr_news.get("ai_note").is_none());
    let us_news: Vec<&Value> = items
        .iter()
        .filter(|item| item["type"] == "NEWS" && item["market"] == "US")
        .collect();
    assert_eq!(us_news.len(), 2);
    let fed = us_news
        .iter()
        .find(|item| item["title"] == "Fed holds rates, signals patience")
        .unwrap();
    assert!(fed.get("ai_note").is_none());
    assert_eq!(
        fed["provider_text"],
        "The Federal Reserve left rates unchanged."
    );
    let chips = us_news
        .iter()
        .find(|item| item["title"] == "Chipmakers rally on AI demand")
        .unwrap();
    assert_eq!(chips["source"]["url"], Value::Null, "http is not carried");
    assert!(reason(chips).contains("https 아닌 원문 URL 은 싣지 않음"));
    // Ownership (the `ingest_ownership` files): each market's latest filing
    // day are rows; "today" is each market's own date (KR 2026-09-23 KST, US
    // 2026-09-22 ET at 03:02Z), the combined block sums them.
    assert_eq!(data["ownership"]["today_count"], 3);
    assert_eq!(data["ownership"]["latest_filed_date"], "2026-09-23");
    assert_eq!(data["ownership"]["latest_day_count"], 2);
    let kr = &data["ownership"]["by_market"]["KR"];
    assert_eq!(
        (kr["today"].clone(), kr["today_count"].clone()),
        (json!("2026-09-23"), json!(2))
    );
    assert_eq!(kr["complete_through"], "2026-09-22");
    let us = &data["ownership"]["by_market"]["US"];
    assert_eq!(
        (us["today"].clone(), us["today_count"].clone()),
        (json!("2026-09-22"), json!(1))
    );
    let ownership: Vec<&Value> = items
        .iter()
        .filter(|item| item["type"] == "OWNERSHIP")
        .collect();
    let ids: Vec<&str> = ownership
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ownership.len(), 3, "{ids:?}");
    assert!(
        !ids.contains(&"DART:20260922900003"),
        "an older KR day is not a row"
    );
    let insider = item("DART:20260923900001");
    assert_eq!(
        insider["interpretation"]["key_changes"]["shares_change"],
        "1000"
    );
    assert_eq!(insider["importance"], "INFO");
    assert_eq!(
        insider["source"]["url"],
        "https://dart.fss.or.kr/dsaf001/main.do?rcpNo=20260923900001"
    );
    // A DART filing has no time: its date is the filing date, which is also `filed_date`.
    assert_eq!(insider["at"], Value::Null);
    assert_eq!(insider["date"], "2026-09-23");
    assert_eq!(insider["filed_date"], "2026-09-23");
    assert_eq!(item("DART:20260923900002")["importance"], "HIGH");
    // A SEC filing has its acceptance instant: `date` is its KST date.
    let form4 = item("SEC:0000000009-26-000001");
    assert_eq!(form4["at"], "2026-09-22T20:05:12.000000Z");
    assert_eq!(form4["date"], "2026-09-23");
    assert_eq!(form4["filed_date"], "2026-09-22");
    assert_eq!(form4["market"], "US");
    assert_eq!(
        form4["interpretation"]["key_changes"]["transaction_codes"],
        "P/F"
    );
    // The producer's own PARTIAL run is the source state, not hidden.
    assert_eq!(data["sources"]["kr_ownership_events"]["health"], "PARTIAL");
    assert_eq!(data["sources"]["us_ownership_events"]["health"], "LIVE");

    // Two days later nothing is "today": no top 5, no ownership filed today;
    // the latest filing day still shows, and the files read STALE (> 36 h).
    let later = build(&imported_at(&repo, now_b()), now_b());
    assert_eq!(later.events.data["top5"], json!([]));
    assert_eq!(later.events.data["ownership"]["today_count"], 0);
    assert_eq!(
        later.events.data["sources"]["kr_ownership_events"]["health"],
        "STALE"
    );
    assert_eq!(
        later.events.data["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["type"] == "OWNERSHIP")
            .count(),
        3
    );
}

/// OVERHAUL-1103 O-17 (정민님 2026-11-03: 브리핑 › 캘린더 · 미장 · 내 종목 + 실적만 said "11.03 일정 없음"
/// while SHOP, held, reported that morning — the US rows were the brief's first 40 of the whole
/// market): with the earnings files joined, a member's announced event is a calendar row on its
/// date with its hour, source and consensus, a KR member's IR day stands for its periodic estimate,
/// and the brief's market-wide US rows give way (one source a build).
#[test]
fn a_member_with_an_announced_earnings_event_is_a_calendar_row_on_its_date() {
    use stock_strategy::playbook::earnings::{
        EarningsEvent, EarningsFile, EarningsHour, EarningsSource, InstrumentEarnings, SCHEMA,
    };
    let repo = LegacyRepo::full("s1-calendar");
    let importer = imported_at(&repo, now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 24).expect("a day");
    let file = |market: &str, symbol: &str, source: EarningsSource, hour: EarningsHour| {
        let mut instruments = BTreeMap::new();
        instruments.insert(
            symbol.to_owned(),
            InstrumentEarnings {
                symbol: symbol.to_owned(),
                read_day: day,
                read_at_ns: 1,
                events: vec![EarningsEvent {
                    date: day,
                    hour,
                    source,
                    estimated: false,
                    reaction_proxy: false,
                    window_from: None,
                    window_to: None,
                    fiscal: Some("2026Q3".to_owned()),
                    eps_estimate: Some(0.4684),
                    revenue_estimate: None,
                    detail: None,
                }],
                revisions: vec![],
                reported: vec![],
                reported_at_ns: None,
                reactions: vec![],
                reactions_blank: None,
                change_20d: None,
            },
        );
        EarningsFile {
            schema: SCHEMA.to_owned(),
            market: market.to_owned(),
            produced_at_ns: 1,
            stale_after_days: 10,
            sources: vec![],
            instruments,
            reaction_sources: vec![],
            sector_seasons: stock_strategy::playbook::earnings::SectorSeasons::default(),
            inputs: BTreeMap::new(),
        }
    };
    let rows = stock_host::surface_http::calendar_lists::EarningsRows {
        us: Ok(Some(file(
            "US",
            "SHOP",
            EarningsSource::FinnhubCalendar,
            EarningsHour::Bmo,
        ))),
        kr: Ok(Some(file(
            "KR",
            "005930",
            EarningsSource::DartIr,
            EarningsHour::During,
        ))),
        us_members: vec!["SHOP".to_owned()],
    };
    let calendar = briefing::calendar_with(&view, &kr_interest(), Some(&rows));
    let list = calendar.data["rows"].as_array().expect("rows");
    let shop = list
        .iter()
        .find(|row| row["id"] == "US:EARN:SHOP:2026-09-24")
        .unwrap_or_else(|| panic!("SHOP's row: {list:?}"));
    assert_eq!(shop["date"], "2026-09-24");
    assert_eq!(shop["kind"], "EARNINGS");
    assert_eq!(shop["earnings"]["hour"], "BMO");
    assert_eq!(shop["earnings"]["source"], "FINNHUB_CALENDAR");
    assert_eq!(shop["earnings"]["eps_estimate"], 0.4684);
    // The brief's US rows give way: no other US earnings row.
    assert!(
        list.iter()
            .filter(|row| row["kind"] == "EARNINGS" && row["market"] == "US")
            .all(|row| row["code"] == "SHOP"),
        "{list:?}"
    );
    // KR 005930: its IR day, not the periodic estimate.
    let samsung: Vec<&Value> = list
        .iter()
        .filter(|row| row["kind"] == "EARNINGS" && row["code"] == "005930")
        .collect();
    assert_eq!(samsung.len(), 1, "{samsung:?}");
    assert_eq!(samsung[0]["date"], "2026-09-24");
    assert_eq!(samsung[0]["earnings"]["source"], "DART_IR");
}

#[test]
fn calendar_rows_are_one_ordered_list_of_both_markets() {
    let repo = LegacyRepo::full("s1-calendar");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let data = &built.calendar.data;
    assert_eq!(data["today_kst"], "2026-09-23");
    let rows = data["rows"].as_array().unwrap();
    let keys: Vec<(String, String)> = rows
        .iter()
        .map(|row| {
            (
                row["date"].as_str().unwrap_or("").to_string(),
                row["id"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let mut sorted = keys.clone();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        keys.iter().map(|key| &key.0).collect::<Vec<_>>(),
        sorted.iter().map(|key| &key.0).collect::<Vec<_>>(),
        "ordered by date"
    );
    let row = |id: &str| {
        rows.iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("{id}"))
    };
    let cpi = row("US:BLS:CPI:2026-09-11");
    assert_eq!(
        cpi["interpretation"]["what_changed"],
        "ACTUAL_ABOVE_CONSENSUS"
    );
    // The codes stay; the rule's `summary` and the fixed `counter_case` do not.
    let interpretation = cpi["interpretation"].as_object().unwrap();
    assert!(!interpretation.contains_key("summary"));
    assert!(!interpretation.contains_key("counter_case"));
    assert_eq!(cpi["expected"]["survey_consensus"], 0.2);
    assert_eq!(cpi["expected"]["consensus_source"], "investing");
    assert_eq!(cpi["reaction"]["windows_min"], json!([5, 30]));
    assert_eq!(cpi["importance"], Value::Null);
    assert!(reason(cpi).contains("생산자 중요도 미제공"));
    // 18:00 UTC on the producer's 2026-09-23 is 03:00 KST on the 24th.
    let fomc = row("US:FED:FOMC:2026-09-23");
    assert_eq!(fomc["date"], "2026-09-24");
    assert_eq!(fomc["expected"]["model_nowcast_source"], "fedwatch_implied");
    assert_eq!(fomc["interpretation"], Value::Null);
    assert_eq!(row("US:ECON:PCE:2026-09-25")["at"], Value::Null);
    let rate = row("KR:BOK:RATE:2026-10-15");
    assert_eq!(
        rate["source"]["attribution"],
        "출처: 통계청 국가통계포털(KOSIS) 발표일정"
    );
    assert_eq!(rate["label"], "기준금리");
    let earnings = row("KR:EARN:000660:2026-10-23");
    assert_eq!(earnings["title"], "SK하이닉스");
    assert_eq!(earnings["earnings"]["basis"], "pattern");
    assert_eq!(row("US:EARN:NOPE:2026-09-23")["title"], Value::Null);
    let ecb = row("EUR:ECB:RATE:2026-09-24");
    assert_eq!(ecb["market"], "EUR");
    assert_eq!(ecb["importance_raw"], "high");
}

#[test]
fn sector_flow_keeps_the_axes_apart_and_says_what_is_missing() {
    let repo = LegacyRepo::full("s1-sector");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let data = &built.sector_flow.data;
    // The retired scan's KR sector RS and flow analysis are no block (FIX-1021 B6).
    assert!(data.get("kr_rs").is_none() && data.get("analysis").is_none());
    assert_eq!(data["flows"]["as_of_session"], "2026-09-22");
    assert_eq!(data["flows"]["boards"].as_array().unwrap().len(), 2);
    assert_eq!(data["flows"]["freshness"], "fresh");
    assert_eq!(data["flows"]["state"]["as_of_date"], "2026-09-22");
    assert_eq!(data["us_flows"], Value::Null);
    assert_eq!(data["us_flows_blank_reason"], "미장 투자자 수급 원천 없음");
    // The sector flow producer is live again (no longer a frozen section): its own health,
    // here the export's STALE, and no retired-producer reason.
    assert_eq!(data["sector_flows"]["state"]["health"], "STALE");
    assert_eq!(data["sector_flows"]["state"]["blank_reason"], Value::Null);
    assert_eq!(data["sector_flows"]["source_unit"], "KIS_TR_PBMN");
    assert_eq!(
        data["us_sectors"]["live"]["rows"].as_array().unwrap().len(),
        2
    );
    assert_eq!(data["us_sectors"]["daily"]["kst_date"], "2026-09-23");
}

/// F25 BRIEF-BE: the KR DART list's event filings are back on the radar (tone, importance from
/// the kernel risk level, receipt day only), with the list's own state line; news rows carry the
/// analysis news tab's 호재 · 악재.
#[test]
fn the_event_radar_carries_the_kr_dart_list_and_its_state() {
    use stock_analysis::dart_filings::{commit, filing, read_row};
    use stock_host::surface_http::brief_filings::KrFilings;
    let repo = LegacyRepo::full("s1-kr-filings");
    let lake = repo.root().join("data/lake/analysis");
    let seen = (now_a() - 3_600_000_000) * 1_000;
    let entry = |receipt: &str, title: &str| {
        json!({"rcept_no": receipt, "corp_code": "00126380", "corp_name": "삼성전자",
               "stock_code": "005930", "corp_cls": "Y", "report_nm": title, "rcept_dt": "20260922"})
    };
    let mut rows = vec![
        filing(
            &entry("20260922000001", "주요사항보고서(유상증자결정)"),
            seen,
            seen,
        )
        .unwrap(),
        filing(
            &entry("20260922000002", "단일판매ㆍ공급계약체결"),
            seen,
            seen,
        )
        .unwrap(),
        filing(&entry("20260922000003", "분기보고서 (2026.06)"), seen, seen).unwrap(),
    ];
    let day = chrono::NaiveDate::from_ymd_opt(2026, 9, 22).unwrap();
    for class in ["Y", "K", "N"] {
        rows.push(read_row(day, class, "OK", Some(3), Some(3), seen, seen));
    }
    commit(&lake, rows).unwrap();
    let mut filings = KrFilings::new(repo.root());
    filings.refresh(now_a());
    let importer = imported_at(&repo, now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let events = briefing::event_radar(&View::new(&ctx, &names).with_kr_filings(&filings));
    reasoned("event_radar with the KR DART list", &events.data);
    let items = events.data["items"].as_array().unwrap();
    let rights = items
        .iter()
        .find(|e| e["id"] == "DISC:KR:20260922000001")
        .expect("the rights issue");
    assert_eq!(rights["type"], "DISCLOSURE");
    assert_eq!(rights["tone"], "BAD");
    assert_eq!(rights["importance"], "HIGH");
    assert!(rights["at"].is_null());
    assert_eq!(rights["filed_date"], "2026-09-22");
    assert_eq!(rights["symbols"][0]["code"], "005930");
    let contract = items
        .iter()
        .find(|e| e["id"] == "DISC:KR:20260922000002")
        .expect("the supply contract");
    assert_eq!(contract["tone"], "GOOD");
    assert!(contract["importance"].is_null());
    assert!(!items.iter().any(|e| e["id"] == "DISC:KR:20260922000003"));
    assert_eq!(events.data["sources"]["kr_disclosures"]["health"], "LIVE");
    // Without the list attached the radar keeps its ownership-only contract.
    let plain = briefing::event_radar(&View::new(&ctx, &names));
    assert!(plain.data["sources"].get("kr_disclosures").is_none());
    // News rows: the headline's tone by the news tab's rule.
    for news in items.iter().filter(|e| e["type"] == "NEWS") {
        assert!(news["tone"].is_string() || news["tone_blank_reason"].is_object());
        assert_eq!(news["tone_rule"], stock_analysis::news_tone::RULE);
    }
}

#[test]
fn every_block_is_honest_when_the_export_is_missing() {
    let repo = LegacyRepo::empty("s1-missing");
    let importer = imported_at(&repo, now_a());
    let built = build(&importer, now_a());
    let export_reason = "화면 데이터 없음 — 표면 스냅샷 없음(정상 — 봇 export 전).";
    for state in [
        &built.briefing.data["header"]["state"],
        &built.briefing.data["gap_forecast"]["state"],
        &built.calendar.data["sources"]["us"]["state"],
        &built.events.data["sources"]["kr_market_news"],
    ] {
        assert_eq!(state["health"], Value::Null);
        assert_eq!(state["blank_reason"], export_reason);
    }
    assert_eq!(built.calendar.data["rows"], json!([]));
    assert_eq!(built.events.data["items"], json!([]));
    assert_eq!(built.events.data["top5"], json!([]));
    let kr = &built.automation.data["markets"]["KR"];
    // The retired Python runner's KR holdings, waiting entries and lanes are no cells.
    assert!(kr.get("holding_count").is_none() && kr.get("lane_counts").is_none());
    assert_eq!(kr["as_of"], Value::Null);
    assert_eq!(kr["as_of_basis"], Value::Null);
    assert_eq!(
        kr["today_fill_count"], 0,
        "a missing partition is 0 by the producer's rule"
    );
    assert!(reason(kr).contains("마지막 파티션 없음"));
    let us = &built.automation.data["markets"]["US"];
    assert_eq!(us["holding_count"], Value::Null);
    assert!(reason(us).contains("미장 shadow 장부 없음"));
    assert_eq!(built.top5.data["markets"], json!({"KR": {}, "US": {}}));
    assert_eq!(built.index.data["dates"], json!([]));
    assert!(reason(&built.index.data).starts_with("세션 리포트 원장 없음"));
    for output in [&built.automation, &built.top5, &built.index] {
        for file in &output.files {
            assert_eq!(file.status.code(), "MISSING", "{}", file.name);
            assert!(file.blank_reason.is_some(), "{}", file.name);
        }
    }
}

/// STR-25 S4: the US display scan and its candidate file are retired — even a
/// file left on disk is not read; the US block is the runner's alone.
#[test]
fn the_retired_us_scan_file_is_not_read() {
    let repo = LegacyRepo::full("s1-us-retired");
    let dir = repo.root().join("data/us/observe/candidates");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("US_CLOSE_2026-09-22.json"),
        std::fs::read_to_string(fixtures().join("sources/surface_snapshot.json")).unwrap(),
    )
    .unwrap();
    let built = build(&imported_at(&repo, now_a()), now_a());
    for output in [&built.top5, &built.full] {
        assert_eq!(output.data["markets"]["US"], json!({}));
        assert!(output.files.iter().all(|file| file.name != "us_candidates"));
    }
}

#[test]
fn an_unreadable_trade_partition_is_null_not_zero() {
    let repo = LegacyRepo::full("s1-partition");
    let path = repo.root().join(ledger::partition_rel(
        stock_host::legacy_import::KR_LEDGER_DIR,
        "2026-09-23",
    ));
    std::fs::write(&path, [0xff_u8, b'\n']).unwrap();
    let built = build(&imported_at(&repo, now_a()), now_a());
    let kr = &built.automation.data["markets"]["KR"];
    assert_eq!(kr["today_fill_count"], Value::Null);
    assert!(reason(kr).contains("체결 원장 판독 불가: UTF-8 디코딩 실패"));
    let file = built
        .automation
        .files
        .iter()
        .find(|file| file.name == "kr_trade_events")
        .unwrap();
    assert_eq!(file.status.code(), "UNREADABLE");
    assert!(file.path.ends_with("trade_events-2026-09-23.jsonl"));
}

#[test]
fn report_bodies_are_capped_and_pages_read_the_rest() {
    let repo = LegacyRepo::full("s1-report");
    let importer = imported_at(&repo, now_a());
    let catalog = importer.sources.market_briefs.outcome.loaded().unwrap();
    let latest = catalog.find("2026-09-23", "INTRADAY", None).unwrap();
    assert_eq!(latest.head.sequence, 2);
    let (body, files) = briefing::report_body(latest).unwrap();
    assert_eq!(files[0].status.code(), "OK");
    // No `ai` block: the retired interpretation brief was its only source (FIX-1021 B6).
    assert!(body.get("ai").is_none());
    reasoned("session report", &body);
    let events = &body["sections"][1]["facts"][0];
    assert_eq!(events["label"], "scenario_transition_events");
    assert_eq!(events["total_count"], 120);
    assert_eq!(events["truncated"], true);
    assert_eq!(events["value"].as_array().unwrap().len(), reports::LIST_CAP);
    assert_eq!(body["supersedes_brief_id"], "brief_20260923_intraday_1");
    let (page, _) = briefing::report_facts(
        latest,
        "scenario_changes",
        "scenario_transition_events",
        100,
        50,
    )
    .unwrap();
    assert_eq!(page["total_count"], 120);
    assert_eq!(page["values"].as_array().unwrap().len(), 20);
    assert_eq!(page["values"][0]["n"], 100);
    assert!(matches!(
        briefing::report_facts(latest, "breadth", "market_context", 0, 10),
        Err(reports::PageError::NotFound(_))
    ));
    // The body-only defect: listed by the index, refused as a body — and a
    // facts page of it gives no values (§15 review: the page runs the body checks).
    let undeclared = catalog.find("2026-09-23", "PREMARKET", Some(2)).unwrap();
    let (body, files) = briefing::report_body(undeclared).unwrap();
    assert_eq!(body, Value::Null);
    assert_eq!(files[0].status.code(), "UNREADABLE");
    let refusal = "corrupt market brief: fact references an undeclared source snapshot";
    assert_eq!(files[0].blank_reason.as_deref(), Some(refusal));
    assert_eq!(
        briefing::report_facts(
            undeclared,
            "scenario_changes",
            "scenario_transition_events",
            0,
            10
        )
        .unwrap_err(),
        reports::PageError::Refused(ReadError::Invalid(refusal.to_string()))
    );
    // A brief that vanished after it was indexed: a failed read, not a verdict.
    let gone = latest.path.clone();
    let kept = std::fs::read(&gone).unwrap();
    std::fs::remove_file(&gone).unwrap();
    let failed = briefing::report_body(latest).unwrap_err();
    assert!(failed.starts_with(reports::TRANSIENT_REASON), "{failed}");
    std::fs::write(&gone, kept).unwrap();
    let index = build(&importer, now_a()).index;
    let dates = index.data["dates"].as_array().unwrap();
    assert_eq!(dates.len(), 2);
    assert_eq!(dates[1]["session_date"], "2026-09-23");
    assert_eq!(dates[1]["non_trading"], false);
    assert_eq!(dates[1]["kinds"]["INTRADAY"].as_array().unwrap().len(), 2);
    assert_eq!(dates[1]["kinds"]["INTRADAY"][1]["bytes"], latest.meta.len);
    assert_eq!(
        index.data["errors"],
        json!([{"file": "2026-09-23/INTRADAY/0003_brief_naive.json",
                "error": "corrupt market brief: data_cutoff must include timezone"}])
    );
    // `non_trading` is the export's fact; a date outside its list is unknown.
    repo.edit_snapshot(|document| {
        document["market_briefs"]["non_trading_dates"] = json!(["2026-09-22"]);
        document["market_briefs"]["available_dates"] = json!(["2026-09-22"]);
    });
    let index = build(&imported_at(&repo, now_a()), now_a()).index;
    assert_eq!(index.data["dates"][0]["non_trading"], true);
    assert_eq!(index.data["dates"][1]["non_trading"], Value::Null);
}

/// The walk-forward open-gap snapshot (`scripts/ops/data_jobs/open_gap_forecast.py`) reaches the
/// B zone as written: the forecast, its band and level, the session it is for, the server's
/// one-line validation summary and the model block — nothing recomputed, authority OBSERVE_ONLY.
/// A failed validation keeps its measured summary beside the blank forecast.
#[test]
fn the_gap_block_carries_the_walk_forward_snapshot_as_written() {
    let repo = LegacyRepo::full("s1-gap-wf");
    let summary = "과거 250세션 순차 검증(2025-10-10~2026-10-23) · 평균 오차 1.19%p(무예측 1.57%p 대비 -24%) · 방향 적중 81%(갭 0.2% 초과 234세션) · 80% 구간 적중 79% · 2차 명세 C2";
    repo.edit_snapshot(|document| {
        document["open_gap_forecast"] = json!({
            "schema": "open_gap_forecast.v1", "status": "OBSERVED",
            "as_of": "2026-09-22T22:40:00+00:00", "error": null, "blank_reason": null,
            "target_session": "2026-09-23", "cutoff_at": "2026-09-22T23:00:00Z",
            "forecast_pct": 0.277456, "interval_low": -1.470565, "interval_high": 1.997031,
            "interval_level": 0.8, "prob_gap_up": 0.6,
            "inputs_used": {"spy_pre": {"feature_value": -0.533385, "return_pct": -0.533385,
                "weight": 0.774251, "source": "SPY 시가 갭(직전 종가→시가, 미장 일봉)",
                "as_of": "2026-09-22T11:39:43Z", "sessions": ["2026-09-22"]}},
            "excluded_inputs": {}, "training_end_session": "2026-09-22", "n_train": 2529,
            "walk_forward_mae": 1.188771, "direction_hit_rate": 0.807692,
            "model_version": "open-gap-wf.v1:C2", "validation_summary": summary,
            "model": {"spec": "C2", "round": 2,
                      "walk_forward_window": {"first": "2025-10-10", "last": "2026-10-23", "n": 250}},
            "authority": "OBSERVE_ONLY",
        });
        document["section_health"]["open_gap_forecast"] = json!("LIVE");
    });
    let built = build(&imported_at(&repo, now_a()), now_a());
    let gap = &built.briefing.data["gap_forecast"];
    assert_eq!(gap["forecast_pct"], 0.277456);
    assert_eq!(gap["interval_low"], -1.470565);
    assert_eq!(gap["interval_high"], 1.997031);
    assert_eq!(gap["interval_level"], 0.8);
    assert_eq!(gap["prob_gap_up"], 0.6);
    assert_eq!(gap["target_session"], "2026-09-23");
    assert_eq!(gap["validation_summary"], summary);
    assert_eq!(gap["model"]["walk_forward_window"]["n"], 250);
    assert_eq!(
        gap["inputs_used"]["spy_pre"]["sessions"],
        json!(["2026-09-22"])
    );
    assert_eq!(gap["authority"], "OBSERVE_ONLY");
    assert!(gap.get("forecast_pct_blank_reason").is_none());

    repo.edit_snapshot(|document| {
        let section = &mut document["open_gap_forecast"];
        section["status"] = json!("UNAVAILABLE_VALIDATION_FAILED");
        section["blank_reason"] =
            json!("과거 세션 순차 검증을 통과한 명세 없음 — 명세 C 80% 구간 적중 64.4%");
        for key in [
            "forecast_pct",
            "interval_low",
            "interval_high",
            "prob_gap_up",
        ] {
            section[key] = Value::Null;
        }
    });
    let built = build(&imported_at(&repo, now_a()), now_a());
    let gap = &built.briefing.data["gap_forecast"];
    assert_eq!(gap["forecast_pct"], Value::Null);
    assert_eq!(gap["forecast_pct_blank_reason"]["code"], "NOT_READY");
    assert!(
        gap["forecast_pct_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("UNAVAILABLE_VALIDATION_FAILED")
    );
    assert_eq!(gap["validation_summary"], summary);
}

#[test]
fn alert_occurrences_keep_their_id_while_present_and_restart_after_clearing() {
    let repo = LegacyRepo::full("s1-alerts");
    let importer = imported_at(&repo, now_a());
    let code = "SECTION_BROKEN:instrument_workspaces";
    let first = Context::new(&importer, &FixedProcess::gone(), now_a());
    let onset = first.onsets[code];
    assert_eq!(onset.basis, "FIRST_SEEN");
    assert_eq!(
        rfc3339_micros(onset.at_us).unwrap(),
        "2026-09-23T03:00:00.250000Z"
    );
    let memory = first.memory.clone();
    drop(first);
    // A newer export still shows the broken section: same onset, same id.
    repo.edit_snapshot(|document| {
        document["generated_at_utc"] = json!("2026-09-23T03:01:30+00:00")
    });
    let importer = imported_at(&repo, now_a());
    let second = Context::with_memory(&importer, &FixedProcess::gone(), now_a(), &memory);
    assert_eq!(second.onsets[code], onset);
    let safety = models::safety(&second);
    let alert = safety.data["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|alert| alert["code"] == code)
        .unwrap()
        .clone();
    assert_eq!(
        alert["id"],
        models::alert_id(code, "2026-09-23T03:00:00.250000Z")
    );
    let memory = second.memory.clone();
    drop(second);
    // It clears: forgotten. It returns: a new occurrence from the export that showed it.
    repo.edit_snapshot(|document| {
        document["section_health"]["instrument_workspaces"] = json!("LIVE");
    });
    let importer = imported_at(&repo, now_a());
    let cleared = Context::with_memory(&importer, &FixedProcess::gone(), now_a(), &memory);
    assert!(!cleared.onsets.contains_key(code));
    let memory = cleared.memory.clone();
    drop(cleared);
    repo.edit_snapshot(|document| {
        document["section_health"]["instrument_workspaces"] = json!("BROKEN");
        document["generated_at_utc"] = json!("2026-09-23T03:01:45+00:00");
    });
    let importer = imported_at(&repo, now_a());
    let again = Context::with_memory(&importer, &FixedProcess::gone(), now_a(), &memory);
    assert_eq!(
        rfc3339_micros(again.onsets[code].at_us).unwrap(),
        "2026-09-23T03:01:45.000000Z"
    );
    drop(again);
    // Producer facts: a stale export began 5 minutes after it was written;
    // the pause at its own `at`.
    let importer = imported_at(&repo, now_b());
    let stale = Context::new(&importer, &FixedProcess::gone(), now_b());
    let data_stale = stale.onsets["DATA_STALE"];
    assert_eq!(data_stale.basis, "PRODUCER");
    assert_eq!(
        rfc3339_micros(data_stale.at_us).unwrap(),
        "2026-09-23T03:06:45.000000Z"
    );
    let safety = models::safety(&stale);
    let alert = safety.data["alerts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|alert| alert["code"] == "DATA_STALE")
        .unwrap()
        .clone();
    assert_eq!(
        alert["detail"],
        "마지막 반영 2026-09-23 12:01:45 KST — 그 뒤 값은 아직 들어오지 않음(실시간 아님). (아직 켜지지 않은 항목 1개)"
    );
    drop(stale);
    repo.write(
        SourceId::EntryPause,
        r#"{"active": true, "reason": "점검", "at": "2026-09-23T01:00:00+09:00"}"#,
    );
    repo.edit_snapshot(|document| {
        document["system"]["entry_paused"] = json!(true);
        document["system"]["entry_pause_reason"] = json!("점검");
    });
    let importer = imported_at(&repo, now_a());
    let paused = Context::new(&importer, &FixedProcess::gone(), now_a());
    assert_eq!(paused.onsets["ENTRY_PAUSED"].basis, "PRODUCER");
    assert_eq!(
        rfc3339_micros(paused.onsets["ENTRY_PAUSED"].at_us).unwrap(),
        "2026-09-22T16:00:00.000000Z"
    );
}

// ------------------------------------------------------ §15 review findings

/// Review S1: an onset is a producer fact only while that fact is in force —
/// a control file's time only while it says `active: true` — and an alert
/// that stays keeps the onset it began with (a re-armed switch does not flash
/// a new occurrence); a damaged export is dated when first seen, not by its
/// mtime; and an export that is unreadable for a tick does not make the
/// importer forget the alerts that export reported.
#[test]
fn alert_onsets_are_facts_in_force_and_survive_a_broken_tick() {
    let repo = LegacyRepo::full("s1-onsets");
    let importer = imported_at(&repo, now_a());
    let armed = Context::new(&importer, &FixedProcess::gone(), now_a());
    let kill = armed.onsets["KILL_SWITCH_ON"];
    assert_eq!(kill.basis, "PRODUCER");
    assert_eq!(
        rfc3339_micros(kill.at_us).unwrap(),
        "2026-09-23T02:00:00.000000Z"
    );
    let memory = armed.memory.clone();
    drop(armed);
    // Re-armed with a new activation while the alert stays: the same onset.
    repo.write(
        SourceId::KillSwitch,
        r#"{"active": true, "reason": "재점검", "activated_at": "2026-09-23T02:30:00+00:00"}"#,
    );
    let importer = imported_at(&repo, now_a());
    let rearmed = Context::with_memory(&importer, &FixedProcess::gone(), now_a(), &memory);
    assert_eq!(rearmed.onsets["KILL_SWITCH_ON"], kill);
    drop(rearmed);
    // After a restart (no memory), a released file's time is not the onset of
    // the switch the export still shows: it belongs to a past activation.
    repo.write(
        SourceId::KillSwitch,
        r#"{"active": false, "reason": "해제", "activated_at": "2026-09-20T00:00:00+00:00"}"#,
    );
    let importer = imported_at(&repo, now_a());
    let released = Context::new(&importer, &FixedProcess::gone(), now_a());
    let onset = released.onsets["KILL_SWITCH_ON"];
    assert_eq!(onset.basis, "FIRST_SEEN");
    assert_eq!(
        rfc3339_micros(onset.at_us).unwrap(),
        "2026-09-23T03:00:00.250000Z"
    );
    let section = "SECTION_BROKEN:instrument_workspaces";
    let section_onset = released.onsets[section];
    let memory = released.memory.clone();
    drop(released);

    // One tick with a damaged export: DATA_BROKEN begins at this tick, and
    // what the export reported is remembered though it is not shown.
    let path = repo.root().join(SourceId::SurfaceSnapshot.rel_path());
    let export = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{").unwrap();
    let broken_at = now_a() + 1_000_000;
    let importer = imported_at(&repo, broken_at);
    let broken = Context::with_memory(&importer, &FixedProcess::gone(), broken_at, &memory);
    assert_eq!(
        broken.onsets["DATA_BROKEN"],
        models::Onset {
            at_us: broken_at,
            basis: "FIRST_SEEN"
        }
    );
    assert!(!broken.onsets.contains_key(section));
    assert_eq!(broken.memory[section], section_onset);
    assert_eq!(broken.memory["KILL_SWITCH_ON"], onset);
    let memory = broken.memory.clone();
    drop(broken);
    // A newer export is back: the same occurrences, and the export alert that
    // cleared is forgotten.
    std::fs::write(&path, &export).unwrap();
    repo.edit_snapshot(|document| {
        document["generated_at_utc"] = json!("2026-09-23T03:01:30+00:00")
    });
    let importer = imported_at(&repo, now_a());
    let back = Context::with_memory(&importer, &FixedProcess::gone(), now_a(), &memory);
    assert_eq!(back.onsets[section], section_onset);
    assert_eq!(back.onsets["KILL_SWITCH_ON"], onset);
    assert!(!back.onsets.contains_key("DATA_BROKEN"));
    assert!(!back.memory.contains_key("DATA_BROKEN"));
}

/// Review S3: a ledger directory that cannot be listed is not "no
/// partition" — today's fill count is unknown, not 0.
#[cfg(unix)]
#[test]
fn a_ledger_directory_that_cannot_be_listed_is_not_zero_fills() {
    use std::os::unix::fs::PermissionsExt;
    let repo = LegacyRepo::full("s1-ledger-list");
    let dir = repo.root().join(stock_host::legacy_import::US_LEDGER_DIR);
    // Today's US partition (KST 2026-09-23) is absent; the directory can be
    // searched (the partition is "not found") but not listed.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o300)).unwrap();
    let built = build(&imported_at(&repo, now_a()), now_a());
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let us = &built.automation.data["markets"]["US"];
    assert_eq!(us["today_fill_count"], Value::Null);
    assert!(
        reason(us).contains(
            "2026-09-23 체결 원장 파티션 없음, 원장 디렉터리 판독 불가 — 체결 수를 세지 못함"
        ),
        "{}",
        reason(us)
    );
}

/// Review S3: a producer row passed through has its times in RFC 3339 UTC; a
/// time without an offset is null with the reason on that row; every sector
/// row names its market.
#[test]
fn passed_through_rows_have_utc_times_and_a_market() {
    let repo = LegacyRepo::full("s1-passthrough");
    repo.edit_snapshot(|document| {
        let sector = &mut document["sector_flow"]["sectors"][0];
        sector["as_of"] = json!("2026-09-22T16:10:00+09:00");
        sector["updated_at"] = json!("2026-09-22T16:10:00");
        sector["closed_at"] = json!("2026-09-22");
    });
    let built = build(&imported_at(&repo, now_a()), now_a());
    let flow = &built.sector_flow.data;
    let sector = &flow["sector_flows"]["sectors"][0];
    assert_eq!(sector["as_of"], "2026-09-22T07:10:00.000000Z");
    assert_eq!(sector["updated_at"], Value::Null);
    assert_eq!(sector["closed_at"], "2026-09-22", "a date stays a date");
    assert!(reason(sector).contains("updated_at 시간대 없음(2026-09-22T16:10:00)"));
    for (pointer, market) in [
        ("/flows/boards", "KR"),
        ("/sector_flows/sectors", "KR"),
        ("/us_sectors/live/rows", "US"),
        ("/us_sectors/daily/rows", "US"),
    ] {
        let rows = flow.pointer(pointer).and_then(Value::as_array).unwrap();
        assert!(!rows.is_empty(), "{pointer}");
        assert!(rows.iter().all(|row| row["market"] == market), "{pointer}");
    }
}

/// Review S2/S3: the importer builds the latest brief of each kind ahead
/// (the first request is served from memory) with this tick's AI date; only
/// a body that passed is kept; a new AI date is a new key; and the last
/// completed tick is the wall clock at its end, not the tick's own clock.
#[test]
fn the_importer_builds_the_latest_briefs_ahead_and_keeps_only_good_ones() {
    let repo = LegacyRepo::full("s1-prebuild");
    let mut materializer = materializer(&repo);
    let before = now_us();
    materializer.tick(now_a());
    let store = materializer.store();
    let (_, last_tick) = store.importer_status(now_us());
    assert!(last_tick.is_some_and(|at| at >= before), "{last_tick:?}");
    let catalog = store.reports();
    let catalog = catalog.as_ref().as_ref().unwrap();
    let kept: Vec<(String, bool)> = catalog
        .latest_by_kind()
        .into_iter()
        .map(|entry| {
            (
                entry.head.kind.clone(),
                store.cached_report(entry).is_some(),
            )
        })
        .collect();
    // The latest PREMARKET is the brief whose body is refused: not kept.
    assert_eq!(
        kept,
        [
            ("PREMARKET".to_string(), false),
            ("INTRADAY".to_string(), true),
            ("POSTMARKET".to_string(), true),
        ]
    );
    assert_eq!(store.report_cache().len(), 2);
    let intraday = catalog.find("2026-09-23", "INTRADAY", None).unwrap();
    let published = store.cached_report(intraday).unwrap();
    let body: Value = serde_json::from_slice(&published.body).unwrap();
    assert!(body["data"].is_object() && body["data"].get("ai").is_none());
    // A refused body is served (data null) but not kept.
    let refused = catalog.find("2026-09-23", "PREMARKET", None).unwrap();
    let served = store.report(refused).unwrap();
    let body: Value = serde_json::from_slice(&served.body).unwrap();
    assert_eq!(body["data"], Value::Null);
    assert!(store.cached_report(refused).is_none());
}

/// The event of `id` in one tick's event radar.
fn event<'a>(built: &'a Built, id: &str) -> &'a Value {
    built.events.data["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("{id}"))
}

/// Sets one public-figure post's field in the export.
fn edit_post(repo: &LegacyRepo, post_id: &str, key: &str, value: Value) {
    repo.edit_snapshot(|document| {
        let post = document["public_figure_posts"]["rows"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|post| post["post_id"] == post_id)
            .unwrap();
        post[key] = value;
    });
}

/// Review (D4, every response): a rule sentence — text a producer's rule
/// composes from the codes and numbers beside it — is not carried anywhere,
/// passed-through blocks included; the facts it restates are. A reading that
/// is no verdict keeps its text as the reason (`blank_reason`).
#[test]
fn rule_sentences_are_not_carried_in_any_response() {
    let repo = LegacyRepo::full("s1-rule-sentences");
    // The fixture's own sentences: the producer's verdict for the monetary-policy
    // post, the calendar's summary and fixed counter case.
    let verdict = "우호 조건 관측";
    let flow_sentence =
        "반도체는 가격 +1.00%(가격 1위), 외국인+기관 합산 +1.00천억원으로 강세 확인입니다.";
    repo.edit_snapshot(|document| {
        let analysis = &mut document["market_flow_analysis"];
        analysis["status"] = json!("OBSERVED");
        analysis["rows"] = json!([{
            "sector": "반도체", "return_pct": 1.0, "price_rank": 1, "total_net": 100000.0,
            "signal": "PRICE_FLOW_CONFIRMATION", "direction": "강세 확인",
            "interpretation": flow_sentence,
        }]);
        analysis["highlights"] = json!([flow_sentence]);
        analysis["headline"] = json!(flow_sentence);
    });
    let built = build(&imported_at(&repo, now_a()), now_a());
    // The sector flow's retired analysis block is gone with its producer (FIX-1021 B6).
    assert!(built.sector_flow.data.get("analysis").is_none());
    assert!(!serde_json::to_string(&built.sector_flow.data)
        .unwrap()
        .contains(flow_sentence));
    assert_eq!(
        event(&built, "FIGURE:p-medium")["reaction"]["confirmation"],
        "POSITIVE_CONFIRMED"
    );
    // Not one of these sentences reaches any model.
    let every = [
        &built.briefing,
        &built.sector_flow,
        &built.calendar,
        &built.events,
        &built.automation,
        &built.top5,
        &built.full,
        &built.index,
    ];
    for output in every {
        let text = output.data.to_string();
        for sentence in [
            verdict,
            flow_sentence,
            "CPI 가 예상치를 0.1%p 웃돌았다.",
            "확인되지 않은 해석입니다",
        ] {
            assert!(!text.contains(sentence), "{sentence}");
        }
    }
    // A reading that is no verdict: its text says why, and is kept as the reason.
    for (code, why) in [
        ("UNAVAILABLE", "반응 이력 소스 없음(UNAVAILABLE_HISTORY)"),
        (
            "NOT_COLLECTED",
            "관측 창(60일) 밖 발표라 반응을 수집하지 않습니다",
        ),
        ("PENDING", "발표 후 +30분 확인 창 관측 대기 중입니다"),
        (
            "INCOMPLETE",
            "판정 축(2년물·달러)의 +30분 봉이 결손이라 판정을 보류합니다",
        ),
    ] {
        edit_post(
            &repo,
            "p-medium",
            "reaction_reading",
            json!({"confirmation": code, "confirmation_ko": why, "axis_rows": []}),
        );
        let built = build(&imported_at(&repo, now_a()), now_a());
        let reading = &event(&built, "FIGURE:p-medium")["reaction"];
        assert!(reading.get("confirmation_ko").is_none(), "{code}");
        assert_eq!(reading["confirmation"], code);
        assert_eq!(reading["blank_reason"], why, "{code}");
    }
}

/// Real-data review (S2): a post's key points are `{topic, point}` objects and
/// its reaction's axis rows `{axis, label_ko, basis, p5, p30, gap}` — the
/// shapes are fixed (other keys pass); another shape is not shown: `null`,
/// and why.
#[test]
fn a_post_of_another_shape_is_null_with_the_reason() {
    let repo = LegacyRepo::full("s1-post-shapes");
    let original = {
        let text = std::fs::read_to_string(repo.root().join(SourceId::SurfaceSnapshot.rel_path()))
            .unwrap();
        let document: Value = serde_json::from_str(&text).unwrap();
        document["public_figure_posts"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|post| post["post_id"] == "p-high")
            .unwrap()["original_digest"]
            .clone()
    };
    // The served reading, as a producer would write it again below.
    let mut reading = event(
        &build(&imported_at(&repo, now_a()), now_a()),
        "FIGURE:p-medium",
    )["reaction"]
        .clone();
    reading["confirmation_ko"] = json!("우호 조건 관측 — …");
    // Extra keys pass.
    let mut digest = original.clone();
    digest["key_points"] = json!([{"topic": "물가", "point": "관세 25%", "evidence_id": "e1"}]);
    edit_post(&repo, "p-high", "original_digest", digest);
    reading["axis_rows"][1]["window_note"] = json!("extra keys pass");
    edit_post(&repo, "p-medium", "reaction_reading", reading.clone());
    let built = build(&imported_at(&repo, now_a()), now_a());
    assert_eq!(
        event(&built, "FIGURE:p-high")["interpretation"]["key_changes"],
        json!([{"topic": "물가", "point": "관세 25%", "evidence_id": "e1"}])
    );
    assert_eq!(
        event(&built, "FIGURE:p-medium")["reaction"]["axis_rows"][1]["window_note"],
        "extra keys pass"
    );
    // Strings (the shape a screen once assumed) are not key points.
    let mut digest = original;
    digest["key_points"] = json!(["관세 25%", "시행일 미정"]);
    edit_post(&repo, "p-high", "original_digest", digest);
    // An axis row with a text number is not an axis row.
    reading["axis_rows"][0]["p30"] = json!("-0.03");
    edit_post(&repo, "p-medium", "reaction_reading", reading);
    let built = build(&imported_at(&repo, now_a()), now_a());
    let high = event(&built, "FIGURE:p-high");
    assert_eq!(high["interpretation"]["key_changes"], Value::Null);
    assert!(
        reason(&high["interpretation"])
            .contains("원문 핵심 판단(key_points)이 {topic, point} 객체 목록이 아님 — 싣지 않음")
    );
    let reading = &event(&built, "FIGURE:p-medium")["reaction"];
    assert_eq!(reading["axis_rows"], Value::Null);
    assert!(reason(reading).contains(
        "반응 축 행(axis_rows)이 {axis, label_ko, basis, p5, p30, gap} 모양이 아님 — 싣지 않음"
    ));
    assert_eq!(reading["confirmation"], "POSITIVE_CONFIRMED");
}

/// FIX-1025 (정민님 2026-10-25 "수급 … 단위도 제대로 하자"): the board flows' z-scores and the
/// producer's `foreign_cum{5,20}_krw` are KIS net-bought **quantities** (thousand shares); the
/// board row carries them as `*_kshares` with `qty_unit` and says what its z-scores are. The won
/// sums are the KR market totals' (`refdata`, next test), never these.
#[test]
fn board_flows_carry_quantity_z_scores_and_thousand_share_sums() {
    assert_eq!(
        briefing::KIS_INVESTOR_FLOW_CONTRACT,
        python()["investor_flow_contract"],
        "the Python producer's contract string"
    );
    let repo = LegacyRepo::full("s1-flow-units");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let flows = &built.sector_flow.data["flows"];
    assert_eq!(
        flows["source_contract"],
        briefing::KIS_INVESTOR_FLOW_CONTRACT
    );
    for board in flows["boards"].as_array().unwrap() {
        assert_eq!(board["qty_unit"], "THOUSAND_SHARES", "{board}");
        assert_eq!(board["qty_unit_verified"], true);
        assert!(
            board["z_basis"]
                .as_str()
                .unwrap()
                .contains("순매수 수량(천주) 20거래일 z-점수")
        );
        assert!(board.get("blank_reason").is_none());
        // The producer's misleading name does not reach the surface.
        assert!(board.get("foreign_cum5_krw").is_none(), "{board}");
    }
    assert_eq!(flows["boards"][0]["foreign_cum5_kshares"], 61529.0);
    assert_eq!(flows["boards"][0]["foreign_cum20_kshares"], 153239.0);
    for (contract, why) in [
        (
            json!("kis_investor_trend.v1"),
            "수량 단위 확인 안 됨 — 수급 원천 kis_investor_trend.v1 의 단위 문서 없음",
        ),
        (
            Value::Null,
            "수량 단위 확인 안 됨 — 수급 원천(source_contract) 표기 없음",
        ),
    ] {
        repo.edit_snapshot(|document| {
            document["market_flows"]["source_contract"] = contract.clone()
        });
        let built = build(&imported_at(&repo, now_a()), now_a());
        for board in built.sector_flow.data["flows"]["boards"]
            .as_array()
            .unwrap()
        {
            assert_eq!(board["qty_unit"], Value::Null, "{contract}");
            assert_eq!(board["qty_unit_verified"], false);
            assert_eq!(board["z_basis"], Value::Null);
            assert_eq!(board["blank_reason"], why);
            assert_eq!(board["qty_unit_blank_reason"]["text"], why);
        }
    }
}

/// FIX-1025: each board row's won sums come from the KR market totals the producer wrote
/// (`market_investor_flow.v1`, KIS `FHPTJ04040000` amounts in million won): 5- and 20-session
/// foreign and institution sums × 1,000,000 with `unit: "KRW"` verified, `amount_session` = the
/// last settled row. A file written before the units were verified (placeholder words, unverified)
/// reads the same — the TR decides the unit; a producer claiming another verified unit, a short
/// history or a missing file leaves the sums `null` with why.
#[test]
fn board_flows_sum_the_market_totals_in_won() {
    use stock_host::surface_http::refdata::{self, RefFiles};
    let repo = LegacyRepo::full("s1-flow-amounts");
    let built = build(&imported_at(&repo, now_a()), now_a());
    let fixture: Value = serde_json::from_slice(
        &std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/refdata/sources/KR_market.json"),
        )
        .unwrap(),
    )
    .unwrap();
    // The producer and the surface state one unit sentence.
    assert_eq!(fixture["unit_note"], refdata::MARKET_FLOW_UNIT_BASIS);
    let target = repo.root().join(refdata::KR_MARKET_FLOW_REL);
    std::fs::create_dir_all(target.parent().unwrap()).unwrap();
    let materialize = |doc: &Value| {
        std::fs::write(&target, serde_json::to_vec(doc).unwrap()).unwrap();
        let mut files = RefFiles::new(repo.root());
        files.poll();
        let mut flow = built.sector_flow.clone();
        files.augment_sector_flow(&mut flow);
        flow
    };
    let mut legacy = fixture.clone();
    legacy["qty_unit"] = json!("SHARES");
    legacy["qty_unit_verified"] = json!(false);
    legacy["value_unit"] = json!("KIS_TR_PBMN");
    legacy["value_unit_verified"] = json!(false);
    for doc in [&fixture, &legacy] {
        let flow = materialize(doc);
        let market = &flow.data["investor_market"];
        assert_eq!(market["value_unit"], "KRW_MILLION");
        assert_eq!(market["value_unit_verified"], true);
        assert_eq!(market["qty_unit"], "THOUSAND_SHARES");
        assert_eq!(market["qty_unit_verified"], true);
        assert_eq!(market["unit_note"], refdata::MARKET_FLOW_UNIT_BASIS);
        for board in flow.data["flows"]["boards"].as_array().unwrap() {
            assert_eq!(board["unit"], "KRW", "{board}");
            assert_eq!(board["unit_verified"], true);
            assert_eq!(board["unit_basis"], refdata::MARKET_FLOW_UNIT_BASIS);
            assert_eq!(board["amount_session"], "2026-09-02");
            // Fixture rows (million won): foreign 5 = 192,500 · 20 = 213,500, institution −21,000.
            assert_eq!(board["foreign_cum5_krw"], 192_500.0e6);
            assert_eq!(board["foreign_cum20_krw"], 213_500.0e6);
            assert_eq!(board["institution_cum5_krw"], -21_000.0e6);
            assert_eq!(board["institution_cum20_krw"], -21_000.0e6);
        }
    }

    let mut wrong = fixture.clone();
    wrong["value_unit"] = json!("KRW");
    let flow = materialize(&wrong);
    assert_eq!(flow.data["investor_market"]["value_unit"], Value::Null);
    assert!(
        flow.data["investor_market"]["value_unit_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .contains("생산자가 검증했다는 단위(KRW)가 대조된 단위(백만원)와 다름")
    );
    let board = &flow.data["flows"]["boards"][0];
    assert_eq!(board["foreign_cum5_krw"], Value::Null);
    assert_eq!(board["unit_verified"], false);
    assert!(
        board["foreign_cum5_krw_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .starts_with("금액 단위를 정하지 못해 합을 싣지 않음")
    );

    let mut short = fixture.clone();
    for b in short["boards"].as_array_mut().unwrap() {
        let rows = b["rows"].as_array_mut().unwrap();
        rows.drain(..rows.len() - 7);
    }
    let flow = materialize(&short);
    let board = &flow.data["flows"]["boards"][0];
    assert_eq!(board["foreign_cum5_krw"], 192_500.0e6);
    assert_eq!(board["foreign_cum20_krw"], Value::Null);
    assert_eq!(board["foreign_cum20_krw_blank_reason"]["code"], "NOT_READY");
    assert_eq!(board["foreign_cum20_krw_blank_reason"]["have"], 7);
    assert_eq!(board["foreign_cum20_krw_blank_reason"]["need"], 20);

    std::fs::remove_file(&target).unwrap();
    let mut files = RefFiles::new(repo.root());
    files.poll();
    let mut flow = built.sector_flow.clone();
    files.augment_sector_flow(&mut flow);
    let board = &flow.data["flows"]["boards"][0];
    assert_eq!(board["foreign_cum5_krw"], Value::Null);
    assert_eq!(board["amount_session"], Value::Null);
    assert!(
        board["foreign_cum5_krw_blank_reason"]["text"]
            .as_str()
            .unwrap()
            .starts_with("시장 투자자 순매수 금액 없음 — ")
    );
    reasoned("sector_flow without the market totals", &flow.data);
}

/// The briefing's data-state line carries the US break verification counts the system
/// page reads (`system_ext::break_verification_brief`, one reader): the runner-universe
/// queue, every lane and the job's as-of. A view without them says so, never zero.
#[test]
fn the_briefing_header_carries_the_break_verification_counts() {
    let repo = LegacyRepo::full("break-counts");
    let dir = repo.root().join(system_ext::BREAK_VERIFICATION_REL);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("US.pending.count.json"),
        serde_json::to_vec(&json!({
            "market": "US", "as_of": "2026-10-10", "pending": 1, "pending_all_sessions": 1090,
            "allow_file": "C:/stock/data/state/us_universe/US_LIQUIDITY_FLOOR@2026-10-06.json",
            "flagged_by_reason": {"PENDING_VERIFICATION": 1090}, "verdict_rows": 93,
        }))
        .unwrap(),
    )
    .unwrap();
    let importer = imported_at(&repo, now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let mut reader = SystemReader::new(repo.root());
    reader.poll(now_a());
    let counts = system_ext::break_verification_brief(&reader);
    let joined = briefing::briefing(&View::new(&ctx, &names).with_break_verification(&counts));
    let us = &joined.data["header"]["break_verification"]["markets"]["US"];
    assert_eq!(us["queue_pending"], 1);
    assert_eq!(us["queue_universe"], "US_LIQUIDITY_FLOOR@2026-10-06.json");
    assert_eq!(us["all_pending"], 1090);
    assert_eq!(us["as_of"], "2026-10-10");
    assert!(
        us.get("flagged_by_reason").is_none(),
        "the system page keeps the detail"
    );

    let plain = briefing::briefing(&View::new(&ctx, &names));
    let header = &plain.data["header"]["break_verification"];
    assert_eq!(header["markets"], json!({}));
    assert!(header["blank_reason"].is_string());
}
