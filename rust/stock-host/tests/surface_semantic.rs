//! `plan/UI.md` §24 — the semantic overlays joined onto the briefing
//! (`ui.event_radar.v1`, `ui.calendar.v1`) and the instrument page
//! (`ui.instrument_overview.v1` news tab), over the overlay files the real
//! Python producers wrote for the stage-1 and §19 fixtures
//! (`tests/fixtures/semantic/gen_semantic_sources.py`).
//!
//! Goldens live in `tests/fixtures/semantic/golden/`; set
//! `STOCK_HOST_UPDATE_GOLDEN=1` to rewrite them, then review the diff by eye.
//! Besides the goldens: the join fills the slots only with the producer's own
//! facts (labelled explanation, spans, declared rule), an absent / unreadable
//! overlay or an unavailable LLM stays a stated gap, and the importer thread
//! publishes the joined models.

#[path = "support/legacy_repo.rs"]
mod legacy_repo;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use legacy_repo::{FixedProcess, LegacyRepo, now_a};
use serde_json::{Value, json};
use stock_host::legacy_import::Importer;
use stock_host::surface_http::analysis::{self, overview};
use stock_host::surface_http::briefing::{self, NameIndex, View};
use stock_host::surface_http::envelope::SourceFile;
use stock_host::surface_http::hub::Hub;
use stock_host::surface_http::materializer::{Materializer, Model, ProcessFacts};
use stock_host::surface_http::models::{Context, ModelOutput};
use stock_host::surface_http::semantic::{self, SemanticOverlay, SemanticReader};

const LABEL: &str = "AI 해석 — 매매 판단 아님";
const CLASSIFIED: &str = "AI 분류 — 매매 판단 아님";

#[test]
fn economic_reading_is_producer_owned_and_rejects_wrong_event_value_or_authority() {
    let cases: Value = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("macro_economic_reading_cases.json")).unwrap(),
    )
    .unwrap();
    for case in cases.as_array().unwrap() {
        let item = case["item"].as_object().unwrap();
        let mut row = json!({"id": case["event_id"], "blank_reason": null});
        semantic::apply_calendar(&mut row, semantic::Lookup::Found(item));
        assert_eq!(
            row["release_reading"]["economic_reading"],
            item["release_reading"]["economic_reading"]
        );
        if item["release_reading"]["economic_reading"]["labor_context"].is_object() {
            for change in ["authority", "policy", "hash", "capture", "period", "regime"] {
                let mut bad = case["item"].clone();
                let labor = &mut bad["release_reading"]["economic_reading"]["labor_context"];
                match change {
                    "authority" => labor["authority"] = json!("LIVE_DECISION"),
                    "policy" => labor["rule_version"] = json!("future"),
                    "hash" => labor["raw_sha256"] = json!("other-capture"),
                    "capture" => labor["captured_at_utc"] = json!("2026-08-12T12:33:00Z"),
                    "period" => labor["data_period"] = json!("2026-08"),
                    _ => labor["regime_status"] = json!("RECESSION_CONFIRMED"),
                }
                let mut rejected = json!({"id": case["event_id"], "blank_reason": null});
                semantic::apply_calendar(
                    &mut rejected,
                    semantic::Lookup::Found(bad.as_object().unwrap()),
                );
                let economic = &rejected["release_reading"]["economic_reading"];
                assert_eq!(
                    economic["observation"],
                    item["release_reading"]["economic_reading"]["observation"]
                );
                assert!(economic["labor_context"].is_null(), "{change}");
                assert!(economic["raw_labor_context"].is_object());
                assert!(economic["labor_context_blank_reason"].is_string());
            }
        }
        if case["case"] != "missing_receipt" {
            for change in ["event", "value", "unit", "authority", "policy"] {
                let mut bad = case["item"].clone();
                let economic = &mut bad["release_reading"]["economic_reading"];
                match change {
                    "event" => economic["event_id"] = json!("different-event"),
                    "value" => economic["observation"]["value"] = json!(999),
                    "unit" => economic["observation"]["unit"] = json!("% YoY"),
                    "authority" => economic["authority"] = json!("LIVE_DECISION"),
                    _ => economic["rule_version"] = json!("unknown-future-policy"),
                }
                let mut rejected = json!({"id": case["event_id"], "blank_reason": null});
                semantic::apply_calendar(
                    &mut rejected,
                    semantic::Lookup::Found(bad.as_object().unwrap()),
                );
                assert!(
                    rejected["release_reading"]["economic_reading"].is_null(),
                    "{change}"
                );
                assert!(rejected["release_reading"]["raw_economic_reading"].is_object());
                assert!(rejected["release_reading"]["economic_reading_blank_reason"].is_string());
            }
        }
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/semantic")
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
    assert_eq!(
        &expected, actual,
        "golden {name} differs — rerun with STOCK_HOST_UPDATE_GOLDEN=1 and review"
    );
}

const FILES: [(&str, &str); 4] = [
    ("disclosure_semantic.json", semantic::DISCLOSURES_REL),
    ("news_semantic.json", semantic::NEWS_REL),
    ("calendar_semantic.json", semantic::CALENDAR_REL),
    ("figure_semantic.json", semantic::FIGURES_REL),
];

/// The legacy stage-1 root, the §19 analyses and the four overlays.
fn repo(tag: &str) -> LegacyRepo {
    let repo = LegacyRepo::full(tag);
    for (name, rel) in FILES {
        let to = repo.root().join(rel);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(fixtures().join(name), to).unwrap();
    }
    let analyses = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/analysis/sources/company_analysis");
    let lake = repo.root().join("data").join(stock_analysis::ANALYSIS_LAKE);
    for entry in std::fs::read_dir(analyses).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().to_string();
        let market = name.split_once('_').map(|(m, _)| m.to_string()).unwrap();
        let text = std::fs::read_to_string(entry.path()).unwrap();
        let report = stock_analysis::deep::put(&lake, &market, vec![text], "fixture", 1).unwrap();
        assert!(report.refused.is_empty(), "{name}: {:?}", report.refused);
    }
    repo
}

fn overlay(root: &Path) -> Arc<SemanticOverlay> {
    let mut reader = SemanticReader::new(root);
    reader.poll();
    reader.overlay()
}

/// `(calendar, event radar)` of one tick joined with `overlay`.
fn briefing_outputs(repo: &LegacyRepo, overlay: &SemanticOverlay) -> (ModelOutput, ModelOutput) {
    let mut importer = Importer::new(repo.root());
    importer.poll_at(now_a());
    let ctx = Context::new(&importer, &FixedProcess::gone(), now_a());
    let s = &importer.sources;
    let names = NameIndex::build(&s.kr_master.outcome, &s.us_master.outcome);
    let view = View::new(&ctx, &names).with_semantic(overlay);
    // The runner's KR interest: every symbol of the fixture's earnings calendar.
    let kr_interest = ["005930", "000660", "035720"].map(String::from);
    (
        briefing::calendar(&view, &kr_interest),
        briefing::event_radar(&view),
    )
}

/// `(calendar, event radar)` data of one tick joined with `overlay`.
fn briefing_models(repo: &LegacyRepo, overlay: &SemanticOverlay) -> (Value, Value) {
    let (calendar, events) = briefing_outputs(repo, overlay);
    (calendar.data, events.data)
}

/// A golden = `data` + `source.files` (the shape the desk fixtures wrap).
fn recorded(data: &Value, files: &[SourceFile]) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "name": file.name, "path": file.path,
                "status": file.status.code(), "blank_reason": file.blank_reason,
            })
        })
        .collect();
    json!({"data": data, "files": files})
}

fn news_item<'a>(events: &'a Value, url: &str) -> &'a Value {
    events["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "NEWS" && item["source"]["url"] == url)
        .unwrap_or_else(|| panic!("no news {url}"))
}

fn row<'a>(calendar: &'a Value, id: &str) -> &'a Value {
    calendar["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("no row {id}"))
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The KR instrument news tab joined with `overlay` — the desk path where a
/// disclosure row and its semantic join live. (The briefing event radar lists
/// no disclosure since its feed, the Python watchlist collector, is retired.)
fn kr_news(repo: &LegacyRepo, overlay: &SemanticOverlay) -> Value {
    let inst = analysis::instrument(Some("KR"), Some("005930")).unwrap();
    overview::read_joined(
        repo.root(),
        &NameIndex::default(),
        overlay,
        &inst,
        overview::Section::News,
    )
    .unwrap()
    .0
}

/// The KR disclosure the fixture's semantic file fully covers (document, facts, digest).
const KR_DISCLOSURE: &str = "DISC:KR:20260724000625";

fn disclosure<'a>(news: &'a Value, id: &str) -> &'a Value {
    news["body"]["disclosures"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("no disclosure {id}"))
}

/// The briefing event radar lists no disclosure (retired feed) and says why.
fn no_radar_disclosures(events: &Value) {
    assert!(
        events["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["type"] != "DISCLOSURE")
    );
    assert_eq!(
        events["sources"]["watchlist_disclosures"]["health"],
        "RETIRED_PRODUCER"
    );
}

#[test]
fn golden_semantic_joins_for_both_markets() {
    let repo = repo("sem-golden");
    let overlay = overlay(repo.root());
    let (calendar, events) = briefing_outputs(&repo, &overlay);
    // SB-52: the joined briefing models carry a reason beside every null — the builders' and the
    // join's own (a cell the join fills drops the builder's reason).
    for (name, data) in [("calendar", &calendar.data), ("event_radar", &events.data)] {
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(data);
        assert!(
            unreasoned.is_empty(),
            "{name} (semantic): null without a reason at {unreasoned:?}"
        );
    }
    golden(
        "calendar_semantic_now_a",
        &recorded(&calendar.data, &calendar.files),
    );
    golden(
        "event_radar_semantic_now_a",
        &recorded(&events.data, &events.files),
    );
    let names = NameIndex::default();
    for (market, symbol, tag) in [("KR", "005930", "kr"), ("US", "NVDA", "us")] {
        let inst = analysis::instrument(Some(market), Some(symbol)).unwrap();
        let (data, files) = overview::read_joined(
            repo.root(),
            &names,
            &overlay,
            &inst,
            overview::Section::News,
        )
        .unwrap();
        assert!(files.iter().any(|file| file.name == "disclosure_semantic"));
        let files: Vec<SourceFile> = files
            .into_iter()
            .map(|mut file| {
                // The analysis file is named by its absolute path — pin it repo-relative.
                file.path = file.path.replace('\\', "/");
                if let Some(at) = file.path.find("data/observe/") {
                    file.path = file.path[at..].to_string();
                }
                file
            })
            .collect();
        golden(
            &format!("instrument_news_semantic_{tag}"),
            &recorded(&data, &files),
        );
        // SB-52, as the briefing joins above: the instrument page's news model with the overlays
        // joined says why every blank is blank (asserted after the golden so a regeneration
        // still writes it).
        let unreasoned = stock_host::surface_http::blank::reasonless_nulls(&data);
        assert!(
            unreasoned.is_empty(),
            "instrument news {tag} (semantic): null without a reason at {unreasoned:?}"
        );
    }
}

#[test]
fn calendar_carries_measurement_proof_and_keeps_rejected_values_blank() {
    let repo = repo("sem-reaction-proof");
    let path = repo.root().join(semantic::CALENDAR_REL);
    let mut document: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let proof = json!({
        "schema": "macro_reaction_validation.v1", "scope": "RECORDED_RECEIPT",
        "status": "PARTIAL", "status_label": "일부 측정 근거만 충족",
        "verification_limit": "원천 응답 독립 재검증 미포함"
    });
    let reading = &mut document["items"]["US:BLS:CPI:2026-09-11"]["release_reading"];
    reading["reaction_validation"] = proof.clone();
    reading["codes"] = json!({"policy_version": "macro-interpretation.v3.reaction_receipt",
                              "confirmation": "REACTION_UNVERIFIED"});
    reading["numbers"] = json!({"actual": 0.2, "consensus": null, "surprise": null, "revision": 0,
        "unit": "% MoM", "previous": null, "previous_initial": 0.4, "previous_revised": 0.3,
        "model_nowcast": null, "model_nowcast_raw": 0.9,
        "model_nowcast_unavailable_reason": "모델 예측이 발표 뒤에 수집됨"});
    reading["reactions"] = json!([{
        "axis": "US2Y", "measurement": {"unit": "PERCENT", "measurement_kind": "SIGNED_PRICE_RETURN_PROXY"},
        "windows": [{"minutes": 30, "change_pct": null, "raw_value": -7,
                     "reason": "MEASUREMENT_UNIT_OR_SOURCE_MISMATCH"}]
    }]);
    std::fs::write(&path, serde_json::to_string(&document).unwrap()).unwrap();
    let overlay = overlay(repo.root());
    let (calendar, _) = briefing_models(&repo, &overlay);
    let calendar_row = row(&calendar, "US:BLS:CPI:2026-09-11");
    assert_eq!(
        calendar_row["interpretation"]["confirmation"],
        "REACTION_UNVERIFIED"
    );
    assert!(calendar_row["interpretation"]["surprise"].is_null());
    assert_eq!(calendar_row["actual"], 0.2);
    assert_eq!(calendar_row["unit"], "% MoM");
    assert_eq!(calendar_row["previous"]["initial"], 0.4);
    assert_eq!(calendar_row["previous"]["revised"], 0.3);
    assert!(calendar_row["previous"]["value"].is_null());
    assert!(calendar_row["expected"]["model_nowcast"].is_null());
    assert!(calendar_row["expected"]["survey_consensus"].is_null());
    let reading = &calendar_row["release_reading"];
    assert_eq!(reading["reaction_validation"], proof);
    assert!(
        reading["blank_reason"]
            .as_str()
            .unwrap()
            .contains("모델 예측이 발표 뒤")
    );
    assert_eq!(reading["reactions"][0]["measurement"]["unit"], "PERCENT");
    assert!(reading["reactions"][0]["windows"][0]["change_pct"].is_null());
    assert_eq!(reading["reactions"][0]["windows"][0]["raw_value"], -7);
    document["items"]["US:BLS:CPI:2026-09-11"]["release_reading"]["codes"]["policy_version"] =
        json!("unsupported-policy");
    std::fs::write(&path, serde_json::to_string(&document).unwrap()).unwrap();
    let changed = self::overlay(repo.root());
    let (calendar, _) = briefing_models(&repo, &changed);
    let calendar_row = row(&calendar, "US:BLS:CPI:2026-09-11");
    assert!(calendar_row["interpretation"].is_null());
    assert_eq!(calendar_row["release_reading"]["reactions"], json!([]));
    assert_eq!(
        calendar_row["release_reading"]["raw_reactions"][0]["windows"][0]["raw_value"],
        -7
    );
}

#[test]
fn the_join_carries_the_producers_facts_and_labelled_explanation_only() {
    let repo = repo("sem-facts");
    let overlay = overlay(repo.root());
    let (calendar, events) = briefing_models(&repo, &overlay);

    // KR disclosure (instrument news tab — the radar's disclosure feed is
    // retired): the original's facts with spans, the AI summary and the
    // producer's labelled explanation fill the empty slots; its reasons go.
    no_radar_disclosures(&events);
    let news = kr_news(&repo, &overlay);
    let dart = disclosure(&news, KR_DISCLOSURE);
    let interp = &dart["interpretation"];
    assert_eq!(interp["direction_risk"]["label"], LABEL);
    assert_eq!(interp["direction_risk"]["basis"], "AI_EXPLANATION");
    // The direction is the calibrated classifier's label, with its confidence
    // and the threshold it cleared — not a generated sentence.
    let risk = &interp["direction_risk"];
    assert_eq!(risk["stance_label"], CLASSIFIED);
    assert_eq!(risk["stance_status"], "DECIDED");
    assert_eq!(risk["stance"], "긍정적");
    assert_eq!(risk["stance_confidence"], 0.92);
    assert_eq!(risk["stance_threshold"], 0.7);
    assert!(risk["stance_evidence"].is_null());
    assert_eq!(interp["meaning"]["basis"], "DOCUMENT");
    let facts = interp["facts"].as_array().unwrap();
    assert!(!facts.is_empty());
    assert!(
        facts
            .iter()
            .all(|fact| fact["span"].as_array().is_some_and(|span| span.len() == 2))
    );
    assert!(!interp["key_changes"].is_null());
    let reason = text(&interp["blank_reason"]);
    for gone in [
        "원문 추출 사실 없음",
        "원문 AI 요약 없음",
        "방향·리스크 판단 없음 — 생산자 미제공",
    ] {
        assert!(!reason.contains(gone), "{reason}");
    }
    assert_eq!(
        dart["importance_rule"]["rule_version"],
        "disclosure_importance.v1"
    );
    // A DART receipt still has a date only — the join does not invent a time.
    assert!(dart["at"].is_null());

    // News: body-based memo, declared importance, first-seen, mentioned instrument.
    let a1 = news_item(&events, "https://news.example.com/a1");
    assert_eq!(a1["importance"], "HIGH");
    assert_eq!(a1["importance_rule"]["rule"], "WATCHLIST_MENTION");
    assert_eq!(a1["seen_at_basis"], "SEMANTIC_PRODUCER_FIRST_SEEN");
    assert!(a1["seen_at"].is_string());
    assert!(
        a1["symbols"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["code"] == "005930")
    );
    assert_eq!(a1["interpretation"]["meaning"]["basis"], "DOCUMENT");
    assert_eq!(a1["interpretation"]["direction_risk"]["label"], LABEL);
    // Below the threshold the label is withheld: "판단 보류" with the reason.
    let undecided = &a1["interpretation"]["direction_risk"];
    assert_eq!(undecided["stance_status"], "UNDECIDED");
    assert_eq!(undecided["stance"], "판단 보류");
    assert!(text(&undecided["stance_reason"]).contains("0.55"));
    assert!(!text(&a1["blank_reason"]).contains("기사 본문 미수집"));
    let a2 = news_item(&events, "https://news.example.com/a2");
    assert!(a2["interpretation"].is_null());
    assert!(
        text(&a2["blank_reason"]).contains("robots.txt"),
        "{}",
        a2["blank_reason"]
    );

    // People: the registry's markets, both tabs.
    let figures: Vec<&Value> = events["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "FIGURE")
        .collect();
    assert!(!figures.is_empty());
    for figure in &figures {
        assert_eq!(figure["markets"], serde_json::json!(["US", "KR"]));
        assert_eq!(figure["market_basis"], "SOURCE_REGISTRY");
        // Tone = the classifier's label, never the generated digest's stance.
        let tone = &figure["interpretation"]["direction_risk"];
        assert_eq!(tone["stance_label"], CLASSIFIED);
        assert_eq!(tone["stance"], "중립");
        assert!(tone["stance_evidence"].is_null());
        assert!(!text(&figure["blank_reason"]).contains("시장 귀속 없음"));
    }
    assert_eq!(events["sources"]["semantic_figures"]["health"], "LIVE");

    // Calendar: the declared tier, the release reading as structure, honest gaps.
    let fomc = row(&calendar, "US:FED:FOMC:2026-09-23");
    assert_eq!(fomc["importance"], "CRITICAL");
    assert!(text(&fomc["blank_reason"]).contains("발표 전"));
    let cpi = row(&calendar, "US:BLS:CPI:2026-09-11");
    let reading = &cpi["release_reading"];
    assert_eq!(reading["status"], "OBSERVED");
    assert_eq!(reading["codes"]["what_changed"], "ABOVE_CONSENSUS");
    assert!(
        reading["reactions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["windows"].is_array())
    );
    assert_eq!(reading["explanation"]["label"], LABEL);
    let kr = row(&calendar, "KR:KOSTAT:CPI:2026-10-02");
    assert_eq!(kr["importance"], "HIGH");
    assert!(kr["expected"].is_null());
    assert!(text(&kr["blank_reason"]).contains("예상치 없음 — 국장 지표의 설문 예상치"));
    assert!(!text(&kr["blank_reason"]).contains("생산자 중요도 미제공"));
    assert_eq!(
        row(&calendar, "EUR:ECB:RATE:2026-09-24")["importance"],
        "HIGH"
    );
}

#[test]
fn an_absent_or_unreadable_overlay_is_said_not_faked() {
    let repo = LegacyRepo::full("sem-absent");
    let missing = overlay(repo.root());
    let (calendar, events) = briefing_models(&repo, &missing);
    no_radar_disclosures(&events);
    assert_eq!(
        events["sources"]["semantic_disclosures"]["health"],
        "PENDING"
    );
    let cpi = row(&calendar, "KR:KOSTAT:CPI:2026-10-02");
    assert!(cpi["importance"].is_null());
    assert!(text(&cpi["blank_reason"]).contains("생산자 중요도 미제공"));
    assert!(text(&cpi["blank_reason"]).contains("일정 해석 생산자가 아직 결과를 쓰지 않음"));

    let broken = repo.root().join(semantic::DISCLOSURES_REL);
    std::fs::create_dir_all(broken.parent().unwrap()).unwrap();
    std::fs::write(&broken, br#"{"schema":"something_else.v1","items":{}}"#).unwrap();
    let unreadable = overlay(repo.root());
    assert_eq!(unreadable.disclosures.state["health"], "BROKEN");
    let (_, events) = briefing_models(&repo, &unreadable);
    assert_eq!(
        events["sources"]["semantic_disclosures"]["health"],
        "BROKEN"
    );
}

#[test]
fn an_unavailable_llm_leaves_the_producers_reason_not_a_template() {
    let repo = repo("sem-llm-down");
    let path = repo.root().join(semantic::DISCLOSURES_REL);
    let mut document: Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let digest = &mut document["items"]["KR:20260724000625"]["digest"];
    *digest = serde_json::json!({
        "status": "UNAVAILABLE", "reason": "로컬 LLM 응답 없음(ConnectError)", "model": null,
        "prompt_revision": null, "created_at_utc": null, "summary": null, "key_points": null,
        "explanation": null, "source_truncated": null,
    });
    document["llm"] =
        serde_json::json!({"status": "UNAVAILABLE", "reason": "로컬 LLM 응답 없음(ConnectError)"});
    std::fs::write(&path, serde_json::to_string(&document).unwrap()).unwrap();
    let overlay = overlay(repo.root());
    assert_eq!(overlay.disclosures.state["health"], "PARTIAL");
    let news = kr_news(&repo, &overlay);
    let interp = &disclosure(&news, KR_DISCLOSURE)["interpretation"];
    // (`meaning` here is the company analysis's own reading of the filing — its
    // producer, not the semantic digest — so it stays, and the digest status is
    // not stamped over it.)
    // No generated explanation (label, risks) — the classifier's label is its
    // own producer and still stands.
    assert!(interp["direction_risk"]["label"].is_null());
    assert!(interp["direction_risk"]["risks"].is_null());
    assert_eq!(interp["direction_risk"]["stance_label"], CLASSIFIED);
    // The facts still join — the deterministic layers did not need the LLM.
    assert!(!interp["facts"].as_array().unwrap().is_empty());
    let reason = text(&interp["blank_reason"]);
    assert!(reason.contains("ConnectError"), "{reason}");
}

#[test]
fn the_importer_thread_publishes_the_joined_models_and_keeps_the_overlay_for_requests() {
    let repo = repo("sem-tick");
    let mut materializer = Materializer::new(
        repo.root(),
        Arc::new(Hub::default()),
        ProcessFacts {
            bind: "127.0.0.1:0".to_string(),
            started_at_us: now_a(),
            poll: Duration::from_secs(1),
            assets: repo.root().join("dist"),
            runtime: Default::default(),
        },
    );
    materializer.tick(now_a());
    let store = materializer.store();
    let body: Value = serde_json::from_slice(&store.model(Model::EventRadar).body).unwrap();
    no_radar_disclosures(&body["data"]);
    assert_eq!(
        body["data"]["sources"]["semantic_disclosures"]["health"],
        "LIVE"
    );
    let calendar: Value = serde_json::from_slice(&store.model(Model::Calendar).body).unwrap();
    assert_eq!(
        row(&calendar["data"], "US:FED:FOMC:2026-09-23")["importance"],
        "CRITICAL"
    );
    // The request-time instrument read joins the same overlay.
    let inst = analysis::instrument(Some("US"), Some("NVDA")).unwrap();
    let (data, _) = overview::read_joined(
        repo.root(),
        &store.names(),
        &store.semantic(),
        &inst,
        overview::Section::News,
    )
    .unwrap();
    let items = data["body"]["disclosures"]["items"].as_array().unwrap();
    assert!(
        items
            .iter()
            .any(|item| item["interpretation"]["direction_risk"]["label"] == LABEL)
    );
}
