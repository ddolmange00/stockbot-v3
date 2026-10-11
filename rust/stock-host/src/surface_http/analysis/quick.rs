//! `ui.symbol_quick.v1` — the P-01 drawer in one request (`plan/UI.md` §19):
//! the header facts of the stored analysis (price snapshot, valuation), the last 60 daily bars, the
//! runner's coordinates for the instrument, the newest disclosure with its
//! four-step reading, the three newest events and the instrument's related
//! instruments (the §21 atlas memberships, three per group). Built from the
//! same readers as the page ([`super::overview`], [`super::chart`],
//! [`super::bot`]) and the atlas relations ([`atlas::relations`]), so the
//! drawer, the page and the map never disagree; `source.kind` is `COMPOSITE`
//! and `source.files` lists every file read.

use serde_json::{Value, json};

use super::overview::{self, Doc, Stored};
use super::{Instrument, bot, chart};
use crate::surface_http::atlas::{self, AtlasIndex};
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
                    let top: Vec<Value> = g["members"]
                        .as_array()
                        .map(|m| m.iter().take(RELATED_PER_GROUP).cloned().collect())
                        .unwrap_or_default();
                    json!({
                        "kind": g["kind"], "code": g["code"], "name": g["name"],
                        "name_status": g["name_status"], "connects": g["connects"],
                        "basis": g["basis"], "peer_count": g["peer_count"],
                        "top": top, "blank_reason": g["blank_reason"],
                    })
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
                    json!({
                        "relation_type": l["relation_type"], "label": l["label"],
                        "other": {"market": l["other"]["market"], "code": l["other"]["code"], "name": l["other"]["name"]},
                    })
                })
                .collect();
            (
                json!({
                    "mcap_unit": data["center"]["mcap_unit"],
                    "groups": groups,
                    "links": links,
                    "links_total_count": all_links.len(),
                    "links_blank_reason": data["links_blank_reason"],
                }),
                None,
                files,
            )
        }
        Err(atlas::Refused::NotFound(message)) => (
            Value::Null,
            Some(graph.blank_reason.clone().unwrap_or(message)),
            files,
        ),
        Err(atlas::Refused::Invalid(_, message)) => (Value::Null, Some(message), files),
    }
}

/// `ui.symbol_quick.v1`; `now_us` judges the runner's display facts' age.
pub fn read(store: &Store, inst: &Instrument, now_us: i64) -> Answer {
    let names = store.names();
    // The same semantic join as the page (plan/UI.md §24) — drawer and page agree.
    let semantic = store.semantic();
    let (stored, analysis_file) = overview::load(store.instrument().root(), inst)?;
    let (chart_data, chart_files) = chart::read(store.instrument(), inst, MINI_BARS)?;
    let (bot_data, bot_files) = bot::read(store.runtime_config(), &names, inst, now_us)?;
    let (name, name_reason) = overview::dictionary_name(&names, inst);
    let (rel, rel_reason, atlas_files) = related(&store.atlas(), inst);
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
            let extras = crate::surface_http::refdata::instrument_extras(
                store.instrument().root(),
                inst,
                map.get("analysis_id").and_then(Value::as_str),
                true,
            );
            if extras.horizon["filing_surface"].is_object() {
                assessment_files.extend(extras.files.iter().cloned());
            }
            let disclosures = overview::disclosure_items_assessed(
                &doc,
                inst,
                &name,
                Some(&semantic),
                &extras.horizon,
            );
            let news = overview::news_items_joined(&doc, inst, &name, Some(&semantic));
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
                    json!({
                        "id": item["id"], "type": item["type"], "title": item["title"],
                        "at": item["at"], "date": item["date"],
                    })
                })
                .collect();
            (
                json!({
                    "sector": pick("sector"),
                    "industry": pick("industry"),
                    "corp_class": pick("corp_class"),
                    "snapshot": snapshot,
                    "valuation": doc.block("valuation", "fundamentals"),
                }),
                lead,
                recent,
                Value::Null,
            )
        }
        Stored::Missing | Stored::Unreadable(_) => (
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
    };

    let first_card = bot_data["scenario_cards"]
        .as_array()
        .and_then(|cards| cards.first())
        .cloned();
    let bot = json!({
        "runtime_source": bot_data["runtime_source"],
        "tracked": bot_data["tracked"],
        "tracked_blank_reason": bot_data["tracked_blank_reason"],
        "current": bot_data["current"],
        "open_count": bot_data["open"].as_array().map(Vec::len),
        "card": first_card,
        "scenario_cards_total_count": bot_data["scenario_cards_total_count"],
        "scenario_blank_reason": bot_data["scenario_blank_reason"],
        "positions": bot_data["positions"],
        "latest_no_trade": bot_data["no_trades"].as_array().and_then(|r| r.first()).cloned(),
    });
    let mini = json!({
        "columns": chart_data["columns"],
        "rows": chart_data["rows"],
        "rows_blank_reason": chart_data["rows_blank_reason"],
        "last_trade_date": chart_data["last_trade_date"],
        "completeness": chart_data["completeness"],
        "completeness_blank_reason": chart_data["completeness_blank_reason"],
        // The rows' price basis and the view's cuts (`chart` module doc "Price basis").
        "price_basis": chart_data["price_basis"],
        "cuts": chart_data["cuts"],
        // STR-31 §6: the setups the last bar's verdict holds, on the same item schema as the chart.
        "overlays": {"setups": chart::setups::mini_overlay(store.instrument(), store.runtime_config(), inst, MINI_BARS)},
    });

    let mut files = vec![analysis_file];
    files.extend(chart_files);
    files.extend(bot_files);
    files.extend(atlas_files);
    files.extend(assessment_files);
    files.extend(semantic.files(&[&semantic.disclosures, &semantic.news]));
    Ok((
        json!({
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
        }),
        files,
    ))
}
