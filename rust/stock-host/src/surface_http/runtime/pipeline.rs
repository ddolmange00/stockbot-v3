//! The pre-open pipeline of a candidate ledger's session — what ran, what runs now and what is
//! scheduled next, each from its own record — the ledger's `pipeline` block (`ui.ai_selection.v1`,
//! OVERHAUL-1103 O-23; 정민님 2026-11-04 08:00 "장전이라 후보가 없으면 … 아직 오늘 후보 검색 안함. n시n분에
//! 후보 스캔 예정, 스캔중, 이런식으로 떠야하지 않아?").
//!
//! | step | scheduled | ran |
//! |---|---|---|
//! | `SCAN` KR — the morning chain (D1 ingest → setup facts → screen inputs → … → core screen, `scripts/ops/bin/kr-morning-chain.cmd`) | the triggers of the registered task `STOCK Ingest D1 KR morning` ([`TASK_SCAN_KR`]) | the chain's own log `data/state/logs/kr_morning_chain.log`: the session day's last `start`, each step's exit after it, `done exit N` · `S not yet published` (the board is not out — the next trigger retries) · `D1 ingest failed` |
//! | `SCAN` US — the D1 ingest the runner's scan reads ([`TASK_SCAN_US`]) | its task's triggers | not logged as a chain: the card rows say what the runner stated (`cards`) |
//! | `cards` — the runner's card rows of the session | — | `candidate_day` of the market and session: rows, the first stated, the last updated (the runner's own record — written whenever a card moves) |
//! | `AI` — the AI final selection | the triggers of `STOCK AI select KR morning` · `STOCK AI select US` ([`TASK_AI_KR`] · [`TASK_AI_US`]) — the task the scheduler runs, not the config's prose (`config/ai_selection.v1.json` `schedule` says the same in words; the US task is moved with daylight saving by `us_task_clock`) | the batch's store: the newest finished run (status, start, end), a newer one running, the deadline |
//! | `BATCH` — the runner's pre-open order batch | the runner's own rule on the session's calendar: the pre-open window's close (the regular open) − `KR_BATCH_LEAD_NS` (15 min) · `US_BATCH_LEAD_NS` (65 min) (`composition::runner::resting`) | — the instant passed or not |
//!
//! A task is read from the scheduler's own definition (`%SystemRoot%\System32\Tasks\STOCK\<name>`,
//! UTF-16 XML — `StartBoundary`, `Enabled`, `ScheduleByDay` · `ScheduleByWeek`); a boundary with no
//! offset is the desk host's (KST). A task that does not read, is disabled or has no enabled
//! trigger says so — never an invented time. The scheduled instants are the triggers' on the
//! session's market-local date; `next_at` the first trigger after now. Nothing here decides.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::{
    DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeZone,
    Weekday,
};
use serde_json::{Value, json};
use stock_domain::market::MarketId;

use crate::surface_http::blank;

/// The KR scan's task (the morning chain).
pub const TASK_SCAN_KR: &str = "STOCK Ingest D1 KR morning";
/// The US scan's task (the D1 ingest the runner's scan reads).
pub const TASK_SCAN_US: &str = "STOCK Ingest D1 US";
/// The KR AI selection's task.
pub const TASK_AI_KR: &str = "STOCK AI select KR morning";
/// The US AI selection's task.
pub const TASK_AI_US: &str = "STOCK AI select US";
/// The KR morning chain's log below the repository root.
pub const CHAIN_LOG_KR: &str = "data/state/logs/kr_morning_chain.log";

/// The scheduler's folder of the desk's tasks: `STOCK_TASKS_DIR`, else
/// `%SystemRoot%\System32\Tasks\STOCK`; `None` = neither (not Windows).
pub fn tasks_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("STOCK_TASKS_DIR") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("SystemRoot").map(|root| {
        PathBuf::from(root)
            .join("System32")
            .join("Tasks")
            .join("STOCK")
    })
}

/// When a trigger fires.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Days {
    /// Every `n` days from the start date.
    Daily(i64),
    /// On these weekdays.
    Weekly(BTreeSet<u32>),
    /// Once, on the start date.
    Once,
}

/// One enabled trigger of a task.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Trigger {
    start: NaiveDate,
    at: NaiveTime,
    offset: FixedOffset,
    days: Days,
}

/// A registered task as the scheduler defines it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    /// The task's name.
    pub name: String,
    /// The task itself is enabled (`Settings/Enabled`).
    pub enabled: bool,
    triggers: Vec<Trigger>,
}

/// The text of a task file (UTF-16 with its byte-order mark, as the scheduler writes it, or UTF-8).
fn decode(bytes: &[u8]) -> String {
    let utf16 = |bytes: &[u8], le: bool| {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, true),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, false),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// The text between `<tag>` and `</tag>` of the first such element in `xml`.
fn element<'x>(xml: &'x str, tag: &str) -> Option<&'x str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = start + xml[start..].find(&close)?;
    Some(&xml[start..end])
}

/// Every `<tag>…</tag>` element body in `xml`, in order.
fn elements<'x>(xml: &'x str, tag: &str) -> Vec<&'x str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(at) = rest.find(&open) {
        let body = &rest[at + open.len()..];
        let Some(end) = body.find(&close) else { break };
        out.push(&body[..end]);
        rest = &body[end + close.len()..];
    }
    out
}

/// The desk host's offset — a boundary with none is local time (KST).
fn host_offset() -> FixedOffset {
    FixedOffset::east_opt(9 * 3_600).expect("KST")
}

/// A task file's text (module doc), or why it does not read.
fn parse(name: &str, xml: &str) -> Result<Task, String> {
    let settings = element(xml, "Settings").unwrap_or("");
    // `Settings/Enabled` is the task's own switch (absent = enabled).
    let enabled = element(settings, "Enabled").is_none_or(|v| v.trim() != "false");
    let triggers_xml = element(xml, "Triggers")
        .ok_or_else(|| format!("작업 '{name}' 정의에 Triggers 없음"))?;
    let mut triggers = Vec::new();
    for (kind, body) in elements(triggers_xml, "CalendarTrigger")
        .into_iter()
        .map(|b| ("calendar", b))
        .chain(
            elements(triggers_xml, "TimeTrigger")
                .into_iter()
                .map(|b| ("time", b)),
        )
    {
        if element(body, "Enabled").is_some_and(|v| v.trim() == "false") {
            continue;
        }
        let Some(boundary) = element(body, "StartBoundary").map(str::trim) else {
            continue;
        };
        let (start, at, offset) = match DateTime::parse_from_rfc3339(boundary) {
            Ok(at) => (at.date_naive(), at.time(), *at.offset()),
            Err(_) => {
                let local = NaiveDateTime::parse_from_str(boundary, "%Y-%m-%dT%H:%M:%S")
                    .map_err(|e| format!("작업 '{name}' 시작 시각 {boundary:?} — {e}"))?;
                (local.date(), local.time(), host_offset())
            }
        };
        let days = if kind == "time" {
            Days::Once
        } else if let Some(week) = element(body, "ScheduleByWeek") {
            let names = [
                ("Monday", Weekday::Mon),
                ("Tuesday", Weekday::Tue),
                ("Wednesday", Weekday::Wed),
                ("Thursday", Weekday::Thu),
                ("Friday", Weekday::Fri),
                ("Saturday", Weekday::Sat),
                ("Sunday", Weekday::Sun),
            ];
            let set: BTreeSet<u32> = names
                .iter()
                .filter(|(word, _)| week.contains(&format!("<{word}")))
                .map(|(_, day)| day.num_days_from_monday())
                .collect();
            Days::Weekly(set)
        } else if let Some(day) = element(body, "ScheduleByDay") {
            let every = element(day, "DaysInterval")
                .and_then(|v| v.trim().parse::<i64>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(1);
            Days::Daily(every)
        } else {
            Days::Once
        };
        triggers.push(Trigger {
            start,
            at,
            offset,
            days,
        });
    }
    Ok(Task {
        name: name.to_owned(),
        enabled,
        triggers,
    })
}

/// The task `name` of the scheduler folder `dir`, or why it does not read.
pub fn read_task(dir: Option<&Path>, name: &str) -> Result<Task, String> {
    let Some(dir) = dir else {
        return Err("작업 스케줄러 폴더를 알 수 없음(SystemRoot 없음 — Windows 가 아님)".into());
    };
    let path = dir.join(name);
    let bytes = std::fs::read(&path)
        .map_err(|e| format!("예약 작업 '{name}' 정의를 읽지 못함({}) — {e}", path.display()))?;
    parse(name, &decode(&bytes))
}

impl Task {
    /// The trigger instants (ns) whose date in `tz` is `date`, ascending.
    fn on(&self, date: NaiveDate, market: MarketId) -> Vec<i64> {
        let tz = stock_data::calendar::session::market_tz(market);
        let mut out: Vec<i64> = Vec::new();
        for trigger in &self.triggers {
            for shift in -1..=1 {
                let Some(day) = date.checked_add_signed(Duration::days(shift)) else {
                    continue;
                };
                if !trigger.fires_on(day) {
                    continue;
                }
                let Some(at) = trigger
                    .offset
                    .from_local_datetime(&day.and_time(trigger.at))
                    .single()
                    .and_then(|at| at.timestamp_nanos_opt())
                else {
                    continue;
                };
                if tz.timestamp_nanos(at).date_naive() == date {
                    out.push(at);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The first trigger instant after `now_ns` within two weeks, `None` = none.
    fn next_after(&self, now_ns: i64) -> Option<i64> {
        let today = DateTime::from_timestamp_nanos(now_ns)
            .with_timezone(&host_offset())
            .date_naive();
        let mut best: Option<i64> = None;
        for trigger in &self.triggers {
            for shift in -1..=14 {
                let Some(day) = today.checked_add_signed(Duration::days(shift)) else {
                    continue;
                };
                if !trigger.fires_on(day) {
                    continue;
                }
                if let Some(at) = trigger
                    .offset
                    .from_local_datetime(&day.and_time(trigger.at))
                    .single()
                    .and_then(|at| at.timestamp_nanos_opt())
                    .filter(|at| *at > now_ns)
                {
                    best = Some(best.map_or(at, |b| b.min(at)));
                }
            }
        }
        best
    }
}

impl Trigger {
    /// Whether the trigger fires on `day` (its own offset's date).
    fn fires_on(&self, day: NaiveDate) -> bool {
        if day < self.start {
            return false;
        }
        match &self.days {
            Days::Daily(every) => (day - self.start).num_days() % every == 0,
            Days::Weekly(set) => set.contains(&day.weekday().num_days_from_monday()),
            Days::Once => day == self.start,
        }
    }
}

/// The schedule of `task` for the session `date`: `(scheduled instants that day, next after now,
/// why none)`.
fn schedule(
    task: &Result<Task, String>,
    date: NaiveDate,
    market: MarketId,
    now_ns: i64,
) -> (Vec<i64>, Option<i64>, Option<String>) {
    match task {
        Err(why) => (Vec::new(), None, Some(why.clone())),
        Ok(task) if !task.enabled => (
            Vec::new(),
            None,
            Some(format!("예약 작업 '{}' 이 꺼져 있음(Disabled)", task.name)),
        ),
        Ok(task) if task.triggers.is_empty() => (
            Vec::new(),
            None,
            Some(format!("예약 작업 '{}' 에 켜진 트리거 없음", task.name)),
        ),
        Ok(task) => {
            let on = task.on(date, market);
            let why = on.is_empty().then(|| {
                format!(
                    "예약 작업 '{}' 이 {date} 에는 돌지 않음(그날 트리거 없음)",
                    task.name
                )
            });
            (on, task.next_after(now_ns), why)
        }
    }
}

/// What the KR morning chain's log says of one day (module doc).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chain {
    /// No line of the day.
    None,
    /// Started, not finished: the last step that finished (label, exit).
    Running {
        started_ns: i64,
        last: Option<(String, i32)>,
    },
    /// Finished: its exit code, the first failing step's label when one failed.
    Done {
        started_ns: Option<i64>,
        done_ns: i64,
        exit: i32,
        failed: Option<String>,
    },
    /// The board of the session before was not published yet (exit 5): the next trigger retries.
    Waiting { started_ns: i64, at_ns: i64 },
    /// The D1 ingest failed: the dependents were skipped.
    Failed { started_ns: i64, at_ns: i64 },
}

/// One log line `[YYYY-MM-DD H:MM:SS.cc] [kr_morning_chain] message` → `(instant, message)` (the
/// host's local time, KST).
fn chain_line(line: &str) -> Option<(NaiveDate, i64, &str)> {
    let rest = line.strip_prefix('[')?;
    let (stamp, rest) = rest.split_once(']')?;
    let message = rest.trim_start().strip_prefix("[kr_morning_chain]")?.trim();
    let mut parts = stamp.split_whitespace();
    let date = NaiveDate::parse_from_str(parts.next()?, "%Y-%m-%d").ok()?;
    let clock = parts.next()?;
    let (hour, tail) = clock.split_once(':')?;
    let time =
        NaiveTime::parse_from_str(&format!("{:0>2}:{tail}", hour.trim()), "%H:%M:%S%.f").ok()?;
    let at = host_offset()
        .from_local_datetime(&date.and_time(time))
        .single()?
        .timestamp_nanos_opt()?;
    Some((date, at, message))
}

/// The chain log's story of `date` (module doc) from the log's text.
pub fn chain_of(text: &str, date: NaiveDate) -> Chain {
    let mut state = Chain::None;
    for (day, at, message) in text.lines().filter_map(chain_line) {
        if day != date {
            continue;
        }
        if message == "start" {
            state = Chain::Running {
                started_ns: at,
                last: None,
            };
            continue;
        }
        let started = match &state {
            Chain::Running { started_ns, .. }
            | Chain::Waiting { started_ns, .. }
            | Chain::Failed { started_ns, .. } => Some(*started_ns),
            Chain::Done { started_ns, .. } => *started_ns,
            Chain::None => None,
        };
        if let Some(code) = message.strip_prefix("done exit ") {
            let failed = match &state {
                Chain::Running {
                    last: Some((label, exit)),
                    ..
                } if *exit != 0 => Some(label.clone()),
                _ => None,
            };
            state = Chain::Done {
                started_ns: started,
                done_ns: at,
                exit: code.trim().parse().unwrap_or(-1),
                failed,
            };
        } else if message.starts_with("S not yet published") {
            state = Chain::Waiting {
                started_ns: started.unwrap_or(at),
                at_ns: at,
            };
        } else if message.starts_with("D1 ingest failed") {
            state = Chain::Failed {
                started_ns: started.unwrap_or(at),
                at_ns: at,
            };
        } else if message.starts_with("already done today") {
            // A later trigger of a day already done: the day stays done.
        } else if let Some((label, code)) = message.rsplit_once(" exit ")
            && let Chain::Running { last, .. } = &mut state
            && let Ok(code) = code.trim().parse::<i32>()
        {
            // The first failing step stays named (the chain goes on past it).
            if last.as_ref().is_none_or(|(_, exit)| *exit == 0) {
                *last = Some((label.to_owned(), code));
            }
        }
    }
    state
}

fn at(ns: i64) -> Value {
    crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000)).map_or(Value::Null, Value::String)
}

fn ats(list: &[i64]) -> Value {
    Value::Array(list.iter().map(|ns| at(*ns)).collect())
}

/// The runner's card rows of the session (module doc, `cards`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cards {
    /// Rows of the market and session.
    pub rows: i64,
    /// The first stated (`first_seen_ns`).
    pub first_ns: Option<i64>,
    /// The last updated (`updated_ns`).
    pub last_ns: Option<i64>,
}

/// The AI side of the session as the ledger read it.
#[derive(Clone, Debug, Default)]
pub struct AiRun {
    /// The newest finished run: status, start, end (µs).
    pub finished: Option<(String, i64, Option<i64>)>,
    /// A newer one running: its start (µs).
    pub running_since_us: Option<i64>,
    /// A newer one stopped with no end: its start (µs).
    pub stalled_since_us: Option<i64>,
    /// The deadline (µs).
    pub deadline_us: Option<i64>,
}

/// Inputs of one pipeline block.
pub struct Inputs<'a> {
    /// The repository root.
    pub root: &'a Path,
    /// `KR` · `US`.
    pub market: &'static str,
    /// The answer's session.
    pub session: NaiveDate,
    /// The read's instant.
    pub now_ns: i64,
    /// The scheduler's folder ([`tasks_dir`]).
    pub tasks: Option<&'a Path>,
    /// The runner's card rows of the session, or why they do not read.
    pub cards: Result<Cards, String>,
    /// The AI run of the session.
    pub ai: AiRun,
    /// The runner's pre-open batch instant of the session, or why none.
    pub batch: Result<i64, String>,
}

/// The `pipeline` block (module doc).
pub fn block(i: &Inputs<'_>) -> Value {
    let id = if i.market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let now = i.now_ns;
    // ── scan ──
    let scan_task = if id == MarketId::Kr {
        TASK_SCAN_KR
    } else {
        TASK_SCAN_US
    };
    let task = read_task(i.tasks, scan_task);
    let (scheduled, next, sched_why) = schedule(&task, i.session, id, now);
    let mut scan = json!({
        "step": "SCAN",
        "task": scan_task,
        "scheduled": ats(&scheduled),
        "next_at": next.map(at),
        "started_at": null,
        "done_at": null,
        "detail": null,
        "exit": null,
    });
    let first_scheduled = scheduled.first().copied();
    // Nothing ran yet: before the day's first trigger, past it with no record, or no trigger
    // that day at all.
    let not_yet = |first: Option<i64>| match first {
        Some(first) if now < first => "BEFORE",
        Some(_) => "NOT_RUN",
        None => "NONE",
    };
    let mut scan_why: Option<String> = None;
    if id == MarketId::Kr {
        let path = i.root.join(CHAIN_LOG_KR);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                // The log's tail is enough: a day is a few dozen lines.
                let tail = &text[text.len().saturating_sub(64 * 1024)..];
                let tail = tail.find('\n').map_or(tail, |at| &tail[at + 1..]);
                match chain_of(tail, i.session) {
                    Chain::None => {
                        scan["state"] = json!(not_yet(first_scheduled));
                        scan_why = Some(format!("후보 스캔(아침 사슬) 기록에 {} 줄 없음", i.session));
                    }
                    Chain::Running { started_ns, last } => {
                        scan["state"] = json!("RUNNING");
                        scan["started_at"] = at(started_ns);
                        scan["detail"] = last.map_or(json!("일봉 적재"), |(label, _)| {
                            json!(format!("{label} 끝남"))
                        });
                    }
                    Chain::Done {
                        started_ns,
                        done_ns,
                        exit,
                        failed,
                    } => {
                        scan["state"] = json!(if exit == 0 || exit == 4 { "DONE" } else { "FAILED" });
                        scan["started_at"] = started_ns.map_or(Value::Null, at);
                        scan["done_at"] = at(done_ns);
                        scan["exit"] = json!(exit);
                        scan["detail"] = match (exit, failed) {
                            (0, _) => Value::Null,
                            (4, _) => json!("일봉 일부 종목 빠짐(exit 4) — 나머지 단계는 돎"),
                            (_, Some(label)) => json!(format!("{label} 실패")),
                            (code, None) => json!(format!("exit {code}")),
                        };
                    }
                    Chain::Waiting { started_ns, at_ns } => {
                        scan["state"] = json!("WAITING");
                        scan["started_at"] = at(started_ns);
                        scan["done_at"] = at(at_ns);
                        scan["detail"] = json!("전 세션 일봉이 아직 안 나옴 — 다음 예약 시각에 다시");
                    }
                    Chain::Failed { started_ns, at_ns } => {
                        scan["state"] = json!("FAILED");
                        scan["started_at"] = at(started_ns);
                        scan["done_at"] = at(at_ns);
                        scan["detail"] = json!("일봉 적재 실패 — 뒤 단계 건너뜀");
                    }
                }
            }
            Err(e) => {
                scan["state"] = json!("UNKNOWN");
                scan_why = Some(format!("후보 스캔 기록({CHAIN_LOG_KR})을 읽지 못함 — {e}"));
            }
        }
    } else {
        // The US scan is the runner's on the D1 the ingest lands: its card rows say what it stated.
        scan["state"] = json!(match &i.cards {
            Ok(cards) if cards.rows > 0 => "DONE",
            _ => not_yet(first_scheduled),
        });
        if let Ok(cards) = &i.cards
            && let Some(last) = cards.last_ns
        {
            scan["done_at"] = at(last);
        }
        scan_why = Some("미장 스캔은 사슬 기록이 없음 — 러너 카드 행(cards)이 진술한 것".into());
    }
    let scan_reason = |key: &str| -> Value {
        match key {
            "scheduled" | "next_at" => sched_why
                .clone()
                .map_or(blank::not_applicable("다음 예약 없음(2주 안)"), |why| {
                    blank::unjudgeable(why, "작업 스케줄러 정의", "값 없음")
                }),
            "started_at" | "done_at" | "detail" | "exit" => blank::not_applicable(
                scan_why
                    .clone()
                    .unwrap_or_else(|| "이 단계에 해당 없음".to_owned()),
            ),
            _ => blank::not_applicable("해당 없음"),
        }
    };
    blank::reason_nulls(&mut scan, scan_reason);
    // ── cards ──
    let cards = match &i.cards {
        Ok(cards) => {
            let mut out = json!({
                "rows": cards.rows,
                "first_at": cards.first_ns.map(at),
                "last_at": cards.last_ns.map(at),
            });
            blank::reason_nulls(&mut out, |_| {
                blank::not_applicable(format!("{} {} 러너 카드 행 없음", i.market, i.session))
            });
            out
        }
        Err(why) => json!({"rows": null, "rows_blank_reason": blank::unjudgeable(why.clone(), "runtime.sqlite candidate_day", "값 없음")}),
    };
    // ── AI ──
    let ai_task = if id == MarketId::Kr {
        TASK_AI_KR
    } else {
        TASK_AI_US
    };
    let task = read_task(i.tasks, ai_task);
    let (scheduled, next, ai_sched_why) = schedule(&task, i.session, id, now);
    let us = |v: i64| at(v.saturating_mul(1_000));
    let (state, started, done, status) = match (&i.ai.finished, i.ai.running_since_us, i.ai.stalled_since_us) {
        (_, Some(since), _) => ("RUNNING", Some(since), None, None),
        (_, None, Some(since)) => ("STALLED", Some(since), None, None),
        (Some((status, start, end)), None, None) => (
            if status == "FAILED" { "FAILED" } else { "DONE" },
            Some(*start),
            *end,
            Some(status.clone()),
        ),
        (None, None, None) => (not_yet(scheduled.first().copied()), None, None, None),
    };
    let mut ai = json!({
        "step": "AI",
        "task": ai_task,
        "state": state,
        "scheduled": ats(&scheduled),
        "next_at": next.map(at),
        "started_at": started.map(us),
        "done_at": done.map(us),
        "status": status,
        "deadline_at": i.ai.deadline_us.map(us),
    });
    blank::reason_nulls(&mut ai, |key| match key {
        "scheduled" | "next_at" => ai_sched_why
            .clone()
            .map_or(blank::not_applicable("다음 예약 없음(2주 안)"), |why| {
                blank::unjudgeable(why, "작업 스케줄러 정의", "값 없음")
            }),
        "deadline_at" => blank::unjudgeable("AI 선정 마감을 설정에서 읽지 못함", "config/ai_selection.v1.json deadline", "값 없음"),
        _ => blank::not_applicable(format!("{} {} AI 선정 실행 기록 없음", i.market, i.session)),
    });
    // ── batch ──
    let mut batch = match &i.batch {
        Ok(at_ns) => json!({
            "step": "BATCH",
            "state": if now < *at_ns { "BEFORE" } else { "DONE" },
            "scheduled": [at(*at_ns)],
            "rule": if id == MarketId::Kr { "정규장 개장 15분 전(러너 KR_BATCH_LEAD_NS)" } else { "정규장 개장 65분 전(러너 US_BATCH_LEAD_NS)" },
        }),
        Err(why) => json!({"step": "BATCH", "state": "NONE", "scheduled": [], "rule": null, "why": why}),
    };
    blank::reason_nulls(&mut batch, |_| blank::not_applicable("이 세션에 장전 일괄 없음"));
    json!({
        "session": i.session.format("%Y-%m-%d").to_string(),
        "now": at(now),
        "steps": [scan, ai, batch],
        "cards": cards,
    })
}
