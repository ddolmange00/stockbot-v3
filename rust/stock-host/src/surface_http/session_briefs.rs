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

use super::blank;
use super::envelope::SourceFile;
use super::filecache::CachedFile;
use super::models::ModelOutput;
use crate::legacy_import::py::{fromisoformat_utc, kst_text_or_raw, rfc3339_micros};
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
                let reason = "세션 브리핑 저장소를 아직 읽지 않음";
                let why = blank::not_ready(format!("{reason} — 첫 갱신 전"), None, None, "");
                markets.insert(market.into(), empty_market(market, reason, &why));
                continue;
            };
            let day = match &read.session {
                Err(reason) => {
                    files.push(dir_file(
                        market,
                        SourceStatus::Unreadable,
                        Some(reason.clone()),
                    ));
                    let why = blank::error(
                        "세션 브리핑 저장소 목록을 읽지 못함",
                        &format!("{DIR}/{market}"),
                        reason,
                        None,
                    );
                    markets.insert(market.into(), empty_market(market, reason, &why));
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
                    let why = blank::not_ready(reason.clone(), None, None, "");
                    markets.insert(market.into(), empty_market(market, &reason, &why));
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
                        "brief_blank_reason": blank::error(
                            "이 단계 폴더 목록을 읽지 못함",
                            &format!("{DIR}/{market}/{day}/{phase}"),
                            reason,
                            None,
                        ),
                    }),
                    (None, None) => json!({
                        "status": SourceStatus::Missing.code(), "brief": null,
                        "blank_reason": MISSING_PHASE,
                        "brief_blank_reason": missing_phase(),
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
            let mut block = json!({
                "market": market,
                "session_date": day,
                "default_phase": default_phase,
                "phases": phases,
                "blank_reason": blank,
            });
            blank::reason_nulls(&mut block, |_| {
                blank::unjudgeable(
                    format!("{day} 세션에 읽을 수 있는 브리핑 없음 — 기본 단계를 고를 수 없음"),
                    "session_briefs 단계 파일",
                    "읽을 수 있는 브리핑 0건",
                )
            });
            markets.insert(market.into(), block);
        }
        (json!({ "markets": markets }), files)
    }
}

/// Why a phase has no brief: `scripts/ops/data_jobs/market_brief.py` has not written one for
/// the session yet.
fn missing_phase() -> Value {
    blank::not_ready(MISSING_PHASE, None, None, "")
}

/// A market with no session to show: `reason` is the row's sentence, `why` the reason of every
/// blank cell (the store not read yet, its listing failed, or no brief produced).
fn empty_market(market: &str, reason: &str, why: &Value) -> Value {
    let phases: Map<String, Value> = PHASES
        .iter()
        .map(|phase| {
            (
                (*phase).to_string(),
                json!({
                    "status": SourceStatus::Missing.code(), "brief": null, "blank_reason": reason,
                    "brief_blank_reason": why,
                }),
            )
        })
        .collect();
    json!({
        "market": market, "session_date": null, "default_phase": null,
        "phases": phases, "blank_reason": reason,
        "session_date_blank_reason": why, "default_phase_blank_reason": why,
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
                json!({
                    "status": "MISSING", "brief": null, "blank_reason": MISSING_PHASE,
                    "brief_blank_reason": missing_phase(),
                }),
                source,
            );
        }
        Outcome::Unreadable(reason) => {
            let why = blank::error("브리핑 파일을 읽지 못함", &source.path, reason, None);
            return (
                json!({
                    "status": "UNREADABLE", "brief": null, "blank_reason": reason,
                    "brief_blank_reason": why,
                }),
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
            let why = blank::error(
                "브리핑 문서가 session_brief.v1 계약을 어김 — 싣지 않음",
                &source.path,
                &reason,
                None,
            );
            let source = SourceFile {
                status: SourceStatus::Unreadable,
                blank_reason: Some(reason.clone()),
                ..source
            };
            (
                json!({
                    "status": "UNREADABLE", "brief": null, "blank_reason": reason,
                    "brief_blank_reason": why,
                }),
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

// ── SB-52: why a brief's cell is blank ───────────────────────────────────────
//
// Read from the producer's own document (`stockbot.analysis.session_brief`,
// `session_brief_inputs`): what its status says about the explanation, what an input read
// says about its source time and gap, what a fact's value says about its unit.

/// A field of `source` the producer's contract always writes, found blank — names the document
/// and the field.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// An instant the producer wrote that RFC 3339 cannot hold.
fn out_of_range(source: &str) -> Value {
    blank::unjudgeable(
        "생산자 시각이 RFC 3339 로 쓸 수 있는 범위 밖",
        source,
        "범위 밖",
    )
}

/// Why `as_of` / `as_of_date` of one row ([`as_of_pair`]) is blank: a producer date has no
/// instant and an instant no date-only value; a time without a zone, one that does not parse or
/// a value that is no string is neither; `absent()` = why the producer stated no time at all.
fn as_of_blank(key: &str, raw: Option<&Value>, what: &str, absent: &dyn Fn() -> Value) -> Value {
    let field = format!("{what}.as_of");
    let Some(value) = text(raw) else {
        return match raw {
            Some(other) if !other.is_null() && !other.is_string() => blank::unjudgeable(
                format!("생산자 as_of 가 시각 문자열이 아님({other})"),
                &field,
                "형식 오류",
            ),
            _ => absent(),
        };
    };
    if is_date(value) {
        return blank::not_applicable(
            "생산자가 날짜만 줌(일 단위 값) — 시각 칸 없음, 날짜는 as_of_date",
        );
    }
    match instant(raw) {
        Ok(Some(at)) if key == "as_of_date" && rfc3339_micros(at).is_some() => {
            blank::not_applicable("생산자가 시각을 줌 — as_of_date 는 날짜만 있는 값용")
        }
        Ok(Some(_)) => out_of_range(&field),
        Err(why) => blank::unjudgeable(
            format!("생산자 as_of 를 시각·날짜로 쓰지 못함 — {why}"),
            &field,
            "형식 오류",
        ),
        Ok(None) => absent(),
    }
}

/// Why a fact has no `unit` (`session_brief_inputs.Fact.unit`): a title, a name, a code, a list
/// or a yes/no is no quantity; a number or a per-item value (an economic calendar row) whose
/// source row states no unit has none either.
fn unit_blank(value: Option<&Value>) -> Value {
    match value {
        Some(Value::String(_)) => {
            blank::not_applicable("값이 글(제목·이름·종목 코드)인 사실 — 단위가 붙지 않음")
        }
        Some(Value::Array(_)) => blank::not_applicable("값이 목록인 사실 — 단위가 붙지 않음"),
        Some(Value::Bool(_)) => blank::not_applicable("값이 참·거짓인 사실 — 단위가 붙지 않음"),
        None | Some(Value::Null) => blank::not_applicable("값이 비어 있는 사실 — 단위가 붙지 않음"),
        Some(Value::Object(_)) => blank::unjudgeable(
            "항목별 값(경제지표 일정 등)인 사실 — 원천 행에 단위가 없어 생산자가 싣지 않음",
            "session_brief.v1 facts[].unit",
            "단위 없음",
        ),
        Some(Value::Number(_)) => blank::unjudgeable(
            "수치 사실인데 생산자가 단위를 싣지 않음",
            "session_brief.v1 facts[].unit",
            "단위 없음",
        ),
    }
}

/// Why the explanation slots (`headline`, `next_watch`, `caveats`, `ai`) are blank when the
/// producer wrote no explanation: the local LLM failed (`LLM_UNAVAILABLE`, its `status_reason`,
/// at the brief's `generated_at`) or there was no fact to explain (`NO_FACTS`).
fn no_explanation(status: &str, status_reason: Option<&str>, at: Option<&str>) -> Value {
    match status {
        "LLM_UNAVAILABLE" => blank::error(
            "AI 해설을 만들지 못함(LLM_UNAVAILABLE) — 사실·공백만 실림",
            "로컬 LLM(session_brief 생산자)",
            status_reason.unwrap_or("생산자가 status_reason 을 비워 둠"),
            at,
        ),
        "NO_FACTS" => blank::unjudgeable(
            "이 단계에 쓸 사실이 없어 AI 해설을 만들지 않음(NO_FACTS)",
            "session_brief.v1 facts",
            "사실 0건",
        ),
        _ => blank::unjudgeable(
            format!("{status} 브리핑에 explanation 블록 없음"),
            "session_brief.v1 explanation",
            "블록 없음",
        ),
    }
}

/// Why each blank cell of one `inputs[]` / `gaps[]` row is blank (`InputRead.summary`, the
/// `collect` gap rows): a read that failed (`MISSING`/`UNREADABLE`) or was left out (`STALE`)
/// has no source time, and an `OK` read has no gap to state.
fn reason_input_row(out: &mut Value, row: &Map<String, Value>, what: &str) {
    let status = text(row.get("status")).unwrap_or("상태 칸 없음");
    let source = text(row.get("source")).map_or_else(
        || {
            format!(
                "session_brief 입력 {}",
                text(row.get("input")).unwrap_or("이름 칸 없음")
            )
        },
        str::to_string,
    );
    let why = text(row.get("reason")).unwrap_or(status);
    let no_time = || match status {
        "MISSING" | "UNREADABLE" => blank::unjudgeable(
            format!("입력 원천을 읽지 못함({status}) — 원천 시각 없음"),
            &source,
            why,
        ),
        "STALE" => blank::unjudgeable(
            "이 단계에 쓰지 않은 입력(STALE) — 생산자가 원천 시각을 싣지 않음",
            &source,
            why,
        ),
        _ => blank::unjudgeable(
            "생산자가 이 입력의 원천 시각(as_of)을 싣지 않음",
            &source,
            "시각 없음",
        ),
    };
    let field = format!("session_brief.v1 {what}[]");
    blank::reason_nulls(out, |key| match key {
        "as_of" | "as_of_date" => as_of_blank(key, row.get("as_of"), &field, &no_time),
        "reason" if status == "OK" => {
            blank::not_applicable("입력이 이 단계에 온전히 쓰임(OK) — 공백·부분 사유 없음")
        }
        "reason" => blank::unjudgeable(
            format!("생산자가 {status} 입력의 사유를 싣지 않음"),
            &format!("{field}.reason"),
            "사유 없음",
        ),
        _ => column_blank(key, &field),
    });
}

fn fact_view(fact: &Map<String, Value>) -> Value {
    let (as_of, as_of_date) = as_of_pair(fact.get("as_of"));
    let mut view = json!({
        "fact_id": fact.get("fact_id"),
        "input": fact.get("input"),
        "label": fact.get("label"),
        "value": fact.get("value"),
        "unit": fact.get("unit"),
        "basis": fact.get("basis"),
        "as_of": as_of,
        "as_of_date": as_of_date,
        "source": fact.get("source"),
    });
    let no_time = || {
        blank::unjudgeable(
            "생산자가 이 사실에 기준 시각(as_of)을 싣지 않음",
            "session_brief.v1 facts[].as_of",
            "시각 없음",
        )
    };
    blank::reason_nulls(&mut view, |key| match key {
        "as_of" | "as_of_date" => {
            as_of_blank(key, fact.get("as_of"), "session_brief.v1 facts[]", &no_time)
        }
        "unit" => unit_blank(fact.get("value")),
        _ => column_blank(key, "session_brief.v1 facts[]"),
    });
    view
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
    let mut out = Value::Object(out);
    // `validate_explanation` labels every section with its input's own label.
    blank::reason_nulls(&mut out, |key| {
        column_blank(key, &format!("session_brief.v1 explanation.{what}"))
    });
    Ok(out)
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
                let mut out = Value::Object(out);
                reason_input_row(&mut out, row, key);
                out
            })
            .collect()
    };
    let ai = match doc.get("ai").and_then(Value::as_object) {
        None => Value::Null,
        Some(ai) => {
            let mut block = json!({
                "model": ai.get("model"),
                "prompt_revision": ai.get("prompt_revision"),
                "generated_at": instant(ai.get("generated_at")).ok().flatten().and_then(rfc3339_micros),
            });
            blank::reason_nulls(&mut block, |key| match key {
                "generated_at" => match instant(ai.get("generated_at")) {
                    Err(why) => blank::unjudgeable(
                        format!("ai.generated_at 을 시각으로 쓰지 못함 — {why}"),
                        "session_brief.v1 ai.generated_at",
                        "형식 오류",
                    ),
                    Ok(Some(_)) => out_of_range("session_brief.v1 ai.generated_at"),
                    Ok(None) => column_blank(key, "session_brief.v1 ai"),
                },
                _ => column_blank(key, "session_brief.v1 ai"),
            });
            block
        }
    };
    let inputs = rows("inputs");
    let header = header(clock, &inputs, day, generated_at);
    let stale = now_us >= valid_until;
    let stale_reason = stale.then(|| {
        format!(
            "다음 단계 시작({}) 지남 — 이 브리핑은 그 전 단계 기준",
            kst_text_or_raw(valid_until)
        )
    });
    let explained = explanation.is_some();
    let mut out = json!({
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
    });
    let generated = rfc3339_micros(generated_at);
    let status_reason = text(doc.get("status_reason"));
    blank::reason_nulls(&mut out, |key| match key {
        "headline" | "next_watch" | "caveats" | "ai" if !explained => {
            no_explanation(status, status_reason, generated.as_deref())
        }
        "next_watch" => {
            blank::not_applicable("AI 해설이 다음 확인 항목을 쓰지 않음(next_watch.text 비어 있음)")
        }
        "caveats" => blank::not_applicable("AI 해설에 유의 사항(caveats) 없음"),
        "ai" => blank::unjudgeable(
            "해설은 있으나 생산자 문서에 ai 블록 없음",
            "session_brief.v1 ai",
            "블록 없음",
        ),
        // `_previous_phase_brief`: the session's earlier phases, then the last session's close.
        "supersedes" => blank::not_applicable(
            "앞선 브리핑 없음 — 같은 세션의 앞 단계·직전 세션 장마감 브리핑을 생산자가 찾지 못함",
        ),
        "generated_at" | "valid_until" => out_of_range(&format!("session_brief.v1 {key}")),
        _ => column_blank(key, "session_brief.v1"),
    });
    Ok(out)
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
    let ok_inputs = inputs
        .iter()
        .filter(|row| row.get("status").and_then(Value::as_str) == Some("OK"))
        .count();
    let mut out = json!({
        "session_date": day,
        "calendar": clock.and_then(|c| c.get("calendar")),
        "timezone": clock.and_then(|c| c.get("timezone")),
        "generated_at": rfc3339_micros(generated_at),
        "inputs_as_of": inputs_as_of.and_then(rfc3339_micros),
        "stale_input_count": stale.len(),
        "stale_inputs": stale,
        "absent_input_count": absent.len(),
        "absent_inputs": absent,
    });
    blank::reason_nulls(&mut out, |key| match key {
        "calendar" | "timezone" => column_blank(key, "session_brief.v1 clock"),
        "inputs_as_of" if ok_inputs == 0 => blank::unjudgeable(
            "이 단계에 온전히 쓰인(OK) 입력이 없음 — 입력 기준 시각 없음",
            "session_brief.v1 inputs[]",
            "OK 입력 0건",
        ),
        "inputs_as_of" if inputs_as_of.is_some() => out_of_range("session_brief.v1 inputs[].as_of"),
        "inputs_as_of" => blank::unjudgeable(
            format!("OK 입력 {ok_inputs}건 모두 기준 시각(as_of)이 없음"),
            "session_brief.v1 inputs[].as_of",
            "시각 없음",
        ),
        "generated_at" => out_of_range("session_brief.v1 generated_at"),
        _ => column_blank(key, "session_brief.v1 header"),
    });
    out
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
