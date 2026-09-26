//! `ui.symbol_quick.v1` — the P-01 drawer in one request (`plan/UI.md` §19):
//! the header facts of the stored analysis (price snapshot, valuation), the last 60 daily bars, the
//! runner's coordinates for the instrument, the newest disclosure with its
//! four-step reading and the three newest events. Built from the same three
//! readers as the page ([`super::overview`], [`super::chart`], [`super::bot`]),
//! so the drawer and the page never disagree; `source.kind` is `COMPOSITE`
//! and `source.files` lists every file read.

use serde_json::{Value, json};

use super::overview::{self, Doc, Stored};
use super::{Instrument, bot, chart};
use crate::surface_http::materializer::Store;
use crate::surface_http::runtime::Answer;

/// Daily bars of the mini chart.
pub const MINI_BARS: usize = 60;
/// Events listed.
const RECENT_EVENTS: usize = 3;

/// `ui.symbol_quick.v1`.
pub fn read(store: &Store, inst: &Instrument) -> Answer {
    let names = store.names();
    let (stored, analysis_file) = overview::load(store.instrument().root(), inst)?;
    let (chart_data, chart_files) = chart::read(store.instrument(), inst, MINI_BARS)?;
    let (bot_data, bot_files) = bot::read(store.runtime_config(), &names, inst)?;
    let (name, name_reason) = overview::dictionary_name(&names, inst);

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
            let disclosures = overview::disclosure_items(&doc, inst, &name);
            let news = overview::news_items(&doc, inst, &name);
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
    });

    let mut files = vec![analysis_file];
    files.extend(chart_files);
    files.extend(bot_files);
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
            "relations": null,
            "relations_blank_reason": "관계 상위 3 — 관계망 조회 모델 없음(지도·자료실 단계)",
        }),
        files,
    ))
}
