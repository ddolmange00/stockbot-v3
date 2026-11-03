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
//! | `CANDIDATE` · `WATCH` | the runner's lists as the lists read places them ([`super::runtime::lists::runner_lists`]: the runner's list rule over its open candidates, the first-filter screen — generation 29 keeps no list table), venue symbols | `READY`, or `NOT_READY` with why while the runner's records are not read |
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
use super::runtime::{RuntimeRead, interest_parts};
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
    /// The members as `read` (the importer tick's runner read), the lists (`(watch, candidate)`
    /// venue symbols by market, [`super::runtime::lists::runner_lists`], or why not) and the
    /// interest list state them.
    pub fn of(
        read: &RuntimeRead,
        lists: super::runtime::lists::Members,
        interest: Result<BTreeMap<String, Vec<String>>, String>,
    ) -> Members {
        let mut held = BTreeMap::new();
        let mut open = BTreeMap::new();
        for market in ["KR", "US"] {
            let (h, o) = interest_parts(read, market);
            held.insert(market, h);
            open.insert(market, o);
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
        let (watch, candidate, lists_blank) = match lists {
            Ok(by_market) => {
                let mut watch = BTreeMap::new();
                let mut candidate = BTreeMap::new();
                for (market, (w, c)) in by_market {
                    watch.insert(market, w);
                    candidate.insert(market, c);
                }
                (watch, candidate, None)
            }
            Err(why) => (BTreeMap::new(), BTreeMap::new(), Some(why)),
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
        self.rows_of("KR")
    }

    /// OVERHAUL-1103 O-17: the US symbols whose next earnings the calendar carries, in the same
    /// order as [`Members::kr_rows`] (11-03: SHOP, held, was cut by the brief's first-40 rows).
    pub fn us_rows(&self) -> Vec<String> {
        self.rows_of("US")
    }

    fn rows_of(&self, market: &str) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let interest = self
            .interest
            .as_ref()
            .ok()
            .and_then(|by| by.get(market))
            .into_iter()
            .flatten();
        let held = self.held.get(market).into_iter().flatten();
        let open = self.open.get(market).into_iter().flatten();
        let watch = self.watch.get(market).into_iter().flatten();
        let candidate = self.candidate.get(market).into_iter().flatten();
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
            list("CANDIDATE", &self.candidate, "러너 오늘 후보 목록"),
            list("WATCH", &self.watch, "러너 워치 목록"),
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

/// What the list leaves to its reading route (`GET /api/v1/calendar/reading?id=`,
/// `ui.calendar_reading.v1`): each row's release reading by row id and, for an indicator row
/// (`kind = MACRO` with a code), its comparison with the previous value (`versus`) and its
/// indicator's past releases (`history`, kept once per indicator — [`Readings::get`] joins it).
#[derive(Debug, Default)]
pub struct Readings {
    /// Row id → the row's entry and the indicator its history is kept under.
    rows: BTreeMap<String, (Value, Option<Indicator>)>,
    /// Indicator → its `history` block ([`history_block`]).
    histories: BTreeMap<Indicator, Value>,
}

/// An indicator's history key: `(market, code)` of a `MACRO` row.
type Indicator = (String, String);

impl Readings {
    /// No readings (before the first calendar build).
    pub fn new() -> Readings {
        Readings::default()
    }

    /// How many rows the route answers for.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Whether the route answers for no row.
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The route's `data` for row `id`: `{id, release_reading, release_reading_blank_reason?,
    /// versus?, history?}`, or `None` for a row the last build did not hold.
    pub fn get(&self, id: &str) -> Option<Value> {
        let (entry, indicator) = self.rows.get(id)?;
        let mut out = entry.clone();
        if let Some(history) = indicator.as_ref().and_then(|key| self.histories.get(key)) {
            out["history"] = history.clone();
        }
        Some(out)
    }
}

/// `ui.calendar_reading.v1` — one calendar row's release reading, its comparison with the
/// previous value and its indicator's past releases.
pub const CALENDAR_READING: &str = "ui.calendar_reading.v1";

/// What the calendar list aims under before the envelope's own cut: the envelope's limit less
/// room for the envelope and its file list.
pub const LIST_BUDGET: usize = MAX_BODY_BYTES - 64 * 1024;

/// OVERHAUL-1103 O-17 (정민님 2026-11-03: the calendar said "11.03 (화) 일정 없음" under 내 종목 +
/// 실적만 while SHOP, held, reported that morning — the US rows were the brief's first 40 of the
/// whole market's two weeks in Finnhub's order): the instrument earnings rows of the list members,
/// from the earnings events files (`earnings_events.v1`, the one source the entry gate reads) —
/// the US members' announced events, the KR members' DART IR days over the periodic estimate.
#[derive(Clone, Debug)]
pub struct EarningsRows {
    /// The US file, `None` = not written yet, or why it does not read.
    pub us: Result<Option<stock_strategy::playbook::earnings::EarningsFile>, String>,
    /// The KR file, likewise.
    pub kr: Result<Option<stock_strategy::playbook::earnings::EarningsFile>, String>,
    /// The US members ([`Members::us_rows`]).
    pub us_members: Vec<String>,
}

impl EarningsRows {
    /// The files below `root` (`data/state/earnings_events/<M>.json`) and `members`' US rows.
    #[must_use]
    pub fn read(root: &Path, members: &Members) -> EarningsRows {
        let state = root.join("data").join("state");
        let read = |market: &str| {
            let path = stock_strategy::playbook::earnings::file_path(&state, market);
            match std::fs::read_to_string(&path) {
                Ok(text) => stock_strategy::playbook::earnings::EarningsFile::parse(&text)
                    .map(Some)
                    .map_err(|why| format!("{}: {why}", path.display())),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(format!("{}: {error}", path.display())),
            }
        };
        EarningsRows {
            us: read("US"),
            kr: read("KR"),
            us_members: members.us_rows(),
        }
    }
}

/// `ui.calendar.v1` with each row's lists ([`briefing::calendar`] over [`Members::kr_rows`] and
/// the earnings files' rows of the members, [`EarningsRows`]), compacted ([`compact`]), and the
/// release readings it left out.
pub fn calendar(
    view: &View<'_>,
    members: &Members,
    earnings: &EarningsRows,
) -> (ModelOutput, Readings) {
    let mut out = briefing::calendar_with(view, &members.kr_rows(), Some(earnings));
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
///   [`Readings`]); the row says `has_release_reading`. Every indicator row (`kind = MACRO` with a
///   code) gets an entry there, with `versus` ([`versus`]) and its indicator's `history`
///   ([`history_block`]) — read from every row before the past is trimmed, so a trimmed release
///   still draws in its indicator's history.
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
        let releases = releases_by_indicator(rows);
        readings.histories = releases
            .iter()
            .map(|(key, list)| (key.clone(), history_block(key, list, rows)))
            .collect();
        for row in rows.iter_mut() {
            let indicator = indicator_of(row);
            let list = indicator
                .as_ref()
                .map(|key| releases.get(key).map_or(&[][..], Vec::as_slice));
            // `versus` reads the source's own previous value first — taken before the fill.
            let versus = list.map(|list| versus(row, list));
            if let Some(list) = list {
                fill_previous(row, list);
            }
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
            if reading.is_some() || reading_blank.is_some() || indicator.is_some() {
                let absent = reading.is_none() && reading_blank.is_none();
                let mut entry = json!({
                    "id": id,
                    "release_reading": reading.unwrap_or(Value::Null),
                });
                if let Some(why) = reading_blank {
                    entry["release_reading_blank_reason"] = why;
                } else if absent {
                    entry["release_reading_blank_reason"] = blank::unjudgeable(
                        "일정 해석 생산자가 이 일정의 발표 해석 칸을 남기지 않음",
                        "calendar_semantic release_reading",
                        "칸 없음",
                    );
                }
                if let Some(versus) = versus {
                    entry["versus"] = versus;
                }
                readings.rows.insert(id, (entry, indicator));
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

/// The indicator of an indicator row (`kind = MACRO` with a market and a code).
fn indicator_of(row: &Value) -> Option<Indicator> {
    if row["kind"] != "MACRO" {
        return None;
    }
    Some((
        row["market"].as_str()?.to_string(),
        row["code"].as_str()?.to_string(),
    ))
}

/// Each indicator's releases with an actual — `{id, date, at, released_at, actual, previous}`, as
/// the producer's rows give them (none reclassified or merged here) — oldest first (date, then
/// time, then id). An indicator with no release yet has an empty list.
fn releases_by_indicator(rows: &[Value]) -> BTreeMap<Indicator, Vec<Value>> {
    let mut out: BTreeMap<Indicator, Vec<Value>> = BTreeMap::new();
    for row in rows {
        let Some(key) = indicator_of(row) else {
            continue;
        };
        let list = out.entry(key).or_default();
        if let Some(actual) = row["actual"].as_f64() {
            let mut release = json!({
                "id": row["id"],
                "date": row["date"],
                "at": row["at"],
                "released_at": row["released_at"],
                "actual": actual,
                "previous": row["previous"]["value"].as_f64(),
            });
            // A cell the row does not state is left out (its row in the list says why).
            if let Value::Object(map) = &mut release {
                map.retain(|_, value| !value.is_null());
            }
            list.push(release);
        }
    }
    for list in out.values_mut() {
        list.sort_by_cached_key(|r| {
            ["date", "at", "id"].map(|key| r[key].as_str().unwrap_or_default().to_string())
        });
    }
    out
}

/// An indicator's `history` block: `{market, code, unit, rows[]}` — `unit` the first unit its
/// rows state; no release yet = `rows: []` with why.
fn history_block(key: &Indicator, releases: &[Value], rows: &[Value]) -> Value {
    let unit = rows
        .iter()
        .filter(|row| indicator_of(row).as_ref() == Some(key))
        .find_map(|row| row["unit"].as_str().map(str::to_string));
    let mut block = json!({
        "market": key.0,
        "code": key.1,
        "unit": unit,
        "rows": releases,
    });
    if block["unit"].is_null() {
        block["unit_blank_reason"] = blank::unjudgeable(
            "이 지표의 달력 행이 단위를 싣지 않음",
            "ui.calendar.v1 rows[].unit",
            "값 없음",
        );
    }
    if releases.is_empty() {
        block["rows_blank_reason"] = blank::not_ready(
            "달력 기간에 이 지표의 실제치가 실린 발표가 없음",
            Some(0),
            None,
            "회",
        );
    }
    block
}

/// Six decimals — a difference of two stated values without the binary tail.
fn round6(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

/// The release of `row`'s indicator before it in `releases` ([`releases_by_indicator`]): for a
/// released row the one before it in the list, for a row not released yet the newest release
/// dated on or before it.
fn prior_release<'a>(row: &Value, releases: &'a [Value]) -> Option<&'a Value> {
    let id = row["id"].as_str();
    match releases.iter().position(|r| r["id"].as_str() == id) {
        Some(i) => i.checked_sub(1).map(|j| &releases[j]),
        // Not released yet: the newest release dated on or before it.
        None => row["date"].as_str().and_then(|date| {
            releases
                .iter()
                .rev()
                .find(|r| r["date"].as_str().is_some_and(|d| d <= date))
        }),
    }
}

/// A row whose source states no previous value takes the actual of its indicator's release
/// before it in this calendar ([`prior_release`] — the release `versus` compares with):
/// `previous.value` = that actual, `previous.basis` = `PRIOR_RELEASE`, `previous.date` and
/// `previous.release_id` = that release's, and the producer's reason for the blank value goes
/// (11-02: NFP 11-06 showed no previous while the same list held 10-02's actual 29.0). A row
/// with its source's previous value, or with no release before it, is left as it is.
fn fill_previous(row: &mut Value, releases: &[Value]) {
    if !row["previous"]["value"].is_null() {
        return;
    }
    let Some(prior) = prior_release(row, releases) else {
        return;
    };
    let Some(actual) = prior.get("actual").filter(|v| v.is_number()).cloned() else {
        return;
    };
    let Value::Object(map) = row else {
        return;
    };
    // A row with no previous block at all says why at the row level; the block replaces it.
    if !map.get("previous").is_some_and(Value::is_object) {
        map.insert("previous".into(), json!({}));
        map.remove("previous_blank_reason");
    }
    let Some(Value::Object(cell)) = map.get_mut("previous") else {
        return;
    };
    cell.insert("value".into(), actual);
    cell.remove("value_blank_reason");
    cell.insert("basis".into(), json!("PRIOR_RELEASE"));
    for (from, to) in [("date", "date"), ("id", "release_id")] {
        if let Some(value) = prior.get(from) {
            cell.insert(to.into(), value.clone());
        }
    }
}

/// A row's comparison with the previous value (`versus`): `actual`, `previous` and the basis it was
/// taken on (`SOURCE_PREVIOUS` = the producer's previous value of this release, else
/// `PRIOR_RELEASE` = the actual of the indicator's release before it in `releases`), that release
/// (`prior_release {id, date, actual}`) and `change` = actual − previous. A value the row cannot
/// give is `null` with why — the desk never subtracts.
fn versus(row: &Value, releases: &[Value]) -> Value {
    let actual = row["actual"].as_f64();
    let prior = prior_release(row, releases);
    let (previous, basis) = match (row["previous"]["value"].as_f64(), prior) {
        (Some(value), _) => (Some(value), Some("SOURCE_PREVIOUS")),
        (None, Some(p)) => (p["actual"].as_f64(), Some("PRIOR_RELEASE")),
        (None, None) => (None, None),
    };
    let change = actual.zip(previous).map(|(a, b)| round6(a - b));
    let mut out = json!({
        "actual": actual,
        "previous": previous,
        "previous_basis": basis,
        "prior_release": prior.map(|p| json!({"id": p["id"], "date": p["date"], "actual": p["actual"]})),
        "change": change,
    });
    let released = actual.is_some();
    blank::reason_nulls(&mut out, |key| match key {
        "actual" => blank::not_ready("발표 전 — 실제치는 발표 뒤", None, None, ""),
        "prior_release" => blank::not_applicable("달력 기간에 이 지표의 앞 발표가 없음"),
        "change" if !released => blank::not_ready("발표 전 — 이전 대비는 발표 뒤", None, None, ""),
        _ => blank::unjudgeable(
            "원천 이전값이 없고 달력 기간에 이 지표의 앞 발표도 없음",
            "ui.calendar.v1 rows[].previous",
            "값 없음",
        ),
    });
    out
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
            readings.get(&upcoming[0]).unwrap()["release_reading"]["status"],
            "OBSERVED"
        );
    }

    fn release(id: &str, date: &str, actual: Option<f64>, previous: Option<f64>) -> Value {
        json!({
            "id": id, "kind": "MACRO", "market": "US", "code": "NFP", "unit": "천명",
            "date": date, "at": format!("{date}T12:30:00.000000Z"), "released_at": null,
            "actual": actual, "previous": {"value": previous},
        })
    }

    /// The reading route gives each indicator row its indicator's past releases (oldest first,
    /// the rows as the producer wrote them) and the comparison with the previous value — the
    /// producer's previous value of the release when it states one, else the release before it.
    #[test]
    fn an_indicator_row_reads_its_past_releases_and_its_change_from_the_previous() {
        let mut data = json!({
            "today_kst": "2026-11-01",
            "rows": [
                release("US:BLS:NFP:2026-09-04", "2026-09-04", Some(133.0), Some(-23.0)),
                release("US:BLS:NFP:2026-08-07", "2026-08-07", Some(-10.0), None),
                {"id": "US:EARN:AAPL", "kind": "EARNINGS", "market": "US", "code": "AAPL"},
                release("US:BLS:NFP:2026-10-02", "2026-10-02", Some(29.0), None),
                release("US:BLS:NFP:2026-11-06", "2026-11-06", None, None),
                {"id": "KR:MACRO:CPI:2026-11-03", "kind": "MACRO", "market": "KR", "code": "CPI",
                 "date": "2026-11-03", "actual": null, "previous": null},
            ],
        });
        let readings = compact(&mut data, LIST_BUDGET);
        // Indicator rows answer with no reading of their own; an earnings row without one does not.
        assert_eq!(readings.len(), 5);
        assert!(readings.get("US:EARN:AAPL").is_none());
        let october = readings.get("US:BLS:NFP:2026-10-02").unwrap();
        assert_eq!(october["release_reading"], Value::Null);
        assert_eq!(
            october["release_reading_blank_reason"]["code"],
            "UNJUDGEABLE"
        );
        let history = &october["history"];
        assert_eq!(history["unit"], "천명");
        let ids: Vec<&str> = history["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            [
                "US:BLS:NFP:2026-08-07",
                "US:BLS:NFP:2026-09-04",
                "US:BLS:NFP:2026-10-02"
            ]
        );
        // No previous value of its own: the release before it.
        let v = &october["versus"];
        assert_eq!(v["previous"], 133.0);
        assert_eq!(v["previous_basis"], "PRIOR_RELEASE");
        assert_eq!(v["prior_release"]["id"], "US:BLS:NFP:2026-09-04");
        assert_eq!(v["change"], -104.0);
        // The producer's previous value of the release comes first.
        let september = readings.get("US:BLS:NFP:2026-09-04").unwrap();
        assert_eq!(september["versus"]["previous"], -23.0);
        assert_eq!(september["versus"]["previous_basis"], "SOURCE_PREVIOUS");
        assert_eq!(september["versus"]["change"], 156.0);
        // The first release has nothing before it.
        let august = readings.get("US:BLS:NFP:2026-08-07").unwrap();
        assert!(august["versus"]["previous"].is_null());
        assert_eq!(
            august["versus"]["change_blank_reason"]["code"],
            "UNJUDGEABLE"
        );
        // Before its release: the newest release before it, no change yet.
        let november = readings.get("US:BLS:NFP:2026-11-06").unwrap();
        assert_eq!(
            november["versus"]["prior_release"]["id"],
            "US:BLS:NFP:2026-10-02"
        );
        assert_eq!(
            november["versus"]["change_blank_reason"]["code"],
            "NOT_READY"
        );
        assert_eq!(november["history"]["rows"].as_array().unwrap().len(), 3);
        // The list rows say the same previous value, with its date (11-02: NFP 11-06 showed none).
        let rows = data["rows"].as_array().unwrap();
        let row = |id: &str| rows.iter().find(|r| r["id"] == id).unwrap();
        let previous = &row("US:BLS:NFP:2026-11-06")["previous"];
        assert_eq!(previous["value"], 29.0);
        assert_eq!(previous["basis"], "PRIOR_RELEASE");
        assert_eq!(previous["date"], "2026-10-02");
        assert_eq!(previous["release_id"], "US:BLS:NFP:2026-10-02");
        assert!(previous.get("value_blank_reason").is_none());
        let previous = &row("US:BLS:NFP:2026-10-02")["previous"];
        assert_eq!(previous["value"], 133.0);
        assert_eq!(previous["date"], "2026-09-04");
        // The source's own previous value stays, without a basis; the first release keeps null.
        assert_eq!(
            row("US:BLS:NFP:2026-09-04")["previous"],
            json!({"value": -23.0})
        );
        assert!(row("US:BLS:NFP:2026-08-07")["previous"]["value"].is_null());
        assert!(row("KR:MACRO:CPI:2026-11-03")["previous"].is_null());
        // An indicator with no release in the window says so.
        let kr = readings.get("KR:MACRO:CPI:2026-11-03").unwrap();
        assert_eq!(kr["history"]["rows"], json!([]));
        assert_eq!(kr["history"]["rows_blank_reason"]["code"], "NOT_READY");
        assert_eq!(kr["history"]["unit_blank_reason"]["code"], "UNJUDGEABLE");
        assert!(blank::reasonless_nulls(&october["versus"]).is_empty());
        assert!(blank::reasonless_nulls(&october["history"]).is_empty());
        assert!(blank::reasonless_nulls(&kr["history"]).is_empty());
    }
}
