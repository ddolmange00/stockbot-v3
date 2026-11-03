//! Tag edge of the Rust runner's candidates (`plan/MEA.md` MEA-5, `plan/STR.md` STR-25) —
//! **measurement only**: no trading path reads these datasets, and a weight in one goes through
//! the MEA-15 promotion route. It replaces the legacy `tag_verdict` + `tag_edge_report` pair
//! (`stockbot/learning/measurement/reject_tracker/`), which measured the legacy scan's
//! `engine_votes` and stopped with that scan.
//!
//! # Input
//!
//! The runner's `candidate_tag` rows (`runtime.sqlite` generation 15,
//! `stock_strategy::candidate_tags`): per candidate, the tags its instrument's screen decided,
//! the discovery instant and the instant the screen was computed at (`screened_at_ns`). The
//! state files are opened read-only. The bars are the canonical lake's `D1` lanes of the market,
//! each bar used only when `pit_available_at_ns ≤ as-of`.
//!
//! # One observation (pinned to the legacy on `tests/fixtures/tag_edge_parity.json`)
//!
//! * **Anchor** = `screened_at_ns` (never before the discovery): every input of the tags was
//!   knowable then.
//! * **Sessions** = the dates on which at least [`MIN_SESSION_INSTRUMENTS`] instruments of the
//!   market have a knowable bar with a positive close — the legacy archive's own trading-day
//!   probe (`_resolve_reference_snapshot`, 100 valid closes); a session's open instant is its bar
//!   label.
//! * **Forward session F** = the first session opening at or after the anchor; **reference R** =
//!   the session before F. No such F → `PENDING` (not yet ingested, or not yet happened — never a
//!   miss). The legacy took only scans made before 09:00 KST and F = that day; the rule here is
//!   that rule for any instant: the whole of F is after the anchor.
//! * **HIT** iff `(high_F − close_R) / close_R × 100 − round trip ≥` [`HIT_THRESHOLD_PCT`]
//!   (`VerdictParams.missed_upside_pct`, `compute_eod` + `is_missed`); otherwise `MISS`. A missing
//!   bar, a non-positive price or `high < low` is `UNKNOWN` (excluded from the rates, counted).
//! * **Price break** (a deliberate addition over the legacy): when F's high or low is a move no
//!   session can make from R's close — outside the KRX limit of F's date, or the US split ratio
//!   (`stock_data::edge::segments::is_series_break`, the MEA-16 rule) — a corporate action sits
//!   between R and F and the raw comparison is not a return: `UNKNOWN` (`PRICE_BREAK`). The legacy
//!   scored such a day.
//! * **Round trip** — KR: the legacy size-aware cost exactly (`VerdictParams.round_trip_for` on
//!   R's traded value: commission ×2 + 증권거래세 + two market legs of half-spread (turnover
//!   tiers) + taker impact + Bouchaud √(20,000,000 / turnover) × 200 bp; unknown turnover → the
//!   larger of the flat round trip and the thin-name floor). US (the legacy never measured US): the
//!   runner's US schedule (`UsCostModel::default_2026`, both legs market, TAF at R's close).
//!
//! # Two layers (both pinned to the legacy)
//!
//! * **VERDICT** (`tag_verdict.build_tag_report`): per tag, hit rate over the measurable
//!   candidates carrying it, lift over the pooled rate, one-sided binomial p against the pooled
//!   rate, BHY q across the testable tags. Every tag seen is measured.
//! * **STRATIFIED** (`tag_edge_report.measure_tag_edges`): per **registered** tag
//!   (`stock_strategy::candidate_tags::registry`), one observation per (forward session,
//!   instrument) — treatment = any of its rows carries the tag — and the exact stratified 2×2 test
//!   across forward sessions (`stock_data::quant::stratified`), BHY across the tags with a
//!   computable p. `edge` = the Mantel–Haenszel risk difference. This is the layer the desk shows.
//!
//! `significant` is a screening flag at FDR [`FDR_LEVEL`], never a proven edge.
//!
//! # Gated tag families (lead decisions 2026-10-06 · 2026-10-07 · owner 2026-10-08 · STR-31 2026-10-11 · 2026-10-12, rule `tag-edge.2026-10-12.1`)
//!
//! Four kinds of tag are measured apart from the rest (`stock_strategy::candidate_tags`): the §19
//! setup tags (families `scan_setup` · `scan_setup_shaped`, 77 of the registry's 147, gate
//! `SCAN_SETUP_SCANNED`; setup rule `.3` added `D3_DOWNTREND_SUPPORT_LADDER` T4, fired and shaped,
//! and C5's shaped tag when C5 left observe-only, STR-31 §0; rule `.8` five more pairs, C7 · C8 ·
//! D4 · E5 · F4, FLOW-1018 §1-2), the selection-quality tags (family
//! `select_quality`, 3, STR-30, gate `SELECT_QUALITY_JUDGED`), the supply-flow tags (family `supply_flow`, 3, owner decision
//! 2026-10-07, gate `SUPPLY_FLOW_JUDGED`) and the fundamentals tags (family `fundamentals`, 3,
//! owner decision 2026-10-08, gate `FUNDAMENTALS_JUDGED` — present when either tag was decided;
//! the two go undecided one by one, so each is judged on its own decided candidates). The other
//! 57 are the base family.
//!
//! * **Own FDR family** ([`fdr_family`]): BHY runs once per family, in both layers — adding or
//!   removing gated tags never moves the q-values of the other tags (the base family stays 57).
//! * **Decided-only arms** ([`decided_gate`], [`Pair::judged_for`]): a gated tag is judged only
//!   on candidates that carry its gate **and** do not list the tag itself as undecided. A
//!   candidate whose facts were stale, missing or unresolved (every tag of the family undecided),
//!   a row written before the family existed, and — for the selection rules, which go `MISSING`
//!   one by one (rule ⓐ without its cash input, rule ⓑ without EPS) — a judged candidate whose
//!   own rule is undecided, is in neither arm: STRATIFIED control = judged for the tag ∧ tag
//!   absent; VERDICT baseline = the hit rate of the candidates judged for the tag (per tag, not
//!   per gate). The base tags keep the legacy arms (every other candidate is control).
//! * **This build's tag rule for the setup families** ([`judged_tags`], lead 2026-10-12): a setup
//!   tag means what its setup rule says, and the candidate-tags rule moves with the setup rule
//!   (`scan-setups` `.3` → `.4` moved it to `candidate-tags.2026-10-11.2`). A row written under
//!   candidate-tags rule whose setup tags mean something else than this build's
//!   ([`CANDIDATE_TAGS_RULE`], compared through `setup_meaning`) loses its setup-family tags, the
//!   gate included, so it is in neither arm of a setup tag; its other families' tags are judged as
//!   before (their meaning did not move with the rule). A rule that only adds tags keeps the setup
//!   meaning — `candidate-tags.2026-10-12.1` (the D3 filter, SB-16) pools with `2026-10-11.2`.
//! * **D3 filter** (SB-16, observation only): its own FDR family `d3_filter`, gate
//!   `D3_FILTER_JUDGED`; rows before the fields carry the family undecided.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use arrow::array::{
    BooleanArray, Date32Array, Float64Array, Int32Array, Int64Array, RecordBatch, StringArray,
    UInt8Array, UInt32Array,
};
use rusqlite::{Connection, OpenFlags};
use serde::Serialize;
use serde_json::{Value, json};
use stock_data::cost::UsCostModel;
use stock_data::edge::segments::is_series_break;
use stock_data::quant::multiple_testing::{bhy_qvalues, binomial_sf_ge};
use stock_data::quant::slippage::{SizeAwareSlippageModel, size_aware_slippage_bps};
use stock_data::quant::stratified::{Stratum, stratified_2x2_test};
use stock_domain::numeric::Price;
use stock_lake::analysis_schema::{
    TAG_EDGE_OBS_DATASET, TAG_EDGE_OBS_V1, TAG_EDGE_STATS_DATASET, TAG_EDGE_STATS_V1,
    tag_edge_obs_schema_v1, tag_edge_stats_schema_v1,
};
use stock_lake::d1_session::{SessionReport, read_d1_partition};
use stock_lake::layout;
use stock_lake::reader::Verify;
use stock_strategy::candidate_tags::{
    CANDIDATE_TAGS_RULE, CANDIDATE_TAGS_SCHEMA, CandidateTagsDoc, D3_FILTER_FAMILY,
    D3_FILTER_JUDGED, FUNDAMENTALS_FAMILY, FUNDAMENTALS_JUDGED, SCAN_SETUP_FAMILY,
    SCAN_SETUP_SCANNED, SCAN_SETUP_SHAPED_FAMILY, SELECT_QUALITY_FAMILY, SELECT_QUALITY_JUDGED,
    SUPPLY_FLOW_FAMILY, SUPPLY_FLOW_JUDGED, TagStatus, family_of, registry, setup_meaning,
};

use crate::bars::{BARS_DATASET, month_partitions};
use crate::compute::{CommitReport, commit_one};
use crate::error::{Result, invalid};
use crate::ingest::read_committed;
use crate::table::{Cell, Table, column, opt_bool, opt_f64, opt_i32, opt_str};
use crate::time::{date_label, market_tz, month_label, session_date};

/// Identity of the measurement rules above.
pub const TAG_EDGE_RULE: &str = "tag-edge.2026-10-12.1";
/// Net upside (%) a forward session must reach to be a hit (`missed_upside_pct`).
pub const HIT_THRESHOLD_PCT: f64 = 5.0;
/// Target FDR of both layers (`fdr_level`).
pub const FDR_LEVEL: f64 = 0.10;
/// The multiple-testing method of both layers.
pub const FDR_METHOD: &str = "bhy";
/// Informative forward sessions below which the stratified p is not reported.
pub const MIN_INFORMATIVE_STRATA: usize = 2;
/// Instruments with a knowable positive close that make a date a session.
pub const MIN_SESSION_INSTRUMENTS: usize = 100;
/// The stratified layer's label (the legacy `measure_tag_edges` default).
pub const EDGE_LABEL: &str = "per-stock tag edge (day-stratified, FDR-controlled)";
/// The `runtime.sqlite` generation that has `candidate_tag`.
pub const TAG_GENERATION: i64 = 15;
/// The `runtime.sqlite` generation that dropped `candidate_tag` (FIX-1025 B7, 정민님 2026-10-25:
/// the A/B candidates' cards are kept in `candidate_day` instead). A file of it or later has no
/// tag row to measure; an older file keeps its rows.
pub const TAG_RETIRED_GENERATION: i64 = 29;
/// Lake months read before the earliest anchor's (the reference session's margin).
const MONTH_MARGIN: i32 = 1;
/// The FDR family of every ungated tag (module doc, "Gated tag families").
pub const FDR_FAMILY_BASE: &str = "base";
/// The FDR family of the scan-setup tags.
pub const FDR_FAMILY_SCAN_SETUP: &str = "scan_setup";
/// The FDR family of the selection-quality tags (STR-30).
pub const FDR_FAMILY_SELECT_QUALITY: &str = "select_quality";
/// The FDR family of the supply-flow tags (owner decision 2026-10-07).
pub const FDR_FAMILY_SUPPLY_FLOW: &str = "supply_flow";
/// The FDR family of the fundamentals tags (owner decision 2026-10-08).
pub const FDR_FAMILY_FUNDAMENTALS: &str = "fundamentals";
/// The FDR family of the D3 filter tags (SB-16, observation only).
pub const FDR_FAMILY_D3_FILTER: &str = "d3_filter";

/// The BHY family `tag` is adjusted in (module doc, "Gated tag families").
pub fn fdr_family(tag: &str) -> &'static str {
    match family_of(tag) {
        SCAN_SETUP_FAMILY | SCAN_SETUP_SHAPED_FAMILY => FDR_FAMILY_SCAN_SETUP,
        SELECT_QUALITY_FAMILY => FDR_FAMILY_SELECT_QUALITY,
        SUPPLY_FLOW_FAMILY => FDR_FAMILY_SUPPLY_FLOW,
        FUNDAMENTALS_FAMILY => FDR_FAMILY_FUNDAMENTALS,
        D3_FILTER_FAMILY => FDR_FAMILY_D3_FILTER,
        _ => FDR_FAMILY_BASE,
    }
}

/// The tag a candidate must carry for `tag` to be judged on it at all: `SCAN_SETUP_SCANNED` for
/// a scan-setup tag, `SELECT_QUALITY_JUDGED` for a selection-quality tag, `SUPPLY_FLOW_JUDGED`
/// for a supply-flow tag, `FUNDAMENTALS_JUDGED` for a fundamentals tag, nothing otherwise (module
/// doc, "Gated tag families").
pub fn decided_gate(tag: &str) -> Option<&'static str> {
    match fdr_family(tag) {
        FDR_FAMILY_SCAN_SETUP => Some(SCAN_SETUP_SCANNED),
        FDR_FAMILY_SELECT_QUALITY => Some(SELECT_QUALITY_JUDGED),
        FDR_FAMILY_SUPPLY_FLOW => Some(SUPPLY_FLOW_JUDGED),
        FDR_FAMILY_FUNDAMENTALS => Some(FUNDAMENTALS_JUDGED),
        FDR_FAMILY_D3_FILTER => Some(D3_FILTER_JUDGED),
        _ => None,
    }
}

/// The tags a candidate row is judged with (module doc, "Gated tag families"): its present tags,
/// without the setup families' (the gate included) when the row was written under a
/// candidate-tags rule whose setup tags mean something else than this build's
/// ([`setup_meaning`] — a rule that only added tags, like the D3 filter's `2026-10-12.1`, keeps
/// the meaning, so its predecessor's rows still count).
pub fn judged_tags(doc: &CandidateTagsDoc) -> Vec<String> {
    let current = doc.rule == CANDIDATE_TAGS_RULE
        || setup_meaning(&doc.rule).is_some_and(|m| setup_meaning(CANDIDATE_TAGS_RULE) == Some(m));
    doc.tags
        .iter()
        .map(|t| t.tag.clone())
        .filter(|tag| current || fdr_family(tag) != FDR_FAMILY_SCAN_SETUP)
        .collect()
}

/// BHY q-values of `pvals` (index-aligned, `None` = not testable) adjusted within each family of
/// `families` (index-aligned).
fn qvalues_by_family(pvals: &[Option<f64>], families: &[&'static str]) -> Result<Vec<Option<f64>>> {
    let mut q_by: Vec<Option<f64>> = vec![None; pvals.len()];
    let groups: BTreeSet<&str> = families.iter().copied().collect();
    for group in groups {
        let idx: Vec<usize> = (0..pvals.len())
            .filter(|i| families[*i] == group && pvals[*i].is_some())
            .collect();
        if idx.is_empty() {
            continue;
        }
        let ps: Vec<f64> = idx.iter().filter_map(|i| pvals[*i]).collect();
        let qs = bhy_qvalues(&ps).map_err(|e| invalid(format!("bhy: {e}")))?;
        for (i, q) in idx.iter().zip(qs) {
            q_by[*i] = Some(q);
        }
    }
    Ok(q_by)
}

/// Caveats every run carries (the legacy's, restated for this input).
pub const CAVEATS: [&str; 6] = [
    "스크리닝 신호다 — 유의(significant)는 증명된 edge 가 아니며 가중 승격은 MEA-15 경로(DSR/PBO·분리 코호트·홀드아웃) 전에는 없다.",
    "층화(STRATIFIED) 층은 같은 forward 세션 안에서 태그 보유 후보와 나머지 후보를 비교한다 — 대조군은 러너가 발견한 후보이지 전 종목이 아니다.",
    "단측 상방 검정이다 — 하락 신호 태그가 유의하지 않은 것은 '하락 예측'을 뜻하지 않는다. 방향은 edge(MH 위험차)로 읽는다.",
    "VERDICT 층의 이항 p 는 같은 날 후보끼리의 상관을 무시해 과대 유의할 수 있다(레거시와 같은 한계) — 판단은 STRATIFIED 층.",
    "적중 = forward 세션 고가 기준(완벽한 장중 타이밍 상한) − 왕복비용 ≥ 5% — 실현 수익이 아니다.",
    "가격 단절(분할·권리락 등)이 낀 날은 UNKNOWN(PRICE_BREAK)으로 뺀다 — 레거시는 원주가로 그대로 채점했다.",
];

// ── cost ─────────────────────────────────────────────────────────────────────

/// The legacy KR measurement cost (`VerdictParams` defaults with the flat round trip injected).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KrMeasurementCost {
    /// Commission, % of notional, each side.
    pub commission_pct: f64,
    /// 증권거래세, % of notional, sell side.
    pub tax_pct: f64,
    /// The flat round trip (`DEFAULT_ROUND_TRIP_PCT`).
    pub flat_round_trip_pct: f64,
    /// `assumed_notional_krw`.
    pub assumed_notional: f64,
    /// `measurement_sigma_daily_bps`.
    pub sigma_daily_bps: f64,
    /// `measurement_spread_bps` (the liquid base).
    pub spread_bps: f64,
    /// `spread_tiers_bps`: (turnover upper bound, spread bps), ascending.
    pub spread_tiers: [(f64, f64); 3],
    /// `fallback_thin_turnover_krw`.
    pub fallback_thin_turnover: f64,
}

impl KrMeasurementCost {
    /// The legacy values (`models.py` `VerdictParams`, `cost_model.py` `KrCostModel`).
    pub fn legacy() -> KrMeasurementCost {
        let commission_pct = 0.015;
        let tax_pct = 0.20;
        let slippage_bps = 5.0;
        KrMeasurementCost {
            commission_pct,
            tax_pct,
            // `KrCostModel.round_trip_pct()`: commission ×2 + tax + 2 × slippage.
            flat_round_trip_pct: commission_pct * 2.0 + tax_pct + slippage_bps / 100.0 * 2.0,
            assumed_notional: 20_000_000.0,
            sigma_daily_bps: 200.0,
            spread_bps: 10.0,
            spread_tiers: [
                (5_000_000_000.0, 40.0),
                (10_000_000_000.0, 30.0),
                (50_000_000_000.0, 20.0),
            ],
            fallback_thin_turnover: 5_000_000_000.0,
        }
    }

    fn spread_for(&self, turnover: f64) -> f64 {
        for (upper, bps) in self.spread_tiers {
            if turnover < upper {
                return bps;
            }
        }
        self.spread_bps
    }

    fn size_aware_pct(&self, turnover: f64, spread_bps: f64) -> Result<f64> {
        let model = SizeAwareSlippageModel::default();
        let mut slip = 0.0;
        for _ in 0..2 {
            let bps = size_aware_slippage_bps(
                self.assumed_notional,
                turnover,
                self.sigma_daily_bps,
                spread_bps,
                true,
                &model,
            )
            .map_err(|e| invalid(format!("size-aware slippage: {e}")))?;
            slip += bps / 100.0;
        }
        Ok(self.commission_pct * 2.0 + self.tax_pct + slip)
    }

    /// `VerdictParams.round_trip_for(turnover)`.
    ///
    /// # Errors
    ///
    /// Only if the compiled-in constants violate the slippage kernel's contract.
    pub fn round_trip_for(&self, turnover: Option<f64>) -> Result<f64> {
        match turnover {
            Some(t) if t.is_finite() && t > 0.0 => self.size_aware_pct(t, self.spread_for(t)),
            _ => {
                let mut widest = self.spread_bps;
                for (_, bps) in self.spread_tiers {
                    if bps > widest {
                        widest = bps;
                    }
                }
                let thin = self.size_aware_pct(self.fallback_thin_turnover, widest)?;
                Ok(if thin > self.flat_round_trip_pct {
                    thin
                } else {
                    self.flat_round_trip_pct
                })
            }
        }
    }
}

/// `resolve_turnover_krw`: the official traded value when positive, else `close × volume` when
/// positive, else unknown.
pub fn resolve_turnover(official: Option<f64>, close: f64, volume: f64) -> Option<f64> {
    if let Some(v) = official
        && v.is_finite()
        && v > 0.0
    {
        return Some(v);
    }
    let cv = close * volume;
    (cv.is_finite() && cv > 0.0).then_some(cv)
}

/// The round trip a market's measurement charges.
#[derive(Clone, Debug)]
pub enum CostBasis {
    /// The legacy KR size-aware measurement cost.
    Kr(KrMeasurementCost),
    /// The runner's US schedule, both legs market.
    Us(UsCostModel),
}

impl CostBasis {
    /// The basis of `market` (`KR` | `US`).
    ///
    /// # Errors
    ///
    /// An unknown market, or a compiled-in schedule its own kernel refuses.
    pub fn of(market: &str) -> Result<CostBasis> {
        match market {
            "KR" => Ok(CostBasis::Kr(KrMeasurementCost::legacy())),
            "US" => UsCostModel::default_2026()
                .map(CostBasis::Us)
                .map_err(|e| invalid(format!("US cost model: {e}"))),
            other => Err(invalid(format!("unsupported market {other:?}"))),
        }
    }

    /// One sentence naming the basis (the run's head).
    pub fn describe(&self) -> String {
        match self {
            CostBasis::Kr(c) => format!(
                "KR 레거시 측정비용(size-aware): 수수료 {}%×2 + 거래세 {}% + 시장가 2다리(호가 tier 40/30/20/10bp 반폭 + taker 1bp + √(2천만원/거래대금)×200bp×0.5) · 거래대금 없음 = max(정액 {:.2}%, 50억 얇은 종목 하한)",
                c.commission_pct, c.tax_pct, c.flat_round_trip_pct
            ),
            CostBasis::Us(m) => format!(
                "US 러너 비용표 {}(수수료 양방향 + SEC fee + TAF/주(기준 종가) + 슬리피지 시장가 2다리) — 레거시 미장 측정 규약 없음",
                m.version().as_str()
            ),
        }
    }

    /// The round trip in % for a candidate whose reference session is `reference`.
    ///
    /// # Errors
    ///
    /// The cost kernels' refusals (a non-positive US reference price).
    pub fn round_trip_pct(&self, reference: &DayBar) -> Result<f64> {
        match self {
            CostBasis::Kr(c) => c.round_trip_for(resolve_turnover(
                reference.turnover,
                reference.close,
                reference.volume,
            )),
            CostBasis::Us(m) => {
                let price = Price::new(reference.close_raw, reference.scale)
                    .map_err(|e| invalid(format!("US reference price: {e}")))?;
                m.round_trip_pct(price, true, true)
                    .map_err(|e| invalid(format!("US round trip: {e}")))
            }
        }
    }
}

// ── the tape ─────────────────────────────────────────────────────────────────

/// One session of the market.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    /// Market-local date (`Date32`).
    pub day: i32,
    /// The session's open instant (its bar label), UTC ns.
    pub open_ns: i64,
}

/// One instrument's completed session, in currency units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DayBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
    /// Official traded value, when the source gave one.
    pub turnover: Option<f64>,
    /// The close in raw ticks and its scale (the US TAF reads it).
    pub close_raw: i64,
    pub scale: u8,
}

/// The sessions and the observed instruments' bars knowable at the run's as-of.
#[derive(Clone, Debug, Default)]
pub struct Tape {
    /// Ascending by day.
    pub sessions: Vec<Session>,
    /// Instrument → day → bar.
    pub bars: HashMap<String, BTreeMap<i32, DayBar>>,
    /// What the one-bar-per-session rule (`stock_lake::d1_session`, as of the run) dropped from
    /// the months read.
    pub d1_sessions: SessionReport,
    /// The D1 months of the window not on the tape, with why (`YYYY-MM` → `CODE: words`):
    /// [`MONTH_NO_GENERATION`] always; [`MONTH_QUARANTINED`] and [`MONTH_UNREADABLE`] only under
    /// [`MonthFailure::Report`] (under [`MonthFailure::Refuse`] they fail the run).
    pub d1_months_short: BTreeMap<String, String>,
}

/// [`Tape::d1_months_short`]: a month partition with no committed generation.
pub const MONTH_NO_GENERATION: &str = "NO_GENERATION";
/// [`Tape::d1_months_short`]: a month generation with files that do not verify (a file of another
/// column layout — e.g. one without the contracted `turnover` — is one).
pub const MONTH_QUARANTINED: &str = "QUARANTINED";
/// [`Tape::d1_months_short`]: a month whose read failed.
pub const MONTH_UNREADABLE: &str = "UNREADABLE";

/// What a D1 month that does not read whole does to a [`load_tape_with`] run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonthFailure {
    /// The run fails (the tag-edge verdicts: a month's sessions missing would bias every edge).
    Refuse,
    /// The month is left off the tape and named in [`Tape::d1_months_short`] (the AI measure: the
    /// windows that reach it read `BAR_MISSING`, the other months are measured — DESK-1101-RUN
    /// P1-9).
    Report,
}

impl Tape {
    /// Whether a month left off the tape ([`Tape::d1_months_short`]) lies between `from_day` and
    /// `to_day` (days since 1970-01-01, inclusive) — its sessions are missing from
    /// [`Tape::sessions`], so a span over it is not whole.
    #[must_use]
    pub fn spans_short_month(&self, from_day: i32, to_day: i32) -> bool {
        if self.d1_months_short.is_empty() {
            return false;
        }
        let (from, to) = (month_label(from_day), month_label(to_day));
        self.d1_months_short
            .keys()
            .any(|month| from.as_str() <= month.as_str() && month.as_str() <= to.as_str())
    }

    /// The first session opening at or after `anchor_ns`, and the one before it.
    fn forward_of(&self, anchor_ns: i64) -> (Option<&Session>, Option<&Session>) {
        let i = self.sessions.partition_point(|s| s.open_ns < anchor_ns);
        (
            self.sessions.get(i),
            i.checked_sub(1).and_then(|j| self.sessions.get(j)),
        )
    }

    /// The last session (the lake's as-of for this market).
    pub fn last_day(&self) -> Option<i32> {
        self.sessions.last().map(|s| s.day)
    }
}

// ── one observation ──────────────────────────────────────────────────────────

/// One tagged candidate to judge.
#[derive(Clone, Debug, PartialEq)]
pub struct Observation {
    pub candidate_id: String,
    pub instrument_id: String,
    pub strategy_id: String,
    pub decided_at_ns: i64,
    /// `screened_at_ns` (≥ the discovery).
    pub anchor_ns: i64,
    pub tags: Vec<String>,
}

/// How one observation came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Hit,
    Miss,
    Unknown,
    Pending,
    Untagged,
}

impl Outcome {
    /// Stable code.
    pub const fn code(self) -> &'static str {
        match self {
            Outcome::Hit => "HIT",
            Outcome::Miss => "MISS",
            Outcome::Unknown => "UNKNOWN",
            Outcome::Pending => "PENDING",
            Outcome::Untagged => "UNTAGGED",
        }
    }

    /// `Some(hit)` for a measured outcome, `None` for unknown (the legacy pair's `hit`).
    pub const fn hit(self) -> Option<bool> {
        match self {
            Outcome::Hit => Some(true),
            Outcome::Miss => Some(false),
            _ => None,
        }
    }
}

/// One judged observation.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub outcome: Outcome,
    pub reason: Option<&'static str>,
    pub forward_day: Option<i32>,
    pub reference_day: Option<i32>,
    pub reference_close: Option<f64>,
    pub forward_high: Option<f64>,
    pub upside_pct: Option<f64>,
    pub cost_pct: Option<f64>,
}

impl Judged {
    fn unknown(reason: &'static str, forward: &Session, reference: Option<&Session>) -> Judged {
        Judged {
            outcome: Outcome::Unknown,
            reason: Some(reason),
            forward_day: Some(forward.day),
            reference_day: reference.map(|s| s.day),
            reference_close: None,
            forward_high: None,
            upside_pct: None,
            cost_pct: None,
        }
    }

    /// `upside − cost`.
    pub fn net_upside_pct(&self) -> Option<f64> {
        Some(self.upside_pct? - self.cost_pct?)
    }
}

/// Judges one observation on `tape` (module doc, "One observation"). `kr` selects the price
/// break rule.
///
/// # Errors
///
/// The cost kernels' refusals.
pub fn judge(obs: &Observation, tape: &Tape, cost: &CostBasis, kr: bool) -> Result<Judged> {
    let (forward, reference) = tape.forward_of(obs.anchor_ns);
    let Some(forward) = forward else {
        return Ok(Judged {
            outcome: Outcome::Pending,
            reason: Some("FORWARD_NOT_KNOWABLE"),
            forward_day: None,
            reference_day: None,
            reference_close: None,
            forward_high: None,
            upside_pct: None,
            cost_pct: None,
        });
    };
    let Some(reference) = reference else {
        return Ok(Judged::unknown("NO_REFERENCE_SESSION", forward, None));
    };
    let lane = tape.bars.get(&obs.instrument_id);
    let fbar = lane.and_then(|l| l.get(&forward.day));
    let rbar = lane.and_then(|l| l.get(&reference.day));
    let (Some(fbar), Some(rbar)) = (fbar, rbar) else {
        let reason = if fbar.is_none() {
            "FORWARD_BAR_MISSING"
        } else {
            "REFERENCE_BAR_MISSING"
        };
        return Ok(Judged::unknown(reason, forward, Some(reference)));
    };
    // `run_tag_verdicts`: finite high/low and high ≥ low; then `compute_eod`: all positive.
    if !(fbar.high.is_finite() && fbar.low.is_finite()) || fbar.high < fbar.low {
        return Ok(Judged::unknown(
            "FORWARD_BAR_INVALID",
            forward,
            Some(reference),
        ));
    }
    let r = rbar.close;
    if !(r.is_finite() && r > 0.0 && fbar.high > 0.0 && fbar.low > 0.0) {
        return Ok(Judged::unknown(
            "NON_POSITIVE_PRICE",
            forward,
            Some(reference),
        ));
    }
    if is_series_break(kr, forward.open_ns, r, fbar.high, false)
        || is_series_break(kr, forward.open_ns, r, fbar.low, false)
    {
        return Ok(Judged::unknown("PRICE_BREAK", forward, Some(reference)));
    }
    let upside = (fbar.high - r) / r * 100.0;
    let cost_pct = cost.round_trip_pct(rbar)?;
    let hit = (upside - cost_pct) >= HIT_THRESHOLD_PCT;
    Ok(Judged {
        outcome: if hit { Outcome::Hit } else { Outcome::Miss },
        reason: None,
        forward_day: Some(forward.day),
        reference_day: Some(reference.day),
        reference_close: Some(r),
        forward_high: Some(fbar.high),
        upside_pct: Some(upside),
        cost_pct: Some(cost_pct),
    })
}

// ── VERDICT layer (`build_tag_report`) ───────────────────────────────────────

/// One measurable candidate as the two layers read it: its tags present and undecided, its
/// forward session and instrument, and its outcome (`None` = unknown).
#[derive(Clone, Debug, PartialEq)]
pub struct Pair<'a> {
    pub instrument_id: &'a str,
    pub forward_day: i32,
    pub tags: &'a [String],
    pub undecided: &'a [String],
    pub hit: Option<bool>,
}

impl Pair<'_> {
    /// Whether `tag` is judged on this candidate (module doc, "Gated tag families"): always for
    /// a base tag; for a gated tag, the gate present and the tag itself not undecided.
    pub fn judged_for(&self, tag: &str) -> bool {
        decided_gate(tag).is_none_or(|gate| {
            self.tags.iter().any(|t| t == gate) && !self.undecided.iter().any(|t| t == tag)
        })
    }
}

/// One tag of the VERDICT layer (`TagStat`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VerdictRow {
    pub tag: String,
    pub n: u64,
    pub hits: u64,
    pub hit_rate: f64,
    pub lift: Option<f64>,
    pub p_value: Option<f64>,
    pub q_value: Option<f64>,
    pub significant: bool,
}

/// The VERDICT layer (`TagReport`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VerdictReport {
    pub candidate_dates: usize,
    pub total_candidates: usize,
    pub known: usize,
    pub unknown: usize,
    pub overall_hits: u64,
    pub overall_hit_rate: Option<f64>,
    pub per_tag: Vec<VerdictRow>,
}

/// `build_tag_report(pairs)` with BHY at [`FDR_LEVEL`] within each [`fdr_family`]; a gated tag
/// ([`decided_gate`]) is tested against the hit rate of the candidates judged for it
/// ([`Pair::judged_for`]).
///
/// # Errors
///
/// A kernel refusal (an impossible baseline rate).
pub fn verdict_report(pairs: &[Pair<'_>]) -> Result<VerdictReport> {
    let known: Vec<&Pair<'_>> = pairs.iter().filter(|p| p.hit.is_some()).collect();
    let overall_hits = known.iter().filter(|p| p.hit == Some(true)).count() as u64;
    let overall_rate = (!known.is_empty()).then(|| overall_hits as f64 / known.len() as f64);
    let mut tag_n: BTreeMap<&str, u64> = BTreeMap::new();
    let mut tag_hits: BTreeMap<&str, u64> = BTreeMap::new();
    for pair in &known {
        let distinct: BTreeSet<&str> = pair.tags.iter().map(String::as_str).collect();
        for tag in distinct {
            *tag_n.entry(tag).or_insert(0) += 1;
            if pair.hit == Some(true) {
                *tag_hits.entry(tag).or_insert(0) += 1;
            }
        }
    }
    // Tags in sorted order (the FDR alignment order).
    let tags: Vec<&str> = tag_n.keys().copied().collect();
    // The baseline of a gated tag: the hit rate of the known candidates judged for it (per tag:
    // the selection rules go undecided one by one).
    let mut gated_rate: BTreeMap<&str, Option<f64>> = BTreeMap::new();
    for tag in tags.iter().filter(|t| decided_gate(t).is_some()) {
        let judged: Vec<&&Pair<'_>> = known.iter().filter(|p| p.judged_for(tag)).collect();
        let hits = judged.iter().filter(|p| p.hit == Some(true)).count();
        gated_rate.insert(
            tag,
            (!judged.is_empty()).then(|| hits as f64 / judged.len() as f64),
        );
    }
    let baseline = |tag: &str| {
        decided_gate(tag).map_or(overall_rate, |_| gated_rate.get(tag).copied().flatten())
    };
    let mut p_by: Vec<Option<f64>> = Vec::with_capacity(tags.len());
    for tag in &tags {
        // A gate itself (`SCAN_SETUP_SCANNED`, `SELECT_QUALITY_JUDGED`) is its own baseline: no
        // test (79 review).
        let own_gate = decided_gate(tag) == Some(*tag);
        p_by.push(match baseline(tag).filter(|_| !own_gate) {
            None => None,
            Some(rate) => Some(
                binomial_sf_ge(
                    tag_hits.get(tag).copied().unwrap_or(0) as i64,
                    tag_n[tag] as i64,
                    rate,
                )
                .map_err(|e| invalid(format!("binomial: {e}")))?,
            ),
        });
    }
    let families: Vec<&'static str> = tags.iter().map(|t| fdr_family(t)).collect();
    let q_by = qvalues_by_family(&p_by, &families)?;
    let mut rows: Vec<VerdictRow> = tags
        .iter()
        .enumerate()
        .map(|(i, tag)| {
            let n = tag_n[tag];
            let hits = tag_hits.get(tag).copied().unwrap_or(0);
            let rate = hits as f64 / n as f64;
            VerdictRow {
                tag: (*tag).to_owned(),
                n,
                hits,
                hit_rate: rate,
                lift: baseline(tag).filter(|r| *r != 0.0).map(|r| rate / r),
                p_value: p_by[i],
                q_value: q_by[i],
                significant: q_by[i].is_some_and(|q| q <= FDR_LEVEL),
            }
        })
        .collect();
    // `sort(key=(significant, lift or -1.0, n), reverse=True)` — stable.
    rows.sort_by(|a, b| {
        let ka = (a.significant, a.lift.unwrap_or(-1.0), a.n);
        let kb = (b.significant, b.lift.unwrap_or(-1.0), b.n);
        kb.0.cmp(&ka.0)
            .then(kb.1.partial_cmp(&ka.1).unwrap_or(std::cmp::Ordering::Equal))
            .then(kb.2.cmp(&ka.2))
    });
    let dates: BTreeSet<i32> = pairs.iter().map(|p| p.forward_day).collect();
    Ok(VerdictReport {
        candidate_dates: dates.len(),
        total_candidates: pairs.len(),
        known: known.len(),
        unknown: pairs.len() - known.len(),
        overall_hits,
        overall_hit_rate: overall_rate,
        per_tag: rows,
    })
}

// ── STRATIFIED layer (`measure_tag_edges`) ───────────────────────────────────

/// One registered tag of the STRATIFIED layer (`TagEdgeRow`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EdgeRow {
    pub tag: String,
    pub family: String,
    pub n_days: usize,
    pub n_informative: usize,
    pub treat_n: u64,
    pub treat_hits: u64,
    pub control_n: u64,
    pub control_hits: u64,
    pub pooled_treat_rate: Option<f64>,
    pub pooled_control_rate: Option<f64>,
    pub edge: Option<f64>,
    pub odds_ratio_mh: Option<f64>,
    pub p_value: Option<f64>,
    pub q_value: Option<f64>,
    pub significant: bool,
    pub all_days_zero_treatment: bool,
}

/// The STRATIFIED layer (`TagEdgeReport`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EdgeReport {
    pub label: &'static str,
    pub fdr_method: &'static str,
    pub fdr_level: f64,
    pub n_tags: usize,
    /// Tags with a computable p, over every FDR family.
    pub n_tags_in_fdr_family: usize,
    /// The same per [`fdr_family`].
    pub fdr_families: BTreeMap<&'static str, usize>,
    pub n_significant: usize,
    pub rows: Vec<EdgeRow>,
}

/// One (forward session, instrument) observation of a tag: treated, gated, first known hit.
type Observed = (bool, bool, Option<bool>);

/// `compute_tag_stratified`: one 2×2 stratum per forward session with a known outcome. A gated
/// tag ([`decided_gate`]) counts only the (session, instrument) observations judged for it
/// ([`Pair::judged_for`]).
fn strata_of(pairs: &[Pair<'_>], tag: &str) -> Vec<Stratum> {
    // (day, instrument) → (treated, judged, hit); OR over treatment and judgement, first known hit.
    let mut by_day: BTreeMap<i32, HashMap<&str, Observed>> = BTreeMap::new();
    for pair in pairs {
        let treated = pair.tags.iter().any(|t| t == tag);
        let gated = pair.judged_for(tag);
        let day = by_day.entry(pair.forward_day).or_default();
        match day.get_mut(pair.instrument_id) {
            None => {
                day.insert(pair.instrument_id, (treated, gated, pair.hit));
            }
            Some(prior) => {
                prior.0 = prior.0 || treated;
                prior.1 = prior.1 || gated;
                if prior.2.is_none() {
                    prior.2 = pair.hit;
                }
            }
        }
    }
    let mut strata = Vec::new();
    for day in by_day.values() {
        let (mut a, mut b, mut c, mut d) = (0_u64, 0_u64, 0_u64, 0_u64);
        for (treated, _, hit) in day.values().filter(|(_, gated, _)| *gated) {
            match (treated, hit) {
                (_, None) => {}
                (true, Some(true)) => a += 1,
                (true, Some(false)) => b += 1,
                (false, Some(true)) => c += 1,
                (false, Some(false)) => d += 1,
            }
        }
        if a + b + c + d > 0 {
            strata.push((a, b, c, d));
        }
    }
    strata
}

/// `measure_tag_edges(pairs, tags=registry)` with BHY at [`FDR_LEVEL`] within each
/// [`fdr_family`]; `registry` is `(tag, family)` in order (duplicates dropped, first kept).
///
/// # Errors
///
/// A kernel refusal.
pub fn edge_report(pairs: &[Pair<'_>], registry: &[(&str, &str)]) -> Result<EdgeReport> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    let ordered: Vec<(&str, &str)> = registry
        .iter()
        .filter(|(t, _)| seen.insert(t))
        .copied()
        .collect();
    let results: Vec<_> = ordered
        .iter()
        .map(|(tag, _)| stratified_2x2_test(&strata_of(pairs, tag), MIN_INFORMATIVE_STRATA))
        .collect();
    let pvals: Vec<Option<f64>> = results.iter().map(|r| r.p_value).collect();
    let families: Vec<&'static str> = ordered.iter().map(|(tag, _)| fdr_family(tag)).collect();
    let q_by = qvalues_by_family(&pvals, &families)?;
    let mut fdr_families: BTreeMap<&'static str, usize> = BTreeMap::new();
    for (family, p) in families.iter().zip(&pvals) {
        if p.is_some() {
            *fdr_families.entry(family).or_insert(0) += 1;
        }
    }
    let mut rows: Vec<EdgeRow> = ordered
        .iter()
        .enumerate()
        .map(|(i, (tag, family))| {
            let r = &results[i];
            EdgeRow {
                tag: (*tag).to_owned(),
                family: (*family).to_owned(),
                n_days: r.n_strata,
                n_informative: r.n_informative,
                treat_n: r.treat_n,
                treat_hits: r.treat_hits,
                control_n: r.control_n,
                control_hits: r.control_hits,
                pooled_treat_rate: r.pooled_treat_rate,
                pooled_control_rate: r.pooled_control_rate,
                edge: r.risk_diff_mh,
                odds_ratio_mh: r.odds_ratio_mh,
                p_value: r.p_value,
                q_value: q_by[i],
                significant: q_by[i].is_some_and(|q| q <= FDR_LEVEL),
                all_days_zero_treatment: r.n_strata > 0 && r.treat_n == 0,
            }
        })
        .collect();
    // `_sort_key`: significant first, then edge descending (None last), then tag.
    rows.sort_by(|a, b| {
        let key = |r: &EdgeRow| (u8::from(!r.significant), -(r.edge.unwrap_or(-1e9)));
        let (ka, kb) = (key(a), key(b));
        ka.0.cmp(&kb.0)
            .then(ka.1.partial_cmp(&kb.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.tag.cmp(&b.tag))
    });
    Ok(EdgeReport {
        label: EDGE_LABEL,
        fdr_method: FDR_METHOD,
        fdr_level: FDR_LEVEL,
        n_tags: ordered.len(),
        n_tags_in_fdr_family: fdr_families.values().sum(),
        fdr_families,
        n_significant: rows.iter().filter(|r| r.significant).count(),
        rows,
    })
}

// ── reading the runner's rows ────────────────────────────────────────────────

/// What one runtime state file gave.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RuntimeSource {
    pub path: String,
    /// `OK` | `MISSING` | `NOT_READY` | `UNREADABLE`.
    pub status: &'static str,
    pub generation: Option<i64>,
    /// Rows of the market read.
    pub rows: usize,
    pub reason: Option<String>,
}

/// Reads every `candidate_tag` row of `market` from the `runtime.sqlite` under each state
/// directory, read-only. A file that is absent, older than generation [`TAG_GENERATION`] or
/// unreadable gives no rows and says why.
pub fn read_tag_rows(
    state_dirs: &[PathBuf],
    market: &str,
) -> (Vec<CandidateTagsDoc>, Vec<RuntimeSource>) {
    let mut docs = Vec::new();
    let mut sources = Vec::new();
    for dir in state_dirs {
        let db = dir.join("runtime.sqlite");
        let mut source = RuntimeSource {
            path: db.display().to_string(),
            status: "OK",
            generation: None,
            rows: 0,
            reason: None,
        };
        if !db.is_file() {
            source.status = "MISSING";
            source.reason = Some("runtime.sqlite 없음 — 러너가 이 상태 폴더에 쓰지 않음".into());
            sources.push(source);
            continue;
        }
        match read_one(&db, market) {
            Ok((generation, rows)) => {
                source.generation = Some(generation);
                match rows {
                    None if generation >= TAG_RETIRED_GENERATION => {
                        source.status = "NOT_READY";
                        source.reason = Some(format!(
                            "러너 기록 세대 {generation} — 후보 태그 표(candidate_tag)는 세대 {TAG_RETIRED_GENERATION} 에서 퇴역(A·B 후보 카드는 candidate_day)"
                        ));
                    }
                    None => {
                        source.status = "NOT_READY";
                        source.reason = Some(format!(
                            "러너 기록 세대 {generation} — 후보 태그 표(candidate_tag)는 세대 {TAG_GENERATION} 부터(새 러너 배포 뒤 쌓임)"
                        ));
                    }
                    Some(rows) => {
                        source.rows = rows.len();
                        docs.extend(rows);
                    }
                }
            }
            Err(error) => {
                source.status = "UNREADABLE";
                source.reason = Some(format!("러너 기록을 읽지 못함 — {error}"));
            }
        }
        sources.push(source);
    }
    docs.sort_by(|a, b| a.candidate_id.cmp(&b.candidate_id));
    docs.dedup_by(|a, b| a.candidate_id == b.candidate_id);
    (docs, sources)
}

fn read_one(db: &Path, market: &str) -> Result<(i64, Option<Vec<CandidateTagsDoc>>)> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(std::time::Duration::from_millis(500))?;
    let generation: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    let has_table: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'candidate_tag')",
        [],
        |row| row.get(0),
    )?;
    if generation < TAG_GENERATION || !has_table {
        return Ok((generation, None));
    }
    let mut statement = conn
        .prepare("SELECT tags_json FROM candidate_tag WHERE market = ?1 ORDER BY candidate_id")?;
    let texts = statement
        .query_map([market], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    let mut docs = Vec::with_capacity(texts.len());
    for text in texts {
        let doc: CandidateTagsDoc = serde_json::from_str(&text)
            .map_err(|e| invalid(format!("candidate_tag.tags_json: {e}")))?;
        if doc.schema != CANDIDATE_TAGS_SCHEMA {
            return Err(invalid(format!(
                "candidate_tag {}: schema {:?}",
                doc.candidate_id, doc.schema
            )));
        }
        docs.push(doc);
    }
    Ok((generation, Some(docs)))
}

// ── reading the bars ─────────────────────────────────────────────────────────

/// The market's sessions from the month of `from_day` (less one month) on, and the bars of
/// `instruments`, every bar knowable at `as_of_ns` ([`load_tape_with`] [`MonthFailure::Refuse`]).
///
/// # Errors
///
/// A lake read that fails or a month whose committed files do not verify.
pub fn load_tape(
    canonical_root: &Path,
    market: &str,
    from_day: i32,
    instruments: &BTreeSet<String>,
    as_of_ns: i64,
) -> Result<Tape> {
    load_tape_with(
        canonical_root,
        market,
        from_day,
        instruments,
        as_of_ns,
        MonthFailure::Refuse,
    )
}

/// [`load_tape`] with what a month that does not read whole does (`months`).
///
/// # Errors
///
/// The month listing fails; under [`MonthFailure::Refuse`] also a month's read that fails or
/// whose committed files do not verify.
pub fn load_tape_with(
    canonical_root: &Path,
    market: &str,
    from_day: i32,
    instruments: &BTreeSet<String>,
    as_of_ns: i64,
    months: MonthFailure,
) -> Result<Tape> {
    let tz = market_tz(market)?;
    let first_month = month_label(from_day.saturating_sub(31 * MONTH_MARGIN));
    // (day → ts → instruments with a positive close) for the session probe.
    let mut counts: BTreeMap<i32, BTreeMap<i64, usize>> = BTreeMap::new();
    let mut lanes: HashMap<String, BTreeMap<i32, (u32, DayBar)>> = HashMap::new();
    let mut d1_sessions = SessionReport::default();
    let mut d1_months_short: BTreeMap<String, String> = BTreeMap::new();
    for month in month_partitions(canonical_root, market)? {
        let label = month.trim_start_matches("period=");
        if label < first_month.as_str() {
            continue;
        }
        let partition = format!("market={market}/tf=D1/{month}");
        let dir = layout::partition_dir(canonical_root, BARS_DATASET, &partition)?;
        let current = match layout::read_current(&dir) {
            Ok(current) => current,
            Err(e) if months == MonthFailure::Report => {
                d1_months_short.insert(
                    label.to_owned(),
                    format!("{MONTH_UNREADABLE}: {e} — 이 달 세션은 테이프에 없음"),
                );
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        if current.is_none() {
            d1_months_short.insert(
                label.to_owned(),
                format!("{MONTH_NO_GENERATION}: 커밋된 세대 없음 — 이 달 세션은 테이프에 없음"),
            );
            continue;
        }
        let read = match read_d1_partition(
            canonical_root,
            BARS_DATASET,
            &partition,
            Verify::Sha256,
            Some(as_of_ns),
        ) {
            Ok(read) => read,
            Err(e) if months == MonthFailure::Report => {
                d1_months_short.insert(
                    label.to_owned(),
                    format!("{MONTH_UNREADABLE}: {e} — 이 달 세션은 테이프에 없음"),
                );
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let outcome = read.outcome;
        if let Some(first) = outcome.quarantined.first() {
            if months == MonthFailure::Report {
                d1_months_short.insert(
                    label.to_owned(),
                    format!(
                        "{MONTH_QUARANTINED}: 세대 {} 의 파일 {}개가 검증되지 않음({}: {}) — 이 달 세션은 테이프에 없음",
                        outcome.generation,
                        outcome.quarantined.len(),
                        first.path,
                        first.reason
                    ),
                );
                continue;
            }
            return Err(invalid(format!(
                "bars/{partition}: generation {} has files that do not verify — the sessions of this month cannot be read",
                outcome.generation
            )));
        }
        d1_sessions.absorb(read.sessions);
        for batch in &outcome.batches {
            let ids = column::<StringArray>(batch, "instrument_id")?;
            let ts = column::<Int64Array>(batch, "ts_ns")?;
            let open = column::<Int64Array>(batch, "open")?;
            let high = column::<Int64Array>(batch, "high")?;
            let low = column::<Int64Array>(batch, "low")?;
            let close = column::<Int64Array>(batch, "close")?;
            let volume = column::<Int64Array>(batch, "volume")?;
            let turnover = column::<Int64Array>(batch, "turnover")?;
            let scale = column::<UInt8Array>(batch, "price_scale")?;
            let available = column::<Int64Array>(batch, "pit_available_at_ns")?;
            let revision = column::<UInt32Array>(batch, "revision")?;
            for i in 0..batch.num_rows() {
                if available.value(i) > as_of_ns {
                    continue;
                }
                let Some(date) = session_date(tz, ts.value(i)) else {
                    continue;
                };
                let day = crate::time::date32(date);
                if close.value(i) > 0 {
                    *counts
                        .entry(day)
                        .or_default()
                        .entry(ts.value(i))
                        .or_insert(0) += 1;
                }
                let id = ids.value(i);
                if !instruments.contains(id) {
                    continue;
                }
                let s = scale.value(i);
                let unit = 10f64.powi(i32::from(s));
                let bar = DayBar {
                    open: open.value(i) as f64 / unit,
                    high: high.value(i) as f64 / unit,
                    low: low.value(i) as f64 / unit,
                    close: close.value(i) as f64 / unit,
                    volume: volume.value(i) as f64,
                    turnover: crate::table::opt_i64(turnover, i).map(|t| t as f64 / unit),
                    close_raw: close.value(i),
                    scale: s,
                };
                let lane = lanes.entry(id.to_string()).or_default();
                match lane.get(&day) {
                    Some((held, _)) if *held > revision.value(i) => {}
                    _ => {
                        lane.insert(day, (revision.value(i), bar));
                    }
                }
            }
        }
    }
    let sessions = counts
        .into_iter()
        .filter_map(|(day, labels)| {
            let total: usize = labels.values().sum();
            // The label most bars of the day carry is the session's open.
            let (open_ns, _) = labels
                .iter()
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))?;
            (total >= MIN_SESSION_INSTRUMENTS).then_some(Session {
                day,
                open_ns: *open_ns,
            })
        })
        .collect();
    let bars = lanes
        .into_iter()
        .map(|(id, lane)| (id, lane.into_iter().map(|(d, (_, b))| (d, b)).collect()))
        .collect();
    Ok(Tape {
        sessions,
        bars,
        d1_sessions,
        d1_months_short,
    })
}

// ── one market's run ─────────────────────────────────────────────────────────

/// One observation row of the run (a tag row and its outcome).
#[derive(Clone, Debug, PartialEq)]
pub struct ObsRow {
    pub doc: CandidateTagsDoc,
    pub anchor_ns: i64,
    pub judged: Judged,
}

/// One market's run.
#[derive(Clone, Debug)]
pub struct MarketRun {
    pub market: String,
    pub as_of_ns: i64,
    pub as_of_day: i32,
    pub computed_at_ns: i64,
    pub sources: Vec<RuntimeSource>,
    pub cost: String,
    pub observations: Vec<ObsRow>,
    pub verdict: Option<VerdictReport>,
    pub edges: Option<EdgeReport>,
    pub lake_last_day: Option<i32>,
    pub sessions: usize,
    pub blank_reason: Option<String>,
    /// What the one-bar-per-session rule dropped from the tape's months ([`Tape::d1_sessions`]).
    pub d1_sessions: SessionReport,
}

fn count_by<'a>(items: impl Iterator<Item = &'a str>) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for item in items {
        *out.entry(item.to_string()).or_insert(0) += 1;
    }
    out
}

impl MarketRun {
    /// The run's head (`HEAD.head_json`).
    pub fn head(&self) -> Value {
        let measurable: Vec<&ObsRow> = self
            .observations
            .iter()
            .filter(|o| {
                matches!(
                    o.judged.outcome,
                    Outcome::Hit | Outcome::Miss | Outcome::Unknown
                )
            })
            .collect();
        let verdict = self.verdict.as_ref();
        let edges = self.edges.as_ref();
        json!({
            "rule": TAG_EDGE_RULE,
            "label": format!("{}_tag_edge", self.market),
            "market": self.market,
            "as_of_ns": self.as_of_ns,
            "as_of_date": date_label(self.as_of_day),
            "computed_at_ns": self.computed_at_ns,
            "obs_rows": self.observations.len(),
            "fdr_method": FDR_METHOD,
            "fdr_level": FDR_LEVEL,
            "hit_threshold_pct": HIT_THRESHOLD_PCT,
            "min_informative_strata": MIN_INFORMATIVE_STRATA,
            "min_session_instruments": MIN_SESSION_INSTRUMENTS,
            "cost_basis": self.cost,
            "forward_rule": "anchor = 스크린 계산 시각(screened_at) · forward = 그 뒤 처음 여는 세션 · 기준 = 그 앞 세션 종가 · 적중 = (forward 고가 − 기준 종가)/기준 종가 − 왕복비용 ≥ 5%",
            "lake_last_session": self.lake_last_day.map(date_label),
            "sessions": self.sessions,
            "runtime_sources": self.sources,
            "tag_rows": count_by(self.observations.iter().map(|o| o.doc.status.code())),
            "tag_rules": self.observations.iter().map(|o| o.doc.rule.as_str()).collect::<BTreeSet<_>>(),
            "strategies": self.observations.iter().map(|o| o.doc.strategy_id.as_str()).collect::<BTreeSet<_>>(),
            "outcomes": count_by(self.observations.iter().map(|o| o.judged.outcome.code())),
            "unknown_reasons": count_by(self.observations.iter().filter(|o| o.judged.outcome == Outcome::Unknown).filter_map(|o| o.judged.reason)),
            "excluded_pending_forward": self.observations.iter().filter(|o| o.judged.outcome == Outcome::Pending).count(),
            "candidate_dates": verdict.map(|v| v.candidate_dates),
            "total_candidates": measurable.len(),
            "known": verdict.map(|v| v.known),
            "unknown": verdict.map(|v| v.unknown),
            "overall_hits": verdict.map(|v| v.overall_hits),
            "overall_hit_rate": verdict.and_then(|v| v.overall_hit_rate),
            "verdict_n_tags": verdict.map(|v| v.per_tag.len()),
            "verdict_n_significant": verdict.map(|v| v.per_tag.iter().filter(|r| r.significant).count()),
            "edge_label": EDGE_LABEL,
            "n_tags": edges.map(|e| e.n_tags),
            "n_tags_in_fdr_family": edges.map(|e| e.n_tags_in_fdr_family),
            "fdr_families": edges.map(|e| &e.fdr_families),
            "setup_rule": "scan-setup·select_quality 태그 = 각자 FDR 가족 · 그 태그가 판정된 후보(관문 SCAN_SETUP_SCANNED / SELECT_QUALITY_JUDGED 있음 ∧ 그 태그 미판정 아님)만 두 집단에 · 셋업 가족은 이 빌드의 태그 규칙 판으로 쓰인 행만(다른 판의 행은 셋업 태그를 떼고 판정)",
            "n_significant": edges.map(|e| e.n_significant),
            "blank_reason": self.blank_reason,
            "caveats": CAVEATS,
        })
    }
}

/// Measures `market`: the tag rows of `state_dirs`, the canonical lake's bars knowable at
/// `as_of_ns`; `computed_at_ns` stamps the rows.
///
/// # Errors
///
/// A lake read that fails, or a kernel refusal. Missing or old runtime files are not errors —
/// the run says so in its blank reason.
pub fn run_market(
    canonical_root: &Path,
    state_dirs: &[PathBuf],
    market: &str,
    as_of_ns: i64,
    computed_at_ns: i64,
) -> Result<MarketRun> {
    let tz = market_tz(market)?;
    let cost = CostBasis::of(market)?;
    let as_of_day = session_date(tz, as_of_ns)
        .map(crate::time::date32)
        .ok_or_else(|| invalid(format!("as-of {as_of_ns} out of range")))?;
    let (docs, sources) = read_tag_rows(state_dirs, market);
    let mut run = MarketRun {
        market: market.to_string(),
        as_of_ns,
        as_of_day,
        computed_at_ns,
        sources,
        cost: cost.describe(),
        observations: Vec::new(),
        verdict: None,
        edges: None,
        lake_last_day: None,
        sessions: 0,
        blank_reason: None,
        d1_sessions: SessionReport::default(),
    };
    // Rows written after the as-of are not knowable to this run.
    let docs: Vec<CandidateTagsDoc> = docs
        .into_iter()
        .filter(|d| d.screened_at_ns.max(d.decided_at_ns) <= as_of_ns)
        .collect();
    if docs.is_empty() {
        run.blank_reason = Some(
            run.sources
                .iter()
                .filter_map(|s| s.reason.clone())
                .next()
                .unwrap_or_else(|| {
                    if state_dirs.is_empty() {
                        "러너 상태 폴더 미지정(--runtime-state) — 후보 태그를 읽을 곳이 없음".into()
                    } else {
                        format!(
                            "{market} 후보 태그 행 없음 — 러너가 이 시장 후보를 아직 태그하지 않음"
                        )
                    }
                }),
        );
        return Ok(run);
    }
    let instruments: BTreeSet<String> = docs.iter().map(|d| d.instrument_id.clone()).collect();
    let earliest = docs
        .iter()
        .map(|d| d.screened_at_ns.max(d.decided_at_ns))
        .min()
        .unwrap_or(as_of_ns);
    let from_day = session_date(tz, earliest)
        .map(crate::time::date32)
        .unwrap_or(as_of_day);
    let tape = load_tape(canonical_root, market, from_day, &instruments, as_of_ns)?;
    run.lake_last_day = tape.last_day();
    run.sessions = tape.sessions.len();
    run.d1_sessions = tape.d1_sessions.clone();
    let kr = market == "KR";
    for doc in docs {
        let anchor_ns = doc.screened_at_ns.max(doc.decided_at_ns);
        let judged = if doc.status == TagStatus::Tagged {
            let obs = Observation {
                candidate_id: doc.candidate_id.clone(),
                instrument_id: doc.instrument_id.clone(),
                strategy_id: doc.strategy_id.clone(),
                decided_at_ns: doc.decided_at_ns,
                anchor_ns,
                tags: doc.tags.iter().map(|t| t.tag.clone()).collect(),
            };
            judge(&obs, &tape, &cost, kr)?
        } else {
            Judged {
                outcome: Outcome::Untagged,
                reason: Some(doc.status.code()),
                forward_day: None,
                reference_day: None,
                reference_close: None,
                forward_high: None,
                upside_pct: None,
                cost_pct: None,
            }
        };
        run.observations.push(ObsRow {
            doc,
            anchor_ns,
            judged,
        });
    }
    let tags: Vec<Vec<String>> = run
        .observations
        .iter()
        .map(|o| judged_tags(&o.doc))
        .collect();
    let undecided: Vec<Vec<String>> = run
        .observations
        .iter()
        .map(|o| o.doc.undecided.iter().map(|t| t.tag.clone()).collect())
        .collect();
    let pairs: Vec<Pair<'_>> = run
        .observations
        .iter()
        .zip(tags.iter().zip(&undecided))
        .filter(|(o, _)| {
            matches!(
                o.judged.outcome,
                Outcome::Hit | Outcome::Miss | Outcome::Unknown
            )
        })
        .filter_map(|(o, (tags, undecided))| {
            Some(Pair {
                instrument_id: &o.doc.instrument_id,
                forward_day: o.judged.forward_day?,
                tags,
                undecided,
                hit: o.judged.outcome.hit(),
            })
        })
        .collect();
    let verdict = verdict_report(&pairs)?;
    let edges = edge_report(&pairs, &registry())?;
    if verdict.known == 0 {
        run.blank_reason = Some(format!(
            "판정 가능한 후보 없음 — 태그 행 {}건 중 forward 세션 미도래 {}건·판정 불가 {}건·태그 없음 {}건",
            run.observations.len(),
            run.observations
                .iter()
                .filter(|o| o.judged.outcome == Outcome::Pending)
                .count(),
            verdict.unknown,
            run.observations
                .iter()
                .filter(|o| o.judged.outcome == Outcome::Untagged)
                .count(),
        ));
    }
    run.verdict = Some(verdict);
    run.edges = Some(edges);
    Ok(run)
}

// ── the datasets ─────────────────────────────────────────────────────────────

/// Partition of both datasets.
pub fn partition(market: &str) -> String {
    format!("market={market}")
}

/// `tag_edge_obs.v1` rows of a run.
///
/// # Errors
///
/// A row the schema refuses.
pub fn obs_batch(run: &MarketRun) -> Result<RecordBatch> {
    let table = Table::new(tag_edge_obs_schema_v1());
    let mut rows = Vec::with_capacity(run.observations.len());
    for o in &run.observations {
        let mut c = table.row();
        let j = &o.judged;
        table.set(&mut c, "market", Cell::Str(run.market.clone()))?;
        table.set(&mut c, "as_of_date", Cell::Date(run.as_of_day))?;
        table.set(&mut c, "rule", Cell::Str(TAG_EDGE_RULE.into()))?;
        table.set(
            &mut c,
            "candidate_id",
            Cell::Str(o.doc.candidate_id.clone()),
        )?;
        table.set(
            &mut c,
            "instrument_id",
            Cell::Str(o.doc.instrument_id.clone()),
        )?;
        table.set(&mut c, "strategy_id", Cell::Str(o.doc.strategy_id.clone()))?;
        table.set(&mut c, "tag_status", Cell::Str(o.doc.status.code().into()))?;
        table.set(&mut c, "tag_rule", Cell::Str(o.doc.rule.clone()))?;
        table.set(&mut c, "decided_at_ns", Cell::I64(o.doc.decided_at_ns))?;
        table.set(&mut c, "anchor_at_ns", Cell::I64(o.anchor_ns))?;
        table.set(&mut c, "outcome", Cell::Str(j.outcome.code().into()))?;
        table.set(&mut c, "reason", Cell::opt_str(j.reason))?;
        table.set(&mut c, "forward_date", Cell::opt_date(j.forward_day))?;
        table.set(&mut c, "reference_date", Cell::opt_date(j.reference_day))?;
        table.set(&mut c, "reference_close", Cell::opt_f64(j.reference_close))?;
        table.set(&mut c, "forward_high", Cell::opt_f64(j.forward_high))?;
        table.set(&mut c, "upside_pct", Cell::opt_f64(j.upside_pct))?;
        table.set(&mut c, "cost_pct", Cell::opt_f64(j.cost_pct))?;
        table.set(&mut c, "net_upside_pct", Cell::opt_f64(j.net_upside_pct()))?;
        table.set(
            &mut c,
            "tags",
            Cell::StrList(o.doc.tags.iter().map(|t| t.tag.clone()).collect()),
        )?;
        table.set(
            &mut c,
            "undecided",
            Cell::StrList(o.doc.undecided.iter().map(|t| t.tag.clone()).collect()),
        )?;
        table.set(&mut c, "computed_at_ns", Cell::I64(run.computed_at_ns))?;
        rows.push(c);
    }
    table.batch(&rows)
}

fn i32_of(v: u64) -> Cell {
    Cell::opt_i32(i32::try_from(v).ok())
}

/// `tag_edge_stats.v1` rows of a run: the head, then the VERDICT and STRATIFIED rows in order.
///
/// # Errors
///
/// A row the schema refuses.
pub fn stats_batch(run: &MarketRun) -> Result<RecordBatch> {
    let table = Table::new(tag_edge_stats_schema_v1());
    let base = |layer: &str, rank: i32| -> Result<Vec<Cell>> {
        let mut c = table.row();
        table.set(&mut c, "market", Cell::Str(run.market.clone()))?;
        table.set(&mut c, "as_of_date", Cell::Date(run.as_of_day))?;
        table.set(&mut c, "rule", Cell::Str(TAG_EDGE_RULE.into()))?;
        table.set(&mut c, "layer", Cell::Str(layer.into()))?;
        table.set(&mut c, "rank", Cell::I32(rank))?;
        table.set(&mut c, "fdr_method", Cell::Str(FDR_METHOD.into()))?;
        table.set(&mut c, "fdr_level", Cell::F64(FDR_LEVEL))?;
        table.set(&mut c, "computed_at_ns", Cell::I64(run.computed_at_ns))?;
        Ok(c)
    };
    let mut rows = Vec::new();
    let mut head = base("HEAD", 0)?;
    table.set(&mut head, "head_json", Cell::Str(run.head().to_string()))?;
    rows.push(head);
    if let Some(verdict) = &run.verdict {
        for (i, r) in verdict.per_tag.iter().enumerate() {
            let mut c = base("VERDICT", i32::try_from(i + 1).unwrap_or(i32::MAX))?;
            table.set(&mut c, "tag", Cell::Str(r.tag.clone()))?;
            table.set(&mut c, "family", Cell::Str(family_of(&r.tag).into()))?;
            table.set(&mut c, "n", i32_of(r.n))?;
            table.set(&mut c, "hits", i32_of(r.hits))?;
            table.set(&mut c, "hit_rate", Cell::opt_f64(Some(r.hit_rate)))?;
            table.set(&mut c, "lift", Cell::opt_f64(r.lift))?;
            table.set(&mut c, "p_value", Cell::opt_f64(r.p_value))?;
            table.set(&mut c, "q_value", Cell::opt_f64(r.q_value))?;
            table.set(&mut c, "significant", Cell::Bool(r.significant))?;
            rows.push(c);
        }
    }
    if let Some(edges) = &run.edges {
        for (i, r) in edges.rows.iter().enumerate() {
            let mut c = base("STRATIFIED", i32::try_from(i + 1).unwrap_or(i32::MAX))?;
            table.set(&mut c, "tag", Cell::Str(r.tag.clone()))?;
            table.set(&mut c, "family", Cell::Str(r.family.clone()))?;
            table.set(&mut c, "n_days", i32_of(r.n_days as u64))?;
            table.set(&mut c, "n_informative", i32_of(r.n_informative as u64))?;
            table.set(&mut c, "treat_n", i32_of(r.treat_n))?;
            table.set(&mut c, "treat_hits", i32_of(r.treat_hits))?;
            table.set(&mut c, "control_n", i32_of(r.control_n))?;
            table.set(&mut c, "control_hits", i32_of(r.control_hits))?;
            table.set(
                &mut c,
                "pooled_treat_rate",
                Cell::opt_f64(r.pooled_treat_rate),
            )?;
            table.set(
                &mut c,
                "pooled_control_rate",
                Cell::opt_f64(r.pooled_control_rate),
            )?;
            table.set(&mut c, "edge", Cell::opt_f64(r.edge))?;
            table.set(&mut c, "odds_ratio_mh", Cell::opt_f64(r.odds_ratio_mh))?;
            table.set(&mut c, "p_value", Cell::opt_f64(r.p_value))?;
            table.set(&mut c, "q_value", Cell::opt_f64(r.q_value))?;
            table.set(&mut c, "significant", Cell::Bool(r.significant))?;
            table.set(
                &mut c,
                "all_days_zero_treatment",
                Cell::Bool(r.all_days_zero_treatment),
            )?;
            rows.push(c);
        }
    }
    table.batch(&rows)
}

/// Commits a run to the analysis lake `root`: the observations, then the stats (whose head row
/// is the run). A re-run with unchanged content writes nothing.
///
/// # Errors
///
/// A lake commit that fails.
pub fn commit_run(root: &Path, run: &MarketRun) -> Result<Vec<CommitReport>> {
    let part = partition(&run.market);
    let mut reports = Vec::with_capacity(2);
    // A run without observations (no tag rows readable) has no observation rows to
    // commit — the lake holds no empty generation; its head says `obs_rows: 0`.
    if !run.observations.is_empty() {
        reports.push(commit_one(
            root,
            TAG_EDGE_OBS_DATASET,
            TAG_EDGE_OBS_V1,
            &part,
            obs_batch(run)?,
            &["candidate_id"],
            &[],
        )?);
    }
    reports.push(commit_one(
        root,
        TAG_EDGE_STATS_DATASET,
        TAG_EDGE_STATS_V1,
        &part,
        stats_batch(run)?,
        &["layer", "rank"],
        &[],
    )?);
    Ok(reports)
}

// ── the desk's read ──────────────────────────────────────────────────────────

/// The committed stats of one market as the desk reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredRun {
    /// Committed generation read.
    pub generation: u64,
    /// The head row's document.
    pub head: Value,
    /// The STRATIFIED rows, in rank order.
    pub edges: Vec<Value>,
    /// The VERDICT rows, in rank order.
    pub verdict: Vec<Value>,
}

/// The partition directory's `CURRENT` generation of `market`'s stats (`None` = never
/// committed) — the desk's cheap change probe.
///
/// # Errors
///
/// A lake layout read that fails.
pub fn current_generation(root: &Path, market: &str) -> Result<Option<u64>> {
    let dir = layout::partition_dir(root, TAG_EDGE_STATS_DATASET, &partition(market))?;
    Ok(layout::read_current(&dir)?)
}

/// Reads the committed stats of `market` under the analysis lake `root` (`None` when never
/// committed).
///
/// # Errors
///
/// A lake read that fails, or a partition without its head row.
pub fn read_run(root: &Path, market: &str) -> Result<Option<StoredRun>> {
    let Some((generation, batches)) =
        read_committed(root, TAG_EDGE_STATS_DATASET, &partition(market))?
    else {
        return Ok(None);
    };
    let mut head: Option<Value> = None;
    let mut edges: Vec<(i32, Value)> = Vec::new();
    let mut verdict: Vec<(i32, Value)> = Vec::new();
    for batch in &batches {
        let layer = column::<StringArray>(batch, "layer")?;
        let rank = column::<Int32Array>(batch, "rank")?;
        let text = |n: &str| -> Result<&StringArray> { column::<StringArray>(batch, n) };
        let int = |n: &str| -> Result<&Int32Array> { column::<Int32Array>(batch, n) };
        let float = |n: &str| -> Result<&Float64Array> { column::<Float64Array>(batch, n) };
        let boolean = |n: &str| -> Result<&BooleanArray> { column::<BooleanArray>(batch, n) };
        let _ = column::<Date32Array>(batch, "as_of_date")?;
        for i in 0..batch.num_rows() {
            match layer.value(i) {
                "HEAD" => {
                    let doc = opt_str(text("head_json")?, i)
                        .ok_or_else(|| invalid("tag_edge_stats: HEAD without head_json"))?;
                    head = Some(
                        serde_json::from_str(doc)
                            .map_err(|e| invalid(format!("tag_edge_stats head_json: {e}")))?,
                    );
                }
                "STRATIFIED" => edges.push((
                    rank.value(i),
                    json!({
                        "tag": opt_str(text("tag")?, i),
                        "family": opt_str(text("family")?, i),
                        "n_days": opt_i32(int("n_days")?, i),
                        "n_informative": opt_i32(int("n_informative")?, i),
                        "treat_n": opt_i32(int("treat_n")?, i),
                        "treat_hits": opt_i32(int("treat_hits")?, i),
                        "control_n": opt_i32(int("control_n")?, i),
                        "control_hits": opt_i32(int("control_hits")?, i),
                        "pooled_treat_rate": opt_f64(float("pooled_treat_rate")?, i),
                        "pooled_control_rate": opt_f64(float("pooled_control_rate")?, i),
                        "edge": opt_f64(float("edge")?, i),
                        "odds_ratio_mh": opt_f64(float("odds_ratio_mh")?, i),
                        "p_value": opt_f64(float("p_value")?, i),
                        "q_value": opt_f64(float("q_value")?, i),
                        "significant": opt_bool(boolean("significant")?, i),
                        "all_days_zero_treatment": opt_bool(boolean("all_days_zero_treatment")?, i),
                    }),
                )),
                "VERDICT" => verdict.push((
                    rank.value(i),
                    json!({
                        "tag": opt_str(text("tag")?, i),
                        "family": opt_str(text("family")?, i),
                        "n": opt_i32(int("n")?, i),
                        "hits": opt_i32(int("hits")?, i),
                        "hit_rate": opt_f64(float("hit_rate")?, i),
                        "lift": opt_f64(float("lift")?, i),
                        "p_value": opt_f64(float("p_value")?, i),
                        "q_value": opt_f64(float("q_value")?, i),
                        "significant": opt_bool(boolean("significant")?, i),
                    }),
                )),
                other => return Err(invalid(format!("tag_edge_stats: layer {other:?}"))),
            }
        }
    }
    let head = head.ok_or_else(|| invalid("tag_edge_stats: no HEAD row"))?;
    edges.sort_by_key(|(r, _)| *r);
    verdict.sort_by_key(|(r, _)| *r);
    Ok(Some(StoredRun {
        generation,
        head,
        edges: edges.into_iter().map(|(_, v)| v).collect(),
        verdict: verdict.into_iter().map(|(_, v)| v).collect(),
    }))
}
