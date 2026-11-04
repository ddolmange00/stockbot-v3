//! `ui.instrument_overview.v1` — the stored company analysis of one
//! instrument, one tab at a time (`plan/UI.md` §19).
//!
//! Source: the instrument's current deep analysis in the analysis lake
//! (`data/lake/analysis/analysis_deep/market=<M>/bucket=<NN>`, `analysis_deep.v1` — the
//! store the Python producer writes, `stock_analysis::deep`), laid over its stage-1 row.
//! A lake that cannot be read right now is `503` with `Retry-After`; no stored
//! analysis is `MISSING`; one that is not `company_analysis.v1` of this
//! instrument is `UNREADABLE` — both `200` with `analysis: null` and why.
//!
//! What is carried is the stored facts only. The legacy view adds two blocks
//! it computes when asked (`investment_sleeves`, `horizon_decision_scores`,
//! `analyze_symbol.py`); this surface does not compute them — the
//! `analysis_scores` producer stores them per analysis revision
//! (`company_analysis_scores.v1`, [`refdata`]) and they are carried only when
//! they rest on the analysis this request read, else `gaps[]` — and with
//! them the producer's `metric_evaluations.v1` block (each key metric's
//! sector-percentile / own-history position and verdict under its declared
//! direction rule; the desk renders it, never judges). The overview tab also
//! carries the stored `consensus` and `upcoming_earnings` blocks (the summary's
//! schedule row). The overview and flow tabs also carry the KR investor-flow
//! file (`investor_flow.v1`).
//! Rule sentences are not carried:
//! a disclosure's `summary_line` (a template, or the findings joined),
//! `analysis_lenses` and the `filing_items` tags. A disclosure is shaped like
//! a `ui.event_radar.v1` item (§15, four-step interpretation from the
//! document only), so P-06 reads both the same way.
//!
//! Each block names the evidence section it rests on (`evidence_section`)
//! and carries that section's `health` / `as_of`, and — when it is empty —
//! the producer's own reason (`evidence.sections[].blank_reason`), or says
//! the producer left none.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::Instrument;
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::{fromisoformat_utc, kst_date, normalized_date, rfc3339_micros};
use crate::surface_http::atlas::sources::Watched;
use crate::surface_http::atlas::taxonomy::{Taxonomy, parse_taxonomy};
use crate::surface_http::blank;
use crate::surface_http::briefing::{NameIndex, passthrough, utc_time};
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::refdata::{self, InstrumentExtras};
use crate::surface_http::runtime::{Answer, Refused};
use crate::surface_http::semantic::{self, SemanticOverlay};

/// The schema the file must declare.
const ANALYSIS_SCHEMA: &str = "company_analysis.v1";

/// `block` with the decision authority it carries (desk <-> runner parity 2,
/// `docs/research/2026-10-11-desk-runner-parity.md` B): the runner reads none
/// of the research blocks this marks — the S04 data contract
/// (`strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml`) declares no
/// capability for analyst consensus, research coverage, investor flows, short
/// interest, credit balances, ownership or the metric evaluations — so they
/// say `CONTEXT_ONLY` ([`stock_domain::data_role::DataAuthority`], "explanation
/// / display only, zero decision authority") and the desk puts its one
/// observation mark on them. A null block stays null; blocks the runner has a
/// counterpart for (disclosures, the earnings schedule, prices) say nothing.
fn context_only(mut block: Value) -> Value {
    if let Value::Object(map) = &mut block {
        map.insert(
            "authority".into(),
            json!(stock_domain::data_role::DataAuthority::ContextOnly.code()),
        );
    }
    block
}
/// Disclosures on the overview tab (A3 "최신 핵심 공시").
const LATEST_DISCLOSURES: usize = 4;

/// The tab a request reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    /// 종합 (A3 · A4) + chart marks.
    Overview,
    /// 재무.
    Financials,
    /// 공시·뉴스.
    News,
    /// 수급·가격.
    Flow,
    /// 컨센서스.
    Consensus,
    /// 관계·섹터.
    Relations,
    /// 근거·품질.
    Evidence,
}

impl Section {
    /// `section` of a request (default `overview`), or `422`.
    pub fn parse(raw: Option<&str>) -> Result<Section, Refused> {
        Ok(match raw {
            None | Some("overview") => Section::Overview,
            Some("financials") => Section::Financials,
            Some("news") => Section::News,
            Some("flow") => Section::Flow,
            Some("consensus") => Section::Consensus,
            Some("relations") => Section::Relations,
            Some("evidence") => Section::Evidence,
            Some(other) => {
                return Err(Refused::Invalid(
                    "INVALID_SECTION",
                    format!(
                        "section {other} 은 overview·financials·news·flow·consensus·relations·evidence 가 아님"
                    ),
                ));
            }
        })
    }

    /// The wire name.
    pub const fn code(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Financials => "financials",
            Section::News => "news",
            Section::Flow => "flow",
            Section::Consensus => "consensus",
            Section::Relations => "relations",
            Section::Evidence => "evidence",
        }
    }
}

/// The stored analysis as one request read it.
pub enum Stored {
    /// None stored.
    Missing,
    /// Present, not this instrument's `company_analysis.v1`.
    Unreadable(String),
    /// The parsed document.
    Loaded(Map<String, Value>),
}

/// Repository-relative path of the lake partition holding an instrument's analyses
/// (`analysis_deep.v1`, `market=<M>/bucket=<NN>`).
pub fn relative_path(inst: &Instrument) -> String {
    format!(
        "data/{}/{}/{}",
        stock_analysis::ANALYSIS_LAKE,
        stock_lake::analysis_schema::ANALYSIS_DEEP_DATASET,
        stock_analysis::deep::deep_partition(
            inst.market,
            stock_analysis::deep::bucket_of(&inst.symbol)
        )
    )
}

/// Reads the instrument's current analysis from the lake (`analysis_deep.v1`, the store the
/// producers write) and checks its contract. `Err` is a read that failed this time — `503`,
/// nothing kept.
pub fn load(root: &Path, inst: &Instrument) -> Result<(Stored, SourceFile), Refused> {
    let relative = relative_path(inst);
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let found = stock_analysis::deep::DeepCache::global()
        .get(&lake, inst.market, &inst.symbol)
        .map_err(|error| {
            Refused::Unavailable(format!("종목분석 정본을 지금 읽을 수 없음 — {error}"))
        })?;
    let Some(deep) = found else {
        return Ok((
            Stored::Missing,
            SourceFile {
                name: "company_analysis",
                path: relative,
                mtime: None,
                status: SourceStatus::Missing,
                blank_reason: Some(missing_reason().to_string()),
            },
        ));
    };
    let mtime = rfc3339_micros(deep.imported_at_ns / 1_000);
    let stored = match stock_analysis::deep::parse(&deep.text) {
        Ok(mut doc) => {
            // Overwrite any same-named producer field: this receipt is the bytes actually read.
            doc.insert(
                "_source_document_sha256".into(),
                json!(hex::encode(Sha256::digest(deep.text.as_bytes()))),
            );
            check(doc, inst)
        }
        Err(reason) => Stored::Unreadable(reason),
    };
    let (status, reason) = match &stored {
        Stored::Unreadable(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
        _ => (SourceStatus::Ok, None),
    };
    Ok((
        stored,
        SourceFile {
            name: "company_analysis",
            path: relative,
            mtime,
            status,
            blank_reason: reason,
        },
    ))
}

fn missing_reason() -> &'static str {
    "아직 만들어진 종목분석 없음"
}

fn check(doc: Map<String, Value>, inst: &Instrument) -> Stored {
    let schema = doc.get("schema_version").and_then(Value::as_str);
    if schema != Some(ANALYSIS_SCHEMA) {
        return Stored::Unreadable(format!(
            "schema_version {} — 이 표면은 {ANALYSIS_SCHEMA} 만 읽음",
            schema.unwrap_or("없음")
        ));
    }
    let identity = doc.get("identity").and_then(Value::as_object);
    let market = identity
        .and_then(|i| i.get("market"))
        .and_then(Value::as_str);
    let symbol = identity
        .and_then(|i| i.get("symbol"))
        .and_then(Value::as_str);
    if market != Some(inst.market) || !symbol.is_some_and(|s| s.eq_ignore_ascii_case(&inst.symbol))
    {
        return Stored::Unreadable(format!(
            "정본 신원 {}:{} 가 요청 {}:{} 와 다름",
            market.unwrap_or("?"),
            symbol.unwrap_or("?"),
            inst.market,
            inst.symbol
        ));
    }
    Stored::Loaded(doc)
}

/// The analysis with its evidence sections indexed by name.
pub struct Doc<'a> {
    doc: &'a Map<String, Value>,
    evidence: BTreeMap<&'a str, &'a Map<String, Value>>,
    missing: Vec<&'a str>,
}

impl<'a> Doc<'a> {
    /// Indexes `doc`.
    pub fn new(doc: &'a Map<String, Value>) -> Doc<'a> {
        let evidence = doc
            .get("evidence")
            .and_then(|e| e.get("sections"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter_map(|section| {
                section
                    .get("section")
                    .or_else(|| section.get("source"))
                    .and_then(Value::as_str)
                    .map(|name| (name, section))
            })
            .collect();
        let missing = doc
            .get("missing_capabilities")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        Doc {
            doc,
            evidence,
            missing,
        }
    }

    /// A top-level key.
    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.doc.get(key).filter(|v| !v.is_null())
    }

    fn text(&self, key: &str) -> Value {
        self.doc.get(key).cloned().unwrap_or(Value::Null)
    }

    /// The analysis' market (`identity.market`, checked against the request on load).
    pub fn market(&self) -> &'a str {
        self.doc
            .get("identity")
            .and_then(|identity| identity.get("market"))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// `{value, evidence_section, health, as_of, note, blank_reason}` — the
    /// value as stored (times normalized), and why it is empty when it is.
    pub fn block(&self, key: &str, evidence: &str) -> Value {
        let value = self.get(key).cloned();
        let empty = match &value {
            None => true,
            Some(Value::Array(list)) => list.is_empty(),
            Some(Value::Object(map)) => map.is_empty(),
            Some(_) => false,
        };
        let section = self.evidence.get(evidence);
        let producer_reason = section
            .and_then(|s| s.get("blank_reason"))
            .and_then(Value::as_str)
            .filter(|r| !r.is_empty());
        // The valuation is stage 1's alone (8f, `read::deep_alone`): a deep analysis served
        // without stage 1 has none, whatever its own fundamentals section says.
        let stage1_missing = key == "valuation"
            && self
                .missing
                .contains(&stock_analysis::read::VALUATION_STAGE1_MISSING);
        let empty_why = empty.then(|| {
            if stage1_missing {
                VALUATION_STAGE1_MISSING_WHY.to_string()
            } else {
                self.empty_reason(evidence, producer_reason)
            }
        });
        let mut value = value.map(carried);
        if let Some(value) = value.as_mut() {
            self.reason_value(key, value);
        }
        let mut block = json!({
            "value": value,
            "evidence_section": evidence,
            "health": section.and_then(|s| s.get("health")).cloned(),
            "as_of": section.map_or(Value::Null, |s| time_value(s.get("as_of"))),
            "note": if empty { Value::Null } else { producer_reason.map_or(Value::Null, |r| json!(r)) },
            "blank_reason": empty_why,
        });
        for cell in ["health", "as_of", "note"] {
            if block[cell].is_null() {
                block[format!("{cell}_blank_reason")] = self.block_reason(cell, evidence, empty);
            }
        }
        block
    }

    /// Why a block's own `health` / `as_of` / `note` cell is blank (`SourceEvidence` of the
    /// section it names): no such section, a section that states no time (an `UNSUPPORTED`
    /// section has none) or one that does not convert, and a note only an axis with a value has
    /// (an empty one gives its producer reason as `blank_reason`). One cause, one sentence: the
    /// block's `evidence_section` names the section.
    fn block_reason(&self, cell: &str, evidence: &str, empty: bool) -> Value {
        let section = self.evidence.get(evidence);
        let health = section
            .and_then(|s| s.get("health"))
            .and_then(Value::as_str);
        match (cell, section) {
            ("health" | "as_of", None) => blank::unjudgeable(
                "분석 정본에 이 블록의 근거 구획 없음 — 상태·기준 시각을 적지 않음",
                "분석 정본 evidence.sections",
                "구획 없음",
            ),
            ("health", Some(_)) => blank::unjudgeable(
                "근거 구획에 health 칸 없음",
                "분석 정본 evidence.sections",
                "칸 없음",
            ),
            ("as_of", Some(s)) => match (s.get("as_of").and_then(Value::as_str), health) {
                (Some(raw), _) => blank::unjudgeable(
                    format!("근거 구획의 기준 시각 {raw} 을 UTC 시각으로 읽지 못함"),
                    "분석 정본 evidence.sections",
                    "시각 형식 아님",
                ),
                (None, Some("UNSUPPORTED")) => blank::not_applicable(
                    "근거 구획이 지원 안 함(UNSUPPORTED) — 생산자가 기준 시각을 적지 않음",
                ),
                (None, Some(health)) => blank::unjudgeable(
                    format!("근거 구획(상태 {health})에 기준 시각 없음"),
                    "분석 정본 evidence.sections",
                    "시각 없음",
                ),
                (None, None) => blank::unjudgeable(
                    "근거 구획에 상태·기준 시각 칸 없음",
                    "분석 정본 evidence.sections",
                    "칸 없음",
                ),
            },
            ("note", _) if empty => {
                blank::not_applicable("값 없는 축 — 생산자 사유는 이 블록의 blank_reason 칸")
            }
            ("note", _) => blank::not_applicable(
                "값 있는 축 — 근거 구획에 생산자 결손 메모(blank_reason) 없음",
            ),
            _ => unexplained("분석 정본 블록", cell),
        }
    }

    /// The analysis' latest annual financial period: the valuation basis' EPS year and the
    /// leverage's (stage 1's valuation inputs, `stock_analysis::valuation::basis`).
    fn latest_annual(&self) -> Option<&'a Map<String, Value>> {
        self.get("financial_periods")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .filter(|period| period.get("period_type").and_then(Value::as_str) == Some("ANNUAL"))
            .max_by_key(|period| period.get("fiscal_year").and_then(Value::as_i64))
    }

    /// Whether the price snapshot came through the retired Python KR candidate pin path (an
    /// analysis stored before the Rust `stock_analysis::company_kr` producer: the pinned chart and
    /// mark alone, no KIS quote) — the Rust producers write no `candidate_source`.
    fn pinned(&self) -> bool {
        self.evidence
            .get("price_bars")
            .and_then(|s| s.get("source"))
            .and_then(Value::as_str)
            == Some("candidate_pinned_chart_and_mark")
            || self
                .get("market_snapshot")
                .is_some_and(|snapshot| !snapshot["candidate_source"].is_null())
    }

    /// Puts the producer's blank reasons beside the nulls of one stored block (`key`), read from
    /// its contract in `stockbot/shared/contracts/company_analysis.py`.
    fn reason_value(&self, key: &str, value: &mut Value) {
        let market = self.market();
        match key {
            "market_snapshot" => {
                let pinned = self.pinned();
                let intraday = self
                    .evidence
                    .get("price_bars")
                    .and_then(|s| s.get("blank_reason"))
                    .and_then(Value::as_str)
                    .filter(|why| !why.is_empty());
                reason_row(value, |_, key| {
                    snapshot_reason(key, market, pinned, intraday)
                });
            }
            "valuation" => reason_row(value, |row, key| self.valuation_reason(row, key)),
            "derived_metrics" => reason_derived(value, market),
            "technicals" => reason_row(value, technicals_reason),
            "consensus" => reason_row(value, consensus_reason),
            "financial_periods" => reason_each(value, |row, key| period_reason(row, key, market)),
            "governance" => reason_governance(value, market),
            "short_interest" => {
                reason_row(value, |row, key| short_interest_reason(row, key, market))
            }
            "short_flow" => reason_short_flow(value, market),
            "supply_snapshot" => reason_row(value, supply_reason),
            "upcoming_earnings" => reason_row(value, earnings_reason),
            "piotroski" => reason_row(value, piotroski_reason),
            "investor_flow" => reason_investor_series(value),
            _ => {}
        }
    }

    /// Why a `valuation` cell is blank. One basis since G4 (2026-10-14, Rust
    /// `stock_analysis::valuation::basis`) and one producer, stage 1 (8f: the deep analysis
    /// states no valuation; [`layered`]): PER = the last completed D1 close over the parent's TTM
    /// EPS (else the latest fiscal year's), PBR = that close over the controlling equity (else the
    /// latest balance sheet's) per share. Each blank figure carries the basis' own cause
    /// ([`basis_cause`]), moved as written — the desk derives none; a row stored before the causes
    /// says so. The KIS PBR is a reference row (KR, the deep analysis' KIS quote), its deviation
    /// only beside a PBR. Leverage is stage 1's too (the latest annual period's net debt and
    /// interest coverage); older rows stored before it say so.
    fn valuation_reason(&self, row: &Map<String, Value>, key: &str) -> Value {
        let market = self.market();
        let annual = self.latest_annual();
        let period = annual
            .and_then(|p| p.get("period"))
            .and_then(Value::as_str)
            .unwrap_or("기간 표기 없음");
        let of_annual = |name: &str| annual.and_then(|p| p.get(name)).filter(|v| !v.is_null());
        let has = |name: &str| row.get(name).is_some_and(|value| !value.is_null());
        // Stage 1's row (`stock_analysis::read`) names each multiple's basis; the deep one does not.
        let stage1 = row.contains_key("per_basis");
        if matches!(key, "per" | "pbr" | "bps" | "eps")
            && let Some((code, why)) = basis_cause(row, key)
        {
            // A multiple over a figure at or below zero (a loss, an impaired book) does not apply.
            let not_positive = code == Some("FIGURE_NOT_POSITIVE")
                || (code.is_none()
                    && key == "per"
                    && row
                        .get("eps")
                        .and_then(Value::as_f64)
                        .is_some_and(|eps| eps <= 0.0));
            return if not_positive {
                blank::not_applicable(why)
            } else {
                blank::unjudgeable(why, "밸류에이션 기준", "산출 안 됨")
            };
        }
        let reference = [
            "kis_reference_pbr",
            "pbr_reference_deviation_pct",
            "pbr_reference_mismatch",
        ];
        match key {
            _ if market == "US" && reference.contains(&key) => {
                blank::not_applicable("KIS 참고 PBR 은 국장만 — 미장 PBR 은 SEC 재무 기준 하나")
            }
            // The pin path calls no KIS quote, so no KIS reference.
            _ if market != "US" && self.pinned() && reference.contains(&key) => pin_reason(),
            // Rows stored before the Finnhub fallback was withdrawn (8f ③) only.
            "bps" if row.get("pbr_source").and_then(Value::as_str) == Some("finnhub") => {
                blank::not_applicable("PBR 이 Finnhub 연간 비율 스탬프 — BPS 는 함께 오지 않음")
            }
            // Since 8f b691c2220 every blank figure of stage 1's receipt carries the basis' gap.
            "per" | "pbr" | "bps" | "eps" => blank::unjudgeable(
                if stage1 && has("input_receipt") {
                    "1단 분석 구 저장본 — 영수증에 지표별 원인을 싣기 전에 저장돼 원인이 남지 않음"
                } else if stage1 {
                    "1단 분석 구 저장본 — 지표별 원 입력 영수증 전에 저장돼 원인이 남지 않음"
                } else {
                    "심층 분석 구 저장본 — 지표별 기준 원인(G4) 전에 저장돼 원인이 남지 않음"
                },
                "밸류에이션 기준",
                "원인 없음",
            ),
            "input_receipt" => blank::unjudgeable(
                "1단 분석 구 저장본 — 지표별 원 입력 영수증 전에 저장됨",
                "1단 분석 밸류에이션",
                "영수증 없음",
            ),
            "per_basis" | "pbr_basis" if has(&key[..3]) => blank::unjudgeable(
                "1단 분석 구 저장본 — 산출 기준 표기 전에 저장됨",
                "1단 분석 밸류에이션",
                "표기 없음",
            ),
            "per_basis" | "pbr_basis" => {
                blank::not_applicable("값이 없는 지표 — 산출 기준 표기도 없음")
            }
            "pbr_source" | "bps_source" if has(&key[..3]) => blank::unjudgeable(
                "구 저장본 — 출처 라벨(SU-4) 전에 저장됨",
                "분석 정본 valuation",
                "라벨 없음",
            ),
            "pbr_source" | "bps_source" => {
                blank::not_applicable("값이 없는 지표 — 출처 라벨도 없음")
            }
            "shares_outstanding" | "shares_basis" if !has("bps") => {
                blank::not_applicable("BPS 없음 — 분모 주식수는 BPS 와 함께만 실음")
            }
            // The deviation and its flag stand only beside a PBR.
            "pbr_reference_deviation_pct" | "pbr_reference_mismatch"
                if has("kis_reference_pbr") =>
            {
                blank::unjudgeable(
                    format!(
                        "{} — KIS 참고 PBR 과의 괴리 계산 안 함",
                        basis_cause(row, "pbr").map_or_else(
                            || "PBR 없음".to_string(),
                            |(_, why)| format!("PBR 없음({why})")
                        )
                    ),
                    "valuation pbr",
                    "값 없음",
                )
            }
            _ if reference.contains(&key) && stage1 => blank::unjudgeable(
                "KIS 참고 PBR 은 심층 분석(요청 시)의 KIS 현재가에서만 옴 — 이 종목의 심층 분석에 참고 PBR 없음",
                "심층 분석 KIS 현재가 pbr",
                "값 없음",
            ),
            _ if reference.contains(&key)
                && self
                    .get("market_snapshot")
                    .is_some_and(|snapshot| !snapshot["reference_pbr"].is_null()) =>
            {
                blank::unjudgeable(
                    "심층 분석 구 저장본 — 심층 PBR 이 없으면 KIS 참고 PBR 을 싣지 않던 때 저장됨",
                    "심층 분석 KIS 현재가 pbr",
                    "값 없음",
                )
            }
            _ if reference.contains(&key) => blank::unjudgeable(
                "KIS 현재가 응답에 참고 PBR 없음 — 괴리 계산 안 함",
                "KIS 현재가 inquire-price pbr",
                "값 없음",
            ),
            // Stage 1 states leverage since 8f's ② (the latest annual period's): a stage-1 row
            // without it while that period has the figure was stored before.
            "net_debt" | "interest_coverage" if stage1 && of_annual(key).is_some() => {
                blank::unjudgeable(
                    "1단 분석 구 저장본 — 레버리지(순차입금·이자보상배율)를 싣기 전에 저장됨",
                    "1단 분석 밸류에이션",
                    "값 없음",
                )
            }
            "net_debt" | "interest_coverage" if annual.is_none() => blank::unjudgeable(
                "연간 재무 기간 없음 — 레버리지(순차입금·이자보상배율) 산출 안 함",
                "분석 정본 financial_periods",
                "연간 기간 없음",
            ),
            "net_debt" => blank::unjudgeable(
                format!(
                    "최근 연간({period}) 재무에 순차입금 없음 — 차입 계정 행이 없어 무차입·미수집을 가리지 않음"
                ),
                "분석 정본 financial_periods net_debt",
                "값 없음",
            ),
            "interest_coverage" => match annual {
                Some(latest) => period_reason(latest, key, market),
                None => unexplained("분석 정본 valuation", key),
            },
            _ => unexplained("분석 정본 valuation", key),
        }
    }

    fn empty_reason(&self, evidence: &str, producer: Option<&str>) -> String {
        match (producer, self.missing.contains(&evidence)) {
            (Some(reason), _) => reason.to_string(),
            (None, true) => {
                format!("생산자가 이 축({evidence})을 빠진 능력으로 적음 — 사유 문장 없음")
            }
            (None, false) if self.evidence.contains_key(evidence) => {
                "분석 정본에 값 없음 — 근거 구획은 있으나 사유를 남기지 않음".to_string()
            }
            (None, false) => "분석 정본에 값 없음 — 이 축의 근거 구획도 없음".to_string(),
        }
    }
}

/// [`passthrough`] and the analysis' own `*_as_of` keys (`price_as_of`),
/// which the shared time rule does not name: RFC 3339 UTC, or `null` and the
/// object's `blank_reason` says why. A date-only value stays as written.
fn carried(value: Value) -> Value {
    fn walk(value: &mut Value) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(walk),
            Value::Object(map) => {
                let mut reasons: Vec<String> = Vec::new();
                for (key, item) in map.iter_mut() {
                    match item {
                        Value::String(text) if key.ends_with("_as_of") && text.len() > 10 => {
                            match utc_time(text) {
                                Ok(stamp) => *item = Value::String(stamp),
                                Err(why) => {
                                    reasons.push(format!("{key} {why}"));
                                    *item = Value::Null;
                                }
                            }
                        }
                        Value::Array(_) | Value::Object(_) => walk(item),
                        _ => {}
                    }
                }
                if !reasons.is_empty() {
                    let joined = match map.get("blank_reason").and_then(Value::as_str) {
                        Some(existing) if !existing.is_empty() => {
                            format!("{existing} · {}", reasons.join(" · "))
                        }
                        _ => reasons.join(" · "),
                    };
                    map.insert("blank_reason".into(), Value::String(joined));
                }
            }
            _ => {}
        }
    }
    let mut value = passthrough(value);
    walk(&mut value);
    value
}

/// An RFC 3339 UTC time, or `null` (an unparseable one too — the block's
/// health still says what the producer judged).
fn time_value(value: Option<&Value>) -> Value {
    value
        .and_then(Value::as_str)
        .and_then(|text| utc_time(text).ok())
        .map_or(Value::Null, Value::String)
}

fn https(value: Option<&Value>) -> Value {
    match value.and_then(Value::as_str) {
        Some(url) if url.starts_with("https://") => json!(url),
        _ => Value::Null,
    }
}

/// `(sort key µs, row)` rows, newest first, ties by id descending.
fn newest_first(mut rows: Vec<(i64, String, Value)>) -> Vec<Value> {
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    rows.into_iter().map(|(_, _, row)| row).collect()
}

/// The instant a date-only row sorts at: that KST day's 00:00.
fn date_key(date: Option<&str>) -> i64 {
    date.and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map_or(i64::MIN, |d| {
            d.and_utc().timestamp_micros() - 9 * 3_600_000_000
        })
}

/// The instrument's disclosures as `ui.event_radar.v1` items, newest first.
///
/// A DART row (`source_revision` `dart:…`) carries only its receipt date —
/// the producer writes `rcept_dt` as `T00:00:00+09:00`
/// (`dart_analysis_loaders.py`) — so its `at` is `null` and the day is
/// `filed_date`; a SEC row carries its acceptance instant. `name_why` is the
/// dictionary's reason when `name` is `null` ([`dictionary_name`]).
pub fn disclosure_items(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
) -> Vec<Value> {
    disclosure_items_joined(doc, inst, name, name_why, None, &BTreeMap::new())
}

/// [`disclosure_items`] with the semantic overlay joined (plan/UI.md §24):
/// original-document facts, the AI summary and the labelled direction/risk
/// explanation, and the declared importance of `<market>:<receipt_no>`.
pub fn disclosure_items_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    semantic: Option<&SemanticOverlay>,
    sec: &BTreeMap<String, String>,
) -> Vec<Value> {
    let rows = doc
        .get("disclosures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(|row| {
            let (key, receipt, mut item) = disclosure_item(row, inst, name, name_why, sec);
            let lookup = semantic.map(|overlay| overlay.disclosure(inst.market, &receipt));
            let importance_why = importance_reason(lookup.as_ref(), "공시");
            if let Some(lookup) = lookup {
                semantic::apply_disclosure(&mut item, lookup);
            }
            reason_joined(&mut item, &importance_why);
            (key, receipt, item)
        })
        .collect();
    newest_first(rows)
}

/// Carry the pinned producer assessment after joining explanations. The surface does not
/// classify evidence, and an older explanation cannot override a corrected assessment.
#[allow(clippy::too_many_arguments)]
pub fn disclosure_items_assessed(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    semantic: Option<&SemanticOverlay>,
    horizon: &Value,
    sec: &BTreeMap<String, String>,
) -> Vec<Value> {
    let mut items = disclosure_items_joined(doc, inst, name, name_why, semantic, sec);
    let projection = &horizon["filing_surface"];
    if projection["schema_version"] != "filing_surface.v1" {
        return items;
    }
    let basis = horizon
        .get("analysis_id")
        .or_else(|| doc.get("analysis_id"));
    if projection.get("analysis_id").is_none() || projection.get("analysis_id") != basis {
        return items;
    }
    let Some(assessments) = projection["items"].as_array() else {
        return items;
    };
    for item in &mut items {
        let original = doc
            .get("disclosures")
            .and_then(Value::as_array)
            .and_then(|rows| {
                rows.iter().find(|row| {
                    row["receipt_no"].as_str().is_some_and(|receipt| {
                        item["id"] == format!("DISC:{}:{receipt}", inst.market)
                    })
                })
            });
        let Some(original) = original else { continue };
        let matches: Vec<&Value> = assessments
            .iter()
            .filter(|row| {
                row["receipt_no"] == original["receipt_no"]
                    && row["source_revision"].is_string()
                    && row["source_revision"] == original["source_revision"]
            })
            .collect();
        let [assessment] = matches.as_slice() else {
            continue;
        };
        fn roster(value: &Value) -> Option<Vec<&str>> {
            value
                .as_array()?
                .iter()
                .map(|row| row["finding_id"].as_str())
                .collect()
        }
        // A score over another evidence roster must not annotate this document.
        if roster(&assessment["findings"]).is_none()
            || roster(&assessment["findings"]) != roster(&original["findings"])
        {
            continue;
        }
        item["classification"]["risk_level"] = assessment["risk_level"].clone();
        item["classification"]["original_risk_level"] = assessment["original_risk_level"].clone();
        let interp = &mut item["interpretation"];
        interp["key_changes"] = assessment["findings"].clone();
        interp["assessment_revision"] = projection["assessment_revision"].clone();
        interp["summary_status"] = assessment["summary_status"].clone();
        // Separate semantic summaries lack a matching evidence/policy receipt. Preserve their
        // source files, but do not present their prior risk explanation as the revised one.
        interp["direction_risk"] = Value::Null;
        interp["meaning"] = match assessment["summary"].as_object() {
            Some(digest) if assessment["summary_status"] == "CURRENT" => json!({
                "text": digest.get("summary"), "keywords": digest.get("keywords"),
                "cited_finding_ids": digest.get("cited_finding_ids"), "model": digest.get("model"),
                "generated_at": time_value(digest.get("created_at")),
                "prompt_revision": digest.get("prompt_revision"), "basis": "DOCUMENT",
            }),
            _ => Value::Null,
        };
        interp["blank_reason"] = json!(if interp["meaning"].is_null() {
            "공시 사실 재판정 반영 · 현재 사실·해석 기준에 맞는 설명 재생성 대기"
        } else {
            "공시 사실 재판정 반영 · 방향 설명의 원문·판본 연결 미확인"
        });
        reason_interpretation(interp);
        // The re-assessed level replaces the row's: so does its reason.
        let classification = &mut item["classification"];
        if let Some(map) = classification.as_object_mut() {
            map.remove("risk_level_blank_reason");
        }
        drop_filled(classification);
        reason_row(classification, classification_reason);
    }
    items
}

/// The runner's disclosure kernel on a filing's title (G12): `stock_strategy::disclosure`'s
/// classification — the one title table the runner gates new risk, exits and freezes on (8-K item
/// lists first, as the report's risk section reads them) — and the rule effects it carries:
/// `BLOCKS_ENTRY` · `EXITS` · `FREEZES`, else `CATALYST` (a positive primary, recorded) · `WARNS`
/// (recorded) · `NONE`; a reversal term = `EXCLUDED`. What the title *is*, not what the runner did
/// with a lot: that is the runner's state.
fn kernel_reading(title: &str) -> Value {
    let reading = stock_strategy::disclosure::classify_8k(title)
        .unwrap_or_else(|| stock_strategy::disclosure::classify(title));
    let mut effects: Vec<&str> = Vec::new();
    if reading.reversed {
        effects.push("EXCLUDED");
    } else {
        if reading.blocks_entry() {
            effects.push("BLOCKS_ENTRY");
        }
        if reading.exits() {
            effects.push("EXITS");
        }
        if reading.freezes() {
            effects.push("FREEZES");
        }
        if effects.is_empty() {
            effects.push(if reading.severity > 0 {
                "CATALYST"
            } else if reading.warns() {
                "WARNS"
            } else {
                "NONE"
            });
        }
    }
    let mut out = json!({
        "category": reading.category,
        "severity": reading.severity,
        "reversed": reading.reversed,
        "effects": effects,
        "matched_keyword": reading.matched_keyword,
    });
    // O-30c: the cash a share the poll read — a cash merger's 1.01, or a cash-out 3.01 — stated
    // only when read (a line without one reads as before).
    let merger = stock_strategy::disclosure::merger_cash(title);
    if let Some(cash) = merger.or_else(|| stock_strategy::disclosure::cash_out_cash(title)) {
        out["cash_per_share"] = json!(cash);
        out["cash_merger"] = json!(merger.is_some());
    }
    out
}

/// What the runner's kernel reads of a disclosure row: an SEC filing as its form and items
/// (`8-K:1.03,9.01`, `424B5:` — the spelling the runner's events carry, `stock_strategy::disclosure`
/// "SEC Form 8-K"), since the analysis' US title is a display line (`8-K · 1.03 파산·법정관리 · …`)
/// the 8-K reader does not parse; a DART filing as its title. O-30c: an 8-K whose text the poll read
/// (a 3.01 · 1.01 reading, `sec` by its accession — `refdata::sec_reading_titles`) reads as the
/// runner's own title with the reading; one the lake has no reading of reads as its form and items
/// (a 3.01 then the runner's unjudged notice).
fn kernel_text(
    row: &Map<String, Value>,
    inst: &Instrument,
    sec: &BTreeMap<String, String>,
) -> Option<String> {
    if inst.market == "US"
        && let Some(title) = row
            .get("receipt_no")
            .and_then(Value::as_str)
            .and_then(|receipt| sec.get(receipt))
    {
        return Some(title.clone());
    }
    if inst.market == "US"
        && let Some(form) = row.get("form_type").and_then(Value::as_str)
    {
        let items: Vec<&str> = row
            .get("filing_items")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        return Some(format!("{form}:{}", items.join(",")));
    }
    row.get("title").and_then(Value::as_str).map(str::to_string)
}

/// A disclosure item's tone (정민님 2026-10-19 변경 4) — its kernel reading's severity sign
/// ([`stock_analysis::news_tone::Tone::of_severity`]), `None` without a reading.
fn kernel_tone(kernel: &Value) -> Option<stock_analysis::news_tone::Tone> {
    let severity = i16::try_from(kernel.get("severity")?.as_i64()?).ok()?;
    Some(stock_analysis::news_tone::Tone::of_severity(severity))
}

/// A filing's 호재 · 악재 · 중립 from its text (a DART title, an SEC `form:items` line): the
/// kernel's reading ([`kernel_reading`]'s classification — 8-K item lists first) and its
/// severity sign — the one rule the instrument page's disclosure `tone` and the alert centre's
/// filing rows share (FIX-1021 B6 (b)).
pub(crate) fn disclosure_tone(text: &str) -> stock_analysis::news_tone::Tone {
    let reading = stock_strategy::disclosure::classify_8k(text)
        .unwrap_or_else(|| stock_strategy::disclosure::classify(text));
    stock_analysis::news_tone::Tone::of_severity(reading.severity)
}

/// The disclosures' 호재 · 악재 · 중립 counts over the news verdict's recent window (정민님 2026-10-19
/// 변경 4: "공시 호재 2 · 악재 0 · 중립 1  뉴스 호재 4 · 악재 1 · 중립 6" on one line) — the days
/// `news_activity` counts its recent headlines on (`recent_days` days through `window_end`), so the
/// two groups are the same days. Each filing by its local date and its kernel tone; a filing without
/// a date or a reading is counted apart (`undated` · `unread`). No window (no news verdict) = no
/// counts, with the cause.
fn disclosure_tone_counts(items: &[Value], activity: &Value) -> Value {
    let value = &activity["value"];
    let end = value["window_end"]
        .as_str()
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let days = value["recent_days"].as_i64().filter(|d| *d > 0);
    let (Some(end), Some(days)) = (end, days) else {
        let why = activity["blank_reason"]
            .as_str()
            .map(|cause| format!("뉴스 판정 창 없음({cause}) — 같은 날들로 공시를 세지 않음"))
            .unwrap_or_else(|| {
                "뉴스 판정(news_activity)에 최근 창(window_end · recent_days) 없음 — 같은 날들로 공시를 세지 않음".to_string()
            });
        return json!({
            "window_start": null, "window_end": null, "days": null,
            "good": null, "bad": null, "neutral": null, "undated": null, "unread": null,
            "blank_reason": why,
        });
    };
    let start = end - chrono::Duration::days(days - 1);
    let (from, through) = (
        start.format("%Y-%m-%d").to_string(),
        end.format("%Y-%m-%d").to_string(),
    );
    let (mut good, mut bad, mut neutral, mut undated, mut unread) = (0, 0, 0, 0, 0);
    for item in items {
        let Some(date) = item["date"].as_str() else {
            undated += 1;
            continue;
        };
        if date < from.as_str() || date > through.as_str() {
            continue;
        }
        match item["tone"].as_str() {
            Some("GOOD") => good += 1,
            Some("BAD") => bad += 1,
            Some("NEUTRAL") => neutral += 1,
            _ => unread += 1,
        }
    }
    json!({
        "window_start": from, "window_end": through, "days": days,
        "good": good, "bad": bad, "neutral": neutral, "undated": undated, "unread": unread,
        "blank_reason": null,
    })
}

fn disclosure_item(
    row: &Map<String, Value>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    sec: &BTreeMap<String, String>,
) -> (i64, String, Value) {
    let mut reasons: Vec<String> = Vec::new();
    let revision = row
        .get("source_revision")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let date_only = revision.starts_with("dart:");
    let filed_raw = row.get("filed_at").and_then(Value::as_str);
    let parsed = filed_raw.and_then(fromisoformat_utc);
    let filed_date =
        filed_raw.and_then(|t| normalized_date(Some(&json!(t.get(..10).unwrap_or_default()))));
    let at = match (date_only, parsed) {
        (true, _) => {
            reasons.push("접수 시각 없음(DART 접수일만)".to_string());
            Value::Null
        }
        (false, Some((micros, true))) => rfc3339_micros(micros).map_or(Value::Null, Value::String),
        (false, Some((_, false))) => {
            reasons.push("접수 시각에 시간대 없음".to_string());
            Value::Null
        }
        (false, None) => {
            if filed_raw.is_some() {
                reasons.push("접수 시각 해석 불가".to_string());
            }
            Value::Null
        }
    };
    let micros = at.as_str().and_then(fromisoformat_utc).map(|(m, _)| m);
    let date = micros.and_then(kst_date).or_else(|| filed_date.clone());
    let receipt = row
        .get("receipt_no")
        .and_then(Value::as_str)
        .unwrap_or(revision);
    let id = format!("DISC:{}:{receipt}", inst.market);
    let source_name = revision
        .split(':')
        .next()
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_uppercase);
    let url = https(row.get("source_url"));
    if url.is_null() && row.get("source_url").is_some_and(|u| !u.is_null()) {
        reasons.push("https 아닌 원문 URL 은 싣지 않음".to_string());
    }
    let findings: Vec<Value> = row
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|f| f.is_object())
        .map(|f| carried(f.clone()))
        .collect();
    let mut interpretation_reasons: Vec<&str> = Vec::new();
    let key_changes = if findings.is_empty() {
        interpretation_reasons.push("원문 추출 사실 없음");
        Value::Null
    } else {
        Value::Array(findings)
    };
    let meaning = match row.get("llm_digest").and_then(Value::as_object) {
        Some(digest) => json!({
            "text": digest.get("summary"),
            "keywords": digest.get("keywords"),
            "cited_finding_ids": digest.get("cited_finding_ids"),
            "model": digest.get("model"),
            "generated_at": time_value(digest.get("created_at")),
            "basis": "DOCUMENT",
        }),
        None => {
            interpretation_reasons.push("원문 AI 요약 없음");
            Value::Null
        }
    };
    interpretation_reasons.push("방향·리스크 판단 없음 — 생산자 미제공");
    let title = row.get("title").cloned().unwrap_or(Value::Null);
    let kernel = kernel_text(row, inst, sec).map_or(Value::Null, |text| kernel_reading(&text));
    let tone = kernel_tone(&kernel);
    let key = micros.unwrap_or_else(|| date_key(date.as_deref()));
    let mut item = json!({
        "id": id,
        "type": "DISCLOSURE",
        "market": inst.market,
        "at": at,
        "seen_at": null,
        "date": date,
        "filed_date": filed_date,
        "title": title,
        "source": {"name": source_name, "url": url},
        "importance": null,
        "classification": {
            "category_label": null,
            "form_label": row.get("form_type"),
            "risk_level": row.get("risk_level"),
        },
        "kernel": kernel,
        // 호재 · 악재 · 중립 = the kernel's severity sign (정민님 10-19 변경 4), the matched keyword as its term.
        "tone": tone.map(stock_analysis::news_tone::Tone::code),
        "tone_terms": kernel["matched_keyword"].as_str().filter(|k| !k.is_empty()).map_or_else(|| json!([]), |k| json!([k])),
        "symbols": [{"code": inst.symbol, "name": name, "market": inst.market}],
        "interpretation": {
            "what": title,
            "key_changes": key_changes,
            "meaning": meaning,
            "direction_risk": null,
            "status": null,
            "document_status": row.get("document_status"),
            "blank_reason": interpretation_reasons.join(" · "),
        },
        "provider_text": null,
        "reaction": null,
        "blank_reason": if reasons.is_empty() { Value::Null } else { json!(reasons.join(" · ")) },
    });
    // The cells the semantic join never fills; `importance` and the interpretation are reasoned
    // after it ([`reason_joined`]).
    let at_why = match (date_only, filed_raw, parsed) {
        (true, _, _) => {
            blank::not_applicable("DART 공시는 접수일만 — 접수 시각 없음(접수일은 filed_date 칸)")
        }
        (false, None, _) => blank::unjudgeable(
            "공시 행에 접수 시각(filed_at) 없음",
            "분석 정본 disclosures.filed_at",
            "값 없음",
        ),
        (false, Some(_), Some((_, false))) => blank::unjudgeable(
            "접수 시각에 시간대 없음 — UTC 로 옮기지 않음",
            "분석 정본 disclosures.filed_at",
            "시간대 없음",
        ),
        (false, Some(raw), _) => blank::unjudgeable(
            format!("접수 시각 {raw} 을 UTC 시각으로 읽지 못함"),
            "분석 정본 disclosures.filed_at",
            "시각 형식 아님",
        ),
    };
    let day_why = blank::unjudgeable(
        "공시 행의 접수 시각(filed_at) 앞 10자리가 날짜가 아님 — 접수일 없음",
        "분석 정본 disclosures.filed_at",
        "날짜 아님",
    );
    // One cause for every cell the analysis' disclosure row has no column for.
    let no_column = blank::not_applicable(
        "분석 정본 공시 행에 없는 칸 — 처음 본 시각·AI 메모·제공자 요약·가격 반응은 이 원천이 내지 않고 이 표면도 계산하지 않음(시점은 접수 시각·접수일, 원문 AI 요약은 interpretation.meaning)",
    );
    reason_cells(
        &mut item,
        vec![
            ("at", at_why),
            ("date", day_why.clone()),
            ("filed_date", day_why),
            ("seen_at", no_column.clone()),
            ("title", unexplained("분석 정본 disclosures", "title")),
            (
                "kernel",
                blank::not_applicable("제목 · 서식 없는 공시 행 — 러너 공시 규칙이 읽을 것이 없음"),
            ),
            (
                "tone",
                blank::not_applicable(
                    "제목 · 서식 없는 공시 행 — 러너 공시 규칙이 읽을 것이 없어 호재 · 악재 · 중립 없음",
                ),
            ),
            ("provider_text", no_column.clone()),
            ("reaction", no_column),
        ],
    );
    let written = row.get("source_url").and_then(Value::as_str);
    reason_row(&mut item["source"], |_, key| match key {
        "name" => blank::unjudgeable(
            "공시 판본(source_revision)에 원천 접두어 없음",
            "분석 정본 disclosures.source_revision",
            "값 없음",
        ),
        "url" => link_reason(written, "공시"),
        _ => unexplained("공시 원천", key),
    });
    reason_row(&mut item["classification"], classification_reason);
    reason_each(&mut item["symbols"], |_, key| symbol_reason(key, name_why));
    (key, receipt.to_string(), item)
}

/// Puts each `(key, reason)` beside `key` of the object `row` when that cell is null.
fn reason_cells(row: &mut Value, cells: Vec<(&str, Value)>) {
    if let Some(map) = row.as_object_mut() {
        for (key, why) in cells {
            if map.get(key).is_some_and(Value::is_null) {
                map.insert(format!("{key}_blank_reason"), why);
            }
        }
    }
}

/// Drops `<key>_blank_reason` beside a cell a later step filled (the semantic join, the filing
/// re-assessment), so no reason stands beside a value.
fn drop_filled(row: &mut Value) {
    let Some(map) = row.as_object_mut() else {
        return;
    };
    let filled: Vec<String> = map
        .keys()
        .filter(|key| {
            key.strip_suffix("_blank_reason")
                .is_some_and(|cell| map.get(cell).is_some_and(|value| !value.is_null()))
        })
        .cloned()
        .collect();
    for key in filled {
        map.remove(&key);
    }
}

/// Why an item's source URL is blank: the row has none, or one that is not https.
fn link_reason(written: Option<&str>, what: &str) -> Value {
    match written {
        Some(url) => blank::unjudgeable(
            format!("https 아닌 원문 주소는 싣지 않음 — 원문 {url}"),
            "분석 정본 원문 주소",
            "https 아님",
        ),
        None => blank::unjudgeable(
            format!("분석 정본 {what} 행에 원문 주소 없음"),
            "분석 정본 원문 주소",
            "값 없음",
        ),
    }
}

/// Why a disclosure classification cell is blank: the analysis' rows have no category label,
/// the form and risk level are the row's own; after the filing re-assessment
/// (`filing_surface.v1`) a level is set only for a confirmed adverse fact.
fn classification_reason(row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "category_label" => blank::not_applicable(
            "분석 정본 공시 행에는 분류 라벨이 없음 — 서식(form_label)·위험 등급(risk_level)만",
        ),
        "form_label" => blank::unjudgeable(
            "공시 행에 서식(form_type) 없음",
            "분석 정본 disclosures.form_type",
            "값 없음",
        ),
        "risk_level" if row.contains_key("original_risk_level") => blank::not_applicable(
            "공시 사실 재판정(filing_surface): 확인된 불리 사실 없음 — 위험 등급 없음(원 등급은 original_risk_level)",
        ),
        "risk_level" => blank::unjudgeable(
            "공시 행에 위험 등급 없음",
            "분석 정본 disclosures.risk_level",
            "값 없음",
        ),
        "original_risk_level" => blank::unjudgeable(
            "공시 사실 재판정 영수증에 원 위험 등급 없음",
            "filing_surface.v1",
            "값 없음",
        ),
        _ => unexplained("공시 분류", key),
    }
}

/// Why an item's instrument name is blank: the dictionary's own reason ([`dictionary_name`]).
fn symbol_reason(key: &str, name_why: &Value) -> Value {
    match (key, name_why.as_str().filter(|why| !why.is_empty())) {
        ("name", Some(why)) => blank::unjudgeable(why, "종목 사전(NameIndex)", "이름 없음"),
        ("name", None) => blank::unjudgeable(
            "종목 사전에 이 종목 이름 없음",
            "종목 사전(NameIndex)",
            "이름 없음",
        ),
        _ => unexplained("종목 표기", key),
    }
}

/// Why a joined item has no importance: only the semantic producer declares one (`importance`
/// of its row) — the read without the overlay, a row it has not processed yet, no producer
/// file, or a processed row without a declaration.
fn importance_reason(lookup: Option<&semantic::Lookup<'_>>, what: &str) -> Value {
    match lookup {
        None => blank::not_applicable(format!(
            "의미 오버레이 없이 읽은 응답 — 중요도는 의미 생산자(semantic)가 {what}마다 선언"
        )),
        Some(semantic::Lookup::Found(_)) => blank::unjudgeable(
            format!("의미 생산자가 이 {what}에 중요도를 선언하지 않음"),
            "semantic 중요도",
            "선언 없음",
        ),
        Some(semantic::Lookup::NotProcessed) => blank::not_ready(
            format!("의미 생산자가 아직 이 {what}를 처리하지 않음 — 중요도 없음"),
            None,
            None,
            "",
        ),
        Some(semantic::Lookup::NoProducer(why)) => blank::unjudgeable(
            format!("의미 생산자 결과 없음 — {why}"),
            "semantic 생산자 파일",
            "파일 없음",
        ),
    }
}

/// The reasons of a joined item's semantic cells: its importance, the interpretation once no row
/// reason covers it, the AI digest and the extracted facts.
fn reason_joined(item: &mut Value, importance: &Value) {
    if let Some(interp) = item.get_mut("interpretation").filter(|i| i.is_object()) {
        reason_interpretation(interp);
    }
    if let Some(rule) = item.get_mut("importance_rule") {
        reason_row(rule, |_, key| unexplained("의미 생산자 중요도 규칙", key));
    }
    drop_filled(item);
    reason_row(item, |_, key| match key {
        "importance" => importance.clone(),
        _ => unexplained("공시·기사 항목", key),
    });
}

/// Why an interpretation cell is blank once no row reason covers it (the semantic join rewrites
/// `blank_reason`, empty when every slot was filled), and the AI digest's and the extracted
/// facts' own cells (`FilingDigest`, `FilingFinding`).
fn reason_interpretation(interp: &mut Value) {
    drop_filled(interp);
    if let Some(meaning) = interp.get_mut("meaning") {
        reason_row(meaning, |_, key| match key {
            "generated_at" => blank::unjudgeable(
                "AI 요약 다이제스트의 생성 시각 없음·시각 형식 아님",
                "AI 요약 다이제스트 created_at",
                "값 없음",
            ),
            _ => blank::unjudgeable(
                "AI 요약 다이제스트에 이 칸 없음",
                "AI 요약 다이제스트",
                "칸 없음",
            ),
        });
    }
    if let Some(findings) = interp.get_mut("key_changes") {
        reason_each(findings, finding_reason);
    }
    let covered = interp["blank_reason"]
        .as_str()
        .is_some_and(|why| !why.trim().is_empty());
    if !covered {
        reason_row(interp, |_, key| match key {
            "key_changes" => {
                blank::unjudgeable("원문 추출 사실 없음", "공시 원문 추출", "사실 없음")
            }
            "meaning" => blank::unjudgeable("원문 AI 요약 없음", "AI 요약 다이제스트", "없음"),
            "direction_risk" => blank::unjudgeable(
                "방향·리스크 설명 없음 — 의미 생산자가 이 항목 설명을 내지 않음",
                "semantic 방향·리스크 설명",
                "없음",
            ),
            "status" => blank::unjudgeable(
                "AI 다이제스트 상태 없음 — 다이제스트가 없음",
                "AI 요약 다이제스트",
                "없음",
            ),
            "document_status" => {
                blank::unjudgeable("원문 문서 상태 표기 없음", "원문 문서", "값 없음")
            }
            "document" => blank::unjudgeable(
                "의미 생산자의 원문 문서 영수증 없음",
                "semantic 원문 문서",
                "없음",
            ),
            _ => unexplained("공시·기사 해석", key),
        });
    }
}

/// Why an extracted filing fact cell is blank (`FilingFinding`): a level of risk only for a
/// confirmed adverse fact (`filing_finding_assessment`); the legacy rows have none of the
/// later cells.
fn finding_reason(row: &Map<String, Value>, key: &str) -> Value {
    let status = row.get("confirmation_status").and_then(Value::as_str);
    let direction = row.get("impact_direction").and_then(Value::as_str);
    match (key, status) {
        ("risk_level", Some(status)) if status != "CONFIRMED" => blank::not_applicable(format!(
            "확인(CONFIRMED) 아닌 사실({status}) — 위험 등급 없음"
        )),
        ("risk_level", Some(_)) if !matches!(direction, Some("ADVERSE" | "MIXED")) => {
            blank::not_applicable("불리 방향 아닌 확인 사실 — 위험 등급 없음")
        }
        ("risk_level", None) => blank::unjudgeable(
            "구 판본 추출 사실 — 위험 재판정 전",
            "공시 추출 사실",
            "재판정 전",
        ),
        (
            "filing_item"
            | "evidence_basis"
            | "source_locator"
            | "confirmation_status"
            | "impact_direction"
            | "extraction_revision"
            | "source_fingerprint",
            _,
        ) => blank::unjudgeable(
            "구 판본 추출 사실 — 재추출 전이라 이 칸 없음",
            "공시 추출 사실",
            "칸 없음",
        ),
        _ => unexplained("공시 추출 사실", key),
    }
}

/// The instrument's news as `ui.event_radar.v1` items (title and link only —
/// no article body is collected), newest first.
pub fn news_items(doc: &Doc<'_>, inst: &Instrument, name: &Value, name_why: &Value) -> Vec<Value> {
    news_items_joined(doc, inst, name, name_why, None)
}

/// [`news_items`] with the semantic overlay joined (plan/UI.md §24): the
/// collected body's facts and AI memo, the declared importance and the first
/// time the producer saw the article (keyed by the URL the analysis wrote).
pub fn news_items_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    semantic: Option<&SemanticOverlay>,
) -> Vec<Value> {
    news_rows_joined(
        doc.get("news")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object),
        inst,
        name,
        name_why,
        semantic,
    )
}

/// The news items of `rows` (the analysis' `news` rows, or the KR headlines read at view time —
/// [`kr_news_view`]), newest first, every blank cell with its reason; a row's `tone` /
/// `tone_terms` (the headline's reading, `news_tone`) are carried when the row has them.
fn news_rows_joined<'r>(
    rows: impl Iterator<Item = &'r Map<String, Value>>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    semantic: Option<&SemanticOverlay>,
) -> Vec<Value> {
    let rows = rows
        .map(|row| {
            let mut reasons = vec!["기사 본문 미수집 — 제목·링크만".to_string()];
            let published = row.get("published_at").and_then(Value::as_str);
            let micros = match published.map(fromisoformat_utc) {
                Some(Some((micros, true))) => Some(micros),
                Some(Some((_, false))) => {
                    reasons.push("게시 시각에 시간대 없음".to_string());
                    None
                }
                Some(None) => {
                    reasons.push("게시 시각 해석 불가".to_string());
                    None
                }
                None => None,
            };
            let url = https(row.get("url"));
            if url.is_null() && row.get("url").is_some_and(|u| !u.is_null()) {
                reasons.push("https 아닌 원문 URL 은 싣지 않음".to_string());
            }
            let revision = row
                .get("source_revision")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let item = json!({
                "id": format!("NEWS:{}:{revision}", inst.market),
                "type": "NEWS",
                "market": inst.market,
                "at": micros.and_then(rfc3339_micros),
                "seen_at": null,
                "date": micros.and_then(kst_date),
                "title": row.get("title"),
                "source": {"name": row.get("source"), "url": url},
                "importance": null,
                "classification": null,
                "symbols": [{"code": inst.symbol, "name": name, "market": inst.market}],
                "interpretation": null,
                "provider_text": null,
                "reaction": null,
                "blank_reason": reasons.join(" · "),
            });
            let mut item = item;
            // The analysis row's own cells (`NewsFact`: title, published_at, source, url).
            let at_why = match published {
                None => blank::unjudgeable(
                    "기사 행에 게시 시각(published_at) 없음",
                    "분석 정본 news.published_at",
                    "값 없음",
                ),
                Some(raw) => blank::unjudgeable(
                    format!("게시 시각 {raw} 을 시간대 있는 시각으로 읽지 못함"),
                    "분석 정본 news.published_at",
                    "시각 형식 아님",
                ),
            };
            // One cause for every cell the analysis' news row has no column for.
            let no_column = blank::not_applicable(
                "분석 정본 기사 행에 없는 칸 — 처음 본 시각·AI 메모·제공자 요약·가격 반응은 이 원천이 내지 않고 이 표면도 계산하지 않음(시점은 게시 시각, 본문 AI 메모는 interpretation)",
            );
            reason_cells(
                &mut item,
                vec![
                    ("at", at_why.clone()),
                    ("date", at_why),
                    ("seen_at", no_column.clone()),
                    ("title", unexplained("분석 정본 news", "title")),
                    ("classification", blank::not_applicable(
                        "기사는 분류(서식·위험 등급)가 없음 — 공시 전용 칸",
                    )),
                    ("interpretation", blank::unjudgeable(
                        "기사 본문 미수집 — 원문 기반 해석 없음",
                        "기사 본문",
                        "미수집",
                    )),
                    ("provider_text", no_column.clone()),
                    ("reaction", no_column),
                ],
            );
            let written = row.get("url").and_then(Value::as_str);
            reason_row(&mut item["source"], |_, key| match key {
                "name" => blank::unjudgeable(
                    "기사 행에 출처 없음",
                    "분석 정본 news.source",
                    "값 없음",
                ),
                "url" => link_reason(written, "기사"),
                _ => unexplained("기사 원천", key),
            });
            let lookup = semantic.map(|overlay| {
                match row
                    .get("url")
                    .and_then(Value::as_str)
                    .filter(|u| !u.is_empty())
                {
                    Some(url) => overlay.news(url),
                    None => semantic::Lookup::NotProcessed,
                }
            });
            let importance_why = importance_reason(lookup.as_ref(), "기사");
            if let Some(lookup) = lookup {
                semantic::apply_news(
                    &mut item,
                    lookup,
                    |market, code| json!({"code": code, "name": null, "market": market}),
                );
            }
            reason_each(&mut item["symbols"], |entry, key| {
                if entry.get("code").and_then(Value::as_str) == Some(inst.symbol.as_str()) {
                    symbol_reason(key, name_why)
                } else {
                    blank::not_applicable(
                        "기사 언급 종목 — 이 표면은 언급 종목 이름을 사전에서 찾지 않음",
                    )
                }
            });
            reason_joined(&mut item, &importance_why);
            if let Some(tone) = row.get("tone").filter(|t| t.is_string()) {
                item["tone"] = tone.clone();
                item["tone_terms"] = row.get("tone_terms").cloned().unwrap_or_else(|| json!([]));
            }
            (micros.unwrap_or(i64::MIN), revision, item)
        })
        .collect();
    newest_first(rows)
}

/// KR headlines at view time (Naver terms K1, `docs/research/2026-10-18-source-terms-addendum.md`:
/// no lasting storage, no AI input — the analysis keeps only `news_activity`'s tone counts and the
/// item keys): the analysis' `news_activity.items` (key · tone · terms) looked up in
/// `company_news.v1` KR's rows of the instrument still inside the 21-day window at `now_ns`
/// (`stock_analysis::company_news::kr_expired`), newest first — as news rows for
/// [`news_rows_joined`] (`source_revision` = the item key, so each id is the item's). Only the
/// headlines about the company searched are shown (`stock_analysis::news_relevance`, the company
/// analysis' own rule and listed-name dictionary — [`kr_listed_names`]): an analysis made before
/// that rule judged every raw item of the name search; the ones left out are counted
/// (`not_about`), never shown as this company's news.
pub fn kr_news_view(
    root: &Path,
    inst: &Instrument,
    map: &Map<String, Value>,
    now_ns: i64,
) -> Result<crate::surface_http::refdata::KrNewsView, String> {
    use stock_analysis::company_news::{ITEM, KR, kr_expired, read_instrument};
    // An analysis made before the headline verdicts lists no items: which headlines it counted is
    // not known — never "no news".
    let Some(listed) = map
        .get("news_activity")
        .and_then(|a| a.get("items"))
        .and_then(Value::as_array)
    else {
        return Err(
            "이 분석에는 기사별 판정 목록이 없음(호재 · 악재 판정 전에 만든 분석) — 다시 분석하면 제목이 보임"
                .into(),
        );
    };
    let wanted: std::collections::HashMap<&str, &Value> = listed
        .iter()
        .filter_map(|item| Some((item.get("id")?.as_str()?, item)))
        .collect();
    if wanted.is_empty() {
        return Ok(crate::surface_http::refdata::KrNewsView::default());
    }
    // The UTC months the window's rows can sit in (an item's publication month, a read's receipt).
    let months: std::collections::BTreeSet<String> = (0..=23)
        .filter_map(|back| {
            let at = now_ns.saturating_sub(back * 86_400_000_000_000);
            chrono::DateTime::<chrono::Utc>::from_timestamp(at.div_euclid(1_000_000_000), 0)
                .map(|moment| moment.format("%Y-%m").to_string())
        })
        .collect();
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    let rows = read_instrument(
        &lake,
        KR,
        &inst.symbol,
        &months.into_iter().collect::<Vec<_>>(),
    )
    .map_err(|error| format!("최근 21일 뉴스 수집분을 읽지 못함 — {error}"))?;
    // The analysis' own dictionary; unreadable = the rule's fallback mode (noun particles), said.
    let fallback = stock_analysis::news_relevance::ListedNames::default();
    let listed = kr_listed_names(&lake, now_ns);
    let (names, relevance_fallback) = match &listed {
        Ok(names) if !names.is_empty() => (names.as_ref(), None),
        Ok(_) => (
            &fallback,
            Some("상장 종목 이름 사전이 비어 있음(instrument_reference KR 행 없음)".to_string()),
        ),
        Err(error) => (
            &fallback,
            Some(format!("상장 종목 이름 사전을 읽지 못함 — {error}")),
        ),
    };
    let mut relevance = stock_analysis::news_relevance::Relevance::new(names);
    let mut out = Vec::new();
    let mut not_about = 0;
    let mut seen = std::collections::HashSet::new();
    for row in rows {
        if row.row_kind != ITEM || kr_expired(&row, now_ns) || !seen.insert(row.item_key.clone()) {
            continue;
        }
        let Some(item) = wanted.get(row.item_key.as_str()) else {
            continue;
        };
        if !relevance.kept(&row) {
            not_about += 1;
            continue;
        }
        let mut m = Map::new();
        m.insert("title".into(), json!(row.headline));
        m.insert(
            "published_at".into(),
            row.published_at_ns
                .and_then(|ns| rfc3339_micros(ns.div_euclid(1_000)))
                .map_or(Value::Null, Value::String),
        );
        m.insert("source".into(), json!(row.source));
        m.insert("url".into(), json!(row.url));
        m.insert("source_revision".into(), json!(row.item_key));
        m.insert(
            "tone".into(),
            item.get("tone").cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "tone_terms".into(),
            item.get("terms").cloned().unwrap_or_else(|| json!([])),
        );
        out.push(m);
    }
    if out.is_empty() {
        if not_about > 0 {
            return Err(format!(
                "이 분석이 판정한 기사 {}건 중 최근 21일 수집분에 있는 {not_about}건이 모두 이 회사 기사가 아님(관련도 규칙 — 목록 기사 · 다른 회사 이름) — 다시 분석하면 관련 기사만 판정",
                wanted.len()
            ));
        }
        return Err(format!(
            "이 분석이 판정한 기사 {}건의 제목이 최근 21일 수집분에 없음 — 21일이 지나 지웠거나(네이버 약관) 아직 수집 전",
            wanted.len()
        ));
    }
    Ok(crate::surface_http::refdata::KrNewsView {
        rows: out,
        judged: wanted.len(),
        not_about,
        relevance_fallback,
    })
}

/// The listed-name dictionary of `stock_analysis::news_relevance` — the company analysis' own
/// (`ListedNames::from_references` over the KR `instrument_reference` months of today, KST, by
/// `now_ns`) — held process-wide for the set of committed partitions it read: a KR news view asks
/// on every request and those partitions are tens of MB (2026-10: 25 MB).
fn kr_listed_names(
    lake: &Path,
    now_ns: i64,
) -> Result<std::sync::Arc<stock_analysis::news_relevance::ListedNames>, String> {
    type Key = (std::path::PathBuf, Vec<(String, Option<u64>)>);
    type Held = Option<(
        Key,
        std::sync::Arc<stock_analysis::news_relevance::ListedNames>,
    )>;
    static HELD: std::sync::Mutex<Held> = std::sync::Mutex::new(None);
    let today = stock_data::calendar::local_datetime(
        now_ns,
        stock_data::calendar::market_tz(stock_domain::market::MarketId::Kr),
    )
    .date_naive();
    let day = stock_analysis::time::date32(today);
    let months = stock_analysis::compute::reference_months(day, day);
    let dir = lake
        .join(stock_lake::analysis_schema::INSTRUMENT_REFERENCE_DATASET)
        .join("market=KR");
    let mut generations = Vec::new();
    for month in &months {
        let generation = stock_lake::layout::read_current(&dir.join(format!("period={month}")))
            .map_err(|error| format!("instrument_reference KR {month}: {error}"))?;
        generations.push((month.clone(), generation));
    }
    let key = (lake.to_path_buf(), generations);
    let mut held = HELD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((at, names)) = held.as_ref()
        && *at == key
    {
        return Ok(names.clone());
    }
    let rows = stock_analysis::compute::read_references(lake, "KR", &months)
        .map_err(|error| format!("instrument_reference KR: {error}"))?;
    let names = std::sync::Arc::new(
        stock_analysis::news_relevance::ListedNames::from_references(&rows, now_ns),
    );
    *held = Some((key, names.clone()));
    Ok(names)
}

fn identity_json(doc: &Doc<'_>) -> Value {
    let Some(identity) = doc.get("identity").and_then(Value::as_object) else {
        return Value::Null;
    };
    let pick = |key: &str| identity.get(key).cloned().unwrap_or(Value::Null);
    let mut out = json!({
        "name": pick("name"),
        "sector": pick("sector"),
        "industry": pick("industry"),
        "industry_code": pick("industry_code"),
        "corp_class": pick("corp_class"),
        "corp_code": pick("corp_code"),
        "market_cap_krw": pick("market_cap_krw"),
        "market_cap_usd": pick("market_cap_usd"),
        "ceo_name": pick("ceo_name"),
        "address": pick("address"),
        "established_date": pick("established_date"),
        "fiscal_month": pick("fiscal_month"),
        "homepage_url": https(identity.get("homepage_url")),
        "ir_url": https(identity.get("ir_url")),
    });
    let market = doc.market();
    blank::reason_nulls(&mut out, |key| identity_reason(Some(identity), market, key));
    out
}

/// Why the head has no US Korean names when the declared mapping is absent.
const TAXONOMY_ABSENT: &str = "선언 매핑 파일 없음(config/atlas_taxonomy.v1.json) — 미장 섹터·세부 업종의 한국어 이름을 정할 수 없음";

/// One watched taxonomy slot per repository root.
pub(crate) type TaxonomySlots = std::sync::Mutex<BTreeMap<std::path::PathBuf, Watched<Taxonomy>>>;

/// The declared taxonomy the head's US names read — one slot per repository root for the
/// process: a stat per request, parsed again only when the file changed (the atlas keeps its
/// own slot of the same file for the 관계망).
pub(crate) fn taxonomy_slots() -> &'static TaxonomySlots {
    static SLOTS: std::sync::OnceLock<TaxonomySlots> = std::sync::OnceLock::new();
    SLOTS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()))
}

/// `sector_name` · `industry_name` of the head (G10, 정민님 문제 11): KR = the KIS names
/// `sector` · `industry` already are; US = the declared Korean names of the NASDAQ screener
/// labels (`config/atlas_taxonomy.v1.json` sectors and `us_industries`). The labels stay as the
/// producer wrote them (the sector modal keys on them); a name that cannot be given is `null`
/// with its reason. Returns the taxonomy's `source.files` entry (US only).
fn sector_names(root: &Path, market: &str, head: &mut Map<String, Value>) -> Option<SourceFile> {
    let label = |key: &str| head.get(key).and_then(Value::as_str).map(str::to_string);
    let (sector, industry) = (label("sector"), label("industry"));
    if market != "US" {
        for (key, value) in [("sector_name", sector), ("industry_name", industry)] {
            if value.is_none() {
                head.insert(
                    format!("{key}_blank_reason"),
                    blank::not_applicable(
                        "국장 이름 = KIS 분류 이름 그대로 — 분류 칸이 비어 이름도 없음(그 칸의 사유 참조)",
                    ),
                );
            }
            head.insert(key.into(), json!(value));
        }
        return None;
    }
    let mut slots = taxonomy_slots()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let slot = slots
        .entry(root.to_path_buf())
        .or_insert_with(|| Watched::new("atlas_taxonomy", "config/atlas_taxonomy.v1.json"));
    slot.poll(root, parse_taxonomy);
    let file = slot.file(TAXONOMY_ABSENT);
    let tax = slot.outcome.loaded();
    let absent = slot.blank(TAXONOMY_ABSENT);
    let names = [
        (
            "sector_name",
            sector
                .as_deref()
                .map(|l| (l, tax.and_then(|t| t.us_sector_name(l)), "섹터(sectors)")),
        ),
        (
            "industry_name",
            industry.as_deref().map(|l| {
                (
                    l,
                    tax.and_then(|t| t.us_industry_name(l)),
                    "세부 업종(us_industries)",
                )
            }),
        ),
    ];
    for (key, found) in names {
        let (value, why) = match found {
            Some((_, Some(name), _)) => (json!(name), None),
            Some((l, None, list)) => (
                Value::Null,
                Some(match &absent {
                    Some(reason) => blank::unjudgeable(
                        format!("스크리너 이름 {l} 의 한국어 이름을 정할 수 없음 — {reason}"),
                        "config/atlas_taxonomy.v1.json",
                        "읽지 못함",
                    ),
                    None => blank::unjudgeable(
                        format!(
                            "선언 매핑 {list} 에 스크리너 이름 {l} 이 없음 — 스크리너 이름 그대로 보임"
                        ),
                        "config/atlas_taxonomy.v1.json",
                        "선언 없음",
                    ),
                }),
            ),
            None => (
                Value::Null,
                Some(blank::not_applicable(
                    "스크리너 분류가 비어 이름도 없음(그 칸의 사유 참조)",
                )),
            ),
        };
        if let Some(why) = why {
            head.insert(format!("{key}_blank_reason"), why);
        }
        head.insert(key.into(), value);
    }
    Some(file)
}

/// The analysis' head; `stage1_why` = why `stage1` is `null` ([`stage1_reason`]).
fn meta_json(doc: &Doc<'_>, stage1_why: &Value) -> Value {
    let mut out = json!({
        "analysis_id": doc.text("analysis_id"),
        "revision": doc.text("revision"),
        "evidence_set_id": doc.get("evidence").and_then(|e| e.get("evidence_set_id")).cloned(),
        "pit_cutoff": time_value(doc.get("pit_cutoff")),
        "schema_version": doc.text("schema_version"),
        // Which layer each group came from (plan/UI.md §19 "1단"): null = the stored deep
        // analysis alone.
        "stage1": doc.get("stage1").cloned().unwrap_or(Value::Null),
    });
    blank::reason_nulls(&mut out, |key| match key {
        "stage1" => stage1_why.clone(),
        "pit_cutoff" => blank::unjudgeable(
            "분석 정본 기준 시각(pit_cutoff) 없음·UTC 시각으로 읽지 못함",
            "분석 정본 pit_cutoff",
            "시각 형식 아님",
        ),
        _ => unexplained("분석 정본 머리", key),
    });
    out
}

fn gap(field: &str, reason: &str) -> Value {
    json!({"field": field, "reason": reason})
}

/// The two legacy view blocks this surface does not compute: carried from
/// the stored `company_analysis_scores.v1` (the legacy Python functions ported
/// rule for rule, stored by the score job `stock-analysis scores`), or a gap
/// each when that document is absent or rests on another analysis revision.
fn computed_gaps(extras: &InstrumentExtras) -> Vec<Value> {
    match &extras.scores_reason {
        None => Vec::new(),
        Some((horizon, sleeves)) => vec![
            gap("horizon_decision_scores", horizon),
            gap("investment_sleeves", sleeves),
        ],
    }
}

/// The investor flow the summary and flow tabs show ([`analysis_flow`]).
struct FlowPick {
    /// `investor_latest` / `investor_daily`, or `null`.
    latest: Value,
    daily: Value,
    /// Why the two are `null`.
    reason: Option<String>,
    /// Whether they are the analysis' own settled rows (else the canonical dataset's).
    from_analysis: bool,
    /// The last session of the analysis' own settled rows, when its copy is valid — the
    /// flow tab cuts the analysis' `investor_flow` block there.
    analysis_through: Option<String>,
    /// Why the analysis' copy was refused, when it was.
    analysis_reason: Option<String>,
}

/// The investor flow both tabs show: the **fresher** of the analysis' pinned settled rows
/// ([`analysis_settled_flow`]) and the canonical `investor_flows` dataset read LIVE at the
/// request (`refdata::instrument_extras` — rows available by the request instant only).
///
/// The company analysis runs before the morning KR D1 ingest, so its copy is at least one
/// session behind the dataset most of the day (2026-10-21: the desk showed 10-16 while the
/// dataset held 10-20). The dataset wins when its last session is at or after the analysis'
/// (on the same session it adds the decomposed groups and its own stats); the analysis' copy
/// is kept when it is newer or the dataset has none. Each is labelled as itself — the
/// analysis' rows with `analysis_id`·`analysis_basis`, the dataset's with `source:
/// investor_flows` — and `through_session` is the session shown.
fn analysis_flow(doc: &Doc<'_>, inst: &Instrument, extras: &InstrumentExtras) -> FlowPick {
    let dataset = |analysis_through: Option<String>, analysis_reason: Option<String>| FlowPick {
        latest: extras.investor_latest.clone(),
        daily: extras.investor_daily.clone(),
        reason: extras.investor_reason.clone(),
        from_analysis: false,
        analysis_through,
        analysis_reason,
    };
    let Some(series) = doc.get("investor_flow").filter(|_| inst.market == "KR") else {
        return dataset(None, None);
    };
    let dataset_through = extras
        .investor_daily
        .get("through_session")
        .and_then(Value::as_str)
        .map(str::to_owned);
    match analysis_settled_flow(doc, series, extras) {
        Ok((latest, daily)) => {
            let own = daily
                .get("through_session")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let fresher = dataset_through
                .as_deref()
                .zip(own.as_deref())
                .is_some_and(|(dataset, own)| dataset >= own);
            if fresher {
                dataset(own, None)
            } else {
                FlowPick {
                    latest,
                    daily,
                    reason: None,
                    from_analysis: true,
                    analysis_through: own,
                    analysis_reason: None,
                }
            }
        }
        Err(why) if dataset_through.is_some() => dataset(None, Some(why)),
        Err(why) => FlowPick {
            latest: Value::Null,
            daily: Value::Null,
            reason: Some(why.clone()),
            from_analysis: false,
            analysis_through: None,
            analysis_reason: Some(why),
        },
    }
}

/// The analysis' own settled investor rows (`investor_flow` of a KR analysis): pinned to the
/// evidence revision, available by the analysis' `pit_cutoff`, sessions before the as-of
/// day only (a same-day row has no settlement receipt). -> (latest, daily) or why refused.
fn analysis_settled_flow(
    doc: &Doc<'_>,
    series: &Value,
    extras: &InstrumentExtras,
) -> Result<(Value, Value), String> {
    let refused = |reason: &str| Err(reason.to_owned());
    let Some(source) = series.as_object() else {
        return refused("분석 정본의 일별 수급 형식 오류");
    };
    let revision = source.get("source_revision").and_then(Value::as_str);
    let pinned = doc.evidence.get("investor_flow").is_some_and(|e| {
        matches!(
            e.get("health").and_then(Value::as_str),
            Some("LIVE" | "STALE")
        ) && revision.is_some_and(|revision| {
            e.get("revision").and_then(Value::as_str) == Some(revision)
                || e.get("member_revisions")
                    .and_then(Value::as_array)
                    .is_some_and(|members| members.iter().any(|r| r.as_str() == Some(revision)))
        })
    });
    if !pinned {
        return refused("분석 수급의 원천 판본이 사용 가능한 근거에 연결되지 않음");
    }
    let time = |value: Option<&Value>| {
        value
            .and_then(Value::as_str)
            .and_then(fromisoformat_utc)
            .filter(|(_, aware)| *aware)
            .map(|(time, _)| time)
    };
    let (Some(as_of), Some(cutoff)) = (time(source.get("as_of")), time(doc.get("pit_cutoff")))
    else {
        return refused("분석 수급의 기준 시각을 확인할 수 없음");
    };
    if as_of > cutoff {
        return refused("수급 가용 시각이 분석 기준 이후임");
    }
    let Some(local_day) = kst_date(as_of) else {
        return refused("분석 수급의 거래일 기준을 확인할 수 없음");
    };
    let Some(rows) = source.get("rows").and_then(Value::as_array) else {
        return refused("분석 정본의 일별 수급 행 없음");
    };
    let mut selected = Vec::new();
    let mut previous: Option<&str> = None;
    let decomposed = source
        .get("decomposed")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    for row in rows {
        let Some(date) = row.get("date").and_then(Value::as_str) else {
            return refused("분석 수급 행의 날짜 미확인");
        };
        if normalized_date(row.get("date")).as_deref() != Some(date)
            || chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_err()
            || previous.is_some_and(|prev| date <= prev)
        {
            return refused("분석 수급 행의 날짜·순서·중복 오류");
        }
        previous = Some(date);
        // Legacy series have no same-day settlement/finality receipt. Do not promote the
        // current civil day's estimate to settled flow just because it appears in the array.
        if date < local_day.as_str() {
            let mut projected =
                refdata::flow_row(row.as_object().expect("date belongs to an object"));
            reason_row(&mut projected, |_, key| flow_row_reason(key, decomposed));
            selected.push(projected);
        }
    }
    let Some(last) = selected.last() else {
        return refused("분석 기준에 완료된 일별 수급 없음 — 당일 정산 확인 자료 필요");
    };
    let mut head = source.clone();
    head.remove("rows");
    head.insert("analysis_id".into(), doc.text("analysis_id"));
    head.insert("analysis_basis".into(), json!("DEEP_ANALYSIS"));
    head.insert(
        "projection_revision".into(),
        json!("analysis_settled_flow.v1"),
    );
    head.insert("through_session".into(), last["date"].clone());
    let mut latest = head.clone();
    latest.extend(last.as_object().expect("validated flow row").clone());
    let count = selected.len();
    let start = count.saturating_sub(30);
    head.insert(
        "rows".into(),
        Value::Array(selected.into_iter().skip(start).collect()),
    );
    head.insert("rows_total_count".into(), json!(count));
    // The streak / sums / position facts are the canonical dataset's (`refdata` investor_daily
    // .stats, LIVE), computed over the same window cut at these rows' last session — the facts
    // as of that session, never another day's (after the close the dataset is a session ahead).
    let (stats, why) = match head
        .get("through_session")
        .and_then(Value::as_str)
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
    {
        Some(day) => match extras.investor_stats_through(day) {
            Ok(stats) => (stats, None),
            Err(why) => (Value::Null, Some(why)),
        },
        None => (
            Value::Null,
            Some("분석 수급의 마지막 세션을 읽을 수 없음".to_string()),
        ),
    };
    head.insert("stats".into(), stats);
    head.insert("stats_blank_reason".into(), json!(why));
    Ok((Value::Object(latest), Value::Object(head)))
}

fn overview_body(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    extras: &InstrumentExtras,
    semantic: Option<&SemanticOverlay>,
) -> Value {
    let FlowPick {
        latest: investor_latest,
        reason: investor_reason,
        ..
    } = analysis_flow(doc, inst, extras);
    let disclosures = disclosure_items_assessed(
        doc,
        inst,
        name,
        name_why,
        semantic,
        &extras.horizon,
        &extras.sec_titles,
    );
    let marks: Vec<Value> = disclosures
        .iter()
        .map(|item| {
            let mut mark = json!({
                "id": item["id"],
                "date": item["date"],
                "title": item["title"],
                "risk_level": item["classification"]["risk_level"],
                // The runner's disclosure kernel on the title (G12) — the chart pin's tone.
                "kernel": item["kernel"],
            });
            // A mark is its item's cells: the item's own reasons.
            reason_row(&mut mark, |_, key| {
                let given = match key {
                    "risk_level" => &item["classification"]["risk_level_blank_reason"],
                    _ => &item[format!("{key}_blank_reason")],
                };
                if given.is_null() {
                    unexplained("공시 표시", key)
                } else {
                    given.clone()
                }
            });
            mark
        })
        .collect();
    let technicals = doc.get("technicals").and_then(Value::as_object);
    let mut week52 = match technicals {
        Some(t) => json!({
            "high": t.get("high_252"),
            "low": t.get("low_252"),
            "price": t.get("price"),
            "as_of": time_value(t.get("as_of")),
            "blank_reason": null,
        }),
        None => json!({
            "high": null, "low": null, "price": null, "as_of": null,
            "blank_reason": "52주 고저 — 분석 정본에 기술지표(technicals) 없음",
        }),
    };
    if let Some(t) = technicals {
        reason_row(&mut week52, |_, key| match key {
            "high" => technicals_reason(t, "high_252"),
            "low" => technicals_reason(t, "low_252"),
            "as_of" => blank::unjudgeable(
                "기술지표 기준 시각 없음·UTC 시각으로 읽지 못함",
                "분석 정본 technicals.as_of",
                "시각 형식 아님",
            ),
            _ => unexplained("분석 정본 technicals", key),
        });
    }
    let mut piotroski = doc.get("piotroski").and_then(Value::as_object).map_or_else(
        || {
            json!({"f_score": null, "coverage": null, "current_period": null, "prior_period": null,
                  "blank_reason": doc.block("piotroski", "fundamentals")["blank_reason"]})
        },
        |p| {
            json!({
                "f_score": p.get("f_score"),
                "coverage": p.get("coverage"),
                "current_period": p.get("current_period"),
                "prior_period": p.get("prior_period"),
                "blank_reason": null,
            })
        },
    );
    if doc.get("piotroski").is_some() {
        reason_row(&mut piotroski, |_, key| {
            unexplained("분석 정본 piotroski", key)
        });
    }
    let first_fact = doc
        .get("business_facts")
        .and_then(Value::as_array)
        .and_then(|list| list.first())
        .and_then(Value::as_object);
    let mut business = first_fact.map_or_else(
        || json!({"text": null, "source_url": null, "blank_reason": doc.block("business_facts", "business")["blank_reason"]}),
        |fact| json!({"text": fact.get("text"), "source_url": https(fact.get("source_url")), "blank_reason": null}),
    );
    if let Some(fact) = first_fact {
        reason_row(&mut business, |_, key| match key {
            "source_url" => match fact.get("source_url").and_then(Value::as_str) {
                Some(url) => link_reason(Some(url), "사업 개요"),
                None => {
                    let receipt = fact
                        .get("receipt_no")
                        .or_else(|| fact.get("accession_number"))
                        .and_then(Value::as_str);
                    blank::unjudgeable(
                        match receipt {
                            Some(receipt) => format!(
                                "사업 개요 발췌 행에 원문 주소(source_url) 없음 — 원문 접수번호 {receipt}"
                            ),
                            None => "사업 개요 발췌 행에 원문 주소(source_url) 없음".to_string(),
                        },
                        "분석 정본 business_facts.source_url",
                        "값 없음",
                    )
                }
            },
            _ => unexplained("분석 정본 business_facts", key),
        });
    }
    let mut gaps = computed_gaps(extras);
    if let Some(reason) = &extras.metric_reason {
        gaps.push(gap("metric_evaluations", reason));
    }
    let snapshot = doc.get("market_snapshot").and_then(Value::as_object);
    let flow_null = snapshot.is_none_or(|s| {
        s.get("foreign_net_buy_krw").is_none_or(Value::is_null)
            && s.get("institution_net_buy_krw").is_none_or(Value::is_null)
    });
    if flow_null && investor_latest.is_null() {
        gaps.push(gap(
            "investor_today",
            investor_reason
                .as_deref()
                .unwrap_or("외국인·기관 — 종목 수급 값 없음"),
        ));
    }
    // The stored producer documents carried through: their blanks say the producer's reason.
    let mut horizon = extras.horizon.clone();
    reason_horizon(&mut horizon);
    let mut sleeves = extras.sleeves.clone();
    reason_each(&mut sleeves, sleeve_reason);
    let mut metrics = extras.metric_evaluations.clone();
    reason_metric_evaluations(&mut metrics);
    let mut estimate = extras.investor_estimate.clone();
    if estimate.is_object() {
        reason_estimate(&mut estimate);
    }
    let mut body = json!({
        "horizon_scores": horizon,
        "sleeves": sleeves,
        "metric_evaluations": context_only(metrics),
        "consensus": context_only(doc.block("consensus", "consensus")),
        "upcoming_earnings": doc.block("upcoming_earnings", "earnings_event"),
        "investor_latest": investor_latest,
        "investor_estimate": estimate,
        "snapshot": doc.block("market_snapshot", "price_bars"),
        "valuation": doc.block("valuation", "fundamentals"),
        "derived": doc.block("derived_metrics", "derived_metrics"),
        "technicals": doc.block("technicals", "price_bars"),
        "week52": week52,
        "piotroski": piotroski,
        "business_summary": business,
        "latest_disclosures": disclosures.iter().take(LATEST_DISCLOSURES).cloned().collect::<Vec<_>>(),
        "disclosure_total": disclosures.len(),
        "disclosure_marks": marks,
        "gaps": gaps,
    });
    blank::reason_nulls(&mut body, |key| match key {
        "horizon_scores" | "sleeves" => scores_blank(extras, key),
        "metric_evaluations" => blank::not_ready(
            extras.metric_reason.clone().unwrap_or_else(|| {
                "지표 판정 — 저장 파일에 metric_evaluations 블록 없음".to_string()
            }),
            None,
            None,
            "",
        ),
        "investor_latest" => investor_blank(inst.market, investor_reason.as_deref()),
        "investor_estimate" => estimate_blank(inst.market, extras),
        _ => unexplained("종합 탭", key),
    });
    body
}

/// Why a stored score block is blank (`refdata::instrument_extras` `scores_reason`): no stored
/// scores yet, or scores of another analysis revision waiting to be recomputed; else the stored
/// file has no such block.
fn scores_blank(extras: &InstrumentExtras, key: &str) -> Value {
    let (why, block) = match (&extras.scores_reason, key) {
        (Some((horizon, _)), "horizon_scores") => (Some(horizon), "horizon_decision_scores"),
        (Some((_, sleeves)), _) => (Some(sleeves), "investment_sleeves"),
        (None, "horizon_scores") => (None, "horizon_decision_scores"),
        (None, _) => (None, "investment_sleeves"),
    };
    match why {
        Some(why) => blank::not_ready(why.clone(), None, None, ""),
        None => blank::unjudgeable(
            format!("저장된 점수 파일에 {block} 블록 없음"),
            "company_analysis_scores",
            "블록 없음",
        ),
    }
}

/// Why a sleeve cell is blank (`investment_sleeves.py`): a sleeve without the inputs it reads
/// is `INSUFFICIENT_DATA`, one over a future analysis `FUTURE_DATA_BLOCKED` — neither scores.
fn sleeve_reason(row: &Map<String, Value>, key: &str) -> Value {
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let missing: Vec<&str> = row
        .get("missing_capabilities")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    match (key, status) {
        ("score", "INSUFFICIENT_DATA") => blank::unjudgeable(
            format!(
                "슬리브 입력 부족(INSUFFICIENT_DATA) — 빠진 능력 {}",
                missing.join("·")
            ),
            "슬리브 분류 입력",
            "입력 부족",
        ),
        ("score", "FUTURE_DATA_BLOCKED") => blank::unjudgeable(
            "분석 기준 시각이 판단 시각 뒤(FUTURE_DATA_BLOCKED) — 슬리브 점수 없음",
            "분석 정본 pit_cutoff",
            "판단 시각 이후",
        ),
        _ => unexplained("저장 점수 슬리브", key),
    }
}

/// Why the KR investor-type flow is blank (`refdata::instrument_extras` / [`analysis_flow`]): the
/// US has no public investor-type source; a KR read names what is missing.
fn investor_blank(market: &str, why: Option<&str>) -> Value {
    let text = why.unwrap_or("외국인·기관 — 종목 수급 값 없음").to_string();
    if market == "US" {
        blank::not_applicable(text)
    } else {
        blank::unjudgeable(text, "investor_flows · 분석 정본 investor_flow", "값 없음")
    }
}

/// Why the KR intraday estimate is blank (`investor_flow.v1` `intraday_estimate`, written by
/// `investor_flow.py` during the regular session only): the side file is missing or unreadable,
/// or it holds no estimate yet; the US has no such source.
fn estimate_blank(market: &str, extras: &InstrumentExtras) -> Value {
    if market == "US" {
        return blank::not_applicable(
            "미장 — 장중 외국인·기관 가집계 원천 없음(KIS 국내 가집계 TR 전용)",
        );
    }
    match extras
        .files
        .iter()
        .find(|file| file.name == "investor_flow")
    {
        Some(file) if !matches!(file.status, SourceStatus::Ok) => blank::not_ready(
            file.blank_reason
                .clone()
                .unwrap_or_else(|| "종목 수급 파일(investor_flow.v1)을 읽지 못함".to_string()),
            None,
            None,
            "",
        ),
        Some(_) => blank::not_ready(
            "종목 수급 파일에 장중 가집계(intraday_estimate) 없음 — 정규장 밖이거나 첫 입력 전(외국인 09:30 · 기관 10:00)",
            None,
            None,
            "",
        ),
        None => blank::not_applicable("이 탭은 장중 가집계 파일을 읽지 않음"),
    }
}

fn relations_body(doc: &Doc<'_>) -> Value {
    let identity = doc.get("identity").and_then(Value::as_object);
    let cap = doc
        .get("derived_metrics")
        .and_then(|d| d.get("market_cap"))
        .and_then(Value::as_object);
    let from = |map: Option<&Map<String, Value>>, key: &str| {
        map.and_then(|m| m.get(key)).cloned().unwrap_or(Value::Null)
    };
    let governance = doc.get("governance").and_then(Value::as_object);
    let mut holders = governance
        .and_then(|g| g.get("major_holders"))
        .cloned()
        .map(carried);
    if let Some(rows) = holders.as_mut() {
        reason_holders(rows, doc.market());
    }
    let mut sector = json!({
        "sector": from(identity, "sector"),
        "industry": from(identity, "industry"),
        "industry_code": from(identity, "industry_code"),
        "sector_rank": from(cap, "sector_rank"),
        "sector_peer_count": from(cap, "sector_peer_count"),
        "rank_asof": from(cap, "rank_asof"),
        "rank_blank_reason": if cap.is_none() {
            json!("섹터 시총 순위 — 분석 정본에 없음(미장 시총은 USD 로 identity 에만)")
        } else {
            from(cap, "rank_blank_reason")
        },
    });
    // Why the market-cap block itself is absent: the producer's own `derived_metrics` reason.
    let cap_why = doc
        .get("derived_metrics")
        .and_then(|d| d.get("blank_reasons"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|pair| pair[0] == "market_cap")
        .and_then(|pair| pair[1].as_str());
    let market = doc.market();
    blank::reason_nulls(&mut sector, |key| match (key, cap) {
        ("sector" | "industry" | "industry_code", _) => identity_reason(identity, market, key),
        (_, Some(cap)) => market_cap_reason(cap, key),
        (_, None) if market == "US" => blank::not_applicable(match cap_why {
            Some(why) => format!("미장 — 섹터 시총 순위 블록 없음 · 생산자 사유 — {why}"),
            None => "미장 — 섹터 시총 순위 블록 없음(시총은 USD 로 identity 에만)".to_string(),
        }),
        (_, None) => blank::unjudgeable(
            match cap_why {
                Some(why) => format!("섹터 시총 순위 블록 없음 — 생산자 사유 — {why}"),
                None => "섹터 시총 순위 블록 없음 — 분석 정본 derived_metrics 에 market_cap 없음"
                    .to_string(),
            },
            "분석 정본 derived_metrics.market_cap",
            "블록 없음",
        ),
    });
    let mut major_holders = json!({
        "value": holders,
        "evidence_section": "governance",
        "blank_reason": if governance.is_none() {
            json!(doc.block("governance", "governance")["blank_reason"])
        } else {
            Value::Null
        },
    });
    if governance.is_some() {
        blank::reason_nulls(&mut major_holders, |key| {
            unexplained("분석 정본 governance.major_holders", key)
        });
    }
    json!({
        "sector": sector,
        "major_holders": major_holders,
        "graph": null,
        "graph_blank_reason": "분석 정본에는 관계망이 없음 — 관계망(소속 묶음·연계 자산)은 ui.relationship_graph.v1(/api/v1/atlas/relations, §21)이 생산",
        "peers": null,
        "peers_blank_reason": "분석 정본에는 섹터 동료 표가 없음 — 동료는 ui.relationship_graph.v1 2단계 묶음 멤버(시총 큰 순 20, §21)가 생산",
    })
}

fn evidence_body(doc: &Doc<'_>) -> Value {
    let mut sections = Value::Array(
        doc.get("evidence")
            .and_then(|e| e.get("sections"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|s| carried(s.clone()))
            .collect(),
    );
    reason_each(&mut sections, evidence_section_reason);
    let detail = |key: &str| {
        doc.get(key)
            .and_then(|v| v.get("blank_reasons"))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let mut details = json!({
        "derived_metrics": detail("derived_metrics"),
        "governance": detail("governance"),
    });
    blank::reason_nulls(&mut details, |key| {
        if doc.get(key).is_some() {
            blank::unjudgeable(
                "분석 정본의 이 블록에 결손 사유 목록(blank_reasons) 칸 없음 — 구 저장본",
                "분석 정본 blank_reasons",
                "칸 없음",
            )
        } else {
            blank::not_applicable(
                "분석 정본에 이 블록 없음 — 하위 블록 결손 사유도 없음(블록 결손은 sections 의 사유)",
            )
        }
    });
    let mut body = json!({
        "pit_cutoff": time_value(doc.get("pit_cutoff")),
        "sections": sections,
        "missing_capabilities": doc.missing,
        "detail_blank_reasons": details,
    });
    blank::reason_nulls(&mut body, |key| match key {
        "pit_cutoff" => blank::unjudgeable(
            "분석 정본 기준 시각(pit_cutoff) 없음·UTC 시각으로 읽지 못함",
            "분석 정본 pit_cutoff",
            "시각 형식 아님",
        ),
        _ => unexplained("근거·품질 탭", key),
    });
    body
}

/// Why an evidence section cell is blank (`SourceEvidence`): an `UNSUPPORTED` section states no
/// time, revision or coverage (its `blank_reason` says why); a section whose expected range the
/// producer could not count has no coverage (W3-T3: unknown calendar days are not counted as
/// complete).
fn evidence_section_reason(row: &Map<String, Value>, key: &str) -> Value {
    let health = row
        .get("health")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match key {
        _ if health == "UNSUPPORTED" => blank::not_applicable(
            "지원 안 하는 축(UNSUPPORTED) — 시각·개정·커버리지 없음(사유는 이 구획의 blank_reason)",
        ),
        "coverage" => blank::unjudgeable(
            "생산자가 이 구획의 기대 범위를 세지 못함(거래일 달력 미확인) — 커버리지 없음",
            "근거 구획 coverage",
            "기대 범위 없음",
        ),
        "as_of" => blank::unjudgeable(
            "근거 구획 기준 시각 없음·UTC 시각으로 읽지 못함",
            "근거 구획 as_of",
            "시각 형식 아님",
        ),
        _ => unexplained("분석 정본 evidence.sections", key),
    }
}

/// The body of one tab; `extras` = the side files the overview and flow tabs
/// add (`refdata::instrument_extras`, empty for the other tabs); `name_why` =
/// why `name` is `null` ([`dictionary_name`]).
pub fn body(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    section: Section,
    extras: &InstrumentExtras,
) -> Value {
    body_joined(doc, inst, name, name_why, section, extras, None)
}

/// [`body`] with the semantic overlay joined onto the disclosure and news items.
pub fn body_joined(
    doc: &Doc<'_>,
    inst: &Instrument,
    name: &Value,
    name_why: &Value,
    section: Section,
    extras: &InstrumentExtras,
    semantic: Option<&SemanticOverlay>,
) -> Value {
    match section {
        Section::Overview => overview_body(doc, inst, name, name_why, extras, semantic),
        Section::Financials => json!({
            "comparison": super::financials::comparison_block(doc, extras),
            "periods": doc.block("financial_periods", "fundamentals"),
            "valuation": doc.block("valuation", "fundamentals"),
            "piotroski": doc.block("piotroski", "fundamentals"),
            "business_facts": doc.block("business_facts", "business"),
        }),
        Section::News => {
            let disclosures = disclosure_items_assessed(
                doc,
                inst,
                name,
                name_why,
                semantic,
                &extras.horizon,
                &extras.sec_titles,
            );
            // KR: the stored list is empty by the source's terms (LIST_BLANK) — the headlines are
            // read at view time from the 21-day window ([`kr_news_view`]).
            let (news, view_why) = match &extras.news_view {
                Some(Ok(view)) => (
                    news_rows_joined(view.rows.iter(), inst, name, name_why, semantic),
                    None,
                ),
                Some(Err(why)) => (Vec::new(), Some(why.clone())),
                None => (news_items_joined(doc, inst, name, name_why, semantic), None),
            };
            let mut d = doc.block("disclosures", "disclosures");
            let mut n = doc.block("news", "news");
            if let Some(why) = view_why {
                // The block's own cause first (no deep analysis yet — 'request it'), else the view's.
                if n["blank_reason"].is_null() {
                    n["blank_reason"] = json!(why);
                }
            } else if let Some(Ok(view)) = &extras.news_view
                && n["note"].is_null()
            {
                // How many of the judged headlines are still in the window (G2-T3 L10).
                let found = if view.judged > 0 {
                    format!(
                        "판정한 기사 {}건 중 {}건의 제목이 최근 21일 수집분에 있음 — ",
                        view.judged,
                        view.rows.len()
                    )
                } else {
                    String::new()
                };
                // Judged headlines left out as not about the company (an analysis older than the
                // relevance rule), and the rule's fallback mode when the dictionary was not read.
                let not_about = if view.not_about > 0 {
                    format!(
                        "그중 {}건은 이 회사 기사가 아니라 뺌(관련도 규칙 — 목록 기사 · 다른 회사 이름; 이 규칙 전에 만든 분석은 다시 분석하면 관련 기사만 판정) — ",
                        view.not_about
                    )
                } else {
                    String::new()
                };
                let fallback = view
                    .relevance_fallback
                    .as_ref()
                    .map(|why| format!("관련도는 조사 규칙으로만 판정({why}) — "))
                    .unwrap_or_default();
                n["note"] = json!(format!(
                    "{found}{not_about}{fallback}제목은 볼 때 최근 21일 수집분에서 읽음 — 분석에는 기사를 남기지 않음(네이버 약관), 호재 · 악재 수는 위 판정 줄"
                ));
            }
            let activity = doc.block("news_activity", "news");
            // 공시 호재 · 악재 · 중립 수 — 뉴스 판정과 같은 최근 창(정민님 10-19 변경 4).
            if let Value::Object(map) = &mut d {
                map.insert(
                    "tone_counts".into(),
                    disclosure_tone_counts(&disclosures, &activity),
                );
            }
            for (block, items) in [(&mut d, disclosures), (&mut n, news)] {
                if let Value::Object(map) = block {
                    map.remove("value");
                    map.insert("total".into(), json!(items.len()));
                    map.insert("items".into(), Value::Array(items));
                }
            }
            json!({"disclosures": d, "news": n, "news_activity": activity})
        }
        Section::Flow => {
            let pick = analysis_flow(doc, inst, extras);
            let (daily, reason) = (pick.daily, pick.reason);
            let mut flow = doc.block("investor_flow", "investor_flow");
            if inst.market == "KR" && doc.get("investor_flow").is_some() {
                // The analysis' own block, cut at its own settled rows whichever source
                // `investor_daily` shows.
                if let Some(through) = pick.analysis_through.as_deref() {
                    if let Some(rows) = flow["value"]["rows"].as_array_mut() {
                        rows.retain(|row| {
                            row.get("date")
                                .and_then(Value::as_str)
                                .is_some_and(|date| date <= through)
                        });
                    }
                    flow["note"] = if pick.from_analysis {
                        json!(
                            "이 분석의 기준 이전 거래일 자료 — 당일 정산 확인이 없는 행은 별도 관찰"
                        )
                    } else {
                        json!(format!(
                            "이 분석이 읽은 수급({through} 까지) — 투자자 일별은 더 최신인 정본 수급(investor_flows, {} 까지)",
                            daily
                                .get("through_session")
                                .and_then(Value::as_str)
                                .unwrap_or(through)
                        ))
                    };
                    drop_filled(&mut flow);
                } else {
                    flow["value"] = Value::Null;
                    flow["blank_reason"] = json!(pick.analysis_reason.or_else(|| reason.clone()));
                }
            }
            let mut estimate = extras.investor_estimate.clone();
            if estimate.is_object() {
                reason_estimate(&mut estimate);
            }
            let mut body = json!({
                "supply_snapshot": context_only(doc.block("supply_snapshot", "ownership")),
                "investor_flow": context_only(flow),
                "short_interest": context_only(doc.block("short_interest", "short")),
                "short_flow": context_only(doc.block("short_flow", "short_flow")),
                "credit_balance": context_only(doc.block("credit_balance", "credit_balance")),
                "institutional_ownership": context_only(doc.block("institutional_ownership", "institutional_ownership")),
                "governance": doc.block("governance", "governance"),
                "investor_daily": daily,
                "investor_estimate": estimate,
                "investor_blank_reason": if daily.is_null() {
                    json!(reason)
                } else {
                    Value::Null
                },
            });
            blank::reason_nulls(&mut body, |key| match key {
                "investor_daily" => investor_blank(inst.market, reason.as_deref()),
                "investor_estimate" => estimate_blank(inst.market, extras),
                _ => unexplained("수급·가격 탭", key),
            });
            body
        }
        Section::Consensus => json!({
            "consensus": context_only(doc.block("consensus", "consensus")),
            "upcoming_earnings": doc.block("upcoming_earnings", "earnings_event"),
            "us_research": context_only(doc.block("us_research", "us_research")),
        }),
        Section::Relations => relations_body(doc),
        Section::Evidence => evidence_body(doc),
    }
}

/// The dictionary name of the instrument (`null` + why when it has none).
pub fn dictionary_name(names: &NameIndex, inst: &Instrument) -> (Value, Value) {
    match names.resolve(Some(inst.market), &inst.symbol) {
        Ok((name, _)) => (json!(name), Value::Null),
        Err(reason) => (Value::Null, json!(reason)),
    }
}

/// `ui.instrument_overview.v1`.
pub fn read(root: &Path, names: &NameIndex, inst: &Instrument, section: Section) -> Answer {
    read_with(root, names, None, inst, section)
}

/// [`read`] joining the semantic overlays (plan/UI.md §24) — the route's read.
/// The overlay files are named in `source.files` beside the analysis file.
pub fn read_joined(
    root: &Path,
    names: &NameIndex,
    semantic: &SemanticOverlay,
    inst: &Instrument,
    section: Section,
) -> Answer {
    let (data, mut files) = read_with(root, names, Some(semantic), inst, section)?;
    if matches!(section, Section::Overview | Section::News) {
        files.extend(semantic.files(&[&semantic.disclosures, &semantic.news]));
    }
    Ok((data, files))
}

/// The stage-1 layer of one instrument (`plan/UI.md` §19 "1단"): its document and verdicts
/// from the analysis lake, plus the source entry naming the partition read. `None` when stage 1
/// never ran for the market or does not hold the instrument; a lake that cannot be read now is
/// named as an `UNREADABLE` source and the stored deep analysis alone is served.
pub struct Stage1 {
    /// `company_analysis.v1`-shaped document (built in memory, never stored).
    pub doc: Map<String, Value>,
    /// `metric_evaluations.v1` block over the whole market.
    pub evaluations: Option<Value>,
}

fn stage1_layer(root: &Path, inst: &Instrument) -> (Option<Stage1>, Option<SourceFile>) {
    let lake = root.join("data").join(stock_analysis::ANALYSIS_LAKE);
    match stock_analysis::read::UniverseCache::global().snapshot(&lake, inst.market) {
        Ok(Some(snapshot)) => {
            let path = format!(
                "data/{}/analysis_universe/market={}/date={}",
                stock_analysis::ANALYSIS_LAKE,
                inst.market,
                snapshot.date
            );
            let doc = match snapshot.document(&inst.symbol) {
                Ok(doc) => doc,
                Err(error) => {
                    return (
                        None,
                        Some(SourceFile {
                            name: "analysis_universe",
                            path,
                            mtime: None,
                            status: SourceStatus::Unreadable,
                            blank_reason: Some(format!(
                                "이 종목의 1단 분석 근거를 지금 읽을 수 없음 — {error}"
                            )),
                        }),
                    );
                }
            };
            let file = SourceFile {
                name: "analysis_universe",
                path,
                mtime: None,
                status: if doc.is_some() { SourceStatus::Ok } else { SourceStatus::Missing },
                blank_reason: doc.is_none().then(|| {
                    format!(
                        "1단 전 종목 분석({})에 이 종목 없음 — 참조 원천·lake D1 어디에도 없는 종목",
                        snapshot.date
                    )
                }),
            };
            let layer = doc.map(|doc| Stage1 {
                evaluations: snapshot.metric_evaluations(&inst.symbol),
                doc,
            });
            (layer, Some(file))
        }
        Ok(None) => (None, None),
        Err(error) => (
            None,
            Some(SourceFile {
                name: "analysis_universe",
                path: format!(
                    "data/{}/analysis_universe/market={}",
                    stock_analysis::ANALYSIS_LAKE,
                    inst.market
                ),
                mtime: None,
                status: SourceStatus::Unreadable,
                blank_reason: Some(format!("1단 전 종목 분석을 지금 읽을 수 없음 — {error}")),
            }),
        ),
    }
}

/// The analysis the page serves ([`layered`]).
pub struct Layered {
    /// The deep analysis over stage 1, stage 1 alone, or the deep analysis alone.
    pub stored: Stored,
    /// The stage-1 layer, when the market has one holding the instrument.
    pub stage1: Option<Stage1>,
    /// Why `analysis.stage1` is blank ([`stage1_reason`]).
    pub stage1_why: Value,
    /// The stage-1 partition read (`None` when the market has no stage-1 snapshot yet).
    pub file: Option<SourceFile>,
}

/// Lays the stored deep analysis ([`load`]) over the stage-1 layer — price/financial groups from
/// the newer layer, the valuation always stage 1's (`read::merge_deep`), deep sections from the
/// deep document — or serves stage 1 alone, or the deep document alone without a valuation
/// (`read::deep_alone`: stage 1 is the valuation's only producer, 8f; the empty block says so,
/// [`Doc::block`]). A stage-1 lake that cannot be read now turns a missing deep analysis into an
/// unreadable one.
/// Every reader of the stored analysis goes through here, so the page and the P-01 drawer
/// ([`super::quick`]) show the same document (lead 6e 2026-10-14).
pub fn layered(root: &Path, inst: &Instrument, stored: Stored) -> Layered {
    let (stage1, file) = stage1_layer(root, inst);
    let stage1_error = file
        .as_ref()
        .filter(|f| matches!(f.status, SourceStatus::Unreadable))
        .and_then(|f| f.blank_reason.clone());
    let stage1_why = stage1_reason(stage1.is_some(), file.as_ref());
    let stored = match (stored, stage1_error) {
        (Stored::Missing, Some(error)) => Stored::Unreadable(error),
        (stored, _) => stored,
    };
    let stored = match (stored, &stage1) {
        (Stored::Loaded(map), Some(layer)) => {
            Stored::Loaded(stock_analysis::read::merge_deep(&map, &layer.doc).0)
        }
        (Stored::Missing | Stored::Unreadable(_), Some(layer)) => Stored::Loaded(layer.doc.clone()),
        (Stored::Loaded(map), None) => Stored::Loaded(stock_analysis::read::deep_alone(&map)),
        (stored, None) => stored,
    };
    Layered {
        stored,
        stage1,
        stage1_why,
        file,
    }
}

/// The side files with the scores ([`refdata::instrument_extras`]) on the served document's
/// analysis. The stage-1 layer renames the analysis `<deep>+universe:…`; the scores producer
/// computes from the deep analysis alone and never writes that id, so the analysis gate hides
/// the scores of nearly every layered instrument. The scores are the deep analysis' own: read
/// them on its id and say so (`analysis_basis`), with their own as-of (`pit_cutoff`).
pub fn extras_with_scores(
    root: &Path,
    inst: &Instrument,
    map: &Map<String, Value>,
) -> InstrumentExtras {
    // `revision` names the producer version; the analysis itself is `analysis_id`.
    let analysis_id = map.get("analysis_id").and_then(Value::as_str);
    let mut extras = refdata::instrument_extras(root, inst, analysis_id, true);
    if extras.horizon.is_null()
        && let Some(deep) = map
            .get("stage1")
            .and_then(|s| s.get("deep_analysis_id"))
            .and_then(Value::as_str)
        && Some(deep) != analysis_id
    {
        let own = refdata::instrument_extras(root, inst, Some(deep), true);
        if let Value::Object(mut horizon) = own.horizon {
            horizon.insert("analysis_basis".into(), json!("DEEP_ANALYSIS"));
            horizon.insert("analysis_id".into(), json!(deep));
            extras.horizon = Value::Object(horizon);
            extras.sleeves = own.sleeves;
            extras.scores_reason = None;
            if extras.metric_evaluations.is_null() {
                extras.metric_evaluations = own.metric_evaluations;
                extras.metric_reason = own.metric_reason;
            }
        }
    }
    extras
}

fn read_with(
    root: &Path,
    names: &NameIndex,
    semantic: Option<&SemanticOverlay>,
    inst: &Instrument,
    section: Section,
) -> Answer {
    // Each reader's share of a slow analysis page (`blocking::Parts`).
    let mut parts = crate::surface_http::blocking::Parts::new(
        "overview.read_with",
        format!("{}:{}", inst.market, inst.symbol),
    );
    parts.note("section", json!(section.code()));
    let (stored, file) = load(root, inst)?;
    parts.mark("load");
    let (name, name_reason) = dictionary_name(names, inst);
    let mut files = vec![file];
    // Capture the unlayered deep document before merging newer stage-1 observations.
    let macro_review = if section == Section::Consensus {
        let (value, source) = super::company_macro::read(root, inst, &stored);
        files.push(source);
        parts.mark("company_macro");
        Some(value)
    } else {
        None
    };
    let Layered {
        stored,
        stage1,
        stage1_why,
        file: stage1_file,
    } = layered(root, inst, stored);
    parts.mark("layered");
    files.extend(stage1_file);
    let (analysis, mut identity, mut body_value, missing_why) = match &stored {
        Stored::Loaded(map) => {
            let doc = Doc::new(map);
            let extras = match section {
                Section::Overview | Section::News | Section::Flow | Section::Financials => {
                    let mut extras = if matches!(section, Section::Overview | Section::News) {
                        let mut extras = extras_with_scores(root, inst, map);
                        parts.mark("extras_with_scores");
                        if section == Section::News && inst.market == "KR" {
                            let now_ns = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .ok()
                                .and_then(|d| i64::try_from(d.as_nanos()).ok())
                                .unwrap_or(i64::MAX);
                            extras.news_view = Some(kr_news_view(root, inst, map, now_ns));
                            parts.mark("kr_news_view");
                        }
                        extras
                    } else {
                        // The analysis is `analysis_id` (`revision` names the producer version).
                        let extras = refdata::instrument_extras(
                            root,
                            inst,
                            map.get("analysis_id").and_then(Value::as_str),
                            section == Section::Financials,
                        );
                        parts.mark("instrument_extras");
                        extras
                    };
                    // Stage 1 judges every instrument against its whole market's sector: its
                    // verdicts replace the stored per-analysis ones (a deep analysis' scores
                    // compared it with the few hundred other deep analyses only).
                    if section == Section::Overview
                        && let Some(evaluations) =
                            stage1.as_ref().and_then(|l| l.evaluations.clone())
                    {
                        extras.metric_evaluations = evaluations;
                        extras.metric_reason = None;
                    }
                    extras
                }
                _ => InstrumentExtras::default(),
            };
            if section != Section::News || extras.horizon["filing_surface"].is_object() {
                files.extend(extras.files.iter().cloned());
            }
            let meta = meta_json(&doc, &stage1_why);
            let identity = identity_json(&doc);
            parts.mark("meta_identity");
            let body = body_joined(&doc, inst, &name, &name_reason, section, &extras, semantic);
            parts.mark("body_joined");
            (meta, identity, body, Value::Null)
        }
        Stored::Missing => (
            Value::Null,
            Value::Null,
            Value::Null,
            json!(missing_reason()),
        ),
        Stored::Unreadable(reason) => (
            Value::Null,
            Value::Null,
            Value::Null,
            json!(format!("종목분석 정본을 읽을 수 없음 — {reason}")),
        ),
    };
    if let (Some(review), Some(body)) = (macro_review, body_value.as_object_mut()) {
        body.insert("macro_review".into(), review);
    }
    // §3-2a selection-quality facts (weight 0) beside the financial filings: the producer's
    // `scrin_select` run as written (`selection.rs`).
    if section == Section::Financials
        && let Some(body) = body_value.as_object_mut()
    {
        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
        let (value, source) = super::selection::read(root, inst, now_ns);
        body.insert("selection_quality".into(), value);
        files.push(source);
        parts.mark("selection");
    }
    // OVERHAUL-1103 O-17b (lead 11-04: the KR chart's earnings cell "정보 없음" while the file held a
    // DART IR day): an empty stored `upcoming_earnings` takes the market's earnings events file —
    // the one the entry gate reads — so both markets show the same cell (`earnings::upcoming_of`).
    if matches!(section, Section::Overview | Section::Consensus)
        && let Some(block) = body_value.get_mut("upcoming_earnings")
        && block.get("value").is_none_or(Value::is_null)
    {
        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
        if let Some(value) = super::earnings::upcoming_of(root, inst, now_ns)
            && let Some(map) = block.as_object_mut()
        {
            map.insert("value".into(), value);
            map.insert(
                "note".into(),
                json!("실적 일정 파일(earnings_events)에서 — 분석 정본에 다음 실적 없음"),
            );
            map.remove("blank_reason");
            map.remove("note_blank_reason");
        }
        parts.mark("upcoming_earnings");
    }
    // Korean sector and industry names (G10) beside the producer's labels.
    if let Some(head) = identity.as_object_mut() {
        files.extend(sector_names(root, inst.market, head));
        parts.mark("sector_names");
    }
    // The head's security kind from the symbol master (plan/UI.md §26): a fund's page draws its
    // composition and folds the company-only sections. Beside `identity`, which is `null` for an
    // instrument without an analysis — most funds.
    let (class, class_why) = if section == Section::Overview {
        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
        let (class, why, source) = super::class::read(root, inst, now_ns);
        files.push(source);
        parts.mark("class");
        (Some(class), why)
    } else {
        (None, Value::Null)
    };
    let mut data = json!({
        "market": inst.market,
        "symbol": inst.symbol,
        "section": section.code(),
        "name": name,
        "name_blank_reason": name_reason,
        "analysis": analysis,
        "identity": identity,
        "body": body_value,
        "blank_reason": missing_why,
    });
    if let (Some(class), Some(map)) = (class, data.as_object_mut()) {
        map.insert("instrument_class".into(), class);
        map.insert("instrument_class_blank_reason".into(), class_why);
    }
    // A loaded analysis fills every block; the missing or unreadable one is the row's reason.
    if data["blank_reason"].is_null() {
        blank::reason_nulls(&mut data, |key| unexplained("종목분석 정본", key));
    }
    // The stock detail's 소식 cells (OVERHAUL-1103 O-17): the instrument's row of the market's
    // earnings events file beside the consensus — with or without a stored analysis (`earnings`).
    if section == Section::Consensus
        && let Some(map) = data.as_object_mut()
    {
        let now_ns = chrono::Utc::now().timestamp_nanos_opt().unwrap_or(i64::MAX);
        let (value, why, source) = super::earnings::read(root, inst, now_ns);
        map.insert("earnings_events".into(), value);
        if !why.is_null() {
            map.insert("earnings_events_blank_reason".into(), why);
        }
        files.push(source);
        parts.mark("earnings_events");
    }
    parts.mark("assemble");
    Ok((data, files))
}

// ── blank reasons (plan/UI.md §14, SB-52) ───────────────────────────────────

/// `value` without the `*_blank_reason` keys the passes below add: what the producer wrote, for
/// the unit tests that compare a carried document with its source.
#[cfg(test)]
pub(crate) fn bare(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| !key.ends_with("_blank_reason"))
                .map(|(key, item)| (key.clone(), bare(item)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(bare).collect()),
        other => other.clone(),
    }
}

/// The defensive line: `source` wrote a cell empty and no rule above names why. The text names
/// the source, not the cell (the reason's own key names it), so every such cell of one source
/// carries the same reason.
pub(crate) fn unexplained(source: &str, _key: &str) -> Value {
    blank::unjudgeable(format!("{source} 의 이 값이 비어 있음"), source, "빈 값")
}

/// [`blank::reason_nulls`] over the object `row` with reasons that read the row's other cells.
pub(crate) fn reason_row(row: &mut Value, why: impl Fn(&Map<String, Value>, &str) -> Value) {
    let Some(view) = row.as_object().cloned() else {
        return;
    };
    blank::reason_nulls(row, |key| why(&view, key));
}

/// [`reason_row`] over each object of the array `rows`.
pub(crate) fn reason_each(rows: &mut Value, why: impl Fn(&Map<String, Value>, &str) -> Value) {
    if let Some(items) = rows.as_array_mut() {
        for row in items {
            reason_row(row, &why);
        }
    }
}

/// Why a `market_snapshot` cell is blank (`MarketSnapshot`): the KR producer
/// (`stock_analysis::company_kr::price`) takes the share block from the newest `kr_status`
/// snapshot of the KIS current price (`FHKST01010100`, at most `STATUS_FRESH_DAYS` old) and never
/// the US session cells; the US producer (`stock_analysis::company_us::price`) gets no shares, face
/// value or PBR from the KIS overseas quote; neither pins minute bars to an analysis (the minute
/// pins are retired) nor writes the net-buy cells or `provider_asof`. A stored analysis of the
/// retired Python candidate pin path keeps its own cause ([`pin_reason`]).
fn snapshot_reason(key: &str, market: &str, pinned: bool, intraday: Option<&str>) -> Value {
    let quote_cell = matches!(
        key,
        "listed_shares" | "shares_basis" | "paid_in_capital_raw" | "face_value" | "reference_pbr"
    );
    let us_session = matches!(
        key,
        "price_session" | "expected_session" | "price_status" | "price_source" | "regular_close"
    );
    let unwritten = matches!(
        key,
        "foreign_net_buy_krw" | "institution_net_buy_krw" | "provider_asof"
    );
    let pin_cell = quote_cell
        || matches!(
            key,
            "price_currency" | "intraday_bar_revision" | "intraday_interval"
        );
    match key {
        // One cause per market for every cell its producer never writes.
        _ if market == "US" && (unwritten || quote_cell) => blank::not_applicable(
            "미장 생산자가 시세 스냅샷에 싣지 않는 칸 — KIS 해외 현재가에 주식수·자본금·액면가·참고 PBR 없음(주식수·BPS 는 SEC 정본 valuation), 투자자 유형별 순매수 원장 없음, 시세 시점은 price_as_of",
        ),
        _ if market != "US" && (unwritten || us_session) => blank::not_applicable(
            "국장 생산자가 시세 스냅샷에 싣지 않는 칸 — 외국인·기관 순매수는 일별 수급(investor_latest · investor_flow), 세션 시세 출처는 미장 전용, 시세 시점은 price_as_of",
        ),
        _ if pinned && pin_cell => pin_reason(),
        "shares_basis" => no_listed_shares(),
        _ if quote_cell => blank::unjudgeable(
            "분석 컷오프 전 14일 안의 KIS 현재가 스냅샷(features kr_status)에 이 칸의 양수 값 없음",
            "features kr_status(KIS 현재가 FHKST01010100)",
            "값 없음",
        ),
        // An analysis stored by the retired Python producer kept its minute pin's failure.
        "intraday_bar_revision" | "intraday_interval" if intraday.is_some() => blank::unjudgeable(
            format!(
                "분봉 시계열을 이 분석에 고정하지 못함 — {}",
                intraday.unwrap_or_default()
            ),
            "분봉 수집",
            "고정 판본 없음",
        ),
        "intraday_bar_revision" | "intraday_interval" => blank::not_applicable(
            "기업분석은 분봉을 분석에 고정하지 않음 — 완료 일봉과 lake 의 완료 정규장 분봉을 참고로만 읽음(분봉 고정 판본은 은퇴)",
        ),
        "price_currency" => blank::unjudgeable(
            "구 저장본 — 가격 통화 표기(SU-4) 전에 저장된 시세 스냅샷",
            "분석 정본 market_snapshot.price_currency",
            "키 없음",
        ),
        "regular_close" => blank::unjudgeable(
            "직전 완료 세션의 정규장 1분봉 없음 — 정규장 종가 없음",
            "KIS 미장 1분봉",
            "정규장 구간 봉 없음",
        ),
        _ if us_session => blank::unjudgeable(
            "구 저장본 — 세션 시세 출처 표기 전에 저장된 시세 스냅샷",
            "분석 정본 market_snapshot",
            "키 없음",
        ),
        _ => unexplained("분석 정본 market_snapshot", key),
    }
}

/// The retired Python KR candidate pin path (analyses stored before the Rust producer) built its
/// snapshot from the pinned chart and price alone: one cause for every quote cell it left blank
/// and for every valuation cell computed from them.
fn pin_reason() -> Value {
    blank::unjudgeable(
        "후보 pin 재분석 경로는 고정 차트·가격만 쓰고 KIS 시세(현재가·분봉)를 부르지 않음 — 그 시세 칸과 그 값으로 내는 지표(PBR·BPS·주식수·교차검증) 없음",
        "KIS 시세(현재가·분봉)",
        "호출 안 함",
    )
}

/// The valuation basis' cause of the blank figure `metric` (G4): stage 1's receipt sentence
/// (`input_receipt.receipt.metrics.<metric>.reason`) or the deep analysis' gap
/// (`basis_gaps.<metric>` = `{code, detail}`, 8f 2026-10-14) — `(code when named, sentence)`.
fn basis_cause<'r>(
    row: &'r Map<String, Value>,
    metric: &str,
) -> Option<(Option<&'r str>, &'r str)> {
    let receipt = row
        .get("input_receipt")
        .and_then(|r| r["receipt"]["metrics"][metric]["reason"].as_str())
        .filter(|why| !why.is_empty());
    if let Some(why) = receipt {
        return Some((None, why));
    }
    let gap = row.get("basis_gaps")?.get(metric)?;
    let detail = gap.get("detail")?.as_str().filter(|why| !why.is_empty())?;
    Some((gap.get("code").and_then(Value::as_str), detail))
}

/// The KR quote without listed shares (`lstn_stcn`): the snapshot's share basis cause (the
/// valuation's BPS states its own, [`basis_cause`]).
fn no_listed_shares() -> Value {
    blank::unjudgeable(
        "KIS 현재가 응답에 상장주식수(lstn_stcn) 없음 — 주식수와 그 기준 칸 비움",
        "KIS 현재가 inquire-price lstn_stcn",
        "값 없음",
    )
}

/// Why a `derived_metrics` cell is blank: the producer's own `(block, reason)` pairs
/// (`DerivedMetrics.blank_reasons` — every absent block names one; the US producer states that
/// the KRW market-cap block and the preferred spread do not apply there), and inside
/// `market_cap` the sector rank's own reason ([`market_cap_reason`]).
fn reason_derived(value: &mut Value, market: &str) {
    let reasons: Vec<(String, String)> = value["blank_reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string())))
        .collect();
    if let Some(cap) = value.get_mut("market_cap").filter(|cap| cap.is_object()) {
        reason_row(cap, market_cap_reason);
    }
    reason_row(value, |_, key| {
        match reasons.iter().find(|(block, _)| block == key) {
            Some((_, why))
                if market == "US" && matches!(key, "market_cap" | "preferred_spread") =>
            {
                blank::not_applicable(format!("생산자 사유 — {why}"))
            }
            Some((_, why)) => json!(format!("파생 지표 생산자 사유 — {why}")),
            None => unexplained("분석 정본 derived_metrics", key),
        }
    });
}

/// Why a sector market-cap standing cell is blank (`MarketCapStanding`): the rank, its peer count
/// and its as-of travel together and are absent only beside the producer's `rank_blank_reason`
/// (no sector code, not in the value master, a master newer than the analysis).
fn market_cap_reason(row: &Map<String, Value>, key: &str) -> Value {
    let why = row
        .get("rank_blank_reason")
        .and_then(Value::as_str)
        .filter(|why| !why.is_empty());
    match (key, why) {
        ("sector_rank" | "sector_peer_count" | "rank_asof", Some(why)) => blank::unjudgeable(
            format!("섹터 시총 순위 없음 — {why}"),
            "밸류 마스터 섹터 순위",
            "순위 없음",
        ),
        ("sector_rank" | "sector_peer_count" | "rank_asof", None) => blank::unjudgeable(
            "섹터 시총 순위 없음 — 생산자가 순위 결손 사유(rank_blank_reason)를 남기지 않음",
            "밸류 마스터 섹터 순위",
            "순위 없음",
        ),
        ("sector", _) => blank::unjudgeable(
            "시총 순위 블록에 섹터 없음 — 업종이 부여되지 않은 종목",
            "밸류 마스터 업종",
            "값 없음",
        ),
        _ => unexplained("분석 정본 derived_metrics.market_cap", key),
    }
}

/// Why a `technicals` cell is blank (`TechnicalSnapshot`): an indicator whose window the pinned
/// daily bars do not fill is left empty (`bar_count` says how many there are), the supply zone
/// exists only beside a HEAVY or LIGHT bucket, a swing level only when one is there, and the
/// market-risk block only over a full window.
fn technicals_reason(row: &Map<String, Value>, key: &str) -> Value {
    let bars = row.get("bar_count").and_then(Value::as_u64);
    let window: Option<u64> = match key {
        "sma5" => Some(5),
        "sma20" | "bb_lower" | "bb_mid" | "bb_upper" => Some(20),
        "sma60" => Some(60),
        "sma120" => Some(120),
        "sma240" => Some(240),
        "high_252" | "low_252" => Some(252),
        _ => None,
    };
    let bucket = row.get("supply_bucket").and_then(Value::as_str);
    match key {
        "atr14" | "rsi14" => blank::unjudgeable(
            format!(
                "완료 일봉 {}로 14일 창 지표를 내지 못함",
                bars.map_or_else(|| "개수 기록 없음".to_string(), |n| format!("{n}개"))
            ),
            "분석 정본 technicals",
            "봉 부족",
        ),
        _ if window.is_some() => match (bars, window) {
            (Some(have), Some(need)) if have < need => blank::not_ready(
                format!("완료 일봉 {have}개 — {need}일 창을 채우지 못함"),
                Some(have),
                Some(need),
                "일봉",
            ),
            _ => blank::unjudgeable(
                "창은 채웠으나 생산자가 이 지표 값을 쓰지 않음",
                "분석 정본 technicals",
                "값 없음",
            ),
        },
        "supply_zone_lo" | "supply_zone_hi" | "supply_zone_strength" if bucket == Some("CLEAR") => {
            blank::not_applicable("현재가 위 매물벽 없음(CLEAR) — 매물대 구간 없음")
        }
        "supply_bucket" | "supply_zone_lo" | "supply_zone_hi" | "supply_zone_strength" => {
            blank::unjudgeable(
                "매물대 블록이 붙지 않음 — 구 저장본이거나 레벨 산출 전",
                "분석 정본 technicals 매물대",
                "블록 없음",
            )
        }
        "vp_poc" | "vp_vah" | "vp_val" => blank::unjudgeable(
            "Value Area(POC·VAH·VAL) 가 붙지 않음 — 구 저장본이거나 레벨 산출 전",
            "분석 정본 technicals Value Area",
            "블록 없음",
        ),
        "prior_high" | "prior_low" => blank::unjudgeable(
            "기준 세션 이전 완료 일봉 없음 — 직전 거래일 고저 없음",
            "완료 일봉",
            "직전 봉 없음",
        ),
        "swing_support" => {
            blank::not_applicable("현재가 아래 확정 스윙 저점 없음 — 스윙 지지 없음")
        }
        "swing_resistance" => {
            blank::not_applicable("현재가 위 확정 스윙 고점 없음 — 스윙 저항 없음")
        }
        "beta"
        | "beta_window_days"
        | "beta_sample"
        | "beta_benchmark"
        | "realized_vol_annual_pct"
        | "residual_vol_annual_pct" => blank::unjudgeable(
            "시장 리스크 창(종목·보드 지수 일봉)을 채우지 못함 — 짧은 표본으로 베타·변동성을 내지 않음",
            "종목·기준지수 일봉",
            "표본 부족",
        ),
        "daily_basis" => blank::unjudgeable(
            "구 저장본 — 완료 일봉 기준 영수증(daily_basis) 전에 저장된 기술지표",
            "분석 정본 technicals.daily_basis",
            "영수증 없음",
        ),
        _ => unexplained("분석 정본 technicals", key),
    }
}

/// Why a `consensus` cell is blank (`ConsensusSnapshot`, `summarize_consensus_targets`): without
/// per-firm opinions (the US free tier gives aggregate recommendation counts only) there is no
/// target summary; with them the statistics exist only inside the recency window
/// (`targets_stale`); the aggregate score is a paid aggregator's; older stored rows lack the
/// sample fields.
fn consensus_reason(row: &Map<String, Value>, key: &str) -> Value {
    let opinions = row
        .get("opinions")
        .and_then(Value::as_array)
        .is_some_and(|opinions| !opinions.is_empty());
    let target = key.starts_with("target")
        || matches!(
            key,
            "recency_window_days"
                | "adopted_target_firm_count"
                | "history_target_firm_count"
                | "latest_date"
                | "firm_count"
        );
    let sources: Vec<&str> = row
        .get("sources")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let stale = row.get("targets_stale").and_then(Value::as_bool) == Some(true);
    match key {
        "aggregate_opinion_score" => blank::not_applicable(format!(
            "집계 의견 점수는 유료 집계 공급자(FnSpace 등)만 — 이 정본 출처({})에 없음",
            sources.join("·")
        )),
        _ if target && !opinions => blank::not_applicable(
            "증권사별 목표가 의견 행 없음 — 집계 의견 카운트(recommendations)만(미장 무료 티어는 목표가 미제공)",
        ),
        "target_price_avg" | "target_price_median" | "target_price_high" | "target_price_low"
            if stale =>
        {
            let window = row
                .get("recency_window_days")
                .and_then(Value::as_i64)
                .map_or_else(|| "최신성".to_string(), |days| format!("{days}일"));
            let last = row
                .get("target_latest_date")
                .and_then(Value::as_str)
                .unwrap_or("기록 없음");
            blank::stale(
                format!("{window} 창 안에 목표가 없음(마지막 목표가 {last}) — 통계 내지 않음"),
                None,
            )
        }
        _ if target => blank::unjudgeable(
            "구 저장본 — 목표가 표본 필드 추가 전에 저장된 컨센서스",
            "분석 정본 consensus",
            "키 없음",
        ),
        _ => unexplained("분석 정본 consensus", key),
    }
}

/// Why a financial period cell is blank (`FinancialPeriod`): an annual period has no fiscal
/// quarter; a borrowing/cash line the statement does not carry is left empty (no borrowing and
/// not collected are not told apart); FCF needs the operating cash flow and the capex lines; the
/// interest coverage needs the same income and cash-flow basis and a non-zero interest paid
/// (`dart_company_fundamentals` / `sec_edgar_client`); a SEC flow receipt states its own reason.
pub(crate) fn period_reason(row: &Map<String, Value>, key: &str, market: &str) -> Value {
    let source = if market == "US" {
        "SEC companyfacts"
    } else {
        "DART 재무제표"
    };
    let receipt_why = row.get("flow_receipt").and_then(|receipt| {
        receipt["derived_fields"][key]["reason"]
            .as_str()
            .or_else(|| receipt["fields"][key]["reason"].as_str())
    });
    let missing = |name: &str| row.get(name).is_none_or(Value::is_null);
    let text = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or_default();
    match (key, receipt_why) {
        ("fiscal_quarter", _) if text("period_type") == "ANNUAL" => annual_quarter_reason(),
        (_, Some(why)) => blank::unjudgeable(
            format!("SEC 계정별 기간 영수증이 이 값을 내지 않음({why})"),
            "financial_flow_receipt",
            why,
        ),
        (
            "cash_and_equivalents"
            | "short_term_financial_assets"
            | "short_term_borrowings"
            | "bonds_payable"
            | "long_term_borrowings"
            | "interest_paid",
            None,
        ) => blank::unjudgeable(
            format!("{source} 원 재무제표에 이 계정 행 없음 — 없는 계정을 0 으로 채우지 않음"),
            source,
            "계정 행 없음",
        ),
        ("net_debt", None) => blank::unjudgeable(
            "차입·현금 계정 행이 없어 순차입금 산출 안 함 — 무차입·미수집을 가리지 않음",
            source,
            "계정 행 없음",
        ),
        ("free_cash_flow", None) if missing("operating_cash_flow") => blank::unjudgeable(
            "영업현금흐름 없음 — FCF 산출 안 함",
            source,
            "영업현금흐름 없음",
        ),
        ("free_cash_flow", None) => blank::unjudgeable(
            "설비투자(유형·무형자산 취득) 계정이 원 재무에 없어 FCF 산출 안 함 — 영업현금흐름은 있음",
            source,
            "capex 계정 없음",
        ),
        ("interest_coverage", None) if text("income_basis") != text("cash_flow_basis") => {
            blank::unjudgeable(
                "손익 기간과 현금흐름 기간의 basis 가 달라 이자보상배율 산출 안 함",
                source,
                "기간 basis 불일치",
            )
        }
        ("interest_coverage", None) if missing("operating_profit") => blank::unjudgeable(
            "영업이익 없음 — 이자보상배율 산출 안 함",
            source,
            "영업이익 없음",
        ),
        ("interest_coverage", None) if missing("interest_paid") => blank::unjudgeable(
            "현금흐름표에 이자지급액 없음 — 이자보상배율 산출 안 함",
            source,
            "이자지급액 없음",
        ),
        ("interest_coverage", None)
            if row.get("interest_paid").and_then(Value::as_f64) == Some(0.0) =>
        {
            blank::not_applicable("이자지급액 0 — 나누지 않음")
        }
        (_, None) if key.ends_with("_yoy_pct") => blank::unjudgeable(
            "전년 같은 기간 값이 없거나 0 이하 — 증감률 산출 안 함",
            source,
            "전년 값 없음",
        ),
        (_, None) => {
            blank::unjudgeable(format!("{source} 원 재무에 이 값 없음"), source, "값 없음")
        }
    }
}

/// Why an annual period has no fiscal quarter (`FinancialPeriod`: an `ANNUAL` period carries
/// none) — the periods table and the calculation's input receipts share it.
pub(crate) fn annual_quarter_reason() -> Value {
    blank::not_applicable("연간 기간 — 분기 번호 없음")
}

/// Why a `governance` row cell is blank (`GovernanceEvents`): KR rows are OpenDART's
/// (`elestock` · `majorstock` · `tsstkAqDecsn`/`tsstkDpDecsn` · the dilution decisions), whose
/// '-' or empty cells the parser leaves empty; US rows are SEC Form 4 / Schedule 13D/G /
/// companyfacts, without the OpenDART columns. An empty axis is an empty list beside the
/// producer's `blank_reasons`.
fn reason_governance(value: &mut Value, market: &str) {
    let reasons: Vec<(String, String)> = value["blank_reasons"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| Some((pair[0].as_str()?.to_string(), pair[1].as_str()?.to_string())))
        .collect();
    if let Some(map) = value.as_object_mut() {
        if let Some(rows) = map.get_mut("insider_trades") {
            reason_each(rows, |row, key| insider_reason(row, key, market));
        }
        if let Some(rows) = map.get_mut("major_holders") {
            reason_holders(rows, market);
        }
        if let Some(rows) = map.get_mut("treasury_events") {
            reason_each(rows, treasury_reason);
        }
        if let Some(rows) = map.get_mut("dilution_events") {
            reason_each(rows, dilution_reason);
        }
        if let Some(rows) = map.get_mut("repurchase_periods") {
            reason_each(rows, repurchase_reason);
        }
        if let Some(rows) = map.get_mut("dilution_proxies") {
            reason_each(rows, |_, key| match key {
                "antidilutive_excluded_shares" => blank::unjudgeable(
                    "SEC companyfacts 에 이 기간 반희석 제외 주식수 사실 없음",
                    "SEC companyfacts",
                    "사실 없음",
                ),
                _ => unexplained("SEC 희석 대리 행", key),
            });
        }
    }
    reason_row(value, |_, key| {
        match reasons.iter().find(|(axis, _)| axis == key) {
            Some((_, why)) => json!(format!("지배구조 생산자 사유 — {why}")),
            None => unexplained("분석 정본 governance", key),
        }
    });
}

/// Why an insider-trade cell is blank (`InsiderTrade`): KR OpenDART `elestock` rows keep the SEC
/// Form 4 cells empty, US Form 4 rows the OpenDART ones; `major_shareholder` of a Form 4 row is
/// set only for a ten-percent owner (`sec_form4`).
fn insider_reason(_row: &Map<String, Value>, key: &str, market: &str) -> Value {
    let form4 = matches!(
        key,
        "transaction_date"
            | "transaction_code"
            | "transaction_price"
            | "security_title"
            | "ownership_nature"
            | "derivative"
    );
    match key {
        _ if form4 && market != "US" => {
            blank::not_applicable("SEC Form 4 거래 칸 — 국장 OpenDART elestock 행에는 없음")
        }
        "registration" | "ownership_pct" | "ownership_change_pct" if market == "US" => {
            blank::not_applicable(
                "OpenDART elestock 칸(등기 여부·소유비율·비율 증감) — SEC Form 4 에 없음",
            )
        }
        "major_shareholder" if market == "US" => blank::not_applicable(
            "Form 4 보고자가 10% 이상 소유자로 표시되지 않음(isTenPercentOwner 아님)",
        ),
        _ if market == "US" => {
            blank::unjudgeable("SEC Form 4 원문에 이 칸 없음", "SEC Form 4", "칸 없음")
        }
        _ => blank::unjudgeable(
            "원문 elestock 칸이 '-'·빈 값 — 파서가 비움",
            "OpenDART elestock",
            "빈 값",
        ),
    }
}

/// [`holder_reason`] over each major-holder row (`governance.major_holders`, the relations tab
/// too).
fn reason_holders(rows: &mut Value, market: &str) {
    reason_each(rows, |row, key| holder_reason(row, key, market));
}

/// Why a major-holder cell is blank (`MajorHolderChange`): KR OpenDART `majorstock` rows keep the
/// SEC Schedule 13D/G cells empty, US rows the OpenDART change/contract/reason cells; an original
/// (not amended) Schedule 13D/G has no previous accession.
fn holder_reason(row: &Map<String, Value>, key: &str, market: &str) -> Value {
    let sec = matches!(
        key,
        "event_date"
            | "issuer_cik"
            | "cusip"
            | "security_title"
            | "previous_accession"
            | "rule"
            | "sole_voting_power"
            | "shared_voting_power"
            | "sole_dispositive_power"
            | "shared_dispositive_power"
    );
    let dart = matches!(
        key,
        "shares_change" | "holding_pct_change" | "contract_shares" | "contract_pct" | "reason"
    );
    let amended = row
        .get("report_type")
        .and_then(Value::as_str)
        .is_some_and(|kind| kind.ends_with("/A"));
    match key {
        _ if sec && market != "US" => {
            blank::not_applicable("SEC Schedule 13D/G 칸 — 국장 OpenDART majorstock 행에는 없음")
        }
        _ if dart && market == "US" => blank::not_applicable(
            "OpenDART majorstock 칸(증감·계약·변동 사유) — SEC Schedule 13D/G 에 없음",
        ),
        "previous_accession" if amended => blank::unjudgeable(
            "정정 보고(/A)인데 원문에 이전 접수번호(previousAccessionNumber) 칸 없음",
            "SEC Schedule 13D/G",
            "칸 없음",
        ),
        "previous_accession" => blank::not_applicable(
            "최초 보고(정정 아님) — 이전 접수번호(previousAccessionNumber) 없음",
        ),
        _ if market == "US" => blank::unjudgeable(
            "SEC Schedule 13D/G 원문에 이 칸 없음",
            "SEC Schedule 13D/G",
            "칸 없음",
        ),
        _ => blank::unjudgeable(
            "원문 majorstock 칸이 '-'·빈 값 — 파서가 비움",
            "OpenDART majorstock",
            "빈 값",
        ),
    }
}

/// Why a treasury-stock decision cell is blank (`TreasuryEvent`, OpenDART
/// `tsstkAqDecsn`/`tsstkDpDecsn`): the decision's own cell is '-' or empty (a decision for
/// common shares only leaves the preferred quantity '-').
fn treasury_reason(_row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "preferred_shares" | "common_shares" => blank::not_applicable(
            "결정 원문의 이 주식 종류 수량 칸이 '-'·빈 값 — 이 결정에 그 수량 없음",
        ),
        "method" => blank::unjudgeable(
            "결정 원문의 취득·처분 방법 칸(처분은 장내·시간외·장외·기타 수량 열)이 모두 비어 있음",
            "OpenDART 자기주식 결정",
            "빈 값",
        ),
        _ => blank::unjudgeable(
            "결정 원문의 칸이 '-'·빈 값 — 파서가 비움",
            "OpenDART 자기주식 결정",
            "빈 값",
        ),
    }
}

/// Why a dilution decision cell is blank (`DilutionEvent`): a rights offering's response has no
/// issue price, a floor price exists only beside a refixing clause, any other cell is the
/// decision's own '-' or empty.
fn dilution_reason(row: &Map<String, Value>, key: &str) -> Value {
    let kind = row.get("kind").and_then(Value::as_str).unwrap_or_default();
    match key {
        "conversion_price" if kind == "RIGHTS_OFFERING" => blank::not_applicable(
            "유상증자 결정 응답에는 발행가액 칸이 없음 — 전환·행사가액은 CB·BW 만",
        ),
        "refix_floor_price" if row.get("refix").and_then(Value::as_bool) != Some(true) => {
            blank::not_applicable("리픽싱 조항 없음 — 전환가액 하향 최저 한도 없음")
        }
        _ => blank::unjudgeable(
            "결정 원문의 칸이 '-'·빈 값 — 파서가 비움",
            "OpenDART 주요사항보고",
            "빈 값",
        ),
    }
}

/// Why a repurchase period cell is blank (`RepurchasePeriod`, `sec_edgar_client`): the period
/// carries the amount fact or the shares fact the companyfacts hold for it, each with its tag.
fn repurchase_reason(_row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "amount" | "amount_tag" => blank::unjudgeable(
            "SEC companyfacts 에 이 기간 자사주 매입 금액(PaymentsForRepurchaseOfCommonStock) 사실 없음 — 주식수만",
            "SEC companyfacts",
            "사실 없음",
        ),
        "shares" | "shares_tag" => blank::unjudgeable(
            "SEC companyfacts 에 이 기간 자사주 매입 주식수(StockRepurchasedAndRetiredDuringPeriodShares) 사실 없음 — 금액만",
            "SEC companyfacts",
            "사실 없음",
        ),
        _ => unexplained("SEC 자사주 매입 행", key),
    }
}

/// Why a `short_interest` cell is blank (`ShortInterestSnapshot`): KRX rows carry the ratio from
/// the source, so the cross-source denominator and change basis exist only for the US
/// (FINRA balance ÷ SEC shares); a change needs at least two published balances.
fn short_interest_reason(_row: &Map<String, Value>, key: &str, market: &str) -> Value {
    match key {
        "ratio_denominator_qty"
        | "ratio_denominator_date"
        | "ratio_denominator_basis"
        | "change_basis"
            if market != "US" =>
        {
            blank::not_applicable(
                "KRX 잔고는 비율을 원천이 직접 줌 — 교차 원천 분모·변화 기준 칸은 미장(FINRA ÷ SEC)만",
            )
        }
        "ratio_denominator_qty" | "ratio_denominator_date" | "ratio_denominator_basis" => {
            blank::unjudgeable(
                "SEC 주식수 분모 없음 — 분모 수량·기준일·기준 칸 비움",
                "SEC companyfacts 주식수",
                "값 없음",
            )
        }
        "rel_change_pct" | "change_basis" => blank::unjudgeable(
            "비교할 이전 공표 잔고가 없거나(2회 미만) 변화율이 유한수가 아님 — 변화율 산출 안 함",
            "공매도 잔고 이력",
            "표본 부족",
        ),
        "balance_qty" => blank::unjudgeable(
            "원천이 잔고 수량을 주지 않음 — 비율만",
            "공매도 잔고 원천",
            "값 없음",
        ),
        _ => unexplained("분석 정본 short_interest", key),
    }
}

/// Why a `short_flow` cell is blank (`ShortFlowSeries`): the US rows are FINRA RegSHO daily
/// volumes (no prices, values or accumulation); KR rows are the KIS short-sale and loan answers.
fn reason_short_flow(value: &mut Value, market: &str) {
    if let Some(rows) = value.get_mut("sale_rows") {
        reason_each(rows, |_, _| {
            if market == "US" {
                blank::not_applicable(
                    "FINRA RegSHO 일별 파일은 수량(공매도·전체 거래량)만 — 가격·금액·누적 칸 없음",
                )
            } else {
                blank::unjudgeable(
                    "KIS 공매도 일별 응답에 이 값 없음",
                    "KIS 공매도 일별",
                    "값 없음",
                )
            }
        });
    }
    if let Some(rows) = value.get_mut("loan_rows") {
        reason_each(rows, |_, _| {
            blank::unjudgeable("KIS 대차거래 응답에 이 값 없음", "KIS 대차거래", "값 없음")
        });
    }
}

/// Why a `supply_snapshot` cell is blank (`SupplySnapshot`): KIS gave one of the two net values
/// (the contract requires at least one).
fn supply_reason(_row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "foreign_net_buy" | "institution_net_buy" => blank::unjudgeable(
            "KIS 수급 응답에 이 투자자 값 없음 — 다른 쪽 순매수만 옴",
            "KIS 투자자 수급",
            "값 없음",
        ),
        _ => unexplained("분석 정본 supply_snapshot", key),
    }
}

/// Why an `upcoming_earnings` cell is blank (`UpcomingEarningsEvent`): the calendar row gives no
/// session marker (bmo · amc · dmh) or no estimate.
fn earnings_reason(_row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "hour" => blank::unjudgeable(
            "실적 일정에 발표 시각 구분(bmo·amc·dmh) 없음",
            "실적 일정",
            "값 없음",
        ),
        "eps_estimate" | "revenue_estimate" => {
            blank::unjudgeable("실적 일정에 이 추정치 없음", "실적 일정", "값 없음")
        }
        _ => unexplained("분석 정본 upcoming_earnings", key),
    }
}

/// Why a `piotroski` cell is blank (`PiotroskiSnapshot`): a row stored before the prior year's
/// revision was recorded.
fn piotroski_reason(_row: &Map<String, Value>, key: &str) -> Value {
    match key {
        "prior_fundamentals_revision" => blank::unjudgeable(
            "구 저장본 — 직전 연도 재무 판본 표기 전",
            "분석 정본 piotroski",
            "키 없음",
        ),
        _ => unexplained("분석 정본 piotroski", key),
    }
}

/// Why an investor-flow row cell is blank (`InvestorFlowRow`: a missing figure is never 0): a
/// series without the institution decomposition (`decomposed` false, the `FHKST01010900`
/// fallback) has only the foreign · institution · individual groups.
fn flow_row_reason(key: &str, decomposed: bool) -> Value {
    let split = [
        "foreign_registered",
        "foreign_unregistered",
        "securities",
        "investment_trust",
        "private_fund",
        "bank",
        "insurance",
        "merchant_bank",
        "pension",
        "other_corporation",
        "other_financial",
    ]
    .iter()
    .any(|group| key.starts_with(group));
    if split && !decomposed {
        blank::not_applicable("기관 분해 없는 폴백 수급(FHKST01010900) — 외국인·기관·개인 3분류만")
    } else {
        blank::unjudgeable(
            "KIS 일별 수급 행에 이 투자자 값 없음 — 결측을 0 으로 채우지 않음",
            "KIS 투자자별 매매동향",
            "값 없음",
        )
    }
}

/// [`flow_row_reason`] over the rows of a stored `investor_flow` series.
fn reason_investor_series(value: &mut Value) {
    let decomposed = value["decomposed"].as_bool().unwrap_or(false);
    if let Some(rows) = value.get_mut("rows") {
        reason_each(rows, |_, key| flow_row_reason(key, decomposed));
    }
}

/// Why a cell of the KR intraday estimate (`investor_flow.v1` `intraday_estimate`, the
/// `investor_flow.py` job over KIS `HHPTJ04160200`) is blank: a slot holds what brokers had
/// entered by then — foreigners at 09:30·11:20·13:20·14:30, institutions at
/// 10:00·11:20·13:20·14:30.
fn reason_estimate(estimate: &mut Value) {
    if let Some(rows) = estimate.get_mut("rows") {
        reason_each(rows, |_, key| match key {
            "institution_qty" => blank::not_ready(
                "KIS 가집계 행에 기관 추정 수량 없음 — 기관 입력(10:00·11:20·13:20·14:30) 전이거나 입력 안 됨",
                None,
                None,
                "",
            ),
            "foreign_qty" => blank::not_ready(
                "KIS 가집계 행에 외국인 추정 수량 없음 — 외국인 입력(09:30·11:20·13:20·14:30) 전이거나 입력 안 됨",
                None,
                None,
                "",
            ),
            _ => unexplained("KIS 장중 가집계 행", key),
        });
    }
    reason_row(estimate, |_, key| {
        unexplained("investor_flow.v1 장중 가집계", key)
    });
}

/// The Korean name of an identity cell, for the reasons.
/// Why an identity cell is blank (`CompanyIdentity`): the KR identity is the DART company profile
/// (`build_dart_identity_load`) with the KIS sector and the market cap, and names no industry; the
/// US identity is the NASDAQ directory and screener (`produce_us_company_analysis`), with none of
/// the DART profile cells; a URL that is not https is not carried ([`https`]).
pub(crate) fn identity_reason(raw: Option<&Map<String, Value>>, market: &str, key: &str) -> Value {
    let written = raw
        .and_then(|identity| identity.get(key))
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty());
    let dart = matches!(
        key,
        "corp_code"
            | "industry_code"
            | "ceo_name"
            | "address"
            | "established_date"
            | "fiscal_month"
            | "homepage_url"
            | "ir_url"
    );
    match key {
        "homepage_url" | "ir_url" if written.is_some() => blank::unjudgeable(
            format!(
                "https 아닌 주소는 싣지 않음 — 원문 {}",
                written.unwrap_or_default()
            ),
            "분석 정본 identity",
            "https 아님",
        ),
        _ if dart && market == "US" => blank::not_applicable(
            "미장 신원은 NASDAQ 심볼 디렉터리·스크리너 — DART 기업개황 칸은 국장만",
        ),
        "market_cap_krw" if market == "US" => {
            blank::not_applicable("미장 시가총액은 달러 칸(market_cap_usd)")
        }
        "market_cap_usd" if market != "US" => {
            blank::not_applicable("국장 시가총액은 원화 칸(market_cap_krw)")
        }
        "industry" if market != "US" => blank::unjudgeable(
            "국장 생산자는 업종명을 싣지 않음(빠진 능력 industry) — 섹터(KIS 업종 분류)와 DART 업종코드(industry_code)만",
            "국장 업종명 원천",
            "생산자에 원천 없음",
        ),
        "sector" | "industry" | "market_cap_usd" if market == "US" => blank::unjudgeable(
            "NASDAQ 스크리너에 이 종목 값 없음",
            "NASDAQ 스크리너",
            "행·값 없음",
        ),
        "corp_class" if market == "US" => blank::unjudgeable(
            "NASDAQ 심볼 디렉터리에 상장 거래소 없음",
            "NASDAQ 심볼 디렉터리",
            "값 없음",
        ),
        "sector" => blank::unjudgeable(
            "KIS 업종 분류에 이 종목 섹터 없음",
            "KIS 업종 분류",
            "행·값 없음",
        ),
        "market_cap_krw" => blank::unjudgeable(
            "시가총액 원천(KIS 일봉 hts_avls · 후보 pin)에 값 없음",
            "KIS 일봉 시가총액",
            "값 없음",
        ),
        _ if dart || key == "corp_class" => blank::unjudgeable(
            "DART 기업개황에 이 칸 값 없음",
            "OpenDART 기업개황",
            "값 없음",
        ),
        _ => unexplained("분석 정본 identity", key),
    }
}

/// The empty valuation of a deep analysis served without stage 1 ([`layered`], [`Doc::block`]).
const VALUATION_STAGE1_MISSING_WHY: &str = "1단 전 종목 분석에 이 종목이 없어 밸류에이션 수치 없음 — 밸류에이션은 1단만 내고 심층 문서의 값은 쓰지 않음(1단이 없는 까닭은 analysis.stage1)";

/// Why `analysis.stage1` is blank ([`stage1_layer`]): the market has no stage-1 snapshot yet,
/// the snapshot does not hold the instrument, or its lake cannot be read now.
fn stage1_reason(layered: bool, file: Option<&SourceFile>) -> Value {
    let why = file.and_then(|f| f.blank_reason.clone());
    match file {
        None => blank::not_ready(
            "1단 전 종목 분석(analysis_universe)이 이 시장에 아직 없음 — 저장된 심층 분석만",
            None,
            None,
            "",
        ),
        Some(f) if matches!(f.status, SourceStatus::Unreadable) => {
            let message = why.unwrap_or_else(|| "1단 전 종목 분석을 지금 읽을 수 없음".into());
            blank::error(message.clone(), "analysis_universe", &message, None)
        }
        Some(_) if !layered => blank::unjudgeable(
            why.unwrap_or_else(|| "1단 전 종목 분석에 이 종목 없음".into()),
            "analysis_universe",
            "종목 없음",
        ),
        Some(_) => blank::unjudgeable(
            "1단 층을 겹쳤으나 문서에 stage1 표지 없음",
            "analysis_universe",
            "표지 없음",
        ),
    }
}

/// Why a horizon score receipt is blank (`horizon_decision_scores.v1/.v2`,
/// `horizon_scoring.py` `build_horizon_decision_scores`): an axis without a score names the
/// evidence it misses (`axes.<a>.missing`); a horizon's score and grade exist only when `SCORED`
/// (a hard gate blocks it, an eligibility gate or the minimum coverage is not met, or the
/// analysis is newer than the decision); the receipt's decision cutoff, daily basis and
/// reprocessing receipt come from the analysis the scores were computed on.
pub(crate) fn reason_horizon(horizon: &mut Value) {
    if let Some(scores) = horizon.get_mut("scores").and_then(Value::as_object_mut) {
        for row in scores.values_mut() {
            if let Some(axes) = row.get_mut("axes").and_then(Value::as_object_mut) {
                for cell in axes.values_mut() {
                    reason_row(cell, axis_reason);
                }
            }
            reason_row(row, horizon_row_reason);
        }
    }
    if let Some(receipt) = horizon.get_mut("price_receipt") {
        reason_row(receipt, |_, _| {
            blank::unjudgeable(
                "가격 영수증에 이 칸 없음·형식 아님",
                "horizon 가격 영수증",
                "값 없음",
            )
        });
    }
    reason_row(horizon, |_, key| match key {
        "decision_cutoff" => {
            blank::not_applicable("판단 시각 없이 산출한 점수 — 기준은 분석 기준 시각(pit_cutoff)")
        }
        "daily_basis" => blank::unjudgeable(
            "점수에 쓴 분석의 시세 스냅샷에 완료 일봉 기준 영수증(daily_basis) 없음",
            "분석 정본 market_snapshot.daily_basis",
            "영수증 없음",
        ),
        "analysis_reprocessing" => {
            blank::not_applicable("재처리(소급 정정)로 만든 분석이 아님 — 재처리 영수증 없음")
        }
        "price_receipt" => blank::unjudgeable(
            "점수에 쓴 분석에 시세 스냅샷이 없어 가격 영수증 없음",
            "분석 정본 market_snapshot",
            "블록 없음",
        ),
        _ => unexplained("지평 점수 영수증", key),
    });
}

/// Why one horizon axis is blank: the producer names the evidence it misses (`_axis` `missing`).
fn axis_reason(row: &Map<String, Value>, key: &str) -> Value {
    let missing: Vec<&str> = row
        .get("missing")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    match key {
        "score" if !missing.is_empty() => blank::unjudgeable(
            format!("축 근거 없음 — 빠진 입력 {}", missing.join("·")),
            "지평 점수 축 입력",
            "근거 없음",
        ),
        "score" => blank::unjudgeable(
            "축 점수 없음 — 생산자가 빠진 입력을 적지 않음",
            "지평 점수 축 입력",
            "근거 없음",
        ),
        _ => unexplained("지평 점수 축", key),
    }
}

/// Why one horizon's score or grade is blank (`_finalize`): only a `SCORED` horizon has them.
fn horizon_row_reason(row: &Map<String, Value>, key: &str) -> Value {
    let list = |field: &str| -> String {
        row.get(field)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("·")
    };
    let number = |field: &str| {
        row.get(field)
            .and_then(Value::as_f64)
            .map_or_else(|| "기록 없음".to_string(), |v| v.to_string())
    };
    let status = row
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match (key, status) {
        ("score" | "grade", "BLOCKED") => blank::not_applicable(format!(
            "지평 차단(하드 게이트 {}) — 차단된 지평은 점수·등급을 내지 않음",
            list("hard_gates")
        )),
        ("score" | "grade", "FUTURE_DATA_BLOCKED") => blank::unjudgeable(
            "분석 기준 시각이 판단 시각 뒤(FUTURE_DATA_BLOCKED) — 점수·등급 없음",
            "분석 정본 pit_cutoff",
            "판단 시각 이후",
        ),
        ("score" | "grade", "INSUFFICIENT_DATA") if !list("eligibility_gates").is_empty() => {
            blank::unjudgeable(
                format!(
                    "자격 조건 미충족({}) — 점수·등급 없음",
                    list("eligibility_gates")
                ),
                "지평 자격 조건",
                "미충족",
            )
        }
        ("score" | "grade", "INSUFFICIENT_DATA") => blank::unjudgeable(
            format!(
                "근거 충족률 {} < 최소 {} — 점수·등급 없음",
                number("coverage"),
                number("minimum_coverage")
            ),
            "지평 점수 축 근거",
            "충족률 부족",
        ),
        ("score" | "grade", _) => blank::unjudgeable(
            format!("지평 상태 {status} — 점수·등급 없음"),
            "지평 점수",
            "값 없음",
        ),
        _ => unexplained("지평 점수", key),
    }
}

/// Why a metric evaluation cell is blank (`metric_evaluations.v1`, `metric_evaluations.py`): a
/// price or valuation metric has no fiscal period; a comparison is `NOT_READY` with the
/// producer's reason (the sample short of its minimum, the metric without a value or history);
/// a own-history comparison has no peer group; a metric whose direction rule is `NONE` has no
/// verdict.
pub(crate) fn reason_metric_evaluations(block: &mut Value) {
    let Some(metrics) = block.get_mut("metrics").and_then(Value::as_array_mut) else {
        return;
    };
    for metric in metrics {
        let name = metric["metric"].as_str().unwrap_or_default().to_string();
        let direction = metric["direction"].as_str().unwrap_or_default().to_string();
        for part in ["sector", "self_history"] {
            if let Some(cell) = metric.get_mut(part).filter(|cell| cell.is_object()) {
                reason_row(cell, |view, key| {
                    comparison_reason(part, &direction, view, key)
                });
            }
        }
        reason_row(metric, |view, key| {
            let why = view
                .get("blank_reason")
                .and_then(Value::as_str)
                .filter(|why| !why.is_empty());
            match key {
                "period"
                    if matches!(
                        name.as_str(),
                        "per"
                            | "pbr"
                            | "drawdown_from_close_pct"
                            | "market_cap"
                            | "realized_vol_annual_pct"
                    ) =>
                {
                    blank::not_applicable(
                        "가격·밸류에이션 시점 지표 — 회계 기간 없음(기준은 as_of)",
                    )
                }
                "period" | "value" | "as_of" => blank::unjudgeable(
                    why.unwrap_or("지표 관측에 이 값 없음"),
                    "분석 정본 지표 관측",
                    "값 없음",
                ),
                _ => unexplained("지표 판정", key),
            }
        });
    }
}

/// Why a cell of one metric comparison (`sector` or `self_history`) is blank.
fn comparison_reason(part: &str, direction: &str, row: &Map<String, Value>, key: &str) -> Value {
    let ready = row.get("status").and_then(Value::as_str) == Some("READY");
    let why = row
        .get("blank_reason")
        .and_then(Value::as_str)
        .filter(|why| !why.is_empty());
    let sample = row.get("sample").and_then(Value::as_u64);
    let need = row.get("min_sample").and_then(Value::as_u64);
    let peer_only = matches!(
        key,
        "group_basis" | "group" | "rank_high" | "median" | "peer_as_of_min" | "peer_as_of_max"
    );
    match key {
        _ if part == "self_history" && peer_only => blank::not_applicable(
            "자기 연간 이력 비교 — 동료 비교 칸(묶음·순위·중앙값·동료 시각) 아님",
        ),
        "verdict" if ready && direction == "NONE" => {
            blank::not_applicable("방향 규칙 NONE(좋고 나쁨 없는 값) — 판정 없음")
        }
        "peer_as_of_min" | "peer_as_of_max" if ready => blank::unjudgeable(
            "동료 정본에 기준 시각(pit_cutoff) 없음",
            "동료 분석 정본",
            "시각 없음",
        ),
        "group" if part == "sector" => blank::unjudgeable(
            "섹터 없음 — 기업 정보에 섹터 칸 없음",
            "분석 정본 identity.sector",
            "값 없음",
        ),
        _ if !ready => match (sample, need) {
            (Some(have), Some(need)) if have < need => blank::not_ready(
                why.map_or_else(|| format!("표본 {have}개 — 최소 {need}개"), str::to_string),
                Some(have),
                Some(need),
                if part == "sector" {
                    "종목"
                } else {
                    "연간 값"
                },
            ),
            _ => blank::unjudgeable(
                why.unwrap_or("비교 전제(값·표본)가 없어 비교하지 않음"),
                "지표 비교 입력",
                "미충족",
            ),
        },
        _ => unexplained("지표 비교", key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disclosure's tone is the runner's kernel on what it reads (정민님 10-19 변경 4): a DART
    /// title as written, an SEC filing as its form and items (the analysis' US title is a display
    /// line the 8-K reader does not parse).
    #[test]
    fn a_disclosure_tone_is_the_kernel_on_the_title_or_the_8k_items() {
        let kr = Instrument {
            market: "KR",
            symbol: "005930".into(),
        };
        let us = Instrument {
            market: "US",
            symbol: "AAPL".into(),
        };
        let row = |v: Value| v.as_object().cloned().expect("row");
        let dart = row(json!({"title": "유상증자결정(제3자배정)"}));
        let none = BTreeMap::new();
        assert_eq!(
            kernel_text(&dart, &kr, &none).as_deref(),
            Some("유상증자결정(제3자배정)")
        );
        let sec = row(json!({
            "title": "8-K · 1.01 중요 계약 체결 · 9.01 재무제표·첨부자료",
            "form_type": "8-K",
            "filing_items": ["1.01", "9.01"],
        }));
        assert_eq!(
            kernel_text(&sec, &us, &none).as_deref(),
            Some("8-K:1.01,9.01")
        );
        let tone_of = |r: &Map<String, Value>, inst: &Instrument| {
            kernel_tone(&kernel_reading(&kernel_text(r, inst, &none).expect("text")))
                .map(stock_analysis::news_tone::Tone::code)
        };
        assert_eq!(tone_of(&dart, &kr), Some("BAD"));
        // An 8-K 1.01 is recorded, no positive (2026-10-29): 중립.
        assert_eq!(tone_of(&sec, &us), Some("NEUTRAL"));
        let bankrupt = row(json!({"form_type": "8-K", "filing_items": ["1.03"]}));
        assert_eq!(tone_of(&bankrupt, &us), Some("BAD"));
        let offering = row(json!({"form_type": "424B5"}));
        assert_eq!(tone_of(&offering, &us), Some("BAD"));
        let annual = row(json!({"form_type": "10-K"}));
        assert_eq!(tone_of(&annual, &us), Some("NEUTRAL"));
        assert_eq!(kernel_tone(&Value::Null), None);
    }

    /// O-30c: an 8-K whose text the poll read is the runner's own title with the reading (by its
    /// accession, `refdata::sec_reading_titles`): LXP's closing 8-K reads as the cash-out it is —
    /// with the cash a share when the poll read one — and a cash merger's 1.01 states its figure;
    /// a KR row and an 8-K the lake has no reading of read as before.
    #[test]
    fn an_8k_the_poll_read_reads_as_the_runners_title_with_its_cash() {
        let us = Instrument {
            market: "US",
            symbol: "LXP".into(),
        };
        let row = |v: Value| v.as_object().cloned().expect("row");
        let closing = row(json!({
            "receipt_no": "0001104659-26-121376",
            "form_type": "8-K",
            "filing_items": ["2.01", "3.01", "3.03", "5.01"],
        }));
        let agreement = row(json!({
            "receipt_no": "0001104659-26-070001",
            "form_type": "8-K",
            "filing_items": ["1.01", "9.01"],
        }));
        let mut sec = BTreeMap::new();
        sec.insert(
            "0001104659-26-121376".to_owned(),
            "8-K:2.01,3.01,3.03,5.01 [3.01:DELISTING_CASH_OUT]".to_owned(),
        );
        sec.insert(
            "0001104659-26-070001".to_owned(),
            "8-K:1.01,9.01 [1.01:MERGER_CASH@61.20]".to_owned(),
        );
        let read = kernel_reading(&kernel_text(&closing, &us, &sec).expect("text"));
        assert_eq!(read["category"], "delisting_merger");
        assert!(
            read.get("cash_per_share").is_none(),
            "LXP's stored reading has no figure"
        );
        let read = kernel_reading(&kernel_text(&agreement, &us, &sec).expect("text"));
        assert_eq!(read["category"], "material_agreement");
        assert_eq!(read["cash_merger"], true);
        assert_eq!(read["cash_per_share"], "61.20");
        let priced = kernel_reading("8-K:2.01,3.01 [3.01:DELISTING_CASH_OUT@61.20]");
        assert_eq!(priced["category"], "corporate_action_cash_out");
        assert_eq!(priced["cash_per_share"], "61.20");
        // No reading in the lake: the form and items, as before.
        assert_eq!(
            kernel_text(&closing, &us, &BTreeMap::new()).as_deref(),
            Some("8-K:2.01,3.01,3.03,5.01")
        );
        let kr = Instrument {
            market: "KR",
            symbol: "005930".into(),
        };
        let dart = row(json!({"title": "유상증자결정", "receipt_no": "0001104659-26-121376"}));
        assert_eq!(
            kernel_text(&dart, &kr, &sec).as_deref(),
            Some("유상증자결정")
        );
    }

    /// The disclosure counts are the news verdict's recent days (through `window_end`), by tone;
    /// a filing without a date or a tone is counted apart, and no window is no counts with a cause.
    #[test]
    fn disclosure_counts_share_the_news_recent_window() {
        let items = vec![
            json!({"date": "2026-10-16", "tone": "GOOD"}),
            json!({"date": "2026-10-15", "tone": "BAD"}),
            json!({"date": "2026-10-14", "tone": "NEUTRAL"}),
            json!({"date": "2026-10-13", "tone": "BAD"}),
            json!({"date": "2026-10-16", "tone": null}),
            json!({"date": null, "tone": "GOOD"}),
        ];
        let activity =
            json!({"value": {"window_end": "2026-10-16", "recent_days": 3}, "blank_reason": null});
        let c = disclosure_tone_counts(&items, &activity);
        assert_eq!(c["window_start"], "2026-10-14");
        assert_eq!(c["window_end"], "2026-10-16");
        assert_eq!(
            [
                &c["good"],
                &c["bad"],
                &c["neutral"],
                &c["unread"],
                &c["undated"]
            ],
            [&json!(1), &json!(1), &json!(1), &json!(1), &json!(1)]
        );
        assert!(c["blank_reason"].is_null());
        let none = disclosure_tone_counts(
            &items,
            &json!({"value": null, "blank_reason": "NOT_IN_COVERAGE"}),
        );
        assert!(none["good"].is_null());
        assert!(
            none["blank_reason"]
                .as_str()
                .is_some_and(|w| w.contains("NOT_IN_COVERAGE"))
        );
    }

    /// The KR news view's listed-name dictionary: a lake without `instrument_reference` KR is an
    /// empty dictionary (the view then states the rule's fallback mode), and the same committed
    /// partitions are read once per process.
    #[test]
    fn kr_listed_names_are_read_once_per_committed_partitions() {
        let lake = std::env::temp_dir().join(format!(
            "stock-host-kr-listed-names-{}-none",
            std::process::id()
        ));
        let now_ns = 1_792_000_000_000_000_000;
        let first = kr_listed_names(&lake, now_ns).expect("an absent lake reads as no partition");
        assert!(first.is_empty());
        let second = kr_listed_names(&lake, now_ns).expect("held");
        assert!(std::sync::Arc::ptr_eq(&first, &second));
    }
}
