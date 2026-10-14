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
//!   (`_age_minutes` + `scan_freshness`, fresh ≤ 26 h, recent ≤ 90 h), and one
//!   comparison of producer dates this contract defines (D1):
//!   `session_summary.status` (`STALE` when the interpretation's `kst_date`
//!   precedes the briefing session).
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

use super::blank;
use super::envelope::SourceFile;
use super::models::{Context, ModelOutput, epoch_time, file, surface_file, symbol_files};
use super::semantic::{self, SemanticOverlay};
use crate::legacy_import::desk_projection;
use crate::legacy_import::ledger::TradeEvents;
use crate::legacy_import::py::{
    fromisoformat_utc, kst_date, normalized_date, parse_iso_or_none, parse_iso_text, py_round,
    py_str, rfc3339_micros,
};
use crate::legacy_import::reports::{self, ReadError, ReportEntry};
use crate::legacy_import::rules::{Snapshot, text};
use crate::legacy_import::surface::{Section, SurfaceDigest};
use crate::legacy_import::universe::{self, UniverseItem};
use crate::legacy_import::us_state::UsBook;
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
    /// The break verification counts (`system_ext::break_verification_brief`), when the
    /// caller joins them.
    break_verification: Option<&'a Value>,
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
            break_verification: None,
        }
    }

    /// The same view carrying the US break verification counts in the header's
    /// data-state line (`system_ext::break_verification_brief`; owner 2026-10-10).
    pub fn with_break_verification(mut self, counts: &'a Value) -> View<'a> {
        self.break_verification = Some(counts);
        self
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

    /// Why the export's own time is blank (SB-52): no export yet, a damaged export, or one whose
    /// `generated_at_utc` does not read — the freshness sentence says which.
    fn no_export_time(&self) -> Value {
        match &self.ctx.snapshot {
            Snapshot::Offline => blank::not_ready(self.no_export(), None, None, ""),
            Snapshot::Broken(reason) => blank::error(
                self.no_export(),
                "표면 export(surface_snapshot)",
                reason,
                None,
            ),
            Snapshot::Live(_) => blank::unjudgeable(
                self.ctx.freshness_text.clone(),
                "표면 export generated_at_utc",
                "시각 없음",
            ),
        }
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
        let retired = desk_projection::is_frozen(name);
        let mut reasons = Reasons::default();
        if retired {
            reasons.push(desk_projection::retired_reason(name));
        }
        reasons.text(section.blank_reason.as_ref());
        reasons.text(section.error.as_ref());
        let (as_of, as_of_date, basis) = match section.as_of.as_ref() {
            None | Some(Value::Null) => (Value::Null, Value::Null, Value::Null),
            Some(value) => match normalized_date(Some(value)) {
                Some(date) => (Value::Null, json!(date), json!("SECTION")),
                None => match value.as_str().map(utc_time) {
                    // A retired section has no time of its own past its seed: the export's
                    // (or the collector's) cutoff is not when its rows were observed.
                    Some(Ok(_)) if retired && value.as_str() == self.cutoff() => {
                        reasons.push(
                            "퇴역 구획에 자체 시각 없음 — export·수집기 컷오프 시각은 이 구획의 관측 시각이 아님",
                        );
                        (Value::Null, Value::Null, Value::Null)
                    }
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
        let mut state = json!({
            "status": text(section.status.as_ref()),
            "health": if retired {
                Some(desk_projection::RETIRED_PRODUCER.to_string())
            } else {
                text(section.health.as_ref())
            },
            "error_code": text(section.error_code.as_ref()),
            "as_of": as_of,
            "as_of_date": as_of_date,
            "as_of_basis": basis,
            "blank_reason": reasons.value(),
        });
        reason_state(&mut state, section);
        (Some(section), state)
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
        let mut entry = json!({
            "code": code,
            "name": name,
            "market": market.map(str::to_string).or(found_market.map(str::to_string)),
        });
        // SB-52: the dictionary (and the producer) has no name for the code; the row named no
        // market and the dictionary found the code in none.
        blank::reason_nulls(&mut entry, |key| match key {
            "name" => blank::unjudgeable(
                reason
                    .clone()
                    .unwrap_or_else(|| format!("종목명 사전에 {code} 없음")),
                "종목명 사전(유니버스 마스터·심볼 사전)",
                "사전에 없음",
            ),
            "market" => blank::unjudgeable(
                format!("원천 행에 시장 없음 — 종목명 사전에서도 {code} 를 찾지 못함"),
                "종목명 사전(유니버스 마스터·심볼 사전)",
                "사전에 없음",
            ),
            _ => column_blank(key, "symbols[]"),
        });
        (entry, reason)
    }
}

/// Why each blank cell of a section's `state` block ([`View::state`]) is blank (SB-52): the
/// section's time is a date or an instant, never both; the export states no time, error code,
/// status or health for it. A time the export states but that does not convert takes the
/// state's own reason sentence, which names the value.
fn reason_state(state: &mut Value, section: &Section) {
    let stamped = !state["as_of"].is_null();
    let dated = !state["as_of_date"].is_null();
    let stated = section.as_of.as_ref().is_some_and(|value| !value.is_null());
    let errored = section.error.as_ref().is_some_and(|value| !value.is_null());
    let why = state["blank_reason"]
        .as_str()
        .unwrap_or("구획 as_of 를 시각·날짜로 쓰지 못함")
        .to_string();
    let no_time = || {
        if stated {
            blank::unjudgeable(why.clone(), "표면 export 구획 as_of", "시각으로 쓰지 못함")
        } else {
            blank::unjudgeable(
                "export 가 이 구획에 시각(as_of)을 싣지 않음",
                "표면 export 구획 as_of",
                "시각 없음",
            )
        }
    };
    blank::reason_nulls(state, |key| match key {
        "as_of" if dated => {
            blank::not_applicable("구획 시각이 날짜(as_of_date)로만 실림 — 일시 없음")
        }
        "as_of_date" if stamped => {
            blank::not_applicable("구획 시각이 일시(as_of)로 실림 — 날짜 칸은 날짜만 쓰는 구획용")
        }
        "as_of" | "as_of_date" | "as_of_basis" => no_time(),
        "error_code" if errored => blank::unjudgeable(
            "구획 오류 문장은 있으나 오류 코드 없음",
            "표면 export 구획 error_code",
            "코드 없음",
        ),
        "error_code" => blank::not_applicable("구획 오류 없음 — 오류 코드 없음"),
        _ => blank::unjudgeable(
            format!("export 가 이 구획에 {key} 를 싣지 않음"),
            "표면 export 구획",
            "값 없음",
        ),
    });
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

// ── SB-52: why a briefing cell is blank ──────────────────────────────────────
//
// Each builder puts the reason beside every blank cell it writes, read from what is behind the
// cell: the export section (absent, damaged, a retired producer's seed, or a value it does not
// state), the producer row (what its form, kind or status carries), the clock it was judged by.
// A semantic overlay that later fills or blanks a cell rewrites that cell's reason
// ([`semantic`]).

/// A cell of `source` a builder left blank with no cause defined for it — names the field.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// Why a cell read from export section `name` is blank when the section itself is not there:
/// the section state's own sentence (no export yet, a damaged export, no such section).
fn no_section(state: &Value, name: &str) -> Value {
    blank::unjudgeable(
        state["blank_reason"]
            .as_str()
            .map_or_else(|| format!("export 에 {name} 구획 없음"), str::to_string),
        &format!("표면 export {name}"),
        "구획 없음",
    )
}

/// Why `key` of export section `name` is blank where no rule of this builder names a cause: the
/// section's own error or reason when it states one, else that it carries no such value.
fn section_blank(section: &Section, name: &str, key: &str) -> Value {
    let source = format!("표면 export {name}.{key}");
    if let Some(error) = text_of(section.error.as_ref()) {
        return blank::error(
            format!("{name} 구획 오류 — {key} 값 없음"),
            &source,
            &error,
            None,
        );
    }
    match text_of(section.blank_reason.as_ref()) {
        Some(why) => blank::unjudgeable(format!("{name} 구획: {why}"), &source, "값 없음"),
        None => blank::unjudgeable(
            format!("export {name} 구획에 {key} 값 없음"),
            &source,
            "값 없음",
        ),
    }
}

/// Why a producer time cell ([`time`]) is blank when the producer wrote one: not an RFC 3339
/// instant (no offset, no parse) or not a string — the sentence names the value. `None` when the
/// producer wrote none.
fn bad_time(raw: Option<&Value>, what: &str) -> Option<Value> {
    let why = match raw {
        None | Some(Value::Null) => return None,
        Some(Value::String(text)) if text.trim().is_empty() => return None,
        Some(Value::String(text)) => format!("{what} {}", utc_time(text).err()?),
        Some(other) => format!("{what} 가 시각 문자열이 아님({other})"),
    };
    Some(blank::unjudgeable(why, what, "시각 형식 오류"))
}

/// Why an `https://` link cell ([`https`]) is blank: the producer's link is in another scheme
/// (not carried), or the producer row has none.
fn url_blank(raw: Option<&Value>, source: &str) -> Value {
    match raw.and_then(Value::as_str).filter(|url| !url.is_empty()) {
        Some(_) => blank::unjudgeable("https 아닌 원문 URL 은 싣지 않음", source, "https 아님"),
        None => blank::unjudgeable("원천 행에 원문 URL 없음", source, "URL 없음"),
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
                "필드명은 krw 이나 단위 확인 안 됨 — 수급 원천 {other} 의 단위 문서 없음"
            )),
        ),
        None => (
            Value::Null,
            Value::Null,
            Some(
                "필드명은 krw 이나 단위 확인 안 됨 — 수급 원천(source_contract) 표기 없음"
                    .to_string(),
            ),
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
    let mut header = json!({
        "state": session_state,
        "session_date": field(session, "session_date"),
        "basis": field(session, "basis"),
        "status": field(session, "status"),
        "anchor_dates": field(session, "anchor_dates"),
        "stale_sources": field(session, "stale_sources"),
        "export_as_of": ctx.freshness.generated_at_us.and_then(rfc3339_micros),
        "break_verification": view.break_verification.cloned().unwrap_or_else(|| json!({
            "markets": {},
            "blank_reason": "이 보기에는 검증 대기 집계가 연결되지 않음",
        })),
        "blank_reason": header_reasons.value(),
    });
    let header_state = header["state"].clone();
    // `files::briefing_session`: no session date (nor its basis) without an anchor date.
    blank::reason_nulls(&mut header, |key| match (key, session) {
        ("export_as_of", _) => view.no_export_time(),
        (_, None) => no_section(&header_state, "briefing_session"),
        ("session_date" | "basis", Some(section)) => blank::unjudgeable(
            text_of(section.blank_reason.as_ref())
                .unwrap_or_else(|| "완료된 국장 세션을 확인할 기준일이 없음".to_string()),
            "briefing_session anchor_dates(시장 맥락·투자자 수급·업종 수급·업종 RS 기준일)",
            "기준일 없음",
        ),
        (_, Some(section)) => section_blank(section, "briefing_session", key),
    });
    // `files::briefing_session` `anchor_dates`: each source's own date, blank when it has none.
    if let Some(anchors) = header
        .get_mut("anchor_dates")
        .filter(|value| value.is_object())
    {
        blank::reason_nulls(anchors, |key| {
            let what = match key {
                "market_context" => "시장 맥락(market_context_fallback asof_session)",
                "market_flows" => "투자자 수급(market_flows as_of — 보드 수급이 앵커되지 않음)",
                "sector_flow" => "업종 수급 스냅샷(sector_flow data_date)",
                "sector_rs" => "업종 RS(구 Python 스캔 sector_rs, 동결본)",
                other => other,
            };
            blank::unjudgeable(
                format!("{what} 기준일 없음 — 세션 기준일 후보에서 빠짐"),
                "briefing_session anchor_dates",
                "기준일 없음",
            )
        });
    }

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
    let mut gap_block = Value::Object(gap_block);
    reason_gap(&mut gap_block, gap);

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
                let mut row = Value::Object(row);
                // `market_briefs_section`: the last success is the newest verified brief of the
                // kind in the store, on any date.
                let never = || {
                    blank::not_ready(
                        format!("{kind} 세션 리포트가 원장에 한 건도 없음 — 마지막 성공 없음"),
                        Some(0),
                        Some(1),
                        "건",
                    )
                };
                blank::reason_nulls(&mut row, |key| match key {
                    "last_successful_at" => {
                        bad_time(block.get("last_successful_at"), "last_successful_at")
                            .unwrap_or_else(never)
                    }
                    "last_successful_session_date" => never(),
                    _ => column_blank(key, &format!("표면 export market_briefs.kinds.{kind}")),
                });
                out.insert(kind.clone(), row);
            }
            Value::Object(out)
        }
        _ => Value::Null,
    };
    let mut reports = json!({
        "state": briefs_state,
        "status": field(briefs, "status"),
        "session_date": field(briefs, "session_date"),
        "kinds": kinds,
        "available_dates": field(briefs, "available_dates"),
        "non_trading_dates": field(briefs, "non_trading_dates"),
        "error_count": briefs.map(|section| section.errors.object_rows),
        "blank_reason": report_reasons.value(),
    });
    let reports_state = reports["state"].clone();
    blank::reason_nulls(&mut reports, |key| match briefs {
        None => no_section(&reports_state, "market_briefs"),
        Some(section) => section_blank(section, "market_briefs", key),
    });

    let data = json!({
        "header": header,
        "gap_forecast": gap_block,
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

/// Why each blank cell of `gap_forecast` is blank (`desk_projection::files::open_gap_forecast`):
/// no section (the state's sentence), a damaged cache, no validated gap model yet
/// (`UNAVAILABLE…` — the model fields stay blank until a model is approved), or a snapshot that
/// states no such field.
fn reason_gap(block: &mut Value, gap: Option<&Section>) {
    let state = block["state"].clone();
    let status = gap
        .and_then(|section| text_of(section.status.as_ref()))
        .unwrap_or_default();
    let why = gap.and_then(|section| text_of(section.blank_reason.as_ref()));
    let error = gap.and_then(|section| text_of(section.error.as_ref()));
    blank::reason_nulls(block, |key| match gap {
        None => no_section(&state, "open_gap_forecast"),
        Some(_) if status == "BROKEN" => blank::error(
            "시가 갭 예측 캐시를 읽지 못함 — 예측 값 없음",
            "open_gap_forecast 캐시(open_gap_forecast.json)",
            error.as_deref().unwrap_or("손상 사유 칸 비어 있음"),
            None,
        ),
        Some(_) if status.starts_with("UNAVAILABLE") => blank::not_ready(
            format!(
                "{} — 예측 값 없음({status})",
                why.as_deref().unwrap_or("검증된 시가 갭 모델 없음")
            ),
            None,
            None,
            "",
        ),
        Some(section) => section_blank(section, "open_gap_forecast", key),
    });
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
    let mut undated = None;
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
                let why = format!("{} 없음 — 낡음 판정 불가", missing.join("·"));
                reasons.push(why.clone());
                undated = Some(why);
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
    // The interpretation brief is a retired producer's seed (`desk_projection::FROZEN`): a
    // field it does not state stays blank.
    let missing = |key: &str| match interp {
        None => no_section(&state, "interpretation"),
        Some(section) => section_blank(section, "interpretation", key),
    };
    let mut ai = json!({
        "model": field(interp, "model"),
        "generated_at": generated_at,
        "kst_date": field(interp, "kst_date"),
    });
    blank::reason_nulls(&mut ai, |key| match key {
        "generated_at" => bad_time(
            interp.and_then(|section| section.get("generated_at_utc")),
            "generated_at_utc",
        )
        .unwrap_or_else(|| missing("generated_at_utc")),
        _ => missing(key),
    });
    let mut out = json!({
        "state": state,
        "status": status,
        "market_thesis": field(interp, "market_thesis"),
        "us_impact_on_kr": field(interp, "us_impact_on_kr"),
        "flow_summary": field(interp, "flow_summary"),
        "caveats": field(interp, "caveats"),
        "ai": ai,
        "blank_reason": reasons.value(),
    });
    blank::reason_nulls(&mut out, |key| match (key, &undated) {
        ("status", Some(why)) => blank::unjudgeable(
            why.clone(),
            "interpretation kst_date · briefing_session session_date",
            "날짜 없음",
        ),
        _ => missing(key),
    });
    out
}

/// Why a cell of a context-signal row (`external_context_features.rows[]`) is blank:
/// `judged_delta` exists only for an applied judgment (`APPLIED`) — an abstention moves nothing
/// and a pending one has not moved yet (frozen as pending when the producer is retired); `name`
/// is the dictionary's ([`View::name`]).
fn reason_context_row(out: &mut Value, row: &Map<String, Value>, name_reason: Option<&str>) {
    let judgment = row
        .get("judgment_status")
        .and_then(Value::as_str)
        .unwrap_or("판단 상태 칸 없음");
    let frozen = desk_projection::is_frozen("external_context_features");
    blank::reason_nulls(out, |key| match key {
        "name" => blank::unjudgeable(
            name_reason.unwrap_or("종목명 사전에 이 종목 없음"),
            "종목명 사전(유니버스 마스터·심볼 사전)",
            "사전에 없음",
        ),
        "judged_delta" if judgment == "ABSTAINED" => {
            blank::not_applicable("판단 기권(ABSTAINED) — 반영한 점수 변화 없음")
        }
        "judged_delta" if judgment == "PENDING" && frozen => blank::unjudgeable(
            "판단 대기(PENDING)인 채로 동결된 행(구 Python 생산자 퇴역) — 반영한 점수 변화 없음",
            "external_context_features rows[].judgment_status",
            "판단 대기",
        ),
        "judged_delta" if judgment == "PENDING" => blank::not_ready(
            "판단 대기(PENDING) — 반영한 점수 변화 아직 없음",
            None,
            None,
            "",
        ),
        "judged_delta" => blank::unjudgeable(
            format!("판단 {judgment} 인데 반영 점수 변화(judged_delta) 없음"),
            "external_context_features rows[].judged_delta",
            "값 없음",
        ),
        _ => column_blank(key, "external_context_features rows[]"),
    });
}

/// Puts the reason beside every blank cell of a block read from export section `name`
/// (`section` when it is there): no section → the state's sentence; otherwise the section's own
/// error or reason, else that it carries no such value ([`section_blank`]).
fn reason_section_block(block: &mut Value, section: Option<&Section>, name: &str) {
    let state = block["state"].clone();
    blank::reason_nulls(block, |key| match section {
        None => no_section(&state, name),
        Some(section) => section_blank(section, name, key),
    });
}

/// `external` (J) — research only; producer disclaimers and statuses verbatim.
fn external(view: &View<'_>, interp: Option<&Section>) -> Value {
    let (night, night_state) = view.state("kr_night_live");
    let mut night_products = json!({
        "state": night_state,
        "source": field(night, "source"),
        "tokenized": field(night, "tokenized"),
        "gdr": field(night, "gdr"),
    });
    reason_section_block(&mut night_products, night, "kr_night_live");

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
    let mut tokenized_markets = json!({
        "state": tokenized_state,
        "source": field(tokenized, "source"),
        "counts": field(tokenized, "counts"),
        "kr_underlying": kr_underlying,
        "backed_spot": backed_spot,
    });
    reason_section_block(&mut tokenized_markets, tokenized, "tokenized_markets");

    let (consensus, consensus_state) = view.state("external_position_consensus");
    let mut position_consensus = json!({
        "state": consensus_state,
        "source": field(consensus, "source"),
        "source_type": field(consensus, "source_type"),
        "disclaimer": field(consensus, "disclaimer"),
        "registered_count": consensus.and_then(|section| section.counts.get("registered_symbols")),
        "unmapped_count": consensus.and_then(|section| section.counts.get("unmapped_symbols")),
        "rows": field(consensus, "rows"),
    });
    reason_section_block(
        &mut position_consensus,
        consensus,
        "external_position_consensus",
    );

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
                reason.clone().map_or(Value::Null, Value::String),
            );
            let mut out = passthrough(Value::Object(out));
            reason_context_row(&mut out, row, reason.as_deref());
            out
        })
        .collect();
    let mut context_signals = json!({
        "state": context_state,
        "policy_version": field(context, "policy_version"),
        "authority": field(context, "authority"),
        "durable_status": field(context, "durable_status"),
        "row_count": context.map(|_| scored.len()),
        "by_quality": context.map(|_| count_by("quality_status")),
        "by_judgment": context.map(|_| count_by("judgment_status")),
        "top": top,
    });
    reason_section_block(&mut context_signals, context, "external_context_features");

    let mut ai_reasons = Reasons::default();
    let mut products_ai = json!({
        "external_products_summary": field(interp, "external_products_summary"),
        "model": field(interp, "model"),
        "generated_at": time(interp.and_then(|section| section.get("generated_at_utc")), "generated_at_utc", &mut ai_reasons),
        "blank_reason": ai_reasons.value(),
    });
    let interp_state = view.state("interpretation").1;
    blank::reason_nulls(&mut products_ai, |key| match (key, interp) {
        (_, None) => no_section(&interp_state, "interpretation"),
        ("generated_at", Some(section)) => {
            bad_time(section.get("generated_at_utc"), "generated_at_utc")
                .unwrap_or_else(|| section_blank(section, "interpretation", "generated_at_utc"))
        }
        (_, Some(section)) => section_blank(section, "interpretation", key),
    });

    json!({
        // research only: the runner reads none of J (desk <-> runner parity 2) — the desk's
        // one observation mark reads this, instead of a sentence the screen wrote itself.
        "authority": stock_domain::data_role::DataAuthority::ContextOnly.code(),
        "night_products": night_products,
        "tokenized_markets": tokenized_markets,
        "position_consensus": position_consensus,
        "context_signals": context_signals,
        "products_ai": products_ai,
    })
}

// ------------------------------------------------------------- sector flow

/// `ui.sector_flow.v1` `sector_flows.freshness` — the same verdict as the section's health, never
/// the age of its `asof`. The projection (`desk_projection::files::judge_sector_flow`) judges
/// `data_date` against the latest completed KR session and writes `fresh`/`stale`; a recomputed
/// snapshot of an old session has a young `asof`, so an age reading would say `fresh` beside
/// `STALE`. `STALE` = `stale`; `LIVE`/`PARTIAL` = the section's own word (`unknown` without one);
/// any other health (`PENDING`, `BROKEN`, `EMPTY`, …) = `unknown`. No section = `null`.
fn sector_flow_freshness(section: Option<&Section>, state: &Value) -> Value {
    let Some(section) = section else {
        return Value::Null;
    };
    let own = section
        .get("freshness")
        .and_then(Value::as_str)
        .filter(|word| !word.is_empty());
    json!(match state.get("health").and_then(Value::as_str) {
        Some("STALE") => "stale",
        Some("LIVE" | "PARTIAL") => own.unwrap_or("unknown"),
        _ => "unknown",
    })
}

/// Why `ui.sector_flow.v1` `kr_rs.sectors` is `null`: the KR sector RS came
/// from the retired Python scan (frozen `sector_rs`), and the runner's own
/// grade sector axis (`composition/derive_grade.rs` over
/// `derive_reference.rs`) is not published as a product the desk can read.
pub const KR_SECTOR_RS_RETIRED: &str = "국장 섹터 RS 생산자(구 Python 스캔) 퇴역 — 러너 등급의 섹터 축은 표면이 읽을 산출물로 내보내지 않음(원천 없음)";

/// `ui.sector_flow.v1` — KR sector RS (retired: [`KR_SECTOR_RS_RETIRED`]), US sectors (live and daily, kept
/// apart), board flows (each board with the `unit` of its cumulative flows —
/// `board_rows`), sector flows and the producer's price/flow analysis (its
/// codes and numbers; its rule sentences are not carried).
pub fn sector_flow(view: &View<'_>) -> ModelOutput {
    let now = view.ctx.now_us;
    // The KR sector RS was the retired Python scan's (`sector_rs`, frozen): no
    // row of it is shown as today's ([`KR_SECTOR_RS_RETIRED`]).
    let (_, rs_state) = view.state("sector_rs");
    let mut kr_rs = json!({
        "state": rs_state,
        "ref_date": null,
        "asof": null,
        "freshness": null,
        "sectors": null,
        "blank_reason": KR_SECTOR_RS_RETIRED,
    });
    blank::reason_nulls(&mut kr_rs, |_| {
        blank::unjudgeable(
            KR_SECTOR_RS_RETIRED,
            "국장 섹터 RS(구 Python 스캔 sector_rs)",
            "생산자 퇴역",
        )
    });

    let (us, us_state) = view.state("us_market");
    let live_block = us.and_then(|section| section.get("sectors_live"));
    let mut live_reasons = Reasons::default();
    let mut live = match live_block {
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
    // `desk_projection::not_requested`: a live axis not collected states why in its own
    // `blank_reason`, with no time, source or rows.
    blank::reason_nulls(&mut live, |key| match (us, live_block) {
        (None, _) => no_section(&us_state, "us_market"),
        (Some(_), Some(Value::Object(block))) => {
            if key == "fetched_at"
                && let Some(why) = bad_time(block.get("fetched_at_utc"), "fetched_at_utc")
            {
                return why;
            }
            match text_of(block.get("blank_reason")) {
                Some(why) => blank::unjudgeable(
                    why,
                    "표면 export us_market.sectors_live",
                    &text_of(block.get("status")).unwrap_or_else(|| "상태 칸 없음".to_string()),
                ),
                None => column_blank(key, "표면 export us_market.sectors_live"),
            }
        }
        (Some(_), _) => blank::unjudgeable(
            "us_market 구획에 실시간 업종 블록(sectors_live) 없음",
            "표면 export us_market.sectors_live",
            "블록 없음",
        ),
    });
    let mut daily_reasons = Reasons::default();
    let mut daily = json!({
        "kst_date": field(us, "kst_date"),
        "fetched_at": time(us.and_then(|section| section.get("fetched_at_utc")), "fetched_at_utc", &mut daily_reasons),
        "rows": with_market(field(us, "sectors"), "US"),
        "blank_reason": daily_reasons.value(),
    });
    blank::reason_nulls(&mut daily, |key| match (key, us) {
        (_, None) => no_section(&us_state, "us_market"),
        ("fetched_at", Some(section)) => bad_time(section.get("fetched_at_utc"), "fetched_at_utc")
            .unwrap_or_else(|| section_blank(section, "us_market", "fetched_at_utc")),
        ("rows", Some(section)) => section_blank(section, "us_market", "sectors"),
        (_, Some(section)) => section_blank(section, "us_market", key),
    });

    let (flows, flows_state) = view.state("market_flows");
    let mut flow_reasons = Reasons::default();
    let as_of_session = flows
        .and_then(|section| section.get("as_of"))
        .and_then(|value| normalized_date(Some(value)));
    if flows.is_some() && as_of_session.is_none() {
        flow_reasons.push("보드 수급 기준 거래일(flow_asof_session) 없음");
    }
    let mut flows_block = json!({
        "state": flows_state,
        "as_of_session": as_of_session,
        "computed_at": time(flows.and_then(|section| section.get("computed_at_utc")), "computed_at_utc", &mut flow_reasons),
        "source": field(flows, "source"),
        "source_contract": field(flows, "source_contract"),
        // The board flows' own time judged (the retired KR scan's time is no input, ③).
        "freshness": flows.map(|section| scan_freshness(age_minutes(
            section.get("computed_at_utc"),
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
    // `files::market_flows`: without a board anchored to its own flow session the section is
    // UNSUPPORTED — no rows, no source, no as-of session; its sentence says why.
    let flows_state_copy = flows_block["state"].clone();
    blank::reason_nulls(&mut flows_block, |key| match (key, flows) {
        (_, None) => no_section(&flows_state_copy, "market_flows"),
        ("as_of_session", Some(section)) => blank::unjudgeable(
            text_of(section.blank_reason.as_ref())
                .unwrap_or_else(|| "보드 수급 기준 거래일(flow_asof_session) 없음".to_string()),
            "표면 export market_flows.as_of",
            "기준 거래일 없음",
        ),
        ("computed_at", Some(section)) => {
            bad_time(section.get("computed_at_utc"), "computed_at_utc")
                .unwrap_or_else(|| section_blank(section, "market_flows", "computed_at_utc"))
        }
        (_, Some(section)) => section_blank(section, "market_flows", key),
    });

    let (sector, sector_state) = view.state("sector_flow");
    let mut sector_reasons = Reasons::default();
    let mut sector_flows = json!({
        "state": sector_state,
        "data_date": field(sector, "data_date"),
        "asof": time(sector.and_then(|section| section.get("asof")), "asof", &mut sector_reasons),
        "source_unit": field(sector, "source_unit"),
        "universe_count": field(sector, "universe_count"),
        "covered_count": field(sector, "covered_count"),
        "freshness": sector_flow_freshness(sector, &sector_state),
        "sectors": with_market(field(sector, "sectors"), "KR"),
        "blank_reason": sector_reasons.value(),
    });
    let sector_state_copy = sector_flows["state"].clone();
    blank::reason_nulls(&mut sector_flows, |key| match (key, sector) {
        (_, None) => no_section(&sector_state_copy, "sector_flow"),
        ("asof", Some(section)) => bad_time(section.get("asof"), "asof")
            .unwrap_or_else(|| section_blank(section, "sector_flow", key)),
        (_, Some(section)) => section_blank(section, "sector_flow", key),
    });

    // The analysis's `headline`, `highlights` and each row's `interpretation`
    // are rule sentences over the row's `signal`/`direction` and numbers.
    let (analysis, analysis_state) = view.state("market_flow_analysis");
    let analysis_status = analysis.and_then(|section| text_of(section.status.as_ref()));
    let mut analysis_block = json!({
        "state": analysis_state,
        "data_date": field(analysis, "data_date"),
        "price_date": field(analysis, "price_date"),
        "flow_date": field(analysis, "flow_date"),
        "authority": field(analysis, "authority"),
        "rows": with_market(rows_without(field(analysis, "rows"), &["interpretation"]), "KR"),
    });
    let analysis_dates = (
        text_of(analysis.and_then(|section| section.get("price_date")))
            .unwrap_or_else(|| "칸 없음".to_string()),
        text_of(analysis.and_then(|section| section.get("flow_date")))
            .unwrap_or_else(|| "칸 없음".to_string()),
    );
    let analysis_state_copy = analysis_block["state"].clone();
    // SOURCE_DATE_MISMATCH: the price date and the flow date differ, so the producer refused to
    // read them as one session — there is no single data date (`desk_sections/common.py`).
    blank::reason_nulls(&mut analysis_block, |key| match (key, analysis) {
        (_, None) => no_section(&analysis_state_copy, "market_flow_analysis"),
        ("data_date", Some(_)) if analysis_status.as_deref() == Some("SOURCE_DATE_MISMATCH") => {
            blank::unjudgeable(
                format!(
                    "섹터 가격일 {} ≠ 투자자 수급일 {} — 생산자가 두 원천을 한 세션으로 묶지 않음(SOURCE_DATE_MISMATCH), 단일 기준일 없음",
                    analysis_dates.0, analysis_dates.1
                ),
                "표면 export market_flow_analysis price_date·flow_date",
                "기준일 불일치",
            )
        }
        (_, Some(section)) => section_blank(section, "market_flow_analysis", key),
    });

    // Each US sector-ETF row's atlas sector (plan/UI.md §26.5): the brief's sector modal reads the
    // N-PORT sector flow by it — the declared mapping states it, the desk never guesses.
    let taxonomy_file = atlas_sectors(view.ctx.importer.root(), [&mut live, &mut daily]);
    let mut files = vec![surface_file(view.ctx)];
    files.push(taxonomy_file);

    ModelOutput {
        data: json!({
            "kr_rs": kr_rs,
            "us_sectors": {"state": us_state, "live": live, "daily": daily},
            "flows": flows_block,
            "us_flows": null,
            "us_flows_blank_reason": "미장 투자자 수급 원천 없음",
            "sector_flows": sector_flows,
            "analysis": analysis_block,
        }),
        files,
        volatile: &[],
    }
}

/// Why a US sector-ETF row has no atlas sector when the declared mapping does not read.
const ATLAS_SECTORS_ABSENT: &str = "선언 매핑 파일(config/atlas_taxonomy.v1.json)을 읽지 못해 섹터 ETF 의 아틀라스 섹터를 정할 수 없음";

/// Puts `atlas_sector` (`TECH` …) on every row of the US sector-ETF blocks `blocks` (`rows[]`,
/// each with its `symbol`): the declared taxonomy's `fund_sectors` entry for that fund — the same
/// watched file the instrument head's names read ([`super::analysis::overview::taxonomy_slots`]).
/// A fund the mapping does not name, and a mapping that does not read, are `null` with the reason.
/// Returns the mapping's source entry.
fn atlas_sectors(root: &std::path::Path, blocks: [&mut Value; 2]) -> SourceFile {
    let mut slots = super::analysis::overview::taxonomy_slots()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let slot = slots.entry(root.to_path_buf()).or_insert_with(|| {
        super::atlas::sources::Watched::new("atlas_taxonomy", "config/atlas_taxonomy.v1.json")
    });
    slot.poll(root, super::atlas::taxonomy::parse_taxonomy);
    let file = slot.file(ATLAS_SECTORS_ABSENT);
    let absent = slot.blank(ATLAS_SECTORS_ABSENT);
    let taxonomy = slot.outcome.loaded();
    for block in blocks {
        let Some(rows) = block.get_mut("rows").and_then(Value::as_array_mut) else {
            continue;
        };
        for row in rows.iter_mut().filter_map(Value::as_object_mut) {
            let symbol = row.get("symbol").and_then(Value::as_str).map(str::to_owned);
            let sector = taxonomy.zip(symbol.as_deref()).and_then(|(t, fund)| {
                t.fund_sectors
                    .get(fund)
                    .and_then(|&i| t.sectors.get(i))
                    .map(|d| d.id.clone())
            });
            match sector {
                Some(id) => {
                    row.insert("atlas_sector".into(), json!(id));
                }
                None => {
                    let why = match &absent {
                        Some(reason) => blank::unjudgeable(
                            reason.clone(),
                            "config/atlas_taxonomy.v1.json",
                            "읽지 못함",
                        ),
                        None => blank::not_applicable(
                            "선언 매핑(fund_sectors)에 이 섹터 ETF 가 없음 — 아틀라스 섹터를 정하지 않음",
                        ),
                    };
                    row.insert("atlas_sector".into(), Value::Null);
                    row.insert("atlas_sector_blank_reason".into(), why);
                }
            }
        }
    }
    file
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
/// schedule), ordered by `date` then `at`, then market and id. `kr_interest`: the KR symbols whose
/// next periodic report is shown — the runner's holdings, then its open candidates
/// (`runtime::interest_symbols`; lead 6e 2026-10-14).
pub fn calendar(view: &View<'_>, kr_interest: &[String]) -> ModelOutput {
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
        reason_us_econ(&mut row, econ, analysed, pending, view.ctx.now_us);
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
        reason_kr_macro(&mut row, macro_row);
        join_calendar(view, &mut row);
        events.push(Event {
            date: date_string(&row),
            at: at_string(&row),
            market: "KR".to_string(),
            id: row["id"].as_str().unwrap_or_default().to_string(),
            row,
        });
    }

    // Every KR instrument's next filing is in the file (`kr_earnings_calendar.v2`); the calendar
    // shows `kr_interest`'s.
    let (kr_earnings, kr_earnings_state) = view.state("kr_earnings");
    let by_symbol = kr_earnings
        .and_then(|section| section.get("by_symbol"))
        .and_then(Value::as_object);
    for symbol in kr_interest {
        if let Some(earning) = by_symbol
            .and_then(|rows| rows.get(symbol))
            .and_then(Value::as_object)
        {
            events.push(earnings_event(
                view,
                "KR",
                earning,
                &["basis", "estimated", "n_samples", "deadline"],
            ));
        }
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
        reason_foreign(&mut row, foreign);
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
    let mut us_source = json!({
        "state": us_state,
        "kst_date": field(us, "kst_date"),
        "fetched_at": time(us.and_then(|section| section.get("fetched_at_utc")), "fetched_at_utc", &mut us_reasons),
        "blank_reason": us_reasons.value(),
    });
    let us_state_copy = us_source["state"].clone();
    blank::reason_nulls(&mut us_source, |key| match (key, us) {
        (_, None) => no_section(&us_state_copy, "us_market"),
        ("fetched_at", Some(section)) => bad_time(section.get("fetched_at_utc"), "fetched_at_utc")
            .unwrap_or_else(|| section_blank(section, "us_market", "fetched_at_utc")),
        (_, Some(section)) => section_blank(section, "us_market", key),
    });
    let mut kr_macro_source =
        json!({"state": kr_macro_state, "attribution": field(kr_macro, "attribution")});
    reason_section_block(&mut kr_macro_source, kr_macro, "kr_macro_calendar");
    let mut kr_earnings_source = json!({
        "state": kr_earnings_state,
        "kst_date": field(kr_earnings, "kst_date"),
        "source": field(kr_earnings, "source"),
    });
    reason_section_block(&mut kr_earnings_source, kr_earnings, "kr_earnings");
    let mut analysis_source = json!({
        "state": analysis_state,
        "observed_count": field(analysis, "observed_count"),
        "unobserved_count": field(analysis, "unobserved_count"),
        "reaction_history": field(analysis, "reaction_history"),
        "reaction_history_basis": field(analysis, "reaction_history_basis"),
        "foreign_note": field(analysis, "foreign_note"),
    });
    reason_section_block(&mut analysis_source, analysis, "macro_release_analysis");
    let mut sources = json!({
        "us": us_source,
        "kr_macro": kr_macro_source,
        "kr_earnings": kr_earnings_source,
        "macro_analysis": analysis_source,
    });
    let mut files = vec![surface_file(view.ctx)];
    files.extend(symbol_files(view.importer()));
    if let Some(overlay) = view.semantic {
        sources["semantic"] =
            json!({"state": overlay.calendar.state, "detail": overlay.calendar.detail});
        files.push(overlay.calendar.file.clone());
    }
    let mut data = json!({
        "today_kst": view.today_kst,
        "rows": events.into_iter().map(|event| event.row).collect::<Vec<_>>(),
        "sources": sources,
    });
    blank::reason_nulls(&mut data, |key| match key {
        "today_kst" => clock_date_blank(),
        _ => column_blank(key, "ui.calendar.v1"),
    });
    ModelOutput {
        data,
        files,
        volatile: &[],
    }
}

/// The words a `previous` cell is named by.
fn previous_word(key: &str) -> &str {
    match key {
        "value" => "이전값(previous)",
        "initial" => "최초 발표 이전값(previous_initial)",
        "revised" => "수정 반영 이전값(previous_revised)",
        other => other,
    }
}

/// Why each blank cell of a US economic calendar row is blank (`files::us_market_daily`
/// `econ_calendar`, joined with `macro_release_analysis` — `rows` = released and read,
/// `upcoming` = scheduled within 45 days): what the schedule row states, whether the release
/// came (the schedule's own `released_at_utc` against the clock), and whether the analysis has a
/// row for it.
fn reason_us_econ(
    row: &mut Value,
    econ: &Map<String, Value>,
    analysed: Option<&Map<String, Value>>,
    pending: Option<&Map<String, Value>>,
    now_us: i64,
) {
    const SCHEDULE: &str = "us_market econ_calendar";
    let released = econ
        .get("released_at_utc")
        .is_some_and(|value| !value.is_null());
    let scheduled = econ
        .get("scheduled_at_utc")
        .and_then(Value::as_str)
        .and_then(parse_iso_text);
    let not_released = || match scheduled {
        Some(at) if at > now_us => {
            blank::not_ready("발표 전 — 실제값·발표 시각 없음", None, None, "")
        }
        _ => blank::not_ready(
            "발표 예정 시각이 지났으나 수집기가 발표값을 아직 받지 않음",
            None,
            None,
            "",
        ),
    };
    let either = analysed.or(pending);
    if let Some(expected) = row.get_mut("expected") {
        blank::reason_nulls(expected, |key| match key {
            "survey_consensus" => {
                match analysed.and_then(|row| text_of(row.get("consensus_unavailable_reason"))) {
                    Some(why) => blank::unjudgeable(
                        why,
                        "macro_release_analysis consensus_unavailable_reason",
                        "예상치 없음",
                    ),
                    None => blank::unjudgeable(
                        "원천 일정 행에 설문 예상치(survey_consensus) 없음",
                        &format!("{SCHEDULE} survey_consensus"),
                        "값 없음",
                    ),
                }
            }
            "consensus_source" | "consensus_captured_at" if either.is_none() => blank::unjudgeable(
                "macro_release_analysis 에 이 일정 행 없음 — 예상치 출처·수집 시각 없음",
                "macro_release_analysis rows·upcoming",
                "행 없음",
            ),
            "consensus_captured_at" => bad_time(
                either.and_then(|row| row.get("consensus_captured_at_utc")),
                "consensus_captured_at_utc",
            )
            .unwrap_or_else(|| column_blank("consensus_captured_at_utc", "macro_release_analysis")),
            "model_nowcast" => {
                match either.and_then(|row| text_of(row.get("model_nowcast_unavailable_reason"))) {
                    Some(why) => blank::unjudgeable(
                        why,
                        "macro_release_analysis model_nowcast_unavailable_reason",
                        "예측치 없음",
                    ),
                    None => blank::unjudgeable(
                        "원천 일정 행에 모델 예측치(model_nowcast) 없음",
                        &format!("{SCHEDULE} model_nowcast"),
                        "값 없음",
                    ),
                }
            }
            "model_nowcast_source" | "model_nowcast_as_of"
                if pending.is_none() && analysed.is_some() =>
            {
                blank::not_applicable(
                    "발표된 일정 — 모델 예측 출처·시각은 발표 전 일정(macro_release_analysis upcoming)에만 실림",
                )
            }
            "model_nowcast_source" | "model_nowcast_as_of" if pending.is_none() => {
                blank::unjudgeable(
                    "macro_release_analysis upcoming 에 이 일정 없음 — 모델 예측 출처·시각 없음",
                    "macro_release_analysis upcoming",
                    "행 없음",
                )
            }
            "model_nowcast_as_of" => bad_time(
                pending.and_then(|row| row.get("model_nowcast_as_of")),
                "model_nowcast_as_of",
            )
            .unwrap_or_else(|| column_blank(key, "macro_release_analysis upcoming")),
            _ => column_blank(key, "macro_release_analysis"),
        });
    }
    if let Some(previous) = row.get_mut("previous") {
        blank::reason_nulls(previous, |key| {
            blank::unjudgeable(
                format!("원천 일정 행에 {} 없음", previous_word(key)),
                &format!("{SCHEDULE} {}", previous_word(key)),
                "값 없음",
            )
        });
    }
    let observed = analysed
        .and_then(|row| row.get("reaction_quality"))
        .and_then(Value::as_str)
        != Some("UNOBSERVED");
    if let Some(reaction) = row.get_mut("reaction").filter(|value| value.is_object()) {
        blank::reason_nulls(reaction, |key| match key {
            "captured_at" => bad_time(
                analysed.and_then(|row| row.get("reaction_captured_at_utc")),
                "reaction_captured_at_utc",
            )
            .unwrap_or_else(|| {
                blank::not_ready(
                    "발표 뒤 시장 반응 관측 전 — 반응 수집 시각 없음",
                    None,
                    None,
                    "",
                )
            }),
            _ if !observed => blank::not_ready(
                format!("발표 뒤 시장 반응 관측 전(UNOBSERVED) — 반응 {key} 없음"),
                None,
                None,
                "",
            ),
            _ => column_blank(&format!("reaction_{key}"), "macro_release_analysis rows[]"),
        });
    }
    let actual_known = analysed
        .and_then(|row| row.get("actual"))
        .or(econ.get("actual"))
        .is_some_and(|value| !value.is_null());
    if let Some(interpretation) = row
        .get_mut("interpretation")
        .filter(|value| value.is_object())
    {
        blank::reason_nulls(interpretation, |key| match key {
            "surprise" if !actual_known => blank::unjudgeable(
                "실제값이 없어 서프라이즈(실제값 − 설문 예상치)를 계산하지 않음",
                "macro_release_analysis actual",
                "실제값 없음",
            ),
            "surprise" => blank::unjudgeable(
                "설문 예상치가 없어 서프라이즈(실제값 − 설문 예상치)를 계산하지 않음",
                "macro_release_analysis survey_consensus",
                "예상치 없음",
            ),
            "revision" => blank::unjudgeable(
                "최초·수정 이전값이 함께 있어야 수정폭을 계산함 — 이 발표는 그 쌍이 없음",
                &format!("{SCHEDULE} previous_initial·previous_revised"),
                "이전값 쌍 없음",
            ),
            _ => column_blank(key, "macro_release_analysis rows[]"),
        });
    }
    if let Some(source) = row.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "url" => url_blank(econ.get("source_url"), &format!("{SCHEDULE} source_url")),
            "attribution" => blank::not_applicable(
                "미장 일정 원천은 출처 표기 문구(attribution)를 두지 않음 — 원문 URL 이 출처",
            ),
            "quality" => blank::unjudgeable(
                "원천 일정 행에 품질(quality) 없음",
                &format!("{SCHEDULE} quality"),
                "값 없음",
            ),
            "status" => blank::unjudgeable(
                "원천 일정 행에 수집 상태(source_status) 없음",
                &format!("{SCHEDULE} source_status"),
                "값 없음",
            ),
            _ => column_blank(key, SCHEDULE),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "label" => blank::not_applicable(
            "미장 경제지표 일정에는 한국어 이름표(label) 없음 — 지표 이름은 code·title",
        ),
        "at" => bad_time(econ.get("scheduled_at_utc"), "scheduled_at_utc").unwrap_or_else(|| {
            blank::unjudgeable(
                "원천 일정에 발표 시각(scheduled_at_utc) 없음 — 날짜만",
                &format!("{SCHEDULE} scheduled_at_utc"),
                "시각 없음",
            )
        }),
        "importance" => blank::unjudgeable(
            "원천 일정 행에 중요도(importance) 없음 — 생산자가 등급을 매기지 않음",
            &format!("{SCHEDULE} importance"),
            "등급 없음",
        ),
        "released_at" => {
            bad_time(econ.get("released_at_utc"), "released_at_utc").unwrap_or_else(not_released)
        }
        "actual" if released => blank::unjudgeable(
            "발표 기록은 있으나 원천 행에 실제값 없음",
            &format!("{SCHEDULE} actual"),
            "값 없음",
        ),
        "actual" => not_released(),
        "unit" => blank::unjudgeable(
            "원천 일정 행에 단위 없음",
            &format!("{SCHEDULE} unit"),
            "값 없음",
        ),
        "interpretation" | "reaction" if analysed.is_none() && pending.is_some() => {
            blank::not_ready(
                "발표 전 일정 — 발표 해석·시장 반응은 발표 뒤(macro_release_analysis upcoming)",
                None,
                None,
                "",
            )
        }
        "interpretation" | "reaction" => blank::unjudgeable(
            "macro_release_analysis 에 이 일정의 해석 행 없음",
            "macro_release_analysis rows",
            "해석 행 없음",
        ),
        "earnings" => blank::not_applicable("경제지표 일정 — 실적 칸 아님"),
        _ => column_blank(key, SCHEDULE),
    });
}

/// A cell the row's kind does not have (`what` names the kind and the cell): an economic row's
/// earnings facts, an earnings row's macro cells, a news item's filing fields, ….
fn not_carried(what: &str) -> Value {
    blank::not_applicable(format!("{what} 칸 없음"))
}

/// Why each blank cell of a KR economic calendar row is blank (`files::kr_macro_calendar`: the
/// official release schedule — no rating, expectation, result, previous value or reading).
fn reason_kr_macro(row: &mut Value, macro_row: &Map<String, Value>) {
    const SCHEDULE: &str = "kr_macro_calendar rows[]";
    const ONLY: &str = "국장 경제지표 일정 원천은 공식 발표 일정만 실음";
    if let Some(source) = row.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "url" => url_blank(
                macro_row.get("source_url"),
                &format!("{SCHEDULE}.source_url"),
            ),
            "status" => {
                blank::not_applicable("국장 일정 원천은 행별 수집 상태(source_status)를 싣지 않음")
            }
            "attribution" => blank::unjudgeable(
                "kr_macro_calendar 구획에 출처 표기(attribution) 없음",
                "표면 export kr_macro_calendar.attribution",
                "값 없음",
            ),
            _ => blank::unjudgeable(
                format!("원천 일정 행에 {key} 없음"),
                &format!("{SCHEDULE}.{key}"),
                "값 없음",
            ),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "importance" => blank::unjudgeable(
            format!("{ONLY} — 중요도 등급을 매기지 않음"),
            &format!("{SCHEDULE}.importance"),
            "등급 없음",
        ),
        "expected" | "actual" | "unit" | "released_at" | "previous" | "interpretation"
        | "reaction" => {
            blank::not_applicable(format!("{ONLY} — 예상·실제값·이전값·발표 해석 없음"))
        }
        "earnings" => not_carried("경제지표 일정 — 실적"),
        "at" => {
            bad_time(macro_row.get("scheduled_at_utc"), "scheduled_at_utc").unwrap_or_else(|| {
                blank::unjudgeable(
                    "원천 일정에 발표 시각(scheduled_at_utc) 없음",
                    &format!("{SCHEDULE}.scheduled_at_utc"),
                    "시각 없음",
                )
            })
        }
        _ => blank::unjudgeable(
            format!("원천 일정 행에 {key} 없음"),
            &format!("{SCHEDULE}.{key}"),
            "값 없음",
        ),
    });
}

/// Why a cell of an earnings row's `earnings` facts is blank: the US calendar's year-over-year
/// EPS change exists only when its own comparison worked (`eps_yoy_status` OK); any other fact
/// the calendar row does not state (`kr_earnings_calendar.json` / `us_market_brief.json`).
fn reason_earnings_facts(facts: &mut Value, market: &str, earning: &Map<String, Value>) {
    let source = if market == "KR" {
        "kr_earnings_calendar.json by_symbol[]"
    } else {
        "us_market earnings"
    };
    let yoy = earning.get("eps_yoy_status").and_then(Value::as_str);
    let missing = |what: &str, key: &str| {
        blank::unjudgeable(
            format!("실적 일정 원천 행에 {what} 없음"),
            &format!("{source}.{key}"),
            "값 없음",
        )
    };
    blank::reason_nulls(facts, |key| match key {
        "eps_yoy_delta" | "eps_yoy_pct" if yoy != Some("OK") => blank::unjudgeable(
            format!(
                "전년 동기 EPS 비교 불가(eps_yoy_status {}) — 증감 없음",
                yoy.unwrap_or("칸 없음")
            ),
            &format!("{source}.eps_yoy_status"),
            "비교 불가",
        ),
        "hour" => missing("발표 시점(장전·장후)", key),
        "basis" => missing("발표일 추정 근거(basis — 패턴·법정 기한)", key),
        "estimated" => missing("추정일 여부(estimated)", key),
        "n_samples" => missing("패턴 추정 표본 수(n_samples)", key),
        "deadline" => missing("법정 공시 기한(deadline)", key),
        "quarter" | "year" => missing("대상 분기·연도", key),
        "eps_estimate" => missing("EPS 예상치", key),
        "revenue_estimate" => missing("매출 예상치", key),
        "eps_prior_year_actual" | "eps_prior_year_period" => {
            missing("전년 동기 EPS 실적·기간", key)
        }
        _ => column_blank(key, source),
    });
}

/// Why each blank cell of an earnings row is blank (`kr_earnings` / `us_market.earnings`): a
/// date per company — no time, rating or macro cell; its facts are `earnings`; its title is the
/// dictionary's name.
fn reason_earnings(
    row: &mut Value,
    market: &str,
    earning: &Map<String, Value>,
    name_reason: Option<&str>,
) {
    let source = if market == "KR" {
        "kr_earnings_calendar.json by_symbol[]"
    } else {
        "us_market earnings"
    };
    if let Some(facts) = row.get_mut("earnings").filter(|value| value.is_object()) {
        reason_earnings_facts(facts, market, earning);
    }
    if let Some(cell) = row.get_mut("source") {
        blank::reason_nulls(cell, |_| {
            blank::not_applicable(
                "실적 일정 원천은 행별 품질·수집 상태·원문 URL·출처 표기를 싣지 않음",
            )
        });
    }
    blank::reason_nulls(row, |key| match key {
        "title" => blank::unjudgeable(
            name_reason.unwrap_or("종목명 사전에 이 종목 없음"),
            "종목명 사전(유니버스 마스터·심볼 사전)",
            "사전에 없음",
        ),
        "label" => not_carried("실적 일정 — 이름표(종목명은 title)"),
        "at" => blank::unjudgeable(
            "실적 일정 원천이 날짜만 줌 — 발표 시각 없음",
            &format!("{source}.date"),
            "시각 없음",
        ),
        "importance" => blank::unjudgeable(
            "실적 일정에 중요도 없음 — 생산자가 등급을 매기지 않음",
            source,
            "등급 없음",
        ),
        "expected" | "actual" | "unit" | "released_at" | "previous" | "interpretation"
        | "reaction" => not_carried("실적 일정 행 — 경제지표(예상·실제·이전값·발표 해석)"),
        _ => column_blank(key, source),
    });
}

/// Why each blank cell of a foreign calendar row is blank (`macro_release_analysis`
/// `foreign_upcoming`): a schedule with the source's raw rating and previous value only.
fn reason_foreign(row: &mut Value, foreign: &Map<String, Value>) {
    const SCHEDULE: &str = "macro_release_analysis foreign_upcoming";
    if let Some(previous) = row.get_mut("previous") {
        blank::reason_nulls(previous, |key| match key {
            "value" => blank::unjudgeable(
                "해외 일정 행에 이전값(previous_raw) 없음",
                &format!("{SCHEDULE}.previous_raw"),
                "값 없음",
            ),
            _ => not_carried(&format!(
                "해외 일정은 이전값 원문만 — {}",
                previous_word(key)
            )),
        });
    }
    if let Some(source) = row.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "attribution" => blank::unjudgeable(
                "해외 일정 행에 일정 출처(schedule_source) 없음",
                &format!("{SCHEDULE}.schedule_source"),
                "값 없음",
            ),
            _ => not_carried("해외 일정은 일정 출처(attribution)만 — 품질·수집 상태·원문 URL"),
        });
    }
    blank::reason_nulls(row, |key| match key {
        "importance" => blank::unjudgeable(
            "미국 밖 일정은 생산자 중요도 등급 없음 — 원천 등급 원문은 importance_raw",
            &format!("{SCHEDULE}.importance_raw"),
            "등급 없음",
        ),
        "importance_raw" => blank::unjudgeable(
            "해외 일정 행에 원천 중요도 원문(importance_raw) 없음",
            &format!("{SCHEDULE}.importance_raw"),
            "값 없음",
        ),
        "label" => not_carried("해외 일정 — 이름표(원문 제목은 title)"),
        "expected" | "actual" | "unit" | "released_at" | "interpretation" | "reaction" => {
            blank::not_applicable("미국 밖 일정 — 예상·실제값·발표 해석 없이 일정만 실림")
        }
        "earnings" => not_carried("경제지표 일정 — 실적"),
        "at" | "date" => bad_time(foreign.get("scheduled_at_utc"), "scheduled_at_utc")
            .unwrap_or_else(|| {
                blank::unjudgeable(
                    "해외 일정 행에 발표 시각(scheduled_at_utc) 없음",
                    &format!("{SCHEDULE}.scheduled_at_utc"),
                    "시각 없음",
                )
            }),
        _ => blank::unjudgeable(
            format!("해외 일정 행에 {key} 없음"),
            &format!("{SCHEDULE}.{key}"),
            "값 없음",
        ),
    });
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
    reasons.extend(name_reason.clone());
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
    reason_earnings(&mut row, market, earning, name_reason.as_deref());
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
    let (interp, interp_state) = view.state("interpretation");
    let model = field(interp, "model");
    let mut note_reasons = Reasons::default();
    let generated_at = time(
        interp.and_then(|section| section.get("generated_at_utc")),
        "generated_at_utc",
        &mut note_reasons,
    );
    let mut items: Vec<Item> = Vec::new();

    // The watchlist disclosures were the retired Python collector's (frozen
    // `watchlist_disclosures`): its rows are not today's events and are not
    // listed; `sources.watchlist_disclosures` says why. The runner's own A11/⑤
    // disclosure reading (`stock_strategy::disclosure`) is not published to the
    // desk (no source).
    let (disclosures, disclosures_state) = view.state("watchlist_disclosures");
    let disclosures = disclosures.filter(|_| !desk_projection::is_frozen("watchlist_disclosures"));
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
        reason_news(&mut item.row, row, false);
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
        reason_news(&mut item.row, row, true);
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
    let mut ownership_block = json!({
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
    // Both markets' files unread: nothing to count; read but without a filing in the window: no
    // latest filing day.
    let unread = ownership_reasons.value();
    blank::reason_nulls(&mut ownership_block, |_| {
        if loaded.is_empty() {
            blank::unjudgeable(
                unread
                    .as_str()
                    .unwrap_or("두 시장 모두 지분 공시 산출물을 읽지 못함")
                    .to_string(),
                "ownership_events.v1 (KR·US)",
                "산출물 없음",
            )
        } else {
            blank::not_applicable("읽은 지분 공시 산출물의 창 안에 공시 0건 — 최근 제출일 없음")
        }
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

    let mut ai_notes = json!({
        "kr_news_notes": field(interp, "kr_news_notes"),
        "news_notes": field(interp, "news_notes"),
        "ownership_summary": field(interp, "ownership_summary"),
        "model": model,
        "generated_at": generated_at,
        "blank_reason": note_reasons.value(),
    });
    blank::reason_nulls(&mut ai_notes, |key| match (key, interp) {
        (_, None) => no_section(&interp_state, "interpretation"),
        ("generated_at", Some(section)) => {
            bad_time(section.get("generated_at_utc"), "generated_at_utc")
                .unwrap_or_else(|| section_blank(section, "interpretation", "generated_at_utc"))
        }
        (_, Some(section)) => section_blank(section, "interpretation", key),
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
    blank::reason_nulls(&mut data, |key| match key {
        "today_kst" => clock_date_blank(),
        _ => column_blank(key, "ui.event_radar.v1"),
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
    let mut item = json!({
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
    reason_disclosure(&mut item, row);
    Item {
        sort_key: order,
        id,
        kind: "DISCLOSURE",
        date,
        importance,
        row: item,
    }
}

/// Why a date read from the clock is blank: `kst_date(now)` / `market_trading_date` give none
/// only for an instant past what a date can write.
fn clock_date_blank() -> Value {
    blank::unjudgeable(
        "현재 시각을 날짜로 바꾸지 못함 — 시계 값이 날짜로 쓸 수 있는 범위 밖",
        "서버 시계(now)",
        "범위 밖",
    )
}

/// Why each blank cell of a `DISCLOSURE` item is blank (`watchlist_disclosures` rows, the retired
/// collector's): a receipt without an acceptance instant has its filing date only; the row's own
/// fields; no document facts or AI digest yet; direction/risk has no producer; a disclosure has
/// no AI title memo, provider summary or reaction.
fn reason_disclosure(item: &mut Value, row: &Map<String, Value>) {
    const FEED: &str = "watchlist_disclosures rows[]";
    if let Some(source) = item.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "url" => url_blank(row.get("source_url"), &format!("{FEED}.source_url")),
            _ => column_blank(key, FEED),
        });
    }
    if let Some(classification) = item.get_mut("classification") {
        blank::reason_nulls(classification, |key| column_blank(key, FEED));
    }
    let digest_status = text_of(row.get("llm_status"));
    if let Some(interpretation) = item.get_mut("interpretation") {
        if let Some(meaning) = interpretation
            .get_mut("meaning")
            .filter(|value| value.is_object())
        {
            let digest = row.get("llm_digest").and_then(Value::as_object);
            blank::reason_nulls(meaning, |key| match key {
                "generated_at" => bad_time(digest.and_then(|d| d.get("created_at")), "created_at")
                    .unwrap_or_else(|| {
                        column_blank("created_at", "watchlist_disclosures llm_digest")
                    }),
                _ => column_blank(key, "watchlist_disclosures llm_digest"),
            });
        }
        blank::reason_nulls(interpretation, |key| match key {
            "key_changes" => blank::unjudgeable(
                "원문 추출 사실 없음 — 공시 행에 findings 없음",
                &format!("{FEED}.findings"),
                "사실 없음",
            ),
            "meaning" => blank::unjudgeable(
                format!(
                    "원문 AI 요약 없음(llm_status {})",
                    digest_status.as_deref().unwrap_or("칸 없음")
                ),
                &format!("{FEED}.llm_digest"),
                "요약 없음",
            ),
            "direction_risk" => blank::unjudgeable(
                "방향·리스크 판단 없음 — 생산자가 이 칸을 채우지 않음",
                FEED,
                "생산자 없음",
            ),
            _ => column_blank(key, FEED),
        });
    }
    blank::reason_nulls(item, |key| match key {
        "at" => bad_time(row.get("accepted_at"), "accepted_at").unwrap_or_else(|| {
            blank::unjudgeable(
                "접수 시각 없음(제출일·처음 본 시각만)",
                &format!("{FEED}.accepted_at"),
                "시각 없음",
            )
        }),
        "seen_at" => bad_time(row.get("first_seen_at_utc"), "first_seen_at_utc")
            .unwrap_or_else(|| column_blank("first_seen_at_utc", FEED)),
        "date" | "filed_date" => column_blank("filed_date", FEED),
        "ai_note" => blank::not_applicable("공시 — AI 메모는 뉴스 제목에만 붙음"),
        "provider_text" => not_carried("공시 — 공급자 요약문"),
        "reaction" => blank::not_applicable(
            "공시 — 시장 반응 판정 대상 아님(반응 판정은 인물 원문의 통화정책·연준 분류만)",
        ),
        _ => column_blank(key, FEED),
    });
}

/// Why each blank cell of a `NEWS` item is blank: a headline feed (`kr_market_news` /
/// `us_market.news`) carries a title, a link, a time, its publisher and (US) the provider's
/// summary — no body, first-seen time, rating, filing date or reaction; the AI memo is the
/// interpretation brief's, matched by title. The semantic overlay rewrites what it fills.
fn reason_news(item: &mut Value, row: &Map<String, Value>, us: bool) {
    let feed = if us {
        "us_market.news"
    } else {
        "kr_market_news"
    };
    if let Some(source) = item.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "url" => url_blank(row.get("url"), &format!("{feed} url")),
            _ => blank::unjudgeable(
                "기사 행에 발행처(source) 없음",
                &format!("{feed} source"),
                "값 없음",
            ),
        });
    }
    if let Some(classification) = item
        .get_mut("classification")
        .filter(|value| value.is_object())
    {
        blank::reason_nulls(classification, |key| match key {
            "form_label" | "risk_level" => not_carried("뉴스 기사 — 공시 서식·위험 등급"),
            _ => blank::unjudgeable(
                "기사 행에 주제(topic) 없음",
                &format!("{feed} topic"),
                "값 없음",
            ),
        });
    }
    let notes = if us { "news_notes" } else { "kr_news_notes" };
    blank::reason_nulls(item, |key| match key {
        "at" if us => match row.get("ts_epoch") {
            None | Some(Value::Null) => blank::unjudgeable(
                "기사 행에 게재 시각(ts_epoch) 없음",
                &format!("{feed} ts_epoch"),
                "시각 없음",
            ),
            Some(raw) => blank::unjudgeable(
                format!("기사 게재 시각(ts_epoch {raw})을 시각으로 읽지 못함"),
                &format!("{feed} ts_epoch"),
                "형식 오류",
            ),
        },
        "at" => bad_time(row.get("published_at"), "published_at").unwrap_or_else(|| {
            blank::unjudgeable(
                "기사 행에 게재 시각(published_at) 없음",
                &format!("{feed} published_at"),
                "시각 없음",
            )
        }),
        "date" => blank::unjudgeable(
            "게재 시각이 없어 날짜(KST)도 없음",
            &format!("{feed} 게재 시각"),
            "시각 없음",
        ),
        "seen_at" => {
            blank::not_applicable("뉴스 피드는 처음 본 시각을 싣지 않음 — 정렬은 게재 시각")
        }
        "filed_date" => not_carried("뉴스 기사 — 공시 제출일"),
        "title" => blank::unjudgeable("기사 행에 제목 없음", &format!("{feed} title"), "값 없음"),
        "importance" => blank::unjudgeable(
            "뉴스 피드는 기사 중요도를 매기지 않음 — 생산자 중요도 없음",
            feed,
            "등급 없음",
        ),
        "classification" => blank::not_applicable("미장 뉴스 피드는 주제 분류를 싣지 않음"),
        "interpretation" => blank::unjudgeable(
            "기사 본문 미수집 — 제목·링크만, 원문 기반 해석 없음",
            feed,
            "본문 없음",
        ),
        "ai_note" => blank::unjudgeable(
            format!("해석 브리핑의 기사 메모({notes})에 이 제목 없음 — AI 메모 없음"),
            &format!("interpretation {notes}"),
            "메모 없음",
        ),
        "provider_text" if !us => {
            blank::not_applicable("국장 뉴스 피드는 요약문을 싣지 않음 — 제목·링크만")
        }
        "provider_text" => blank::unjudgeable(
            "기사 행에 공급자 요약(summary) 없음",
            &format!("{feed} summary"),
            "값 없음",
        ),
        "reaction" => blank::not_applicable(
            "뉴스 기사 — 시장 반응 판정 대상 아님(반응 판정은 인물 원문의 통화정책·연준 분류만)",
        ),
        _ => column_blank(key, feed),
    });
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

/// Why each blank cell of a post's reaction reading (`reaction_reading`, `figures::
/// interpret_reactions`) is blank: an axis row's `+5`/`+30` minute change has no bar for its
/// window (`gap` says why) or the window is not observed yet; `gap` is blank when the axis has
/// none; the KR next-session block has its reason only for a gap and its basis only when the
/// category watches the KR session.
fn reason_reaction(reaction: &mut Value) {
    const READING: &str = "public_figure_posts reaction_reading";
    let pending = reaction.get("confirmation").and_then(Value::as_str) == Some("PENDING");
    if let Some(rows) = reaction.get_mut("axis_rows").and_then(Value::as_array_mut) {
        for axis in rows {
            let gap = text_of(axis.get("gap"));
            let name = text_of(axis.get("axis")).unwrap_or_else(|| "축".to_string());
            let bars = ["p5", "p30"]
                .into_iter()
                .all(|key| axis.get(key).is_some_and(|value| !value.is_null()));
            blank::reason_nulls(axis, |key| match key {
                "gap" if bars => {
                    blank::not_applicable(format!("{name} 축은 두 창 모두 관측 — 결손 없음"))
                }
                "gap" if pending => blank::not_ready(
                    format!("발표 후 확인 창 관측 대기 — {name} 축 결손 판정 전"),
                    None,
                    None,
                    "",
                ),
                "gap" => blank::unjudgeable(
                    format!("{name} 축 봉이 비었는데 결손 사유(gap) 기록 없음"),
                    &format!("{READING} axis_rows {name}"),
                    "사유 칸 없음",
                ),
                "p5" | "p30" => {
                    let window = if key == "p5" { "+5분" } else { "+30분" };
                    match &gap {
                        Some(why) => blank::unjudgeable(
                            format!("{name} {window} 변화 없음 — {why}"),
                            &format!("{READING} axis_rows {name}"),
                            "봉 결손",
                        ),
                        None if pending => blank::not_ready(
                            format!("발표 후 {window} 확인 창 관측 대기 — {name} 변화 아직 없음"),
                            None,
                            None,
                            "",
                        ),
                        None => blank::unjudgeable(
                            format!("{name} {window} 창의 봉이 기록에 없음"),
                            &format!("{READING} axis_rows {name}"),
                            "봉 없음",
                        ),
                    }
                }
                _ => column_blank(key, &format!("{READING} axis_rows")),
            });
        }
    }
    if let Some(next) = reaction
        .get_mut("kr_next_session")
        .filter(|value| value.is_object())
    {
        let status = text_of(next.get("status")).unwrap_or_else(|| "상태 칸 없음".to_string());
        blank::reason_nulls(next, |key| match (key, status.as_str()) {
            (_, "NOT_APPLICABLE") => blank::not_applicable(
                "국장 다음 세션 축이 없는 분류(연준 공식 발표 등) — 다음 세션 판정 대상 아님",
            ),
            ("reason", "PENDING_SESSION") => blank::not_ready(
                "발표 후 첫 완결 KRX 정규장 대기(PENDING_SESSION) — 관측 전이라 결손 사유 없음",
                None,
                None,
                "",
            ),
            ("basis", "PENDING_SESSION") => blank::not_ready(
                "발표 후 첫 완결 KRX 정규장 대기(PENDING_SESSION) — 관측 기록 전이라 비교 기준 없음",
                None,
                None,
                "",
            ),
            ("reason", other) => {
                blank::not_applicable(format!("국장 다음 세션 {other} — 결손 사유 없음"))
            }
            _ => column_blank(key, &format!("{READING} kr_next_session")),
        });
    }
    let shape = reaction["blank_reason"].as_str().map(str::to_string);
    blank::reason_nulls(reaction, |key| match key {
        "axis_rows" => blank::unjudgeable(
            shape
                .clone()
                .unwrap_or_else(|| "반응 축 행(axis_rows) 없음".to_string()),
            &format!("{READING} axis_rows"),
            "형식 불일치",
        ),
        "as_of" if pending => blank::not_ready(
            "발표 후 +30분 확인 창 관측 대기 — 반응 수집 시각 없음",
            None,
            None,
            "",
        ),
        _ => column_blank(key, READING),
    });
}

/// Why each blank cell of a `FIGURE` item is blank (`desk_projection::figures` rows): the post's
/// own fields, its original digest (`PRODUCED` or why not — pending, stale, rejected), its
/// calibrated tone label when the figure producer gives one, and its reaction reading (only for
/// categories that watch confirmation axes); a post has no market of its own, filing date,
/// disclosure form, title memo or risk level.
fn reason_figure(item: &mut Value, row: &Map<String, Value>, digest: Option<&Map<String, Value>>) {
    const POSTS: &str = "public_figure_posts rows[]";
    let status = digest.and_then(|digest| text_of(digest.get("status")));
    let produced = status.as_deref() == Some("PRODUCED");
    let why = digest
        .and_then(|digest| text_of(digest.get("reason")))
        .unwrap_or_else(|| "다이제스트에 사유 칸 없음".to_string());
    let no_digest = || match status.as_deref() {
        Some(code @ ("PENDING" | "STALE_IDENTITY")) => {
            blank::not_ready(format!("원문 AI 해석 {code} — {why}"), None, None, "")
        }
        Some(code) => blank::unjudgeable(
            format!("원문 AI 해석 {code} — {why}"),
            "public_figure_posts original_digest",
            code,
        ),
        None => blank::unjudgeable(
            "원문 AI 해석 다이제스트 없음",
            "public_figure_posts original_digest",
            "블록 없음",
        ),
    };
    let category = row
        .get("interpretation")
        .and_then(|interpretation| interpretation.get("category"))
        .and_then(Value::as_str)
        .unwrap_or("분류 칸 없음")
        .to_string();
    let no_axes = || {
        blank::not_applicable(format!(
            "확인 축이 없는 분류({category}) — 반응 판정 대상 아님(통화정책·연준 공식 발표만)"
        ))
    };
    let reaction_null = item["reaction"].is_null();
    if let Some(reaction) = item.get_mut("reaction").filter(|value| value.is_object()) {
        reason_reaction(reaction);
    }
    if let Some(source) = item.get_mut("source") {
        blank::reason_nulls(source, |key| match key {
            "url" => url_blank(row.get("source_url"), &format!("{POSTS}.source_url")),
            _ => column_blank(key, POSTS),
        });
    }
    if let Some(classification) = item.get_mut("classification") {
        blank::reason_nulls(classification, |key| match key {
            "risk_level" => not_carried("인물 원문 — 위험 등급(공시 전용)"),
            "category_label" => blank::unjudgeable(
                "원문 해석에 분류(category) 없음",
                &format!("{POSTS}.interpretation.category"),
                "값 없음",
            ),
            _ => column_blank(key, POSTS),
        });
    }
    if let Some(interpretation) = item.get_mut("interpretation") {
        if let Some(risk) = interpretation
            .get_mut("direction_risk")
            .filter(|value| value.is_object())
        {
            let tone = row.get("tone").and_then(Value::as_object);
            let tone_status = tone.and_then(|tone| text_of(tone.get("status")));
            blank::reason_nulls(risk, |key| match key {
                "confirmation" if reaction_null => no_axes(),
                "stance_evidence" if tone.is_some() => blank::not_applicable(
                    "어조 분류기 라벨 — 근거 문장은 생성 요약 전용, 분류기는 근거 문장을 내지 않음",
                ),
                "stance" if tone.is_some() => blank::unjudgeable(
                    format!(
                        "어조 분류 {} — 라벨 없음",
                        tone_status.as_deref().unwrap_or("상태 칸 없음")
                    ),
                    &format!("{POSTS}.tone"),
                    "분류 불가",
                ),
                "stance" | "stance_evidence" if !produced => no_digest(),
                key if key.starts_with("stance_") && tone.is_some() => blank::unjudgeable(
                    format!(
                        "어조 분류 블록에 {} 없음",
                        key.trim_start_matches("stance_")
                    ),
                    &format!("{POSTS}.tone"),
                    "값 없음",
                ),
                _ => blank::unjudgeable(
                    format!("원문 AI 해석에 {key} 없음"),
                    "public_figure_posts original_digest",
                    "값 없음",
                ),
            });
        }
        if let Some(meaning) = interpretation
            .get_mut("meaning")
            .filter(|value| value.is_object())
        {
            blank::reason_nulls(meaning, |key| match key {
                "generated_at" => bad_time(
                    digest.and_then(|d| d.get("created_at_utc")),
                    "created_at_utc",
                )
                .unwrap_or_else(|| {
                    column_blank("created_at_utc", "public_figure_posts original_digest")
                }),
                "source_truncated" | "source_read_url" => blank::unjudgeable(
                    "원문 수집 기록(doc) 없음 — 원문 잘림 여부·읽은 URL 없음",
                    "public_figure_digest_cache doc_",
                    "기록 없음",
                ),
                _ => column_blank(key, "public_figure_posts original_digest"),
            });
        }
        // A produced digest always has key points (`[]` at least): a blank one was refused.
        blank::reason_nulls(interpretation, |key| match key {
            "key_changes" if produced => blank::unjudgeable(
                "원문 핵심 판단(key_points)이 {topic, point} 객체 목록이 아님 — 싣지 않음",
                "public_figure_posts original_digest.key_points",
                "형식 불일치",
            ),
            "key_changes" | "meaning" | "direction_risk" | "status" if !produced => no_digest(),
            "document_status" => {
                not_carried("인물 원문 — 공시 원문 상태(원문 AI 해석 상태는 status)")
            }
            _ => column_blank(key, "public_figure_posts original_digest"),
        });
    }
    blank::reason_nulls(item, |key| match key {
        "market" => blank::unjudgeable(
            "인물 원문은 시장 귀속 없음 — 생산자 필드 없음",
            POSTS,
            "시장 칸 없음",
        ),
        "at" => bad_time(row.get("published_at_utc"), "published_at_utc").unwrap_or_else(|| {
            blank::unjudgeable(
                "원문에 게시 시각(published_at_utc) 없음",
                &format!("{POSTS}.published_at_utc"),
                "시각 없음",
            )
        }),
        "seen_at" => {
            bad_time(row.get("collected_at_utc"), "collected_at_utc").unwrap_or_else(|| {
                blank::unjudgeable(
                    "원문에 수집 시각(collected_at_utc) 없음",
                    &format!("{POSTS}.collected_at_utc"),
                    "시각 없음",
                )
            })
        }
        "date" => blank::unjudgeable(
            "게시 시각이 없어 날짜(KST)도 없음",
            &format!("{POSTS}.published_at_utc"),
            "시각 없음",
        ),
        "filed_date" => not_carried("인물 원문 — 공시 제출일"),
        "importance" => blank::unjudgeable(
            "원문 해석에 관련도(relevance) 없음",
            &format!("{POSTS}.interpretation.relevance"),
            "값 없음",
        ),
        "ai_note" => blank::not_applicable(
            "AI 메모는 뉴스 제목에만 붙음 — 인물 원문은 원문 AI 해석(interpretation)",
        ),
        "reaction" => no_axes(),
        _ => column_blank(key, POSTS),
    });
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
    let mut item = json!({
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
    reason_figure(&mut item, row, digest);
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
        // Every cell of an absent or unreadable file is blank for the file's reason.
        let absent = |reason: String| {
            let why = match &slot.outcome {
                Outcome::Unreadable(error) => {
                    blank::error("지분 공시 산출물을 읽지 못함", &slot.rel, error, None)
                }
                _ => blank::not_ready(reason.clone(), None, None, ""),
            };
            let mut block = json!({
                "today": today, "today_count": null, "latest_filed_date": null,
                "latest_day_count": null, "window_from": null, "window_through": null,
                "complete_through": null, "produced_at": null, "importance_rule": null,
                "blank_reason": reason,
            });
            blank::reason_nulls(&mut block, |key| match key {
                "today" => clock_date_blank(),
                _ => why.clone(),
            });
            let mut state = json!({
                "status": null, "health": null, "error_code": null, "as_of": null,
                "as_of_date": null, "as_of_basis": null, "blank_reason": reason,
            });
            blank::reason_nulls(&mut state, |_| why.clone());
            (block, state)
        };
        let file = match &slot.outcome {
            Outcome::Loaded(file) => file,
            Outcome::Missing => {
                let (block, state) = absent(format!(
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
                let (block, state) = absent(format!("지분 공시 산출물 판독 불가 — {reason}"));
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
        let mut block = json!({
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
        });
        let produced_out_of_range = || {
            blank::unjudgeable(
                "산출 시각(produced_at_ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                &format!("{} produced_at_ns", slot.rel),
                "범위 밖",
            )
        };
        blank::reason_nulls(&mut block, |key| match key {
            "today" => clock_date_blank(),
            "latest_filed_date" => blank::not_applicable(format!(
                "창({} ~ {}) 안 지분 공시 0건 — 최근 제출일 없음",
                file.window.from, file.window.through
            )),
            "complete_through" => blank::unjudgeable(
                "수집 원천 실행 기록 어디에도 완료 기준일(complete_through) 없음",
                &format!("{} sources[].complete_through", slot.rel),
                "값 없음",
            ),
            "produced_at" => produced_out_of_range(),
            _ => column_blank(key, &slot.rel),
        });
        let mut state = json!({
            "status": "OBSERVED",
            "health": health,
            "error_code": null,
            "as_of": produced_at,
            "as_of_date": null,
            "as_of_basis": "SECTION",
            "blank_reason": reasons.value(),
        });
        blank::reason_nulls(&mut state, |key| match key {
            "error_code" => blank::not_applicable("산출물을 읽음 — 오류 없음, 오류 코드 없음"),
            "as_of_date" => blank::not_applicable(
                "산출 시각이 일시(as_of)로 실림 — 날짜 칸은 날짜만 쓰는 구획용",
            ),
            "as_of" => produced_out_of_range(),
            _ => column_blank(key, &slot.rel),
        });
        OwnershipMarket {
            market,
            source_name,
            loaded: true,
            latest: latest.map(|date| date.to_string()),
            latest_count: on(latest),
            today_count: on(today_date),
            block,
            state,
            rows,
        }
    })
    .collect()
}

/// Why a fact of an `OWNERSHIP` item (`ownership::facts`) is blank (`ownership_events.v1`,
/// `python/stockbot_io/ownership.py` and its DART/SEC providers): a filing whose detail was not
/// received (`LIST_ONLY`) has no numbers; otherwise each form states its own facts — a Form 4 has
/// no ratios or report reason and a price only for an open-market P/S row, a 13D/13G its holding
/// and ratio only, a KR insider report (ELESTOCK) no codes, price or reason, a KR 5% report
/// (MAJORSTOCK) no codes or price; a number the source wrote as `-` or blank is null.
fn reason_ownership_facts(facts: &mut Value, row: &crate::legacy_import::ownership::OwnershipRow) {
    const SOURCE: &str = "ownership_events.v1 events[]";
    let form = row.form.as_str();
    let label = ownership_form_label(form);
    let listed = row.detail_status == "LIST_ONLY";
    let detail = row
        .detail_reason
        .clone()
        .unwrap_or_else(|| "세부 사유 칸 비어 있음".to_string());
    blank::reason_nulls(facts, |key| match (form, key) {
        _ if listed => blank::unjudgeable(
            format!("세부를 받지 못한 공시(LIST_ONLY) — {detail}"),
            &format!("{SOURCE}.detail_status"),
            "세부 없음",
        ),
        ("FORM4", "pct_after" | "pct_change_pp") => not_carried("Form 4 — 지분 비율(수량만 보고)"),
        ("FORM4" | "SC13D" | "SC13G" | "ELESTOCK", "reason") => {
            not_carried(&format!("{label} — 보고 사유"))
        }
        ("SC13D" | "SC13G", "pct_change_pp" | "shares_change") => {
            not_carried("13D/13G — 증감(보유 수·비율만 보고)")
        }
        (
            "SC13D" | "SC13G" | "ELESTOCK" | "MAJORSTOCK",
            "transaction_codes" | "transaction_price",
        ) => not_carried(&format!("{label} — 거래 코드·단가")),
        ("FORM4", "transaction_codes") => {
            blank::not_applicable("비파생 거래 행이 없는 제출(파생상품만) — 거래 코드 없음")
        }
        ("FORM4", "transaction_price") => {
            blank::not_applicable("장내 매수·매도(P·S) 행 없음 — 거래 단가 없음")
        }
        ("FORM4", "shares_change") => blank::unjudgeable(
            "거래 행의 수량 또는 취득·처분(A/D) 표기가 비어 수량 증감을 계산하지 않음",
            &format!("{SOURCE}.shares_change"),
            "거래 행 결손",
        ),
        (_, "relation") => blank::unjudgeable(
            "원문에 보고자 관계 없음",
            &format!("{SOURCE}.relation"),
            "값 없음",
        ),
        _ => blank::unjudgeable(
            format!("원문에 {key} 값 없음('-' 또는 빈칸)"),
            &format!("{SOURCE}.{key}"),
            "값 없음",
        ),
    });
}

/// Why each blank cell of an `OWNERSHIP` item is blank: a fact row of `ownership_events.v1` —
/// the acceptance instant only where the source gives one (SEC), no rating without the detail,
/// no interpretation, digest, reaction, title memo, summary or first-seen time of its own.
fn reason_ownership_row(item: &mut Value, row: &crate::legacy_import::ownership::OwnershipRow) {
    const SOURCE: &str = "ownership_events.v1 events[]";
    if let Some(interpretation) = item.get_mut("interpretation") {
        if let Some(facts) = interpretation
            .get_mut("key_changes")
            .filter(|value| value.is_object())
        {
            reason_ownership_facts(facts, row);
        }
        blank::reason_nulls(interpretation, |key| match key {
            "meaning" | "direction_risk" | "status" => {
                blank::not_applicable("지분 해석 생산자 없음 — 사실 행만(해석·방향·생성 상태 없음)")
            }
            _ => column_blank(key, SOURCE),
        });
    }
    if let Some(classification) = item.get_mut("classification") {
        blank::reason_nulls(classification, |key| match key {
            "risk_level" => not_carried("지분 공시 — 위험 등급"),
            _ => column_blank(key, SOURCE),
        });
    }
    blank::reason_nulls(item, |key| match key {
        "at" => match &row.filed_at {
            Some(text) => blank::unjudgeable(
                format!(
                    "접수 시각 {}",
                    utc_time(text)
                        .err()
                        .unwrap_or_else(|| "범위 밖".to_string())
                ),
                &format!("{SOURCE}.filed_at"),
                "시각 형식 오류",
            ),
            None => blank::not_applicable(
                "원천이 제출일만 줌(DART 는 시각 없음) — 접수 시각 없음, 날짜는 filed_date",
            ),
        },
        "seen_at" => not_carried("지분 공시 원장 — 처음 본 시각(정렬은 접수 시각·제출일)"),
        "importance" => blank::unjudgeable(
            format!("중요도 없음 — {}", row.importance_basis),
            &format!("{SOURCE}.importance"),
            "등급 없음",
        ),
        "ai_note" => blank::not_applicable("AI 메모는 뉴스 제목에만 붙음 — 지분 공시는 사실 행"),
        "provider_text" => not_carried("지분 공시 — 공급자 요약문(사실 행만)"),
        "reaction" => blank::not_applicable(
            "지분 공시 — 시장 반응 판정 대상 아님(반응 판정은 인물 원문의 통화정책·연준 분류만)",
        ),
        _ => column_blank(key, SOURCE),
    });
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
    let mut item = json!({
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
    reason_ownership_row(&mut item, row);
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
                    "{today} 체결 원장 파티션 없음, 원장 디렉터리 판독 불가 — 체결 수를 세지 못함: {error}"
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

/// Why `today_fill_count` is blank ([`fills`]): today's partition is unreadable, or it is absent
/// and the ledger directory cannot be listed (its absence is then not known).
fn fills_blank(
    outcome: &Outcome<TradeEvents>,
    last_partition: &Result<Option<String>, String>,
    ledger: &str,
) -> Value {
    match (outcome, last_partition) {
        (Outcome::Unreadable(reason), _) => blank::error(
            "오늘 체결 원장 파티션을 읽지 못함 — 체결 수를 세지 않음",
            ledger,
            reason,
            None,
        ),
        (_, Err(error)) => blank::error(
            "체결 원장 디렉터리를 읽지 못함 — 오늘 파티션이 있는지 확인하지 못해 체결 수를 세지 않음",
            ledger,
            error,
            None,
        ),
        _ => column_blank("today_fill_count", ledger),
    }
}

/// `ui.automation.v1` summary — per market: holdings, waiting entries, lane
/// counts and today's fills, and what `as_of` is (`as_of_basis`: KR
/// `EXPORT_CUTOFF` — the export's cutoff; US `FILE_MTIME` — the book has no
/// write time of its own). Mode, runner and entry pause are `ui.safety.v1`'s.
/// The KR holdings, waiting entries and lanes are `null`: their producer (the
/// Python runner's `positions`/`auto` export) is retired.
pub fn automation(view: &View<'_>) -> ModelOutput {
    let importer = view.importer();
    let s = &importer.sources;
    let now = view.ctx.now_us;
    let today = view.today_kst.as_deref();

    let mut kr_reasons = Reasons::default();
    // The KR holdings and lanes were the retired Python runner's (frozen
    // `positions`/`auto`, `desk_projection::FROZEN`): `null` with the
    // sections' reasons, never the seed's counts. The runner's own summary is
    // `ui.runtime_auto.v1`.
    for name in ["positions", "auto"] {
        let (_, state) = view.state(name);
        kr_reasons.text(state.get("blank_reason"));
    }
    let kr_fills = fills(
        &s.kr_trade_events.outcome,
        today,
        &importer.kr_last_partition,
        &mut kr_reasons,
    );
    let kr_as_of = view.ctx.freshness.generated_at_us.and_then(rfc3339_micros);
    let mut kr = json!({
        "trading_date": market_trading_date("KR", now),
        "holding_count": null,
        "waiting_count": null,
        "lane_counts": null,
        "lane_status": null,
        "today_fill_count": kr_fills,
        "fill_partition_date": today,
        "as_of_basis": kr_as_of.as_ref().map(|_| "EXPORT_CUTOFF"),
        "as_of": kr_as_of,
        "blank_reason": kr_reasons.value(),
    });
    blank::reason_nulls(&mut kr, |key| match key {
        "holding_count" | "waiting_count" | "lane_counts" | "lane_status" => blank::not_applicable(
            "구 Python 러너 자동매매 요약 생산자 퇴역 — 국장 보유·대기·레인은 자동매매 페이지(ui.runtime_auto.v1)",
        ),
        "today_fill_count" => fills_blank(
            &s.kr_trade_events.outcome,
            &importer.kr_last_partition,
            SourceId::KrTradeEvents.rel_path(),
        ),
        "as_of" | "as_of_basis" => view.no_export_time(),
        "trading_date" | "fill_partition_date" => clock_date_blank(),
        _ => column_blank(key, "ui.automation.v1 KR"),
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
                let mut lane = json!({"status": "SUPPORTED", "missing_capability": null});
                blank::reason_nulls(&mut lane, |_| {
                    blank::not_applicable("지원 레인(SUPPORTED) — 빠진 기능 없음")
                });
                (band.clone(), lane)
            })
            .collect::<Map<String, Value>>()
    });
    let mut us = json!({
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
    // `us_shadow_book.json`: absent (the US runner has not written it) or unreadable — no
    // holdings, waits, lanes or file time; read without an mtime — no time.
    let no_book = || match &s.us_book.outcome {
        Outcome::Unreadable(reason) => blank::error(
            "미장 shadow 장부를 읽지 못함",
            SourceId::UsShadowBook.rel_path(),
            reason,
            None,
        ),
        _ => blank::not_ready(
            "미장 shadow 장부 없음(us_shadow_book.json) — 미장 러너가 아직 쓰지 않음",
            None,
            None,
            "",
        ),
    };
    blank::reason_nulls(&mut us, |key| match key {
        "today_fill_count" => fills_blank(
            &s.us_trade_events.outcome,
            &importer.us_last_partition,
            SourceId::UsTradeEvents.rel_path(),
        ),
        "trading_date" | "fill_partition_date" => clock_date_blank(),
        _ if book.is_none() => no_book(),
        "as_of" | "as_of_basis" => blank::unjudgeable(
            "장부 파일의 수정 시각(mtime)을 읽지 못함 — 장부 자체에는 쓴 시각이 없음",
            SourceId::UsShadowBook.rel_path(),
            "시각 없음",
        ),
        _ => column_blank(key, SourceId::UsShadowBook.rel_path()),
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

/// `ui.candidate_row.v1` — `limit` = `Some(5)` for `view=top5`, `None` for
/// `view=full`: each market's `runner` block, the runner's own open
/// candidates, joined by the materializer
/// ([`super::discover::apply_runner_candidates`]). The retired Python display
/// scans (KR 2026-10-03 seed, US STR-25 S4) are no source (③, lead 6e
/// 2026-10-14).
pub fn candidates(view: &View<'_>, limit: Option<usize>) -> ModelOutput {
    ModelOutput {
        data: json!({
            "view": if limit.is_some() { "top5" } else { "full" },
            "markets": {"KR": {}, "US": {}},
        }),
        files: symbol_files(view.importer()),
        volatile: &[],
    }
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
                    let mut row =
                        json!({"session_date": date, "non_trading": flag, "kinds": kinds});
                    // The export marks the trading status of its last 30 brief dates only.
                    blank::reason_nulls(&mut row, |key| match (key, &non_trading) {
                        ("non_trading", None) => blank::unjudgeable(
                            "휴장일 표식 원천(export market_briefs.non_trading_dates) 없음",
                            "표면 export market_briefs.non_trading_dates",
                            "값 없음",
                        ),
                        ("non_trading", Some(_)) => blank::unjudgeable(
                            format!(
                                "{date} 는 export 의 최근 30개 브리핑 날짜(available_dates) 밖 — 휴장 여부 표식 없음"
                            ),
                            "표면 export market_briefs.available_dates",
                            "목록 밖",
                        ),
                        _ => column_blank(key, "ui.session_report_index.v1 dates[]"),
                    });
                    row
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
            let mut block = json!({"available": null, "kst_date": null, "blank_reason": reason});
            // No interpretation brief, no text in it, or no `kst_date` to compare ([`ai_date`]).
            blank::reason_nulls(&mut block, |_| {
                blank::unjudgeable(
                    reason.clone(),
                    "표면 export interpretation kst_date",
                    "날짜 없음",
                )
            });
            block
        }
    }
}

/// Why a cell of a session report body (`reports::read_body`, the `market_brief.v1` the store
/// holds) is blank: a brief that continues or supersedes no earlier one names none; a fact whose
/// value is not a list has no element count; a fact the store wrote without a value.
fn reason_report_body(body: &mut Value) {
    const BRIEF: &str = "market_brief.v1";
    if let Some(sections) = body.get_mut("sections").and_then(Value::as_array_mut) {
        for section in sections {
            if let Some(facts) = section.get_mut("facts").and_then(Value::as_array_mut) {
                for fact in facts {
                    blank::reason_nulls(fact, |key| match key {
                        "total_count" => {
                            blank::not_applicable("값이 목록이 아닌 사실 — 원소 수 없음")
                        }
                        "value" => blank::unjudgeable(
                            "브리핑 원장이 이 사실의 값을 비워 둠(null)",
                            &format!("{BRIEF} sections[].facts[].value"),
                            "값 없음",
                        ),
                        _ => column_blank(key, &format!("{BRIEF} sections[].facts[]")),
                    });
                }
            }
            blank::reason_nulls(section, |key| {
                column_blank(key, &format!("{BRIEF} sections[]"))
            });
        }
    }
    blank::reason_nulls(body, |key| match key {
        "previous_brief_id" => blank::not_applicable(
            "브리핑 원장에 앞 브리핑(previous_brief_id) 기록 없음 — 이어지는 앞 브리핑 없음",
        ),
        "supersedes_brief_id" => blank::not_applicable(
            "브리핑 원장에 대체한 브리핑(supersedes_brief_id) 기록 없음 — 대체 대상 없음",
        ),
        _ => column_blank(key, BRIEF),
    });
}

/// `ui.session_report.v1` of one brief: the capped body with its `ai` block,
/// or `null` and the reason the body is refused (a defect only the body
/// shows). `Err` is a read that failed — contention, a vanished file — which
/// is not a verdict on the brief: answered as temporary, never kept.
pub fn report_body(entry: &ReportEntry, ai: &AiDate) -> Result<(Value, Vec<SourceFile>), String> {
    match reports::read_body(&entry.path, &entry.head) {
        Ok(mut body) => {
            reason_report_body(&mut body);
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::atlas_sectors;

    /// A US sector-ETF row names its atlas sector from the declared mapping (the repository's own
    /// config file); a fund the mapping does not name and a root without the file are `null` with
    /// the reason — the desk never maps ETF to sector itself (plan/UI.md §26.5).
    #[test]
    fn us_sector_etf_rows_name_their_atlas_sector_from_the_declared_mapping() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut live = json!({"rows": [{"symbol": "XLK"}, {"symbol": "ZZZQ"}]});
        let mut daily = json!({"rows": null});
        let _ = atlas_sectors(&root, [&mut live, &mut daily]);
        assert_eq!(live["rows"][0]["atlas_sector"], "TECH", "{live}");
        assert!(live["rows"][1]["atlas_sector"].is_null());
        assert_eq!(
            live["rows"][1]["atlas_sector_blank_reason"]["code"],
            "NOT_APPLICABLE"
        );

        let bare = std::env::temp_dir().join(format!("brief-atlas-{}", std::process::id()));
        let mut rows = json!({"rows": [{"symbol": "XLK"}]});
        let mut none = json!({});
        let file = atlas_sectors(&bare, [&mut rows, &mut none]);
        assert!(rows["rows"][0]["atlas_sector"].is_null());
        assert_eq!(
            rows["rows"][0]["atlas_sector_blank_reason"]["code"],
            "UNJUDGEABLE"
        );
        assert_eq!(file.name, "atlas_taxonomy");
    }
}
