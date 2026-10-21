//! The calendar's list filter (`plan/impl/DESK-1018.md` §3.6 이벤트 캘린더, C9 list membership
//! join): `GET /api/v1/calendar?lists=HELD[,INTEREST…]` answers `ui.calendar.v1` with only the
//! instrument rows of the named lists — the screen never decides who is in a list.
//!
//! # Where membership is decided
//!
//! When the importer builds `ui.calendar.v1` ([`calendar`]), every row gets `lists`:
//!
//! * an instrument row (`kind = EARNINGS` — US earnings dates, the KR periodic-report dates of
//!   `kr_earnings_calendar.v2`) lists each list its `(market, code)` is in, possibly none;
//! * a market-wide row (`kind = MACRO` — indicator releases, central-bank dates) has no symbol:
//!   `lists = null` with `NOT_APPLICABLE`, and a list filter keeps it (it concerns every holding).
//!
//! | list | members | state |
//! |---|---|---|
//! | `HELD` | the runner's holdings — every deployment's `open_positions` with a quantity, venue symbols, oldest first ([`super::runtime::interest_parts`], the rule the calendar's KR rows and `stock-surface interest-symbols` read) | `READY`, or `NOT_READY` while a deployment's `runtime.sqlite` is not read / no `--runtime-state` |
//! | `CANDIDATE` · `WATCH` | the runner's own lists — every deployment's `runner_candidate_lists` (`runtime.sqlite` generation 28, `runner_candidate_lists.v1`, read and validated by `runtime::read::candidate_list_rows` — the reader `ui.lists.v1` uses) by venue symbol, each once, in candidate order ([`super::runtime::list_parts`]) | `READY`, or `NOT_READY` while a deployment's `runtime.sqlite` is not read (an older generation has no such table) / no `--runtime-state` — never an empty list for an unread one |
//! | `INTEREST` | the owner's interest list — the desk ledger's active symbols (`data/state/desk_interest.sqlite`, [`super::interest_list::read`], C10), read through [`interest_members`] | `READY` (no ledger file = nothing added = an empty list), `NOT_READY` when the ledger does not read |
//!
//! The KR rows the calendar carries are the held symbols, then the runner's open candidates
//! (the rule before this filter), then the watch and candidate lists' symbols, then the interest
//! list's KR symbols — so a listed or interest symbol's next report date is in the body once its
//! list is read.
//!
//! The filter ([`filtered`]) reads the published body (one parse of ~100 KB), keeps the
//! market-wide rows and the instrument rows of the lists asked that are `READY`, says in
//! `lists.filter` which were asked, applied and not available (with why), and is answered as its
//! own snapshot (`ETag` = its content). Without `lists=` the published body is served as it is.
//!
//! Ex-dividend dates are not calendar rows: the holdings' ex-dates are `ui.runtime_holding_events.v1`
//! `axes.ex_dividend` (the corporate-action ledger, read on request for what is held); the
//! calendar says so in `lists.gaps` (`EX_DIVIDEND_HELD_ONLY`) and the desk shows that axis beside
//! the `HELD` filter.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Value, json};

use super::blank;
use super::briefing::{self, View};
use super::envelope::{Effort, MAX_BODY_BYTES, Published, SourceFile, canonical_json};
use super::interest_list::Ledger;
use super::models::ModelOutput;
use super::runtime::{RuntimeRead, interest_parts, list_parts};
use crate::legacy_import::{SourceId, SourceStatus};

/// The list codes a request may name, in the filter bar's order.
pub const LISTS: [&str; 4] = ["HELD", "CANDIDATE", "WATCH", "INTEREST"];

/// The rule sentence (`lists.rule`).
pub const RULE: &str = "목록 거르개 = 서버 인자 lists=(HELD·CANDIDATE·WATCH·INTEREST, 쉼표로 여럿). 종목 일정(실적·정기보고 기한)은 고른 목록 중 준비된 목록에 든 종목만 남기고, 종목이 없는 시장 전체 일정(지표 발표·통화정책 일정)은 그대로 남김. 목록 소속은 서버가 정함";

/// The owner's interest list by market, in the owner's order — the one read of it here, through
/// the ledger's own reader ([`super::interest_list::read`] below `root`, C10): no ledger file is
/// an empty list (nothing was ever added); a ledger that does not read is why. A ledger row that
/// does not read never takes a symbol out (the reader's rule). The materializer passes this into
/// [`Members::of`].
pub fn interest_members(root: &Path) -> Result<BTreeMap<String, Vec<String>>, String> {
    match super::interest_list::read(root) {
        Ledger::Missing => Ok(BTreeMap::new()),
        ledger @ Ledger::Read { .. } => Ok(["KR", "US"]
            .into_iter()
            .map(|market| (market.to_string(), ledger.symbols(market)))
            .collect()),
        Ledger::Unreadable(why) => Err(format!("관심 목록 원장을 읽지 못함 — {why}")),
    }
}

/// Each list's members, decided once per calendar build.
#[derive(Clone, Debug, PartialEq)]
pub struct Members {
    /// `HELD` by market, or why the holdings are not known whole.
    held: BTreeMap<&'static str, Vec<String>>,
    held_blank: Option<String>,
    /// The runner's open candidates by market (the KR rows' existing rule only — not a list).
    open: BTreeMap<&'static str, Vec<String>>,
    /// `WATCH` by market (the runner's watch list), or why the lists are not known whole
    /// (`lists_blank`).
    watch: BTreeMap<&'static str, Vec<String>>,
    /// `CANDIDATE` by market (today's candidate list).
    candidate: BTreeMap<&'static str, Vec<String>>,
    lists_blank: Option<String>,
    /// `INTEREST` by market, or why not.
    interest: Result<BTreeMap<String, Vec<String>>, String>,
}

impl Members {
    /// The members as `read` (the importer tick's runner read) and the interest list state them.
    pub fn of(
        read: &RuntimeRead,
        interest: Result<BTreeMap<String, Vec<String>>, String>,
    ) -> Members {
        let mut held = BTreeMap::new();
        let mut open = BTreeMap::new();
        let mut watch = BTreeMap::new();
        let mut candidate = BTreeMap::new();
        for market in ["KR", "US"] {
            let (h, o) = interest_parts(read, market);
            held.insert(market, h);
            open.insert(market, o);
            let (w, c) = list_parts(read, market);
            watch.insert(market, w);
            candidate.insert(market, c);
        }
        let unread: Vec<String> = read
            .deployments
            .iter()
            .filter(|d| d.facts.is_none())
            .map(|d| {
                format!(
                    "{} — {}",
                    d.state_dir.display(),
                    d.runtime
                        .reason
                        .as_deref()
                        .unwrap_or("러너 기록을 읽지 못함")
                )
            })
            .collect();
        let held_blank = if !read.config.configured() {
            Some("러너 상태 폴더(--runtime-state) 미지정 — 보유를 읽을 곳이 없음".to_string())
        } else if !unread.is_empty() {
            Some(format!(
                "러너 보유를 다 읽지 못함(빈 보유로 보지 않음) — {}",
                unread.join("; ")
            ))
        } else {
            None
        };
        let lists_blank = if !read.config.configured() {
            Some(
                "러너 상태 폴더(--runtime-state) 미지정 — 워치 · 후보 목록을 읽을 곳이 없음"
                    .to_string(),
            )
        } else if !unread.is_empty() {
            Some(format!(
                "러너 워치 · 후보 목록을 다 읽지 못함(빈 목록으로 보지 않음) — {}",
                unread.join("; ")
            ))
        } else {
            None
        };
        Members {
            held,
            held_blank,
            open,
            watch,
            candidate,
            lists_blank,
            interest,
        }
    }

    /// The KR symbols whose next periodic report the calendar carries: held, open candidates,
    /// the watch and candidate lists', then the interest list's — each once, in that order.
    pub fn kr_rows(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let interest = self
            .interest
            .as_ref()
            .ok()
            .and_then(|by| by.get("KR"))
            .into_iter()
            .flatten();
        let held = self.held.get("KR").into_iter().flatten();
        let open = self.open.get("KR").into_iter().flatten();
        let watch = self.watch.get("KR").into_iter().flatten();
        let candidate = self.candidate.get("KR").into_iter().flatten();
        for symbol in held
            .chain(open)
            .chain(watch)
            .chain(candidate)
            .chain(interest)
        {
            if !out.contains(symbol) {
                out.push(symbol.clone());
            }
        }
        out
    }

    /// The lists `(market, code)` is in (only lists that are read).
    fn lists_of(&self, market: &str, code: &str) -> Vec<&'static str> {
        let has =
            |by: Option<&Vec<String>>| by.is_some_and(|symbols| symbols.iter().any(|s| s == code));
        let mut out = Vec::new();
        if self.held_blank.is_none() && has(self.held.get(market)) {
            out.push("HELD");
        }
        if self.lists_blank.is_none() && has(self.candidate.get(market)) {
            out.push("CANDIDATE");
        }
        if self.lists_blank.is_none() && has(self.watch.get(market)) {
            out.push("WATCH");
        }
        if let Ok(by) = &self.interest
            && has(by.get(market))
        {
            out.push("INTEREST");
        }
        out
    }

    /// `lists.available[]`: each list's state, count and source.
    fn available(&self) -> Vec<Value> {
        let count = |by: &BTreeMap<&str, Vec<String>>| by.values().map(Vec::len).sum::<usize>();
        let mut held = json!({
            "list": "HELD",
            "status": if self.held_blank.is_some() { "NOT_READY" } else { "READY" },
            "count": self.held_blank.is_none().then(|| count(&self.held)),
            "by_market": self.held_blank.is_none().then(|| json!({
                "KR": self.held.get("KR").map_or(0, Vec::len),
                "US": self.held.get("US").map_or(0, Vec::len),
            })),
            "source": "러너 보유 — 모든 배포·계좌의 open_positions(수량 있음)",
        });
        let why = self.held_blank.clone().unwrap_or_default();
        blank::reason_nulls(&mut held, |_key: &str| {
            blank::not_ready(why.clone(), None, None, "")
        });
        let lists_why = self.lists_blank.clone().unwrap_or_default();
        let list = |code: &str, by: &BTreeMap<&str, Vec<String>>, source: &str| {
            let ready = self.lists_blank.is_none();
            let mut row = json!({
                "list": code,
                "status": if ready { "READY" } else { "NOT_READY" },
                "count": ready.then(|| count(by)),
                "by_market": ready.then(|| json!({
                    "KR": by.get("KR").map_or(0, Vec::len),
                    "US": by.get("US").map_or(0, Vec::len),
                })),
                "source": source,
            });
            blank::reason_nulls(&mut row, |_key: &str| {
                blank::not_ready(lists_why.clone(), None, None, "")
            });
            row
        };
        let mut interest = match &self.interest {
            Ok(by) => json!({
                "list": "INTEREST",
                "status": "READY",
                "count": by.values().map(Vec::len).sum::<usize>(),
                "by_market": {
                    "KR": by.get("KR").map_or(0, Vec::len),
                    "US": by.get("US").map_or(0, Vec::len),
                },
                "source": "데스크 관심 목록(ui.interest_list.v1)",
            }),
            Err(_) => json!({
                "list": "INTEREST",
                "status": "NOT_READY",
                "count": null,
                "by_market": null,
                "source": "데스크 관심 목록(ui.interest_list.v1)",
            }),
        };
        let interest_why = self.interest.as_ref().err().cloned().unwrap_or_default();
        blank::reason_nulls(&mut interest, |_key: &str| {
            blank::not_ready(interest_why.clone(), None, None, "")
        });
        vec![
            held,
            list(
                "CANDIDATE",
                &self.candidate,
                "러너 오늘 후보 목록 — 모든 배포의 runner_candidate_lists(CANDIDATE)",
            ),
            list(
                "WATCH",
                &self.watch,
                "러너 워치 목록 — 모든 배포의 runner_candidate_lists(WATCH)",
            ),
            interest,
        ]
    }
}

/// `lists.gaps[]`: what the filter cannot show yet.
fn gaps() -> Vec<Value> {
    vec![json!({
        "field": "ex_dividend",
        "code": "EX_DIVIDEND_HELD_ONLY",
        "reason": "배당락일 — 보유 종목만(보유 일정의 배당락 축), 관심·전체 목록의 배당락은 아직 달력에 없음",
        "owed_by": "배당 원장(lake corporate_actions DIVIDEND)을 달력 행으로 읽는 생산자 없음 — ui.runtime_holding_events.v1 axes.ex_dividend 가 보유만 읽음",
    })]
}

/// Why a market-wide row has no list.
fn market_wide() -> Value {
    blank::not_applicable(
        "시장 전체 일정(종목 없음) — 목록 소속 없음, 목록 거르개에서도 그대로 남김",
    )
}

/// The release readings the list leaves to its reading route, by row id
/// (`GET /api/v1/calendar/reading?id=`, `ui.calendar_reading.v1`).
pub type Readings = BTreeMap<String, Value>;

/// `ui.calendar_reading.v1` — one calendar row's release reading.
pub const CALENDAR_READING: &str = "ui.calendar_reading.v1";

/// What the calendar list aims under before the envelope's own cut: the envelope's limit less
/// room for the envelope and its file list.
pub const LIST_BUDGET: usize = MAX_BODY_BYTES - 64 * 1024;

/// `ui.calendar.v1` with each row's lists ([`briefing::calendar`] over [`Members::kr_rows`]),
/// compacted ([`compact`]), and the release readings it left out.
pub fn calendar(view: &View<'_>, members: &Members) -> (ModelOutput, Readings) {
    let mut out = briefing::calendar(view, &members.kr_rows());
    annotate(&mut out.data, members);
    let readings = compact(&mut out.data, LIST_BUDGET);
    (out, readings)
}

/// The calendar list as served (FIX-1021 B8, "캘린더 왜 죄다 빈칸이고"): on 2026-10-21 the
/// 580 rows came to 1.6 MB and the envelope's 1 MB cut took the end of the date-ordered list —
/// every upcoming event past 2026-11-14 — while each row repeated its source block (157 KB in
/// all), the same blank-reason objects (≈400 KB) and its release reading (71 KB).
///
/// - Each row's `source` goes to `source_dictionary` (id → the block, once) and the row names it
///   in `source_id`.
/// - Each `<field>_blank_reason` object, at any depth of a row, goes to `blank_reasons` (id →
///   the reason object, once) and the cell names it by id (a string).
/// - `release_reading` (and its blank reason) leaves the row for the reading route (the returned
///   [`Readings`]); the row says `has_release_reading`.
/// - If the list is still over `budget`, the oldest rows dated before `today_kst` go first
///   (`rows_total_count`, `rows_truncated`, `rows_past_trimmed`) — an upcoming row is never cut
///   here.
///
/// An id is the first 12 hex digits of the SHA-256 of the object's canonical JSON, so one block
/// keeps one id across builds.
pub fn compact(data: &mut Value, budget: usize) -> Readings {
    let mut sources: BTreeMap<String, Value> = BTreeMap::new();
    let mut reasons: BTreeMap<String, Value> = BTreeMap::new();
    let mut readings = Readings::new();
    if let Some(rows) = data.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows.iter_mut() {
            let Value::Object(map) = row else { continue };
            let id = map
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let reading = map.remove("release_reading");
            let reading_blank = map.remove("release_reading_blank_reason");
            map.insert(
                "has_release_reading".into(),
                Value::Bool(reading.as_ref().is_some_and(Value::is_object)),
            );
            if reading.is_some() || reading_blank.is_some() {
                let mut entry = json!({
                    "id": id,
                    "release_reading": reading.unwrap_or(Value::Null),
                });
                if let Some(why) = reading_blank {
                    entry["release_reading_blank_reason"] = why;
                }
                readings.insert(id, entry);
            }
            if let Some(mut source) = map.remove("source") {
                intern_reasons(&mut source, &mut reasons);
                let key = dictionary_id(&source);
                sources.entry(key.clone()).or_insert(source);
                map.insert("source_id".into(), Value::String(key));
            }
        }
        for row in rows.iter_mut() {
            intern_reasons(row, &mut reasons);
        }
    }
    if let Value::Object(map) = data {
        map.insert(
            "source_dictionary".into(),
            Value::Object(sources.into_iter().collect()),
        );
        map.insert(
            "blank_reasons".into(),
            Value::Object(reasons.into_iter().collect()),
        );
    }
    trim_past(data, budget);
    readings
}

/// The dictionary id of `value` (its canonical JSON's SHA-256, 12 hex digits).
fn dictionary_id(value: &Value) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(canonical_json(value).as_bytes());
    hex::encode(digest)[..12].to_string()
}

/// Every `*_blank_reason` object under `value` into `reasons`, the cell keeping its id.
fn intern_reasons(value: &mut Value, reasons: &mut BTreeMap<String, Value>) {
    match value {
        Value::Object(map) => {
            for (key, cell) in map.iter_mut() {
                if key.ends_with("_blank_reason") && cell.is_object() {
                    let id = dictionary_id(cell);
                    let reason = std::mem::replace(cell, Value::String(id.clone()));
                    reasons.entry(id).or_insert(reason);
                } else {
                    intern_reasons(cell, reasons);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                intern_reasons(item, reasons);
            }
        }
        _ => {}
    }
}

/// The oldest past rows out until the data is at most `budget` bytes ([`compact`]).
fn trim_past(data: &mut Value, budget: usize) {
    let mut size = canonical_json(data).len();
    if size <= budget {
        return;
    }
    let today = data["today_kst"].as_str().map(str::to_string);
    let Some(today) = today else { return };
    let Some(rows) = data.get_mut("rows").and_then(Value::as_array_mut) else {
        return;
    };
    let total = rows.len();
    // Rows are in date order: the past ones are a prefix (undated rows, if any, are kept).
    let past: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| {
            row["date"]
                .as_str()
                .is_some_and(|date| date < today.as_str())
        })
        .map(|(i, _)| i)
        .collect();
    let mut cut: std::collections::BTreeSet<usize> = std::collections::BTreeSet::new();
    for i in past {
        if size <= budget {
            break;
        }
        size = size.saturating_sub(canonical_json(&rows[i]).len() + 1);
        cut.insert(i);
    }
    if cut.is_empty() {
        return;
    }
    let mut index = 0;
    rows.retain(|_| {
        let keep = !cut.contains(&index);
        index += 1;
        keep
    });
    if let Value::Object(map) = data {
        map.insert("rows_total_count".into(), Value::from(total));
        map.insert("rows_truncated".into(), Value::Bool(true));
        map.insert("rows_past_trimmed".into(), Value::from(cut.len()));
    }
}

/// Puts `lists` on every row and the `lists` block on the data.
pub fn annotate(data: &mut Value, members: &Members) {
    if let Some(rows) = data.get_mut("rows").and_then(Value::as_array_mut) {
        for row in rows {
            let instrument = row["kind"] == "EARNINGS";
            let lists = match (instrument, row["market"].as_str(), row["code"].as_str()) {
                (true, Some(market), Some(code)) => json!(members.lists_of(market, code)),
                _ => Value::Null,
            };
            if let Value::Object(map) = row {
                if lists.is_null() {
                    map.insert("lists_blank_reason".into(), market_wide());
                }
                map.insert("lists".into(), lists);
            }
        }
    }
    if let Value::Object(map) = data {
        map.insert(
            "lists".into(),
            json!({
                "rule": RULE,
                "available": members.available(),
                "gaps": gaps(),
                "filter": null,
                "filter_blank_reason": blank::not_applicable("전체 — lists= 인자 없이 받은 달력(거르지 않음)"),
            }),
        );
    }
}

/// `lists=` as list codes (each once, in [`LISTS`] order), or why it is refused.
pub fn parse_lists(raw: &str) -> Result<Vec<&'static str>, String> {
    let mut asked: Vec<&'static str> = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let Some(code) = LISTS.iter().find(|l| l.eq_ignore_ascii_case(part)) else {
            return Err(format!(
                "lists 는 {} 중에서 쉼표로 — {part} 없음",
                LISTS.join("·")
            ));
        };
        if !asked.contains(code) {
            asked.push(*code);
        }
    }
    if asked.is_empty() {
        return Err(format!(
            "lists 가 비어 있음 — {} 중 하나 이상",
            LISTS.join("·")
        ));
    }
    asked.sort_by_key(|code| LISTS.iter().position(|l| l == code));
    Ok(asked)
}

/// Keeps the market-wide rows and the instrument rows in one of `applied`; returns the counts
/// `(instrument rows kept, market-wide rows kept, instrument rows left out)`.
pub fn filter_rows(data: &mut Value, applied: &[&str]) -> (usize, usize, usize) {
    let (mut kept, mut wide, mut out) = (0, 0, 0);
    if let Some(rows) = data.get_mut("rows").and_then(Value::as_array_mut) {
        rows.retain(|row| match row.get("lists").and_then(Value::as_array) {
            None => {
                wide += 1;
                true
            }
            Some(lists) => {
                let keep = lists
                    .iter()
                    .filter_map(Value::as_str)
                    .any(|l| applied.contains(&l));
                if keep {
                    kept += 1;
                } else {
                    out += 1;
                }
                keep
            }
        });
    }
    (kept, wide, out)
}

/// The published calendar narrowed to `asked` (`lists=`): the rows ([`filter_rows`]) and
/// `lists.filter{asked, applied, unavailable[], kept, market_wide, left_out}`.
pub fn narrow(data: &mut Value, asked: &[&'static str]) {
    let states: BTreeMap<String, (String, Value)> = data["lists"]["available"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let list = row["list"].as_str()?.to_string();
            let status = row["status"].as_str().unwrap_or("NOT_READY").to_string();
            let why = row
                .get("count_blank_reason")
                .cloned()
                .or_else(|| row.get("reason").cloned())
                .unwrap_or(Value::Null);
            Some((list, (status, why)))
        })
        .collect();
    let applied: Vec<&str> = asked
        .iter()
        .copied()
        .filter(|l| states.get(*l).is_some_and(|(s, _)| s == "READY"))
        .collect();
    let unavailable: Vec<Value> = asked
        .iter()
        .filter(|l| !applied.contains(l))
        .map(|l| {
            let (status, why) = states
                .get(*l)
                .cloned()
                .unwrap_or_else(|| ("NOT_READY".into(), json!("이 달력에 목록 상태가 없음")));
            json!({"list": l, "status": status, "blank_reason": why})
        })
        .collect();
    let (kept, wide, left_out) = filter_rows(data, &applied);
    let filter = json!({
        "asked": asked,
        "applied": applied,
        "unavailable": unavailable,
        "kept": kept,
        "market_wide": wide,
        "left_out": left_out,
    });
    if let Some(lists) = data.get_mut("lists").and_then(Value::as_object_mut) {
        lists.remove("filter_blank_reason");
        lists.insert("filter".into(), filter);
    }
}

/// A `source.files[]` entry of a published body read back (names are the importer's
/// [`SourceId`] names and the semantic overlay's).
fn file_of(value: &Value) -> Option<SourceFile> {
    let name = value["name"].as_str()?;
    let name: &'static str = SourceId::ALL
        .iter()
        .map(|id| id.name())
        .chain(["calendar_semantic"])
        .find(|known| *known == name)
        .unwrap_or("calendar_source");
    let status = match value["status"].as_str()? {
        "OK" => SourceStatus::Ok,
        "MISSING" => SourceStatus::Missing,
        "STALE" => SourceStatus::Stale,
        _ => SourceStatus::Unreadable,
    };
    Some(SourceFile {
        name,
        path: value["path"].as_str().unwrap_or_default().to_string(),
        mtime: value["mtime"].as_str().map(str::to_string),
        status,
        blank_reason: value["blank_reason"].as_str().map(str::to_string),
    })
}

/// `GET /api/v1/calendar?lists=…`: the published calendar narrowed to the lists, as its own
/// snapshot; `Err((code, message))` = `422` for a malformed `lists`, `503` when the published body
/// does not read back (`CALENDAR_UNREADABLE`).
pub fn filtered(
    published: &Published,
    raw: &str,
    now_us: i64,
) -> Result<Published, (&'static str, String)> {
    let asked = parse_lists(raw).map_err(|why| ("INVALID_LISTS", why))?;
    let envelope: Value = serde_json::from_slice(&published.body).map_err(|e| {
        (
            "CALENDAR_UNREADABLE",
            format!("게시된 달력을 다시 읽지 못함 — {e}"),
        )
    })?;
    let files: Vec<SourceFile> = envelope["source"]["files"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(file_of)
        .collect();
    let mut data = envelope.get("data").cloned().unwrap_or(Value::Null);
    if !data.is_object() || data.get("lists").is_none() {
        return Err((
            "CALENDAR_UNREADABLE",
            "게시된 달력에 목록 소속(lists)이 아직 없음 — 다음 달력 빌드 뒤".into(),
        ));
    }
    narrow(&mut data, &asked);
    Ok(Published::build(
        briefing::CALENDAR,
        &data,
        &files,
        now_us,
        String::new(),
        Effort::Dynamic,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn members(interest: Result<BTreeMap<String, Vec<String>>, String>) -> Members {
        Members {
            held: BTreeMap::from([("KR", vec!["005930".into()]), ("US", vec!["NVDA".into()])]),
            held_blank: None,
            open: BTreeMap::from([
                ("KR", vec!["000660".into(), "035720".into()]),
                ("US", Vec::new()),
            ]),
            watch: BTreeMap::from([("KR", vec!["035720".into()]), ("US", Vec::new())]),
            candidate: BTreeMap::from([("KR", vec!["000660".into()]), ("US", Vec::new())]),
            lists_blank: None,
            interest,
        }
    }

    fn body() -> Value {
        json!({
            "today_kst": "2026-10-18",
            "rows": [
                {"id": "US:ECON:CPI", "kind": "MACRO", "market": "US", "code": "CPI"},
                {"id": "KR:EARN:005930", "kind": "EARNINGS", "market": "KR", "code": "005930"},
                {"id": "KR:EARN:000660", "kind": "EARNINGS", "market": "KR", "code": "000660"},
                {"id": "US:EARN:NVDA", "kind": "EARNINGS", "market": "US", "code": "NVDA"},
                {"id": "US:EARN:AAPL", "kind": "EARNINGS", "market": "US", "code": "AAPL"},
            ],
        })
    }

    #[test]
    fn the_kr_rows_are_held_then_open_then_the_lists_then_interest_each_once() {
        let mut m = members(Ok(BTreeMap::from([(
            "KR".to_string(),
            vec!["035420".to_string(), "005930".to_string()],
        )])));
        assert_eq!(m.kr_rows(), vec!["005930", "000660", "035720", "035420"]);
        // A listed symbol the open candidates do not carry still reaches the calendar.
        m.watch.insert("KR", vec!["373220".into()]);
        assert_eq!(
            m.kr_rows(),
            vec!["005930", "000660", "035720", "373220", "035420"]
        );
    }

    #[test]
    fn rows_carry_their_lists_and_a_market_row_says_why_it_has_none() {
        let m = members(Ok(BTreeMap::from([(
            "US".to_string(),
            vec!["AAPL".to_string()],
        )])));
        let mut data = body();
        annotate(&mut data, &m);
        let rows = data["rows"].as_array().unwrap();
        assert!(rows[0]["lists"].is_null());
        assert_eq!(rows[0]["lists_blank_reason"]["code"], "NOT_APPLICABLE");
        assert_eq!(rows[1]["lists"], json!(["HELD"]));
        // The runner's candidate list holds 000660 (its registry, not the open-candidate rule).
        assert_eq!(rows[2]["lists"], json!(["CANDIDATE"]));
        assert_eq!(rows[4]["lists"], json!(["INTEREST"]));
        let available = data["lists"]["available"].as_array().unwrap();
        let states: Vec<&str> = available
            .iter()
            .filter_map(|r| r["status"].as_str())
            .collect();
        assert_eq!(states, ["READY", "READY", "READY", "READY"]);
        assert_eq!(available[1]["count"], 1);
        assert_eq!(available[2]["by_market"]["KR"], 1);
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
    }

    #[test]
    fn the_filter_keeps_market_rows_and_the_ready_lists_only() {
        let m = members(Err("관심 목록 판독기 연결 전".into()));
        let mut data = body();
        annotate(&mut data, &m);
        narrow(&mut data, &["HELD", "WATCH", "INTEREST"]);
        let ids: Vec<&str> = data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["id"].as_str())
            .collect();
        assert_eq!(ids, ["US:ECON:CPI", "KR:EARN:005930", "US:EARN:NVDA"]);
        let filter = &data["lists"]["filter"];
        assert_eq!(filter["applied"], json!(["HELD", "WATCH"]));
        assert_eq!(filter["unavailable"].as_array().unwrap().len(), 1);
        assert_eq!(filter["left_out"], 2);
        assert!(data["lists"].get("filter_blank_reason").is_none());
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
    }

    #[test]
    fn lists_are_named_codes_only() {
        assert_eq!(
            parse_lists("interest,held,HELD").unwrap(),
            vec!["HELD", "INTEREST"]
        );
        assert!(parse_lists("").is_err());
        assert!(parse_lists("HELD,FAVOURITES").is_err());
    }

    #[test]
    fn unread_holdings_are_no_list_not_an_empty_one() {
        let mut m = members(Err("x".into()));
        m.held_blank = Some("러너 상태 폴더 미지정".into());
        m.lists_blank = Some("러너 상태 폴더 미지정".into());
        let mut data = body();
        annotate(&mut data, &m);
        assert_eq!(data["rows"][1]["lists"], json!([]));
        // Unread lists: the candidate row is in no list, and the lists say why.
        assert_eq!(data["rows"][2]["lists"], json!([]));
        for i in 0..3 {
            assert_eq!(data["lists"]["available"][i]["status"], "NOT_READY");
            assert!(data["lists"]["available"][i]["count"].is_null());
        }
        assert_eq!(
            data["lists"]["available"][1]["count_blank_reason"]["text"],
            "러너 상태 폴더 미지정"
        );
        assert!(blank::reasonless_nulls(&data).is_empty());
    }

    /// One calendar row as the full build makes it: its source block, the blank reasons of its
    /// empty cells (the same objects every row of its kind repeats), and for a release its
    /// reading.
    fn full_row(i: usize, date: &str) -> Value {
        let mut row = json!({
            "id": format!("US:ECON:X{i}:{date}"),
            "kind": "MACRO",
            "market": "US",
            "code": format!("X{i}"),
            "title": format!("지표 {i}"),
            // A cell of its own (an interpretation sentence): what the dictionaries cannot share.
            "label": format!("{i} {}", "다".repeat(700)),
            "date": date,
            "at": null,
            "at_blank_reason": blank::unjudgeable("원천이 날짜만 줌 — 발표 시각 없음", "us_market econ_calendar[].scheduled_at_utc", "시각 없음"),
            "expected": {
                "survey_consensus": null,
                "survey_consensus_blank_reason": blank::not_applicable("예상치 원천 없음(ForexFactory 약관 중단 2026-10-18) — 예상 숫자를 싣지 않음"),
            },
            "actual": null,
            "actual_blank_reason": blank::not_ready("발표 전 — 실제치는 발표 뒤", None, None, ""),
            "source": {
                "quality": "OFFICIAL",
                "status": "OK",
                "url": "https://www.bls.gov/schedule/news_release/cpi.htm",
                "attribution": "U.S. Bureau of Labor Statistics release calendar (public domain) — 원문 일정표를 그대로 옮김",
                "note": "가".repeat(400),
            },
            "blank_reason": "생산자 중요도 미제공",
        });
        row["release_reading"] = json!({"status": "OBSERVED", "summary": "나".repeat(300)});
        row
    }

    /// FIX-1021 B8: 580 rows over the 1 MB envelope: each row's source goes to one dictionary
    /// entry, each repeated blank-reason object to one, the release readings leave the list for
    /// the reading route, and what still does not fit is cut from the past end — every row dated
    /// today or later is served, the published envelope within 1 MB.
    #[test]
    fn a_long_calendar_keeps_every_upcoming_row_under_one_megabyte() {
        let today = "2026-10-21";
        let start = chrono::NaiveDate::from_ymd_opt(2025, 4, 1).unwrap();
        let mut rows = Vec::new();
        for i in 0..580 {
            // 400 past rows, then 180 from today on.
            let date = if i < 400 {
                start + chrono::Days::new(i as u64)
            } else {
                chrono::NaiveDate::from_ymd_opt(2026, 10, 21).unwrap()
                    + chrono::Days::new((i - 400) as u64 / 4)
            };
            rows.push(full_row(i, &date.format("%Y-%m-%d").to_string()));
        }
        let mut data = json!({"today_kst": today, "rows": rows});
        assert!(
            canonical_json(&data).len() > MAX_BODY_BYTES,
            "the fixture is over the limit"
        );
        let upcoming: Vec<String> = data["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["date"].as_str().unwrap() >= today)
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(upcoming.len(), 180);
        let readings = compact(&mut data, LIST_BUDGET);
        let published = Published::build(
            briefing::CALENDAR,
            &data,
            &[],
            0,
            String::new(),
            Effort::Dynamic,
        );
        assert!(
            published.body.len() <= MAX_BODY_BYTES,
            "{}",
            published.body.len()
        );
        let served: Value = serde_json::from_slice(&published.body).unwrap();
        let served_rows = served["data"]["rows"].as_array().unwrap();
        let ids: Vec<&str> = served_rows
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        for id in &upcoming {
            assert!(ids.contains(&id.as_str()), "upcoming {id} served");
        }
        // The past is cut from its oldest end, and the cut says so.
        assert_eq!(served["data"]["rows_total_count"], 580);
        assert_eq!(served["data"]["rows_truncated"], true);
        let trimmed = served["data"]["rows_past_trimmed"].as_u64().unwrap() as usize;
        assert_eq!(served_rows.len(), 580 - trimmed);
        assert!(served_rows[0]["date"].as_str().unwrap() > "2025-04-01");
        // One source block, the blank reasons once each, named by id from the rows.
        let row = &served_rows[0];
        assert!(row.get("source").is_none() && row.get("release_reading").is_none());
        assert_eq!(row["has_release_reading"], true);
        let dictionary = served["data"]["source_dictionary"].as_object().unwrap();
        assert_eq!(dictionary.len(), 1);
        assert_eq!(
            dictionary[row["source_id"].as_str().unwrap()]["quality"],
            "OFFICIAL"
        );
        let reasons = served["data"]["blank_reasons"].as_object().unwrap();
        assert_eq!(reasons.len(), 3);
        assert_eq!(
            reasons[row["at_blank_reason"].as_str().unwrap()]["code"],
            "UNJUDGEABLE"
        );
        assert_eq!(
            reasons[row["expected"]["survey_consensus_blank_reason"]
                .as_str()
                .unwrap()]["code"],
            "NOT_APPLICABLE"
        );
        // Every row's reading is kept for the reading route, by row id.
        assert_eq!(readings.len(), 580);
        assert_eq!(
            readings[&upcoming[0]]["release_reading"]["status"],
            "OBSERVED"
        );
    }
}
