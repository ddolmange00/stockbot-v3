//! `ui.briefing.v1` `session_briefs` (plan/UI.md §15 note 2026-09-27): the
//! per-market, per-phase session briefs the Python producer writes
//! (`sources/session_briefs`, made by `gen_session_briefs.py` through the
//! real producer). Goldens at the two fixture clocks, then the contract cases:
//! a distinct brief per tab, the default phase, the producer's staleness
//! rule, the joined citations, and honest absence / damage.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use legacy_repo::{LegacyRepo, fixtures, now_a, now_b};
use serde_json::{Value, json};
use stock_host::legacy_import::py::parse_iso_text;
use stock_host::surface_http::session_briefs::{DIR, SessionBriefs};

fn golden(name: &str, actual: &Value) {
    let path = fixtures().join("golden").join(format!("{name}.json"));
    if std::env::var_os("STOCK_HOST_UPDATE_GOLDEN").is_some() {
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
    assert_eq!(&expected, actual, "golden {name} differs");
}

fn projected(repo: &LegacyRepo, now: i64) -> Value {
    let (block, files) = SessionBriefs::read(repo.root()).project(now);
    let files: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({"name": file.name, "path": file.path, "status": file.status.code(),
                   "blank_reason": file.blank_reason})
        })
        .collect();
    json!({"data": block, "files": files})
}

fn market<'a>(block: &'a Value, market: &str) -> &'a Value {
    &block["data"]["markets"][market]
}

/// SB-52: every `null` the block publishes carries its reason.
fn reasoned(name: &str, block: &Value) {
    let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&block["data"]);
    assert!(
        unreasoned.is_empty(),
        "{name}: null without a reason at {unreasoned:?}"
    );
}

#[test]
fn session_briefs_match_their_goldens() {
    let repo = LegacyRepo::full("sb-golden");
    for (name, now) in [
        ("session_briefs_now_a", now_a()),
        ("session_briefs_now_b", now_b()),
    ] {
        let block = projected(&repo, now);
        reasoned(name, &block);
        golden(name, &block);
    }
}

#[test]
fn each_tab_has_its_own_brief_and_its_latest_phase_by_default() {
    let repo = LegacyRepo::full("sb-tabs");
    let block = projected(&repo, now_a());
    let kr = market(&block, "KR");
    let us = market(&block, "US");
    let all = market(&block, "ALL");
    assert_eq!(kr["session_date"], "2026-09-23");
    assert_eq!(
        us["session_date"], "2026-09-22",
        "US session date is New York's"
    );
    assert_eq!(kr["default_phase"], "INTRADAY");
    assert_eq!(us["default_phase"], "CLOSE");
    assert_eq!(all["default_phase"], "PRE");
    let headline = |m: &Value| {
        let phase = m["default_phase"].as_str().unwrap();
        m["phases"][phase]["brief"]["headline"]["text"].clone()
    };
    let texts = [headline(kr), headline(us), headline(all)];
    assert!(texts.iter().all(Value::is_string));
    assert!(
        texts[0] != texts[1] && texts[1] != texts[2] && texts[0] != texts[2],
        "통합·국장·미장 are three different briefs: {texts:?}"
    );
    // The KR tab's sections read the KR market; overnight US is an input section only.
    let kr_brief = &kr["phases"]["INTRADAY"]["brief"];
    let roles: Vec<(String, String)> = kr_brief["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["input"].as_str().unwrap().to_string(),
                row["role"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert!(roles.contains(&("kr_index".into(), "PRIMARY".into())));
    assert!(roles.contains(&("us_index".into(), "INPUT".into())));
    assert!(!roles.iter().any(|(input, _)| input == "us_news"));
    // The compact title line: session, exchange clock, newest input, counted gaps.
    let header = &kr_brief["header"];
    assert_eq!(header["session_date"], "2026-09-23");
    assert_eq!(header["calendar"], "XKRX");
    assert_eq!(header["timezone"], "Asia/Seoul");
    assert_eq!(header["inputs_as_of"], "2026-09-23T01:55:00.000000Z");
    assert_eq!(header["stale_input_count"], 0);
    assert_eq!(header["absent_input_count"], 1);
    assert_eq!(header["absent_inputs"], json!(["국장 러너(섀도)"]));
    assert_eq!(
        us["phases"]["CLOSE"]["brief"]["header"]["timezone"],
        "America/New_York"
    );
}

#[test]
fn a_brief_older_than_the_current_phase_is_stale_by_the_producers_rule() {
    let repo = LegacyRepo::full("sb-stale");
    let block = projected(&repo, now_a());
    let kr = &market(&block, "KR")["phases"];
    // 장전 ran until the open (00:00Z); at 03:02Z it is past its phase.
    assert_eq!(
        kr["PRE"]["brief"]["valid_until"],
        "2026-09-23T00:00:00.000000Z"
    );
    assert_eq!(kr["PRE"]["brief"]["stale"], true);
    assert!(
        kr["PRE"]["brief"]["stale_reason"]
            .as_str()
            .unwrap()
            .contains("2026-09-23 09:00:00 KST")
    );
    assert_eq!(kr["INTRADAY"]["brief"]["stale"], false);
    assert_eq!(kr["INTRADAY"]["brief"]["stale_reason"], Value::Null);
    assert_eq!(kr["CLOSE"]["status"], "MISSING");
    assert_eq!(kr["CLOSE"]["brief"], Value::Null);
    // 통합 has only its 장전: still the default, shown stale.
    assert_eq!(
        market(&block, "ALL")["phases"]["PRE"]["brief"]["stale"],
        true
    );
    // Exactly at valid_until the phase is over.
    let edge = projected(&repo, parse_iso_text("2026-09-23T06:30:00Z").unwrap());
    assert_eq!(
        market(&edge, "KR")["phases"]["INTRADAY"]["brief"]["stale"],
        true
    );
}

#[test]
fn an_absent_explanation_is_a_gap_with_the_producers_reason() {
    let repo = LegacyRepo::full("sb-gap");
    let block = projected(&repo, now_a());
    let pre = &market(&block, "KR")["phases"]["PRE"]["brief"];
    assert_eq!(pre["status"], "LLM_UNAVAILABLE");
    assert_eq!(pre["headline"], Value::Null);
    assert_eq!(pre["sections"], json!([]));
    assert_eq!(pre["ai"], Value::Null);
    assert!(pre["status_reason"].as_str().unwrap().contains("ollama"));
    assert!(!pre["gaps"].as_array().unwrap().is_empty());
}

#[test]
fn citations_are_joined_to_their_facts_with_provenance() {
    let repo = LegacyRepo::full("sb-cite");
    let block = projected(&repo, now_a());
    let brief = &market(&block, "KR")["phases"]["INTRADAY"]["brief"];
    let section = brief["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["input"] == "kr_index")
        .unwrap();
    let fact = &section["facts"][0];
    assert_eq!(fact["fact_id"], "kr_index.kr_mkt_kospi_last");
    assert_eq!(fact["basis"], "LIVE");
    assert_eq!(fact["value"], 3451.0);
    assert_eq!(fact["as_of"], "2026-09-23T01:55:00.000000Z");
    assert_eq!(fact["as_of_date"], Value::Null);
    assert_eq!(fact["source"], "lake features MKT:KR");
    // A date-only as-of stays a date, apart from the instants.
    let dated = brief["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["facts"].as_array().unwrap())
        .find(|f| f["as_of_date"].is_string())
        .expect("a daily fact");
    assert_eq!(dated["as_of"], Value::Null);
}

fn phase_file(repo: &LegacyRepo, rel: &str) -> std::path::PathBuf {
    repo.root().join(DIR).join(rel)
}

fn only_file(dir: &std::path::Path) -> std::path::PathBuf {
    std::fs::read_dir(dir)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

#[test]
fn a_damaged_or_foreign_brief_is_unreadable_not_empty() {
    let repo = LegacyRepo::full("sb-damage");
    let dir = phase_file(&repo, "KR/2026-09-23/INTRADAY");
    let original = only_file(&dir);
    let doc: Value = serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();

    // A newer sequence that is not JSON: the newest wins and reads UNREADABLE.
    let broken = dir.join("0002_sb_00000000000000000000aaaa.json");
    std::fs::write(&broken, b"{not json").unwrap();
    let block = projected(&repo, now_a());
    let entry = &market(&block, "KR")["phases"]["INTRADAY"];
    assert_eq!(entry["status"], "UNREADABLE");
    assert_eq!(entry["brief"], Value::Null);
    assert!(entry["blank_reason"].is_string());
    // The phase is no longer the default; 장전 (the only readable one) is.
    assert_eq!(market(&block, "KR")["default_phase"], "PRE");

    // A cited fact that is not in the brief's facts breaks the contract.
    let mut invented = doc.clone();
    invented["explanation"]["headline"]["fact_ids"] = json!(["kr_index.invented"]);
    std::fs::write(&broken, invented.to_string()).unwrap();
    let block = projected(&repo, now_a());
    let entry = &market(&block, "KR")["phases"]["INTRADAY"];
    assert_eq!(entry["status"], "UNREADABLE");
    assert!(
        entry["blank_reason"]
            .as_str()
            .unwrap()
            .contains("kr_index.invented")
    );

    // A brief filed under another market's path is refused.
    let mut foreign = doc;
    foreign["market"] = json!("US");
    std::fs::write(&broken, foreign.to_string()).unwrap();
    let block = projected(&repo, now_a());
    assert_eq!(
        market(&block, "KR")["phases"]["INTRADAY"]["status"],
        "UNREADABLE"
    );
}

#[test]
fn a_new_sequence_replaces_the_shown_brief_on_the_next_refresh() {
    let repo = LegacyRepo::full("sb-seq");
    let dir = phase_file(&repo, "US/2026-09-22/CLOSE");
    let original = only_file(&dir);
    let mut reader = SessionBriefs::new(repo.root());
    reader.refresh();
    let (first, _) = reader.project(now_a());
    let mut doc: Value =
        serde_json::from_str(&std::fs::read_to_string(&original).unwrap()).unwrap();
    doc["sequence"] = json!(2);
    doc["brief_id"] = json!("sb_00000000000000000000bbbb");
    doc["explanation"]["headline"]["text"] = json!("두 번째 순번");
    std::fs::write(
        dir.join("0002_sb_00000000000000000000bbbb.json"),
        doc.to_string(),
    )
    .unwrap();
    reader.refresh();
    let (second, _) = reader.project(now_a());
    let headline = |block: &Value| {
        block["markets"]["US"]["phases"]["CLOSE"]["brief"]["headline"]["text"].clone()
    };
    assert_ne!(headline(&first), json!("두 번째 순번"));
    assert_eq!(headline(&second), json!("두 번째 순번"));
    assert_eq!(
        second["markets"]["US"]["phases"]["CLOSE"]["brief"]["sequence"],
        2
    );
}

#[test]
fn no_store_is_missing_with_the_reason_never_an_empty_brief() {
    let repo = LegacyRepo::empty("sb-none");
    let block = projected(&repo, now_a());
    reasoned("session_briefs (no store)", &block);
    for name in ["ALL", "KR", "US"] {
        let m = market(&block, name);
        assert_eq!(m["session_date"], Value::Null);
        assert_eq!(m["default_phase"], Value::Null);
        assert!(m["blank_reason"].as_str().unwrap().contains("생산 전"));
        for phase in ["PRE", "INTRADAY", "CLOSE"] {
            assert_eq!(m["phases"][phase]["status"], "MISSING");
        }
    }
    let files = block["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    assert!(files.iter().all(|f| f["status"] == "MISSING"));
}
