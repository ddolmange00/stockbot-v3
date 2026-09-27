//! `ui.briefing.v1` `session_briefs` — the market-specific session briefs
//! (`plan/UI.md` §15, contract note 2026-09-27): one brief per market tab
//! (`ALL` 통합 · `KR` 국장 · `US` 미장) and phase (`PRE` 장전 · `INTRADAY` 장중 ·
//! `CLOSE` 장마감), produced by `scripts/ops/data_jobs/market_brief.py`
//! (`stockbot.analysis.session_brief`, `session_brief.v1`).
//!
//! * **Source.** `data/state/session_briefs/<MARKET>/<session_date>/<PHASE>/
//!   <sequence:04d>_<brief_id>.json` — append-only; the newest session
//!   directory of a market and, in it, each phase's highest sequence are read.
//!   Files are re-read only when their `(length, mtime)` changed
//!   ([`CachedFile`]) and never held open while parsed.
//! * **One response, three markets** (§15 "[통합·국장·미장]은 한 응답에"):
//!   the desk picks the tab's block; nothing is re-requested.
//! * **Default phase** = the latest phase present in that session (장마감 >
//!   장중 > 장전). The other phases stay selectable.
//! * **Staleness is the producer's rule.** A brief carries `valid_until` — the
//!   start of the next phase (장전 → the open, 장중 → the close, 장마감 → the
//!   next 장전). At or after it the brief is `stale` with the reason; the desk
//!   shows the stale chip and never presents it as current.
//! * **Cited facts are joined here.** Each paragraph's `fact_ids` are replaced
//!   by the facts themselves (label, value, unit, as-of, basis) so the desk
//!   shows provenance without computing anything; a cited id that is not in
//!   the brief's facts breaks the contract: the phase reads `UNREADABLE`.
//! * **No template text.** An explanation that is absent stays `null` with the
//!   producer's reason (`status_reason`) and the input gaps.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::envelope::SourceFile;
use super::filecache::CachedFile;
use super::models::ModelOutput;
use crate::legacy_import::py::{fromisoformat_utc, kst_text, rfc3339_micros};
use crate::legacy_import::{Outcome, SourceStatus, parse_json};

/// The store's root, repository-relative.
pub const DIR: &str = "data/state/session_briefs";
/// `source.files[].name`.
pub const SOURCE_NAME: &str = "session_briefs";
/// `session_brief.v1`.
pub const SCHEMA: &str = "session_brief.v1";
/// Market tabs, in the order the desk lists them.
pub const MARKETS: [&str; 3] = ["ALL", "KR", "US"];
/// Phases in session order.
pub const PHASES: [&str; 3] = ["PRE", "INTRADAY", "CLOSE"];

const MISSING_PHASE: &str = "이 단계 브리핑 없음 — 생산 전";

/// The newest session of one market and each phase's newest brief file.
#[derive(Debug)]
struct MarketFiles {
    /// `YYYY-MM-DD` of the newest session directory, or why there is none.
    session: Result<Option<String>, String>,
    /// Phase → the newest brief file of that session (absent = none yet).
    phases: BTreeMap<&'static str, CachedFile<Value>>,
    /// Phase → why its directory could not be listed.
    listing: BTreeMap<&'static str, String>,
}

/// The reader: re-lists the store every tick and re-reads changed files.
#[derive(Debug)]
pub struct SessionBriefs {
    root: PathBuf,
    markets: BTreeMap<&'static str, MarketFiles>,
}

fn is_date_dir(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        })
}

/// `NNNN_sb_<24 hex>.json` → `NNNN`.
fn brief_sequence(name: &str) -> Option<u32> {
    let stem = name.strip_suffix(".json")?;
    let (sequence, id) = stem.split_once('_')?;
    let hex = id.strip_prefix("sb_")?;
    (sequence.len() == 4
        && sequence.bytes().all(|b| b.is_ascii_digit())
        && hex.len() == 24
        && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    .then(|| sequence.parse().ok())
    .flatten()
}

/// Names in `dir` passing `keep`; `Ok(None)` when the directory is absent.
fn list(dir: &Path, keep: impl Fn(&str) -> bool) -> Result<Option<Vec<String>>, String> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("목록을 읽을 수 없음 — {error}")),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|error| format!("목록을 읽을 수 없음 — {error}"))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if keep(&name) {
            names.push(name);
        }
    }
    names.sort();
    Ok(Some(names))
}

impl SessionBriefs {
    /// A reader over the repository `root`. Nothing is read until [`SessionBriefs::refresh`].
    pub fn new(root: &Path) -> SessionBriefs {
        SessionBriefs {
            root: root.to_path_buf(),
            markets: BTreeMap::new(),
        }
    }

    /// A reader that has read the store once (tests, request-time use).
    pub fn read(root: &Path) -> SessionBriefs {
        let mut briefs = SessionBriefs::new(root);
        briefs.refresh();
        briefs
    }

    /// Re-lists the store and re-reads the newest file of every phase that changed.
    pub fn refresh(&mut self) {
        for market in MARKETS {
            let market_rel = format!("{DIR}/{market}");
            let session = list(&self.root.join(&market_rel), is_date_dir)
                .map(|names| names.and_then(|names| names.last().cloned()));
            let files = self.markets.entry(market).or_insert_with(|| MarketFiles {
                session: Ok(None),
                phases: BTreeMap::new(),
                listing: BTreeMap::new(),
            });
            files.listing.clear();
            let Ok(Some(day)) = &session else {
                files.phases.clear();
                files.session = session;
                continue;
            };
            for phase in PHASES {
                let phase_rel = format!("{market_rel}/{day}/{phase}");
                let newest = match list(&self.root.join(&phase_rel), |name| {
                    brief_sequence(name).is_some()
                }) {
                    Ok(names) => names.and_then(|names| {
                        names.into_iter().max_by_key(|name| brief_sequence(name))
                    }),
                    Err(reason) => {
                        files.listing.insert(phase, reason);
                        files.phases.remove(phase);
                        continue;
                    }
                };
                match newest {
                    None => {
                        files.phases.remove(phase);
                    }
                    Some(name) => {
                        let rel = format!("{phase_rel}/{name}");
                        let file = files
                            .phases
                            .entry(phase)
                            .or_insert_with(|| CachedFile::new(&self.root, &rel));
                        file.retarget(&self.root, &rel);
                        file.poll(parse_json);
                    }
                }
            }
            files.session = session;
        }
    }

    /// The `session_briefs` block at `now_us` and the files it read.
    pub fn project(&self, now_us: i64) -> (Value, Vec<SourceFile>) {
        let mut markets = Map::new();
        let mut files = Vec::new();
        for market in MARKETS {
            let Some(read) = self.markets.get(market) else {
                markets.insert(
                    market.into(),
                    empty_market(market, "세션 브리핑 저장소를 아직 읽지 않음"),
                );
                continue;
            };
            let day = match &read.session {
                Err(reason) => {
                    files.push(dir_file(
                        market,
                        SourceStatus::Unreadable,
                        Some(reason.clone()),
                    ));
                    markets.insert(market.into(), empty_market(market, reason));
                    continue;
                }
                Ok(None) => {
                    let reason = format!(
                        "세션 브리핑 없음({DIR}/{market} — 생산 전: scripts/ops/data_jobs/market_brief.py)"
                    );
                    files.push(dir_file(
                        market,
                        SourceStatus::Missing,
                        Some(reason.clone()),
                    ));
                    markets.insert(market.into(), empty_market(market, &reason));
                    continue;
                }
                Ok(Some(day)) => day.clone(),
            };
            let mut phases = Map::new();
            let mut default_phase = Value::Null;
            for phase in PHASES {
                let entry = match (read.listing.get(phase), read.phases.get(phase)) {
                    (Some(reason), _) => json!({
                        "status": SourceStatus::Unreadable.code(), "brief": null,
                        "blank_reason": reason,
                    }),
                    (None, None) => json!({
                        "status": SourceStatus::Missing.code(), "brief": null,
                        "blank_reason": MISSING_PHASE,
                    }),
                    (None, Some(file)) => {
                        let (entry, source) = phase_entry(file, market, phase, &day, now_us);
                        files.push(source);
                        entry
                    }
                };
                if entry.get("status").and_then(Value::as_str) == Some("OK") {
                    default_phase = json!(phase);
                }
                phases.insert(phase.into(), entry);
            }
            let blank = default_phase
                .is_null()
                .then(|| format!("{day} 세션의 읽을 수 있는 브리핑 없음"));
            markets.insert(
                market.into(),
                json!({
                    "market": market,
                    "session_date": day,
                    "default_phase": default_phase,
                    "phases": phases,
                    "blank_reason": blank,
                }),
            );
        }
        (json!({ "markets": markets }), files)
    }
}

fn empty_market(market: &str, reason: &str) -> Value {
    let phases: Map<String, Value> = PHASES
        .iter()
        .map(|phase| {
            (
                (*phase).to_string(),
                json!({"status": SourceStatus::Missing.code(), "brief": null, "blank_reason": reason}),
            )
        })
        .collect();
    json!({
        "market": market, "session_date": null, "default_phase": null,
        "phases": phases, "blank_reason": reason,
    })
}

fn dir_file(market: &str, status: SourceStatus, reason: Option<String>) -> SourceFile {
    SourceFile {
        name: SOURCE_NAME,
        path: format!("{DIR}/{market}"),
        mtime: None,
        status,
        blank_reason: reason,
    }
}

/// One phase's entry and its `source.files[]` line.
fn phase_entry(
    file: &CachedFile<Value>,
    market: &str,
    phase: &str,
    day: &str,
    now_us: i64,
) -> (Value, SourceFile) {
    let source = file.source_file(SOURCE_NAME, MISSING_PHASE);
    let doc = match &file.outcome {
        Outcome::Loaded(doc) => doc,
        Outcome::Missing => {
            return (
                json!({"status": "MISSING", "brief": null, "blank_reason": MISSING_PHASE}),
                source,
            );
        }
        Outcome::Unreadable(reason) => {
            return (
                json!({"status": "UNREADABLE", "brief": null, "blank_reason": reason}),
                source,
            );
        }
    };
    match brief(doc, market, phase, day, now_us) {
        Ok(brief) => (
            json!({"status": "OK", "brief": brief, "blank_reason": null}),
            source,
        ),
        Err(reason) => {
            let source = SourceFile {
                status: SourceStatus::Unreadable,
                blank_reason: Some(reason.clone()),
                ..source
            };
            (
                json!({"status": "UNREADABLE", "brief": null, "blank_reason": reason}),
                source,
            )
        }
    }
}

fn text(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// A producer instant → RFC 3339 UTC (µs); a date-only or naive value is not an instant.
fn instant(value: Option<&Value>) -> Result<Option<i64>, String> {
    match text(value) {
        None => Ok(None),
        Some(raw) => match fromisoformat_utc(raw.trim()) {
            Some((at, true)) => Ok(Some(at)),
            Some((_, false)) => Err(format!("시간대 없는 시각({raw})")),
            None => Err(format!("해석할 수 없는 시각({raw})")),
        },
    }
}

fn is_date(raw: &str) -> bool {
    is_date_dir(raw)
}

/// `as_of` (RFC 3339) and `as_of_date` (a date-only producer value) kept apart (§15).
fn as_of_pair(value: Option<&Value>) -> (Value, Value) {
    match text(value) {
        Some(raw) if is_date(raw) => (Value::Null, json!(raw)),
        _ => match instant(value) {
            Ok(Some(at)) => (json!(rfc3339_micros(at)), Value::Null),
            _ => (Value::Null, Value::Null),
        },
    }
}

fn fact_view(fact: &Map<String, Value>) -> Value {
    let (as_of, as_of_date) = as_of_pair(fact.get("as_of"));
    json!({
        "fact_id": fact.get("fact_id"),
        "input": fact.get("input"),
        "label": fact.get("label"),
        "value": fact.get("value"),
        "unit": fact.get("unit"),
        "basis": fact.get("basis"),
        "as_of": as_of,
        "as_of_date": as_of_date,
        "source": fact.get("source"),
    })
}

/// A paragraph with its cited facts joined.
fn paragraph(
    raw: Option<&Value>,
    facts: &BTreeMap<String, Value>,
    what: &str,
    required: bool,
) -> Result<Value, String> {
    let Some(block) = raw.and_then(Value::as_object) else {
        return if required {
            Err(format!("{what} 없음"))
        } else {
            Ok(Value::Null)
        };
    };
    let body = text(block.get("text"));
    if body.is_none() && !required {
        return Ok(Value::Null);
    }
    let body = body.ok_or_else(|| format!("{what}.text 없음"))?;
    let mut cited = Vec::new();
    for id in block
        .get("fact_ids")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let id = id
            .as_str()
            .ok_or_else(|| format!("{what}.fact_ids 에 문자열이 아닌 값"))?;
        cited.push(
            facts
                .get(id)
                .cloned()
                .ok_or_else(|| format!("{what} 가 사실 목록에 없는 {id} 를 인용"))?,
        );
    }
    let mut out = Map::new();
    if let Some(input) = block.get("input") {
        out.insert("input".into(), input.clone());
        out.insert(
            "label".into(),
            block.get("label").cloned().unwrap_or(Value::Null),
        );
    }
    out.insert("text".into(), json!(body));
    out.insert("facts".into(), Value::Array(cited));
    Ok(Value::Object(out))
}

/// The projection of one `session_brief.v1` document, or why it breaks the contract.
fn brief(doc: &Value, market: &str, phase: &str, day: &str, now_us: i64) -> Result<Value, String> {
    let doc = doc.as_object().ok_or("브리핑이 객체가 아님")?;
    if doc.get("schema_version").and_then(Value::as_str) != Some(SCHEMA) {
        return Err(format!("{SCHEMA} 문서가 아님"));
    }
    for (key, want) in [("market", market), ("phase", phase), ("session_date", day)] {
        if doc.get(key).and_then(Value::as_str) != Some(want) {
            return Err(format!("{key} 가 경로({want})와 다름"));
        }
    }
    let status = text(doc.get("status")).ok_or("status 없음")?;
    if !matches!(status, "PRODUCED" | "LLM_UNAVAILABLE" | "NO_FACTS") {
        return Err(format!("알 수 없는 status {status}"));
    }
    let clock = doc.get("clock").and_then(Value::as_object);
    let valid_until = instant(clock.and_then(|c| c.get("valid_until")))
        .map_err(|why| format!("clock.valid_until {why}"))?
        .ok_or("clock.valid_until 없음")?;
    let generated_at = instant(doc.get("generated_at"))
        .map_err(|why| format!("generated_at {why}"))?
        .ok_or("generated_at 없음")?;
    let mut facts = BTreeMap::new();
    for fact in doc
        .get("facts")
        .and_then(Value::as_array)
        .ok_or("facts 목록 없음")?
    {
        let fact = fact.as_object().ok_or("facts 에 객체가 아닌 값")?;
        let id = text(fact.get("fact_id")).ok_or("fact_id 없는 사실")?;
        facts.insert(id.to_string(), fact_view(fact));
    }
    let explanation = doc.get("explanation").and_then(Value::as_object);
    if status == "PRODUCED" && explanation.is_none() {
        return Err("PRODUCED 인데 explanation 없음".to_string());
    }
    let (headline, sections, next_watch, caveats) = match explanation {
        None => (Value::Null, Vec::new(), Value::Null, Value::Null),
        Some(exp) => {
            let mut sections = Vec::new();
            for (i, section) in exp
                .get("sections")
                .and_then(Value::as_array)
                .ok_or("explanation.sections 없음")?
                .iter()
                .enumerate()
            {
                sections.push(paragraph(
                    Some(section),
                    &facts,
                    &format!("sections[{i}]"),
                    true,
                )?);
            }
            (
                paragraph(exp.get("headline"), &facts, "headline", true)?,
                sections,
                paragraph(exp.get("next_watch"), &facts, "next_watch", false)?,
                text(exp.get("caveats")).map_or(Value::Null, |s| json!(s)),
            )
        }
    };
    let rows = |key: &str| -> Vec<Value> {
        doc.get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_object)
            .map(|row| {
                let (as_of, as_of_date) = as_of_pair(row.get("as_of"));
                let mut out = Map::new();
                for field in ["input", "label", "role", "status", "reason", "fact_count"] {
                    if let Some(value) = row.get(field) {
                        out.insert(field.into(), value.clone());
                    }
                }
                out.insert("as_of".into(), as_of);
                out.insert("as_of_date".into(), as_of_date);
                Value::Object(out)
            })
            .collect()
    };
    let ai = match doc.get("ai").and_then(Value::as_object) {
        None => Value::Null,
        Some(ai) => json!({
            "model": ai.get("model"),
            "prompt_revision": ai.get("prompt_revision"),
            "generated_at": instant(ai.get("generated_at")).ok().flatten().and_then(rfc3339_micros),
        }),
    };
    let inputs = rows("inputs");
    let header = header(clock, &inputs, day, generated_at);
    let stale = now_us >= valid_until;
    let stale_reason = stale.then(|| {
        format!(
            "다음 단계 시작({}) 지남 — 이 브리핑은 그 전 단계 기준",
            kst_text(valid_until).unwrap_or_else(|| "시각 미상".into())
        )
    });
    Ok(json!({
        "brief_id": doc.get("brief_id"),
        "sequence": doc.get("sequence"),
        "market": market,
        "phase": phase,
        "session_date": day,
        "status": status,
        "status_reason": doc.get("status_reason"),
        "generated_at": rfc3339_micros(generated_at),
        "valid_until": rfc3339_micros(valid_until),
        "stale": stale,
        "stale_reason": stale_reason,
        "headline": headline,
        "sections": sections,
        "next_watch": next_watch,
        "caveats": caveats,
        "header": header,
        "gaps": rows("gaps"),
        "inputs": inputs,
        "ai": ai,
        "supersedes": doc.get("supersedes").cloned().unwrap_or(Value::Null),
        "authority": doc.get("authority"),
    }))
}

/// The compact line beside the summary title (lead 2026-09-27: 세션 · 기준일 ·
/// 기준 · as-of · "기준일보다 이전 원천 N" inline): the session and its
/// exchange clock, the newest input instant the brief read, and the inputs
/// the producer judged too old for the phase (`STALE`) or absent
/// (`MISSING`/`UNREADABLE`/`EMPTY`) — counted from the brief's own `inputs`.
fn header(
    clock: Option<&Map<String, Value>>,
    inputs: &[Value],
    day: &str,
    generated_at: i64,
) -> Value {
    let named = |statuses: &[&str]| -> Vec<Value> {
        inputs
            .iter()
            .filter(|row| {
                row.get("status")
                    .and_then(Value::as_str)
                    .is_some_and(|status| statuses.contains(&status))
            })
            .map(|row| {
                row.get("label")
                    .or_else(|| row.get("input"))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect()
    };
    let stale = named(&["STALE"]);
    let absent = named(&["MISSING", "UNREADABLE", "EMPTY"]);
    let inputs_as_of = inputs
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("OK"))
        .filter_map(|row| row.get("as_of").and_then(Value::as_str))
        .filter_map(|at| fromisoformat_utc(at).map(|(us, _)| us))
        .max();
    json!({
        "session_date": day,
        "calendar": clock.and_then(|c| c.get("calendar")),
        "timezone": clock.and_then(|c| c.get("timezone")),
        "generated_at": rfc3339_micros(generated_at),
        "inputs_as_of": inputs_as_of.and_then(rfc3339_micros),
        "stale_input_count": stale.len(),
        "stale_inputs": stale,
        "absent_input_count": absent.len(),
        "absent_inputs": absent,
    })
}

/// Adds `session_briefs` to a built `ui.briefing.v1` output (the materializer
/// and the goldens call the same function).
pub fn apply(briefing: &mut ModelOutput, briefs: &SessionBriefs, now_us: i64) {
    let (block, files) = briefs.project(now_us);
    if let Value::Object(data) = &mut briefing.data {
        data.insert("session_briefs".into(), block);
    }
    briefing.files.extend(files);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_file_names_are_strict() {
        assert_eq!(
            brief_sequence("0003_sb_0123456789abcdef01234567.json"),
            Some(3)
        );
        assert_eq!(
            brief_sequence("0003_sb_0123456789ABCDEF01234567.json"),
            None
        );
        assert_eq!(brief_sequence("3_sb_0123456789abcdef01234567.json"), None);
        assert_eq!(
            brief_sequence("0003_sb_0123456789abcdef01234567.json.tmp"),
            None
        );
        assert!(is_date_dir("2026-09-28"));
        assert!(!is_date_dir("20260928"));
    }
}
