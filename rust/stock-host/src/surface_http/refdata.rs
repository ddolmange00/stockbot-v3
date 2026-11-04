//! Files of the reference-data producers (`scripts/ops/data_jobs/*`,
//! `plan/UI.md` §23) — read-only, whole-file-then-close, never written here.
//!
//! | file | producer | read into |
//! |---|---|---|
//! | `data/state/symbol_dictionary.json` (`symbol_dictionary.v1`) | `symbol_dictionary.py` | the name dictionary every model joins ([`NameIndex`] — behind the two masters) |
//! | `data/observe/investor_flow/KR_market.json` (`market_investor_flow.v1`) | `investor_flow.py --market KR --phase close` | `ui.sector_flow.v1.investor_market` (rows in the TR's units, [`MARKET_FLOW_VALUE_UNIT`] · [`MARKET_FLOW_QTY_UNIT`]) and the won sums of `flows.boards[]` ([`RefFiles::augment_sector_flow`]) |
//! | `data/us/observe/finra_short_volume/US_<date>.json` (`finra_short_volume.v1`, latest name) | `investor_flow.py --market US` | `ui.sector_flow.v1.us_short_volume` |
//! | canonical lake `investor_flows` (`data/lake/canonical/investor_flows/market=KR/period=<YYYY-MM>`, `investor_flows.v1`, DAT-29) | `scripts/ops/ingest_investor_flows.py` | `ui.instrument_overview.v1` overview · flow — the settled daily rows (per request, LIVE at the request instant) |
//! | `data/observe/investor_flow/KR/<S>.json` (`investor_flow.v1`) | `investor_flow.py` | `ui.instrument_overview.v1` flow — the intraday estimate only |
//! | analysis lake `analysis_scores` (`data/lake/analysis/analysis_scores/market=<M>/bucket=<NN>`, documents `company_analysis_scores.v1`) | `stock-analysis scores` (`score_formulas::batch`; the Python `analysis_scores.py` is retired) | `ui.instrument_overview.v1` overview (per request) — horizon scores, sleeves and the `metric_evaluations.v1` block (sector / own-history verdicts per metric) |
//!
//! Nothing here computes but the board flows' 5- and 20-session sums of the
//! producer's own rows (in won): every other number is the producer's, carried
//! with its unit words and as-of; an absent or refused file is `null` + why. The US has
//! no investor-type flow source at all (exchanges and FINRA publish none) —
//! that is said, and the FINRA off-exchange short volume is carried as its
//! own labelled axis, never as "flows".

use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use serde_json::{Map, Value, json};
use stock_lake::investor_flows::{FlowCache, FlowCell};

use super::analysis::Instrument;
use super::blank;
use super::briefing::utc_time;
use super::envelope::SourceFile;
use super::filecache::CachedFile;
use super::models::ModelOutput;
use crate::legacy_import::py::rfc3339_micros;
use crate::legacy_import::{Outcome, SourceStatus};

/// The symbol dictionary.
pub const DICTIONARY_REL: &str = "data/state/symbol_dictionary.json";
/// The KR market investor-flow totals.
pub const KR_MARKET_FLOW_REL: &str = "data/observe/investor_flow/KR_market.json";
/// The FINRA short-volume folder (one file per US session).
pub const FINRA_DIR_REL: &str = "data/us/observe/finra_short_volume";
/// The canonical lake (`investor_flows`, DAT-29).
pub const CANONICAL_LAKE_REL: &str = "data/lake/canonical";

const DICTIONARY_SCHEMA: &str = "symbol_dictionary.v1";
const MARKET_FLOW_SCHEMA: &str = "market_investor_flow.v1";
const FINRA_SCHEMA: &str = "finra_short_volume.v1";
const INVESTOR_SCHEMA: &str = "investor_flow.v1";
const SCORES_SCHEMA: &str = "company_analysis_scores.v1";

/// Board rows `ui.sector_flow.v1.investor_market` carries (the latest, oldest first) — also the
/// longest board sum ([`CUM_WINDOWS`]).
const MARKET_FLOW_ROWS: usize = 20;
/// The KIS TR behind `market_investor_flow.v1` (each board's `source`).
pub const MARKET_FLOW_TR: &str = "FHPTJ04040000";
/// Unit of that TR's amounts (`*_net_value` ← `*_ntby_tr_pbmn`): million won.
pub const MARKET_FLOW_VALUE_UNIT: &str = "KRW_MILLION";
/// Unit of that TR's quantities (`*_net_qty` ← `*_ntby_qty`): thousand shares.
pub const MARKET_FLOW_QTY_UNIT: &str = "THOUSAND_SHARES";
/// Why those two units are known (screen text: the per-stock TR is `FHPTJ04160001`, the sum is
/// over the canonical `investor_flows`) — the producer writes the same sentence as `unit_note`
/// (`investor_flow.UNIT_NOTE`); files written before it said "unverified" and carried
/// placeholder words (`SHARES`, `KIS_TR_PBMN`) for the same TR columns, so the TR decides.
pub const MARKET_FLOW_UNIT_BASIS: &str = "금액 = 백만원 · 수량 = 천주 — KIS 종목별 투자자매매동향(일별) 명세의 '단위 : 백만원'·'단위 : 주'와, \
    2026-10-15~22 KOSPI·KOSDAQ 투자자 13칸(156칸) 보드 합계를 같은 날 전 종목 합(정본 종목 수급)과 대조: \
    금액 차 34백만원 이하(종목별 백만원 반올림) · 수량 = 종목 주식수 합 ÷ 1,000 과 모두 일치";
/// Board sums `flows.boards[]` carries, in sessions (`<group>_cum<n>_krw`).
const CUM_WINDOWS: [usize; 2] = [5, 20];
/// Investor groups summed for `flows.boards[]`.
const CUM_GROUPS: [&str; 2] = ["foreign", "institution"];
/// Won per million won (the TR amount → `ui.sector_flow.v1` `KRW`).
const KRW_PER_MILLION: f64 = 1_000_000.0;
/// Daily rows the flow tab carries (the latest, oldest first).
const DAILY_ROWS: usize = 30;
/// Sessions `investor_daily.stats` reads (the newest the dataset covers) — longer than the rows
/// carried, so a percentile has a real sample.
const STATS_SESSIONS: usize = 60;
/// Month generations of `investor_flows` the desk holds indexed (a [`STATS_SESSIONS`] window
/// reads four months today, five around long holidays), ~20 MB the largest month (2026-10:
/// 82k rows).
const FLOW_MONTHS_HELD: usize = 6;
/// The `investor_flows` months the desk has read, each generation once, for every instrument
/// request after it ([`FlowCache`]) — 2026-10-29: every KR head and section request scanned the
/// same four whole-market months again (1.1–1.4 s warm, 4.2 s cold, ~10 s under a page's
/// parallel sections).
static INVESTOR_FLOW_MONTHS: FlowCache = FlowCache::new(FLOW_MONTHS_HELD);
/// A percentile needs at least this many known sessions, else it is null with the reason.
const STATS_MIN_SAMPLE: usize = 20;
/// Groups `investor_daily.stats` covers (the desk's three lines).
const STATS_GROUPS: [&str; 3] = ["foreign", "institution", "individual"];
/// `investor_daily.stats.rule` — what the numbers are, in words.
const STATS_RULE_TEXT: &str = "정본 investor_flows(LIVE, 요청 시각) 최근 세션 순매수 금액 — 연속 = 최신 세션부터 같은 방향(매수·매도) 세션 수\
    (거래 없음·행 없음·방향 바뀜에서 끊김) · 5·20세션 합 = 그 세션이 모두 행으로 있을 때만(거래 없음 = 0, 행 없는 세션이 있으면 null) · \
    행 없음 = 요청 시각까지 적재 전 · 그 세션을 덮는 수집이 이 종목을 추적하지 않음 · 행에 그 투자자 금액 없음 · \
    위치 = 창 안 거래한 세션 순매수 중 최신 값 이하 비율(%) · 사실 통계, 판정 아님";
/// Investor groups carried from a flow row (`<group>_net_qty` · `<group>_net_value`).
const GROUPS: [&str; 7] = [
    "foreign",
    "institution",
    "individual",
    "pension",
    "investment_trust",
    "private_fund",
    "other_corporation",
];

/// `ui.sector_flow.v1.us_flows_blank_reason` — why the US has no flows.
pub const US_FLOWS_REASON: &str = "미장 투자자 유형별 순매수 공개 원천 없음 — 거래소·FINRA 가 외국인·기관·개인 구분 매매를 공표하지 않음(13F 는 분기 보유 잔고·45일 지연 — 흐름 아님). FINRA 장외 공매도 거래량은 별도 축(us_short_volume)";
const US_INVESTOR_REASON: &str = "외국인·기관 — 미장은 투자자 유형별 순매수 공개 원천 없음(거래소·FINRA 미공표) · 공매도 거래량(FINRA)은 수급·가격 탭";
const KR_INVESTOR_MISSING: &str =
    "외국인·기관 — 종목 수급 자료 없음(수급 수집 작업이 이 종목을 아직 받지 않음)";
const KR_MARKET_MISSING: &str =
    "국장 시장 투자자 수급 자료 없음(장 마감 수급 수집 작업이 아직 돌지 않음)";
/// Why FINRA's short-volume axis is not collected (lead 2026-10-18: the tasks 'STOCK Ref
/// short_volume US' and 'STOCK Data open_data us_shint' are disabled - FINRA's terms allow its
/// CDN files and API only under an entitled account; a free Public account is the owner's
/// decision). Said beside a stored file too: its trade date only ages from here.
pub const FINRA_STOPPED: &str = "원천 정지 — 약관, Public 자격 계정 대기(FINRA 공매도 수집 작업 정지 2026-10-18 · 자격 없는 파일·API 수집은 약관상 불가)";
const FINRA_MISSING: &str =
    "FINRA 공매도 거래량 자료 없음 — 원천 정지(약관, Public 자격 계정 대기)";
const DICTIONARY_MISSING: &str =
    "종목명 사전 없음(symbol_dictionary 작업 미가동) — 두 검색 마스터만";
const SCORES_MISSING: &str = "저장된 점수 없음(analysis_scores 작업이 이 종목을 아직 쓰지 않음)";

// ── the symbol dictionary ───────────────────────────────────────────────────

/// `symbol_dictionary.v1` reduced to what the name index joins.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SymbolDictionary {
    /// `(market, code, name)` — KR name, US Korean name else English name.
    pub entries: Vec<(&'static str, String, String)>,
    /// Held or universe symbols the producer could not name.
    pub unresolved: Vec<(String, String)>,
}

/// Parses `symbol_dictionary.v1`. A row without any name is left out (the
/// code is never turned into a name here).
pub fn parse_dictionary(bytes: &[u8]) -> Result<SymbolDictionary, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let doc = doc.as_object().ok_or("문서가 객체가 아님")?;
    if doc.get("schema").and_then(Value::as_str) != Some(DICTIONARY_SCHEMA) {
        return Err(format!("schema 가 {DICTIONARY_SCHEMA} 이 아님"));
    }
    let columns: Vec<&str> = doc
        .get("columns")
        .and_then(Value::as_array)
        .map(|c| c.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if columns.get(..2) != Some(&["name", "name_en"][..]) {
        return Err("columns 가 [name, name_en, …] 이 아님".to_string());
    }
    let mut entries = Vec::new();
    for market in ["KR", "US"] {
        let rows = doc
            .get("markets")
            .and_then(|m| m.get(market))
            .and_then(|m| m.get("rows"))
            .and_then(Value::as_object);
        for (code, row) in rows.into_iter().flatten() {
            let text = |i: usize| {
                row.get(i)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
            };
            if let Some(name) = text(0).or_else(|| text(1)) {
                let code = if market == "US" {
                    code.trim().to_uppercase()
                } else {
                    code.trim().to_string()
                };
                entries.push((market, code, name.to_string()));
            }
        }
    }
    let unresolved = doc
        .get("coverage")
        .and_then(|c| c.get("unresolved"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|u| {
            Some((
                u.get("market")?.as_str()?.to_string(),
                u.get("symbol")?.as_str()?.to_string(),
            ))
        })
        .collect();
    Ok(SymbolDictionary {
        entries,
        unresolved,
    })
}

// ── the sector-flow files ───────────────────────────────────────────────────

fn number(value: Option<&Value>) -> Value {
    value
        .filter(|v| v.as_f64().is_some_and(f64::is_finite))
        .cloned()
        .unwrap_or(Value::Null)
}

fn time_of(value: Option<&Value>) -> Value {
    value
        .and_then(Value::as_str)
        .and_then(|t| utc_time(t).ok())
        .map_or(Value::Null, Value::String)
}

fn text(value: Option<&Value>) -> Value {
    value
        .filter(|v| v.is_string() || v.is_boolean())
        .cloned()
        .unwrap_or(Value::Null)
}

/// One investor-flow row: the date and each group's net quantity and value.
pub(super) fn flow_row(row: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    out.insert("date".into(), text(row.get("date")));
    for group in GROUPS {
        for kind in ["qty", "value"] {
            let key = format!("{group}_net_{kind}");
            let value = number(row.get(&key));
            out.insert(key, value);
        }
    }
    Value::Object(out)
}

fn last_rows(rows: Option<&Value>, keep: usize) -> (Vec<Value>, usize) {
    let all: Vec<&Map<String, Value>> = rows
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect();
    let total = all.len();
    let start = total.saturating_sub(keep);
    (all[start..].iter().map(|r| flow_row(r)).collect(), total)
}

fn schema_object<'a>(doc: &'a Value, schema: &str) -> Result<&'a Map<String, Value>, String> {
    let object = doc.as_object().ok_or("문서가 객체가 아님")?;
    if object.get("schema").and_then(Value::as_str) != Some(schema) {
        return Err(format!("schema 가 {schema} 이 아님"));
    }
    Ok(object)
}

/// `market_investor_flow.v1` → the `investor_market` block (without `status`).
pub fn parse_market_flow(bytes: &[u8]) -> Result<Value, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let doc = schema_object(&doc, MARKET_FLOW_SCHEMA)?;
    let raw_boards: Vec<&Map<String, Value>> = doc
        .get("boards")
        .and_then(Value::as_array)
        .ok_or("boards 가 배열이 아님")?
        .iter()
        .filter_map(Value::as_object)
        .collect();
    let from_tr = raw_boards
        .iter()
        .all(|board| board.get("source").and_then(Value::as_str) == Some(MARKET_FLOW_TR));
    let value_unit = market_flow_unit(doc, "value_unit", MARKET_FLOW_VALUE_UNIT, from_tr);
    let qty_unit = market_flow_unit(doc, "qty_unit", MARKET_FLOW_QTY_UNIT, from_tr);
    let boards: Vec<Value> = raw_boards
        .into_iter()
        .map(|board| {
            let (mut rows, total) = last_rows(board.get("rows"), MARKET_FLOW_ROWS);
            // SB-52: a group the KIS market row did not state stays null (never 0) and says so.
            for row in &mut rows {
                blank::reason_nulls(row, |_| {
                    blank::unjudgeable(
                        "KIS 시장별 투자자매매동향 행에 이 투자자 값 없음 — 결측을 0 으로 채우지 않음",
                        "KIS 시장별 투자자매매동향(FHPTJ04040000)",
                        "값 없음",
                    )
                });
            }
            let mut board = json!({
                "board": text(board.get("board")),
                "source": text(board.get("source")),
                "through_session": text(board.get("through_session")),
                "rows": rows,
                "rows_total_count": total,
                "dropped_unsettled": number(board.get("dropped_unsettled")),
                "blank_reason": text(board.get("blank_reason")),
            });
            blank::reason_nulls(&mut board, |_| market_flow_missing("boards[]"));
            board
        })
        .collect();
    let mut block = json!({
        "market": "KR",
        "source": "KIS 시장별 투자자매매동향(일별, FHPTJ04040000)",
        "generated_at": time_of(doc.get("generated_at_utc")),
        "through_session": text(doc.get("through_session")),
        "qty_unit": qty_unit.as_ref().map_or(Value::Null, |unit| json!(unit)),
        "qty_unit_verified": qty_unit.is_ok(),
        "value_unit": value_unit.as_ref().map_or(Value::Null, |unit| json!(unit)),
        "value_unit_verified": value_unit.is_ok(),
        "unit_note": if value_unit.is_ok() && qty_unit.is_ok() {
            json!(MARKET_FLOW_UNIT_BASIS)
        } else {
            text(doc.get("unit_note"))
        },
        "boards": boards,
    });
    for (key, unit) in [("value_unit", &value_unit), ("qty_unit", &qty_unit)] {
        if let Err(why) = unit {
            block[format!("{key}_blank_reason")] = blank::unjudgeable(
                why.clone(),
                "market_investor_flow.v1 단위 칸",
                "단위 대조 불가",
            );
        }
    }
    blank::reason_nulls(&mut block, |_| market_flow_missing(""));
    Ok(block)
}

/// The unit of the `market_investor_flow.v1` column `key` (`value_unit` · `qty_unit`): the TR's
/// `expected` unit when every board comes from [`MARKET_FLOW_TR`] and the producer, if it states a
/// verified unit, states that one ([`MARKET_FLOW_UNIT_BASIS`]); else why not. An unverified word is
/// a placeholder for the same column (files before 2026-10-25: `SHARES` · `KIS_TR_PBMN`).
fn market_flow_unit(
    doc: &Map<String, Value>,
    key: &str,
    expected: &'static str,
    from_tr: bool,
) -> Result<&'static str, String> {
    let expected_ko = if expected == MARKET_FLOW_VALUE_UNIT {
        "백만원"
    } else {
        "천주"
    };
    if !from_tr {
        return Err(
            "보드 원천이 KIS 시장별 투자자매매동향이 아님 — 그 단위 대조를 쓸 수 없어 단위를 정하지 않음"
                .to_string(),
        );
    }
    let verified = doc
        .get(&format!("{key}_verified"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    match doc.get(key).and_then(Value::as_str) {
        Some(stated) if verified && stated != expected => Err(format!(
            "생산자가 검증했다는 단위({stated})가 대조된 단위({expected_ko})와 다름 — 단위를 정하지 않음"
        )),
        _ => Ok(expected),
    }
}

/// The won sums one `flows.boards[]` row carries for `board` from the KR market totals
/// (`investor_market`, [`parse_market_flow`] + `status`): `amount_session` (the last settled row)
/// and `<group>_cum<n>_krw` over the last `n` rows ([`CUM_GROUPS`] × [`CUM_WINDOWS`]), with
/// `unit: "KRW"`. A sum is `null` + why when the totals are absent, their amount unit is not
/// known, the board has fewer than `n` rows, or a row in the window lacks the amount (never 0).
fn board_amounts(market: &Value, board: &str) -> Map<String, Value> {
    let source = "KIS 시장별 투자자매매동향(investor_flow.py --market KR)";
    let blank_all = |why: Value| -> Map<String, Value> {
        let mut out = Map::new();
        out.insert("amount_session".into(), Value::Null);
        for group in CUM_GROUPS {
            for n in CUM_WINDOWS {
                out.insert(format!("{group}_cum{n}_krw"), Value::Null);
            }
        }
        out.insert("unit".into(), json!("KRW"));
        out.insert("unit_verified".into(), Value::Bool(false));
        out.insert("unit_basis".into(), Value::Null);
        let mut value = Value::Object(out);
        blank::reason_nulls(&mut value, |_| why.clone());
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    };
    if market.get("status").and_then(Value::as_str) != Some("OK") {
        let why = text_of_reason(market.get("blank_reason"))
            .unwrap_or_else(|| KR_MARKET_MISSING.to_string());
        let status = market
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or("상태 없음");
        return blank_all(blank::unjudgeable(
            format!("시장 투자자 순매수 금액 없음 — {why}"),
            source,
            status,
        ));
    }
    if market.get("value_unit").and_then(Value::as_str) != Some(MARKET_FLOW_VALUE_UNIT) {
        let why = text_of_reason(market.get("value_unit_blank_reason"))
            .unwrap_or_else(|| "금액 단위 없음".to_string());
        return blank_all(blank::unjudgeable(
            format!("금액 단위를 정하지 못해 합을 싣지 않음 — {why}"),
            source,
            "단위 대조 불가",
        ));
    }
    let Some(rows) = market
        .get("boards")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|b| b.get("board").and_then(Value::as_str) == Some(board))
        .and_then(|b| b.get("rows"))
        .and_then(Value::as_array)
        .filter(|rows| !rows.is_empty())
    else {
        return blank_all(blank::unjudgeable(
            format!("시장 투자자 수급 문서에 {board} 보드 행 없음"),
            source,
            "행 없음",
        ));
    };
    let mut out = Map::new();
    out.insert(
        "amount_session".into(),
        rows.last().map_or(Value::Null, |row| text(row.get("date"))),
    );
    for group in CUM_GROUPS {
        let key = format!("{group}_net_value");
        for n in CUM_WINDOWS {
            let field = format!("{group}_cum{n}_krw");
            if rows.len() < n {
                out.insert(field.clone(), Value::Null);
                out.insert(
                    format!("{field}_blank_reason"),
                    blank::not_ready(
                        format!("{n}거래일 합에 정산 행 {}개뿐", rows.len()),
                        Some(rows.len() as u64),
                        Some(n as u64),
                        "거래일",
                    ),
                );
                continue;
            }
            let window = &rows[rows.len() - n..];
            let missing = window.iter().find(|row| {
                row.get(&key)
                    .and_then(Value::as_f64)
                    .is_none_or(|v| !v.is_finite())
            });
            match missing {
                Some(row) => {
                    let date = row
                        .get("date")
                        .and_then(Value::as_str)
                        .unwrap_or("날짜 없음");
                    out.insert(field.clone(), Value::Null);
                    out.insert(
                        format!("{field}_blank_reason"),
                        blank::unjudgeable(
                            format!(
                                "{n}거래일 중 {date} 행에 이 투자자 금액 없음 — 0 으로 채우지 않음"
                            ),
                            source,
                            "값 없음",
                        ),
                    );
                }
                None => {
                    let millions: f64 = window
                        .iter()
                        .filter_map(|row| row.get(&key).and_then(Value::as_f64))
                        .sum();
                    out.insert(field, json!(millions * KRW_PER_MILLION));
                }
            }
        }
    }
    out.insert("unit".into(), json!("KRW"));
    out.insert("unit_verified".into(), Value::Bool(true));
    out.insert("unit_basis".into(), json!(MARKET_FLOW_UNIT_BASIS));
    out
}

/// The version of the market flow reading's rules (`investor_market.reading`).
pub const FLOW_READING_RULE: &str = "kr-market-flow-reading.2026-10-25.1";
/// The investors the reading reads (foreign · institution · individual), in that order.
const READING_GROUPS: [(&str, &str); 3] = [
    ("foreign", "외국인"),
    ("institution", "기관"),
    ("individual", "개인"),
];
/// The rule in words (`investor_market.reading.rule_text`).
const FLOW_READING_TEXT: &str = "보드마다 최신 정산 세션의 외국인 · 기관 · 개인 순매수 금액(백만원 → 억 · 조) — 규모 = 그 금액의 절댓값 ÷ \
    최근 20정산 세션(최신 포함) 하루 순매수 절댓값 평균 · 연속 = 최신 세션부터 같은 방향 세션 수 · 20세션 최대 = 창 안 같은 방향 중 가장 큼 · \
    가장 크게 판 주체와 가장 크게 산 주체를 한 줄로(\"외국인 매도를 기관이 받음\") — 사실 문장, 판정 · 점수 아님";

/// A million-won amount as 억 · 조 (the desk's `krw100m`): 1조 and over two decimals, 1억 and over
/// whole 억 with separators, under 1억 two decimals; signed `+` / `−`.
#[allow(clippy::cast_possible_truncation)]
fn eok(million: f64) -> String {
    let won = million * KRW_PER_MILLION;
    let sign = if won > 0.0 {
        "+"
    } else if won < 0.0 {
        "−"
    } else {
        ""
    };
    let a = won.abs();
    let trim = |text: String| -> String {
        if text.contains('.') {
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        } else {
            text
        }
    };
    if a >= 1e12 {
        format!("{sign}{}조", trim(format!("{:.2}", a / 1e12)))
    } else if a >= 1e8 {
        let whole = (a / 1e8).round() as i64;
        let digits = whole.to_string();
        let mut grouped = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                grouped.push(',');
            }
            grouped.push(c);
        }
        format!("{sign}{grouped}억")
    } else {
        let small = trim(format!("{:.2}", a / 1e8));
        if small == "0" {
            "0억".to_string()
        } else {
            format!("{sign}{small}억")
        }
    }
}

/// One investor's latest net amount against its 20 settled sessions.
struct Investor {
    label: &'static str,
    group: &'static str,
    latest: f64,
    /// |latest| ÷ the window's mean |net|, one decimal (`None`: a row of the window lacks it).
    scale: Option<f64>,
    /// Sessions from the latest with the same direction.
    streak: usize,
    /// The latest is the largest of its direction in the window.
    window_extreme: bool,
    window: usize,
}

/// The investor `group`'s reading over `rows` (oldest first); `Err` = why not.
#[allow(clippy::cast_precision_loss)]
fn investor_reading(
    rows: &[Value],
    group: &'static str,
    label: &'static str,
) -> Result<Investor, String> {
    let key = format!("{group}_net_value");
    let value = |row: &Value| {
        row.get(&key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
    };
    let last = rows.last().ok_or("정산 행 없음")?;
    let latest = value(last).ok_or_else(|| {
        format!(
            "{} 행에 {label} 순매수 금액 없음 — 0 으로 채우지 않음",
            last.get("date").and_then(Value::as_str).unwrap_or("최신")
        )
    })?;
    let window: Vec<Option<f64>> = rows.iter().map(value).collect();
    let known: Vec<f64> = window.iter().flatten().copied().collect();
    let scale = (known.len() == window.len() && !known.is_empty())
        .then(|| known.iter().map(|v| v.abs()).sum::<f64>() / known.len() as f64)
        .filter(|mean| *mean > 0.0)
        .map(|mean| ((latest.abs() / mean) * 10.0).round() / 10.0);
    let sign = latest.signum();
    let streak = if latest == 0.0 {
        0
    } else {
        window
            .iter()
            .rev()
            .take_while(|v| v.is_some_and(|v| v != 0.0 && v.signum() == sign))
            .count()
    };
    let window_extreme = latest != 0.0
        && known
            .iter()
            .filter(|v| v.signum() == sign)
            .all(|v| v.abs() <= latest.abs());
    Ok(Investor {
        label,
        group,
        latest,
        scale,
        streak,
        window_extreme,
        window: rows.len(),
    })
}

/// `2026-10-23` → `10월 23일`.
fn day_words(date: &str) -> String {
    match (date.get(5..7), date.get(8..10)) {
        (Some(m), Some(d)) => format!(
            "{}월 {}일",
            m.trim_start_matches('0'),
            d.trim_start_matches('0')
        ),
        _ => date.to_string(),
    }
}

/// One board's reading line: who bought and sold, the largest actor's size against its 20
/// sessions, and who took the other side — every number from the producer's rows.
fn board_reading(board: &Value) -> Value {
    let name = board
        .get("board")
        .and_then(Value::as_str)
        .unwrap_or("보드")
        .to_string();
    let rows: Vec<Value> = board
        .get("rows")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let date = rows
        .last()
        .and_then(|row| row.get("date"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut readings = Vec::new();
    for (group, label) in READING_GROUPS {
        match investor_reading(&rows, group, label) {
            Ok(reading) => readings.push(reading),
            Err(why) => {
                let reason = blank::unjudgeable(
                    format!("{name} 수급 해석 없음 — {why}"),
                    "market_investor_flow.v1 boards[].rows",
                    "값 없음",
                );
                let session = if date.is_empty() {
                    Value::Null
                } else {
                    json!(date)
                };
                let mut out = json!({
                    "board": name, "session": session, "text": null, "investors": null,
                });
                blank::reason_nulls(&mut out, |_| reason.clone());
                return out;
            }
        }
    }
    let side = |r: &Investor| {
        if r.latest > 0.0 {
            "순매수"
        } else if r.latest < 0.0 {
            "순매도"
        } else {
            "순매수 0"
        }
    };
    let lead = readings
        .iter()
        .max_by(|a, b| a.latest.abs().total_cmp(&b.latest.abs()))
        .map(|r| r.group);
    let parts: Vec<String> = readings
        .iter()
        .map(|r| {
            let mut words = format!("{} {} {}", r.label, eok(r.latest), side(r));
            if Some(r.group) == lead {
                let mut detail = Vec::new();
                if let Some(scale) = r.scale {
                    detail.push(format!("{}세션 하루 평균 규모의 {scale:.1}배", r.window));
                }
                if r.streak >= 2 {
                    detail.push(format!("{}세션 연속", r.streak));
                }
                if r.window_extreme && r.window >= 2 {
                    detail.push(format!("{}세션 중 가장 큰 {}", r.window, side(r)));
                }
                if !detail.is_empty() {
                    words.push_str(&format!("({})", detail.join(" · ")));
                }
            }
            words
        })
        .collect();
    let seller = readings
        .iter()
        .filter(|r| r.latest < 0.0)
        .min_by(|a, b| a.latest.total_cmp(&b.latest));
    let buyer = readings
        .iter()
        .filter(|r| r.latest > 0.0)
        .max_by(|a, b| a.latest.total_cmp(&b.latest));
    let close = match (seller, buyer) {
        (Some(s), Some(b)) if s.latest.abs() >= b.latest.abs() => {
            format!("{} 매도를 {}이 받음", s.label, b.label)
        }
        (Some(s), Some(b)) => format!("{} 매수에 {}이 물량을 내줌", b.label, s.label),
        (None, Some(_)) => "세 주체 모두 순매수".to_string(),
        (Some(_), None) => "세 주체 모두 순매도".to_string(),
        (None, None) => "세 주체 모두 순매수 0".to_string(),
    };
    let text = format!(
        "{name} {} — {} — {close}",
        day_words(&date),
        parts.join(" · ")
    );
    let investors: Vec<Value> = readings
        .iter()
        .map(|r| {
            let mut row = json!({
                "group": r.group,
                "net_value": r.latest,
                "scale_vs_window": r.scale,
                "streak": r.streak,
                "window_extreme": r.window_extreme,
                "window_sessions": r.window,
            });
            blank::reason_nulls(&mut row, |_| {
                blank::unjudgeable(
                    format!(
                        "{name} {} 창 안에 이 투자자 금액이 빈 행이 있음 — 규모를 비교하지 않음",
                        r.label
                    ),
                    "market_investor_flow.v1 boards[].rows",
                    "값 없음",
                )
            });
            row
        })
        .collect();
    json!({"board": name, "session": date, "text": text, "investors": investors})
}

/// The `investor_market.reading` block: one line per board ([`FLOW_READING_RULE`]), only over a
/// read document whose amount unit is the TR's (million won) — else `null` and why.
fn market_reading(market: &Value) -> (Value, Option<Value>) {
    if market.get("status").and_then(Value::as_str) != Some("OK") {
        let why = text_of_reason(market.get("blank_reason"))
            .unwrap_or_else(|| KR_MARKET_MISSING.to_string());
        return (
            Value::Null,
            Some(blank::unjudgeable(
                format!("시장 투자자 수급 해석 없음 — {why}"),
                "market_investor_flow.v1",
                "문서 없음",
            )),
        );
    }
    if market.get("value_unit").and_then(Value::as_str) != Some(MARKET_FLOW_VALUE_UNIT) {
        let why = text_of_reason(market.get("value_unit_blank_reason"))
            .unwrap_or_else(|| "금액 단위 없음".to_string());
        return (
            Value::Null,
            Some(blank::unjudgeable(
                format!("금액 단위를 정하지 못해 수급 해석을 쓰지 않음 — {why}"),
                "market_investor_flow.v1 value_unit",
                "단위 대조 불가",
            )),
        );
    }
    let boards: Vec<Value> = market
        .get("boards")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(board_reading)
        .collect();
    (
        json!({
            "rule": FLOW_READING_RULE,
            "rule_text": FLOW_READING_TEXT,
            "authority": "EXPLANATION_ONLY",
            "boards": boards,
        }),
        None,
    )
}

/// A reason's sentence — a string, or a reason object's `text`.
fn text_of_reason(reason: Option<&Value>) -> Option<String> {
    match reason? {
        Value::String(text) if !text.is_empty() => Some(text.clone()),
        Value::Object(map) => map.get("text").and_then(Value::as_str).map(str::to_string),
        _ => None,
    }
}

/// `finra_short_volume.v1` → the `us_short_volume` block (per-symbol rows left out).
pub fn parse_finra(bytes: &[u8]) -> Result<Value, String> {
    let doc: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let doc = schema_object(&doc, FINRA_SCHEMA)?;
    let totals = doc.get("totals").and_then(Value::as_object);
    let pick = |key: &str| number(totals.and_then(|t| t.get(key)));
    let sectors = doc.get("sectors").and_then(Value::as_array).map(|rows| {
        rows.iter()
            .filter_map(Value::as_object)
            .map(|row| {
                let mut row = json!({
                    "sector": text(row.get("sector")),
                    "symbols": number(row.get("symbols")),
                    "short_volume": number(row.get("short_volume")),
                    "total_volume": number(row.get("total_volume")),
                    "short_ratio": number(row.get("short_ratio")),
                });
                blank::reason_nulls(&mut row, |_| finra_missing("sectors[]"));
                row
            })
            .collect::<Vec<_>>()
    });
    let mut totals_block = json!({
        "symbols": pick("symbols"),
        "short_volume": pick("short_volume"),
        "total_volume": pick("total_volume"),
        "short_ratio": pick("short_ratio"),
        "universe_symbols": pick("universe_symbols"),
        "missing_symbols": pick("missing_symbols"),
    });
    blank::reason_nulls(&mut totals_block, |_| finra_missing("totals"));
    let sectors_reason = text(doc.get("sectors_blank_reason"));
    let has_sectors = sectors.is_some();
    let mut block = json!({
        "market": "US",
        "trade_date": text(doc.get("trade_date")),
        "generated_at": time_of(doc.get("generated_at_utc")),
        "source": text(doc.get("source")),
        "basis": text(doc.get("basis")),
        "totals": totals_block,
        "sectors": sectors,
        "sector_source": text(doc.get("sector_source")),
        "sectors_blank_reason": sectors_reason.clone(),
    });
    // No sector sums (no screener cache that day): no sector source either — the producer's own
    // reason for the sums says why.
    if !has_sectors && block["sector_source"].is_null() {
        block["sector_source_blank_reason"] =
            blank::not_applicable(match sectors_reason.as_str() {
                Some(why) => format!("섹터별 합 없음 — 섹터 원천도 없음: {why}"),
                None => "섹터별 합 없음 — 섹터 원천도 없음".to_string(),
            });
    }
    blank::reason_nulls(&mut block, |_| finra_missing(""));
    Ok(block)
}

/// Why a cell of `market_investor_flow.v1` is blank: the producer's document does not state it
/// (`at` = the block it sits in).
fn market_flow_missing(at: &str) -> Value {
    let input = if at.is_empty() {
        "market_investor_flow.v1".to_string()
    } else {
        format!("market_investor_flow.v1 {at}")
    };
    blank::unjudgeable(
        "KIS 시장 수급 문서(investor_flow.py --market KR)에 이 값 없음 — 채우지 않음",
        &input,
        "값 없음",
    )
}

/// Why a cell of `finra_short_volume.v1` is blank: the producer's document does not state it
/// (`at` = the block it sits in) — never 0.
fn finra_missing(at: &str) -> Value {
    let input = if at.is_empty() {
        "finra_short_volume.v1".to_string()
    } else {
        format!("finra_short_volume.v1 {at}")
    };
    blank::unjudgeable(
        "FINRA 공매도 문서(investor_flow.py --market US)에 이 값 없음 — 0 으로 채우지 않음",
        &input,
        "값 없음",
    )
}

/// The reference files the importer thread polls every tick (changed files only).
#[derive(Debug)]
pub struct RefFiles {
    root: PathBuf,
    dictionary: CachedFile<SymbolDictionary>,
    kr_market: CachedFile<Value>,
    finra: CachedFile<Value>,
    finra_dir_error: Option<String>,
}

impl RefFiles {
    /// The files below `root`; nothing is read until [`RefFiles::poll`].
    pub fn new(root: &Path) -> RefFiles {
        RefFiles {
            root: root.to_path_buf(),
            dictionary: CachedFile::new(root, DICTIONARY_REL),
            kr_market: CachedFile::new(root, KR_MARKET_FLOW_REL),
            finra: CachedFile::new(root, &format!("{FINRA_DIR_REL}/US_<date>.json")),
            finra_dir_error: None,
        }
    }

    /// The latest `US_YYYY-MM-DD.json` name of the FINRA folder.
    fn latest_finra(&mut self) -> Option<String> {
        let entries = match std::fs::read_dir(self.root.join(FINRA_DIR_REL)) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.finra_dir_error = None;
                return None;
            }
            Err(error) => {
                self.finra_dir_error = Some(format!("{FINRA_DIR_REL}: {error}"));
                return None;
            }
        };
        self.finra_dir_error = None;
        entries
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| {
                name.len() == "US_YYYY-MM-DD.json".len()
                    && name.starts_with("US_")
                    && name.ends_with(".json")
                    && chrono::NaiveDate::parse_from_str(&name[3..13], "%Y-%m-%d").is_ok()
            })
            .max()
    }

    /// Re-reads what changed. Returns whether the dictionary changed (the
    /// name index is rebuilt then).
    pub fn poll(&mut self) -> bool {
        let dictionary = self.dictionary.poll(parse_dictionary);
        self.kr_market.poll(parse_market_flow);
        if let Some(name) = self.latest_finra() {
            let rel = format!("{FINRA_DIR_REL}/{name}");
            let root = self.root.clone();
            self.finra.retarget(&root, &rel);
            self.finra.poll(parse_finra);
        } else {
            let root = self.root.clone();
            self.finra
                .retarget(&root, &format!("{FINRA_DIR_REL}/US_<date>.json"));
            self.finra.poll(parse_finra);
        }
        dictionary
    }

    /// The dictionary, when it was read.
    pub fn dictionary(&self) -> Option<&SymbolDictionary> {
        self.dictionary.outcome.loaded()
    }

    /// The dictionary's `source.files[]` entry.
    pub fn dictionary_file(&self) -> SourceFile {
        self.dictionary
            .source_file("symbol_dictionary", DICTIONARY_MISSING)
    }

    fn block(file: &CachedFile<Value>, missing: &str) -> Value {
        match &file.outcome {
            Outcome::Loaded(value) => {
                let mut out = value.clone();
                out["status"] = json!("OK");
                out["blank_reason"] = Value::Null;
                out
            }
            Outcome::Missing => json!({"status": "MISSING", "blank_reason": missing}),
            Outcome::Unreadable(reason) => json!({"status": "UNREADABLE", "blank_reason": reason}),
        }
    }

    /// Adds the KR market investor totals and the US FINRA short-volume axis
    /// to `ui.sector_flow.v1`, says why the US has no flows, and gives each
    /// `flows.boards[]` row its won sums from those totals ([`board_amounts`]).
    pub fn augment_sector_flow(&self, output: &mut ModelOutput) {
        let Some(data) = output.data.as_object_mut() else {
            return;
        };
        let mut market = Self::block(&self.kr_market, KR_MARKET_MISSING);
        let (reading, reading_why) = market_reading(&market);
        market["reading"] = reading;
        if let Some(why) = reading_why {
            market["reading_blank_reason"] = why;
        }
        if let Some(boards) = data
            .get_mut("flows")
            .and_then(|flows| flows.get_mut("boards"))
            .and_then(Value::as_array_mut)
        {
            for row in boards.iter_mut().filter_map(Value::as_object_mut) {
                let name = row
                    .get("board")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                row.extend(board_amounts(&market, &name));
            }
        }
        data.insert("investor_market".into(), market);
        let mut finra = Self::block(&self.finra, FINRA_MISSING);
        if let Some(error) = &self.finra_dir_error {
            finra = json!({"status": "UNREADABLE", "blank_reason": error});
        }
        finra["source_stopped"] = json!(FINRA_STOPPED);
        data.insert("us_short_volume".into(), finra);
        data.insert("us_flows_blank_reason".into(), json!(US_FLOWS_REASON));
        output.files.push(
            self.kr_market
                .source_file("kr_market_investor_flow", KR_MARKET_MISSING),
        );
        output.files.push(
            self.finra
                .source_file("us_finra_short_volume", FINRA_MISSING),
        );
    }
}

// ── per-instrument side files (read when requested) ─────────────────────────

/// One side file as a request read it.
pub fn read_side(
    root: &Path,
    rel: String,
    name: &'static str,
    schema: &str,
    missing: &str,
) -> (Option<Map<String, Value>>, SourceFile) {
    let path = root.join(&rel);
    let file = |status, reason: Option<String>, mtime| SourceFile {
        name,
        path: rel.clone(),
        mtime,
        status,
        blank_reason: reason,
    };
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                None,
                file(SourceStatus::Missing, Some(missing.to_string()), None),
            );
        }
        Err(error) => {
            return (
                None,
                file(
                    SourceStatus::Unreadable,
                    Some(format!(
                        "지금 읽을 수 없음(생산자 교체 중일 수 있음) — {error}"
                    )),
                    None,
                ),
            );
        }
    };
    let mtime = std::fs::metadata(&path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(crate::legacy_import::system_time_us)
        .and_then(rfc3339_micros);
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(doc)) if doc.get("schema").and_then(Value::as_str) == Some(schema) => {
            (Some(doc), file(SourceStatus::Ok, None, mtime))
        }
        Ok(_) => (
            None,
            file(
                SourceStatus::Unreadable,
                Some(format!("schema 가 {schema} 이 아님")),
                mtime,
            ),
        ),
        Err(error) => (
            None,
            file(
                SourceStatus::Unreadable,
                Some(format!("JSON 아님 — {error}")),
                mtime,
            ),
        ),
    }
}

/// The KR headlines read at view time ([`InstrumentExtras::news_view`]): the rows found and how many
/// the analysis judged.
#[derive(Clone, Debug, Default)]
pub struct KrNewsView {
    /// The rows found in the 21-day window.
    pub rows: Vec<serde_json::Map<String, serde_json::Value>>,
    /// The headlines the analysis judged (`news_activity.items`).
    pub judged: usize,
    /// Judged headlines in the window left out as not about the company
    /// (`stock_analysis::news_relevance` — an analysis made before that rule judged every raw
    /// item of the name search).
    pub not_about: usize,
    /// Why the rule ran without its listed-name dictionary (fallback mode), when it did.
    pub relevance_fallback: Option<String>,
}

/// What the overview and flow tabs add from the side files.
#[derive(Debug, Default)]
pub struct InstrumentExtras {
    /// Research financial calculation, carried only after the instrument reader checks its pins.
    pub financial_comparison: Value,
    /// Original deep-analysis document receipt of that calculation.
    pub financial_comparison_source: Value,
    /// Independent financial calculation fingerprint (does not change score weights).
    pub financial_comparison_revision: Value,
    /// `horizon_scores` (overview) or `null`.
    pub horizon: Value,
    /// `sleeves` (overview) or `null`.
    pub sleeves: Value,
    /// Why the two are `null`.
    pub scores_reason: Option<(String, String)>,
    /// `metric_evaluations` (overview, `metric_evaluations.v1`) or `null`.
    pub metric_evaluations: Value,
    /// Why `metric_evaluations` is `null`.
    pub metric_reason: Option<String>,
    /// `investor_latest` (overview) or `null`.
    pub investor_latest: Value,
    /// `investor_estimate` (overview · flow) or `null`.
    pub investor_estimate: Value,
    /// `investor_daily` (flow) or `null`.
    pub investor_daily: Value,
    /// Why the investor blocks are `null`.
    pub investor_reason: Option<String>,
    /// The canonical dataset window read for `investor_daily` (its sessions, oldest first, and
    /// this instrument's cells) — kept so a basis ending on an earlier session gets the stats of
    /// that session ([`InstrumentExtras::investor_stats_through`]).
    pub investor_window: Option<(Vec<NaiveDate>, Vec<FlowCell>)>,
    /// KR headlines read at view time (news tab): the analysis' `news_activity.items` keys found in
    /// `company_news.v1` KR's 21-day window, as news rows (`title` · `published_at` · `source` ·
    /// `url` · `source_revision` = the item key) with their `tone` / `tone_terms` — the stored
    /// document keeps no article (Naver terms K1). `None` = not read (another tab or market);
    /// `Err` = why the window could not be read.
    /// With the rows, how many headlines the analysis judged (G2-T3 L10: "판정 N건 중 M건").
    pub news_view: Option<Result<KrNewsView, String>>,
    /// The side files read.
    pub files: Vec<SourceFile>,
    /// O-30c: US SEC 8-K titles with the poll's reading of their text (` [3.01:…]`,
    /// ` [1.01:MERGER_CASH@61.20]`) by accession — the disclosure line's kernel text
    /// ([`sec_reading_titles`]); empty for KR or when the lake has none.
    pub sec_titles: std::sync::Arc<std::collections::BTreeMap<String, String>>,
}

/// O-30c: the US SEC 8-K titles with a reading of their text, this year's and last year's, read
/// once per partition generation and shared (`runner_inputs::sec_reading_titles`); empty when the
/// lake cannot be read (the line then reads the analysis' `form:items`, as before).
pub fn sec_reading_titles(
    root: &Path,
) -> std::sync::Arc<std::collections::BTreeMap<String, String>> {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex, OnceLock};
    type Cache = Mutex<Option<(Vec<(i32, u64)>, Arc<BTreeMap<String, String>>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let canonical = root.join("data").join("lake").join("canonical");
    let year = chrono::Datelike::year(&chrono::Utc::now().date_naive());
    let years = [year - 1, year];
    let generations: Vec<(i32, u64)> = years
        .iter()
        .filter_map(|&y| {
            let partition = format!("market=US/source=sec_edgar/period={y:04}");
            let dir = stock_lake::layout::partition_dir(&canonical, "events", &partition).ok()?;
            stock_lake::layout::read_current(&dir)
                .ok()
                .flatten()
                .map(|g| (y, g))
        })
        .collect();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    let mut held = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((read, titles)) = held.as_ref()
        && *read == generations
    {
        return Arc::clone(titles);
    }
    let mut titles = BTreeMap::new();
    for &(y, _) in &generations {
        if let Ok(Some((_, read))) =
            crate::composition::runner_inputs::sec_reading_titles(&canonical, y)
        {
            titles.extend(read);
        }
    }
    let titles = Arc::new(titles);
    *held = Some((generations, Arc::clone(&titles)));
    titles
}

impl InstrumentExtras {
    /// `investor_daily.stats` of the same canonical window cut at `through` (its sessions up to
    /// and including it) — the facts as of that session, never another day's. `Err` says why
    /// there are none: no window read, or `through` not among its sessions.
    pub fn investor_stats_through(&self, through: NaiveDate) -> Result<Value, String> {
        let Some((sessions, cells)) = &self.investor_window else {
            return Err(self
                .investor_reason
                .clone()
                .unwrap_or_else(|| "정본 수급(investor_flows) 창을 읽지 않음".to_string()));
        };
        let Some(at) = sessions.iter().position(|d| *d == through) else {
            return Err(format!(
                "정본 수급 창(최근 {}세션)에 {} 세션이 없음",
                sessions.len(),
                through.format("%Y-%m-%d")
            ));
        };
        let end = (at + 1).min(cells.len());
        Ok(flow_stats(&sessions[..end], &cells[..end]))
    }
}

fn scores_rel(inst: &Instrument) -> String {
    format!(
        "data/{}/{}/{}",
        stock_analysis::ANALYSIS_LAKE,
        stock_lake::analysis_schema::ANALYSIS_SCORES_DATASET,
        stock_analysis::deep::deep_partition(
            inst.market,
            stock_analysis::deep::bucket_of(&inst.symbol)
        )
    )
}

/// The instrument's stored score document from the analysis lake (`analysis_scores.v1`, the
/// store the `analysis_scores` producer writes) — `MISSING` when none, `UNREADABLE` (with why)
/// when the lake cannot be read now or the document is not `company_analysis_scores.v1`.
fn read_scores(root: &Path, inst: &Instrument) -> (Option<Map<String, Value>>, SourceFile) {
    let rel = scores_rel(inst);
    let file = |status, reason: Option<String>, mtime| SourceFile {
        name: "company_analysis_scores",
        path: rel.clone(),
        mtime,
        status,
        blank_reason: reason,
    };
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let row = match stock_analysis::scores::get(&lake, inst.market, &inst.symbol) {
        Ok(Some(row)) => row,
        Ok(None) => {
            return (
                None,
                file(
                    SourceStatus::Missing,
                    Some(SCORES_MISSING.to_string()),
                    None,
                ),
            );
        }
        Err(error) => {
            return (
                None,
                file(
                    SourceStatus::Unreadable,
                    Some(format!("지금 읽을 수 없음 — {error}")),
                    None,
                ),
            );
        }
    };
    let mtime = rfc3339_micros(row.written_at_ns / 1_000);
    match serde_json::from_str::<Value>(&row.document) {
        Ok(Value::Object(doc))
            if doc.get("schema").and_then(Value::as_str) == Some(SCORES_SCHEMA) =>
        {
            (Some(doc), file(SourceStatus::Ok, None, mtime))
        }
        Ok(_) => (
            None,
            file(
                SourceStatus::Unreadable,
                Some(format!("schema 가 {SCORES_SCHEMA} 이 아님")),
                mtime,
            ),
        ),
        Err(error) => (
            None,
            file(
                SourceStatus::Unreadable,
                Some(format!("JSON 아님 — {error}")),
                mtime,
            ),
        ),
    }
}

fn investor_rel(inst: &Instrument) -> String {
    format!("data/observe/investor_flow/KR/{}.json", inst.symbol)
}

/// The stored horizon scores and sleeves, when they rest on the analysis
/// `analysis_id` the request read.
fn score_blocks(
    doc: Option<&Map<String, Value>>,
    analysis_id: Option<&str>,
) -> (Value, Value, Option<(String, String)>) {
    let Some(doc) = doc else {
        return (
            Value::Null,
            Value::Null,
            Some((
                format!("지평 점수 — {SCORES_MISSING}"),
                format!("슬리브 신호·반대 근거 — {SCORES_MISSING}"),
            )),
        );
    };
    let stored = doc
        .get("analysis")
        .and_then(|a| a.get("analysis_id"))
        .and_then(Value::as_str);
    if stored.is_none() || stored != analysis_id {
        let why = format!(
            "저장 파일의 분석 {} ≠ 지금 정본 {} — 재산출 대기",
            stored.unwrap_or("없음"),
            analysis_id.unwrap_or("없음")
        );
        return (
            Value::Null,
            Value::Null,
            Some((
                format!("지평 점수 — {why}"),
                format!("슬리브 신호·반대 근거 — {why}"),
            )),
        );
    }
    let horizon = doc
        .get("horizon_decision_scores")
        .and_then(Value::as_object);
    let horizon_value = horizon.map_or(Value::Null, |h| {
        let mut value = json!({
            "schema_version": text(h.get("schema_version")),
            "authority": text(h.get("authority")),
            "aggregation_rule": text(h.get("aggregation_rule")),
            "cutoffs": h.get("cutoffs").cloned().unwrap_or(Value::Null),
            "pit_cutoff": time_of(h.get("pit_cutoff")),
            "decision_cutoff": time_of(h.get("decision_cutoff")),
            "price_receipt": h.get("price_receipt").and_then(Value::as_object).map_or(Value::Null, |r| json!({
                "value": number(r.get("value")),
                "as_of": time_of(r.get("as_of")),
                "source": text(r.get("source")),
                "status": text(r.get("status")),
                "stale": r.get("stale").and_then(Value::as_bool),
            })),
            "scores": h.get("scores").cloned().unwrap_or(Value::Null),
            "generated_at": time_of(doc.get("generated_at_utc")),
            "formula_revision": text(doc.get("formula_revision")),
        });
        for key in ["filing_risk_status", "filing_assessments", "filing_surface", "daily_basis", "analysis_reprocessing"] {
            if let Some(field) = h.get(key) {
                value[key] = field.clone();
            }
        }
        value
    });
    let sleeves = doc
        .get("investment_sleeves")
        .and_then(Value::as_array)
        .map_or(Value::Null, |rows| {
            Value::Array(
                rows.iter()
                    .filter_map(Value::as_object)
                    .map(|row| {
                        json!({
                            "sleeve": text(row.get("sleeve")),
                            "status": text(row.get("status")),
                            "score": number(row.get("score")),
                            "observed_signals": row.get("observed_signals").cloned().unwrap_or(json!([])),
                            "counter_evidence": row.get("counter_evidence").cloned().unwrap_or(json!([])),
                            "missing_capabilities": row.get("missing_capabilities").cloned().unwrap_or(json!([])),
                            "authority": text(row.get("authority")),
                        })
                    })
                    .collect(),
            )
        });
    (horizon_value, sleeves, None)
}

const METRIC_SCHEMA: &str = "metric_evaluations.v1";

/// One comparison (`sector` or `self_history`) of a metric, keys named.
fn comparison(value: Option<&Value>) -> Value {
    let Some(c) = value.and_then(Value::as_object) else {
        return Value::Null;
    };
    let numbers = |key: &str| {
        c.get(key)
            .and_then(Value::as_array)
            .map_or(json!([]), |rows| {
                Value::Array(rows.iter().map(|v| number(Some(v))).collect())
            })
    };
    let texts = |key: &str| {
        c.get(key)
            .and_then(Value::as_array)
            .map_or(json!([]), |rows| {
                Value::Array(rows.iter().map(|v| text(Some(v))).collect())
            })
    };
    json!({
        "status": text(c.get("status")),
        "group_basis": text(c.get("group_basis")),
        "group": text(c.get("group")),
        "sample": number(c.get("sample")),
        "min_sample": number(c.get("min_sample")),
        "percentile": number(c.get("percentile")),
        "rank_high": number(c.get("rank_high")),
        "median": number(c.get("median")),
        "position": text(c.get("position")),
        "verdict": text(c.get("verdict")),
        "peer_as_of_min": time_of(c.get("peer_as_of_min")),
        "peer_as_of_max": time_of(c.get("peer_as_of_max")),
        "periods": texts("periods"),
        "values": numbers("values"),
        "blank_reason": text(c.get("blank_reason")),
    })
}

/// The stored `metric_evaluations.v1` block, projected key by key (a value
/// that is not a finite number is `null`, a time that is not RFC 3339 UTC is
/// `null`); `null` + why when the file carries none (written before the
/// producer added it) or another schema.
fn metric_block(doc: Option<&Map<String, Value>>) -> (Value, Option<String>) {
    let Some(block) = doc
        .and_then(|d| d.get("metric_evaluations"))
        .and_then(Value::as_object)
    else {
        return (
            Value::Null,
            Some(
                "지표 판정 — 저장 파일에 metric_evaluations 없음(analysis_scores 재실행 전)"
                    .to_string(),
            ),
        );
    };
    if block.get("schema").and_then(Value::as_str) != Some(METRIC_SCHEMA) {
        return (
            Value::Null,
            Some(format!("지표 판정 — schema 가 {METRIC_SCHEMA} 이 아님")),
        );
    }
    let metrics: Vec<Value> = block
        .get("metrics")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|m| {
            json!({
                "metric": text(m.get("metric")),
                "unit": text(m.get("unit")),
                "direction": text(m.get("direction")),
                "value": number(m.get("value")),
                "period": text(m.get("period")),
                "as_of": time_of(m.get("as_of")),
                "status": text(m.get("status")),
                "blank_reason": text(m.get("blank_reason")),
                "sector": comparison(m.get("sector")),
                "self_history": comparison(m.get("self_history")),
            })
        })
        .collect();
    let universe = block.get("universe").and_then(Value::as_object);
    (
        json!({
            "schema": METRIC_SCHEMA,
            "rule_version": text(block.get("rule_version")),
            "as_of": time_of(block.get("as_of")),
            "universe_count": number(universe.and_then(|u| u.get("count"))),
            "rules": block.get("rules").filter(|r| r.is_object()).cloned().unwrap_or(Value::Null),
            "metrics": metrics,
        }),
        None,
    )
}

/// The intraday estimate of the `investor_flow.v1` side file (the settled
/// daily rows come from `investor_flows`, [`dataset_daily`]).
fn investor_estimate(doc: Option<&Map<String, Value>>) -> Value {
    doc.and_then(|d| d.get("intraday_estimate"))
        .and_then(Value::as_object)
        .map_or(Value::Null, |e| {
            json!({
                "session_date": text(e.get("session_date")),
                "observed_at": time_of(e.get("observed_at_utc")),
                "source": text(e.get("source")),
                "basis": text(e.get("basis")),
                "qty_unit": text(e.get("qty_unit")),
                "rows": e.get("rows").cloned().unwrap_or(json!([])),
            })
        })
}

/// One flow row of a dataset cell (`None` = a group's source field is blank).
fn dataset_row(date: NaiveDate, cell: &FlowCell) -> Option<Value> {
    let mut out = Map::new();
    out.insert("date".into(), json!(date.format("%Y-%m-%d").to_string()));
    for group in GROUPS {
        let (qty, value) = match cell {
            FlowCell::NoTrade => (Some(0), Some(0)),
            FlowCell::Flow(flow) => {
                let g = flow.group(group)?;
                (g.net_qty(), g.net_value)
            }
            FlowCell::Unknown => return None,
        };
        out.insert(format!("{group}_net_qty"), json!(qty?));
        out.insert(format!("{group}_net_value"), json!(value?));
    }
    Some(Value::Object(out))
}

/// The settled daily rows of `inst` from the canonical `investor_flows`
/// dataset, read LIVE at the request instant: the newest [`DAILY_ROWS`]
/// sessions the dataset covers ([`FlowCache::recent`]), the ticker's contiguous
/// known span ending at the newest (a not-traded session is 0 in every group,
/// an unknown one ends the span). → (latest, daily, why `latest` is null, receipt).
/// The canonical window read: its sessions and this instrument's cells.
type InvestorWindow = Option<(Vec<NaiveDate>, Vec<FlowCell>)>;

fn dataset_daily(
    root: &Path,
    inst: &Instrument,
) -> (Value, Value, Option<String>, SourceFile, InvestorWindow) {
    let rel = format!("{CANONICAL_LAKE_REL}/investor_flows");
    let receipt = |status, reason: Option<String>| SourceFile {
        name: "investor_flows",
        path: rel.clone(),
        mtime: None,
        status,
        blank_reason: reason,
    };
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_nanos()).ok())
        .unwrap_or(i64::MAX);
    let window = match INVESTOR_FLOW_MONTHS.recent(
        &root.join(CANONICAL_LAKE_REL),
        &inst.symbol,
        STATS_SESSIONS,
        now_ns,
    ) {
        Ok(window) => window,
        Err(error) => {
            let why = format!("외국인·기관 — investor_flows 를 읽지 못함: {error}");
            return (
                Value::Null,
                Value::Null,
                Some(why.clone()),
                receipt(SourceStatus::Unreadable, Some(why)),
                None,
            );
        }
    };
    let cells = window
        .cells
        .get(&inst.symbol)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut rows: Vec<Value> = Vec::new();
    for (date, cell) in window.sessions.iter().zip(cells).rev() {
        if rows.len() == DAILY_ROWS {
            break;
        }
        match dataset_row(*date, cell) {
            Some(row) => rows.push(row),
            None if rows.is_empty() => {}
            None => break,
        }
    }
    rows.reverse();
    let Some(last) = rows.last().cloned() else {
        let why = "외국인·기관 — investor_flows 에 이 종목의 정산된 일별 행 없음(적재 전이거나 수집 대상 밖)".to_string();
        return (
            Value::Null,
            Value::Null,
            Some(why.clone()),
            receipt(SourceStatus::Missing, Some(why)),
            None,
        );
    };
    let complete = window.complete_through();
    let head = json!({
        "source": "investor_flows",
        "decomposed": true,
        "through_session": last["date"],
        "complete_through": complete.map(|d| d.format("%Y-%m-%d").to_string()),
        "complete_through_blank_reason": complete.is_none().then(|| blank::not_ready(
            "창 안에 요청 시각까지 수집이 덮은 세션 없음 — 정산 완료 세션 없음",
            Some(0),
            Some(1),
            "세션",
        )),
        "value_unit": "KRW",
        "value_unit_note": null,
        "value_unit_note_blank_reason": blank::not_applicable(
            "금액은 원(KRW) 그대로 — 단위 주석 없음",
        ),
        "qty_unit": "SHARES",
    });
    let mut latest = head.clone();
    if let (Some(o), Some(r)) = (latest.as_object_mut(), last.as_object()) {
        o.extend(r.clone());
    }
    let mut daily = head;
    daily["rows_total_count"] = json!(rows.len());
    daily["rows"] = Value::Array(rows);
    daily["stats"] = flow_stats(&window.sessions, cells);
    let kept = Some((window.sessions.clone(), cells.to_vec()));
    (latest, daily, None, receipt(SourceStatus::Ok, None), kept)
}

/// One group's net KRW of a session as read: known (a traded session's own net), not traded, or
/// unknown (not ingested · never asked · the group missing from the row) — never folded into 0.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Net {
    Known(i64),
    NoTrade,
    Unknown,
}

fn net_of(cell: &FlowCell, group: &str) -> Net {
    match cell {
        FlowCell::Flow(flow) => flow
            .group(group)
            .and_then(|g| g.net_value)
            .map_or(Net::Unknown, Net::Known),
        FlowCell::NoTrade => Net::NoTrade,
        FlowCell::Unknown => Net::Unknown,
    }
}

/// `investor_daily.stats` over the window's sessions (oldest first) — facts, not a verdict
/// ([`STATS_RULE_TEXT`]). The desk shows them as they are; a judgement on them is another contract.
fn flow_stats(sessions: &[NaiveDate], cells: &[FlowCell]) -> Value {
    let n = sessions.len().min(cells.len());
    let mut groups = Map::new();
    for group in STATS_GROUPS {
        let nets: Vec<Net> = cells[..n].iter().map(|c| net_of(c, group)).collect();
        groups.insert(group.to_string(), group_stats(&nets));
    }
    let through = n
        .checked_sub(1)
        .and_then(|last| sessions.get(last))
        .map(|d| d.format("%Y-%m-%d").to_string());
    json!({
        "rule": STATS_RULE_TEXT,
        "window_sessions": n,
        "through_session": through,
        "through_session_blank_reason": through.is_none().then(|| blank::not_ready(
            "창 안 세션 없음 — 통계를 낸 세션 없음",
            Some(0),
            Some(1),
            "세션",
        )),
        "value_unit": "KRW",
        "groups": groups,
    })
}

fn group_stats(nets: &[Net]) -> Value {
    // Streak: from the newest session back while the sign holds.
    let mut days = 0usize;
    let mut side: Option<i64> = None;
    let mut end = "WINDOW";
    for net in nets.iter().rev() {
        match (*net, side) {
            (Net::Known(v), None) if v != 0 => {
                side = Some(v.signum());
                days = 1;
            }
            (Net::Known(v), Some(s)) if v.signum() == s => days += 1,
            (Net::Known(_), _) => {
                end = "SIGN";
                break;
            }
            (Net::NoTrade, _) => {
                end = "NO_TRADE";
                break;
            }
            (Net::Unknown, _) => {
                end = "UNKNOWN";
                break;
            }
        }
    }
    // A sum, or why none: the window is shorter than `k`, or a session of the last `k` has no row
    // (never folded into 0 — STATS_RULE_TEXT).
    let sum = |k: usize| -> (Value, Value) {
        if nets.len() < k {
            return (
                Value::Null,
                blank::not_ready(
                    format!("창 안 세션이 {k}개 미만 — {k}세션 합을 내지 않음"),
                    Some(u64::try_from(nets.len()).unwrap_or(u64::MAX)),
                    Some(u64::try_from(k).unwrap_or(u64::MAX)),
                    "세션",
                ),
            );
        }
        let mut total: i64 = 0;
        let mut missing = 0_usize;
        for net in &nets[nets.len() - k..] {
            match net {
                Net::Known(v) => total = total.saturating_add(*v),
                Net::NoTrade => {}
                Net::Unknown => missing += 1,
            }
        }
        if missing > 0 {
            return (
                Value::Null,
                blank::unjudgeable(
                    format!(
                        "최근 {k}세션 중 {missing}세션에 행 없음(요청 시각까지 적재 전 · 추적한 수집 없음 · 행에 이 투자자 금액 없음 중 하나) — 합을 0 으로 채우지 않음"
                    ),
                    "정본 investor_flows",
                    "행 없음",
                ),
            );
        }
        (json!(total), Value::Null)
    };
    let (sum_5, sum_5_why) = sum(5);
    let (sum_20, sum_20_why) = sum(20);
    let known: Vec<i64> = nets
        .iter()
        .filter_map(|n| match n {
            Net::Known(v) => Some(*v),
            _ => None,
        })
        .collect();
    let newest = match nets.last() {
        Some(Net::Known(v)) => Some(*v),
        _ => None,
    };
    let (pctile, pctile_blank) = match newest {
        None => (
            Value::Null,
            Some(match nets.last() {
                Some(Net::NoTrade) => "최신 세션 거래 없음",
                Some(Net::Unknown) => {
                    "최신 세션 행 없음(요청 시각까지 적재 전 · 이 종목을 추적한 수집 없음 · 행에 이 투자자 금액 없음 중 하나)"
                }
                _ => "창 안 세션 없음",
            }),
        ),
        Some(_) if known.len() < STATS_MIN_SAMPLE => (Value::Null, Some("거래한 세션이 20개 미만")),
        Some(x) => {
            let at_or_below = known.iter().filter(|v| **v <= x).count();
            (
                json!(((at_or_below as f64 / known.len() as f64) * 1000.0).round() / 10.0),
                None,
            )
        }
    };
    let streak_side = match side {
        Some(1) => json!("BUY"),
        Some(-1) => json!("SELL"),
        _ => Value::Null,
    };
    let streak_side_why = streak_side.is_null().then(|| {
        blank::not_applicable(match end {
            "NO_TRADE" => "최신 세션 거래 없음 — 연속 방향 없음",
            "UNKNOWN" => "최신 세션 행 없음 — 연속 방향 없음",
            _ => "창 안에 순매수가 0 이 아닌 세션 없음 — 연속 방향 없음",
        })
    });
    json!({
        "streak_days": days,
        "streak_side": streak_side,
        "streak_side_blank_reason": streak_side_why,
        "streak_end": end,
        "sum_5": sum_5,
        "sum_5_blank_reason": sum_5_why,
        "sum_20": sum_20,
        "sum_20_blank_reason": sum_20_why,
        "pctile": pctile,
        "pctile_n": known.len(),
        "pctile_blank_reason": pctile_blank,
    })
}

/// Reads the side files of `inst` for the overview (`scores` true) or flow tab.
pub fn instrument_extras(
    root: &Path,
    inst: &Instrument,
    analysis_id: Option<&str>,
    scores: bool,
) -> InstrumentExtras {
    let mut out = InstrumentExtras::default();
    if scores {
        let (doc, file) = read_scores(root, inst);
        if let Some(stored) = &doc {
            out.financial_comparison = stored
                .get("financial_comparison")
                .cloned()
                .unwrap_or(Value::Null);
            out.financial_comparison_source =
                stored.get("analysis").cloned().unwrap_or(Value::Null);
            out.financial_comparison_revision = stored
                .get("financial_comparison_revision")
                .cloned()
                .unwrap_or(Value::Null);
        }
        let (horizon, sleeves, reason) = score_blocks(doc.as_ref(), analysis_id);
        let (metrics, metric_reason) = match &reason {
            // The same analysis gate as the scores: a stored file resting on
            // another analysis revision carries none of its blocks.
            Some((horizon_reason, _)) => (
                Value::Null,
                Some(horizon_reason.replacen("지평 점수", "지표 판정", 1)),
            ),
            None => metric_block(doc.as_ref()),
        };
        out.horizon = horizon;
        out.sleeves = sleeves;
        out.scores_reason = reason;
        out.metric_evaluations = metrics;
        out.metric_reason = metric_reason;
        out.files.push(file);
    }
    if inst.market == "KR" {
        let (doc, file) = read_side(
            root,
            investor_rel(inst),
            "investor_flow",
            INVESTOR_SCHEMA,
            KR_INVESTOR_MISSING,
        );
        let (latest, daily, reason, lake, window) = dataset_daily(root, inst);
        out.investor_window = window;
        out.investor_latest = latest;
        out.investor_estimate = investor_estimate(doc.as_ref());
        out.investor_daily = daily;
        out.investor_reason = reason;
        out.files.push(lake);
        out.files.push(file);
    } else {
        out.investor_reason = Some(US_INVESTOR_REASON.to_string());
    }
    if inst.market == "US" {
        out.sec_titles = sec_reading_titles(root);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow_rows() -> Vec<Value> {
        let mut rows: Vec<Value> = (1..=18)
            .map(|day| {
                json!({"date": format!("2026-09-{day:02}"), "foreign_net_value": 5_000.0,
                       "institution_net_value": 1_000.0, "individual_net_value": -1_000.0})
            })
            .collect();
        rows.push(json!({"date": "2026-10-22", "foreign_net_value": -20_000.0,
                         "institution_net_value": 1_000.0, "individual_net_value": -1_000.0}));
        rows.push(
            json!({"date": "2026-10-23", "foreign_net_value": -971_662.0,
                         "institution_net_value": 867_704.0, "individual_net_value": 32_302.0}),
        );
        rows
    }

    /// 정민님 2026-10-25: 수급도 해석 — who bought and sold, the size against 20 sessions.
    #[test]
    fn the_flow_reading_names_the_sides_and_the_size_against_twenty_sessions() {
        let market = json!({"status": "OK", "value_unit": MARKET_FLOW_VALUE_UNIT,
                            "boards": [{"board": "KOSPI", "rows": flow_rows()}]});
        let (reading, why) = market_reading(&market);
        assert!(why.is_none());
        assert_eq!(reading["rule"], FLOW_READING_RULE);
        let board = &reading["boards"][0];
        // |−971,662| ÷ ((18 × 5,000 + 20,000 + 971,662) ÷ 20) = 17.97
        assert_eq!(board["investors"][0]["scale_vs_window"], json!(18.0));
        assert_eq!(board["investors"][0]["streak"], 2);
        assert_eq!(board["investors"][0]["window_extreme"], true);
        assert_eq!(
            board["text"],
            "KOSPI 10월 23일 — 외국인 −9,717억 순매도(20세션 하루 평균 규모의 18.0배 · 2세션 연속 · 20세션 중 가장 큰 순매도) · 기관 +8,677억 순매수 · 개인 +323억 순매수 — 외국인 매도를 기관이 받음"
        );
    }

    #[test]
    fn no_flow_reading_without_the_trs_amount_unit_or_an_amount() {
        let market = json!({"status": "OK", "value_unit": "KIS_TR_PBMN",
                            "value_unit_blank_reason": "단위 대조 전", "boards": []});
        let (reading, why) = market_reading(&market);
        assert!(reading.is_null());
        assert!(why.unwrap()["text"].as_str().unwrap().contains("금액 단위"));
        let mut rows = flow_rows();
        rows[19]["institution_net_value"] = Value::Null;
        let board = board_reading(&json!({"board": "KOSDAQ", "rows": rows}));
        assert!(board["text"].is_null());
        assert!(
            board["text_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("기관 순매수 금액 없음")
        );
    }

    #[test]
    fn million_won_amounts_read_as_eok_and_jo() {
        assert_eq!(eok(-971_662.0), "−9,717억");
        assert_eq!(eok(-2_714_000.0), "−2.71조");
        assert_eq!(eok(25.0), "+0.25억");
        assert_eq!(eok(-200.0), "−2억");
        assert_eq!(eok(0.0), "0억");
    }

    #[test]
    fn a_dictionary_row_without_any_name_is_left_out() {
        let bytes = br#"{"schema":"symbol_dictionary.v1","columns":["name","name_en","board","kind"],
            "markets":{"KR":{"rows":{"069500":["KODEX 200",null,"KOSPI","ETF"]}},
                       "US":{"rows":{"tsll":[null,"Direxion Daily TSLA Bull 2X","NASDAQ","ETP"],"NONAME":[null,null,"NYSE","ETP"]}}},
            "coverage":{"unresolved":[{"market":"US","symbol":"ZZZZ"}]}}"#;
        let dict = parse_dictionary(bytes).unwrap();
        assert_eq!(
            dict.entries,
            vec![
                ("KR", "069500".to_string(), "KODEX 200".to_string()),
                (
                    "US",
                    "TSLL".to_string(),
                    "Direxion Daily TSLA Bull 2X".to_string()
                ),
            ]
        );
        assert_eq!(
            dict.unresolved,
            vec![("US".to_string(), "ZZZZ".to_string())]
        );
    }

    #[test]
    fn a_master_name_wins_over_the_dictionary() {
        use crate::legacy_import::universe::parse_kr;
        use crate::surface_http::briefing::NameIndex;
        let kr = parse_kr(
            r#"{"markets":{"KOSPI":{"005930":["삼성전자","ST","0027","0013","0000"]}}}"#.as_bytes(),
        )
        .unwrap();
        let dict = parse_dictionary(
            r#"{"schema":"symbol_dictionary.v1","columns":["name","name_en","board","kind"],
                "markets":{"KR":{"rows":{"005930":["사전 이름",null,"KOSPI","STOCK"],"069500":["KODEX 200",null,"KOSPI","ETF"]}},
                           "US":{"rows":{"TSLL":["테슬라 2배",null,"NASDAQ","ETP"]}}}}"#
                .as_bytes(),
        )
        .unwrap();
        let names =
            NameIndex::build(&Outcome::Loaded(kr), &Outcome::Missing).with_dictionary(Some(&dict));
        assert_eq!(names.resolve(Some("KR"), "005930").unwrap().0, "삼성전자");
        assert_eq!(names.resolve(Some("KR"), "069500").unwrap().0, "KODEX 200");
        assert_eq!(names.resolve(Some("US"), "TSLL").unwrap().0, "테슬라 2배");
        assert!(names.resolve(Some("US"), "ZZZZ").is_err());
    }

    #[test]
    fn scores_of_another_analysis_are_not_shown() {
        let doc: Map<String, Value> = serde_json::from_str(
            r#"{"schema":"company_analysis_scores.v1","analysis":{"analysis_id":"r1"},
                "horizon_decision_scores":{"scores":{}},"investment_sleeves":[]}"#,
        )
        .unwrap();
        let (h, s, why) = score_blocks(Some(&doc), Some("r2"));
        assert!(h.is_null() && s.is_null());
        assert!(why.unwrap().0.contains("r1"));
        let (h, _, why) = score_blocks(Some(&doc), Some("r1"));
        assert!(h.is_object() && why.is_none());
    }
}

#[cfg(test)]
mod flow_stats_tests {
    use super::{Net, STATS_MIN_SAMPLE, group_stats};

    fn known(xs: &[i64]) -> Vec<Net> {
        xs.iter().map(|v| Net::Known(*v)).collect()
    }

    #[test]
    fn streak_counts_same_sign_back_from_the_newest_and_names_what_ended_it() {
        let s = group_stats(&known(&[5, -1, 3, 4, 2]));
        assert_eq!(s["streak_days"], 3);
        assert_eq!(s["streak_side"], "BUY");
        assert_eq!(s["streak_end"], "SIGN");
        let mut nets = known(&[3, 4]);
        nets.insert(0, Net::NoTrade);
        let s = group_stats(&nets);
        assert_eq!(
            (s["streak_days"].as_u64(), s["streak_end"].as_str()),
            (Some(2), Some("NO_TRADE"))
        );
        let s = group_stats(&[Net::Known(-2), Net::Unknown, Net::Known(-1)]);
        assert_eq!(
            (
                s["streak_days"].as_u64(),
                s["streak_side"].as_str(),
                s["streak_end"].as_str()
            ),
            (Some(1), Some("SELL"), Some("UNKNOWN"))
        );
        let s = group_stats(&[Net::Known(4), Net::NoTrade]);
        assert_eq!(
            (
                s["streak_days"].as_u64(),
                s["streak_side"].is_null(),
                s["streak_end"].as_str()
            ),
            (Some(0), true, Some("NO_TRADE"))
        );
    }

    #[test]
    fn sums_are_null_when_a_session_is_unknown_and_count_no_trade_as_zero() {
        let mut nets = known(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(group_stats(&nets)["sum_5"], 20);
        assert!(
            group_stats(&nets)["sum_20"].is_null(),
            "window shorter than 20"
        );
        nets[3] = Net::NoTrade;
        assert_eq!(group_stats(&nets)["sum_5"], 16);
        nets[4] = Net::Unknown;
        assert!(group_stats(&nets)["sum_5"].is_null());
    }

    /// A basis ending on an earlier session gets the stats of the same window cut there — the
    /// newest session after it does not count; a session outside the window says so.
    #[test]
    fn stats_through_cut_the_same_window_at_the_session_asked() {
        use super::{InstrumentExtras, NaiveDate};
        use stock_lake::investor_flows::FlowCell;
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 10, d).unwrap();
        let extras = InstrumentExtras {
            investor_window: Some((vec![day(6), day(7), day(8)], vec![FlowCell::NoTrade; 3])),
            ..InstrumentExtras::default()
        };
        let through_7 = extras.investor_stats_through(day(7)).unwrap();
        assert_eq!(through_7["window_sessions"], 2);
        assert_eq!(through_7["through_session"], "2026-10-07");
        assert!(extras.investor_stats_through(day(9)).is_err());
        assert!(
            InstrumentExtras::default()
                .investor_stats_through(day(7))
                .is_err()
        );
    }

    #[test]
    fn percentile_needs_a_sample_and_reads_the_newest_among_known_sessions() {
        let short = group_stats(&known(&[1, 2, 3]));
        assert!(short["pctile"].is_null());
        assert!(short["pctile_blank_reason"].is_string());
        let mut xs: Vec<i64> = (1..=STATS_MIN_SAMPLE as i64 * 2).collect();
        xs.push(20);
        let s = group_stats(&known(&xs));
        // 21 of 41 values are <= 20 (1..=20 and the newest 20) -> 51.2%
        assert_eq!(s["pctile_n"], 41);
        assert_eq!(s["pctile"], 51.2);
    }

    #[test]
    fn a_board_sum_with_a_missing_amount_in_its_window_is_null_never_zero() {
        use super::{MARKET_FLOW_VALUE_UNIT, board_amounts};
        use serde_json::{Value, json};
        let row = |date: &str, foreign: Value| json!({"date": date, "foreign_net_value": foreign, "institution_net_value": 10.0});
        let mut rows: Vec<Value> = (1..=19)
            .map(|d| row(&format!("2026-09-{d:02}"), json!(1.0)))
            .collect();
        rows.push(row("2026-09-20", Value::Null));
        rows.push(row("2026-09-21", json!(2.5)));
        let market = json!({"status": "OK", "value_unit": MARKET_FLOW_VALUE_UNIT,
            "boards": [{"board": "KOSPI", "rows": rows}]});
        let out = board_amounts(&market, "KOSPI");
        assert_eq!(out["amount_session"], "2026-09-21");
        assert!(out["foreign_cum5_krw"].is_null());
        assert_eq!(out["foreign_cum5_krw_blank_reason"]["code"], "UNJUDGEABLE");
        assert!(
            out["foreign_cum5_krw_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("2026-09-20 행에 이 투자자 금액 없음")
        );
        assert_eq!(out["institution_cum5_krw"], 50.0e6);
        assert_eq!(out["institution_cum20_krw"], 200.0e6);
        let other = board_amounts(&market, "KOSDAQ");
        assert!(other["foreign_cum5_krw"].is_null());
        assert_eq!(other["unit_verified"], false);
        assert!(
            other["foreign_cum5_krw_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("KOSDAQ 보드 행 없음")
        );
    }
}
