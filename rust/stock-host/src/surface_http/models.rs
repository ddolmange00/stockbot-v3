//! The §14 read models, composed from the importer and the ported rules.
//!
//! Every builder is a pure function of a [`Context`] — the imported sources,
//! the runner process answer and an explicit `now_us` — so a golden pins it.
//! Field names are `plan/UI.md` §14's; a value nobody produces is `null` with
//! the reason in the same object's `blank_reason` (never `0`, `false`, `""`
//! or `"UNKNOWN"`). Every time field is RFC 3339 UTC or `null` + reason.
//!
//! # `ui.index_strip.v1` item rules (§14 판정 순서)
//!
//! 1. `MISSING` — no value (a suspect row included).
//! 2. `CLOSE` — a finished session's value: `kr_index_live` blocks with
//!    `basis` `COMPLETED_DAILY_BAR` or `LAST_MEANINGFUL_CAPTURE`, the
//!    `/api/indices` daily-cache fallback, `us_market.quotes` (the producer
//!    documents them as the previous session's confirmed close), night
//!    futures with `session_state == CLOSED` and the lake's daily closes (VIX,
//!    and USD/KRW when `fx_live` has no rate — [`LakeFeatures::daily_closes`]).
//! 3. `STALE` — a live value whose export or section is `STALE`, whose time is
//!    missing, or whose time is more than 5 minutes old.
//! 4. `LIVE` — otherwise.
//!
//! A value known only by its date (a daily close) carries `trade_date` and
//! `as_of: null`. `change_basis` is the night futures'/perp's own basis; without
//! it their `change`/`change_pct` are withheld. `session` is a backend value
//! only: the row's own `session_state`; a row without one is `null` + reason
//! (the market's session is `ui.market_session.v1`, from the exchange calendar).
//!
//! The US index futures (ES=F / NQ=F) and the VIX term-structure file are gone
//! (2026-10-18): their only source was Yahoo, whose Terms of Service §4 item 9
//! forbid automated collection; VIX is the KIS daily close in the lake.
//!
//! Every item carries `spark`, its small chart (DESK-1101 §5-2): `points` =
//! the last completed session closes (`kind: "CLOSE"`, at most
//! [`SPARK_SESSIONS`], oldest first) of the item's own history — KOSPI ·
//! KOSDAQ the index daily cache the `/api/indices` close reads, USD/KRW · VIX
//! the lake's daily closes, SPY · QQQ · DIA the lake `D1` bars the atlas tree
//! read — then the item's own value as one more point when its date (the
//! trade date, else the market-local date of `as_of`) is later than the last
//! close: `kind: "LIVE"` while the session runs (status `LIVE`), `"CLOSE"` for a
//! finished session's value the history does not hold yet (status `CLOSE`). A
//! `STALE` value is never a point — its time is a fetch, not the market's.
//! `source` names the history. The night futures, the perp and the night
//! fear-greed score have no daily history: `spark: null` + `spark_blank_reason`,
//! as an item whose history is missing or damaged.
//!
//! # Published sentences (plan/UI.md §15)
//!
//! A reason names an absolute KST time, never an age: the ported Python
//! freshness sentence ("마지막 export 로부터 N분 경과 …") is rewritten here
//! ([`published_freshness`]); the ages stay in structured fields and the
//! screen computes "N분 전" from `as_of`.
//!
//! # Alert occurrences (plan/UI.md §15 D12)
//!
//! Every alert carries `id` = the first 16 hex of SHA-256 of `code|onset`,
//! `onset` (RFC 3339) and `onset_basis`. An alert that began on an earlier
//! tick keeps that onset while it lasts ([`OnsetMemory`]) — a released kill
//! switch the export still reports, or one re-armed while on, is the same
//! occurrence. A new alert's onset is a producer fact when one exists —
//! `PRODUCER`: the kill switch's `activated_at` and the pause's `at`, each only
//! while that file says `active: true`, and a stale export's
//! `generated_at_utc` + 5 minutes. Otherwise it is `FIRST_SEEN`: the export in
//! which the importer first saw it, or the tick for an alert about the export
//! itself (absent, damaged). An alert is forgotten when a readable export no
//! longer shows it; a tick without a readable export forgets nothing the
//! export reports. A restart begins new `FIRST_SEEN` occurrences (accepted).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use stock_domain::market::MarketId;

use super::atlas::lake::{Series, date_text, usable_closes};
use super::blank;
use super::envelope::SourceFile;
use super::market_context::{DailyPoint, LakeFeatures};
use crate::legacy_import::py::{kst_text, kst_text_or_raw, py_round, rfc3339_micros, truthy_opt};
use crate::legacy_import::rules::{
    self, Freshness, IndexClose, ProcessQuery, RunnerProcess, Snapshot, text,
};
use crate::legacy_import::surface::SurfaceDigest;
use crate::legacy_import::universe::{self, SearchResult, UniverseItem};
use crate::legacy_import::{Importer, LedgerTail, Outcome, SourceId, SourceStatus};

/// `ui.health.v1`.
pub const HEALTH: &str = "ui.health.v1";
/// `ui.safety.v1`.
pub const SAFETY: &str = "ui.safety.v1";
/// `ui.index_strip.v1`.
pub const INDEX_STRIP: &str = "ui.index_strip.v1";
/// `ui.symbol_search.v1`.
pub const SYMBOL_SEARCH: &str = "ui.symbol_search.v1";
/// `ui.symbol_dictionary.v1`.
pub const SYMBOL_DICTIONARY: &str = "ui.symbol_dictionary.v1";

/// `ui.symbol_dictionary.v1` column order.
pub const DICTIONARY_COLUMNS: [&str; 6] = [
    "code",
    "name",
    "name_en",
    "market",
    "analysis_market",
    "name_ko",
];

const MICROS_PER_SECOND: i64 = 1_000_000;

/// One built model: its `data`, its `source.files` and the JSON pointers that
/// change with the clock alone (excluded from the publish decision).
#[derive(Clone, Debug)]
pub struct ModelOutput {
    /// `data`.
    pub data: Value,
    /// `source.files`.
    pub files: Vec<SourceFile>,
    /// Clock-only fields (`/surface_snapshot/age_sec`).
    pub volatile: &'static [&'static str],
}

/// When one alert began, and on what that rests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Onset {
    /// µs since the Unix epoch.
    pub at_us: i64,
    /// `PRODUCER` (a producer fact) or `FIRST_SEEN` (the importer's memory).
    pub basis: &'static str,
}

/// The onset of every alert still in force, carried from tick to tick.
pub type OnsetMemory = BTreeMap<String, Onset>;

/// Alerts about the export itself (its absence, damage or age) — every other
/// alert is a fact the export reports, unknown while there is no readable export.
fn about_the_export(code: &str) -> bool {
    code.starts_with("DATA_")
}

/// Everything one tick's models are built from.
pub struct Context<'a> {
    /// The imported sources.
    pub importer: &'a Importer,
    /// The export as `SurfaceReader` classifies it.
    pub snapshot: Snapshot<'a>,
    /// Its `data_freshness`.
    pub freshness: Freshness,
    /// `freshness.reason` as published (absolute time — [`published_freshness`]).
    pub freshness_text: String,
    /// The PID file and the process table.
    pub runner: RunnerProcess,
    /// The state directory read here (canonical when it exists).
    pub state_dir: PathBuf,
    /// §14 path check: why the kill switch, pause and requests read here are
    /// not the export producer's (`None` = the same installation).
    pub state_mismatch: Option<String>,
    /// `derive_alerts` of this tick.
    pub alerts: Vec<rules::Alert>,
    /// Each alert's onset, by code.
    pub onsets: BTreeMap<String, Onset>,
    /// What the next tick continues from: this tick's onsets, plus — when
    /// this tick had no readable export — the remembered onsets of the alerts
    /// the export reports.
    pub memory: OnsetMemory,
    /// Wall clock, µs since the Unix epoch.
    pub now_us: i64,
}

impl<'a> Context<'a> {
    /// [`Context::with_memory`] without a previous tick.
    pub fn new(importer: &'a Importer, query: &dyn ProcessQuery, now_us: i64) -> Context<'a> {
        Context::with_memory(importer, query, now_us, &OnsetMemory::new())
    }

    /// Classifies the export, evaluates the freshness rules, asks the OS
    /// (read-only) about the runner PID and dates every alert; `previous` is
    /// the last tick's [`Context::memory`].
    pub fn with_memory(
        importer: &'a Importer,
        query: &dyn ProcessQuery,
        now_us: i64,
        previous: &OnsetMemory,
    ) -> Context<'a> {
        let snapshot = Snapshot::classify(&importer.sources.surface.outcome);
        let freshness = rules::data_freshness(&snapshot, now_us);
        let runner = rules::runner_process(&importer.sources.runner_pid.outcome, query);
        let state_dir = importer.state_dir();
        let state_dir = std::fs::canonicalize(&state_dir).unwrap_or(state_dir);
        let state_mismatch = snapshot.live().and_then(|digest| {
            rules::state_dir_mismatch(
                digest.field("producer_roots", "state_dir_resolved"),
                &state_dir,
            )
        });
        let alerts = rules::derive_alerts(&snapshot, &freshness);
        let mut onsets = BTreeMap::new();
        for alert in &alerts {
            let onset = match previous.get(&alert.code) {
                // An alert that is still in force keeps the onset it began with.
                Some(onset) => *onset,
                None => match producer_onset(importer, &alert.code, &freshness, &state_mismatch) {
                    Some(at_us) => Onset {
                        at_us,
                        basis: "PRODUCER",
                    },
                    None => Onset {
                        // The export in which it was first seen; an alert about
                        // the export itself (absent, damaged) begins at this tick.
                        at_us: match &snapshot {
                            Snapshot::Live(_) => freshness.generated_at_us.unwrap_or(now_us),
                            Snapshot::Offline | Snapshot::Broken(_) => now_us,
                        },
                        basis: "FIRST_SEEN",
                    },
                },
            };
            onsets.insert(alert.code.clone(), onset);
        }
        let mut memory = onsets.clone();
        if snapshot.live().is_none() {
            // Without a readable export nothing it reports is known to have cleared.
            for (code, onset) in previous {
                if !about_the_export(code) {
                    memory.entry(code.clone()).or_insert(*onset);
                }
            }
        }
        Context {
            importer,
            freshness_text: published_freshness(&freshness),
            snapshot,
            freshness,
            runner,
            state_dir,
            state_mismatch,
            alerts,
            onsets,
            memory,
            now_us,
        }
    }
}

/// The producer fact a new alert began at, when one exists (plan/UI.md §15
/// D12): a control file's time only while that file says `active: true`
/// (after a release its time belongs to a past activation); a stale export
/// became stale 5 minutes after it was written.
fn producer_onset(
    importer: &Importer,
    code: &str,
    freshness: &Freshness,
    state_mismatch: &Option<String>,
) -> Option<i64> {
    let s = &importer.sources;
    let control = |outcome: &Outcome<Value>, key: &str| {
        if state_mismatch.is_some() {
            return None;
        }
        outcome
            .loaded()
            .filter(|raw| raw.get("active") == Some(&Value::Bool(true)))
            .and_then(|raw| raw.get(key))
            .and_then(|value| crate::legacy_import::py::parse_iso_or_none(Some(value)))
    };
    match code {
        "KILL_SWITCH_ON" => control(&s.kill_switch.outcome, "activated_at"),
        "ENTRY_PAUSED" => control(&s.entry_pause.outcome, "at"),
        "DATA_STALE" => freshness
            .generated_at_us
            .map(|at| at + (rules::SNAPSHOT_STALE_AFTER_MIN * 60.0) as i64 * MICROS_PER_SECOND),
        _ => None,
    }
}

/// A freshness/health level in words (`STALE` → 낡음) — the reasons shown on the desk carry no
/// status codes; an unknown code stays as it is.
pub fn level_word(level: &str) -> &str {
    match level {
        "LIVE" | "OK" | "FRESH" => "정상",
        "STALE" => "낡음",
        "MISSING" | "OFFLINE" => "없음",
        "CORRUPT" => "손상",
        "UNREADABLE" => "읽지 못함",
        "PARTIAL" => "일부만",
        other => other,
    }
}

/// `sha256("{code}|{onset}")[:16]`.
pub fn alert_id(code: &str, onset: &str) -> String {
    hex::encode(Sha256::digest(format!("{code}|{onset}").as_bytes()))[..16].to_string()
}

/// `freshness.reason` with its age replaced by the export's absolute KST time:
/// the `LIVE` and age-`STALE` sentences are the only ones that carry an age.
pub fn published_freshness(freshness: &Freshness) -> String {
    let Some(at) = freshness.generated_at_us.and_then(kst_text) else {
        return freshness.reason.clone();
    };
    let mut text = match freshness.level {
        "STALE" if freshness.age_minutes.is_some() => {
            format!("마지막 반영 {at} — 그 뒤 값은 아직 들어오지 않음(실시간 아님).")
        }
        "LIVE" => format!("마지막 반영 {at} — 전 구획 정상."),
        _ => return freshness.reason.clone(),
    };
    if !freshness.unsupported_sections.is_empty() {
        text.push_str(&format!(
            " (아직 켜지지 않은 항목 {}개)",
            freshness.unsupported_sections.len()
        ));
    }
    text
}

fn join(reasons: &[String]) -> Option<String> {
    (!reasons.is_empty()).then(|| reasons.join(" · "))
}

/// `source.files[]` entry of the export, with the reader's verdicts applied:
/// an unusable document is `UNREADABLE` with `SurfaceReader`'s reason, a live
/// one past the 5-minute rule is `STALE`.
pub fn surface_file(ctx: &Context<'_>) -> SourceFile {
    let state = ctx.importer.file_state(SourceId::SurfaceSnapshot);
    let overrule = match &ctx.snapshot {
        Snapshot::Broken(reason) => Some((SourceStatus::Unreadable, reason.clone())),
        Snapshot::Live(_) if ctx.freshness.level == "STALE" => {
            Some((SourceStatus::Stale, ctx.freshness_text.clone()))
        }
        Snapshot::Live(_) | Snapshot::Offline => None,
    };
    SourceFile::of(&state, overrule, "표면 스냅샷 없음(정상 — 봇 export 전).")
}

pub(super) fn file(importer: &Importer, source: SourceId, missing: &str) -> SourceFile {
    SourceFile::of(&importer.file_state(source), None, missing)
}

// ------------------------------------------------------------------ safety

/// What a `blank_reason` says about a kill/pause control file.
fn control_blank(
    file_name: &str,
    outcome: &Outcome<Value>,
    active: bool,
    missing_reason: bool,
    what: &str,
) -> Option<String> {
    match outcome {
        Outcome::Unreadable(error) => Some(format!(
            "{file_name} 판독 불가 — 손상 파일은 {what}(으)로 본다(fail-safe): {error}"
        )),
        Outcome::Loaded(raw) if !raw.get("active").is_some_and(Value::is_boolean) => Some(format!(
            "{file_name} 형식 불일치(active 가 bool 아님) — {what}(으)로 본다(fail-safe)"
        )),
        _ if active && missing_reason => Some(format!("{file_name} 에 사유 없음")),
        _ => None,
    }
}

// ── SB-52: why a safety cell is blank ────────────────────────────────────────
//
// Read from the file or fact behind the cell: a kill/pause control's own state (absent, off,
// auto-released, damaged — `rules::kill_active`/`pause_active`, whose fields are read only while
// active), the export's `system` section, the watchdog stamp and ledger, the owner ledger.

/// A cell of `source` this builder left blank with no cause defined for it — names the field.
fn column_blank(key: &str, source: &str) -> Value {
    blank::unjudgeable(
        format!("{source} 의 {key} 값이 비어 있음"),
        source,
        "값 없음",
    )
}

/// Why a kill/pause control's `field` is blank: `rules::control_field` reads it only while the
/// control is active — an absent file or `active: false` (the kill also past its
/// `auto_release_at`) is off; a damaged file is read fail-safe as `on` with nothing to read; an
/// active file that states no such field leaves it blank.
fn control_cell_blank(
    file_name: &str,
    outcome: &Outcome<Value>,
    active: bool,
    field: &str,
    (on, off): (&str, &str),
) -> Value {
    match outcome {
        Outcome::Missing => {
            blank::not_applicable(format!("{file_name} 없음 = {off} — {field} 없음"))
        }
        Outcome::Unreadable(error) => blank::error(
            format!("{file_name} 판독 불가 — {on}(으)로 보지만(fail-safe) {field} 읽지 못함"),
            file_name,
            error,
            None,
        ),
        Outcome::Loaded(raw) if !active => match raw.get("active") {
            Some(Value::Bool(false)) => {
                blank::not_applicable(format!("{off}({file_name} active=false) — {field} 없음"))
            }
            _ => blank::not_applicable(format!(
                "{file_name} 자동 해제 시각(auto_release_at) 지남 = {off} — {field} 없음"
            )),
        },
        Outcome::Loaded(_) => blank::unjudgeable(
            format!("{on} 중인데 {file_name} 에 {field} 없음"),
            &format!("{file_name} {field}"),
            "칸 없음",
        ),
    }
}

/// Why an open owner request's `since` is blank (`rules::owner_requests` reads `since_utc` of the
/// open ledger row): the row has none, or one that does not read as a time.
fn owner_since_blank(outcome: &Outcome<Value>, id: Option<&str>) -> Value {
    let raw = outcome
        .loaded()
        .and_then(|doc| doc.get("requests"))
        .and_then(Value::as_array)
        .and_then(|rows| {
            rows.iter().find(|row| {
                matches!(row.get("resolved_utc"), None | Some(Value::Null))
                    && text(row.get("request_id")).as_deref() == id
            })
        })
        .and_then(|row| row.get("since_utc"))
        .filter(|value| !value.is_null());
    match raw {
        Some(value) => blank::unjudgeable(
            format!("owner 요청 원장 행의 since_utc 를 시각으로 읽지 못함({value})"),
            "owner 요청 원장 since_utc",
            "형식 오류",
        ),
        None => blank::unjudgeable(
            "owner 요청 원장 행에 since_utc 없음",
            "owner 요청 원장 since_utc",
            "칸 없음",
        ),
    }
}

/// The words a control cell's reason names it by.
fn control_field_label(key: &str) -> &str {
    match key {
        "reason" => "사유(reason)",
        "since" => "시작 시각(at)",
        "active" => "활성 여부(active)",
        "paused" => "정지 여부(active)",
        other => other,
    }
}

/// Why a cell of the legacy runner block is blank: the PID file (absent = not started, else
/// unreadable), the watchdog (slot not run yet or its files damaged — `rules::runner_watchdog`
/// — its check too old — STALE, `rules::watchdog_stale` — or its row without the field).
fn reason_runner(
    block: &mut Value,
    ctx: &Context<'_>,
    watchdog: &rules::Watchdog,
    stale: Option<&str>,
) {
    let s = &ctx.importer.sources;
    let pid_why = ctx
        .runner
        .reason
        .clone()
        .unwrap_or_else(|| "PID 파일 판정 문장이 비어 있음(rules::runner_process)".to_string());
    let damaged = match &s.watchdog_stamp.outcome {
        Outcome::Unreadable(_) => true,
        Outcome::Loaded(value) => !value.is_object(),
        Outcome::Missing => false,
    } || matches!(
        &s.watchdog_ledger.outcome,
        Outcome::Unreadable(_)
            | Outcome::Loaded(
                LedgerTail::Undecodable | LedgerTail::NotObject | LedgerTail::Invalid(_)
            )
    );
    let watchdog_why = watchdog
        .blank_reason
        .clone()
        .unwrap_or_else(|| "워치독 스탬프·판정 행 모두 없음".to_string());
    let unwatched = || {
        if damaged {
            blank::error(
                "워치독 기록을 읽지 못함",
                "runner_watchdog_stamp · runner_watchdog_ledger",
                &watchdog_why,
                None,
            )
        } else {
            blank::not_ready(watchdog_why.clone(), None, None, "")
        }
    };
    blank::reason_nulls(block, |key| match key {
        "pid" if ctx.runner.alive == Some(false) => blank::not_applicable(pid_why.clone()),
        "alive" | "pid" => blank::unjudgeable(pid_why.clone(), "runner_pid", "판독 불가"),
        "last_check_at" | "heartbeat_age_sec" | "watchdog_verdict" if !watchdog.available => {
            unwatched()
        }
        "heartbeat_age_sec" | "watchdog_verdict" if stale.is_some() => {
            blank::stale(stale.unwrap_or_default(), watchdog.last_check_at.as_deref())
        }
        "last_check_at" => match watchdog.last_check_at.as_deref() {
            Some(text) => blank::unjudgeable(
                format!("워치독 점검 시각을 시각으로 읽지 못함({text})"),
                "runner_watchdog checked_at_utc",
                "형식 오류",
            ),
            None => blank::unjudgeable(
                "워치독 기록에 점검 시각(checked_at_utc·at_utc) 없음",
                "runner_watchdog checked_at_utc",
                "칸 없음",
            ),
        },
        "watchdog_verdict" => blank::unjudgeable(
            "watchdog 판정 행에 action 없음",
            "runner_watchdog action",
            "칸 없음",
        ),
        "heartbeat_age_sec" => blank::unjudgeable(
            "watchdog 판정 행에 heartbeat_age_sec 없음",
            "runner_watchdog heartbeat_age_sec",
            "칸 없음",
        ),
        _ => column_blank(key, "ui.safety.v1 runner"),
    });
}

fn runner_block(ctx: &Context<'_>) -> Value {
    let s = &ctx.importer.sources;
    let watchdog = rules::runner_watchdog(&s.watchdog_stamp.outcome, &s.watchdog_ledger.outcome);
    let stale = rules::watchdog_stale(&watchdog, ctx.now_us);
    let checked = watchdog.last_check_at.clone().map(Value::String);
    let (last_check_at, check_why) = rules::iso(checked.as_ref(), "워치독 점검 시각");
    let mut reasons: Vec<String> = ctx.runner.reason.iter().cloned().collect();
    if let Some(reason) = &watchdog.blank_reason {
        reasons.push(format!("watchdog: {reason}"));
    }
    let (verdict, heartbeat_age_sec) = match &stale {
        Some(reason) => {
            reasons.push(reason.clone());
            (None, None)
        }
        None => {
            if watchdog.available && watchdog.verdict.is_none() {
                reasons.push("watchdog 판정 행에 action 없음".to_string());
            }
            if watchdog.available && watchdog.heartbeat_age_sec.is_none() {
                reasons.push("watchdog 판정 행에 heartbeat_age_sec 없음".to_string());
            }
            (watchdog.verdict.clone(), watchdog.heartbeat_age_sec)
        }
    };
    if stale.is_none()
        && let Some(why) = check_why
    {
        reasons.push(why);
    }
    let mut block = json!({
        "alive": ctx.runner.alive,
        "pid": ctx.runner.pid,
        "last_check_at": last_check_at,
        "heartbeat_age_sec": heartbeat_age_sec,
        "watchdog_verdict": verdict,
        "blank_reason": join(&reasons),
    });
    reason_runner(&mut block, ctx, &watchdog, stale.as_deref());
    block
}

/// `ui.safety.v1` — `AutoDeskReader._status_block` + `_control_state` +
/// `derive_alerts` + `project_owner_requests` + `data_freshness`, with the
/// §14 additions (runner liveness and watchdog age, path check). The market session is `ui.market_session.v1`.
pub fn safety(ctx: &Context<'_>) -> ModelOutput {
    let importer = ctx.importer;
    let s = &importer.sources;
    let (snapshot, freshness) = (&ctx.snapshot, &ctx.freshness);
    let live = snapshot.live();
    let system = |key: &str| live.and_then(|digest| digest.field("system", key));
    let mut top_reasons = Vec::new();
    if freshness.level == "STALE" {
        top_reasons.push(format!("화면 데이터 낡음 — {}", ctx.freshness_text));
    }

    let capability = system("order_capability").and_then(Value::as_object);
    let (mode, env) = (text(system("mode")), text(system("env")));
    let capability_status = capability.and_then(|c| text(c.get("status")));
    let capability_reason = capability.and_then(|c| text(c.get("reason")));
    let unknown: Vec<&str> = [
        ("mode", mode.is_none()),
        ("env", env.is_none()),
        ("order_capability", capability_status.is_none()),
        ("order_capability_reason", capability_reason.is_none()),
    ]
    .into_iter()
    .filter_map(|(name, blank)| blank.then_some(name))
    .collect();
    if !unknown.is_empty() {
        let cause = match snapshot {
            Snapshot::Live(_) => "표면 스냅샷 system 구획에 값이 없다".to_string(),
            Snapshot::Offline | Snapshot::Broken(_) => ctx.freshness_text.clone(),
        };
        top_reasons.push(format!("{} 값 없음 — {cause}", unknown.join("·")));
    }

    // The kill switch, the pause and the requests are only this installation's
    // when the export's producer resolved the same state directory.
    let (kill, entry, pending, pending_why) = match &ctx.state_mismatch {
        Some(reason) => {
            top_reasons.push(format!("pending_control_requests 읽지 않음 — {reason}"));
            let why = blank::unjudgeable(
                format!("다른 설치본의 제어 파일 — 읽지 않음: {reason}"),
                "surface_snapshot producer_roots.state_dir_resolved",
                "상태 폴더 불일치",
            );
            let mut kill = json!({"active": null, "reason": null, "blank_reason": reason});
            blank::reason_nulls(&mut kill, |_| why.clone());
            let mut entry =
                json!({"paused": null, "reason": null, "since": null, "blank_reason": reason});
            blank::reason_nulls(&mut entry, |_| why.clone());
            (kill, entry, Value::Null, Some(why))
        }
        None => {
            let kill_active = rules::kill_active(&s.kill_switch.outcome, ctx.now_us);
            let kill_reason = text(rules::control_field(
                &s.kill_switch.outcome,
                kill_active,
                "reason",
            ));
            let kill_blank = control_blank(
                "kill_switch.json",
                &s.kill_switch.outcome,
                kill_active,
                kill_reason.is_none(),
                "kill 활성",
            );
            let paused = rules::pause_active(&s.entry_pause.outcome);
            let pause_reason = text(rules::control_field(
                &s.entry_pause.outcome,
                paused,
                "reason",
            ));
            let (since, since_why) = rules::iso(
                rules::control_field(&s.entry_pause.outcome, paused, "at"),
                "entry_pause.json at",
            );
            let mut entry_reasons: Vec<String> = control_blank(
                "entry_pause.json",
                &s.entry_pause.outcome,
                paused,
                pause_reason.is_none(),
                "진입 정지",
            )
            .into_iter()
            .collect();
            if paused && since.is_none() && matches!(s.entry_pause.outcome, Outcome::Loaded(_)) {
                entry_reasons.push(
                    since_why
                        .clone()
                        .unwrap_or_else(|| "entry_pause.json 에 시작 시각(at) 없음".to_string()),
                );
            }
            let (pending, pending_why) = match &s.control_requests.outcome {
                Outcome::Loaded(names) => (json!(names), None),
                Outcome::Missing => (json!([]), None),
                Outcome::Unreadable(reason) => {
                    top_reasons.push(format!("pending_control_requests 판독 불가 — {reason}"));
                    let why = blank::error(
                        "대기 중인 제어 요청 폴더를 읽지 못함",
                        SourceId::ControlRequests.rel_path(),
                        reason,
                        None,
                    );
                    (Value::Null, Some(why))
                }
            };
            let mut kill =
                json!({"active": kill_active, "reason": kill_reason, "blank_reason": kill_blank});
            blank::reason_nulls(&mut kill, |key| {
                control_cell_blank(
                    "kill_switch.json",
                    &s.kill_switch.outcome,
                    kill_active,
                    control_field_label(key),
                    ("kill 활성", "kill 비활성"),
                )
            });
            let mut entry = json!({
                "paused": paused, "reason": pause_reason, "since": since,
                "blank_reason": join(&entry_reasons),
            });
            blank::reason_nulls(&mut entry, |key| match (key, since_why.as_deref()) {
                ("since", Some(why)) => blank::unjudgeable(why, "entry_pause.json at", "형식 오류"),
                _ => control_cell_blank(
                    "entry_pause.json",
                    &s.entry_pause.outcome,
                    paused,
                    control_field_label(key),
                    ("진입 정지", "진입 정지 아님"),
                ),
            });
            (kill, entry, pending, pending_why)
        }
    };

    let owner = rules::owner_requests(&s.owner_requests.outcome);
    let export_as_of = freshness.generated_at_us.and_then(rfc3339_micros);
    let alerts: Vec<Value> = ctx
        .alerts
        .iter()
        .map(|alert| {
            let onset = ctx.onsets.get(&alert.code);
            let onset_at = onset.and_then(|onset| rfc3339_micros(onset.at_us));
            let detail = if alert.code.starts_with("DATA_") {
                // `derive_alerts` prints the freshness sentence; publish it with the absolute time.
                ctx.freshness_text.clone()
            } else {
                alert.detail.clone()
            };
            let mut row = json!({
                "id": onset_at.as_deref().map(|at| alert_id(&alert.code, at)),
                "code": alert.code,
                "severity": alert.severity,
                "detail": detail,
                "onset": onset_at,
                "onset_basis": onset.map(|onset| onset.basis),
                "as_of": export_as_of,
                "as_of_blank_reason": export_as_of.is_none().then(|| ctx.freshness_text.clone()),
            });
            blank::reason_nulls(&mut row, |key| match key {
                "id" | "onset" | "onset_basis" if onset.is_none() => blank::unjudgeable(
                    "이 틱의 경보 시작 기록(onsets)에 이 경보가 없음",
                    "surface_http::models::Context onsets",
                    "시작 시각 없음",
                ),
                "id" | "onset" => blank::unjudgeable(
                    "경보 시작 시각(µs)이 RFC 3339 로 쓸 수 있는 범위 밖",
                    "surface_http::models::Context onsets",
                    "범위 밖",
                ),
                _ => column_blank(key, "ui.safety.v1 alerts[]"),
            });
            row
        })
        .collect();
    let age_sec = freshness.age_seconds.map(|seconds| py_round(seconds, 1));
    let surface_blank =
        (export_as_of.is_none() || freshness.level != "LIVE").then(|| ctx.freshness_text.clone());
    // Why a value the export carries is blank: the export is absent (before the first export),
    // damaged, or its section does not state the field.
    let export_blank = |field: &str| match snapshot {
        Snapshot::Live(_) => blank::unjudgeable(
            format!("표면 스냅샷 {field} 값이 없음"),
            &format!("surface_snapshot {field}"),
            "값 없음",
        ),
        Snapshot::Offline => blank::not_ready(ctx.freshness_text.clone(), None, None, ""),
        Snapshot::Broken(reason) => blank::error(
            ctx.freshness_text.clone(),
            SourceId::SurfaceSnapshot.rel_path(),
            reason,
            None,
        ),
    };
    let owner_items: Vec<Value> = owner
        .items
        .iter()
        .map(|item| {
            let mut row = json!({
                "id": item.id, "title": item.title, "severity": item.severity, "since": item.since,
            });
            blank::reason_nulls(&mut row, |key| match key {
                "since" => owner_since_blank(&s.owner_requests.outcome, item.id.as_deref()),
                "id" => column_blank("request_id", "owner 요청 원장 행"),
                _ => column_blank(key, "owner 요청 원장 행"),
            });
            row
        })
        .collect();
    let mut owner_block = json!({
        "status": owner.status,
        "open": owner.open,
        "attention": owner.attention,
        "items": owner_items,
        "blank_reason": owner.blank_reason,
    });
    blank::reason_nulls(&mut owner_block, |_| match &s.owner_requests.outcome {
        Outcome::Missing => blank::not_ready(
            "owner 요청 원장이 아직 없음(분석 워커 요청 슬롯 미가동) — 요청 수를 세지 않음",
            None,
            None,
            "",
        ),
        Outcome::Unreadable(error) => blank::error(
            "owner 요청 원장을 읽지 못함 — 요청 수를 세지 않음",
            SourceId::OwnerRequests.rel_path(),
            error,
            None,
        ),
        Outcome::Loaded(_) => blank::unjudgeable(
            "owner 요청 원장의 최상위가 객체가 아님 — 요청 수를 세지 않음",
            SourceId::OwnerRequests.rel_path(),
            "형식 오류",
        ),
    });
    let mut surface_block = json!({
        "as_of": export_as_of,
        "age_sec": age_sec,
        "status": freshness.level,
        "blank_reason": surface_blank,
    });
    // The export's time and age: no export yet, a damaged one, or one whose `generated_at_utc`
    // does not read — the freshness sentence says which.
    blank::reason_nulls(&mut surface_block, |_| match snapshot {
        Snapshot::Live(_) => blank::unjudgeable(
            ctx.freshness_text.clone(),
            "surface_snapshot generated_at_utc",
            "시각 없음",
        ),
        _ => export_blank("generated_at_utc"),
    });
    let mut data = json!({
        "mode": mode,
        "env": env,
        "order_capability": capability_status,
        "order_capability_reason": capability_reason,
        "runner": runner_block(ctx),
        "entry": entry,
        "kill": kill,
        "pending_control_requests": pending,
        "owner_requests": owner_block,
        "alerts": alerts,
        "surface_snapshot": surface_block,
        "blank_reason": join(&top_reasons),
    });
    blank::reason_nulls(&mut data, |key| match key {
        "mode" | "env" => export_blank(&format!("system.{key}")),
        "order_capability" => export_blank("system.order_capability.status"),
        "pending_control_requests" => pending_why
            .clone()
            .unwrap_or_else(|| column_blank(key, "ui.safety.v1")),
        _ => column_blank(key, "ui.safety.v1"),
    });
    ModelOutput {
        data,
        files: vec![
            surface_file(ctx),
            file(
                importer,
                SourceId::KillSwitch,
                "파일 없음 = kill 비활성(정상 상태).",
            ),
            file(
                importer,
                SourceId::EntryPause,
                "파일 없음 = 진입 정지 아님(정상 상태).",
            ),
            file(
                importer,
                SourceId::ControlRequests,
                "디렉터리 없음 = 대기 중인 제어 요청 0건(대시보드가 첫 요청 때 만든다).",
            ),
            file(
                importer,
                SourceId::RunnerPid,
                "PID 파일 없음 = 러너 미기동으로 판정(DevStatusReader 규칙).",
            ),
            file(
                importer,
                SourceId::RunnerWatchdogStamp,
                "워커 watchdog 슬롯 미가동 또는 첫 검사 전.",
            ),
            file(
                importer,
                SourceId::RunnerWatchdogLedger,
                "watchdog 사건 원장 없음(기록된 사건 0건).",
            ),
            file(
                importer,
                SourceId::OwnerRequests,
                "owner 요청 원장이 아직 없습니다(분석 워커 요청 슬롯 미가동).",
            ),
        ],
        volatile: &["/surface_snapshot/age_sec"],
    }
}

// ------------------------------------------------------------- index strip

/// `+1.23%` / `−3.62%` (U+2212 minus, the desk's sign) of a percent as received.
fn signed_pct(pct: f64) -> String {
    let sign = if pct > 0.0 {
        "+"
    } else if pct < 0.0 {
        "\u{2212}"
    } else {
        ""
    };
    format!("{sign}{:.2}%", pct.abs())
}

/// How an item's status is decided once it has a value.
enum Class {
    /// A finished session's value: `CLOSE`.
    Close,
    /// A live value from an export section: `STALE` when the export or the
    /// section is stale, the time is missing or older than 5 minutes.
    Live(&'static str),
    /// A lake daily close: `CLOSE`, or `STALE` past `ui.market_context.v1`'s age rule for the
    /// same feature (the reason already in the row — [`Strip::lake_age`]).
    LakeDaily { stale: bool },
}

struct Item {
    key: &'static str,
    label: &'static str,
    market: &'static str,
    kind: &'static str,
    value: Option<Value>,
    change: Option<Value>,
    change_pct: Option<Value>,
    change_basis: Option<String>,
    /// A short label the desk shows in place of a withheld value (`None` = the plain "값 없음").
    blank_label: Option<String>,
    as_of: Option<String>,
    as_of_us: Option<i64>,
    trade_date: Option<String>,
    session: Option<String>,
    status: &'static str,
    reasons: Vec<String>,
    /// The reason of a blank cell where the builder decided it (SB-52) — a later decision on the
    /// same cell wins.
    cells: Vec<(&'static str, Value)>,
    source: String,
    /// The small chart ([`Strip::spark`]) — `None` until attached, then the points or the reason.
    spark: Option<Value>,
}

impl Item {
    fn new(
        key: &'static str,
        label: &'static str,
        market: &'static str,
        kind: &'static str,
    ) -> Item {
        Item {
            key,
            label,
            market,
            kind,
            value: None,
            change: None,
            change_pct: None,
            change_basis: None,
            blank_label: None,
            as_of: None,
            as_of_us: None,
            trade_date: None,
            session: None,
            status: "MISSING",
            reasons: Vec::new(),
            cells: Vec::new(),
            source: String::new(),
            spark: None,
        }
    }

    fn to_value(&self) -> Value {
        let mut row = json!({
            "key": self.key,
            "label": self.label,
            "market": self.market,
            "kind": self.kind,
            "value": self.value,
            "change": self.change,
            "change_pct": self.change_pct,
            "change_basis": self.change_basis,
            "as_of": self.as_of,
            "trade_date": self.trade_date,
            "session": self.session,
            "status": self.status,
            "blank_reason": join(&self.reasons),
            "blank_label": self.blank_label,
            "source": self.source,
            "spark": self.spark,
        });
        reason_item(&mut row, self);
        row
    }

    /// The reason of one blank cell, its sentence also said in the row's `blank_reason`.
    fn note(&mut self, key: &'static str, reason: Value) {
        if let Some(text) = reason.get("text").and_then(Value::as_str) {
            self.reasons.push(text.to_string());
        }
        self.cells.push((key, reason));
    }

    /// The reason of one blank cell whose sentence the row already says.
    fn cell(&mut self, key: &'static str, reason: Value) {
        self.cells.push((key, reason));
    }

    /// Records why `change`/`change_pct` are null when the value is present.
    fn note_missing_moves(&mut self, change: Value, change_pct: Value) {
        if self.value.is_some() && self.change.is_none() {
            self.note("change", change);
        }
        if self.value.is_some() && self.change_pct.is_none() {
            self.note("change_pct", change_pct);
        }
    }

    /// A producer time → `as_of` (RFC 3339) and its instant.
    fn observed(&mut self, value: Option<&Value>) {
        let (stamp, why) = rules::iso(value, "기준시각");
        self.as_of_us = stamp
            .as_deref()
            .and_then(crate::legacy_import::py::parse_iso_text);
        if stamp.is_none() {
            let reason = match &why {
                Some(why) => blank::unjudgeable(why.clone(), &self.source, "형식 오류"),
                None => {
                    blank::unjudgeable("원천 행·구획에 기준시각 없음", &self.source, "시각 없음")
                }
            };
            self.cell("as_of", reason);
        }
        self.as_of = stamp;
        self.reasons.extend(why);
    }

    /// A value known only by its trading date.
    fn daily(&mut self, date: Option<&str>) {
        self.as_of = None;
        self.as_of_us = None;
        match date.filter(|date| is_iso_date(date)) {
            Some(date) => {
                self.trade_date = Some(date.to_string());
                self.note("as_of", blank::not_applicable("일봉 종가 — 시각 없음"));
            }
            None => {
                let reason = blank::unjudgeable(
                    "일봉 종가 — 시각·기준일 모두 없음",
                    &self.source,
                    "기준일 없음",
                );
                self.note("as_of", reason.clone());
                self.cell("trade_date", reason);
            }
        }
    }
}

/// Why each blank cell of an index strip item is blank: the reason the builder recorded where it
/// decided the cell, else the item's state — a missing value takes the row's sentences (every
/// path that leaves it blank says why); a daily close has a date and no instant, any other value
/// an instant and no date; only a value withheld as suspect carries a short label; only the night
/// futures, the perp and USD/KRW state their own change basis.
fn reason_item(row: &mut Value, item: &Item) {
    if let Value::Object(map) = row {
        for (key, reason) in &item.cells {
            if map.get(*key).is_some_and(Value::is_null) {
                map.insert(format!("{key}_blank_reason"), reason.clone());
            }
        }
    }
    let source = if item.source.is_empty() {
        "ui.index_strip.v1"
    } else {
        item.source.as_str()
    };
    let missing = || {
        blank::unjudgeable(
            join(&item.reasons).unwrap_or_else(|| format!("{} 값이 원천에 없음", item.label)),
            source,
            "값 없음",
        )
    };
    blank::reason_nulls(row, |key| match key {
        // [`Strip::spark`] states its own reason; this is a builder that never attached one.
        "spark" => blank::unjudgeable("작은 차트를 붙이지 않은 항목", source, "이력 없음"),
        "blank_label" if item.value.is_none() => {
            blank::not_applicable("의심 행으로 보류한 값이 아님(원천에 값 없음) — 보류 이름표 없음")
        }
        "blank_label" => {
            blank::not_applicable("값이 있음 — 보류 이름표는 의심 행의 값을 보류할 때만 붙음")
        }
        _ if item.value.is_none() => missing(),
        "trade_date" if item.as_of.is_some() => {
            blank::not_applicable("시각(as_of)이 있는 값 — 거래일 칸은 일봉 종가용")
        }
        "trade_date" => blank::not_applicable("일봉 종가가 아닌 값 — 거래일 칸은 일봉 종가용"),
        "as_of" => blank::unjudgeable("원천 행·구획에 기준시각 없음", source, "시각 없음"),
        "change_basis" => blank::not_applicable(
            "등락 기준(change_basis)은 야간선물·perp·환율이 스스로 밝히는 칸 — 이 항목의 등락은 원천 행의 전일대비",
        ),
        _ => blank::unjudgeable(format!("원천 행에 {key} 값 없음"), source, "칸 없음"),
    });
}

fn is_iso_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes
            .iter()
            .enumerate()
            .all(|(index, b)| index == 4 || index == 7 || b.is_ascii_digit())
}

/// A JSON number, passed through unchanged (int stays int).
fn number(value: Option<&Value>) -> Option<Value> {
    value.filter(|value| value.is_number()).cloned()
}

/// JS `row.current != null ? row.current : row.price`.
fn price_of(row: &Map<String, Value>) -> Option<Value> {
    match row.get("current") {
        Some(Value::Null) | None => number(row.get("price")),
        current => number(current),
    }
}

/// The desk's `sourceTimeOf(block)` keys, in precedence order.
const TIME_KEYS: [&str; 5] = [
    "market_data_at_utc",
    "observed_at_utc",
    "fetched_at_utc",
    "as_of",
    "asof",
];

/// `sourceTimeOf(block)`: the first truthy of the five time keys.
fn source_time(block: Option<&Value>) -> Option<&Value> {
    let block = block?;
    TIME_KEYS
        .into_iter()
        .filter_map(|key| block.get(key))
        .find(|value| truthy_opt(Some(value)))
}

/// `sourceTimeOf(section)` over a digest section's kept fields.
fn section_time(fields: Option<&BTreeMap<String, Value>>) -> Option<&Value> {
    let fields = fields?;
    TIME_KEYS
        .into_iter()
        .filter_map(|key| fields.get(key))
        .find(|value| truthy_opt(Some(value)))
}

/// Epoch seconds (a provider's `ts_epoch`) as an RFC 3339 string value.
pub(super) fn epoch_time(value: Option<&Value>) -> Option<Value> {
    let seconds = value?.as_f64().filter(|seconds| seconds.is_finite())?;
    let micros = (seconds * 1_000_000.0).round();
    if micros.abs() > 9.0e15 {
        return None;
    }
    rfc3339_micros(micros as i64).map(Value::String)
}

fn provider(block: Option<&Value>) -> String {
    match block
        .and_then(|block| block.get("source"))
        .and_then(Value::as_str)
    {
        Some(source) if !source.is_empty() => format!(" · {source}"),
        _ => String::new(),
    }
}

/// `lake features.v1` VIX daily close (`kis_obs_us`, KIS `FHKST03030100` `N`/`VIX`).
const VIX_FEATURE: &str = "us_idx_vix_ovrs_nmix_prpr";
/// `lake features.v1` USD/KRW daily close (`kis_obs_kr` `fx_daily`, KIS `FHKST03030100`
/// `X`/`FX@KRW`).
const FX_DAILY_FEATURE: &str = "kr_fx_fx_krw_ovrs_nmix_prpr";

/// Completed sessions in an index strip item's small chart (`spark`).
pub const SPARK_SESSIONS: usize = 20;

struct Strip<'a> {
    digest: Option<&'a SurfaceDigest>,
    freshness: &'a Freshness,
    freshness_text: &'a str,
    /// The lake reader, refreshed this tick (the daily closes).
    lake: &'a LakeFeatures,
    /// The US lake `D1` closes the atlas tree read (the previous tick's index), `None` before the
    /// atlas read the lake once.
    us_d1: Option<&'a Series>,
    now_us: i64,
}

impl Strip<'_> {
    fn section_field(&self, section: &str, key: &str) -> Option<&Value> {
        self.digest.and_then(|digest| digest.field(section, key))
    }

    /// Why a snapshot-sourced value is absent when the export itself is.
    fn no_snapshot(&self) -> Option<String> {
        self.digest.is_none().then(|| {
            format!(
                "화면 데이터 {} — {}",
                level_word(self.freshness.level),
                self.freshness_text
            )
        })
    }

    /// A live KIS row carries no session of its own: the market's session is
    /// `ui.market_session.v1` (the exchange calendar), not repeated per row.
    fn no_row_session(item: &mut Item) {
        item.note(
            "session",
            blank::not_applicable(
                "행에 세션 값 없음 — 장 구분은 거래소 달력(ui.market_session.v1)",
            ),
        );
    }

    /// §14 status order for an item that has (or lacks) a value.
    fn finish(&self, mut item: Item, class: Class) -> Item {
        if item.value.is_none() {
            item.status = "MISSING";
            return item;
        }
        item.status = match class {
            Class::Close => "CLOSE",
            Class::LakeDaily { stale } => {
                if stale {
                    "STALE"
                } else {
                    "CLOSE"
                }
            }
            Class::Live(section) => {
                let mut stale: Vec<String> = Vec::new();
                if self.freshness.level == "STALE" {
                    stale.push(format!("화면 데이터 낡음 — {}", self.freshness_text));
                }
                if self
                    .section_field("section_health", section)
                    .and_then(Value::as_str)
                    == Some("STALE")
                {
                    stale.push(format!("{section} 구획 section_health = STALE"));
                }
                match item.as_of_us {
                    None => stale.push("기준시각 없음 — 실시간 여부를 판정할 수 없음".to_string()),
                    Some(at) => {
                        let age_sec = (self.now_us - at) / MICROS_PER_SECOND;
                        if age_sec > rules::LIVE_STALE_AFTER_SEC {
                            stale.push(format!(
                                "기준시각 {} — 실시간 값 5분 기준 초과",
                                kst_text_or_raw(at)
                            ));
                        }
                    }
                }
                if stale.is_empty() {
                    "LIVE"
                } else {
                    item.reasons.extend(stale);
                    "STALE"
                }
            }
        };
        item
    }

    fn kr_index(
        &self,
        key: &'static str,
        label: &'static str,
        block_name: &str,
        daily: &IndexClose,
        daily_source: SourceId,
    ) -> Item {
        let mut item = Item::new(key, label, "KR", "INDEX");
        let block = self.section_field("kr_index_live", block_name);
        let row = block
            .and_then(|block| block.get("rows"))
            .and_then(Value::as_array)
            .and_then(|rows| rows.first())
            .and_then(Value::as_object);
        if let Some(row) = row {
            item.source = format!(
                "surface_snapshot:kr_index_live.{block_name}{}",
                provider(block)
            );
            if truthy_opt(row.get("suspect")) {
                // atlasIndexRow: a suspect row withholds the number (the guard is unchanged); the
                // reason leads with what happened in plain words and the raw rate as received
                // (memo 2026-10-12 §5.3), the producer's full reason after it.
                let why = text(row.get("suspect_reason"))
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or_else(|| {
                        "등락률 타당성 검증 실패 — REASON_NOT_RECORDED: 원천 행의 suspect_reason 이 비어 있음."
                            .to_string()
                    });
                let raw = row.get("change_pct").and_then(Value::as_f64).map_or_else(
                    || "원값 없음".to_string(),
                    |pct| format!("원값 {}", signed_pct(pct)),
                );
                let (label, head) = match row.get("cross_check").and_then(Value::as_str) {
                    Some("FAIL") => (
                        format!("기준 다름 · {raw}"),
                        format!("실시간 등락률 기준이 일봉과 다름 — {raw}"),
                    ),
                    _ => (
                        format!("확인 보류 · {raw}"),
                        format!(
                            "실시간 등락률이 역대 일간 범위를 넘고 일봉으로 확인하지 못함 — {raw}"
                        ),
                    ),
                };
                item.blank_label = Some(label);
                item.reasons.push(head);
                item.reasons.push(format!("자세히: {why}"));
                return self.finish(item, Class::Close);
            }
            item.value = price_of(row);
            item.change = number(row.get("change"));
            item.change_pct = number(row.get("change_pct"));
            if item.value.is_none() {
                item.reasons
                    .push(format!("kr_index_live.{block_name}.rows[0] 에 값 없음"));
                return self.finish(item, Class::Close);
            }
            let row_source = format!("surface_snapshot kr_index_live.{block_name}.rows[0]");
            item.note_missing_moves(
                blank::unjudgeable(
                    "전일대비 없음(원천 행에 change 없음)",
                    &row_source,
                    "change 없음",
                ),
                blank::unjudgeable(
                    "등락률 없음(원천 행에 change_pct 없음)",
                    &row_source,
                    "change_pct 없음",
                ),
            );
            let basis = block
                .and_then(|block| block.get("basis"))
                .and_then(Value::as_str);
            return match basis {
                Some("COMPLETED_DAILY_BAR") => {
                    item.daily(
                        block
                            .and_then(|block| block.get("data_date"))
                            .and_then(Value::as_str),
                    );
                    item.note(
                        "session",
                        blank::not_applicable("완료 일봉 종가 — 관측 세션 값 없음"),
                    );
                    self.finish(item, Class::Close)
                }
                Some("LAST_MEANINGFUL_CAPTURE") => {
                    item.observed(source_time(block));
                    item.note(
                        "session",
                        blank::not_applicable("장마감 후 마지막 유의미 포착값 — 관측 세션 값 없음"),
                    );
                    self.finish(item, Class::Close)
                }
                _ => {
                    item.observed(source_time(block));
                    Self::no_row_session(&mut item);
                    self.finish(item, Class::Live("kr_index_live"))
                }
            };
        }
        // No live row: the `/api/indices` completed daily close, as the desk falls back.
        let block_reason = block
            .and_then(|block| block.get("blank_reason"))
            .and_then(|reason| text(Some(reason)))
            .or_else(|| self.no_snapshot());
        if let Some(close) = daily.close {
            item.value = Some(json!(close));
            item.change_pct = daily.change_pct.map(|pct| json!(pct));
            item.source = format!("{} (kis_index_daily_cache)", daily_source.rel_path());
            item.reasons.push(format!(
                "실시간 지수 없음 — 완료 일봉 종가 폴백{}",
                block_reason
                    .map(|reason| format!("({reason})"))
                    .unwrap_or_default()
            ));
            item.note_missing_moves(
                blank::not_applicable("전일대비 절대값 미제공(일봉 캐시 폴백은 종가·등락률만)"),
                blank::unjudgeable(
                    "직전 유효 봉 없음 — 등락률 계산 안 함",
                    daily_source.rel_path(),
                    "직전 유효 봉 없음",
                ),
            );
            item.daily(daily.date.as_deref());
            item.note(
                "session",
                blank::not_applicable("완료 일봉 종가 — 관측 세션 값 없음"),
            );
            return self.finish(item, Class::Close);
        }
        item.source = format!(
            "surface_snapshot:kr_index_live.{block_name} · {}",
            daily_source.rel_path()
        );
        item.reasons.extend(block_reason);
        item.reasons.extend(daily.blank_reason.clone());
        if item.reasons.is_empty() {
            item.reasons.push("지수 데이터 없음".to_string());
        }
        self.finish(item, Class::Close)
    }

    fn night_row(
        &self,
        key: &'static str,
        label: &'static str,
        field: &str,
        missing: &str,
    ) -> Item {
        let mut item = Item::new(key, label, "KR", "FUTURES");
        item.source = format!("surface_snapshot:kr_night_live.{field}");
        let row = self.section_field("kr_night_live", field);
        let Some(row) = row.and_then(Value::as_object) else {
            item.reasons
                .push(self.no_snapshot().unwrap_or_else(|| missing.to_string()));
            return self.finish(item, Class::Close);
        };
        item.value = number(row.get("price"));
        if item.value.is_none() {
            item.reasons.push(
                text(row.get("blank_reason"))
                    .filter(|reason| !reason.is_empty())
                    .unwrap_or_else(|| missing.to_string()),
            );
            return self.finish(item, Class::Close);
        }
        let row_source = format!("surface_snapshot kr_night_live.{field}");
        item.change_basis = text(row.get("change_basis")).filter(|basis| !basis.is_empty());
        if item.change_basis.is_some() {
            item.change = number(row.get("change"));
            item.change_pct = number(row.get("change_pct"));
            item.note_missing_moves(
                blank::unjudgeable(
                    "등락 없음(원천 행에 change 없음)",
                    &row_source,
                    "change 없음",
                ),
                blank::unjudgeable(
                    "등락률 없음(원천 행에 change_pct 없음)",
                    &row_source,
                    "change_pct 없음",
                ),
            );
        } else {
            let reason = blank::unjudgeable(
                "등락 기준(change_basis) 없음 — 기준 없는 등락은 싣지 않는다",
                &row_source,
                "change_basis 없음",
            );
            item.note("change_basis", reason.clone());
            item.cell("change", reason.clone());
            item.cell("change_pct", reason);
        }
        item.observed(row.get("observed_at_utc"));
        item.session = text(row.get("session_state"));
        if item.session.is_none() {
            item.note(
                "session",
                blank::unjudgeable(
                    format!("kr_night_live.{field} 에 session_state 없음"),
                    &row_source,
                    "session_state 없음",
                ),
            );
        }
        let closed = row.get("session_state").and_then(Value::as_str) == Some("CLOSED");
        let class = if closed {
            Class::Close
        } else {
            Class::Live("kr_night_live")
        };
        self.finish(item, class)
    }

    fn night_scalar(&self, key: &'static str, label: &'static str, kind: &'static str) -> Item {
        let mut item = Item::new(key, label, "KR", kind);
        let section = self
            .digest
            .and_then(|digest| digest.section("kr_night_live"));
        let block = section.map(|section| &section.fields);
        let gauge = block.and_then(|fields| fields.get("fear_greed"));
        let (value, blank) = (
            gauge.and_then(|gauge| gauge.get("score")),
            gauge
                .and_then(|gauge| text(gauge.get("blank_reason")))
                .unwrap_or_else(|| "공포·탐욕 판정불가".to_string()),
        );
        item.source = "surface_snapshot:kr_night_live.fear_greed".to_string();
        item.value = number(value);
        if item.value.is_none() {
            item.reasons.push(self.no_snapshot().unwrap_or(blank));
            return self.finish(item, Class::Live("kr_night_live"));
        }
        item.observed(section_time(block));
        item.note_missing_moves(
            blank::not_applicable("합성 점수(0~100) — 전일대비 없음"),
            blank::not_applicable("합성 점수(0~100) — 등락률 없음"),
        );
        item.note(
            "session",
            blank::not_applicable("세션 값 없음 — 원천이 세션을 싣지 않는 축"),
        );
        self.finish(item, Class::Live("kr_night_live"))
    }

    /// USD/KRW from its own axis (`fx_live`, memo 2026-10-12 §1.3): the rate, and its change
    /// against the source's previous close when the source states one — every weekday at the
    /// axis' 90 s, no longer held 30 minutes through the KR session with the night axis. Without
    /// a live rate, the lake's daily close stands in ([`Strip::fx_daily`]).
    fn fx(&self) -> Item {
        let mut item = Item::new("USDKRW", "USD/KRW", "KR", "FX");
        item.source = "surface_snapshot:fx_live.usdkrw".to_string();
        let section = self.digest.and_then(|digest| digest.section("fx_live"));
        let block = section.map(|section| &section.fields);
        item.value = number(block.and_then(|fields| fields.get("usdkrw")));
        if item.value.is_none() {
            let blank = section
                .and_then(|section| text(section.get("blank_reason")))
                .unwrap_or_else(|| "USD/KRW 미수집".to_string());
            return self.fx_daily(item, self.no_snapshot().unwrap_or(blank));
        }
        let traded = block.and_then(|fields| fields.get("market_time_utc"));
        if traded.and_then(Value::as_str).is_some() {
            item.observed(traded);
        } else {
            // `fx_live` leaves `market_time_utc` blank until the install read pins the clock of the
            // TR's bar date and time, so the instant is the collector's fetch — inside the 5-minute
            // live rule by the axis' 90 s TTL. Said so in the row, never rebuilt from
            // `bar_date`/`bar_time`.
            item.observed(section_time(block));
            if item.as_of.is_some() {
                let why = block
                    .and_then(|fields| text(fields.get("market_time_blank_reason")))
                    .filter(|why| !why.is_empty())
                    .unwrap_or_else(|| "원천이 시세 시각(market_time_utc)을 싣지 않음".to_string());
                item.reasons
                    .push(format!("기준시각은 수집 시각(원천 시세 시각 아님) — {why}"));
            }
        }
        if number(block.and_then(|fields| fields.get("prev_close"))).is_some() {
            item.change_basis = Some("PREV_CLOSE".to_string());
            item.change = number(block.and_then(|fields| fields.get("change")));
            item.change_pct = number(block.and_then(|fields| fields.get("change_pct")));
        } else {
            item.cell(
                "change_basis",
                blank::unjudgeable(
                    "원천이 전일 종가(prev_close)를 싣지 않음 — 등락 기준 없음",
                    "surface_snapshot fx_live.prev_close",
                    "prev_close 없음",
                ),
            );
        }
        item.note_missing_moves(
            blank::unjudgeable(
                "전일대비 없음 — 원천이 전일 종가를 싣지 않음",
                "surface_snapshot fx_live",
                "change 없음",
            ),
            blank::unjudgeable(
                "등락률 없음 — 원천이 전일 종가를 싣지 않음",
                "surface_snapshot fx_live",
                "change_pct 없음",
            ),
        );
        item.note(
            "session",
            blank::not_applicable("세션 값 없음 — 외환은 거래소 세션이 없는 축"),
        );
        self.finish(item, Class::Live("fx_live"))
    }

    fn us_index(&self, key: &'static str, label: &'static str, symbol: &str) -> Item {
        let mut item = Item::new(key, label, "US", "INDEX");
        let market = self.digest.and_then(|digest| digest.section("us_market"));
        let fields = market.map(|section| &section.fields);
        let index_live = fields.and_then(|fields| fields.get("index_live"));
        let live_rows = index_live
            .and_then(|block| block.get("rows"))
            .and_then(Value::as_array)
            .filter(|rows| !rows.is_empty());
        let (rows, live) = match live_rows {
            Some(rows) => (Some(rows), true),
            None => (
                fields
                    .and_then(|f| f.get("quotes"))
                    .and_then(Value::as_array),
                false,
            ),
        };
        // `by[String(r.symbol||r.code||'')] = r` — the last row with the symbol wins.
        let row = rows.and_then(|rows| {
            rows.iter().rev().filter_map(Value::as_object).find(|row| {
                let id = crate::legacy_import::py::or(row.get("symbol"), row.get("code"));
                id.is_some_and(|id| {
                    truthy_opt(Some(id)) && crate::legacy_import::py::py_str(id) == symbol
                })
            })
        });
        item.source = if live {
            format!(
                "surface_snapshot:us_market.index_live{}",
                provider(index_live)
            )
        } else {
            "surface_snapshot:us_market.quotes".to_string()
        };
        let Some(row) = row else {
            let reason = if live {
                format!("us_market.index_live 에 {symbol} 행 없음")
            } else {
                index_live
                    .and_then(|block| text(block.get("blank_reason")))
                    .or_else(|| market.and_then(|section| text(section.blank_reason.as_ref())))
                    .or_else(|| self.no_snapshot())
                    .unwrap_or_else(|| format!("미국 지수 행 없음({symbol})"))
            };
            item.reasons.push(reason);
            return self.finish(item, Class::Close);
        };
        item.value = price_of(row);
        item.change = number(row.get("change"));
        item.change_pct = number(row.get("change_pct"));
        if item.value.is_none() {
            item.reasons.push("원천 행에 값 없음".to_string());
            return self.finish(item, Class::Close);
        }
        let row_source = if live {
            format!("surface_snapshot us_market.index_live {symbol}")
        } else {
            format!("surface_snapshot us_market.quotes {symbol}")
        };
        item.note_missing_moves(
            blank::unjudgeable(
                "전일대비 절대값 없음(원천 행에 change 없음)",
                &row_source,
                "change 없음",
            ),
            blank::unjudgeable(
                "등락률 없음(원천 행에 change_pct 없음)",
                &row_source,
                "change_pct 없음",
            ),
        );
        if live {
            item.observed(source_time(index_live));
            Self::no_row_session(&mut item);
            return self.finish(item, Class::Live("us_market"));
        }
        // `us_market.quotes` = the previous session's confirmed close (the
        // producer's own docstring); its provider timestamp is its time.
        item.reasons
            .push("실시간 지수 없음 — us_market.quotes(전일 확정 종가) 폴백".to_string());
        let stamp = epoch_time(row.get("ts_epoch"));
        match stamp.as_ref() {
            Some(stamp) => item.observed(Some(stamp)),
            None => item.observed(section_time(fields)),
        }
        item.note(
            "session",
            blank::not_applicable("전일 확정 종가 — 관측 세션 값 없음"),
        );
        self.finish(item, Class::Close)
    }

    /// USD/KRW when `fx_live` has no rate (`live_blank` says why): the lake's daily close
    /// (`kis_obs_kr` `fx_daily`), known by its KR trade date, its change against the previous
    /// close in the lake on the live path's basis (`PREV_CLOSE`, rounded as `fx_live`: change 4,
    /// percent 2). The live blank stays in the reasons so the desk shows why the live rate is
    /// missing; without a lake close either, the item is `MISSING` with both causes.
    fn fx_daily(&self, mut item: Item, live_blank: String) -> Item {
        let lake_source =
            format!("lake features.v1 MKT:KR {FX_DAILY_FEATURE} (KIS FHKST03030100 X/FX@KRW 일봉)");
        let Some(closes) = self.lake.daily_closes(MarketId::Kr, FX_DAILY_FEATURE) else {
            item.source = format!("{} · {lake_source}", item.source);
            item.reasons.push(live_blank);
            item.reasons.push(self.lake_gap(
                MarketId::Kr,
                FX_DAILY_FEATURE,
                "USD/KRW 일봉",
                "국장 관측 수집(평일 19:20 KST)이 아직 기록하지 않음",
            ));
            return self.finish(item, Class::Close);
        };
        item.source = lake_source;
        item.reasons.push(format!(
            "일별 · {} — 실시간 환율 없음, lake 일봉 종가로 대신함({live_blank})",
            trade_date(MarketId::Kr, closes.0.ts_ns)
        ));
        let stale = self.lake_age(&mut item, MarketId::Kr, FX_DAILY_FEATURE, closes.0.ts_ns);
        Self::lake_close(&mut item, MarketId::Kr, closes, 4);
        if item.change.is_some() {
            item.change_basis = Some("PREV_CLOSE".to_string());
        } else {
            item.cell(
                "change_basis",
                blank::not_ready(
                    "직전 일봉이 아직 수집되지 않음 — 등락 기준 없음",
                    Some(1),
                    Some(2),
                    "일봉",
                ),
            );
        }
        item.note(
            "session",
            blank::not_applicable("세션 값 없음 — 외환은 거래소 세션이 없는 축"),
        );
        self.finish(item, Class::LakeDaily { stale })
    }

    /// VIX from the lake: the daily close `kis_obs_us` writes, known by its US trade date, its
    /// change against the previous close in the lake (change and percent rounded to 2). Its
    /// `change_basis` stays blank: that cell is the night futures', the perp's and USD/KRW's own.
    fn vix(&self) -> Item {
        let mut item = Item::new("VIX", "VIX", "US", "VOLATILITY");
        item.source =
            format!("lake features.v1 MKT:US {VIX_FEATURE} (KIS FHKST03030100 N/VIX 일봉)");
        let Some(closes) = self.lake.daily_closes(MarketId::Us, VIX_FEATURE) else {
            item.reasons.push(self.lake_gap(
                MarketId::Us,
                VIX_FEATURE,
                "VIX 일봉",
                "미장 관측 수집(08:10 KST 화–토)이 아직 기록하지 않음(설치 뒤 첫 실행부터 적재)",
            ));
            return self.finish(item, Class::Close);
        };
        let stale = self.lake_age(&mut item, MarketId::Us, VIX_FEATURE, closes.0.ts_ns);
        Self::lake_close(&mut item, MarketId::Us, closes, 2);
        item.cell(
            "change_basis",
            blank::not_applicable(
                "등락 기준(change_basis)은 야간선물·perp·환율이 스스로 밝히는 칸 — VIX 의 등락은 lake 직전 일봉 종가 대비",
            ),
        );
        item.note(
            "session",
            blank::not_applicable("일봉 종가 — 관측 세션 값 없음"),
        );
        self.finish(item, Class::LakeDaily { stale })
    }

    /// Whether the lake close at `ts_ns` is stale by `ui.market_context.v1`'s rule for `feature`
    /// ([`LakeFeatures::daily_age`]); a stale one says so in the row with its date and the rule —
    /// an old close is never shown as if current.
    fn lake_age(&self, item: &mut Item, market: MarketId, feature: &str, ts_ns: i64) -> bool {
        let now_ns = self.now_us.saturating_mul(1_000);
        let (stale, rule, minutes) = self.lake.daily_age(market, feature, ts_ns, now_ns);
        if stale {
            let limit = minutes.map_or_else(
                || format!("규칙 {rule}"),
                |m| format!("{}시간 기준(규칙 {rule})", m / 60),
            );
            item.reasons.push(format!(
                "lake 일봉 {} — {limit} 초과, 낡은 종가(현재 값으로 읽지 말 것)",
                trade_date(market, ts_ns)
            ));
        }
        stale
    }

    /// Fills `item` from a lake daily close: the value, known by `market`'s trade date of its
    /// open label ([`Item::daily`]); the change against the previous close in the lake (change
    /// rounded to `digits`, percent to 2), or why there is none.
    fn lake_close(
        item: &mut Item,
        market: MarketId,
        (latest, previous): (DailyPoint, Option<DailyPoint>),
        digits: usize,
    ) {
        item.value = Some(json!(latest.value));
        if let Some(previous) = previous {
            let change = latest.value - previous.value;
            item.change = Some(json!(py_round(change, digits)));
            if previous.value != 0.0 {
                item.change_pct = Some(json!(py_round(change / previous.value * 100.0, 2)));
            }
        }
        let source = format!("lake features.v1 MKT:{}", market.code());
        let pct_blank = if previous.is_some() {
            blank::unjudgeable("등락률 없음 — 직전 일봉 종가가 0", &source, "직전 종가 0")
        } else {
            blank::not_ready(
                "등락률 없음 — 직전 일봉이 아직 수집되지 않음",
                Some(1),
                Some(2),
                "일봉",
            )
        };
        item.note_missing_moves(
            blank::not_ready(
                "전일대비 없음 — 직전 일봉이 아직 수집되지 않음",
                Some(1),
                Some(2),
                "일봉",
            ),
            pct_blank,
        );
        item.daily(Some(trade_date(market, latest.ts_ns).as_str()));
    }

    /// Why the lake has no daily close of `feature`: the market's partitions unread or absent
    /// ([`LakeFeatures::market_blank`]), else the feature was never written (`first_run` says
    /// what writes it).
    fn lake_gap(&self, market: MarketId, feature: &str, what: &str, first_run: &str) -> String {
        let at = format!("lake features MKT:{} {feature}", market.code());
        match self.lake.market_blank(market) {
            Some(why) => format!("{what} 없음({why}) · {at}"),
            None => format!("{what} 미적재 — {first_run} · {at}"),
        }
    }

    /// The completed session closes of `item`'s small chart, oldest first (at most
    /// [`SPARK_SESSIONS`]) and their source, or why there are none — the item's own history:
    /// KOSPI · KOSDAQ the index daily cache ([`rules::index_closes`]), USD/KRW · VIX the lake's
    /// daily closes ([`LakeFeatures::macro_points`]), SPY · QQQ · DIA the lake `D1` bars the atlas
    /// read ([`usable_closes`]); the night futures, the perp and the night fear-greed score have no
    /// daily history anywhere.
    fn spark_closes(
        &self,
        key: &str,
        sources: &crate::legacy_import::Sources,
    ) -> Result<(Vec<(String, f64)>, String), Value> {
        let lake_points = |market: MarketId, feature: &str, what: &str, first_run: &str| {
            let points = self.lake.macro_points(market, feature);
            let start = points.len().saturating_sub(SPARK_SESSIONS);
            let closes: Vec<(String, f64)> = points[start..]
                .iter()
                .map(|p| (trade_date(market, p.ts_ns), p.value))
                .collect();
            if closes.is_empty() {
                let why = self.lake_gap(market, feature, what, first_run);
                return Err(blank::not_ready(why, Some(0), Some(2), "일봉"));
            }
            Ok((
                closes,
                format!("lake features.v1 MKT:{} {feature}", market.code()),
            ))
        };
        let history = |outcome: &Outcome<Value>, source: SourceId| {
            rules::index_closes(outcome, SPARK_SESSIONS)
                .map(|closes| (closes, source.rel_path().to_string()))
                .map_err(|why| blank::unjudgeable(why, source.rel_path(), "지수 이력 없음"))
        };
        match key {
            "KOSPI" => history(&sources.kospi_history.outcome, SourceId::KospiIndexHistory),
            "KOSDAQ" => history(
                &sources.kosdaq_history.outcome,
                SourceId::KosdaqIndexHistory,
            ),
            "USDKRW" => lake_points(
                MarketId::Kr,
                FX_DAILY_FEATURE,
                "USD/KRW 일봉",
                "국장 관측 수집(평일 19:20 KST)이 아직 기록하지 않음",
            ),
            "VIX" => lake_points(
                MarketId::Us,
                VIX_FEATURE,
                "VIX 일봉",
                "미장 관측 수집(08:10 KST 화–토)이 아직 기록하지 않음",
            ),
            "US_SPY" | "US_QQQ" | "US_DIA" => {
                let symbol = key.trim_start_matches("US_");
                let lake = "data/lake/canonical/bars market=US tf=D1";
                // No US `D1` close at hand at all — the atlas has not read the lake yet (a first
                // tick) or holds no US daily month — is one reason: the two cannot be told apart
                // before the atlas reads, and a reason that flipped between them would republish
                // an unchanged strip.
                let Some(series) = self.us_d1.filter(|series| !series.is_empty()) else {
                    return Err(blank::not_ready(
                        "미장 lake 일봉을 아직 읽지 못함 — 지도가 lake 일봉을 읽기 전이거나 미장 일봉 달 구획이 없음",
                        None,
                        None,
                        "",
                    ));
                };
                let now_ns = self.now_us.saturating_mul(1_000);
                let closes = series
                    .get(symbol)
                    .map(|rows| usable_closes(rows, now_ns).0)
                    .unwrap_or_default();
                let start = closes.len().saturating_sub(SPARK_SESSIONS);
                let closes: Vec<(String, f64)> = closes
                    .iter()
                    .skip(start)
                    .map(|(date, close)| (date_text(*date), *close))
                    .collect();
                if closes.is_empty() {
                    return Err(blank::not_ready(
                        format!("lake 일봉 최근 달에 {symbol} 행이 없음 — 일봉 적재 전"),
                        Some(0),
                        Some(2),
                        "일봉",
                    ));
                }
                Ok((closes, format!("{lake} {symbol}")))
            }
            "KR_NIGHT_FUTURES" | "KR200_PERP" => Err(blank::not_applicable(
                "야간 세션의 지금 값만 수집하는 축 — 일별 종가 이력을 쌓는 원천이 없어 작은 차트 없음",
            )),
            _ => Err(blank::not_applicable(
                "야간 합성 점수 — 일별 이력을 쌓는 원천이 없어 작은 차트 없음",
            )),
        }
    }

    /// Attaches `item`'s small chart: its completed session closes ([`Strip::spark_closes`]), then
    /// the item's own value as the last point when it is later than the last close — `LIVE` while
    /// the session runs (the strip's `LIVE` status), `CLOSE` for a finished session's value the
    /// history does not hold yet. A `STALE` value is never drawn as a point: its date is not
    /// knowable (a fetch time, not the market's).
    fn spark(&self, item: &mut Item, sources: &crate::legacy_import::Sources) {
        let (closes, source) = match self.spark_closes(item.key, sources) {
            Ok(found) => found,
            Err(why) => {
                item.cell("spark", why);
                return;
            }
        };
        let market = if item.market == "US" {
            MarketId::Us
        } else {
            MarketId::Kr
        };
        let date = item.trade_date.clone().or_else(|| {
            item.as_of_us
                .map(|us| trade_date(market, us.saturating_mul(1_000)))
        });
        let kind = match item.status {
            "LIVE" => Some("LIVE"),
            "CLOSE" => Some("CLOSE"),
            _ => None,
        };
        let mut points: Vec<Value> = closes
            .into_iter()
            .map(|(date, close)| json!({"date": date, "value": close, "kind": "CLOSE"}))
            .collect();
        let last = points
            .last()
            .and_then(|p| p["date"].as_str())
            .map(str::to_string);
        if let (Some(kind), Some(date), Some(value)) =
            (kind, date, item.value.as_ref().and_then(Value::as_f64))
            && last.as_deref().is_some_and(|last| date.as_str() > last)
        {
            if points.len() >= SPARK_SESSIONS {
                points.remove(0);
            }
            points.push(json!({"date": date, "value": value, "kind": kind}));
        }
        item.spark = Some(json!({"points": points, "source": source}));
    }
}

/// `market`'s civil date (`YYYY-MM-DD`) of a lake daily row: `kis_observe` labels the row with
/// that date's regular-session open in the market's calendar.
fn trade_date(market: MarketId, ts_ns: i64) -> String {
    stock_data::calendar::local_datetime(ts_ns, stock_data::calendar::market_tz(market))
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

/// `ui.index_strip.v1` — see the module documentation for the rules. `lake` is the reader the
/// materializer refreshed this tick (VIX and the USD/KRW fallback are its daily closes); `us_d1`
/// the US lake `D1` closes the atlas tree read (SPY · QQQ · DIA small charts), `None` before the
/// atlas read the lake once.
pub fn index_strip(ctx: &Context<'_>, lake: &LakeFeatures, us_d1: Option<&Series>) -> ModelOutput {
    let importer = ctx.importer;
    let s = &importer.sources;
    let strip = Strip {
        digest: ctx.snapshot.live(),
        freshness: &ctx.freshness,
        freshness_text: &ctx.freshness_text,
        lake,
        us_d1,
        now_us: ctx.now_us,
    };
    let kospi = rules::index_close(&s.kospi_history.outcome);
    let kosdaq = rules::index_close(&s.kosdaq_history.outcome);
    let mut items = [
        strip.kr_index(
            "KOSPI",
            "KOSPI",
            "index",
            &kospi,
            SourceId::KospiIndexHistory,
        ),
        strip.kr_index(
            "KOSDAQ",
            "KOSDAQ",
            "kosdaq",
            &kosdaq,
            SourceId::KosdaqIndexHistory,
        ),
        strip.night_row(
            "KR_NIGHT_FUTURES",
            "KOSPI200 야간선물",
            "night_futures",
            "KOSPI200 야간선물 미수집",
        ),
        strip.night_row(
            "KR200_PERP",
            "KOSPI200 perp(역외)",
            "index_perp",
            "지수 perp 없음 — kr_night_live.index_perp 가 비어 있고 원천이 사유를 싣지 않았다",
        ),
        strip.fx(),
        strip.us_index("US_SPY", "S&P 500 (SPY)", "SPY"),
        strip.us_index("US_QQQ", "NASDAQ 100 (QQQ)", "QQQ"),
        strip.us_index("US_DIA", "DOW (DIA)", "DIA"),
        strip.vix(),
        strip.night_scalar("KR_FEAR_GREED", "공포·탐욕", "SENTIMENT"),
    ];
    for item in &mut items {
        strip.spark(item, s);
    }
    ModelOutput {
        data: json!({
            "items": items.iter().map(Item::to_value).collect::<Vec<_>>(),
        }),
        files: vec![
            surface_file(ctx),
            file(
                importer,
                SourceId::KospiIndexHistory,
                "지수 이력 없음(지수 이력 준비 작업이 아직 돌지 않음)",
            ),
            file(
                importer,
                SourceId::KosdaqIndexHistory,
                "지수 이력 없음(지수 이력 준비 작업이 아직 돌지 않음)",
            ),
            lake.lake_file(MarketId::Us),
            lake.lake_file(MarketId::Kr),
        ],
        volatile: &[],
    }
}

// ------------------------------------------------------------------ symbols

/// `source.files` of the two universe masters, with `UniverseReader`'s reasons.
pub fn symbol_files(importer: &Importer) -> Vec<SourceFile> {
    let s = &importer.sources;
    let entry = |source: SourceId, reason: Option<String>| {
        let state = importer.file_state(source);
        let overrule = match state.status {
            SourceStatus::Unreadable => reason.clone().map(|r| (SourceStatus::Unreadable, r)),
            _ => None,
        };
        SourceFile::of(&state, overrule, reason.as_deref().unwrap_or_default())
    };
    vec![
        entry(
            SourceId::KisSectorMaster,
            universe::kr_blank_reason(&s.kr_master.outcome),
        ),
        entry(
            SourceId::UsUniverseMaster,
            universe::us_blank_reason(&s.us_master.outcome),
        ),
    ]
}

fn text_or_null(value: Option<&String>) -> Value {
    match value {
        Some(text) if !text.is_empty() => json!(text),
        _ => Value::Null,
    }
}

/// `ui.symbol_dictionary.v1` — every index row, KR then US, in index order,
/// as rows of [`DICTIONARY_COLUMNS`]. `name_en` is the US English name;
/// `name_ko` is kept only where it differs from `name` (for the US master it
/// is `name` whenever present, so it is almost always `null`). With `name`
/// these are the whole input of the search rule.
pub fn dictionary(kr: &Outcome<Vec<UniverseItem>>, us: &Outcome<Vec<UniverseItem>>) -> Value {
    let rows: Vec<Value> = [kr, us]
        .into_iter()
        .filter_map(Outcome::loaded)
        .flatten()
        .map(|item| {
            let name_ko = item
                .name_ko
                .as_ref()
                .filter(|ko| !ko.is_empty() && **ko != item.name);
            json!([
                item.code,
                item.name,
                text_or_null(item.name_en.as_ref()),
                item.market,
                item.analysis_market,
                text_or_null(name_ko),
            ])
        })
        .collect();
    let reasons: Vec<String> = [universe::kr_blank_reason(kr), universe::us_blank_reason(us)]
        .into_iter()
        .flatten()
        .collect();
    json!({
        "columns": DICTIONARY_COLUMNS,
        "universe_count": rows.len(),
        "rows": rows,
        "blank_reason": (!reasons.is_empty()).then(|| reasons.join("; ")),
    })
}

/// `ui.symbol_search.v1` data for one search.
pub fn search_data(result: &SearchResult<'_>) -> Value {
    json!({
        "query": result.query,
        "results": result.results.iter().map(|item| json!({
            "code": item.code,
            "name": item.name,
            "market": item.market,
            "analysis_market": item.analysis_market,
        })).collect::<Vec<_>>(),
        "universe_count": result.universe_count,
        "blank_reason": result.blank_reason,
    })
}

// ------------------------------------------------------------------- health

/// Process facts the health model reports beside the sources.
#[derive(Clone, Debug)]
pub struct HealthFacts<'a> {
    /// Bound address.
    pub bind: &'a str,
    /// Process start, µs since epoch.
    pub started_at_us: i64,
    /// OS process id.
    pub pid: u32,
    /// Importer poll interval.
    pub poll_interval_ms: u64,
    /// `ui/desk/dist` directory served as static files.
    pub assets: &'a Path,
    /// `(schema, snapshot_id, generated_at)` of the published read models.
    pub read_models: Vec<(&'static str, String, String)>,
    /// The Rust authority marker (`data/state/rust-authority.v1`) is present with
    /// its preamble: the cutover happened, and the legacy bot's own files
    /// ([`RETIRED_WITH_RUST_AUTHORITY`]) are no longer expected.
    pub rust_authority: bool,
}

/// Sources that only the legacy Python bot writes — its kill file, its
/// dashboard's control queue, its runner pid and its shadow ledgers. After the
/// cutover (the Rust authority marker) nothing writes them any more, so their
/// absence is the retired bot's, not a missing input: the health model lists
/// them apart (`retired_sources`) instead of among the sources. The safety model
/// still reads them as before.
pub const RETIRED_WITH_RUST_AUTHORITY: [&str; 5] = [
    "kill_switch",
    "control_requests",
    "runner_pid",
    "kr_trade_events",
    "us_trade_events",
];

/// Every source's effective `source.files` entry, once, in [`SourceId::ALL`]
/// order: the first entry one of `groups` (the models' `files`) holds for it,
/// so the health model shows the same verdicts (`STALE`, a schema refusal) the
/// read models applied.
pub fn health_files(groups: &[&[SourceFile]]) -> Vec<SourceFile> {
    SourceId::ALL
        .into_iter()
        .filter_map(|source| {
            groups
                .iter()
                .flat_map(|files| files.iter())
                .find(|file| file.name == source.name())
                .cloned()
        })
        .collect()
}

/// `ui.health.v1` as the importer publishes it: service, build, bind, start
/// time and every source's state. `ws` and `importer{alive, last_tick_at}`
/// are added by the request handler, because an importer that has stopped
/// cannot report that it stopped. `files` come from [`health_files`].
pub fn health(importer: &Importer, files: &[SourceFile], facts: &HealthFacts<'_>) -> ModelOutput {
    let (retired, files): (Vec<&SourceFile>, Vec<&SourceFile>) = files
        .iter()
        .partition(|file| facts.rust_authority && RETIRED_WITH_RUST_AUTHORITY.contains(&file.name));
    let retired_sources: Vec<Value> = retired
        .iter()
        .map(|file| {
            json!({
                "name": file.name,
                "path": file.path,
                "status": file.status.code(),
                "reason": "구 봇 · 은퇴 — Rust 권한 표지(data/state/rust-authority.v1)가 있어 구 파이썬 봇의 파일은 더 쓰이지 않음",
            })
        })
        .collect();
    let sources: Vec<Value> = files
        .iter()
        .map(|file| {
            let state = SourceId::ALL
                .into_iter()
                .find(|source| source.name() == file.name)
                .map(|source| importer.file_state(source));
            let mut row = file.to_value();
            if let Value::Object(map) = &mut row {
                map.insert(
                    "bytes".to_string(),
                    json!(state.as_ref().and_then(|s| s.meta).map(|meta| meta.len)),
                );
                map.insert(
                    "parse_ms".to_string(),
                    json!(state.and_then(|s| s.parse_ms).map(|ms| py_round(ms, 1))),
                );
            }
            row
        })
        .collect();
    let assets_present = facts.assets.is_dir();
    let data = json!({
        "service": "stock-surface",
        "process_mode": "STANDALONE_SERVE",
        "build": {
            "package": env!("CARGO_PKG_NAME"),
            "version": env!("CARGO_PKG_VERSION"),
            "profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        },
        "bind": facts.bind,
        "started_at": rfc3339_micros(facts.started_at_us),
        "pid": facts.pid,
        "poll_interval_ms": facts.poll_interval_ms,
        "source_kind": super::envelope::SOURCE_KIND,
        "assets": {
            "path": facts.assets.display().to_string(),
            "status": if assets_present { "OK" } else { "MISSING" },
            "blank_reason": (!assets_present).then_some("ui/desk/dist 없음 — UI 빌드 전(정적 요청은 503)"),
        },
        "sources": sources,
        "retired_sources": retired_sources,
        "read_models": facts.read_models.iter().map(|(schema, id, at)| json!({
            "schema": schema, "snapshot_id": id, "generated_at": at,
        })).collect::<Vec<_>>(),
    });
    ModelOutput {
        data,
        files: files.into_iter().cloned().collect(),
        volatile: &[],
    }
}
