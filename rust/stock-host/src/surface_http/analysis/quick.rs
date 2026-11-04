//! `ui.symbol_quick.v1` — the P-01 drawer in one request (`plan/UI.md` §19):
//! the header facts of the stored analysis (price snapshot, valuation), the last 60 daily bars, the
//! runner's coordinates for the instrument, the newest disclosure with its
//! four-step reading, the three newest events and the instrument's related
//! instruments (the §21 atlas memberships, three per group). Built from the
//! same readers as the page ([`super::overview`], [`super::chart`],
//! [`super::bot`]) and the atlas relations ([`atlas::relations`]), so the
//! drawer, the page and the map never disagree — the analysis is the page's
//! layered document ([`overview::layered`]: the deep analysis over stage 1, the
//! valuation stage 1's); `source.kind` is `COMPOSITE` and `source.files` lists
//! every file read.

use serde_json::{Map, Value, json};

use super::overview::{self, Doc, Stored};
use super::{Instrument, bot, chart};
use crate::surface_http::atlas::{self, AtlasIndex};
use crate::surface_http::blank;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::Answer;

/// Daily bars of the mini chart.
pub const MINI_BARS: usize = 60;
/// Events listed.
const RECENT_EVENTS: usize = 3;
/// Related instruments per group (§6 P-01 "관계 상위 3").
pub const RELATED_PER_GROUP: usize = 3;
/// Linked-asset rows carried.
const RELATED_LINKS: usize = 3;

/// The P-01 "관계 상위 3" block from the atlas index (plan/UI.md §21): the
/// instrument's groups in the relations model's order, each with its first
/// [`RELATED_PER_GROUP`] other members under §21's own selection (market cap
/// descending, unknown cap last, then code) — no score, no cross-group
/// ranking — and its active linked assets. `null` + the reason when the
/// atlas does not know the instrument.
pub fn related(index: &AtlasIndex, inst: &Instrument) -> (Value, Option<String>, Vec<SourceFile>) {
    let graph = if inst.market == "KR" {
        &index.kr
    } else {
        &index.us
    };
    let files = graph.files.clone();
    match atlas::relations(index, Some(inst.market), Some(&inst.symbol), Some("2")) {
        Ok((data, _)) => {
            let groups: Vec<Value> = data["groups"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
                .iter()
                .map(|g| {
                    let mut top = Value::Array(
                        g["members"]
                            .as_array()
                            .map(|m| m.iter().take(RELATED_PER_GROUP).cloned().collect())
                            .unwrap_or_default(),
                    );
                    overview::reason_each(&mut top, |_, key| member_reason(inst.market, key));
                    let mut group = json!({
                        "kind": g["kind"], "code": g["code"], "name": g["name"],
                        "name_status": g["name_status"], "connects": g["connects"],
                        "basis": g["basis"], "peer_count": g["peer_count"],
                        "top": top, "blank_reason": g["blank_reason"],
                    });
                    overview::reason_row(&mut group, group_reason);
                    group
                })
                .collect();
            let all_links = data["links"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let links: Vec<Value> = all_links
                .iter()
                .take(RELATED_LINKS)
                .map(|l| {
                    let mut other = json!({"market": l["other"]["market"], "code": l["other"]["code"], "name": l["other"]["name"]});
                    blank::reason_nulls(&mut other, |key| match key {
                        "name" => blank::unjudgeable(
                            "연계 상대 종목이 아틀라스 노드에 없음 — 이름 없음",
                            "아틀라스 노드",
                            "노드 없음",
                        ),
                        _ => overview::unexplained("아틀라스 연계 상대", key),
                    });
                    let mut link = json!({
                        "relation_type": l["relation_type"], "label": l["label"],
                        "other": other,
                    });
                    blank::reason_nulls(&mut link, |key| {
                        overview::unexplained("아틀라스 연계", key)
                    });
                    link
                })
                .collect();
            let mut out = json!({
                "mcap_unit": data["center"]["mcap_unit"],
                "groups": groups,
                "links": links,
                "links_total_count": all_links.len(),
                "links_blank_reason": data["links_blank_reason"],
            });
            blank::reason_nulls(&mut out, |key| overview::unexplained("아틀라스 관계", key));
            (out, None, files)
        }
        Err(atlas::Refused::NotFound(message)) => (
            Value::Null,
            Some(graph.blank_reason.clone().unwrap_or(message)),
            files,
        ),
        Err(atlas::Refused::Invalid(_, message)) => (Value::Null, Some(message), files),
    }
}

/// Why an atlas group cell is blank (§21 `Group.name_status`): a code without a published name
/// is `UNRESOLVED`; an instrument with neither a KIS classification nor a screener sector is
/// `UNASSIGNED`.
fn group_reason(row: &Map<String, Value>, key: &str) -> Value {
    let status = row
        .get("name_status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (key, status) {
        ("name", "UNRESOLVED") => blank::unjudgeable(
            "분류 코드의 이름이 게시된 분류표에 없음(UNRESOLVED) — 코드는 code 칸",
            "아틀라스 분류 이름표",
            "이름 없음",
        ),
        ("name", "UNASSIGNED") => blank::not_applicable(
            "KIS 분류·스크리너 섹터가 없는 종목 묶음(UNASSIGNED) — 묶음 이름 없음",
        ),
        _ => overview::unexplained("아틀라스 묶음", key),
    }
}

/// Why a related member cell is blank: the atlas node has no cap (KR: the reference market-cap
/// set, `atlas::caps`; US: the sector screener row's `market_cap_usd`) — §21 sorts it last.
fn member_reason(market: &str, key: &str) -> Value {
    match key {
        "mcap" if market == "US" => blank::unjudgeable(
            "섹터 스크리너 행에 이 종목 시가총액(USD) 없음 — 묶음 안 순서는 시총 있는 종목 뒤",
            "섹터 스크리너 market_cap_usd",
            "값 없음",
        ),
        "mcap" => blank::unjudgeable(
            "참조 시총 집합에 이 종목 값 없음 — 묶음 안 순서는 시총 있는 종목 뒤",
            "아틀라스 참조 시총",
            "값 없음",
        ),
        "name" => blank::unjudgeable("아틀라스 노드에 종목명 없음", "아틀라스 노드", "이름 없음"),
        _ => overview::unexplained("아틀라스 묶음 멤버", key),
    }
}

/// Why a mini-chart cell is blank: the chart model's own reason when it gives one, else the rows'
/// (the last trade date and the completeness hang on the bars).
fn mini_reason(chart: &Value, key: &str) -> Value {
    let own = &chart[format!("{key}_blank_reason")];
    if !own.is_null() {
        return own.clone();
    }
    match (key, chart["rows_blank_reason"].as_str()) {
        ("last_trade_date" | "completeness" | "columns" | "rows", Some(why)) => {
            blank::unjudgeable(format!("일봉 행 없음 — {why}"), "lake 일봉", "행 없음")
        }
        _ => overview::unexplained("미니 차트", key),
    }
}

/// `ui.symbol_quick.v1`; `now_us` judges the runner's display facts' age.
pub fn read(store: &Store, inst: &Instrument, now_us: i64) -> Answer {
    // Each reader's share of a slow drawer (`blocking::Parts`).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "quick.read",
        format!("{}:{}", inst.market, inst.symbol),
    );
    let names = store.names();
    // The same semantic join as the page (plan/UI.md §24) — drawer and page agree.
    let semantic = store.semantic();
    let (stored, analysis_file) = overview::load(store.instrument().root(), inst)?;
    parts.mark("load");
    // The page's document (lead 6e 10-14): the header's valuation is the page's stage-1 one.
    let layered = overview::layered(store.instrument().root(), inst, stored);
    parts.mark("layered");
    let stored = layered.stored;
    let (chart_data, chart_files) = chart::read(store.instrument(), inst, MINI_BARS)?;
    parts.mark("chart");
    let (bot_data, bot_files) = bot::read_with(store.runtime_config(), &names, inst, now_us, Some(store.instrument()))?;
    parts.mark("bot");
    let (name, name_reason) = overview::dictionary_name(&names, inst);
    let (rel, rel_reason, atlas_files) = related(&store.atlas(), inst);
    parts.mark("related");
    let mut assessment_files = Vec::new();

    let (header, lead, recent, analysis_blank) = match &stored {
        Stored::Loaded(map) => {
            let doc = Doc::new(map);
            let identity = doc.get("identity");
            let pick = |key: &str| {
                identity
                    .and_then(|i| i.get(key))
                    .cloned()
                    .unwrap_or(Value::Null)
            };
            let snapshot = doc.block("market_snapshot", "price_bars");
            // The scores on the deep analysis' id when stage 1 renamed it — the page's own reading.
            let extras = overview::extras_with_scores(store.instrument().root(), inst, map);
            parts.mark("extras_with_scores");
            if extras.horizon["filing_surface"].is_object() {
                assessment_files.extend(extras.files.iter().cloned());
            }
            let disclosures = overview::disclosure_items_assessed(
                &doc,
                inst,
                &name,
                &name_reason,
                Some(&semantic),
                &extras.horizon,
                &extras.sec_titles,
            );
            parts.mark("disclosure_items_assessed");
            let news =
                overview::news_items_joined(&doc, inst, &name, &name_reason, Some(&semantic));
            parts.mark("news_items_joined");
            let lead = disclosures
                .iter()
                .find(|item| {
                    let i = &item["interpretation"];
                    !i["key_changes"].is_null() || !i["meaning"].is_null()
                })
                .or_else(|| disclosures.first())
                .cloned();
            let mut events: Vec<&Value> = disclosures.iter().chain(news.iter()).collect();
            // Newest first: the instant, else the day (date-only rows sort at its start).
            let key = |item: &Value| {
                item["at"]
                    .as_str()
                    .map(str::to_string)
                    .or_else(|| item["date"].as_str().map(|d| format!("{d}T00:00:00")))
                    .unwrap_or_default()
            };
            events.sort_by_key(|item| std::cmp::Reverse(key(item)));
            let recent: Vec<Value> = events
                .into_iter()
                .take(RECENT_EVENTS)
                .map(|item| {
                    let mut event = json!({
                        "id": item["id"], "type": item["type"], "title": item["title"],
                        "at": item["at"], "date": item["date"],
                    });
                    // An event row is its item's cells: the item's own reasons.
                    overview::reason_row(&mut event, |_, key| {
                        let given = &item[format!("{key}_blank_reason")];
                        if given.is_null() {
                            overview::unexplained("최근 사건", key)
                        } else {
                            given.clone()
                        }
                    });
                    event
                })
                .collect();
            let mut header = json!({
                "sector": pick("sector"),
                "industry": pick("industry"),
                "corp_class": pick("corp_class"),
                "snapshot": snapshot,
                "valuation": doc.block("valuation", "fundamentals"),
            });
            let raw = identity.and_then(Value::as_object);
            let market = doc.market();
            blank::reason_nulls(&mut header, |key| {
                overview::identity_reason(raw, market, key)
            });
            (header, lead, recent, Value::Null)
        }
        Stored::Missing => (
            Value::Null,
            None,
            Vec::new(),
            json!(
                analysis_file
                    .blank_reason
                    .clone()
                    .unwrap_or_else(|| "종목분석 정본 없음".to_string())
            ),
        ),
        // The deep document's own reason, or the stage-1 lake's when that read failed.
        Stored::Unreadable(reason) => (Value::Null, None, Vec::new(), json!(reason)),
    };
    parts.mark("header_events");

    let first_card = bot_data["scenario_cards"]
        .as_array()
        .and_then(|cards| cards.first())
        .cloned();
    let mut bot = json!({
        "runtime_source": bot_data["runtime_source"],
        "tracked": bot_data["tracked"],
        "tracked_blank_reason": bot_data["tracked_blank_reason"],
        "current": bot_data["current"],
        "open_count": bot_data["open"].as_array().map(Vec::len),
        "card": first_card,
        "scenario_cards_total_count": bot_data["scenario_cards_total_count"],
        "scenario_blank_reason": bot_data["scenario_blank_reason"],
        "positions": bot_data["positions"],
    });
    // The runner's own reasons (`bot::read`): the source's, the universe's, the cards'.
    let runtime_why = bot_data["runtime_source"]["blank_reason"]
        .as_str()
        .filter(|why| !why.is_empty());
    let tracked_why = bot_data["tracked_blank_reason"]
        .as_str()
        .filter(|why| !why.is_empty());
    blank::reason_nulls(&mut bot, |key| match (key, runtime_why.or(tracked_why)) {
        ("card", _) => match bot_data["scenario_blank_reason"].as_str() {
            Some(why) => json!(why),
            None => overview::unexplained("러너 종목 모델", "scenario_cards"),
        },
        ("tracked", Some(why)) => json!(why),
        _ => overview::unexplained("러너 종목 모델", key),
    });
    parts.mark("bot_block");
    // Evaluated here, before the block that carries it, to time it alone (it reads only the
    // lake and the runner's config, nothing the block below builds).
    let setups = chart::setups::mini_overlay(
        store.instrument(),
        store.runtime_config(),
        inst,
        MINI_BARS,
        now_us.saturating_mul(1_000),
    );
    parts.mark("mini_overlay");
    let mut mini = json!({
        "columns": chart_data["columns"],
        "rows": chart_data["rows"],
        "rows_blank_reason": chart_data["rows_blank_reason"],
        "last_trade_date": chart_data["last_trade_date"],
        "completeness": chart_data["completeness"],
        "completeness_blank_reason": chart_data["completeness_blank_reason"],
        // The last row may be the forming daily bar (`chart` module doc "The forming daily bar");
        // the drawer draws it so and leaves why / what to the chart route (P-01's 20 KB).
        "forming_last": chart_data["forming_last"],
        // The rows' price basis and the view's cuts (`chart` module doc "Price basis").
        "price_basis": chart_data["price_basis"],
        "cuts": chart_data["cuts"],
        // STR-31 §6: the setups the last bar's verdict holds, on the same item schema as the chart.
        "overlays": {"setups": setups},
    });
    blank::reason_nulls(&mut mini, |key| mini_reason(&chart_data, key));

    let mut files = vec![analysis_file];
    files.extend(layered.file);
    files.extend(chart_files);
    files.extend(bot_files);
    files.extend(atlas_files);
    files.extend(assessment_files);
    files.extend(semantic.files(&[&semantic.disclosures, &semantic.news]));
    let mut data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "name": name,
        "name_blank_reason": name_reason,
        "header": header,
        "analysis_blank_reason": analysis_blank,
        "mini_chart": mini,
        "bot": bot,
        "lead_disclosure": lead,
        "recent_events": recent,
        "relations": rel,
        "relations_blank_reason": rel_reason,
    });
    let analysis_why = data["analysis_blank_reason"].clone();
    blank::reason_nulls(&mut data, |key| match key {
        "header" | "lead_disclosure" if !analysis_why.is_null() => analysis_why.clone(),
        "lead_disclosure" => blank::not_applicable("분석 정본에 공시 행 없음 — 대표 공시 없음"),
        _ => overview::unexplained("종목 요약(P-01)", key),
    });
    // The drawer says each repeated reason once (`reason_dict`, plan/UI.md §14; lead 46
    // 2026-10-13: the P-01 body's size).
    blank::intern_reasons(&mut data);
    parts.mark("assemble");
    Ok((data, files))
}
