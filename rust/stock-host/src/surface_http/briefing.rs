//! The briefing-page read models of `plan/UI.md` §15.
//!
//! | schema | builder |
//! |---|---|
//! | `ui.briefing.v1` | [`briefing`] |
//! | `ui.sector_flow.v1` | [`sector_flow`] |
//! | `ui.calendar.v1` | [`calendar`] |
//! | `ui.event_radar.v1` | [`event_radar`] |
//! | `ui.automation.v1` (summary) | [`automation`] |
//! | `ui.candidate_row.v1` (`view=top5`/`full`) | [`candidates`] |
//! | `ui.session_report_index.v1` | [`report_index`] |
//! | `ui.session_report.v1` / facts page | [`report_body`] / [`report_facts`] |
//!
//! Every builder is a pure function of a [`View`] (the tick's [`Context`], the
//! symbol dictionary and the clock), so a golden pins it.
//!
//! * **Section state.** A block read from one export section carries
//!   `state{status, health, error_code, as_of, as_of_date, as_of_basis,
//!   blank_reason}`: the producer's own `status`, the export envelope's
//!   `health`/`error_code`/`as_of` (`_finalize_surface_snapshot`), and
//!   `as_of_basis` — `EXPORT_CUTOFF` when the section `as_of` is the export's
//!   `generated_at_utc` (`_section_as_of` filled it from the cutoff), else
//!   `SECTION`. A section `as_of` that is a date only goes to `as_of_date`.
//! * **Staleness** is only what a producer declares: the export's 5 minutes
//!   (the envelope's `surface_snapshot` file), a section `health == STALE`,
//!   `scan_freshness` re-evaluated from the section's own time
//!   (`_age_minutes` + `scan_freshness`, fresh ≤ 26 h, recent ≤ 90 h), the
//!   candidate file's `expires_at` (`is_expired`), and two comparisons of
//!   producer dates this contract defines (D1): `session_summary.status`
//!   (`STALE` when the interpretation's `kst_date` precedes the briefing
//!   session) and `scan.before_session` (the scan's `trading_date` precedes it).
//! * **Times** are RFC 3339 UTC, in a producer row or block passed through as
//!   written too (`normalize_times`); a time without an offset is ambiguous:
//!   `null`, and the object that held it says why.
//! * **Rule sentences** — text a producer's rule composes from the codes and
//!   numbers beside it — are not carried in any response (D4); the facts they
//!   restate are: a figure reaction's `confirmation_ko` (`confirmation`; for a
//!   reading that is no verdict the text is its reason, kept as `blank_reason`), the
//!   calendar interpretation's `summary` and fixed `counter_case`
//!   (`what_changed`, `surprise`, …), the flow analysis's `headline`,
//!   `highlights` and each row's `interpretation` (`signal`, `direction`, the
//!   numbers). Producer disclaimers, status reasons, measurement-basis labels,
//!   source text and AI output (marked as such) are carried.
//! * **Names** come from the universe masters ([`NameIndex`], §14's dictionary);
//!   a producer's own name for the same row is used when the dictionary has
//!   none; otherwise `name: null` and the row says why.
//! * **Selection** is done here only where §15 states a rule: candidates by
//!   `display_rank` (top 5 or all), context signals by distance from 50 (6),
//!   the event radar's `top5` (D2), the calendar's order. Everything else is
//!   in producer order.

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::envelope::SourceFile;
use super::models::{Context, ModelOutput, epoch_time, file, surface_file, symbol_files};
use super::semantic::{self, SemanticOverlay};
use crate::legacy_import::ledger::TradeEvents;
use crate::legacy_import::py::{
    fromisoformat_utc, is_expired, kst_date, normalized_date, parse_iso_or_none, parse_iso_text,
    py_round, py_str, rfc3339_micros,
};
use crate::legacy_import::reports::{self, ReadError, ReportEntry};
use crate::legacy_import::rules::text;
use crate::legacy_import::surface::{Section, SurfaceDigest};
use crate::legacy_import::universe::{self, UniverseItem};
use crate::legacy_import::us_state::{UsBook, UsCandidates};
use crate::legacy_import::{Importer, Outcome, SourceId, SourceStatus};

/// `ui.briefing.v1`.
pub const BRIEFING: &str = "ui.briefing.v1";
/// `ui.sector_flow.v1`.
pub const SECTOR_FLOW: &str = "ui.sector_flow.v1";
/// `ui.calendar.v1`.
pub const CALENDAR: &str = "ui.calendar.v1";
/// `ui.event_radar.v1`.
pub const EVENT_RADAR: &str = "ui.event_radar.v1";
/// `ui.automation.v1`.
pub const AUTOMATION: &str = "ui.automation.v1";
/// `ui.candidate_row.v1`.
pub const CANDIDATE_ROW: &str = "ui.candidate_row.v1";
/// `ui.session_report_index.v1`.
pub const SESSION_REPORT_INDEX: &str = "ui.session_report_index.v1";
/// `ui.session_report.v1`.
pub const SESSION_REPORT: &str = "ui.session_report.v1";
/// The facts page of a session report.
pub const SESSION_REPORT_FACTS: &str = "ui.session_report_facts.v1";

/// Rows of `view=top5`.
pub const TOP_CANDIDATES: usize = 5;
/// `top5` of the event radar.
pub const TOP_EVENTS: usize = 5;
/// `context_signals.top`.
pub const CONTEXT_TOP: usize = 6;

/// `surface_export._SCAN_FRESH_MAX_MIN`.
const SCAN_FRESH_MAX_MIN: f64 = 26.0 * 60.0;
/// `surface_export._SCAN_RECENT_MAX_MIN`.
const SCAN_RECENT_MAX_MIN: f64 = 90.0 * 60.0;

/// `surface_export._age_minutes(value, now)`: `round((now - parse(value)) / 60, 1)`.
pub fn age_minutes(value: Option<&Value>, now_us: i64) -> Option<f64> {
    let at = parse_iso_or_none(value)?;
    Some(py_round((now_us - at) as f64 / 1_000_000.0 / 60.0, 1))
}

/// `surface_export.scan_freshness(age_minutes)`.
pub fn scan_freshness(age_minutes: Option<f64>) -> &'static str {
    match age_minutes {
        None => "unknown",
        Some(age) if age <= SCAN_FRESH_MAX_MIN => "fresh",
        Some(age) if age <= SCAN_RECENT_MAX_MIN => "recent",
        Some(_) => "stale",
    }
}

/// `market_trading_date(market, now)`: the date in the exchange's time zone.
pub fn market_trading_date(market: &str, now_us: i64) -> Option<String> {
    use stock_data::calendar::{local_datetime, market_tz};
    use stock_domain::market::MarketId;
    let market = match market {
        "KR" => MarketId::Kr,
        "US" => MarketId::Us,
        _ => return None,
    };
    let nanos = now_us.checked_mul(1000)?;
    Some(
        local_datetime(nanos, market_tz(market))
            .format("%Y-%m-%d")
            .to_string(),
    )
}

/// The universe masters as a name dictionary: `(analysis_market, code)` →
/// name (the first row of a code wins, as the dictionary lists it).
#[derive(Debug, Default)]
pub struct NameIndex {
    names: HashMap<(&'static str, String), String>,
    kr_reason: Option<String>,
    us_reason: Option<String>,
}

impl NameIndex {
    /// Builds the index from the two masters.
    pub fn build(kr: &Outcome<Vec<UniverseItem>>, us: &Outcome<Vec<UniverseItem>>) -> NameIndex {
        let mut names = HashMap::new();
        for item in [kr, us].into_iter().filter_map(Outcome::loaded).flatten() {
            names
                .entry((item.analysis_market, item.code.clone()))
                .or_insert_with(|| item.name.clone());
        }
        NameIndex {
            names,
            kr_reason: universe::kr_blank_reason(kr),
            us_reason: universe::us_blank_reason(us),
        }
    }

    /// Adds the symbol dictionary's names (`symbol_dictionary.v1` — ETFs,
    /// ETNs, ETPs and names the two masters leave out) **behind** the masters:
    /// a master name always wins.
    pub fn with_dictionary(
        mut self,
        dictionary: Option<&super::refdata::SymbolDictionary>,
    ) -> NameIndex {
        for (market, code, name) in dictionary.map(|d| d.entries.as_slice()).unwrap_or_default() {
            self.names
                .entry((*market, code.clone()))
                .or_insert_with(|| name.clone());
        }
        self
    }

    /// The name of `code` and the market it was found in; `market` narrows
    /// the lookup (`None` = KR, then US).
    pub fn resolve(
        &self,
        market: Option<&str>,
        code: &str,
    ) -> Result<(String, &'static str), String> {
        let markets: &[&'static str] = match market {
            Some("KR") => &["KR"],
            Some("US") => &["US"],
            _ => &["KR", "US"],
        };
        for market in markets {
            if let Some(name) = self.names.get(&(*market, code.to_string())) {
                return Ok((name.clone(), market));
            }
        }
        let missing: Vec<&str> = markets
            .iter()
            .filter_map(|market| match *market {
                "KR" => self.kr_reason.as_deref(),
                _ => self.us_reason.as_deref(),
            })
            .collect();
        Err(if missing.is_empty() {
            format!("종목명 사전에 {code} 없음")
        } else {
            format!("종목명 사전에 {code} 없음({})", missing.join("; "))
        })
    }
}

/// Everything a §15 builder reads.
pub struct View<'a> {
    ctx: &'a Context<'a>,
    digest: Option<&'a SurfaceDigest>,
    names: &'a NameIndex,
    today_kst: Option<String>,
    /// The semantic overlays (plan/UI.md §24), when the caller joins them.
    semantic: Option<&'a SemanticOverlay>,
}

impl<'a> View<'a> {
    /// The view of one tick.
    pub fn new(ctx: &'a Context<'a>, names: &'a NameIndex) -> View<'a> {
        View {
            ctx,
            digest: ctx.snapshot.live(),
            names,
            today_kst: kst_date(ctx.now_us),
            semantic: None,
        }
    }

    /// The same view joining the semantic overlays (plan/UI.md §24) onto the
    /// event radar and the calendar. Without it the builders keep the
    /// pre-overlay contract.
    pub fn with_semantic(mut self, overlay: &'a SemanticOverlay) -> View<'a> {
        self.semantic = Some(overlay);
        self
    }

    pub(super) fn importer(&self) -> &'a Importer {
        self.ctx.importer
    }

    /// The tick's context (the stage-4 models of `discover` read it too).
    pub(super) fn context(&self) -> &'a Context<'a> {
        self.ctx
    }

    /// The symbol dictionary index of the tick.
    pub(super) fn names(&self) -> &'a NameIndex {
        self.names
    }

    /// Why a section-sourced value is absent when the export itself is.
    fn no_export(&self) -> String {
        format!(
            "화면 데이터 {} — {}",
            super::models::level_word(self.ctx.freshness.level),
            self.ctx.freshness_text
        )
    }

    pub(super) fn section(&self, name: &str) -> Option<&'a Section> {
        self.digest.and_then(|digest| digest.section(name))
    }

    /// The export's own `generated_at_utc`, as written.
    fn cutoff(&self) -> Option<&'a str> {
        self.digest
            .and_then(|digest| digest.generated_at_utc.as_ref())
            .and_then(Value::as_str)
    }

    /// One section and its `state` block.
    pub(super) fn state(&self, name: &str) -> (Option<&'a Section>, Value) {
        let blank = |reason: String| {
            json!({
                "status": null, "health": null, "error_code": null, "as_of": null,
                "as_of_date": null, "as_of_basis": null, "blank_reason": reason,
            })
        };
        let Some(digest) = self.digest else {
            return (None, blank(self.no_export()));
        };
        let section = match digest.sections.get(name) {
            None => return (None, blank(format!("export 에 {name} 구획 없음"))),
            Some(section) if !section.is_object => {
                return (None, blank(format!("export 의 {name} 구획이 객체가 아님")));
            }
            Some(section) => section,
        };
        let mut reasons = Reasons::default();
        reasons.text(section.blank_reason.as_ref());
        reasons.text(section.error.as_ref());
        let (as_of, as_of_date, basis) = match section.as_of.as_ref() {
            None | Some(Value::Null) => (Value::Null, Value::Null, Value::Null),
            Some(value) => match normalized_date(Some(value)) {
                Some(date) => (Value::Null, json!(date), json!("SECTION")),
                None => match value.as_str().map(utc_time) {
                    Some(Ok(stamp)) => {
                        let basis = if value.as_str() == self.cutoff() {
                            "EXPORT_CUTOFF"
                        } else {
                            "SECTION"
                        };
                        (json!(stamp), Value::Null, json!(basis))
                    }
                    Some(Err(why)) => {
                        reasons.push(format!("구획 as_of {why}"));
                        (Value::Null, Value::Null, Value::Null)
                    }
                    None => {
                        reasons.push(format!(
                            "구획 as_of 가 시각 문자열이 아님({})",
                            py_str(value)
                        ));
                        (Value::Null, Value::Null, Value::Null)
                    }
                },
            },
        };
        (
            Some(section),
            json!({
                "status": text(section.status.as_ref()),
                "health": text(section.health.as_ref()),
                "error_code": text(section.error_code.as_ref()),
                "as_of": as_of,
                "as_of_date": as_of_date,
                "as_of_basis": basis,
                "blank_reason": reasons.value(),
            }),
        )
    }

    /// The name of one row's symbol: the dictionary, else the producer's own
    /// name, else `null` and the reason.
    pub(super) fn name(
        &self,
        market: Option<&str>,
        code: Option<&str>,
        producer: Option<&Value>,
    ) -> (Value, Option<String>) {
        let Some(code) = code.filter(|code| !code.is_empty()) else {
            return (Value::Null, Some("종목 코드 없음".to_string()));
        };
        match self.names.resolve(market, code) {
            Ok((name, _)) => (json!(name), None),
            Err(reason) => match text(producer).filter(|name| !name.is_empty()) {
                Some(name) => (json!(name), None),
                None => (Value::Null, Some(reason)),
            },
        }
    }

    /// `symbols[{code, name, market}]` entry.
    fn symbol(
        &self,
        market: Option<&str>,
        code: &str,
        producer: Option<&Value>,
    ) -> (Value, Option<String>) {
        let resolved = self.names.resolve(market, code);
        let found_market = resolved.as_ref().ok().map(|(_, market)| *market);
        let (name, reason) = self.name(market, Some(code), producer);
        (
            json!({
                "code": code,
                "name": name,
                "market": market.map(str::to_string).or(found_market.map(str::to_string)),
            }),
            reason,
        )
    }
}

/// The reasons one block collects for its `null`s.
#[derive(Default)]
pub(super) struct Reasons(Vec<String>);

impl Reasons {
    pub(super) fn push(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        if !reason.is_empty() && !self.0.contains(&reason) {
            self.0.push(reason);
        }
    }

    pub(super) fn text(&mut self, value: Option<&Value>) {
        if let Some(reason) = text(value) {
            self.push(reason);
        }
    }

    pub(super) fn extend(&mut self, reasons: impl IntoIterator<Item = String>) {
        for reason in reasons {
            self.push(reason);
        }
    }

    pub(super) fn value(&self) -> Value {
        if self.0.is_empty() {
            Value::Null
        } else {
            Value::String(self.0.join(" · "))
        }
    }
}

/// `section.get(key)` or `null`; a row or block passed through as the
/// producer wrote it has its times normalized ([`normalize_times`]).
fn field(section: Option<&Section>, key: &str) -> Value {
    passthrough(
        section
            .and_then(|section| section.get(key))
            .cloned()
            .unwrap_or(Value::Null),
    )
}

/// An ISO 8601 time as RFC 3339 UTC; `Err` names why it is not one — a
/// time without an offset is ambiguous, so it is refused, not read as UTC.
pub(crate) fn utc_time(text: &str) -> Result<String, String> {
    match fromisoformat_utc(text.trim()) {
        Some((instant, true)) => rfc3339_micros(instant).ok_or_else(|| format!("범위 밖({text})")),
        Some((_, false)) => Err(format!("시간대 없음({text})")),
        None => Err(format!("해석 불가({text})")),
    }
}

/// A producer time as RFC 3339 UTC, `null` when absent, `null` + reason when
/// it has no offset or does not parse.
pub(super) fn time(value: Option<&Value>, what: &str, reasons: &mut Reasons) -> Value {
    match value {
        None | Some(Value::Null) => Value::Null,
        Some(Value::String(text)) if text.trim().is_empty() => Value::Null,
        Some(Value::String(text)) => match utc_time(text) {
            Ok(stamp) => json!(stamp),
            Err(why) => {
                reasons.push(format!("{what} {why}"));
                Value::Null
            }
        },
        Some(other) => {
            reasons.push(format!("{what} 가 시각 문자열이 아님({other})"));
            Value::Null
        }
    }
}

/// A key that holds a time in a producer row (`fetched_at_utc`, `as_of`,
/// `created_at`, `price_asof`, …).
fn is_time_key(key: &str) -> bool {
    key.ends_with("_at")
        || key.ends_with("_utc")
        || key.ends_with("_asof")
        || matches!(key, "as_of" | "asof" | "at")
}

/// `YYYY-MM-DD` or `YYYYMMDD` — a date, not a time.
fn is_date_text(text: &str) -> bool {
    let bytes = text.trim().as_bytes();
    (bytes.len() == 8 && bytes.iter().all(u8::is_ascii_digit))
        || (bytes.len() == 10
            && bytes.iter().enumerate().all(|(index, byte)| match index {
                4 | 7 => *byte == b'-',
                _ => byte.is_ascii_digit(),
            }))
}

/// Appends a reason to an object's `blank_reason`.
fn append_reason(map: &mut Map<String, Value>, reason: &str) {
    let joined = match map.get("blank_reason") {
        Some(Value::String(existing)) if !existing.is_empty() => format!("{existing} · {reason}"),
        _ => reason.to_string(),
    };
    map.insert("blank_reason".to_string(), Value::String(joined));
}

/// Normalizes the times of a producer row or block passed through as written
/// (plan/UI.md §15 review): every string under a time key becomes RFC 3339
/// UTC; one without an offset, or one that does not parse, becomes `null`
/// and the object that held it says why in its `blank_reason`. A date-only
/// value stays as written.
fn normalize_times(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(normalize_times),
        Value::Object(map) => {
            let mut reasons = Vec::new();
            for (key, item) in map.iter_mut() {
                match item {
                    Value::String(text)
                        if is_time_key(key) && !text.trim().is_empty() && !is_date_text(text) =>
                    {
                        let verdict = utc_time(text);
                        match verdict {
                            Ok(stamp) => *item = Value::String(stamp),
                            Err(why) => {
                                reasons.push(format!("{key} {why}"));
                                *item = Value::Null;
                            }
                        }
                    }
                    Value::Array(_) | Value::Object(_) => normalize_times(item),
                    _ => {}
                }
            }
            if !reasons.is_empty() {
                append_reason(map, &reasons.join(" · "));
            }
        }
        _ => {}
    }
}

/// [`normalize_times`] on an owned value.
pub(crate) fn passthrough(mut value: Value) -> Value {
    normalize_times(&mut value);
    value
}

/// Every object row of a list without `keys` — the rule sentences of a
/// passed-through row (see the module notes).
fn rows_without(mut value: Value, keys: &[&str]) -> Value {
    if let Value::Array(rows) = &mut value {
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            for key in keys {
                row.remove(*key);
            }
        }
    }
    value
}

/// The readings of `interpret_post_reactions` (`public_figure_digest.py`) and
/// `_figure_reaction_projection` (`surface_export.py`) that are no verdict:
/// their `confirmation_ko` says why there is none.
const REACTION_NO_VERDICT: [&str; 4] = ["PENDING", "INCOMPLETE", "UNAVAILABLE", "NOT_COLLECTED"];

/// One `reaction.axis_rows[]` row as `interpret_post_reactions` writes it:
/// `axis`, `label_ko`, `basis` strings, `p5`/`p30` a number or `null`, `gap`
/// a string or `null`. Other keys pass.
fn is_axis_row(row: &Value) -> bool {
    let Some(row) = row.as_object() else {
        return false;
    };
    let text = |key: &str| row.get(key).is_some_and(Value::is_string);
    let number = |key: &str| row.get(key).is_some_and(|v| v.is_number() || v.is_null());
    text("axis")
        && text("label_ko")
        && text("basis")
        && number("p5")
        && number("p30")
        && row.get("gap").is_some_and(|v| v.is_string() || v.is_null())
}

/// One `original_digest.key_points[]` item as `public_figure_digest._validate`
/// keeps it: `{topic, point}` strings. Other keys pass.
fn is_key_point(item: &Value) -> bool {
    item.get("topic").is_some_and(Value::is_string)
        && item.get("point").is_some_and(Value::is_string)
}

/// A post digest's `key_points`: the list when every item is a key point;
/// anything else is not shown — `null`, and why.
fn key_points(value: Value, reasons: &mut Reasons) -> Value {
    match &value {
        Value::Null => Value::Null,
        Value::Array(items) if items.iter().all(is_key_point) => value,
        _ => {
            reasons
                .push("원문 핵심 판단(key_points)이 {topic, point} 객체 목록이 아님 — 싣지 않음");
            Value::Null
        }
    }
}

/// A public-figure post's reaction reading as passed through, without its
/// `confirmation_ko`. For a verdict (`POSITIVE_CONFIRMED`, `RISK_CONFIRMED`,
/// `MIXED`) that text is the rule's sentence over the axis numbers; for a
/// reading that is no verdict ([`REACTION_NO_VERDICT`]) it is why, and it
/// becomes the block's `blank_reason`. `axis_rows` must be rows of the shape
/// `interpret_post_reactions` writes; otherwise they are `null`, and why.
fn reaction_reading(raw: Option<&Value>) -> Value {
    let Some(Value::Object(reading)) = raw else {
        return passthrough(raw.cloned().unwrap_or(Value::Null));
    };
    let mut reading = reading.clone();
    let sentence = reading.remove("confirmation_ko");
    let code = reading.get("confirmation").and_then(Value::as_str);
    if code.is_some_and(|code| REACTION_NO_VERDICT.contains(&code))
        && let Some(reason) = sentence
            .as_ref()
            .and_then(Value::as_str)
            .filter(|reason| !reason.trim().is_empty())
    {
        append_reason(&mut reading, reason);
    }
    let shaped = match reading.get("axis_rows") {
        None | Some(Value::Null) => true,
        Some(Value::Array(rows)) => rows.iter().all(is_axis_row),
        Some(_) => false,
    };
    if !shaped {
        reading.insert("axis_rows".to_string(), Value::Null);
        append_reason(
            &mut reading,
            "반응 축 행(axis_rows)이 {axis, label_ko, basis, p5, p30, gap} 모양이 아님 — 싣지 않음",
        );
    }
    passthrough(Value::Object(reading))
}

/// The investor-flow source `market_context_builder` names in
/// `data_sources.investor_flow` (export `market_flows.source_contract`) when
/// the board flows come from KIS `FHPTJ04040000`. Its producer documents the
/// cumulative flows it writes as `foreign_cum{5,20}_krw` as net-bought
/// **share counts**, not won (`kis_market_investor_flow.py` module notes:
/// "단위 = 순매수 수량(주식수)" … "라벨과 단위 불일치").
pub const KIS_INVESTOR_FLOW_CONTRACT: &str = "kis_market_investor(FHPTJ04040000)";

/// Why a board's `SHARES` unit is not verified: the scale (one share or one
/// thousand) comes from the producer's note alone — the KIS specification of
/// the TR was not checked, and a market-wide five-day sum of −61,529 is small
/// for single shares (plan/UI.md §15).
const SHARES_UNVERIFIED: &str =
    "생산자 문서상 주식수 — KIS 원 명세(FHPTJ04040000) 미대조, 1주 또는 1천주";

/// `flows.boards[]` with the unit of their `foreign_cum5_krw` /
/// `foreign_cum20_krw` (the names are the producer's): `unit: "SHARES"`,
/// `unit_basis: "PRODUCER_DOC kis_market_investor_flow.py"` when the source
/// contract is [`KIS_INVESTOR_FLOW_CONTRACT`]; otherwise `unit: null` and why.
/// No unit is verified yet: `unit_verified: false` and
/// `unit_verified_reason` on every board.
fn board_rows(rows: Value, contract: Option<&str>) -> Value {
    let (unit, basis, unknown) = match contract {
        Some(KIS_INVESTOR_FLOW_CONTRACT) => (
            json!("SHARES"),
            json!("PRODUCER_DOC kis_market_investor_flow.py"),
            None,
        ),
        Some(other) => (
            Value::Null,
            Value::Null,
            Some(format!(
                "필드명은 krw 이나 단위 미상 — 수급 원천 {other} 의 단위 문서 없음"
            )),
        ),
        None => (
            Value::Null,
            Value::Null,
            Some("필드명은 krw 이나 단위 미상 — 수급 원천(source_contract) 표기 없음".to_string()),
        ),
    };
    let verified_reason = unknown
        .clone()
        .unwrap_or_else(|| SHARES_UNVERIFIED.to_string());
    let mut rows = rows;
    if let Value::Array(items) = &mut rows {
        for row in items.iter_mut().filter_map(Value::as_object_mut) {
            row.insert("unit".to_string(), unit.clone());
            row.insert("unit_basis".to_string(), basis.clone());
            row.insert("unit_verified".to_string(), Value::Bool(false));
            row.insert(
                "unit_verified_reason".to_string(),
                Value::String(verified_reason.clone()),
            );
            if let Some(reason) = &unknown {
                append_reason(row, reason);
            }
        }
    }
    rows
}

/// Every row of a list gets `market` (kept when the producer wrote one).
fn with_market(mut value: Value, market: &str) -> Value {
    if let Value::Array(rows) = &mut value {
        for row in rows {
            if let Value::Object(map) = row {
                map.entry("market")
                    .or_insert_with(|| Value::String(market.to_string()));
            }
        }
    }
    value
}

/// Keeps the listed keys of an object row (absent keys are `null`).
fn pick(row: &Map<String, Value>, keys: &[&str]) -> Map<String, Value> {
    keys.iter()
        .map(|key| {
            (
                key.to_string(),
                row.get(*key).cloned().unwrap_or(Value::Null),
            )
        })
        .collect()
}

/// `https://` URLs only (§15); a URL in another scheme is dropped with a reason.
fn https(value: Option<&Value>, reasons: &mut Reasons) -> Value {
    match value.and_then(Value::as_str) {
        Some(url) if url.starts_with("https://") => json!(url),
        Some(url) if !url.is_empty() => {
            reasons.push("https 아닌 원문 URL 은 싣지 않음");
            Value::Null
        }
        _ => Value::Null,
    }
}

/// First 16 hex digits of SHA-256.
fn short_hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..16].to_string()
}

pub(super) fn rows_of<'a>(section: Option<&'a Section>, key: &str) -> Vec<&'a Map<String, Value>> {
    section
        .and_then(|section| section.get(key))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .collect()
}

fn text_of(value: Option<&Value>) -> Option<String> {
    text(value).filter(|text| !text.is_empty())
}

// ---------------------------------------------------------------- briefing

/// `ui.briefing.v1` — header · gap forecast · session summary · report
/// status · external (research only).
pub fn briefing(view: &View<'_>) -> ModelOutput {
    let ctx = view.ctx;
    let (session, session_state) = view.state("briefing_session");
    let session_date = session
        .and_then(|section| section.get("session_date"))
        .and_then(|value| normalized_date(Some(value)));
    let mut header_reasons = Reasons::default();
    if session.is_none() {
        header_reasons.text(session_state.get("blank_reason"));
    } else {
        header_reasons.text(session.and_then(|section| section.get("blank_reason")));
    }
    let header = json!({
        "state": session_state,
        "session_date": field(session, "session_date"),
        "basis": field(session, "basis"),
        "status": field(session, "status"),
        "anchor_dates": field(session, "anchor_dates"),
        "stale_sources": field(session, "stale_sources"),
        "export_as_of": ctx.freshness.generated_at_us.and_then(rfc3339_micros),
        "blank_reason": header_reasons.value(),
    });

    let (gap, gap_state) = view.state("open_gap_forecast");
    let mut gap_block = Map::new();
    gap_block.insert("state".into(), gap_state);
    for key in [
        "forecast_pct",
        "interval_low",
        "interval_high",
        "prob_gap_up",
        "model_version",
        "training_end_session",
        "n_train",
        "walk_forward_mae",
        "direction_hit_rate",
        "authority",
        "inputs_used",
        "excluded_inputs",
    ] {
        gap_block.insert(key.into(), field(gap, key));
    }

    let (interp, interp_state) = view.state("interpretation");
    let session_summary = session_summary(interp, interp_state, session_date.as_deref());

    let (briefs, briefs_state) = view.state("market_briefs");
    let mut report_reasons = Reasons::default();
    report_reasons.text(briefs_state.get("blank_reason"));
    let kinds = match briefs.and_then(|section| section.get("kinds")) {
        Some(Value::Object(kinds)) => {
            let mut out = Map::new();
            for (kind, block) in kinds {
                let mut row = Map::new();
                row.insert(
                    "status".into(),
                    block.get("status").cloned().unwrap_or(Value::Null),
                );
                row.insert(
                    "item_count".into(),
                    block.get("item_count").cloned().unwrap_or(Value::Null),
                );
                row.insert(
                    "last_successful_at".into(),
                    time(
                        block.get("last_successful_at"),
                        "last_successful_at",
                        &mut report_reasons,
                    ),
                );
                row.insert(
                    "last_successful_session_date".into(),
                    block
                        .get("last_successful_session_date")
                        .cloned()
                        .unwrap_or(Value::Null),
                );
                out.insert(kind.clone(), Value::Object(row));
            }
            Value::Object(out)
        }
        _ => Value::Null,
    };
    let reports = json!({
        "state": briefs_state,
        "status": field(briefs, "status"),
        "session_date": field(briefs, "session_date"),
        "kinds": kinds,
        "available_dates": field(briefs, "available_dates"),
        "non_trading_dates": field(briefs, "non_trading_dates"),
        "error_count": briefs.map(|section| section.errors.object_rows),
        "blank_reason": report_reasons.value(),
    });

    let data = json!({
        "header": header,
        "gap_forecast": Value::Object(gap_block),
        "session_summary": session_summary,
        "reports": reports,
        "external": external(view, interp),
    });
    let mut files = vec![surface_file(ctx)];
    files.extend(symbol_files(view.importer()));
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// `session_summary` (I): the interpretation brief, `STALE` when it was made
/// for an earlier session than the briefing's (D1).
fn session_summary(interp: Option<&Section>, state: Value, session_date: Option<&str>) -> Value {
    let mut reasons = Reasons::default();
    reasons.text(state.get("blank_reason"));
    let thesis = text_of(interp.and_then(|section| section.get("market_thesis")));
    let impact = text_of(interp.and_then(|section| section.get("us_impact_on_kr")));
    let kst = interp
        .and_then(|section| section.get("kst_date"))
        .and_then(|value| normalized_date(Some(value)));
    let status = if interp.is_none() || (thesis.is_none() && impact.is_none()) {
        json!("MISSING")
    } else {
        match (kst.as_deref(), session_date) {
            (Some(kst), Some(session)) if kst < session => {
                reasons.push(format!(
                    "해석 기준일 {kst} < 브리핑 세션 {session} — 이전 세션의 해설"
                ));
                json!("STALE")
            }
            (Some(_), Some(_)) => json!("LIVE"),
            (kst, session) => {
                let missing: Vec<&str> = [
                    ("해석 kst_date", kst.is_none()),
                    ("브리핑 session_date", session.is_none()),
                ]
                .into_iter()
                .filter_map(|(name, absent)| absent.then_some(name))
                .collect();
                reasons.push(format!("{} 없음 — 낡음 판정 불가", missing.join("·")));
                Value::Null
            }
        }
    };
    let mut ai_reasons = Reasons::default();
    let generated_at = time(
        interp.and_then(|section| section.get("generated_at_utc")),
        "generated_at_utc",
        &mut ai_reasons,
    );
    reasons.extend(ai_reasons.0);
    json!({
        "state": state,
        "status": status,
        "market_thesis": field(interp, "market_thesis"),
        "us_impact_on_kr": field(interp, "us_impact_on_kr"),
        "flow_summary": field(interp, "flow_summary"),
        "caveats": field(interp, "caveats"),
        "ai": {
            "model": field(interp, "model"),
            "generated_at": generated_at,
            "kst_date": field(interp, "kst_date"),
        },
        "blank_reason": reasons.value(),
    })
}

/// `external` (J) — research only; producer disclaimers and statuses verbatim.
fn external(view: &View<'_>, interp: Option<&Section>) -> Value {
    let (night, night_state) = view.state("kr_night_live");
    let night_products = json!({
        "state": night_state,
        "source": field(night, "source"),
        "tokenized": field(night, "tokenized"),
        "gdr": field(night, "gdr"),
    });

    let (tokenized, tokenized_state) = view.state("tokenized_markets");
    let rows = rows_of(tokenized, "rows");
    let kr_underlying: Vec<Value> = rows
        .iter()
        .filter(|row| row.get("underlying_market").and_then(Value::as_str) == Some("KR"))
        .map(|row| passthrough(Value::Object((*row).clone())))
        .collect();
    let backed_spot: Vec<Value> = rows
        .iter()
        .filter(|row| row.get("source_type").and_then(Value::as_str) == Some("BYBIT_XSTOCK_SPOT"))
        .map(|row| passthrough(Value::Object((*row).clone())))
        .collect();
    let tokenized_markets = json!({
        "state": tokenized_state,
        "source": field(tokenized, "source"),
        "counts": field(tokenized, "counts"),
        "kr_underlying": kr_underlying,
        "backed_spot": backed_spot,
    });

    let (consensus, consensus_state) = view.state("external_position_consensus");
    let position_consensus = json!({
        "state": consensus_state,
        "source": field(consensus, "source"),
        "source_type": field(consensus, "source_type"),
        "disclaimer": field(consensus, "disclaimer"),
        "registered_count": consensus.and_then(|section| section.counts.get("registered_symbols")),
        "unmapped_count": consensus.and_then(|section| section.counts.get("unmapped_symbols")),
        "rows": field(consensus, "rows"),
    });

    let (context, context_state) = view.state("external_context_features");
    // externalContextCard: rows with an aggregate score; farthest from the neutral 50 first.
    let scored: Vec<&Map<String, Value>> = rows_of(context, "rows")
        .into_iter()
        .filter(|row| row.get("aggregate_score").and_then(Value::as_f64).is_some())
        .collect();
    let count_by = |key: &str| {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for row in &scored {
            if let Some(value) = row.get(key).and_then(Value::as_str) {
                *counts.entry(value.to_string()).or_insert(0) += 1;
            }
        }
        counts
    };
    let mut ordered = scored.clone();
    ordered.sort_by(|a, b| {
        let distance = |row: &Map<String, Value>| {
            (row.get("aggregate_score")
                .and_then(Value::as_f64)
                .unwrap_or(50.0)
                - 50.0)
                .abs()
        };
        distance(b).total_cmp(&distance(a))
    });
    let top: Vec<Value> = ordered
        .into_iter()
        .take(CONTEXT_TOP)
        .map(|row| {
            let mut out = row.clone();
            let symbol = row.get("symbol").and_then(Value::as_str);
            let market = row.get("market").and_then(Value::as_str);
            let (name, reason) = view.name(market, symbol, None);
            out.insert("name".into(), name);
            out.insert(
                "blank_reason".into(),
                reason.map_or(Value::Null, Value::String),
            );
            passthrough(Value::Object(out))
        })
        .collect();
    let context_signals = json!({
        "state": context_state,
        "policy_version": field(context, "policy_version"),
        "authority": field(context, "authority"),
        "durable_status": field(context, "durable_status"),
        "row_count": context.map(|_| scored.len()),
        "by_quality": context.map(|_| count_by("quality_status")),
        "by_judgment": context.map(|_| count_by("judgment_status")),
        "top": top,
    });

    let mut ai_reasons = Reasons::default();
    let products_ai = json!({
        "external_products_summary": field(interp, "external_products_summary"),
        "model": field(interp, "model"),
        "generated_at": time(interp.and_then(|section| section.get("generated_at_utc")), "generated_at_utc", &mut ai_reasons),
        "blank_reason": ai_reasons.value(),
    });

    json!({
        "night_products": night_products,
        "tokenized_markets": tokenized_markets,
        "position_consensus": position_consensus,
        "context_signals": context_signals,
        "products_ai": products_ai,
    })
}

// ------------------------------------------------------------- sector flow

/// `freshness` re-evaluated at `now` from a section's own time.
fn freshness_at(section: Option<&Section>, key: &str, now_us: i64) -> Value {
    match section {
        None => Value::Null,
        Some(section) => json!(scan_freshness(age_minutes(section.get(key), now_us))),
    }
}

/// `ui.sector_flow.v1` — KR sector RS, US sectors (live and daily, kept
/// apart), board flows (each board with the `unit` of its cumulative flows —
/// `board_rows`), sector flows and the producer's price/flow analysis (its
/// codes and numbers; its rule sentences are not carried).
pub fn sector_flow(view: &View<'_>) -> ModelOutput {
    let now = view.ctx.now_us;
    let (rs, rs_state) = view.state("sector_rs");
    let mut rs_reasons = Reasons::default();
    let kr_rs = json!({
        "state": rs_state,
        "ref_date": field(rs, "ref_date"),
        "asof": time(rs.and_then(|section| section.get("asof")), "asof", &mut rs_reasons),
        "freshness": freshness_at(rs, "asof", now),
        "sectors": with_market(field(rs, "sectors"), "KR"),
        "blank_reason": rs_reasons.value(),
    });

    let (us, us_state) = view.state("us_market");
    let live_block = us.and_then(|section| section.get("sectors_live"));
    let mut live_reasons = Reasons::default();
    let live = match live_block {
        Some(Value::Object(block)) => {
            live_reasons.text(block.get("blank_reason"));
            json!({
                "fetched_at": time(block.get("fetched_at_utc"), "fetched_at_utc", &mut live_reasons),
                "source": block.get("source").cloned().unwrap_or(Value::Null),
                "rows": with_market(passthrough(block.get("rows").cloned().unwrap_or(Value::Null)), "US"),
                "blank_reason": live_reasons.value(),
            })
        }
        _ => {
            live_reasons.push(match us {
                Some(_) => "us_market 에 sectors_live 없음".to_string(),
                None => us_state
                    .get("blank_reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
            json!({"fetched_at": null, "source": null, "rows": null, "blank_reason": live_reasons.value()})
        }
    };
    let mut daily_reasons = Reasons::default();
    let daily = json!({
        "kst_date": field(us, "kst_date"),
        "fetched_at": time(us.and_then(|section| section.get("fetched_at_utc")), "fetched_at_utc", &mut daily_reasons),
        "rows": with_market(field(us, "sectors"), "US"),
        "blank_reason": daily_reasons.value(),
    });

    let (flows, flows_state) = view.state("market_flows");
    let mut flow_reasons = Reasons::default();
    let as_of_session = flows
        .and_then(|section| section.get("as_of"))
        .and_then(|value| normalized_date(Some(value)));
    if flows.is_some() && as_of_session.is_none() {
        flow_reasons.push("보드 수급 기준 거래일(flow_asof_session) 없음");
    }
    let candidates = view.section("candidates");
    let flows_block = json!({
        "state": flows_state,
        "as_of_session": as_of_session,
        "computed_at": time(flows.and_then(|section| section.get("computed_at_utc")), "computed_at_utc", &mut flow_reasons),
        "source": field(flows, "source"),
        "source_contract": field(flows, "source_contract"),
        // The producer copies the candidate scan's freshness; re-evaluated from its time.
        "freshness": flows.map(|_| scan_freshness(age_minutes(
            candidates.and_then(|section| section.get("created_at_utc")),
            now,
        ))),
        "boards": with_market(
            board_rows(
                field(flows, "rows"),
                flows
                    .and_then(|section| section.get("source_contract"))
                    .and_then(Value::as_str),
            ),
            "KR",
        ),
        "blank_reason": flow_reasons.value(),
    });

    let (sector, sector_state) = view.state("sector_flow");
    let mut sector_reasons = Reasons::default();
    let sector_flows = json!({
        "state": sector_state,
        "data_date": field(sector, "data_date"),
        "asof": time(sector.and_then(|section| section.get("asof")), "asof", &mut sector_reasons),
        "source_unit": field(sector, "source_unit"),
        "universe_count": field(sector, "universe_count"),
        "covered_count": field(sector, "covered_count"),
        "freshness": freshness_at(sector, "asof", now),
        "sectors": with_market(field(sector, "sectors"), "KR"),
        "blank_reason": sector_reasons.value(),
    });

    // The analysis's `headline`, `highlights` and each row's `interpretation`
    // are rule sentences over the row's `signal`/`direction` and numbers.
    let (analysis, analysis_state) = view.state("market_flow_analysis");
    let analysis = json!({
        "state": analysis_state,
        "data_date": field(analysis, "data_date"),
        "price_date": field(analysis, "price_date"),
        "flow_date": field(analysis, "flow_date"),
        "authority": field(analysis, "authority"),
        "rows": with_market(rows_without(field(analysis, "rows"), &["interpretation"]), "KR"),
    });

    ModelOutput {
        data: json!({
            "kr_rs": kr_rs,
            "us_sectors": {"state": us_state, "live": live, "daily": daily},
            "flows": flows_block,
            "us_flows": null,
            "us_flows_blank_reason": "미장 투자자 수급 원천 없음",
            "sector_flows": sector_flows,
            "analysis": analysis,
        }),
        files: vec![surface_file(view.ctx)],
        volatile: &[],
    }
}

// ---------------------------------------------------------------- calendar

/// One calendar row being assembled.
struct Event {
    date: Option<String>,
    at: Option<String>,
    market: String,
    id: String,
    row: Value,
}

/// `ui.calendar.v1` — every scheduled item of both markets (and the foreign
/// schedule), ordered by `date` then `at`, then market and id.
pub fn calendar(view: &View<'_>) -> ModelOutput {
    let mut events: Vec<Event> = Vec::new();
    let (us, us_state) = view.state("us_market");
    let (analysis, analysis_state) = view.state("macro_release_analysis");
    let analysed: HashMap<String, &Map<String, Value>> = rows_of(analysis, "rows")
        .into_iter()
        .filter_map(|row| Some((row.get("event_id")?.as_str()?.to_string(), row)))
        .collect();
    let upcoming: HashMap<String, &Map<String, Value>> = rows_of(analysis, "upcoming")
        .into_iter()
        .filter_map(|row| Some((row.get("event_id")?.as_str()?.to_string(), row)))
        .collect();

    for econ in rows_of(us, "econ_calendar") {
        let mut reasons = Reasons::default();
        let name = text_of(econ.get("name"));
        let producer_date = normalized_date(econ.get("date"));
        let id = text_of(econ.get("event_id")).unwrap_or_else(|| {
            format!(
                "US:ECON:{}:{}",
                name.as_deref().unwrap_or(""),
                producer_date.as_deref().unwrap_or("")
            )
        });
        let at = time(
            econ.get("scheduled_at_utc"),
            "scheduled_at_utc",
            &mut reasons,
        );
        let date = at_kst_date(&at).or(producer_date);
        let analysed = analysed.get(&id).copied();
        let pending = upcoming.get(&id).copied();
        let either = analysed.or(pending);
        let importance = econ.get("importance").cloned().unwrap_or(Value::Null);
        if importance.is_null() {
            reasons.push("생산자 중요도 미제공");
        }
        // The deterministic interpretation's codes and numbers; its `summary`
        // (a rule sentence over them) and `counter_case` (one fixed sentence)
        // are not carried.
        let interpretation = analysed.map(|row| {
            passthrough(Value::Object(pick(
                row,
                &[
                    "what_changed",
                    "surprise",
                    "revision",
                    "confirmation",
                    "policy_version",
                    "reaction_quality",
                ],
            )))
        });
        let reaction = analysed.map(|row| {
            let mut reaction = passthrough(json!({
                "windows_min": row.get("reaction_windows_min"),
                "timeline": row.get("reaction_timeline"),
                "basis": row.get("reaction_basis"),
                "gaps": row.get("reaction_gaps"),
            }));
            reaction["captured_at"] = time(
                row.get("reaction_captured_at_utc"),
                "reaction_captured_at_utc",
                &mut reasons,
            );
            reaction
        });
        let expected = json!({
            "survey_consensus": econ.get("survey_consensus"),
            "consensus_source": either.and_then(|row| row.get("consensus_source")),
            "consensus_captured_at": time(either.and_then(|row| row.get("consensus_captured_at_utc")), "consensus_captured_at_utc", &mut reasons),
            "model_nowcast": econ.get("model_nowcast"),
            "model_nowcast_source": pending.and_then(|row| row.get("model_nowcast_source")),
            "model_nowcast_as_of": time(pending.and_then(|row| row.get("model_nowcast_as_of")), "model_nowcast_as_of", &mut reasons),
        });
        if analysed.is_none() {
            reasons.push("발표 해석 없음(macro_release_analysis 에 이 일정의 해석 행 없음)");
        }
        let released_at = time(econ.get("released_at_utc"), "released_at_utc", &mut reasons);
        let mut row = json!({
            "id": id,
            "market": "US",
            "kind": "MACRO",
            "code": name,
            "title": name,
            "label": null,
            "at": at,
            "date": date,
            "importance": importance,
            "expected": expected,
            "actual": econ.get("actual"),
            "unit": econ.get("unit"),
            "released_at": released_at,
            "previous": {
                "value": econ.get("previous"),
                "initial": econ.get("previous_initial"),
                "revised": econ.get("previous_revised"),
            },
            "interpretation": interpretation,
            "reaction": reaction,
            "earnings": null,
            "source": {
                "quality": econ.get("quality"),
                "status": econ.get("source_status"),
                "url": https(econ.get("source_url"), &mut reasons),
                "attribution": null,
            },
            "blank_reason": reasons.value(),
        });
        join_calendar(view, &mut row);
        events.push(Event {
            date: date_string(&row),
            at: at_string(&row),
            market: "US".to_string(),
            id: row["id"].as_str().unwrap_or_default().to_string(),
            row,
        });
    }

    let (kr_macro, kr_macro_state) = view.state("kr_macro_calendar");
    let attribution = field(kr_macro, "attribution");
    for macro_row in rows_of(kr_macro, "rows") {
        let mut reasons = Reasons::default();
        let at = time(
            macro_row.get("scheduled_at_utc"),
            "scheduled_at_utc",
            &mut reasons,
        );
        let date = at_kst_date(&at).or_else(|| {
            macro_row
                .get("scheduled_at_kst")
                .and_then(Value::as_str)
                .and_then(|text| {
                    normalized_date(Some(&json!(text.chars().take(10).collect::<String>())))
                })
        });
        reasons.push("생산자 중요도 미제공 · 예상치 없음(공식 일정만)");
        let kind = text_of(macro_row.get("kind"));
        let id = text_of(macro_row.get("event_id")).unwrap_or_else(|| {
            format!(
                "KR:MACRO:{}:{}",
                kind.as_deref().unwrap_or(""),
                date.as_deref().unwrap_or("")
            )
        });
        let mut row = json!({
            "id": id,
            "market": "KR",
            "kind": "MACRO",
            "code": kind,
            "title": macro_row.get("title"),
            "label": macro_row.get("label"),
            "at": at,
            "date": date,
            "importance": null,
            "expected": null,
            "actual": null,
            "unit": null,
            "released_at": null,
            "previous": null,
            "interpretation": null,
            "reaction": null,
            "earnings": null,
            "source": {
                "quality": macro_row.get("quality"),
                "status": null,
                "url": https(macro_row.get("source_url"), &mut reasons),
                "attribution": attribution,
            },
            "blank_reason": reasons.value(),
        });
        join_calendar(view, &mut row);
        events.push(Event {
            date: date_string(&row),
            at: at_string(&row),
            market: "KR".to_string(),
            id: row["id"].as_str().unwrap_or_default().to_string(),
            row,
        });
    }

    let (kr_earnings, kr_earnings_state) = view.state("kr_earnings");
    for earning in rows_of(kr_earnings, "rows") {
        events.push(earnings_event(
            view,
            "KR",
            earning,
            &["basis", "estimated", "n_samples", "deadline"],
        ));
    }
    for earning in rows_of(us, "earnings") {
        events.push(earnings_event(
            view,
            "US",
            earning,
            &[
                "hour",
                "quarter",
                "year",
                "eps_estimate",
                "revenue_estimate",
                "eps_prior_year_actual",
                "eps_prior_year_period",
                "eps_yoy_status",
                "eps_yoy_delta",
                "eps_yoy_pct",
                "eps_yoy_reason",
            ],
        ));
    }

    for foreign in rows_of(analysis, "foreign_upcoming") {
        let mut reasons = Reasons::default();
        let at = time(
            foreign.get("scheduled_at_utc"),
            "scheduled_at_utc",
            &mut reasons,
        );
        let date = at_kst_date(&at);
        let market = text_of(foreign.get("country")).unwrap_or_default();
        let kind = text_of(foreign.get("kind"));
        let importance_raw = foreign
            .get("importance_raw")
            .cloned()
            .unwrap_or(Value::Null);
        reasons.push("생산자 중요도 미제공 · 미국 밖 일정이라 예상 숫자 없음");
        let id = text_of(foreign.get("event_id")).unwrap_or_else(|| {
            format!(
                "{market}:MACRO:{}:{}",
                kind.as_deref().unwrap_or(""),
                at.as_str().unwrap_or("")
            )
        });
        let mut row = json!({
            "id": id,
            "market": market,
            "kind": "MACRO",
            "code": kind,
            "title": foreign.get("title_raw"),
            "label": null,
            "at": at,
            "date": date,
            "importance": null,
            "importance_raw": importance_raw,
            "expected": null,
            "actual": null,
            "unit": null,
            "released_at": null,
            "previous": {"value": foreign.get("previous_raw"), "initial": null, "revised": null},
            "interpretation": null,
            "reaction": null,
            "earnings": null,
            "source": {
                "quality": null,
                "status": null,
                "url": null,
                "attribution": foreign.get("schedule_source"),
            },
            "blank_reason": reasons.value(),
        });
        join_calendar(view, &mut row);
        events.push(Event {
            date: date_string(&row),
            at: at_string(&row),
            market,
            id: row["id"].as_str().unwrap_or_default().to_string(),
            row,
        });
    }

    // date, then time (a day's untimed items first), then market and id.
    events.sort_by(|a, b| {
        (&a.date, a.at.is_some(), &a.at, &a.market, &a.id).cmp(&(
            &b.date,
            b.at.is_some(),
            &b.at,
            &b.market,
            &b.id,
        ))
    });
    let mut us_reasons = Reasons::default();
    us_reasons.text(us.and_then(|section| section.get("blank_reason")));
    let mut sources = json!({
        "us": {
            "state": us_state,
            "kst_date": field(us, "kst_date"),
            "fetched_at": time(us.and_then(|section| section.get("fetched_at_utc")), "fetched_at_utc", &mut us_reasons),
            "blank_reason": us_reasons.value(),
        },
        "kr_macro": {"state": kr_macro_state, "attribution": field(kr_macro, "attribution")},
        "kr_earnings": {
            "state": kr_earnings_state,
            "kst_date": field(kr_earnings, "kst_date"),
            "source": field(kr_earnings, "source"),
        },
        "macro_analysis": {
            "state": analysis_state,
            "observed_count": field(analysis, "observed_count"),
            "unobserved_count": field(analysis, "unobserved_count"),
            "reaction_history": field(analysis, "reaction_history"),
            "reaction_history_basis": field(analysis, "reaction_history_basis"),
            "foreign_note": field(analysis, "foreign_note"),
        },
    });
    let mut files = vec![surface_file(view.ctx)];
    files.extend(symbol_files(view.importer()));
    if let Some(overlay) = view.semantic {
        sources["semantic"] =
            json!({"state": overlay.calendar.state, "detail": overlay.calendar.detail});
        files.push(overlay.calendar.file.clone());
    }
    ModelOutput {
        data: json!({
            "today_kst": view.today_kst,
            "rows": events.into_iter().map(|event| event.row).collect::<Vec<_>>(),
            "sources": sources,
        }),
        files,
        volatile: &[],
    }
}

/// The semantic join of one calendar row (plan/UI.md §24) — only when the
/// view carries the overlay.
fn join_calendar(view: &View<'_>, row: &mut Value) {
    if let Some(overlay) = view.semantic {
        let id = row["id"].as_str().unwrap_or_default().to_string();
        semantic::apply_calendar(row, overlay.calendar(&id));
    }
}

/// One earnings row (`{KR|US}:EARN:{symbol}:{date}` — the producer has no id).
fn earnings_event(
    view: &View<'_>,
    market: &str,
    earning: &Map<String, Value>,
    keys: &[&str],
) -> Event {
    let mut reasons = Reasons::default();
    let symbol = text_of(earning.get("symbol")).unwrap_or_default();
    let date = normalized_date(earning.get("date"));
    let (name, name_reason) = view.name(Some(market), Some(&symbol), None);
    reasons.extend(name_reason);
    reasons.push("실적 발표 시각 없음(날짜만) · 생산자 중요도 미제공");
    let id = format!("{market}:EARN:{symbol}:{}", date.as_deref().unwrap_or(""));
    let mut row = json!({
        "id": id,
        "market": market,
        "kind": "EARNINGS",
        "code": symbol,
        "title": name,
        "label": null,
        "at": null,
        "date": date,
        "importance": null,
        "expected": null,
        "actual": null,
        "unit": null,
        "released_at": null,
        "previous": null,
        "interpretation": null,
        "reaction": null,
        "earnings": passthrough(Value::Object(pick(earning, keys))),
        "source": {"quality": null, "status": null, "url": null, "attribution": null},
        "blank_reason": reasons.value(),
    });
    join_calendar(view, &mut row);
    Event {
        date: date_string(&row),
        at: None,
        market: market.to_string(),
        id,
        row,
    }
}

fn date_string(row: &Value) -> Option<String> {
    row["date"].as_str().map(str::to_string)
}

fn at_string(row: &Value) -> Option<String> {
    row["at"].as_str().map(str::to_string)
}

/// The KST date of an RFC 3339 `at`.
fn at_kst_date(at: &Value) -> Option<String> {
    at.as_str().and_then(parse_iso_text).and_then(kst_date)
}

// ------------------------------------------------------------- event radar

/// One event being assembled.
struct Item {
    id: String,
    kind: &'static str,
    date: Option<String>,
    importance: Option<String>,
    /// The instant it is ordered by (µs, UTC).
    sort_key: Option<i64>,
    row: Value,
}

/// An event's ordering instant (plan/UI.md §15 review): `at`, else
/// `seen_at`, else the KST midnight of `date`.
fn sort_key(at: &Value, seen_at: &Value, date: Option<&str>) -> Option<i64> {
    let instant = |value: &Value| value.as_str().and_then(parse_iso_text);
    instant(at)
        .or_else(|| instant(seen_at))
        .or_else(|| date.and_then(|date| parse_iso_text(&format!("{date}T00:00:00+09:00"))))
}

/// `ui.event_radar.v1` — disclosures, market news, public-figure posts and
/// each market's latest filing day of ownership filings (the Rust-era
/// producer `ingest_ownership`, [`ownership_markets`]), newest first (`at`, else `seen_at`, else the
/// KST midnight of `date`); `date` is the KST date of `at`, the producer's
/// filing date only for an item without `at` (that date is also `filed_date`);
/// `top5` = today's CRITICAL/HIGH disclosures and HIGH posts by importance then
/// time, topped up with MEDIUM (D2). Interpretations are source-based only
/// (D4): template sentences are not carried; a title-based AI memo is
/// `ai_note` (D3). A post's shapes are fixed: `key_changes` = `{topic, point}`
/// items, `reaction.axis_rows` = `{axis, label_ko, basis, p5, p30, gap}` rows
/// (other keys pass; another shape is `null` with the reason).
pub fn event_radar(view: &View<'_>) -> ModelOutput {
    let (interp, _) = view.state("interpretation");
    let model = field(interp, "model");
    let mut note_reasons = Reasons::default();
    let generated_at = time(
        interp.and_then(|section| section.get("generated_at_utc")),
        "generated_at_utc",
        &mut note_reasons,
    );
    let mut items: Vec<Item> = Vec::new();

    let (disclosures, disclosures_state) = view.state("watchlist_disclosures");
    for row in rows_of(disclosures, "rows") {
        let mut item = disclosure_item(view, row);
        if let Some(overlay) = view.semantic {
            let market = text_of(row.get("market")).unwrap_or_default();
            // The receipt/accession, else the tail of the event id (`SEC:<symbol>:<accession>`).
            let receipt = text_of(row.get("receipt_no"))
                .or_else(|| {
                    text_of(row.get("event_id"))
                        .and_then(|id| id.rsplit(':').next().map(str::to_string))
                })
                .unwrap_or_default();
            if let Some(level) =
                semantic::apply_disclosure(&mut item.row, overlay.disclosure(&market, &receipt))
            {
                item.importance = Some(level);
            }
            semantic::cap_facts(&mut item.row, semantic::LIST_FACTS);
        }
        items.push(item);
    }

    let (kr_news, kr_news_state) = view.state("kr_market_news");
    let kr_notes = rows_of(interp, "kr_news_notes");
    for row in rows_of(kr_news, "rows") {
        let title = text_of(row.get("title"));
        let note = kr_notes
            .iter()
            .find(|note| title.is_some() && text_of(note.get("title")) == title)
            .map(|note| {
                json!({
                    "text": note.get("implication"),
                    "model": model,
                    "generated_at": generated_at,
                    "basis": "TITLE_ONLY",
                })
            });
        let mut reasons = Reasons::default();
        let at = time(row.get("published_at"), "published_at", &mut reasons);
        let mut item = news_item(News {
            market: row.get("market").and_then(Value::as_str).unwrap_or("KR"),
            title,
            at,
            url: row.get("url"),
            source: json!({"name": row.get("source"), "url": https(row.get("url"), &mut reasons)}),
            classification: json!({"category_label": row.get("topic"), "form_label": null, "risk_level": null}),
            ai_note: note,
            provider_text: Value::Null,
            reasons,
        });
        join_news(view, &mut item, row.get("url"));
        items.push(item);
    }

    let (us, us_state) = view.state("us_market");
    let us_notes = rows_of(interp, "news_notes");
    for row in rows_of(us, "news") {
        let headline = text_of(row.get("headline"));
        let note = us_notes
            .iter()
            .find(|note| headline.is_some() && text_of(note.get("headline")) == headline)
            .map(|note| {
                json!({
                    "text": note.get("why_matters"),
                    "kr_impact": note.get("kr_impact"),
                    "model": model,
                    "generated_at": generated_at,
                    "basis": "TITLE_ONLY",
                })
            });
        let mut reasons = Reasons::default();
        let at = epoch_time(row.get("ts_epoch")).unwrap_or(Value::Null);
        if at.is_null() {
            reasons.push("기사 시각(ts_epoch) 없음");
        }
        let mut item = news_item(News {
            market: "US",
            title: headline,
            at,
            url: row.get("url"),
            source: json!({"name": row.get("source"), "url": https(row.get("url"), &mut reasons)}),
            classification: Value::Null,
            ai_note: note,
            provider_text: row.get("summary").cloned().unwrap_or(Value::Null),
            reasons,
        });
        join_news(view, &mut item, row.get("url"));
        items.push(item);
    }

    let (figures, figures_state) = view.state("public_figure_posts");
    // The standalone figure producer's rows (plan/UI.md §24, same row shape)
    // replace the export's when its file is read — the export is written by
    // the legacy slots, which stop at cutover.
    let figure_rows: Vec<&Map<String, Value>> = match view
        .semantic
        .and_then(|overlay| overlay.figures.layer.as_deref())
    {
        Some(layer) => layer.items.values().collect(),
        None => rows_of(figures, "rows"),
    };
    for row in figure_rows {
        let relevance = row
            .get("interpretation")
            .and_then(|interpretation| interpretation.get("relevance"))
            .and_then(Value::as_str)
            .map(str::to_uppercase);
        // LOW (administrative notices) is excluded from the screen by the producer.
        if relevance.as_deref() == Some("LOW") {
            continue;
        }
        let mut item = figure_item(view, row, relevance);
        if let Some(overlay) = view.semantic {
            let person = text_of(row.get("person_id")).unwrap_or_default();
            semantic::apply_figure(&mut item.row, overlay.figure_markets(&person));
        }
        items.push(item);
    }

    let today = view.today_kst.clone();
    let owned = ownership_markets(view);
    let mut ownership_reasons = Reasons::default();
    let mut by_market = Map::new();
    for market in &owned {
        by_market.insert(market.market.to_string(), market.block.clone());
        if let Some(reason) = market.block.get("blank_reason").and_then(Value::as_str) {
            ownership_reasons.push(format!("{} — {reason}", market.market));
        }
    }
    let loaded: Vec<&OwnershipMarket> = owned.iter().filter(|m| m.loaded).collect();
    let latest = loaded.iter().filter_map(|m| m.latest.clone()).max();
    let ownership_block = json!({
        "today_count": (!loaded.is_empty()).then(|| loaded.iter().map(|m| m.today_count).sum::<usize>()),
        "latest_filed_date": latest,
        "latest_day_count": latest.as_ref().map(|date| loaded
            .iter()
            .filter(|m| m.latest.as_ref() == Some(date))
            .map(|m| m.latest_count)
            .sum::<usize>()),
        "by_market": by_market,
        "blank_reason": ownership_reasons.value(),
    });
    let mut ownership_states = Vec::new();
    for market in owned {
        ownership_states.push((market.source_name, market.state));
        items.extend(market.rows);
    }

    // Newest first, then type and id for a stable order; an item with no
    // time at all last.
    items.sort_by(|a, b| {
        b.sort_key
            .cmp(&a.sort_key)
            .then_with(|| a.kind.cmp(b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    let top5 = top_events(&items, today.as_deref());

    let ai_notes = json!({
        "kr_news_notes": field(interp, "kr_news_notes"),
        "news_notes": field(interp, "news_notes"),
        "ownership_summary": field(interp, "ownership_summary"),
        "model": model,
        "generated_at": generated_at,
        "blank_reason": note_reasons.value(),
    });
    let mut files = vec![surface_file(view.ctx)];
    files.extend(symbol_files(view.importer()));
    files.push(file(
        view.importer(),
        SourceId::KrOwnershipEvents,
        "KR 지분 공시 없음 — 지분 공시 수집 작업(국장)이 아직 돌지 않음",
    ));
    files.push(file(
        view.importer(),
        SourceId::UsOwnershipEvents,
        "US 지분 공시 없음 — 지분 공시 수집 작업(미장)이 아직 돌지 않음",
    ));
    let mut sources = json!({
        "watchlist_disclosures": disclosures_state,
        "kr_market_news": kr_news_state,
        "us_market": us_state,
        "public_figure_posts": figures_state,
    });
    for (name, state) in ownership_states {
        sources[name] = state;
    }
    let mut data = json!({
        "today_kst": today,
        "items": items.into_iter().map(|item| item.row).collect::<Vec<_>>(),
        "top5": top5,
        "ownership": ownership_block,
        "ai_notes": ai_notes,
        "sources": sources,
    });
    if let Some(overlay) = view.semantic {
        data["sources"]["semantic_disclosures"] = overlay.disclosures.state.clone();
        data["sources"]["semantic_news"] = overlay.news.state.clone();
        data["sources"]["semantic_figures"] = overlay.figures.state.clone();
        data["semantic"] = json!({
            "disclosures": overlay.disclosures.detail,
            "news": overlay.news.detail,
            "figures": overlay.figures.detail,
        });
        files.extend(overlay.files(&[&overlay.disclosures, &overlay.news, &overlay.figures]));
    }
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// The semantic join of one news item (plan/UI.md §24) — keyed by the URL the
/// feed wrote; only when the view carries the overlay.
fn join_news(view: &View<'_>, item: &mut Item, url: Option<&Value>) {
    let Some(overlay) = view.semantic else {
        return;
    };
    let lookup = match url.and_then(Value::as_str).filter(|url| !url.is_empty()) {
        Some(url) => overlay.news(url),
        None => semantic::Lookup::NotProcessed,
    };
    let level = semantic::apply_news(&mut item.row, lookup, |market, code| {
        view.symbol(Some(market), code, None).0
    });
    semantic::cap_facts(&mut item.row, semantic::LIST_FACTS);
    if level.is_some() {
        item.importance = level;
    }
}

/// `top5` (D2): today's items only; disclosures CRITICAL/HIGH and posts HIGH
/// by importance then time (newest first), then MEDIUM of either to fill.
fn top_events(items: &[Item], today: Option<&str>) -> Vec<String> {
    let Some(today) = today else {
        return Vec::new();
    };
    let rank = |item: &Item| -> Option<u8> {
        match (item.kind, item.importance.as_deref()) {
            ("DISCLOSURE", Some("CRITICAL")) => Some(0),
            ("DISCLOSURE", Some("HIGH")) | ("FIGURE", Some("HIGH")) => Some(1),
            ("DISCLOSURE", Some("MEDIUM")) | ("FIGURE", Some("MEDIUM")) => Some(2),
            _ => None,
        }
    };
    let mut ranked: Vec<(u8, &Item)> = items
        .iter()
        .filter(|item| item.date.as_deref() == Some(today))
        .filter_map(|item| rank(item).map(|rank| (rank, item)))
        .collect();
    // `items` is newest first already; a stable sort by rank keeps that order.
    ranked.sort_by_key(|(rank, _)| *rank);
    ranked
        .into_iter()
        .take(TOP_EVENTS)
        .map(|(_, item)| item.id.clone())
        .collect()
}

fn disclosure_item(view: &View<'_>, row: &Map<String, Value>) -> Item {
    let mut reasons = Reasons::default();
    let market = text_of(row.get("market"));
    let symbol = text_of(row.get("symbol"));
    let at = time(row.get("accepted_at"), "accepted_at", &mut reasons);
    let seen_at = time(
        row.get("first_seen_at_utc"),
        "first_seen_at_utc",
        &mut reasons,
    );
    if at.is_null() {
        reasons.push("접수 시각 없음(제출일·처음 본 시각만)");
    }
    let filed_date = normalized_date(row.get("filed_date"));
    let date = at_kst_date(&at).or_else(|| filed_date.clone());
    let id = text_of(row.get("event_id")).unwrap_or_else(|| {
        format!(
            "DISC:{}:{}",
            text_of(row.get("source")).unwrap_or_default(),
            text_of(row.get("receipt_no")).unwrap_or_default()
        )
    });
    let symbols = match symbol.as_deref() {
        Some(code) => {
            let producer = row.get("name").or_else(|| row.get("company_name"));
            let (entry, reason) = view.symbol(market.as_deref(), code, producer);
            reasons.extend(reason);
            vec![entry]
        }
        None => Vec::new(),
    };
    let status = text_of(row.get("llm_status"));
    let findings: Vec<Value> = row
        .get("findings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|finding| finding.is_object())
        .map(|finding| passthrough(finding.clone()))
        .collect();
    let mut interpretation_reasons = Reasons::default();
    let key_changes = if findings.is_empty() {
        // The document status travels as its own field (`document_status`); the
        // sentence carries no producer code (plan/UI.md §15 "코드는 자연어로").
        interpretation_reasons.push("원문 추출 사실 없음");
        Value::Null
    } else {
        Value::Array(findings)
    };
    let digest = row.get("llm_digest").and_then(Value::as_object);
    let meaning = match digest {
        Some(digest) => {
            let mut digest_reasons = Reasons::default();
            let created = time(digest.get("created_at"), "created_at", &mut digest_reasons);
            interpretation_reasons.extend(digest_reasons.0);
            json!({
                "text": digest.get("summary"),
                "keywords": digest.get("keywords"),
                "cited_finding_ids": digest.get("cited_finding_ids"),
                "model": digest.get("model"),
                "generated_at": created,
                "basis": "DOCUMENT",
            })
        }
        None => {
            // The digest status travels as `status`.
            interpretation_reasons.push("원문 AI 요약 없음");
            Value::Null
        }
    };
    interpretation_reasons.push("방향·리스크 판단 없음 — 생산자 미제공");
    let title = row.get("title").cloned().unwrap_or(Value::Null);
    let interpretation = json!({
        "what": title,
        "key_changes": key_changes,
        "meaning": meaning,
        "direction_risk": null,
        "status": status,
        "document_status": row.get("document_status"),
        "blank_reason": interpretation_reasons.value(),
    });
    let importance = text_of(row.get("importance"));
    let order = sort_key(&at, &seen_at, date.as_deref());
    let item = json!({
        "id": id,
        "type": "DISCLOSURE",
        "market": market,
        "at": at,
        "seen_at": seen_at,
        "date": date,
        "filed_date": filed_date,
        "title": title,
        "source": {"name": row.get("source"), "url": https(row.get("source_url"), &mut reasons)},
        "importance": importance,
        "classification": {
            "category_label": row.get("category_label"),
            "form_label": row.get("form_label"),
            "risk_level": row.get("risk_level"),
        },
        "symbols": symbols,
        "interpretation": interpretation,
        "ai_note": null,
        "provider_text": null,
        "reaction": null,
        "blank_reason": reasons.value(),
    });
    Item {
        sort_key: order,
        id,
        kind: "DISCLOSURE",
        date,
        importance,
        row: item,
    }
}

/// One news row of either market.
struct News<'a> {
    market: &'a str,
    title: Option<String>,
    at: Value,
    url: Option<&'a Value>,
    source: Value,
    classification: Value,
    ai_note: Option<Value>,
    provider_text: Value,
    reasons: Reasons,
}

/// A news item: no source provides an id, so it is `NEWS:` + the URL's
/// (else the title's) short hash.
fn news_item(news: News<'_>) -> Item {
    let News {
        market,
        title,
        at,
        url,
        source,
        classification,
        ai_note,
        provider_text,
        mut reasons,
    } = news;
    let key = url
        .and_then(Value::as_str)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .or_else(|| title.clone())
        .unwrap_or_default();
    let id = format!("NEWS:{}", short_hash(&key));
    let date = at_kst_date(&at);
    let order = sort_key(&at, &Value::Null, date.as_deref());
    reasons.push("생산자 중요도 없음 · 처음 본 시각 없음");
    if ai_note.is_none() {
        reasons.push("이 기사의 AI 메모 없음");
    }
    let item = json!({
        "id": id,
        "type": "NEWS",
        "market": market,
        "at": at,
        "seen_at": null,
        "date": date,
        "filed_date": null,
        "title": title,
        "source": source,
        "importance": null,
        "classification": classification,
        "symbols": [],
        "interpretation": null,
        "ai_note": ai_note,
        "provider_text": provider_text,
        "reaction": null,
        "blank_reason": format!(
            "기사 본문 미수집 — 제목·링크만(원문 기반 해석 없음){}",
            match reasons.value() {
                Value::String(more) => format!(" · {more}"),
                _ => String::new(),
            }
        ),
    });
    Item {
        sort_key: order,
        id,
        kind: "NEWS",
        date,
        importance: None,
        row: item,
    }
}

fn figure_item(view: &View<'_>, row: &Map<String, Value>, relevance: Option<String>) -> Item {
    let mut reasons = Reasons::default();
    let post_id = text_of(row.get("post_id")).unwrap_or_default();
    let id = format!("FIGURE:{post_id}");
    let at = time(
        row.get("published_at_utc"),
        "published_at_utc",
        &mut reasons,
    );
    let seen_at = time(
        row.get("collected_at_utc"),
        "collected_at_utc",
        &mut reasons,
    );
    let date = at_kst_date(&at);
    reasons.push("인물 원문은 시장 귀속 없음(생산자 필드 없음)");
    let symbols: Vec<Value> = row
        .get("mapped_symbols")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|code| {
            let (entry, reason) = view.symbol(None, code, None);
            reasons.extend(reason);
            entry
        })
        .collect();
    let interpretation_row = row.get("interpretation").and_then(Value::as_object);
    let digest = row.get("original_digest").and_then(Value::as_object);
    let status = digest.and_then(|digest| text_of(digest.get("status")));
    let mut interpretation_reasons = Reasons::default();
    let produced = status.as_deref() == Some("PRODUCED");
    if !produced {
        interpretation_reasons.push(format!(
            "원문 AI 해석 {}{}",
            status.as_deref().unwrap_or("없음"),
            digest
                .and_then(|digest| text_of(digest.get("reason")))
                .map(|reason| format!(" — {reason}"))
                .unwrap_or_default()
        ));
    }
    let digest_field = |key: &str| {
        if produced {
            digest
                .and_then(|digest| digest.get(key))
                .cloned()
                .unwrap_or(Value::Null)
        } else {
            Value::Null
        }
    };
    let mut digest_reasons = Reasons::default();
    let generated_at = if produced {
        time(
            digest.and_then(|digest| digest.get("created_at_utc")),
            "created_at_utc",
            &mut digest_reasons,
        )
    } else {
        Value::Null
    };
    interpretation_reasons.extend(digest_reasons.0);
    let reaction = reaction_reading(row.get("reaction_reading"));
    // Direction and risk: the post's stance and the reading's code.
    // A post from the figure producer carries its tone as a calibrated
    // classification (plan/UI.md §24, "AI 분류 — 매매 판단 아님"): that label,
    // never the generated digest's stance.
    let direction_risk = if let Some(tone) = row.get("tone").and_then(Value::as_object) {
        let mut block = semantic::classified_stance(Some(tone));
        block.insert("stance_evidence".into(), Value::Null);
        block.insert(
            "confirmation".into(),
            reaction.get("confirmation").cloned().unwrap_or(Value::Null),
        );
        Value::Object(block)
    } else if produced || !reaction.is_null() {
        json!({
            "stance": digest_field("stance"),
            "stance_evidence": digest_field("stance_evidence"),
            "confirmation": reaction.get("confirmation"),
        })
    } else {
        Value::Null
    };
    let meaning = if produced {
        json!({
            "text": digest_field("summary"),
            "model": digest_field("model"),
            "generated_at": generated_at,
            "source_truncated": digest_field("source_truncated"),
            "source_read_url": digest_field("source_read_url"),
            "basis": "DOCUMENT",
        })
    } else {
        Value::Null
    };
    let title = row.get("title").cloned().unwrap_or(Value::Null);
    let key_changes = key_points(digest_field("key_points"), &mut interpretation_reasons);
    let interpretation = json!({
        "what": title,
        "key_changes": key_changes,
        "meaning": meaning,
        "direction_risk": direction_risk,
        "status": status,
        "document_status": null,
        "blank_reason": interpretation_reasons.value(),
    });
    let order = sort_key(&at, &seen_at, date.as_deref());
    let item = json!({
        "id": id,
        "type": "FIGURE",
        "market": null,
        "at": at,
        "seen_at": seen_at,
        "date": date,
        "filed_date": null,
        "title": title,
        "source": {"name": row.get("display_name"), "url": https(row.get("source_url"), &mut reasons)},
        "importance": relevance,
        "classification": {
            "category_label": interpretation_row.and_then(|interpretation| interpretation.get("category")),
            "form_label": row.get("platform"),
            "risk_level": null,
        },
        "symbols": symbols,
        "interpretation": interpretation,
        "ai_note": null,
        "provider_text": row.get("excerpt"),
        "reaction": reaction,
        "blank_reason": reasons.value(),
    });
    Item {
        sort_key: order,
        id,
        kind: "FIGURE",
        date,
        importance: relevance,
        row: item,
    }
}

/// An ownership file older than this is `STALE`: the producer runs at least
/// once a day per market (`ingest_ownership` schedule), so 36 hours is a day
/// missed with slack.
const OWNERSHIP_STALE_US: i64 = 36 * 3_600 * 1_000_000;

/// One market's ownership filings, projected for the radar.
struct OwnershipMarket {
    market: &'static str,
    /// `sources` key of its state.
    source_name: &'static str,
    loaded: bool,
    latest: Option<String>,
    latest_count: usize,
    today_count: usize,
    /// `ownership.by_market.<market>`.
    block: Value,
    /// `sources.<source_name>` (§15 state).
    state: Value,
    /// The latest filing day's rows.
    rows: Vec<Item>,
}

/// Both markets' `ownership_events.v1` files (`legacy_import::ownership`):
/// per market, its own date today, the latest filing date in the file and
/// that day's rows. A file that is absent, unreadable or older than
/// [`OWNERSHIP_STALE_US`] says so; its rows (when readable) still show, with
/// the state saying how old they are.
fn ownership_markets(view: &View<'_>) -> Vec<OwnershipMarket> {
    let sources = &view.importer().sources;
    [
        ("KR", "kr_ownership_events", &sources.kr_ownership),
        ("US", "us_ownership_events", &sources.us_ownership),
    ]
    .into_iter()
    .map(|(market, source_name, slot)| {
        let today = market_trading_date(market, view.ctx.now_us);
        let blank = |reason: String| {
            (
                json!({
                    "today": today, "today_count": null, "latest_filed_date": null,
                    "latest_day_count": null, "window_from": null, "window_through": null,
                    "complete_through": null, "produced_at": null, "importance_rule": null,
                    "blank_reason": reason,
                }),
                json!({
                    "status": null, "health": null, "error_code": null, "as_of": null,
                    "as_of_date": null, "as_of_basis": null, "blank_reason": reason,
                }),
            )
        };
        let file = match &slot.outcome {
            Outcome::Loaded(file) => file,
            Outcome::Missing => {
                let (block, state) = blank(format!(
                    "지분 공시 없음 — 지분 공시 수집 작업({market})이 아직 돌지 않음"
                ));
                return OwnershipMarket {
                    market,
                    source_name,
                    loaded: false,
                    latest: None,
                    latest_count: 0,
                    today_count: 0,
                    block,
                    state,
                    rows: Vec::new(),
                };
            }
            Outcome::Unreadable(reason) => {
                let (block, state) = blank(format!("지분 공시 산출물 판독 불가 — {reason}"));
                return OwnershipMarket {
                    market,
                    source_name,
                    loaded: false,
                    latest: None,
                    latest_count: 0,
                    today_count: 0,
                    block,
                    state,
                    rows: Vec::new(),
                };
            }
        };
        let mut reasons = Reasons::default();
        let produced_us = file.produced_at_ns / 1_000;
        let produced_at = rfc3339_micros(produced_us);
        let stale = view.ctx.now_us.saturating_sub(produced_us) > OWNERSHIP_STALE_US;
        if stale {
            reasons.push("산출물이 36시간보다 오래됨 — 생산자 일정 확인");
        }
        let partial: Vec<String> = file
            .sources
            .iter()
            .filter(|run| run.status != "OK")
            .map(|run| {
                format!(
                    "{} {}{}",
                    run.source_id,
                    run.status,
                    run.detail
                        .as_ref()
                        .map(|detail| format!("({detail})"))
                        .unwrap_or_default()
                )
            })
            .collect();
        for line in &partial {
            reasons.push(line.clone());
        }
        let latest = file.events.iter().map(|row| row.filed_date).max();
        let on = |date: Option<chrono::NaiveDate>| {
            file.events
                .iter()
                .filter(|row| Some(row.filed_date) == date)
                .count()
        };
        let today_date = today
            .as_deref()
            .and_then(|text| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok());
        let complete_through = file
            .sources
            .iter()
            .filter_map(|run| run.complete_through)
            .min();
        let health = if stale {
            "STALE"
        } else if !partial.is_empty() {
            "PARTIAL"
        } else if file.events.is_empty() {
            "EMPTY"
        } else {
            "LIVE"
        };
        let rows = file
            .events
            .iter()
            .filter(|row| Some(row.filed_date) == latest)
            .map(|row| ownership_row(view, row))
            .collect();
        OwnershipMarket {
            market,
            source_name,
            loaded: true,
            latest: latest.map(|date| date.to_string()),
            latest_count: on(latest),
            today_count: on(today_date),
            block: json!({
                "today": today,
                "today_count": on(today_date),
                "latest_filed_date": latest.map(|date| date.to_string()),
                "latest_day_count": on(latest),
                "window_from": file.window.from.to_string(),
                "window_through": file.window.through.to_string(),
                "complete_through": complete_through.map(|date| date.to_string()),
                "produced_at": produced_at,
                "importance_rule": file.importance_rule,
                "blank_reason": reasons.value(),
            }),
            state: json!({
                "status": "OBSERVED",
                "health": health,
                "error_code": null,
                "as_of": produced_at,
                "as_of_date": null,
                "as_of_basis": "SECTION",
                "blank_reason": reasons.value(),
            }),
            rows,
        }
    })
    .collect()
}

/// A readable label per `ownership_events.v1` form.
fn ownership_form_label(form: &str) -> &'static str {
    match form {
        "ELESTOCK" => "임원·주요주주 소유보고",
        "MAJORSTOCK" => "대량보유(5%) 보고",
        "FORM4" => "내부자 거래(Form 4)",
        "SC13D" => "대량보유(13D)",
        "SC13G" => "대량보유(13G)",
        _ => "지분 공시",
    }
}

/// One `OWNERSHIP` item: the producer's facts, its link and its declared
/// importance; `at` only where the source gives an instant (SEC acceptance),
/// otherwise the filing date.
fn ownership_row(view: &View<'_>, row: &crate::legacy_import::ownership::OwnershipRow) -> Item {
    let mut reasons = Reasons::default();
    let at = match &row.filed_at {
        Some(text) => match utc_time(text) {
            Ok(stamp) => json!(stamp),
            Err(why) => {
                reasons.push(format!("접수 시각 {why}"));
                Value::Null
            }
        },
        None => {
            reasons.push("원천이 제출일만 줌(시각 없음)");
            Value::Null
        }
    };
    let filed_date = row.filed_date.to_string();
    let date = at_kst_date(&at).unwrap_or_else(|| filed_date.clone());
    let producer_name = row.name.clone().map(Value::String);
    let (entry, reason) = view.symbol(
        Some(row.market.as_str()),
        &row.instrument_id,
        producer_name.as_ref(),
    );
    reasons.extend(reason);
    if let Some(why) = &row.detail_reason {
        reasons.push(format!("세부 없음 — {why}"));
    }
    let title = match &row.filer {
        Some(filer) => format!("{} — {filer}", ownership_form_label(&row.form)),
        None => ownership_form_label(&row.form).to_string(),
    };
    let source_name = if row.event_id.starts_with("SEC:") {
        "SEC"
    } else {
        "DART"
    };
    let order = sort_key(&at, &Value::Null, Some(&date));
    let item = json!({
        "id": row.event_id,
        "type": "OWNERSHIP",
        "market": row.market,
        "at": at,
        "seen_at": null,
        "date": date,
        "filed_date": filed_date,
        "title": title,
        "source": {"name": source_name, "url": row.url},
        "importance": row.importance,
        "classification": {
            "category_label": ownership_form_label(&row.form),
            "form_label": row.form_label,
            "risk_level": null,
        },
        "symbols": [entry],
        "interpretation": {
            "what": title,
            "key_changes": crate::legacy_import::ownership::facts(row),
            "meaning": null,
            "direction_risk": null,
            "status": null,
            "document_status": row.detail_status,
            "blank_reason": format!(
                "지분 해석 생산자 없음 — 사실 행만 · 중요도 = 선언 규칙({})",
                row.importance_basis
            ),
        },
        "ai_note": null,
        "provider_text": null,
        "reaction": null,
        "blank_reason": reasons.value(),
    });
    Item {
        sort_key: order,
        id: row.event_id.clone(),
        kind: "OWNERSHIP",
        date: Some(date),
        importance: row.importance.clone(),
        row: item,
    }
}

// -------------------------------------------------------------- automation

/// `today_fill_count` of one ledger: `FILL`/`PARTIAL_FILL` rows of today's KST
/// partition; a missing partition is 0 (the producer's rule) with the newest
/// partition named; an unreadable partition, or a ledger directory that
/// cannot be listed (its absence is then not known), is `null`.
fn fills(
    outcome: &Outcome<TradeEvents>,
    today: Option<&str>,
    last_partition: &Result<Option<String>, String>,
    reasons: &mut Reasons,
) -> Value {
    let today = today.unwrap_or("오늘");
    match outcome {
        Outcome::Loaded(events) => {
            if events.malformed > 0 {
                reasons.push(format!(
                    "체결 원장 {}행 판독 불가 — 체결 수에서 제외",
                    events.malformed
                ));
            }
            json!(events.fills)
        }
        Outcome::Missing => match last_partition {
            Ok(last) => {
                reasons.push(format!(
                    "{today} 체결 원장 파티션 없음 — 체결 0건(마지막 파티션 {})",
                    last.as_deref().unwrap_or("없음")
                ));
                json!(0)
            }
            Err(error) => {
                reasons.push(format!(
                    "{today} 체결 원장 파티션 없음, 원장 디렉터리 판독 불가 — 체결 수 모름: {error}"
                ));
                Value::Null
            }
        },
        Outcome::Unreadable(reason) => {
            reasons.push(format!("체결 원장 판독 불가: {reason}"));
            Value::Null
        }
    }
}

/// The lanes whose items are waiting entries (this contract's
/// `waiting_count` definition).
const WAITING_LANES: [&str; 2] = ["WATCHING", "READY"];

/// One market's lanes: `lane_counts{lane: count|null}`,
/// `lane_status{lane: {status, missing_capability}}` (the producer's) and
/// `waiting_count`.
struct Lanes {
    counts: Value,
    status: Value,
    waiting: Value,
}

/// The KR lanes (`auto.lanes`). A lane's count is its `items` counted; it is
/// `null` when the producer declares the lane `UNSUPPORTED` (its empty list
/// is a missing capability, not zero — `lane_status` says which) or when the
/// lane has no item list. `waiting_count` is `null` unless both waiting lanes
/// are counted.
fn kr_lanes(lanes: &Map<String, Value>, reasons: &mut Reasons) -> Lanes {
    let mut counts = Map::new();
    let mut status = Map::new();
    for (lane, block) in lanes {
        let declared = block.get("status").cloned().unwrap_or(Value::Null);
        let missing = block
            .get("missing_capability")
            .cloned()
            .unwrap_or(Value::Null);
        let count = if !block.is_object() {
            reasons.push(format!("레인 {lane} 이 객체가 아님 — 개수 모름"));
            Value::Null
        } else if declared.as_str() == Some("UNSUPPORTED") {
            Value::Null
        } else {
            match block.get("count") {
                Some(count @ Value::Number(_)) => count.clone(),
                _ => {
                    reasons.push(format!("레인 {lane} 에 항목 목록 없음 — 개수 모름"));
                    Value::Null
                }
            }
        };
        counts.insert(lane.clone(), count);
        status.insert(
            lane.clone(),
            json!({"status": declared, "missing_capability": missing}),
        );
    }
    let known = |lane: &str| counts.get(lane).and_then(Value::as_u64);
    let unknown: Vec<&str> = WAITING_LANES
        .into_iter()
        .filter(|lane| known(lane).is_none())
        .collect();
    let waiting = if unknown.is_empty() {
        json!(WAITING_LANES.into_iter().filter_map(known).sum::<u64>())
    } else {
        reasons.push(format!(
            "대기 수 모름 — {} 레인 개수 모름",
            unknown.join("·")
        ));
        Value::Null
    };
    Lanes {
        counts: Value::Object(counts),
        status: Value::Object(status),
        waiting,
    }
}

/// `ui.automation.v1` summary — per market: holdings, waiting entries, lane
/// counts and today's fills, and what `as_of` is (`as_of_basis`: KR
/// `EXPORT_CUTOFF` — the export's cutoff; US `FILE_MTIME` — the book has no
/// write time of its own). Mode, runner and entry pause are `ui.safety.v1`'s.
pub fn automation(view: &View<'_>) -> ModelOutput {
    let importer = view.importer();
    let s = &importer.sources;
    let now = view.ctx.now_us;
    let today = view.today_kst.as_deref();

    let mut kr_reasons = Reasons::default();
    let (positions, positions_state) = view.state("positions");
    let holding = match positions.map(|section| section.counts.get("rows")) {
        Some(Some(count)) => json!(count),
        Some(None) => {
            kr_reasons.push("positions 에 rows 목록 없음");
            Value::Null
        }
        None => {
            kr_reasons.text(positions_state.get("blank_reason"));
            Value::Null
        }
    };
    let (auto, auto_state) = view.state("auto");
    let lanes = match auto.and_then(|section| section.get("lanes")) {
        Some(Value::Object(raw)) => kr_lanes(raw, &mut kr_reasons),
        _ => {
            kr_reasons.push(match auto {
                Some(_) => "auto 에 lanes 없음".to_string(),
                None => auto_state
                    .get("blank_reason")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
            Lanes {
                counts: Value::Null,
                status: Value::Null,
                waiting: Value::Null,
            }
        }
    };
    let kr_fills = fills(
        &s.kr_trade_events.outcome,
        today,
        &importer.kr_last_partition,
        &mut kr_reasons,
    );
    let kr_as_of = view.ctx.freshness.generated_at_us.and_then(rfc3339_micros);
    let kr = json!({
        "trading_date": market_trading_date("KR", now),
        "holding_count": holding,
        "waiting_count": lanes.waiting,
        "lane_counts": lanes.counts,
        "lane_status": lanes.status,
        "today_fill_count": kr_fills,
        "fill_partition_date": today,
        "as_of_basis": kr_as_of.as_ref().map(|_| "EXPORT_CUTOFF"),
        "as_of": kr_as_of,
        "blank_reason": kr_reasons.value(),
    });

    let mut us_reasons = Reasons::default();
    let book: Option<&UsBook> = match &s.us_book.outcome {
        Outcome::Loaded(book) => Some(book),
        Outcome::Missing => {
            us_reasons.push("미장 shadow 장부 없음(us_shadow_book.json)");
            None
        }
        Outcome::Unreadable(reason) => {
            us_reasons.push(reason.clone());
            None
        }
    };
    let us_fills = fills(
        &s.us_trade_events.outcome,
        today,
        &importer.us_last_partition,
        &mut us_reasons,
    );
    let book_as_of = book
        .and(importer.file_state(SourceId::UsShadowBook).meta)
        .and_then(|meta| meta.modified_us)
        .and_then(rfc3339_micros);
    // The US plan's state axis is the book's band state (`_pipeline_block`):
    // every band is a supported lane.
    let us_lane_status = book.map(|book| {
        book.band_states
            .keys()
            .map(|band| {
                (
                    band.clone(),
                    json!({"status": "SUPPORTED", "missing_capability": null}),
                )
            })
            .collect::<Map<String, Value>>()
    });
    let us = json!({
        "trading_date": market_trading_date("US", now),
        "holding_count": book.map(|book| book.positions),
        "waiting_count": book.map(|book| book.pending),
        "lane_counts": book.map(|book| &book.band_states),
        "lane_status": us_lane_status,
        "today_fill_count": us_fills,
        "fill_partition_date": today,
        "as_of_basis": book_as_of.as_ref().map(|_| "FILE_MTIME"),
        "as_of": book_as_of,
        "blank_reason": us_reasons.value(),
    });
    ModelOutput {
        data: json!({"markets": {"KR": kr, "US": us}}),
        files: vec![
            surface_file(view.ctx),
            file(
                importer,
                SourceId::UsShadowBook,
                "미장 shadow 장부 없음 — 미장 러너가 아직 쓰지 않음",
            ),
            file(
                importer,
                SourceId::KrTradeEvents,
                "오늘(KST) 체결 원장 파티션 없음 — 체결 0건(생산자 규칙)",
            ),
            file(
                importer,
                SourceId::UsTradeEvents,
                "오늘(KST) 체결 원장 파티션 없음 — 체결 0건(생산자 규칙)",
            ),
        ],
        volatile: &[],
    }
}

// -------------------------------------------------------------- candidates

/// The row columns of `ui.candidate_row.v1`, in order.
const ROW_KEYS: [&str; 15] = [
    "display_rank",
    "rank",
    "symbol",
    "name",
    "candidate_grade",
    "entry_strategy",
    "scan_strategy",
    "context_score",
    "style",
    "board",
    "sector_rs_flag",
    "scenario_match_status",
    "current_price",
    "current_price_asof",
    "current_price_stale",
];

/// `ui.candidate_row.v1` — `limit` = `Some(5)` for `view=top5`, `None` for
/// `view=full`. KR rows by `display_rank`; US rows in file order from the
/// latest `US_*.json`.
pub fn candidates(view: &View<'_>, limit: Option<usize>) -> ModelOutput {
    let kr = kr_candidates(view, limit);
    let (us, us_file) = us_candidates(view, limit);
    let mut files = vec![surface_file(view.ctx), us_file];
    files.extend(symbol_files(view.importer()));
    ModelOutput {
        data: json!({
            "view": if limit.is_some() { "top5" } else { "full" },
            "markets": {"KR": kr, "US": us},
        }),
        files,
        volatile: &[],
    }
}

fn session_date(view: &View<'_>) -> Option<String> {
    view.section("briefing_session")
        .and_then(|section| section.get("session_date"))
        .and_then(|value| normalized_date(Some(value)))
}

fn kr_candidates(view: &View<'_>, limit: Option<usize>) -> Value {
    let now = view.ctx.now_us;
    let (section, state) = view.state("candidates");
    let Some(section) = section else {
        return json!({
            "scan": null, "funnel": null, "rows": [],
            "blank_reason": state.get("blank_reason"),
        });
    };
    let mut reasons = Reasons::default();
    reasons.text(section.blank_reason.as_ref());
    let trading_date = normalized_date(section.get("trading_date"));
    let briefing_session = session_date(view);
    let before_session = match (&trading_date, &briefing_session) {
        (Some(trading), Some(session)) => json!(trading < session),
        _ => {
            reasons.push("스캔 거래일 또는 브리핑 세션 기준일 없음 — 세션 비교 불가");
            Value::Null
        }
    };
    let expires = section.get("expires_at").and_then(Value::as_str);
    if expires.is_some_and(|expires| is_expired(expires, now)) {
        reasons.push("후보 파일 만료(expires_at 경과)");
    }
    let mut time_reasons = Reasons::default();
    let scan = json!({
        "latest_file": section.get("latest_file"),
        "trading_date": section.get("trading_date"),
        "observed_trading_date": null,
        "scan_mode": section.get("scan_mode"),
        "created_at": time(section.get("created_at_utc"), "created_at_utc", &mut time_reasons),
        "expires_at": time(section.get("expires_at"), "expires_at", &mut time_reasons),
        "expired": expires.map(|expires| is_expired(expires, now)),
        "freshness": scan_freshness(age_minutes(section.get("created_at_utc"), now)),
        "before_session": before_session,
        "count": section.get("count"),
        "health": section.health,
        "blank_reason": format!("국장 export 에 관측일(observed_trading_date) 없음{}", match time_reasons.value() {
            Value::String(more) => format!(" · {more}"),
            _ => String::new(),
        }),
    });
    let evidence = section.get("scan_run_evidence").and_then(Value::as_object);
    let (funnel_section, funnel_state) = view.state("intake_funnel");
    let mut funnel_reasons = Reasons::default();
    if evidence.is_none() {
        funnel_reasons.push(format!(
            "스캔 깔때기 근거 없음(scan_evidence_status {})",
            text(section.get("scan_evidence_status")).unwrap_or_else(|| "미상".to_string())
        ));
    }
    if funnel_section.is_none() {
        funnel_reasons.text(funnel_state.get("blank_reason"));
    }
    let evidence_field = |key: &str| {
        evidence
            .and_then(|evidence| evidence.get(key))
            .cloned()
            .unwrap_or(Value::Null)
    };
    let funnel = json!({
        "universe_count": evidence_field("universe_count"),
        "filtered_count": evidence_field("filtered_count"),
        "scout_count": evidence_field("scout_count"),
        "candidate_count": evidence_field("candidate_count"),
        "scenario_attempts": field(funnel_section, "scenario_attempts"),
        "converted": field(funnel_section, "converted"),
        "skipped_total": field(funnel_section, "skipped_total"),
        "skipped_by_reason": field(funnel_section, "skipped_by_reason"),
        "intake_rate": field(funnel_section, "intake_rate"),
        "blank_reason": funnel_reasons.value(),
    });
    let mut items: Vec<&Map<String, Value>> = rows_of(Some(section), "items");
    // `display_rank` ascending; a row without one after the ranked rows (stable).
    items.sort_by_key(|row| {
        let rank = row.get("display_rank").and_then(Value::as_i64);
        (rank.is_none(), rank.unwrap_or(0))
    });
    let rows: Vec<Value> = items
        .into_iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|row| kr_row(view, row))
        .collect();
    json!({"scan": scan, "funnel": funnel, "rows": rows, "blank_reason": reasons.value()})
}

fn kr_row(view: &View<'_>, row: &Map<String, Value>) -> Value {
    let mut reasons = Reasons::default();
    let symbol = row.get("symbol").and_then(Value::as_str);
    let (name, name_reason) = view.name(Some("KR"), symbol, None);
    reasons.extend(name_reason);
    let mut out = Map::new();
    for key in ROW_KEYS {
        let value = match key {
            "name" => name.clone(),
            "candidate_grade" => match row.get("candidate_grade") {
                Some(grade @ Value::Object(_)) => grade.clone(),
                Some(Value::String(reason)) => {
                    reasons.push(format!("등급 없음 — {reason}"));
                    Value::Null
                }
                _ => Value::Null,
            },
            "current_price_asof" => time(row.get(key), "current_price_asof", &mut reasons),
            _ => row.get(key).cloned().unwrap_or(Value::Null),
        };
        out.insert(key.to_string(), value);
    }
    if row.get("current_price").is_none_or(Value::is_null) {
        reasons.push("현재가 마크 없음");
    }
    out.insert("blank_reason".into(), reasons.value());
    Value::Object(out)
}

fn us_candidates(view: &View<'_>, limit: Option<usize>) -> (Value, SourceFile) {
    let importer = view.importer();
    let now = view.ctx.now_us;
    let state = importer.file_state(SourceId::UsCandidates);
    let missing = "US 후보 파일 없음 — 앱 워커의 PRE/AFTER 자동 스캔 대기.";
    let offline =
        |reason: String| json!({"scan": null, "funnel": null, "rows": [], "blank_reason": reason});
    let parsed: &UsCandidates = match &importer.sources.us_candidates.outcome {
        Outcome::Missing => {
            return (
                offline(missing.to_string()),
                SourceFile::of(&state, None, missing),
            );
        }
        Outcome::Unreadable(reason) => {
            return (
                offline(reason.clone()),
                SourceFile::of(&state, None, missing),
            );
        }
        Outcome::Loaded(parsed) => parsed,
    };
    // `UsObserveReader`: the file name must be the payload's identity.
    let observed = parsed
        .observed_trading_date
        .clone()
        .or_else(|| parsed.trading_date.clone())
        .unwrap_or_default();
    let expected = format!(
        "US_{}_{observed}.json",
        parsed.scan_mode.as_deref().unwrap_or_default()
    );
    let actual = state
        .path
        .rsplit('/')
        .next()
        .unwrap_or(&state.path)
        .to_string();
    if actual != expected {
        let reason = crate::legacy_import::py::py_clip(
            &format!("US 후보 파일 identity 불일치: file={actual} payload={expected}"),
            300,
        );
        return (
            offline(reason.clone()),
            SourceFile::of(&state, Some((SourceStatus::Unreadable, reason)), missing),
        );
    }
    let mut reasons = Reasons::default();
    let mut time_reasons = Reasons::default();
    let created = parsed.created_at_utc.as_ref().map(|text| json!(text));
    let expired = parsed
        .expires_at
        .as_deref()
        .map(|expires| is_expired(expires, now));
    if expired == Some(true) {
        reasons.push("후보 파일 만료(expires_at 경과)");
    }
    let scan = json!({
        "latest_file": actual,
        "trading_date": parsed.trading_date,
        "observed_trading_date": observed,
        "scan_mode": parsed.scan_mode,
        "created_at": time(created.as_ref(), "created_at_utc", &mut time_reasons),
        "expires_at": time(parsed.expires_at.as_ref().map(|text| json!(text)).as_ref(), "expires_at", &mut time_reasons),
        "expired": expired,
        "freshness": null,
        "before_session": null,
        "count": parsed.rows.len(),
        "health": null,
        "blank_reason": format!(
            "미장 후보는 export 구획이 아님(파일 직독 — health 없음) · 미장 후보에는 생산자 신선도 규칙 없음(freshness 판정 없음) · 브리핑 세션 기준일은 국장 세션이라 미장 before_session 판정 없음{}",
            match time_reasons.value() {
                Value::String(more) => format!(" · {more}"),
                _ => String::new(),
            }
        ),
    });
    let funnel = match &parsed.funnel {
        Err(refused) => {
            // The file fails a check Python refuses it for: no funnel from it.
            reasons.push(refused.clone());
            Value::Null
        }
        Ok(counts) => json!({
            "universe_count": counts.as_ref().map(|funnel| funnel.universe_count),
            "filtered_count": counts.as_ref().map(|funnel| funnel.filtered_count),
            "scout_count": counts.as_ref().map(|funnel| funnel.scout_count),
            "candidate_count": counts.as_ref().map(|funnel| funnel.candidate_count),
            "scenario_attempts": null,
            "converted": null,
            "skipped_total": null,
            "skipped_by_reason": null,
            "intake_rate": null,
            "blank_reason": if counts.is_some() {
                "시나리오 전환(적재·건너뜀)은 국장 전용 — 미장 퍼널은 스캔 근거만"
            } else {
                "스캔 깔때기 근거 없음(구 파일 — scan_run_evidence 부재) · 시나리오 전환은 국장 전용"
            },
        }),
    };
    let rows: Vec<Value> = parsed
        .rows
        .iter()
        .take(limit.unwrap_or(usize::MAX))
        .map(|row| {
            let mut reasons = Reasons::default();
            let symbol = row.get("symbol").and_then(Value::as_str);
            let (name, name_reason) = view.name(Some("US"), symbol, None);
            reasons.extend(name_reason);
            reasons.push("미장 후보 행 = rank·symbol·context_score·candidate_grade 만(UsObserveReader 투영) — 표시 순위·전략·보드·섹터·시나리오 매칭·현재가 없음");
            let mut out = Map::new();
            for key in ROW_KEYS {
                let value = match key {
                    "name" => name.clone(),
                    "candidate_grade" => row
                        .get(key)
                        .filter(|grade| grade.is_object())
                        .cloned()
                        .unwrap_or(Value::Null),
                    "rank" | "symbol" | "context_score" => row.get(key).cloned().unwrap_or(Value::Null),
                    _ => Value::Null,
                };
                out.insert(key.to_string(), value);
            }
            out.insert("blank_reason".into(), reasons.value());
            Value::Object(out)
        })
        .collect();
    (
        json!({"scan": scan, "funnel": funnel, "rows": rows, "blank_reason": reasons.value()}),
        SourceFile::of(&state, None, missing),
    )
}

// ---------------------------------------------------------- session reports

/// `ui.session_report_index.v1` — dates ascending, each with its briefs by
/// kind; `non_trading` from the export's `market_briefs.non_trading_dates`
/// (it covers the export's last 30 dates; an older date is `null`).
pub fn report_index(view: &View<'_>) -> ModelOutput {
    let importer = view.importer();
    let briefs = view.section("market_briefs");
    let list = |key: &str| -> Option<Vec<String>> {
        briefs
            .and_then(|section| section.get(key))
            .and_then(Value::as_array)
            .map(|dates| {
                dates
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
    };
    let (non_trading, known) = (list("non_trading_dates"), list("available_dates"));
    let (dates, errors, blank) = match &importer.sources.market_briefs.outcome {
        Outcome::Loaded(catalog) => {
            let dates: Vec<Value> = catalog
                .dates()
                .into_iter()
                .map(|(date, kinds)| {
                    let flag = match (&non_trading, &known) {
                        (Some(non), _) if non.iter().any(|day| day == date) => json!(true),
                        (_, Some(known)) if known.iter().any(|day| day == date) => json!(false),
                        _ => Value::Null,
                    };
                    let kinds: Map<String, Value> = kinds
                        .into_iter()
                        .map(|(kind, entries)| {
                            (
                                kind.to_string(),
                                Value::Array(entries.into_iter().map(index_entry).collect()),
                            )
                        })
                        .collect();
                    json!({"session_date": date, "non_trading": flag, "kinds": kinds})
                })
                .collect();
            let errors: Vec<Value> = catalog
                .errors
                .iter()
                .map(|(file, error)| json!({"file": file, "error": error}))
                .collect();
            let blank = (non_trading.is_none()).then(|| {
                "휴장일 표식 원천(export market_briefs.non_trading_dates) 없음 — non_trading null".to_string()
            });
            (dates, errors, blank)
        }
        Outcome::Missing => (
            Vec::new(),
            Vec::new(),
            Some("세션 리포트 원장 없음(data/state/market_briefs — 브리핑 생성 전)".to_string()),
        ),
        Outcome::Unreadable(reason) => (Vec::new(), Vec::new(), Some(reason.clone())),
    };
    ModelOutput {
        data: json!({"dates": dates, "errors": errors, "blank_reason": blank}),
        files: vec![
            file(
                importer,
                SourceId::MarketBriefs,
                "세션 리포트 원장 없음(data/state/market_briefs — 브리핑 생성 전)",
            ),
            surface_file(view.ctx),
        ],
        volatile: &[],
    }
}

fn index_entry(entry: &ReportEntry) -> Value {
    json!({
        "sequence": entry.head.sequence,
        "briefing_id": entry.head.briefing_id,
        "data_cutoff": entry.head.data_cutoff,
        "bytes": entry.meta.len,
    })
}

/// The `source.files` entry of one brief file.
pub fn report_file(
    entry: &ReportEntry,
    status: SourceStatus,
    reason: Option<String>,
) -> SourceFile {
    SourceFile {
        name: SourceId::MarketBriefs.name(),
        path: entry.rel.clone(),
        mtime: entry.meta.modified_us.and_then(rfc3339_micros),
        status,
        blank_reason: reason,
    }
}

/// The AI commentary a session report may sit beside: the export's
/// interpretation brief by its `kst_date`, or why there is none to compare.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum AiDate {
    /// The interpretation brief's `kst_date`.
    Known(String),
    /// Why no date can be compared.
    Unknown(String),
}

/// This tick's [`AiDate`]: the `interpretation` section `session_summary`
/// reads — absent, without text (`MISSING`) or without `kst_date` is unknown.
pub fn ai_date(view: &View<'_>) -> AiDate {
    let (interp, state) = view.state("interpretation");
    let Some(interp) = interp else {
        return AiDate::Unknown(
            text_of(state.get("blank_reason")).unwrap_or_else(|| "해석 브리핑 없음".to_string()),
        );
    };
    if text_of(interp.get("market_thesis")).is_none()
        && text_of(interp.get("us_impact_on_kr")).is_none()
    {
        return AiDate::Unknown(
            "해석 브리핑 본문 없음(market_thesis·us_impact_on_kr 비어 있음)".to_string(),
        );
    }
    match interp
        .get("kst_date")
        .and_then(|value| normalized_date(Some(value)))
    {
        Some(date) => AiDate::Known(date),
        None => {
            AiDate::Unknown("해석 브리핑에 kst_date 없음 — 리포트 날짜와 비교 불가".to_string())
        }
    }
}

/// A report's `ai{available, kst_date, blank_reason}` (plan/UI.md §15
/// review): the AI commentary can sit beside the report only when it was made
/// for the report's session — the interpretation's `kst_date` equals the
/// report's `session_date` (two producer dates: the server compares, D1). The
/// interpretation file is overwritten, so an earlier date has no commentary.
pub fn report_ai(ai: &AiDate, session_date: &str) -> Value {
    match ai {
        AiDate::Known(kst) if kst == session_date => {
            json!({"available": true, "kst_date": kst, "blank_reason": null})
        }
        AiDate::Known(kst) => json!({
            "available": false,
            "kst_date": kst,
            "blank_reason": format!("해석 브리핑은 {kst} 것 — 이 리포트 날짜의 해설 이력 없음"),
        }),
        AiDate::Unknown(reason) => {
            json!({"available": null, "kst_date": null, "blank_reason": reason})
        }
    }
}

/// `ui.session_report.v1` of one brief: the capped body with its `ai` block,
/// or `null` and the reason the body is refused (a defect only the body
/// shows). `Err` is a read that failed — contention, a vanished file — which
/// is not a verdict on the brief: answered as temporary, never kept.
pub fn report_body(entry: &ReportEntry, ai: &AiDate) -> Result<(Value, Vec<SourceFile>), String> {
    match reports::read_body(&entry.path, &entry.head) {
        Ok(mut body) => {
            body["ai"] = report_ai(ai, &entry.head.session_date);
            Ok((body, vec![report_file(entry, SourceStatus::Ok, None)]))
        }
        Err(ReadError::Invalid(reason)) => Ok((
            Value::Null,
            vec![report_file(entry, SourceStatus::Unreadable, Some(reason))],
        )),
        Err(ReadError::Transient(reason)) => Err(reason),
    }
}

/// The facts page of one brief (a brief whose body is refused gives none —
/// `PageError::Refused`).
pub fn report_facts(
    entry: &ReportEntry,
    section: &str,
    label: &str,
    offset: usize,
    limit: usize,
) -> Result<(Value, Vec<SourceFile>), reports::PageError> {
    let page = reports::read_fact_page(&entry.path, section, label, offset, limit)?;
    Ok((
        json!({
            "briefing_id": entry.head.briefing_id,
            "session_date": entry.head.session_date,
            "kind": entry.head.kind,
            "sequence": entry.head.sequence,
            "section": section,
            "label": label,
            "offset": offset,
            "limit": limit,
            "total_count": page.total_count,
            "values": page.values,
        }),
        vec![report_file(entry, SourceStatus::Ok, None)],
    ))
}
