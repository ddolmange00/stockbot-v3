//! `ui.macro_panel.v1` — the desk's macro panel (`plan/impl/DESK-1018.md` §3.5, contract C5):
//! rates, the dollar and currencies, volatility, crude oil, the sector ETFs and the KR industry
//! indexes, each cell a value with its change from the previous point, a twenty-session mini line,
//! its source, as-of and cadence, and this reader's age verdict. A materialized model beside
//! `ui.market_context.v1`, built every tick from the same readers — never a second reader of the
//! same lake rows:
//!
//! | section | cells | read from |
//! |---|---|---|
//! | `RATES` | KR 국고 3·10년 · 회사채 AA-·BBB- 3년 (ECOS `817Y002`) · US 2·10년 and the 2–10 spread, the Treasury curve's 13 tenors (`curve`) | features `MKT:KR` `kr_rate_*` · `MKT:US` `us_rate_ust_*` ([`LakeFeatures::macro_points`]) |
//! | `FX` | USD/KRW (KIS `FHKST03030100` `FX@KRW`) · Fed H.10 dollar indices broad · AFE · EME and EUR · JPY · CNY · KRW | `kr_fx_fx_krw_*` · `us_macro_usd_*` · `us_macro_fx_*` |
//! | `VOLATILITY` | VIX (KIS overseas index `VIX`) · VKOSPI (KIS 업종 일별 `0503`) · K200 option put/call volume ratio (KRX) | `us_idx_vix_*` · `kr_mkt_vkospi` · `kr_opt_k200_put_call` |
//! | `COMMODITIES` | WTI · Brent spot (EIA) | `us_macro_wti` · `us_macro_brent` |
//! | `SECTOR_ETF` | QQQ + the eleven sector SPDRs (`us_reference_etfs.v1.json`) · the KR TIGER 200 sector ETFs (`config/kr_sector_etfs.json`) | the lake's completed `D1` closes the atlas tree read ([`AtlasIndex`] `tree.series`, [`usable_closes`]) · today's change from the map sweep ([`intraday::stock_reading`]) |
//! | `KR_SECTOR` | the KIS industry indexes of the atlas KR sectors (`kr_sector_indexes.v1.json`, `KRIDX<code>` lanes) | the same `D1` closes · today's change from the map sweep ([`intraday::index_reading`]) |
//! | `k200_options` (a block beside the sections) | the KOSPI200 monthly option chain of the newest KRX session: put/call of volume and of open interest, per contract month the at-the-money IV pair and the largest open-interest strike per side, the chain table around the money for the index popover (P-08), "한국거래소 통계정보" | `options_chain.v1` `source_id = krx_open_api` ([`super::options_chain`]) |
//!
//! # Numbers (display facts of the served points — no score, no verdict)
//!
//! * `change` = the latest value − the point before it (in the cell's unit; `%p` for a rate);
//!   `change_pct` = the same change over the previous value, for a cell that is not a rate or a
//!   ratio. The 2–10 spread = 10y − 2y of the **same** day, only when both tenors have it.
//! * `points` = the last [`MINI_POINTS`] served points, oldest first, `[market-local date, value]`.
//!
//! # Age (this reader's rule, never a second one)
//!
//! A feature cell is judged by `ui.market_context.v1`'s own rule ([`LakeFeatures::daily_age`]):
//! KR daily closes the last session before today, the Fed H.10 and EIA families `us_weekly` (twelve
//! days), the other US values the 36-hour `age` rule. A `D1` lane cell is stale when its newest
//! close is older than its market's benchmark lane's newest close (`KOSPI`, `SPY` — the registry
//! the atlas reads): the same job family writes both, so a lane behind the benchmark is a lane its
//! job did not refresh. Today's change is the sweep's status (`LIVE`, `STALE`, `CLOSED`,
//! `NOT_READY`, [`intraday::status`]).
//!
//! # What is not on the screen (`omitted`)
//!
//! An item without an allowed source leaves the screen and is listed with its reason, never a
//! blank pretending to be a value (2026-10-18 terms check,
//! `docs/research/2026-10-18-source-terms-addendum.md`): Cboe's VIX term structure, VVIX, OVX and
//! GVZ (Cboe's terms forbid storing its data — `LATEST_OMITTED`), copper and bitcoin (no allowed
//! free source), gold (paid only), the CNN fear-greed index (terms), SOX (no KIS code checked) and
//! any declared `D1` lane the lake holds no row of where no collector writes it (the KR TIGER ETFs:
//! the KR daily job reads KRX's stock boards only). US equity options have no allowed source either
//! (paid only — owner 2026-10-18: no column at all), so they are not even listed here.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;

use super::atlas::AtlasIndex;
use super::atlas::intraday::{self, SweepSnapshot};
use super::atlas::lake::{date_text, usable_closes};
use super::blank;
use super::envelope::SourceFile;
use super::market_context::{LATEST_OMITTED, LakeFeatures, MacroPoint};
use super::models::ModelOutput;
use super::options_chain::{ExpiryCalendar, K200Options};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::py::rfc3339_micros;

/// `ui.macro_panel.v1`.
pub const MACRO_PANEL: &str = "ui.macro_panel.v1";
/// Points of a cell's mini line.
pub const MINI_POINTS: usize = 20;
/// How often the declared lists are read again (µs).
const LISTS_EVERY_US: i64 = 60_000_000;

/// The declared US reference ETFs (QQQ + the sector SPDRs), repository-relative.
pub const US_ETFS_REL: &str = "python/stockbot_io/universe/us_reference_etfs.v1.json";
/// The declared KR sector ETFs (TIGER 200 sector family), repository-relative.
pub const KR_ETFS_REL: &str = "config/kr_sector_etfs.json";
/// The declared KR industry index lanes (`KRIDX<code>`), repository-relative.
pub const KR_INDEXES_REL: &str = "python/stockbot_io/universe/kr_sector_indexes.v1.json";

/// The age rule of a `D1` lane cell.
pub const LANE_RULE: &str = "behind_benchmark_lane";

/// One declared feature cell.
struct Feature {
    id: &'static str,
    market: MarketId,
    section: &'static str,
    source: &'static str,
    cadence: &'static str,
    unit: &'static str,
}

const fn feature(
    id: &'static str,
    market: MarketId,
    section: &'static str,
    source: &'static str,
    cadence: &'static str,
    unit: &'static str,
) -> Feature {
    Feature {
        id,
        market,
        section,
        source,
        cadence,
        unit,
    }
}

const KR: MarketId = MarketId::Kr;
const US: MarketId = MarketId::Us;

/// The feature cells, section by section, in display order (2y, 10y and the spread are the
/// `RATES` cells of the curve; the whole curve is `curve`).
const FEATURES: [Feature; 19] = [
    feature("kr_rate_ktb_3y", KR, "RATES", "BOK_ECOS", "DAILY", "PCT"),
    feature("kr_rate_ktb_10y", KR, "RATES", "BOK_ECOS", "DAILY", "PCT"),
    feature(
        "kr_rate_corp_aa_3y",
        KR,
        "RATES",
        "BOK_ECOS",
        "DAILY",
        "PCT",
    ),
    feature(
        "kr_rate_corp_bbb_3y",
        KR,
        "RATES",
        "BOK_ECOS",
        "DAILY",
        "PCT",
    ),
    feature("us_rate_ust_2y", US, "RATES", "US_TREASURY", "DAILY", "PCT"),
    feature(
        "us_rate_ust_10y",
        US,
        "RATES",
        "US_TREASURY",
        "DAILY",
        "PCT",
    ),
    feature(
        "kr_fx_fx_krw_ovrs_nmix_prpr",
        KR,
        "FX",
        "KIS_OVERSEAS_DAILY",
        "DAILY",
        "KRW_PER_USD",
    ),
    feature(
        "us_macro_usd_broad",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "INDEX",
    ),
    feature(
        "us_macro_usd_afe",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "INDEX",
    ),
    feature(
        "us_macro_usd_eme",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "INDEX",
    ),
    feature(
        "us_macro_fx_eur",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "USD_PER_EUR",
    ),
    feature(
        "us_macro_fx_jpy",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "JPY_PER_USD",
    ),
    feature(
        "us_macro_fx_cny",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "CNY_PER_USD",
    ),
    feature(
        "us_macro_fx_krw",
        US,
        "FX",
        "FED_H10",
        "WEEKLY_RELEASE",
        "KRW_PER_USD",
    ),
    feature(
        "us_idx_vix_ovrs_nmix_prpr",
        US,
        "VOLATILITY",
        "KIS_OVERSEAS_DAILY",
        "DAILY",
        "INDEX",
    ),
    feature(
        "kr_mkt_vkospi",
        KR,
        "VOLATILITY",
        "KIS_INDEX_DAILY",
        "DAILY",
        "INDEX",
    ),
    feature(
        "kr_opt_k200_put_call",
        KR,
        "VOLATILITY",
        "KRX_OPENAPI",
        "DAILY",
        "RATIO",
    ),
    feature(
        "us_macro_wti",
        US,
        "COMMODITIES",
        "EIA",
        "WEEKLY_RELEASE",
        "USD_PER_BBL",
    ),
    feature(
        "us_macro_brent",
        US,
        "COMMODITIES",
        "EIA",
        "WEEKLY_RELEASE",
        "USD_PER_BBL",
    ),
];

/// The Treasury curve: `(tenor in months, feature id)`, shortest first (`stock-filings`
/// `treasury::TENORS`).
const CURVE: [(u32, &str); 13] = [
    (1, "us_rate_ust_1m"),
    (2, "us_rate_ust_2m"),
    (3, "us_rate_ust_3m"),
    (4, "us_rate_ust_4m"),
    (6, "us_rate_ust_6m"),
    (12, "us_rate_ust_1y"),
    (24, "us_rate_ust_2y"),
    (36, "us_rate_ust_3y"),
    (60, "us_rate_ust_5y"),
    (84, "us_rate_ust_7y"),
    (120, "us_rate_ust_10y"),
    (240, "us_rate_ust_20y"),
    (360, "us_rate_ust_30y"),
];

/// The derived 2–10 spread cell's id.
pub const SPREAD_2_10: &str = "us_rate_ust_2s10s";

/// The summary line: the cells it reads, in order (the desk words each with the glossary).
const SUMMARY: [&str; 7] = [
    "us_rate_ust_10y",
    SPREAD_2_10,
    "us_macro_usd_broad",
    "kr_fx_fx_krw_ovrs_nmix_prpr",
    "us_idx_vix_ovrs_nmix_prpr",
    "kr_mkt_vkospi",
    "us_macro_wti",
];

/// Items left off the screen (module doc "What is not on the screen"): `(code, items, reason)`.
/// The Cboe and CNN sentences are `ui.market_context.v1`'s own (`LATEST_OMITTED`).
fn omitted_fixed() -> Vec<Value> {
    let said = |prefix: &str| {
        LATEST_OMITTED
            .iter()
            .find(|(p, ..)| *p == prefix)
            .map_or("", |(_, reason, _)| *reason)
    };
    vec![
        json!({
            "code": "DESK_MACRO_SOURCE_TERMS",
            "items": ["VIX9D", "VIX3M", "VIX6M", "VVIX", "OVX", "GVZ"],
            "reason": format!(
                "{} — VIX 기간구조·VVIX·OVX·GVZ 는 KIS 해외지수 마스터에 없어 대체 원천 없음(VIX 하나만 KIS 해외지수로 받음)",
                said("cboe_")
            ),
        }),
        json!({
            "code": "DESK_MACRO_SOURCE_TERMS",
            "items": ["CNN_FEAR_GREED"],
            "reason": said("us_mkt_fear_greed_cnn"),
        }),
        json!({
            "code": "DESK_MACRO_NO_FREE_SOURCE",
            "items": ["COPPER", "BTC"],
            "reason": "허용된 무료 원천 없음 — 구리 = IMF 약관 확인 못 함, 비트코인 = Coinbase 가 재사용 금지(FRED 경유도 FRED 약관이 저장 금지) · 수집하지 않음",
        }),
        json!({
            "code": "DESK_MACRO_PAID_SOURCE",
            "items": ["GOLD"],
            "reason": "유료 원천뿐 — LBMA 라이선스 · KIS 해외선물 CME 시세 = 유료 신청(정민님 2026-10-18 위임: 하지 않음)",
        }),
        json!({
            "code": "DESK_MACRO_CODE_UNVERIFIED",
            "items": ["SOX"],
            "reason": "필라델피아 반도체 지수 — KIS 해외지수 코드를 확인하지 않아 수집 계열(kis_observe overseas_index: .DJI·COMP·SPX·VIX)에 없음",
        }),
    ]
}

// ── the declared lists ───────────────────────────────────────────────────────

/// One declared `D1` lane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    /// The lake instrument id (`XLK`, `139260`, `KRIDX0005`).
    pub id: String,
    /// The name as declared.
    pub name: String,
    /// The KIS industry code the map sweep asks (KR indexes), the fund the sweep quotes (US
    /// SPDRs), or nothing (not swept).
    pub sweep: Option<String>,
}

/// One declared list file and what reading it gave.
#[derive(Clone, Debug, Default)]
struct ListFile {
    lanes: Vec<Lane>,
    problem: Option<String>,
    missing: bool,
}

/// The three declared lane lists, read again every [`LISTS_EVERY_US`].
#[derive(Debug)]
pub struct Lists {
    root: PathBuf,
    read_us: Option<i64>,
    us_etfs: ListFile,
    kr_etfs: ListFile,
    kr_indexes: ListFile,
}

impl Lists {
    /// Lists below the repository `root`; nothing is read until [`Lists::refresh`].
    pub fn new(root: &Path) -> Lists {
        Lists {
            root: root.to_path_buf(),
            read_us: None,
            us_etfs: ListFile::default(),
            kr_etfs: ListFile::default(),
            kr_indexes: ListFile::default(),
        }
    }

    /// Reads the three files when [`LISTS_EVERY_US`] passed since the last read.
    pub fn refresh(&mut self, now_us: i64) {
        if self
            .read_us
            .is_some_and(|at| now_us >= at && now_us - at < LISTS_EVERY_US)
        {
            return;
        }
        self.read_us = Some(now_us);
        self.us_etfs = read_list(&self.root, US_ETFS_REL, parse_us_etfs);
        self.kr_etfs = read_list(&self.root, KR_ETFS_REL, parse_kr_etfs);
        self.kr_indexes = read_list(&self.root, KR_INDEXES_REL, parse_kr_indexes);
    }

    fn files(&self) -> Vec<SourceFile> {
        [
            ("macro_us_reference_etfs", US_ETFS_REL, &self.us_etfs),
            ("macro_kr_sector_etfs", KR_ETFS_REL, &self.kr_etfs),
            ("macro_kr_sector_indexes", KR_INDEXES_REL, &self.kr_indexes),
        ]
        .into_iter()
        .map(|(name, rel, file)| {
            let (status, blank_reason) = if file.missing {
                (
                    SourceStatus::Missing,
                    Some(format!("선언 목록 파일 없음({rel})")),
                )
            } else if let Some(problem) = &file.problem {
                (SourceStatus::Unreadable, Some(problem.clone()))
            } else {
                (SourceStatus::Ok, None)
            };
            SourceFile {
                name,
                path: rel.to_string(),
                mtime: None,
                status,
                blank_reason,
            }
        })
        .collect()
    }
}

fn read_list(root: &Path, rel: &str, parse: fn(&Value) -> Result<Vec<Lane>, String>) -> ListFile {
    let bytes = match std::fs::read(root.join(rel)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return ListFile {
                missing: true,
                ..ListFile::default()
            };
        }
        Err(error) => {
            return ListFile {
                problem: Some(format!("{rel}: 읽지 못함 — {error}")),
                ..ListFile::default()
            };
        }
    };
    let parsed = serde_json::from_slice::<Value>(&bytes)
        .map_err(|error| error.to_string())
        .and_then(|document| parse(&document));
    match parsed {
        Ok(lanes) => ListFile {
            lanes,
            ..ListFile::default()
        },
        Err(problem) => ListFile {
            problem: Some(format!("{rel}: {problem}")),
            ..ListFile::default()
        },
    }
}

fn text_of(item: &Value, key: &str) -> Option<String> {
    item.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn items<'a>(document: &'a Value, key: &str) -> Result<&'a Vec<Value>, String> {
    document
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{key} 배열 없음"))
}

/// `us_reference_etfs.v1.json`: every ETF; the sector SPDRs are swept (the map's US sectors), QQQ
/// is not.
fn parse_us_etfs(document: &Value) -> Result<Vec<Lane>, String> {
    let mut lanes = Vec::new();
    for (i, item) in items(document, "etfs")?.iter().enumerate() {
        let Some(id) = text_of(item, "instrument_id") else {
            return Err(format!("etfs[{i}].instrument_id 없음"));
        };
        let swept = item.get("role").and_then(Value::as_str) == Some("SECTOR_OBSERVED");
        lanes.push(Lane {
            name: text_of(item, "name").unwrap_or_else(|| id.clone()),
            sweep: swept.then(|| id.clone()),
            id,
        });
    }
    Ok(lanes)
}

/// `config/kr_sector_etfs.json`: the TIGER 200 sector funds (not swept — the map sweeps stocks).
fn parse_kr_etfs(document: &Value) -> Result<Vec<Lane>, String> {
    let mut lanes = Vec::new();
    for (i, item) in items(document, "funds")?.iter().enumerate() {
        let Some(id) = text_of(item, "code") else {
            return Err(format!("funds[{i}].code 없음"));
        };
        let name = text_of(item, "name_contains")
            .map_or_else(|| id.clone(), |name| format!("TIGER {name}"));
        lanes.push(Lane {
            id,
            name,
            sweep: None,
        });
    }
    Ok(lanes)
}

/// `kr_sector_indexes.v1.json`: every `KRIDX<code>` lane, swept by its KIS industry code.
fn parse_kr_indexes(document: &Value) -> Result<Vec<Lane>, String> {
    let mut lanes = Vec::new();
    for (i, item) in items(document, "indexes")?.iter().enumerate() {
        let (Some(id), Some(code)) = (
            text_of(item, "instrument_id"),
            text_of(item, "kis_index_code"),
        ) else {
            return Err(format!("indexes[{i}] 의 instrument_id·kis_index_code 없음"));
        };
        let board = text_of(item, "board").unwrap_or_default();
        let name = text_of(item, "name").unwrap_or_else(|| id.clone());
        lanes.push(Lane {
            id,
            name: if board.is_empty() {
                name
            } else {
                format!("{board} {name}")
            },
            sweep: Some(code),
        });
    }
    Ok(lanes)
}

// ── the model ────────────────────────────────────────────────────────────────

/// What the model is built from (the materializer's readers).
pub struct Inputs<'a> {
    /// The market features reader `ui.market_context.v1` reads.
    pub lake: &'a LakeFeatures,
    /// The atlas index (its tree's `D1` closes and the benchmark registry).
    pub index: &'a AtlasIndex,
    /// The map sweep's last snapshot, or `None` with no collector state directory.
    pub sweep: Option<&'a SweepSnapshot>,
    /// `ui.market_session.v1` state of KR and of US.
    pub sessions: (Option<&'a str>, Option<&'a str>),
    /// The declared lane lists.
    pub lists: &'a Lists,
    /// The KOSPI200 option chain reader (`options_chain.v1`, KRX daily rows).
    pub options: &'a K200Options,
    /// The deployment's KR trading-day calendar the option months' last trading days are read on,
    /// or why there is none.
    pub kr_calendar: ExpiryCalendar<'a>,
}

/// `ui.macro_panel.v1` at `now_us`.
pub fn model(inputs: &Inputs<'_>, now_us: i64) -> ModelOutput {
    let now_ns = now_us.saturating_mul(1_000);
    let lake = inputs.lake;
    let mut sections: BTreeMap<&'static str, Vec<Value>> = BTreeMap::new();
    for item in &FEATURES {
        sections
            .entry(item.section)
            .or_default()
            .push(feature_cell(lake, item, now_ns));
        if item.id == "us_rate_ust_10y" {
            sections
                .entry("RATES")
                .or_default()
                .push(spread_cell(lake, now_ns));
        }
    }
    let mut omitted = omitted_fixed();
    let mut etfs: Vec<Value> = inputs
        .lists
        .us_etfs
        .lanes
        .iter()
        .map(|lane| lane_cell(inputs, "US", lane, "KIS_OVERSEAS_D1", now_ns))
        .collect();
    let mut not_collected = Vec::new();
    for lane in &inputs.lists.kr_etfs.lanes {
        if lane_rows(inputs.index, "KR", &lane.id).is_some() {
            etfs.push(lane_cell(inputs, "KR", lane, "KRX_DAILY", now_ns));
        } else {
            not_collected.push(json!(lane.name));
        }
    }
    if !not_collected.is_empty() {
        omitted.push(json!({
            "code": "DESK_MACRO_LANE_NOT_COLLECTED",
            "items": not_collected,
            "reason": "국장 TIGER 200 섹터 ETF — 이 ETF 들의 일봉이 쌓여 있지 않음: 국장 일봉 수집은 한국거래소 유가증권 · 코스닥 주식 시세만 받고 ETF 시세는 받지 않음 · 국장 업종 흐름은 아래 업종 지수 칸이 맡음",
            // The machine record of the cause (the job and its KRX Open API endpoints) — not screen text.
            "source_detail": "ingest_bars krx = KRX Open API sto/stk_bydd_trd · ksq_bydd_trd (stock boards only)",
        }));
    }
    sections.insert("SECTOR_ETF", etfs);
    sections.insert(
        "KR_SECTOR",
        inputs
            .lists
            .kr_indexes
            .lanes
            .iter()
            .map(|lane| lane_cell(inputs, "KR", lane, "KIS_INDEX_DAILY", now_ns))
            .collect(),
    );
    let order = [
        "RATES",
        "FX",
        "VOLATILITY",
        "COMMODITIES",
        "SECTOR_ETF",
        "KR_SECTOR",
    ];
    let sections: Vec<Value> = order
        .iter()
        .map(|id| {
            let cells = sections.remove(id).unwrap_or_default();
            let mut section = json!({ "id": id, "cells": cells, "blank_reason": null });
            let empty = section["cells"].as_array().is_some_and(Vec::is_empty);
            if empty {
                section["blank_reason"] = section_blank(inputs, id);
            } else if let Some(map) = section.as_object_mut() {
                map.remove("blank_reason");
            }
            section
        })
        .collect();
    let mut files = vec![lake.lake_file(KR), lake.lake_file(US)];
    files.push(inputs.index.lake_file.clone());
    if let Some(file) = inputs.sweep.and_then(|snap| snap.file.clone()) {
        files.push(file);
    }
    files.extend(inputs.lists.files());
    files.push(inputs.options.file());
    let rules = json!({
        "change": "변화 = 최신 값 − 바로 앞 점(금리는 %p) · 변화율 = 그 변화 ÷ 앞 값(금리·비율 칸은 없음) · 미니 선 = 마지막 20점",
        "spread": "2–10 차 = 같은 날의 10년 − 2년(두 만기가 같은 날 값을 가질 때만)",
        "age_feature": "값의 낡음 = 시장 맥락(ui.market_context.v1)과 같은 판정 — 국장 일 종가 = 오늘 전 마지막 세션(08:00 KST 전은 그 전 세션) · 미장 = 36시간 · 연준 H.10·EIA = 주간 발표라 12일",
        "age_lane": "일봉 lane 의 낡음 = 마지막 종가가 같은 시장 기준 lane(KOSPI·SPY)의 마지막 종가보다 이르면 낡음",
        "today": "오늘 = 지도 장중 스윕의 KIS 전일 대비율 그대로(국장 업종 = KIS 업종지수, 미장 섹터 ETF = 그 ETF 시세) · 정규장 밖은 마지막 정규장 스윕 값",
        "krx_label": "한국거래소 통계정보(K200 옵션 풋·콜 비율 — KRX Open API 이용약관 제10조③ 출처 표기)",
        "k200_options": "K200 옵션 = KRX 일별 월물 정규장(위클리·야간 제외) · 풋/콜 = 풋 합 ÷ 콜 합 · 등가격 = 그날 코스피 200 종가에 가장 가까운 행사가(같으면 낮은 쪽) · 최대 미결제 = 그 월물·옆에서 미결제약정이 가장 많은 행사가 · 내재변동성 = KRX 표기 그대로(단위 문서 없음) · 해석 = 고정 규칙 문장(근월물 · 전체 월물 풋/콜을 따로, 종가 위·아래 10% 안 콜 · 풋 미결제 최대 = 저항 · 지지로 읽히는 자리, 맥스페인 = 만기 정산가별 옵션 내재가치 합이 가장 작은 행사가, IV 스큐 = 종가 5% 바깥 풋 · 콜 IV 차) — 설명 전용, 매매 판단에 쓰지 않음 · 최종거래일 = 그 달 둘째 목요일(휴장이면 앞 개장일, 배포 설정의 KR 거래일 달력) · 만기까지 거래일 = 오늘(KST) 다음 개장일부터 최종거래일까지",
    });
    ModelOutput {
        data: json!({
            "sections": sections,
            "curve": curve(lake, now_ns),
            "summary": SUMMARY,
            "k200_options": inputs.options.block(lake, now_ns, inputs.kr_calendar),
            "omitted": omitted,
            "rules": rules,
        }),
        files,
        volatile: &[],
    }
}

/// Why a section has no cell (its list file, or nothing declared).
fn section_blank(inputs: &Inputs<'_>, id: &str) -> Value {
    let (rel, file) = match id {
        "KR_SECTOR" => (KR_INDEXES_REL, &inputs.lists.kr_indexes),
        "SECTOR_ETF" => (US_ETFS_REL, &inputs.lists.us_etfs),
        _ => {
            return blank::not_applicable("이 구획에 선언된 칸이 없음");
        }
    };
    if file.missing {
        blank::not_ready(format!("선언 목록 파일 없음({rel})"), None, None, "")
    } else if let Some(problem) = &file.problem {
        blank::error("선언 목록 파일을 읽지 못함", rel, problem, None)
    } else if inputs.lists.read_us.is_none() {
        blank::not_ready("선언 목록을 아직 읽지 않음(첫 틱 전)", None, None, "")
    } else {
        blank::not_applicable(format!("선언 목록({rel})에 항목이 없음"))
    }
}

fn iso(ns: i64) -> Value {
    rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

/// The market-local date of `ns`.
fn local_date(market: MarketId, ns: i64) -> String {
    local_datetime(ns, market_tz(market))
        .date_naive()
        .to_string()
}

/// Six decimals — the stored values carry at most four; a difference of floats is cut back.
fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// Whether a cell of `unit` gets a change rate (not for a rate or a ratio).
fn has_rate(unit: &str) -> bool {
    !matches!(unit, "PCT" | "PCT_POINT" | "RATIO")
}

fn change_pct(last: f64, previous: f64) -> Option<f64> {
    (previous != 0.0).then(|| ((last / previous - 1.0) * 10_000.0).round() / 100.0)
}

/// The last [`MINI_POINTS`] points as `[date, value]`.
fn mini_line(market: MarketId, points: &[MacroPoint]) -> Vec<Value> {
    let start = points.len().saturating_sub(MINI_POINTS);
    points[start..]
        .iter()
        .map(|point| json!([local_date(market, point.ts_ns), point.value]))
        .collect()
}

fn feature_cell(lake: &LakeFeatures, item: &Feature, now_ns: i64) -> Value {
    let points = lake.macro_points(item.market, item.id);
    let latest = lake.latest_fact(item.market, item.id);
    let previous = latest.as_ref().and_then(|fact| {
        points
            .iter()
            .rev()
            .find(|point| point.ts_ns < fact.ts_ns)
            .copied()
    });
    let value = latest.as_ref().and_then(|fact| fact.value);
    let change = match (value, previous) {
        (Some(last), Some(before)) => Some(round6(last - before.value)),
        _ => None,
    };
    let rate = match (value, previous) {
        (Some(last), Some(before)) if has_rate(item.unit) => change_pct(last, before.value),
        _ => None,
    };
    let age = latest
        .as_ref()
        .map(|fact| lake.daily_age(item.market, item.id, fact.ts_ns, now_ns));
    let mut cell = json!({
        "id": item.id,
        "kind": "FEATURE",
        "market": item.market.code(),
        "source": item.source,
        "cadence": item.cadence,
        "unit": item.unit,
        "value": value,
        "date": latest.as_ref().map(|fact| local_date(item.market, fact.ts_ns)),
        "ts": latest.as_ref().map_or(Value::Null, |fact| iso(fact.ts_ns)),
        "available_at": latest.as_ref().map_or(Value::Null, |fact| iso(fact.available_at_ns)),
        "quality": latest.as_ref().map(|fact| fact.quality.clone()),
        "previous": previous.map(|point| point.value),
        "previous_date": previous.map(|point| local_date(item.market, point.ts_ns)),
        "change": change,
        "change_pct": rate,
        "points": mini_line(item.market, &points),
        "stale": age.map(|(stale, ..)| stale),
        "stale_rule": age.map(|(_, rule, _)| rule),
        "stale_after_minutes": age.and_then(|(_, _, minutes)| minutes),
    });
    let quality = latest
        .as_ref()
        .map_or_else(String::new, |fact| fact.quality.clone());
    let lake_blank = lake.market_blank(item.market);
    let unit = item.unit;
    let has_latest = latest.is_some();
    let has_value = value.is_some();
    blank::reason_nulls(&mut cell, |key| {
        if !has_latest {
            return match &lake_blank {
                Some(why) => blank::not_ready(why.clone(), None, None, ""),
                // Screen words: no store or job name (the cell's own id names the measure).
                None => blank::not_ready(
                    "아직 수집된 값 없음 — 이 지표의 수집 작업이 값을 쓰지 않음",
                    None,
                    None,
                    "",
                ),
            };
        }
        match key {
            "value" => blank::unjudgeable(
                format!("수집기가 값 없이 기록한 행(품질 {quality})"),
                "lake features.v1",
                &quality,
            ),
            "change" | "change_pct" if !has_value => blank::unjudgeable(
                format!("최신 행에 값이 없음(품질 {quality}) — 변화를 낼 수 없음"),
                "lake features.v1",
                &quality,
            ),
            "previous" | "previous_date" | "change" => blank::not_ready(
                "이 값보다 앞선 점이 없음 — 변화를 낼 수 없음",
                None,
                Some(2),
                "점",
            ),
            "change_pct" if !has_rate(unit) => {
                blank::not_applicable("금리·비율 칸은 변화율을 내지 않음 — 변화(%p·차)만")
            }
            "change_pct" => blank::unjudgeable(
                "앞 점 값이 없거나 0 이라 변화율을 낼 수 없음",
                "앞 점",
                "값 없음",
            ),
            "stale_after_minutes" => blank::not_applicable(
                "국장 일 종가 규칙 — 분 한도 대신 오늘 전 마지막 세션의 종가인지로 판정",
            ),
            "ts" | "available_at" => blank::unjudgeable(
                "기록된 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "lake features.v1",
                "범위 밖",
            ),
            _ => blank::unjudgeable(
                format!("ui.macro_panel.v1 의 {key} 값이 비어 있음"),
                "ui.macro_panel.v1",
                "값 없음",
            ),
        }
    });
    cell
}

/// The 2–10 spread: 10y − 2y of the same day (module doc).
fn spread_cell(lake: &LakeFeatures, now_ns: i64) -> Value {
    let (two, ten) = ("us_rate_ust_2y", "us_rate_ust_10y");
    let two_points = lake.macro_points(US, two);
    let ten_points = lake.macro_points(US, ten);
    let by_ts: BTreeMap<i64, f64> = two_points
        .iter()
        .map(|point| (point.ts_ns, point.value))
        .collect();
    let common: Vec<MacroPoint> = ten_points
        .iter()
        .filter_map(|point| {
            by_ts.get(&point.ts_ns).map(|short| MacroPoint {
                ts_ns: point.ts_ns,
                value: round6(point.value - short),
                available_at_ns: point.available_at_ns,
            })
        })
        .collect();
    let (two_last, ten_last) = (lake.latest_fact(US, two), lake.latest_fact(US, ten));
    let same_day = match (&two_last, &ten_last) {
        (Some(a), Some(b)) => a.ts_ns == b.ts_ns && a.value.is_some() && b.value.is_some(),
        _ => false,
    };
    let last = if same_day {
        common
            .iter()
            .rev()
            .find(|point| {
                ten_last
                    .as_ref()
                    .is_some_and(|fact| fact.ts_ns == point.ts_ns)
            })
            .copied()
    } else {
        None
    };
    let previous = last.and_then(|at| {
        common
            .iter()
            .rev()
            .find(|point| point.ts_ns < at.ts_ns)
            .copied()
    });
    let age = last.map(|point| lake.daily_age(US, ten, point.ts_ns, now_ns));
    let mut cell = json!({
        "id": SPREAD_2_10,
        "kind": "SPREAD",
        "market": "US",
        "source": "US_TREASURY",
        "cadence": "DAILY",
        "unit": "PCT_POINT",
        "inputs": [ten, two],
        "value": last.map(|point| point.value),
        "date": last.map(|point| local_date(US, point.ts_ns)),
        "ts": last.map_or(Value::Null, |point| iso(point.ts_ns)),
        "available_at": last.map_or(Value::Null, |point| iso(point.available_at_ns)),
        "quality": null,
        "previous": previous.map(|point| point.value),
        "previous_date": previous.map(|point| local_date(US, point.ts_ns)),
        "change": match (last, previous) {
            (Some(a), Some(b)) => Some(round6(a.value - b.value)),
            _ => None,
        },
        "change_pct": null,
        "points": mini_line(US, &common),
        "stale": age.map(|(stale, ..)| stale),
        "stale_rule": age.map(|(_, rule, _)| rule),
        "stale_after_minutes": age.and_then(|(_, _, minutes)| minutes),
    });
    let dates = |fact: &Option<super::market_context::LatestFact>| {
        fact.as_ref()
            .map_or_else(|| "행 없음".to_string(), |f| local_date(US, f.ts_ns))
    };
    let mismatch = format!(
        "두 만기의 마지막 값이 같은 날이 아님(또는 값 없음) — {ten} {} · {two} {}",
        dates(&ten_last),
        dates(&two_last)
    );
    let has_last = last.is_some();
    blank::reason_nulls(&mut cell, |key| match key {
        "quality" => blank::not_applicable(
            "두 값에서 계산한 차 — 수집기 품질 칸 없음(두 입력 칸의 품질을 봄)",
        ),
        "change_pct" => blank::not_applicable("금리 차 칸은 변화율을 내지 않음 — 변화(%p)만"),
        _ if !has_last => blank::unjudgeable(
            mismatch.clone(),
            "us_rate_ust_10y · us_rate_ust_2y",
            "같은 날 값 없음",
        ),
        "previous" | "previous_date" | "change" => blank::not_ready(
            "두 만기가 함께 가진 앞선 날이 없음 — 변화를 낼 수 없음",
            None,
            Some(2),
            "점",
        ),
        _ => blank::unjudgeable(
            format!("ui.macro_panel.v1 의 {key} 값이 비어 있음"),
            "ui.macro_panel.v1",
            "값 없음",
        ),
    });
    cell
}

/// The Treasury curve's latest values, shortest tenor first.
fn curve(lake: &LakeFeatures, now_ns: i64) -> Value {
    let tenors: Vec<Value> = CURVE
        .iter()
        .map(|(months, id)| {
            let latest = lake.latest_fact(US, id);
            let points = lake.macro_points(US, id);
            let previous = latest.as_ref().and_then(|fact| {
                points
                    .iter()
                    .rev()
                    .find(|point| point.ts_ns < fact.ts_ns)
                    .copied()
            });
            let value = latest.as_ref().and_then(|fact| fact.value);
            let age = latest
                .as_ref()
                .map(|fact| lake.daily_age(US, id, fact.ts_ns, now_ns));
            let mut tenor = json!({
                "id": id,
                "months": months,
                "value": value,
                "date": latest.as_ref().map(|fact| local_date(US, fact.ts_ns)),
                "previous": previous.map(|point| point.value),
                "change": match (value, previous) {
                    (Some(a), Some(b)) => Some(round6(a - b.value)),
                    _ => None,
                },
                "stale": age.map(|(stale, ..)| stale),
            });
            let has_latest = latest.is_some();
            // Screen words: the maturity, not the feature id or the job's name.
            let maturity = if months % 12 == 0 {
                format!("{}년물", months / 12)
            } else {
                format!("{months}개월물")
            };
            blank::reason_nulls(&mut tenor, |key| match key {
                _ if !has_latest => blank::not_ready(
                    format!("미 국채 {maturity} 금리가 아직 수집되지 않음 — 국채 금리 수집이 이 만기를 아직 기록하지 않음(그 해 원천에 이 만기가 없거나 수집 전)"),
                    None,
                    None,
                    "",
                ),
                "value" => blank::unjudgeable("수집기가 값 없이 기록한 행", "lake features.v1", "값 없음"),
                _ => blank::not_ready("이 값보다 앞선 점이 없음", None, Some(2), "점"),
            });
            tenor
        })
        .collect();
    json!({ "source": "US_TREASURY", "cadence": "DAILY", "unit": "PCT", "tenors": tenors })
}

/// The lake `D1` rows of `id` in `market` the atlas tree read.
fn lane_rows<'a>(
    index: &'a AtlasIndex,
    market: &str,
    id: &str,
) -> Option<&'a Vec<super::atlas::lake::DailyClose>> {
    index.tree.series.get(market)?.get(id)
}

/// The newest usable close date of `market`'s benchmark lane.
fn benchmark_last(index: &AtlasIndex, market: &str, now_ns: i64) -> Option<(String, u32)> {
    let bench = intraday::benchmark_of(index, market)?;
    let rows = lane_rows(index, market, &bench.instrument_id)?;
    let (closes, _) = usable_closes(rows, now_ns);
    let (date, _) = closes.last_key_value()?;
    Some((bench.instrument_id.clone(), *date))
}

fn lane_cell(inputs: &Inputs<'_>, market: &str, lane: &Lane, source: &str, now_ns: i64) -> Value {
    let market_id = if market == "US" { US } else { KR };
    let closes = lane_rows(inputs.index, market, &lane.id)
        .map(|rows| usable_closes(rows, now_ns).0)
        .unwrap_or_default();
    let tail: Vec<(u32, f64)> = closes
        .iter()
        .rev()
        .take(MINI_POINTS + 1)
        .rev()
        .map(|(date, close)| (*date, *close))
        .collect();
    let last = tail.last().copied();
    let previous = tail
        .len()
        .checked_sub(2)
        .and_then(|at| tail.get(at))
        .copied();
    let bench = benchmark_last(inputs.index, market, now_ns);
    let stale = match (last, &bench) {
        (Some((date, _)), Some((_, bench_date))) => Some(date < *bench_date),
        _ => None,
    };
    let start = tail.len().saturating_sub(MINI_POINTS);
    let points: Vec<Value> = tail[start..]
        .iter()
        .map(|(date, close)| json!([date_text(*date), close]))
        .collect();
    let session = if market == "US" {
        inputs.sessions.1
    } else {
        inputs.sessions.0
    };
    let today = today_of(inputs, market, lane, session, now_ns);
    let mut cell = json!({
        "id": lane.id,
        "kind": "D1_LANE",
        "name": lane.name,
        "market": market_id.code(),
        "source": source,
        "cadence": "DAILY",
        "unit": if lane.id.starts_with("KRIDX") { "INDEX" } else { "PRICE" },
        "value": last.map(|(_, close)| close),
        "date": last.map(|(date, _)| date_text(date)),
        "previous": previous.map(|(_, close)| close),
        "previous_date": previous.map(|(date, _)| date_text(date)),
        "change": match (last, previous) {
            (Some((_, a)), Some((_, b))) => Some(round6(a - b)),
            _ => None,
        },
        "change_pct": match (last, previous) {
            (Some((_, a)), Some((_, b))) => change_pct(a, b),
            _ => None,
        },
        "points": points,
        "stale": stale,
        "stale_rule": LANE_RULE,
        "benchmark": bench.as_ref().map(|(id, date)| json!({ "id": id, "date": date_text(*date) })),
        "today": today,
    });
    let has_last = last.is_some();
    let has_rows = lane_rows(inputs.index, market, &lane.id).is_some();
    // Screen words: the lane's declared name, not the store's path or the job's name.
    let lane_name = lane.name.clone();
    blank::reason_nulls(&mut cell, |key| match key {
        _ if !has_rows => blank::not_ready(
            format!(
                "{lane_name} 일봉이 아직 수집되지 않음 — 일봉 적재가 아직 이 지표를 기록하지 않음"
            ),
            None,
            None,
            "",
        ),
        _ if !has_last => blank::unjudgeable(
            format!("{lane_name} 일봉은 있으나 지금 쓸 수 있는 정상 종가가 없음"),
            "lake bars D1",
            "쓸 종가 없음",
        ),
        "previous" | "previous_date" | "change" | "change_pct" => blank::not_ready(
            "앞선 일봉이 없음 — 변화를 낼 수 없음",
            None,
            Some(2),
            "일봉",
        ),
        "stale" | "benchmark" => blank::unjudgeable(
            "같은 시장 기준 지수(KOSPI·SPY)의 종가가 없음 — 낡음을 판정할 수 없음",
            "benchmarks.v1.json · lake bars D1",
            "기준 lane 없음",
        ),
        _ => blank::unjudgeable(
            format!("ui.macro_panel.v1 의 {key} 값이 비어 있음"),
            "ui.macro_panel.v1",
            "값 없음",
        ),
    });
    cell
}

/// Today's change of a swept lane: the sweep's KIS rate, its receipt and the sweep's status.
fn today_of(
    inputs: &Inputs<'_>,
    market: &str,
    lane: &Lane,
    session: Option<&str>,
    now_ns: i64,
) -> Value {
    let Some(target) = &lane.sweep else {
        return json!({
            "change_pct": null,
            "change_pct_blank_reason": blank::not_applicable(
                "지도 장중 스윕 대상이 아님 — 일봉만(스윕은 지도 종목·업종지수·섹터 SPDR·기준 지수만 묻는다)"
            ),
        });
    };
    let Some(snapshot) = inputs.sweep else {
        return json!({
            "change_pct": null,
            "change_pct_blank_reason": blank::not_ready(
                "수집기 상태 폴더(--runtime-state)가 없어 지도 스윕을 읽지 않음",
                None,
                None,
                "",
            ),
        });
    };
    let rows = snapshot.rows(market);
    let reading = if lane.id.starts_with("KRIDX") {
        intraday::index_reading(rows, target)
    } else {
        intraday::stock_reading(rows, market, target)
    };
    let (status, why) = intraday::status(snapshot, market, session, now_ns);
    let mut today = match reading {
        Ok(reading) => {
            // A KIS rate in bp; two decimals of a percent.
            #[allow(clippy::cast_precision_loss)]
            let pct = reading.change_bp as f64 / 100.0;
            json!({
                "change_pct": pct,
                "received_at": iso(reading.received_ns),
                "status": status,
                "swept_as": target,
            })
        }
        Err(reason) => json!({
            "change_pct": null,
            "change_pct_blank_reason": reason,
            "status": status,
            "swept_as": target,
        }),
    };
    // A status without a reason (`LIVE`) carries none.
    if let Some(why) = why {
        today["status_reason"] = json!(why);
    }
    today
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feature_cell_is_a_collected_macro_series_or_a_market_series() {
        for item in &FEATURES {
            assert!(
                super::super::market_context::MACRO_SERIES.contains(&item.id)
                    || item.id == "kr_mkt_vkospi",
                "{} is not kept by the reader",
                item.id
            );
        }
        for (_, id) in &CURVE {
            assert!(
                super::super::market_context::MACRO_SERIES.contains(id),
                "{id}"
            );
        }
    }

    #[test]
    fn the_weekly_families_have_their_own_age_rule() {
        // Nothing is read before `refresh`: no closed day is known, which the US rules do not use.
        let lake = LakeFeatures::new(Path::new("."));
        let day = 24 * 60 * 60 * 1_000_000_000_i64;
        let ts = 1_790_000_000_000_000_000_i64;
        assert_eq!(
            lake.daily_age(US, "us_macro_wti", ts, ts + 11 * day),
            (false, "us_weekly", Some(17_280))
        );
        assert!(
            lake.daily_age(US, "us_macro_usd_broad", ts, ts + 13 * day)
                .0
        );
        assert_eq!(
            lake.daily_age(US, "us_rate_ust_10y", ts, ts + 2 * day),
            (true, "age", Some(2_160))
        );
    }

    #[test]
    fn rates_and_ratios_have_no_change_rate() {
        assert!(!has_rate("PCT"));
        assert!(!has_rate("RATIO"));
        assert!(has_rate("INDEX"));
        assert_eq!(change_pct(110.0, 100.0), Some(10.0));
        assert_eq!(change_pct(1.0, 0.0), None);
    }

    #[test]
    fn lists_parse_the_declared_files() {
        let us = json!({"etfs": [
            {"instrument_id": "QQQ", "name": "Invesco QQQ Trust", "role": "REGIME_BASIS_CANDIDATE"},
            {"instrument_id": "XLK", "name": "Technology Select Sector SPDR", "role": "SECTOR_OBSERVED"}
        ]});
        let lanes = parse_us_etfs(&us).unwrap();
        assert_eq!(lanes[0].sweep, None);
        assert_eq!(lanes[1].sweep.as_deref(), Some("XLK"));
        let kr = json!({"indexes": [
            {"instrument_id": "KRIDX0005", "kis_index_code": "0005", "board": "KOSPI", "name": "음식료·담배"}
        ]});
        let lanes = parse_kr_indexes(&kr).unwrap();
        assert_eq!(lanes[0].name, "KOSPI 음식료·담배");
        assert_eq!(lanes[0].sweep.as_deref(), Some("0005"));
        let etf =
            json!({"funds": [{"code": "139260", "name_contains": "200 IT", "sector": "정보기술"}]});
        assert_eq!(parse_kr_etfs(&etf).unwrap()[0].name, "TIGER 200 IT");
        assert!(parse_kr_etfs(&json!({})).is_err());
    }
}
