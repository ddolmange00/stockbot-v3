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
    let triggers_xml =
        element(xml, "Triggers").ok_or_else(|| format!("작업 '{name}' 정의에 Triggers 없음"))?;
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
        return Err(
            "작업 스케줄러 폴더 경로 없음(SystemRoot 환경 변수 없음 — Windows 가 아님)".into(),
        );
    };
    let path = dir.join(name);
    let bytes = std::fs::read(&path).map_err(|e| {
        format!(
            "예약 작업 '{name}' 정의를 읽지 못함({}) — {e}",
            path.display()
        )
    })?;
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

/// [`schedule`] of the US scan's ingest for the session `date`: the last trigger on one of the
/// four ET dates before it (a Monday's is Friday evening's).
fn schedule_before(
    task: &Result<Task, String>,
    date: NaiveDate,
    now_ns: i64,
) -> (Vec<i64>, Option<i64>, Option<String>) {
    let (_, next, why) = schedule(task, date, MarketId::Us, now_ns);
    let Ok(task) = task else {
        return (Vec::new(), next, why);
    };
    if why.as_deref().is_some_and(|w| !w.contains("돌지 않음")) {
        return (Vec::new(), next, why);
    }
    let last = (1..=4)
        .filter_map(|back| date.checked_sub_signed(Duration::days(back)))
        .flat_map(|day| task.on(day, MarketId::Us))
        .max();
    match last {
        Some(at) => (vec![at], next, None),
        None => (
            Vec::new(),
            next,
            Some(format!(
                "예약 작업 '{}' 이 {date} 세션 전 나흘 안에 돌지 않음",
                task.name
            )),
        ),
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
    crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000))
        .map_or(Value::Null, Value::String)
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
    // KR: the morning chain runs on the session's own morning. US: the session's scan reads the
    // D1 the ingest lands after the session before closed (07:15 KST = the ET evening before) —
    // the last trigger before the session's ET date, never the one after its own close.
    let (scheduled, next, sched_why) = if id == MarketId::Kr {
        schedule(&task, i.session, id, now)
    } else {
        schedule_before(&task, i.session, now)
    };
    let mut scan = json!({
        "step": "SCAN",
        "task": scan_task,
        "scheduled": ats(&scheduled),
        "schedule_why": sched_why.clone(),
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
                // The log's tail is enough (a day is a few dozen lines); a tail that starts
                // inside a line drops that line.
                let cut = bytes.len().saturating_sub(64 * 1024);
                let mut tail = &bytes[cut..];
                if cut > 0
                    && let Some(at) = tail.iter().position(|b| *b == b'\n')
                {
                    tail = &tail[at + 1..];
                }
                let text = String::from_utf8_lossy(tail);
                match chain_of(&text, i.session) {
                    Chain::None => {
                        scan["state"] = json!(not_yet(first_scheduled));
                        scan_why =
                            Some(format!("후보 스캔(아침 사슬) 기록에 {} 줄 없음", i.session));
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
                        scan["state"] = json!(if exit == 0 || exit == 4 {
                            "DONE"
                        } else {
                            "FAILED"
                        });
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
                        scan["detail"] =
                            json!("전 세션 일봉이 아직 안 나옴 — 다음 예약 시각에 다시");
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
            "schedule_why" => blank::not_applicable("그날 예약 시각 있음"),
            "scheduled" | "next_at" => sched_why.clone().map_or(
                blank::not_applicable("다음 예약 없음(2주 안)"),
                |why| blank::unjudgeable(why, "작업 스케줄러 정의", "값 없음"),
            ),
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
        Err(why) => {
            json!({"rows": null, "rows_blank_reason": blank::unjudgeable(why.clone(), "runtime.sqlite candidate_day", "값 없음")})
        }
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
    let (state, started, done, status) =
        match (&i.ai.finished, i.ai.running_since_us, i.ai.stalled_since_us) {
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
        "schedule_why": ai_sched_why.clone(),
        "next_at": next.map(at),
        "started_at": started.map(us),
        "done_at": done.map(us),
        "status": status,
        "deadline_at": i.ai.deadline_us.map(us),
    });
    blank::reason_nulls(&mut ai, |key| match key {
        "schedule_why" => blank::not_applicable("그날 예약 시각 있음"),
        "scheduled" | "next_at" => ai_sched_why.clone().map_or(
            blank::not_applicable("다음 예약 없음(2주 안)"),
            |why| blank::unjudgeable(why, "작업 스케줄러 정의", "값 없음"),
        ),
        "deadline_at" => blank::unjudgeable(
            "AI 선정 마감을 설정에서 읽지 못함",
            "config/ai_selection.v1.json deadline",
            "값 없음",
        ),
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
        Err(why) => {
            json!({"step": "BATCH", "state": "NONE", "scheduled": [], "rule": null, "why": why})
        }
    };
    blank::reason_nulls(&mut batch, |_| {
        blank::not_applicable("이 세션에 장전 일괄 없음")
    });
    json!({
        "session": i.session.format("%Y-%m-%d").to_string(),
        "now": at(now),
        "steps": [scan, ai, batch],
        "cards": cards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kst(date: &str, h: u32, m: u32) -> i64 {
        host_offset()
            .from_local_datetime(
                &NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .expect("date")
                    .and_hms_opt(h, m, 0)
                    .expect("time"),
            )
            .single()
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns")
    }

    fn day(text: &str) -> NaiveDate {
        NaiveDate::parse_from_str(text, "%Y-%m-%d").expect("date")
    }

    /// The scheduler's file: UTF-16 LE with its mark, as Windows writes `System32\Tasks`.
    fn utf16(text: &str) -> Vec<u8> {
        let mut out = vec![0xFF, 0xFE];
        for unit in text.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    /// The live `STOCK Ingest D1 KR morning` (read 2026-11-04): two daily triggers, 08:15 and 09:20.
    const CHAIN_TASK: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>2026-09-29T08:15:00+09:00</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByDay>
        <DaysInterval>1</DaysInterval>
      </ScheduleByDay>
    </CalendarTrigger>
    <CalendarTrigger>
      <StartBoundary>2026-09-29T09:20:00+09:00</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByDay>
        <DaysInterval>1</DaysInterval>
      </ScheduleByDay>
    </CalendarTrigger>
  </Triggers>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>C:\stock\bin\stock-launch.exe</Command>
      <Arguments>C:\stock\bin\kr-morning-chain.cmd</Arguments>
    </Exec>
  </Actions>
</Task>"#;

    /// `STOCK AI select KR morning` as `register-g4-tasks.ps1` writes it: Mon–Fri 08:33, no offset
    /// (the host's local time).
    const AI_TASK: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2">
  <Triggers>
    <CalendarTrigger>
      <StartBoundary>2026-11-03T08:33:00</StartBoundary>
      <ScheduleByWeek>
        <DaysOfWeek><Monday /><Tuesday /><Wednesday /><Thursday /><Friday /></DaysOfWeek>
        <WeeksInterval>1</WeeksInterval>
      </ScheduleByWeek>
    </CalendarTrigger>
  </Triggers>
  <Settings><Enabled>true</Enabled></Settings>
</Task>"#;

    struct Scratch(PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(tag: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!(
            "pipeline-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("tasks")).expect("tasks");
        std::fs::create_dir_all(dir.join("data/state/logs")).expect("logs");
        std::fs::write(dir.join("tasks").join(TASK_SCAN_KR), utf16(CHAIN_TASK)).expect("chain");
        std::fs::write(dir.join("tasks").join(TASK_AI_KR), utf16(AI_TASK)).expect("ai");
        Scratch(dir)
    }

    #[test]
    fn a_task_reads_its_triggers_from_the_schedulers_file() {
        let s = scratch("task");
        let dir = s.0.join("tasks");
        let chain = read_task(Some(&dir), TASK_SCAN_KR).expect("chain");
        assert!(chain.enabled);
        assert_eq!(
            chain.on(day("2026-11-04"), MarketId::Kr),
            [kst("2026-11-04", 8, 15), kst("2026-11-04", 9, 20)]
        );
        assert_eq!(
            chain.next_after(kst("2026-11-04", 7, 0)),
            Some(kst("2026-11-04", 8, 15))
        );
        assert_eq!(
            chain.next_after(kst("2026-11-04", 10, 0)),
            Some(kst("2026-11-05", 8, 15))
        );
        let ai = read_task(Some(&dir), TASK_AI_KR).expect("ai");
        assert_eq!(
            ai.on(day("2026-11-04"), MarketId::Kr),
            [kst("2026-11-04", 8, 33)]
        );
        // Saturday: no trigger, and the next is Monday's.
        assert!(ai.on(day("2026-11-07"), MarketId::Kr).is_empty());
        assert_eq!(
            ai.next_after(kst("2026-11-07", 9, 0)),
            Some(kst("2026-11-09", 8, 33))
        );
        let (on, _, why) = schedule(&Ok(ai.clone()), day("2026-11-07"), MarketId::Kr, 0);
        assert!(on.is_empty() && why.expect("why").contains("돌지 않음"));
        // Disabled, missing: said, never a time.
        let off = Task {
            enabled: false,
            ..ai
        };
        let (on, next, why) = schedule(&Ok(off), day("2026-11-04"), MarketId::Kr, 0);
        assert!(on.is_empty() && next.is_none() && why.expect("why").contains("꺼져"));
        assert!(
            read_task(Some(&dir), "STOCK Nope")
                .expect_err("missing")
                .contains("STOCK Nope")
        );
        assert!(read_task(None, TASK_AI_KR).is_err());
        // The US scan's ingest (Mon–Fri 07:15 KST = 17:15 ET the evening before): US session
        // 11-04's is 11-03's 17:15 ET — never the run after the session's own close.
        let us = parse(
            TASK_SCAN_US,
            &AI_TASK.replace("2026-11-03T08:33:00", "2026-09-29T07:15:00+09:00"),
        )
        .expect("us");
        let et = |date: &str, h: u32, m: u32| {
            FixedOffset::west_opt(5 * 3_600)
                .expect("est")
                .from_local_datetime(&day(date).and_hms_opt(h, m, 0).expect("time"))
                .single()
                .expect("instant")
                .timestamp_nanos_opt()
                .expect("ns")
        };
        let (on, _, why) = schedule_before(&Ok(us.clone()), day("2026-11-04"), 0);
        assert_eq!((on, why), (vec![et("2026-11-03", 17, 15)], None));
    }

    /// The chain log of 11-04 up to 08:17 (the live log's lines): running, the last step named;
    /// then done; a later `already done today` keeps it done; an unpublished board waits.
    #[test]
    fn the_chain_log_says_what_ran() {
        let log = "\
[2026-11-03  8:27:23.95] [kr_morning_chain] done exit 0
[2026-11-04  8:15:01.43] [kr_morning_chain] start
[2026-11-04  8:15:29.10] [kr_morning_chain] 1 ingest-daily KR exit 0
[2026-11-04  8:15:37.19] [kr_morning_chain] 1b kr regular_session_values exit 0
[2026-11-04  8:17:50.97] [kr_morning_chain] 4b options_chain exit 0
";
        assert_eq!(chain_of(log, day("2026-11-05")), Chain::None);
        match chain_of(log, day("2026-11-04")) {
            Chain::Running { started_ns, last } => {
                assert_eq!(started_ns, kst("2026-11-04", 8, 15) + 1_430_000_000);
                assert_eq!(last, Some(("4b options_chain".to_owned(), 0)));
            }
            other => panic!("{other:?}"),
        }
        let done = format!(
            "{log}[2026-11-04  8:27:20.00] [kr_morning_chain] 8 universe stage exit 7\n\
             [2026-11-04  8:27:21.00] [kr_morning_chain] done exit 0\n\
             [2026-11-04  9:20:01.52] [kr_morning_chain] already done today (2026-11-04) - nothing to redo\n"
        );
        match chain_of(&done, day("2026-11-04")) {
            Chain::Done { done_ns, exit, .. } => {
                assert_eq!(exit, 0);
                assert_eq!(done_ns, kst("2026-11-04", 8, 27) + 21_000_000_000);
            }
            other => panic!("{other:?}"),
        }
        let waiting = "[2026-11-04  8:15:01.43] [kr_morning_chain] start\n\
             [2026-11-04  8:15:05.00] [kr_morning_chain] 1 ingest-daily KR exit 5\n\
             [2026-11-04  8:15:05.01] [kr_morning_chain] S not yet published - dependents skipped, the next run retries\n";
        assert!(matches!(
            chain_of(waiting, day("2026-11-04")),
            Chain::Waiting { .. }
        ));
    }

    fn inputs<'a>(s: &'a Scratch, tasks: &'a Path, now: i64, ai: AiRun) -> Inputs<'a> {
        Inputs {
            root: &s.0,
            market: "KR",
            session: day("2026-11-04"),
            now_ns: now,
            tasks: Some(tasks),
            cards: Ok(Cards {
                rows: 65,
                first_ns: Some(kst("2026-11-03", 16, 10)),
                last_ns: Some(kst("2026-11-03", 20, 0)),
            }),
            ai,
            batch: Ok(kst("2026-11-04", 8, 45)),
        }
    }

    fn step<'v>(block: &'v Value, name: &str) -> &'v Value {
        block["steps"]
            .as_array()
            .expect("steps")
            .iter()
            .find(|s| s["step"] == name)
            .expect("step")
    }

    /// The block per state: 08:00 before everything (the scan's 08:15 and 09:20, the AI's 08:33,
    /// the batch's 08:45), 08:17 scanning, 08:35 the AI running, 08:50 all done.
    #[test]
    fn the_block_states_each_step_from_its_record() {
        let s = scratch("block");
        let tasks = s.0.join("tasks");
        let log = s.0.join(CHAIN_LOG_KR);
        std::fs::write(
            &log,
            "[2026-11-03  8:27:23.95] [kr_morning_chain] done exit 0\n",
        )
        .expect("log");
        let at = |ns: i64| super::at(ns);

        let before = block(&inputs(
            &s,
            &tasks,
            kst("2026-11-04", 8, 0),
            AiRun::default(),
        ));
        let scan = step(&before, "SCAN");
        assert_eq!(scan["state"], "BEFORE");
        assert_eq!(
            scan["scheduled"],
            json!([at(kst("2026-11-04", 8, 15)), at(kst("2026-11-04", 9, 20))])
        );
        assert_eq!(scan["next_at"], at(kst("2026-11-04", 8, 15)));
        assert!(scan["started_at"].is_null() && scan["started_at_blank_reason"].is_object());
        let ai = step(&before, "AI");
        assert_eq!(ai["state"], "BEFORE");
        assert_eq!(ai["scheduled"], json!([at(kst("2026-11-04", 8, 33))]));
        let batch = step(&before, "BATCH");
        assert_eq!(batch["state"], "BEFORE");
        assert_eq!(batch["scheduled"], json!([at(kst("2026-11-04", 8, 45))]));
        assert_eq!(before["cards"]["rows"], 65);

        std::fs::write(
            &log,
            "[2026-11-04  8:15:01.43] [kr_morning_chain] start\n\
             [2026-11-04  8:17:50.97] [kr_morning_chain] 4b options_chain exit 0\n",
        )
        .expect("log");
        let scanning = block(&inputs(
            &s,
            &tasks,
            kst("2026-11-04", 8, 18),
            AiRun::default(),
        ));
        let scan = step(&scanning, "SCAN");
        assert_eq!(scan["state"], "RUNNING");
        assert_eq!(
            scan["started_at"],
            at(kst("2026-11-04", 8, 15) + 1_430_000_000)
        );
        assert_eq!(scan["detail"], "4b options_chain 끝남");

        let running = AiRun {
            running_since_us: Some(kst("2026-11-04", 8, 33) / 1_000),
            ..AiRun::default()
        };
        let ai_running = block(&inputs(&s, &tasks, kst("2026-11-04", 8, 35), running));
        assert_eq!(step(&ai_running, "AI")["state"], "RUNNING");
        assert_eq!(
            step(&ai_running, "AI")["started_at"],
            at(kst("2026-11-04", 8, 33))
        );

        std::fs::write(
            &log,
            "[2026-11-04  8:15:01.43] [kr_morning_chain] start\n\
             [2026-11-04  8:27:21.00] [kr_morning_chain] done exit 0\n",
        )
        .expect("log");
        let done = AiRun {
            finished: Some((
                "OK".into(),
                kst("2026-11-04", 8, 33) / 1_000,
                Some(kst("2026-11-04", 8, 41) / 1_000),
            )),
            ..AiRun::default()
        };
        let after = block(&inputs(&s, &tasks, kst("2026-11-04", 8, 50), done));
        assert_eq!(step(&after, "SCAN")["state"], "DONE");
        assert_eq!(
            step(&after, "SCAN")["done_at"],
            at(kst("2026-11-04", 8, 27) + 21_000_000_000)
        );
        assert_eq!(step(&after, "AI")["state"], "DONE");
        assert_eq!(step(&after, "AI")["done_at"], at(kst("2026-11-04", 8, 41)));
        assert_eq!(step(&after, "BATCH")["state"], "DONE");
        // Past the AI's 08:33 with no run: not run — never "before".
        let missed = block(&inputs(
            &s,
            &tasks,
            kst("2026-11-04", 8, 50),
            AiRun::default(),
        ));
        assert_eq!(step(&missed, "AI")["state"], "NOT_RUN");
        assert!(
            blank::reasonless_nulls(&missed).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&missed)
        );
    }
}
