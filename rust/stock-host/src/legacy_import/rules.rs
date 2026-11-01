//! Ports of the Python dashboard projection rules the §14 read models need,
//! plus the few rules `plan/UI.md` §14 adds on top of them.
//!
//! One function per rule; every threshold, message and ordering of a ported
//! rule is the Python one. The §14 additions are marked as such; their
//! sentences name an absolute KST time, never "N분 전" (plan/UI.md §15 — a
//! published sentence must not change every minute). A ported Python sentence
//! that carries an age (`data_freshness`) keeps it here, so the
//! parity tests compare it word for word; the publication layer
//! (`surface_http::models`) rewrites it before it is served.
//!
//! | Rust | Source |
//! |---|---|
//! | [`data_freshness`] | `surface_reader._data_freshness` / `_offline_snapshot` / `SurfaceReader._build_state` |
//! | [`derive_alerts`] | `dashboard/app.py::derive_alerts` |
//! | [`kill_active`] | `shared/contracts/operator_control.kill_active_from_state` |
//! | [`pause_active`] | `risk/kill_switch.read_pause_active` (the core reader — no `auto_release_at`) |
//! | [`runner_process`] | `DevStatusReader._proc_row` (PID file + process alive + `stockbot.app.runner` in the command line), through the read-only `supervisor::os` queries |
//! | [`runner_watchdog`] | `OpsReader._runner_watchdog` (stamp + ledger) |
//! | [`watchdog_stale`] | §14: a verdict older than three check intervals is not shown |
//! | [`state_dir_mismatch`] | §14: the export's `producer_roots.state_dir_resolved` against the state directory read here |
//! | [`owner_requests`] | `owner_requests.load_owner_requests` + `project_owner_requests` |
//! | [`index_close`] | `dashboard/app.py` `/api/indices` |

use std::io;
use std::path::Path;

use serde_json::Value;

use super::py::{
    finite_lenient, kst_text, or, parse_iso_or_none, parse_iso_text, py_clip, py_fixed, py_round,
    py_str, py_strip, rfc3339_micros, truthy, truthy_opt,
};
use super::surface::SurfaceDigest;
use super::{LedgerTail, Outcome, PidFile, SourceId};
use crate::supervisor::os::Identity;

/// `surface_reader._EXPECTED_SCHEMA`.
pub const SURFACE_SCHEMA: &str = "surface_snapshot.v1";
/// `surface_reader.SNAPSHOT_STALE_AFTER_MIN`.
pub const SNAPSHOT_STALE_AFTER_MIN: f64 = 5.0;
/// §14: a live value is stale after 5 minutes.
pub const LIVE_STALE_AFTER_SEC: i64 = 300;
/// Mirror of `scripts/ops/stock_analysis_worker.py::_RUNNER_WATCHDOG_CHECK_SEC`,
/// used only when the stamp does not carry its own `check_interval_sec`.
pub const WATCHDOG_CHECK_SEC_DEFAULT: f64 = 300.0;
/// `dev_reader._DAEMONS["trade_runner"]`: the module token a runner command line holds.
pub const RUNNER_MODULE: &str = "stockbot.app.runner";

const MICROS: f64 = 1_000_000.0;

/// A producer time value as RFC 3339 UTC, or why it is not one.
///
/// Absent/`null` = `(None, None)`; a string `parse_iso_or_none` reads =
/// `(Some(rfc3339), None)`; anything else = `(None, Some(reason))`.
pub fn iso(value: Option<&Value>, what: &str) -> (Option<String>, Option<String>) {
    match value {
        None | Some(Value::Null) => (None, None),
        Some(Value::String(text)) => match parse_iso_text(text).and_then(rfc3339_micros) {
            Some(stamp) => (Some(stamp), None),
            None => (None, Some(format!("{what} 해석 불가({text})"))),
        },
        Some(other) => (None, Some(format!("{what} 가 시각 문자열이 아님({other})"))),
    }
}

/// The surface export as `SurfaceReader` classifies it.
pub enum Snapshot<'a> {
    /// Parsed, object, `schema_version == surface_snapshot.v1` (`data_status="live"`).
    Live(&'a SurfaceDigest),
    /// Absent (`data_status="offline"`).
    Offline,
    /// Unreadable, not an object or another schema (`data_status="broken"`); the error.
    Broken(String),
}

impl<'a> Snapshot<'a> {
    /// `SurfaceReader._build_state`'s three-way split.
    pub fn classify(outcome: &'a Outcome<SurfaceDigest>) -> Snapshot<'a> {
        match outcome {
            Outcome::Missing => Snapshot::Offline,
            Outcome::Unreadable(error) => {
                Snapshot::Broken(py_clip(&format!("표면 스냅샷 손상: {error}"), 300))
            }
            Outcome::Loaded(digest) => {
                if digest.is_object
                    && digest.schema_version.as_ref().and_then(Value::as_str)
                        == Some(SURFACE_SCHEMA)
                {
                    Snapshot::Live(digest)
                } else {
                    Snapshot::Broken("표면 스냅샷 스키마 불일치(구/미지원 버전).".to_string())
                }
            }
        }
    }

    /// The digest, when live.
    pub fn live(&self) -> Option<&'a SurfaceDigest> {
        match self {
            Snapshot::Live(digest) => Some(digest),
            Snapshot::Offline | Snapshot::Broken(_) => None,
        }
    }
}

/// `data_freshness` — the display authority for the export's age (KP-4.5⑥).
#[derive(Clone, Debug, PartialEq)]
pub struct Freshness {
    /// `LIVE|DEGRADED|STALE` for a live file, `OFFLINE|BROKEN` otherwise. (`FALLBACK` — the
    /// benchmark race's unconverted series, the watchlist's stale prices — went with those
    /// retired sections, FIX-1021 B6.)
    pub level: &'static str,
    /// The Python reason sentence.
    pub reason: String,
    /// `generated_at_utc` as µs since epoch, when it parses.
    pub generated_at_us: Option<i64>,
    /// Unrounded age in seconds.
    pub age_seconds: Option<f64>,
    /// `round(age_seconds / 60, 1)`.
    pub age_minutes: Option<f64>,
    /// Sections whose `section_health` is `BROKEN`, sorted.
    pub broken_sections: Vec<String>,
    /// Sections whose `section_health` is `STALE`, sorted.
    pub stale_sections: Vec<String>,
    /// Sections whose `section_health` is `UNSUPPORTED`, sorted.
    pub unsupported_sections: Vec<String>,
}

/// `surface_reader._age_text`.
pub fn age_text(minutes: f64) -> String {
    if minutes < 90.0 {
        format!("{}분", py_fixed(minutes, 0))
    } else if minutes < 60.0 * 48.0 {
        format!("{}시간", py_fixed(minutes / 60.0, 1))
    } else {
        format!("{}일", py_fixed(minutes / 1440.0, 1))
    }
}

/// `_data_freshness` for a live file, `_offline_snapshot`'s level for the others.
pub fn data_freshness(snapshot: &Snapshot<'_>, now_us: i64) -> Freshness {
    let digest = match snapshot {
        Snapshot::Offline => {
            return Freshness::without_file("OFFLINE", "표면 스냅샷 없음(정상 — 봇 export 전).");
        }
        Snapshot::Broken(error) => return Freshness::without_file("BROKEN", error),
        Snapshot::Live(digest) => digest,
    };
    let generated_at_us = parse_iso_or_none(digest.generated_at_utc.as_ref());
    let age_seconds = generated_at_us.map(|at| (now_us - at) as f64 / MICROS);
    let age_minutes = age_seconds.map(|seconds| py_round(seconds / 60.0, 1));
    let health = digest.section("section_health");
    let with = |wanted: &str| -> Vec<String> {
        health.map_or_else(Vec::new, |section| {
            section
                .fields
                .iter()
                // A retired section is no section any more (`desk_projection::RETIRED`).
                .filter(|(name, value)| {
                    value.as_str() == Some(wanted)
                        && !super::desk_projection::is_retired(name.as_str())
                })
                .map(|(name, _)| name.clone())
                .collect()
        })
    };
    let (broken, stale_sections, unsupported) =
        (with("BROKEN"), with("STALE"), with("UNSUPPORTED"));
    let (level, mut reason) = match age_minutes {
        None => (
            "STALE",
            "스냅샷에 생성 시각이 없어 나이를 알 수 없다(신선하다고 가정하지 않는다).".to_string(),
        ),
        Some(minutes) if minutes > SNAPSHOT_STALE_AFTER_MIN => (
            "STALE",
            format!(
                "마지막 export 로부터 {} 경과 — 화면의 값은 전부 그 시점의 기록이다(실시간 아님).",
                age_text(minutes)
            ),
        ),
        Some(_) if !broken.is_empty() || !stale_sections.is_empty() => {
            let mut parts = Vec::new();
            if !broken.is_empty() {
                parts.push(format!("손상 구획 {}", broken.join(", ")));
            }
            if !stale_sections.is_empty() {
                parts.push(format!("낡은 구획 {}", stale_sections.join(", ")));
            }
            (
                "DEGRADED",
                format!("{} — 나머지 구획은 정상 관측 중.", parts.join(" · ")),
            )
        }
        Some(minutes) => (
            "LIVE",
            format!(
                "마지막 export {} 전 — 전 구획 정상 관측.",
                age_text(minutes)
            ),
        ),
    };
    if !unsupported.is_empty() {
        reason.push_str(&format!(
            " (아직 켜지지 않은 축 {}개: {})",
            unsupported.len(),
            unsupported.join(", ")
        ));
    }
    Freshness {
        level,
        reason,
        generated_at_us,
        age_seconds,
        age_minutes,
        broken_sections: broken,
        stale_sections,
        unsupported_sections: unsupported,
    }
}

impl Freshness {
    fn without_file(level: &'static str, reason: &str) -> Freshness {
        Freshness {
            level,
            reason: reason.to_string(),
            generated_at_us: None,
            age_seconds: None,
            age_minutes: None,
            broken_sections: Vec::new(),
            stale_sections: Vec::new(),
            unsupported_sections: Vec::new(),
        }
    }
}

/// One operator alert (`[{code, severity, detail}]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alert {
    /// Alert code.
    pub code: String,
    /// `critical|warning|info`.
    pub severity: &'static str,
    /// Detail sentence.
    pub detail: String,
}

/// `str(x or y or default)` over two optional JSON values.
fn text_or(first: Option<&Value>, second: Option<&Value>, default: &str) -> String {
    match or(first, second) {
        Some(value) if truthy(value) => py_str(value),
        _ => default.to_string(),
    }
}

/// `derive_alerts(snapshot)` — only facts the export itself states.
pub fn derive_alerts(snapshot: &Snapshot<'_>, freshness: &Freshness) -> Vec<Alert> {
    let mut alerts = Vec::new();
    let digest = snapshot.live();
    let system = |key: &str| digest.and_then(|d| d.field("system", key));
    if truthy_opt(system("kill_switch_active")) {
        alerts.push(Alert {
            code: "KILL_SWITCH_ON".to_string(),
            severity: "critical",
            detail: text_or(system("kill_switch_reason"), None, ""),
        });
    }
    if let Some(anomaly) = digest.and_then(|d| d.field("producer_roots", "state_layer_anomaly"))
        && truthy(anomaly)
    {
        alerts.push(Alert {
            code: "STATE_LAYER_ANOMALY".to_string(),
            severity: "critical",
            detail: py_str(anomaly),
        });
    }
    if matches!(freshness.level, "STALE" | "OFFLINE" | "BROKEN") {
        alerts.push(Alert {
            code: format!("DATA_{}", freshness.level),
            severity: if freshness.level == "BROKEN" {
                "critical"
            } else {
                "warning"
            },
            detail: freshness.reason.clone(),
        });
    }
    for name in &freshness.broken_sections {
        let section = digest.and_then(|d| d.section(name));
        let error = section.and_then(|s| s.error.as_ref());
        let blank = section.and_then(|s| s.blank_reason.as_ref());
        let mut detail: Option<String> = or(error, blank).filter(|v| truthy(v)).map(py_str);
        if detail.is_none()
            && let Some(errors) = section.map(|s| &s.errors)
            && errors.object_rows > 0
            && let Some(head) = &errors.first
        {
            let more = if errors.object_rows > 1 {
                format!(" 외 {}건", errors.object_rows - 1)
            } else {
                String::new()
            };
            let left = text_or(head.symbol.as_ref(), head.code.as_ref(), "");
            let right = text_or(head.detail.as_ref(), head.code.as_ref(), "");
            let joined = format!("{left} {right}");
            detail = Some(format!("{}{more}", py_strip(&joined)));
        }
        let detail = match detail.filter(|text| !text.is_empty()) {
            Some(text) => text,
            None => text_or(
                section.and_then(|s| s.error_code.as_ref()),
                None,
                "구획 상태 BROKEN(사유 미기재)",
            ),
        };
        alerts.push(Alert {
            code: format!("SECTION_BROKEN:{name}"),
            severity: "warning",
            detail,
        });
    }
    if truthy_opt(system("entry_paused")) {
        alerts.push(Alert {
            code: "ENTRY_PAUSED".to_string(),
            severity: "info",
            detail: text_or(system("entry_pause_reason"), None, "신규 진입 잠금"),
        });
    }
    alerts
}

/// `kill_active_from_state(raw, file_exists=path.exists(), now)` for
/// `kill_switch.json`.
///
/// Absent = inactive; present but unreadable or malformed = **active**
/// (a damaged switch is frozen, the core's direction); `active: true` stops
/// counting once `auto_release_at` has passed.
pub fn kill_active(outcome: &Outcome<Value>, now_us: i64) -> bool {
    match outcome {
        Outcome::Missing => false,
        Outcome::Unreadable(_) => true,
        Outcome::Loaded(raw) => {
            let Some(active) = raw.as_object().and_then(|map| map.get("active")) else {
                return true;
            };
            match active {
                Value::Bool(false) => false,
                Value::Bool(true) => !auto_release_reached(raw.get("auto_release_at"), now_us),
                _ => true,
            }
        }
    }
}

/// `risk/kill_switch.read_pause_active` for `entry_pause.json` — the core's
/// reader: absent = not paused; unreadable, not an object or a non-bool
/// `active` = **paused**; otherwise `active`. There is no `auto_release_at`
/// for the pause (the dashboard's shared `_active_state` applies the kill
/// switch's; the core does not, and the core decides).
pub fn pause_active(outcome: &Outcome<Value>) -> bool {
    match outcome {
        Outcome::Missing => false,
        Outcome::Unreadable(_) => true,
        Outcome::Loaded(raw) => match raw.as_object().and_then(|map| map.get("active")) {
            Some(Value::Bool(active)) => *active,
            _ => true,
        },
    }
}

/// `operator_control.auto_release_reached`: an unparseable stamp keeps the
/// switch active.
fn auto_release_reached(stamp: Option<&Value>, now_us: i64) -> bool {
    match stamp {
        None | Some(Value::Null) => false,
        Some(value) => parse_iso_or_none(Some(value)).is_some_and(|release| now_us >= release),
    }
}

/// `kill.get("reason") if kill_active else None` (and the same for the pause).
pub fn control_field<'a>(
    outcome: &'a Outcome<Value>,
    active: bool,
    key: &str,
) -> Option<&'a Value> {
    if !active {
        return None;
    }
    outcome.loaded()?.as_object()?.get(key)
}

/// §14 path check: the export states which state directory its producer
/// resolved (`producer_roots.state_dir_resolved`); when that is not the one
/// this process reads, the kill switch, the pause and the control requests
/// read here are another installation's — `Some(reason)`.
///
/// Both sides are compared without a Windows verbatim prefix, with `/` and
/// `\` unified and trailing separators dropped, case-insensitively on Windows.
/// An export that states no root is not a mismatch (nothing to compare).
pub fn state_dir_mismatch(producer: Option<&Value>, surface: &Path) -> Option<String> {
    let producer = producer
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())?;
    let surface_text = surface.display().to_string();
    if normalize_dir(producer) == normalize_dir(&surface_text) {
        return None;
    }
    Some(format!(
        "경로 불일치 — 생산자 〈{producer}〉 ≠ 표면 〈{}〉",
        surface_text.strip_prefix(r"\\?\").unwrap_or(&surface_text)
    ))
}

fn normalize_dir(path: &str) -> String {
    let path = path.trim();
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let mut unified = path.replace('\\', "/");
    while unified.len() > 1 && unified.ends_with('/') {
        unified.pop();
    }
    if cfg!(windows) {
        unified.to_lowercase()
    } else {
        unified
    }
}

/// A JSON value as display text: `null`/absent = `None`, a string as-is,
/// anything else as Python `str()`.
pub fn text(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(text) => Some(text.clone()),
        other => Some(py_str(other)),
    }
}

/// What the OS says about a pid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessState {
    /// No process holds it.
    Gone,
    /// A live process holds it.
    Alive,
    /// A process holds it but its identity could not be read.
    Opaque,
}

/// The two read-only process questions `DevStatusReader._proc_row` asks.
///
/// The production implementation is [`OsProcessQuery`] (`supervisor::os`:
/// `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION` and
/// `NtQueryInformationProcess`). It never creates, signals or terminates a
/// process. A trait so a test can answer without a real runner.
pub trait ProcessQuery {
    /// Whether the pid is held by a live process.
    ///
    /// # Errors
    ///
    /// The OS error when the question cannot be answered (unsupported
    /// platform, access failure other than denial).
    fn state(&self, pid: u32) -> io::Result<ProcessState>;

    /// The process's command line.
    ///
    /// # Errors
    ///
    /// The OS error when it cannot be read — "unknown", never "does not match".
    fn command_line(&self, pid: u32) -> io::Result<String>;
}

/// [`ProcessQuery`] over `crate::supervisor::os` (Windows; other platforms
/// answer `Unsupported`, which reads as unknown).
#[derive(Clone, Copy, Debug, Default)]
pub struct OsProcessQuery;

impl ProcessQuery for OsProcessQuery {
    fn state(&self, pid: u32) -> io::Result<ProcessState> {
        Ok(match crate::supervisor::os::identity(pid)? {
            Identity::Gone => ProcessState::Gone,
            Identity::Alive { .. } => ProcessState::Alive,
            Identity::Opaque => ProcessState::Opaque,
        })
    }

    fn command_line(&self, pid: u32) -> io::Result<String> {
        crate::supervisor::os::command_line(pid)
    }
}

/// What `.run/trade_runner.pid` and the process table say about the runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunnerProcess {
    /// The PID the file records.
    pub pid: Option<i64>,
    /// Whether that PID is a live process whose command line names the runner.
    pub alive: Option<bool>,
    /// Why `pid` or `alive` is `null`.
    pub reason: Option<String>,
}

/// `DevStatusReader._proc_row` → `_runner_alive()`:
///
/// * no PID file → `alive = false` (the Python rule: the launcher writes it);
/// * a PID file that cannot be read or holds no integer → `null` + reason
///   (§14: unreadable is unknown, not "not running");
/// * `pid <= 0` → `false` (`process_alive` refuses such a pid);
/// * otherwise the process must exist **and** its command line must contain
///   `stockbot.app.runner` (the pid-reuse guard). A process that exists but
///   whose identity or command line cannot be read is `null` + reason.
pub fn runner_process(outcome: &Outcome<PidFile>, query: &dyn ProcessQuery) -> RunnerProcess {
    let unknown = |pid: Option<i64>, reason: String| RunnerProcess {
        pid,
        alive: None,
        reason: Some(reason),
    };
    let pid = match outcome {
        Outcome::Missing => {
            return RunnerProcess {
                pid: None,
                alive: Some(false),
                reason: Some(
                    "PID 파일 없음(.run/trade_runner.pid) — 러너 미기동으로 판정".to_string(),
                ),
            };
        }
        Outcome::Unreadable(error) => {
            return unknown(None, format!("PID 파일 판독 불가: {error}"));
        }
        Outcome::Loaded(PidFile { pid: None }) => {
            return unknown(None, "PID 파일에 정수 PID 가 없음 — 판독 불가".to_string());
        }
        Outcome::Loaded(PidFile { pid: Some(pid) }) => *pid,
    };
    if pid <= 0 {
        return RunnerProcess {
            pid: Some(pid),
            alive: Some(false),
            reason: None,
        };
    }
    let Ok(os_pid) = u32::try_from(pid) else {
        return unknown(Some(pid), format!("PID {pid} 가 OS PID 범위 밖"));
    };
    match query.state(os_pid) {
        Ok(ProcessState::Gone) => RunnerProcess {
            pid: Some(pid),
            alive: Some(false),
            reason: None,
        },
        Ok(ProcessState::Alive | ProcessState::Opaque) => match query.command_line(os_pid) {
            Ok(command) => RunnerProcess {
                pid: Some(pid),
                alive: Some(command.contains(RUNNER_MODULE)),
                reason: None,
            },
            Err(error) => unknown(Some(pid), format!("PID {pid} 명령줄 조회 불가: {error}")),
        },
        Err(error) => unknown(Some(pid), format!("PID {pid} 프로세스 조회 불가: {error}")),
    }
}

/// `OpsReader._runner_watchdog()`, reduced to the fields a read model shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Watchdog {
    /// Whether a stamp or a ledger row exists (`available`).
    pub available: bool,
    /// `latest.action` (`verdict`).
    pub verdict: Option<String>,
    /// `_finite_number(latest.heartbeat_age_sec)` — the heartbeat age the
    /// watchdog measured at its last check, not now.
    pub heartbeat_age_sec: Option<f64>,
    /// `latest.runner_alive` when a bool.
    pub runner_alive: Option<bool>,
    /// `stamp.checked_at_utc or stamp.at_utc`, else the ledger row's `at_utc`.
    pub last_check_at: Option<String>,
    /// `_finite_number(stamp.check_interval_sec)` (stamp only).
    pub check_interval_sec: Option<f64>,
    /// `blank_reason`.
    pub blank_reason: Option<String>,
}

/// §14: the watchdog's verdict and heartbeat age describe its last check. A
/// check older than three check intervals (the stamp's `check_interval_sec`,
/// else the worker's 300 s) is not shown as current — `Some(reason)`. A
/// check time that is absent or unreadable cannot vouch for the verdict either.
pub fn watchdog_stale(watchdog: &Watchdog, now_us: i64) -> Option<String> {
    if !watchdog.available {
        return None;
    }
    let Some(checked) = watchdog.last_check_at.as_deref() else {
        return Some("워치독 점검 시각 없음 — 판정을 현재 값으로 싣지 않음".to_string());
    };
    let Some(checked_us) = parse_iso_text(checked) else {
        return Some(format!(
            "워치독 점검 시각 해석 불가({checked}) — 판정을 현재 값으로 싣지 않음"
        ));
    };
    let interval = watchdog
        .check_interval_sec
        .filter(|seconds| *seconds > 0.0)
        .unwrap_or(WATCHDOG_CHECK_SEC_DEFAULT);
    let age_sec = (now_us - checked_us) as f64 / MICROS;
    (age_sec > 3.0 * interval).then(|| {
        format!(
            "워치독 점검 {} — 낡음(점검 주기 {}초의 3배 초과)",
            kst_text(checked_us).unwrap_or_else(|| checked.to_string()),
            interval.round() as i64
        )
    })
}

/// `_read_json_file(path)`: (object, error).
fn read_object(source: SourceId, outcome: &Outcome<Value>) -> (Option<&Value>, Option<String>) {
    match outcome {
        Outcome::Missing => (None, None),
        Outcome::Unreadable(error) => (None, Some(format!("{}: {error}", source.file_name()))),
        Outcome::Loaded(value) if value.is_object() => (Some(value), None),
        Outcome::Loaded(_) => (
            None,
            Some(format!("{}: JSON object 아님", source.file_name())),
        ),
    }
}

/// `OpsReader._runner_watchdog` over the stamp and the ledger. The breaker
/// file (`runtime_watchdog.json`) only feeds the `breaker` block, which no §14
/// field shows, so it is not read.
pub fn runner_watchdog(stamp: &Outcome<Value>, ledger: &Outcome<LedgerTail>) -> Watchdog {
    let ledger_name = SourceId::RunnerWatchdogLedger.file_name();
    let (stamp, stamp_error) = read_object(SourceId::RunnerWatchdogStamp, stamp);
    let (event, ledger_error): (Option<&Value>, Option<String>) = match ledger {
        Outcome::Missing | Outcome::Loaded(LedgerTail::Empty) => (None, None),
        Outcome::Unreadable(error) => (None, Some(format!("{ledger_name}: {error}"))),
        Outcome::Loaded(LedgerTail::Undecodable) => {
            (None, Some(format!("{ledger_name}: UTF-8 디코딩 실패")))
        }
        Outcome::Loaded(LedgerTail::Row(row)) => (Some(row), None),
        Outcome::Loaded(LedgerTail::NotObject) => (
            None,
            Some(format!("{ledger_name}: 마지막 행이 object 아님")),
        ),
        Outcome::Loaded(LedgerTail::Invalid(error)) => (
            None,
            Some(format!("{ledger_name}: 마지막 행 판독 불가({error})")),
        ),
    };
    let errors: Vec<String> = [stamp_error, ledger_error].into_iter().flatten().collect();
    let latest = stamp.or(event);
    let last_check_at = match (stamp, event) {
        (Some(stamp), _) => or(stamp.get("checked_at_utc"), stamp.get("at_utc")),
        (None, Some(event)) => event.get("at_utc"),
        (None, None) => None,
    }
    .and_then(Value::as_str)
    .map(str::to_string);
    let Some(latest) = latest else {
        return Watchdog {
            available: false,
            verdict: None,
            heartbeat_age_sec: None,
            runner_alive: None,
            last_check_at: None,
            check_interval_sec: None,
            blank_reason: Some(if errors.is_empty() {
                "워커 watchdog 슬롯 미가동 또는 첫 검사 전".to_string()
            } else {
                errors.join("; ")
            }),
        };
    };
    Watchdog {
        available: true,
        verdict: latest
            .get("action")
            .and_then(Value::as_str)
            .map(str::to_string),
        heartbeat_age_sec: finite_lenient(latest.get("heartbeat_age_sec")),
        runner_alive: latest.get("runner_alive").and_then(Value::as_bool),
        last_check_at,
        check_interval_sec: finite_lenient(stamp.and_then(|stamp| stamp.get("check_interval_sec"))),
        blank_reason: (!errors.is_empty()).then(|| errors.join("; ")),
    }
}

/// `project_owner_requests(load_owner_requests(observe_dir))`.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnerRequests {
    /// `OK|MISSING|UNREADABLE`.
    pub status: &'static str,
    /// `open_count` (`None` when the ledger could not be read — §14: unknown is not 0).
    pub open: Option<usize>,
    /// `attention_count` (ACTION/URGENT open rows).
    pub attention: Option<usize>,
    /// Open rows, severity rank then `since_utc`.
    pub items: Vec<OwnerItem>,
    /// Python `blank_reason`.
    pub blank_reason: Option<String>,
}

/// One open owner request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnerItem {
    /// `request_id`.
    pub id: Option<String>,
    /// `title`.
    pub title: Option<String>,
    /// `severity`.
    pub severity: Option<String>,
    /// `since_utc`, RFC 3339 (`null` when absent or unreadable — the reason is
    /// in [`OwnerRequests::blank_reason`]).
    pub since: Option<String>,
}

const SEVERITIES: [&str; 3] = ["URGENT", "ACTION", "INFO"];

/// `owner_requests._sort_key`.
fn owner_sort_key(row: &serde_json::Map<String, Value>) -> (usize, String) {
    let severity = text_or(row.get("severity"), None, "INFO");
    let rank = SEVERITIES
        .iter()
        .position(|name| *name == severity)
        .unwrap_or(SEVERITIES.len());
    (rank, text_or(row.get("since_utc"), None, ""))
}

/// `project_owner_requests(load_owner_requests(...))`.
pub fn owner_requests(outcome: &Outcome<Value>) -> OwnerRequests {
    let payload = match outcome {
        Outcome::Missing => {
            return OwnerRequests {
                status: "MISSING",
                open: None,
                attention: None,
                items: Vec::new(),
                blank_reason: Some(
                    "owner 요청 원장이 아직 없습니다(분석 워커 요청 슬롯 미가동).".to_string(),
                ),
            };
        }
        Outcome::Loaded(Value::Object(map)) => map,
        Outcome::Unreadable(_) | Outcome::Loaded(_) => {
            return OwnerRequests {
                status: "UNREADABLE",
                open: None,
                attention: None,
                items: Vec::new(),
                blank_reason: Some("owner 요청 원장을 읽지 못했습니다(파일 손상).".to_string()),
            };
        }
    };
    let rows: Vec<&serde_json::Map<String, Value>> = match payload.get("requests") {
        Some(Value::Array(rows)) => rows.iter().filter_map(Value::as_object).collect(),
        _ => Vec::new(),
    };
    let mut open: Vec<&serde_json::Map<String, Value>> = rows
        .into_iter()
        .filter(|row| matches!(row.get("resolved_utc"), None | Some(Value::Null)))
        .collect();
    open.sort_by_key(|row| owner_sort_key(row));
    let attention = open
        .iter()
        .filter(|row| {
            let severity = text_or(row.get("severity"), None, "");
            severity == "ACTION" || severity == "URGENT"
        })
        .count();
    let mut reasons: Vec<String> = Vec::new();
    if open.is_empty() {
        reasons.push("지금 owner 가 해야 할 일이 없습니다(봇이 스스로 처리 중).".to_string());
    }
    let items = open
        .iter()
        .map(|row| {
            let id = text(row.get("request_id"));
            let (since, why) = iso(row.get("since_utc"), "since_utc");
            if since.is_none() {
                reasons.push(format!(
                    "요청 {} 의 since 없음{}",
                    id.as_deref().unwrap_or("(id 없음)"),
                    why.map(|why| format!(" — {why}")).unwrap_or_default()
                ));
            }
            OwnerItem {
                id,
                title: text(row.get("title")),
                severity: text(row.get("severity")),
                since,
            }
        })
        .collect();
    OwnerRequests {
        status: "OK",
        open: Some(open.len()),
        attention: Some(attention),
        blank_reason: (!reasons.is_empty()).then(|| reasons.join(" · ")),
        items,
    }
}

/// One board of `/api/indices` (last completed daily close).
#[derive(Clone, Debug, PartialEq)]
pub struct IndexClose {
    /// Latest valid bar's close.
    pub close: Option<f64>,
    /// The bar before it.
    pub prev_close: Option<f64>,
    /// `(last - prev) / prev * 100`.
    pub change_pct: Option<f64>,
    /// `YYYY-MM-DD` of the latest bar.
    pub date: Option<String>,
    /// Why there is no close.
    pub blank_reason: Option<String>,
}

impl IndexClose {
    fn blank(reason: String) -> IndexClose {
        IndexClose {
            close: None,
            prev_close: None,
            change_pct: None,
            date: None,
            blank_reason: Some(reason),
        }
    }
}

/// Python `float(value)` for a bar close. `None` = Python raises (the route
/// would 500); the port reports the cache as damaged instead.
fn bar_close(row: &[Value]) -> Option<f64> {
    let value = match row.get(3)? {
        Value::Number(number) => number.as_f64(),
        Value::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        Value::String(text) => py_strip(text).parse::<f64>().ok(),
        _ => None,
    }?;
    value.is_finite().then_some(value)
}

/// `/api/indices` for one board: the kis index daily cache's latest valid bar.
pub fn index_close(outcome: &Outcome<Value>) -> IndexClose {
    let raw = match outcome {
        Outcome::Missing => None,
        Outcome::Unreadable(error) => {
            return IndexClose::blank(py_clip(&format!("지수 캐시 손상: {error}"), 160));
        }
        Outcome::Loaded(raw) => Some(raw),
    };
    let bars = match raw.and_then(|raw| raw.get("bars")) {
        Some(Value::Object(bars)) if !bars.is_empty() => bars,
        _ => return IndexClose::blank("지수 캐시 없음(warmup_regime_index 미실행)".to_string()),
    };
    // Weekend/holiday bars are stored as null; keep lists of at least four, in
    // `sorted(bars)` order (explicitly — a map's iteration order is not a contract).
    let mut dates: Vec<(&String, &Vec<Value>)> = bars
        .iter()
        .filter_map(|(date, row)| match row {
            Value::Array(row) if row.len() >= 4 => Some((date, row)),
            _ => None,
        })
        .collect();
    dates.sort_by(|a, b| a.0.cmp(b.0));
    let Some((last_date, last_row)) = dates.last() else {
        return IndexClose::blank("지수 캐시에 유효 봉 없음".to_string());
    };
    let Some(last) = bar_close(last_row) else {
        return IndexClose::blank(format!("지수 캐시 손상: {last_date} 종가가 수치가 아님"));
    };
    let prev = match dates.len() {
        0 | 1 => None,
        n => {
            let (prev_date, prev_row) = dates[n - 2];
            match bar_close(prev_row) {
                Some(value) => Some(value),
                None => {
                    return IndexClose::blank(format!(
                        "지수 캐시 손상: {prev_date} 종가가 수치가 아님"
                    ));
                }
            }
        }
    };
    let change_pct = match prev {
        Some(prev) if prev != 0.0 => Some((last - prev) / prev * 100.0),
        _ => None,
    };
    IndexClose {
        close: Some(last),
        prev_close: prev,
        change_pct,
        date: Some(bar_date(last_date)),
        blank_reason: None,
    }
}

/// A bar key as the route prints it: `f"{d[:4]}-{d[4:6]}-{d[6:]}" if len(d) == 8 else d` (code
/// points, not bytes).
fn bar_date(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() == 8 {
        let part = |range: std::ops::Range<usize>| chars[range].iter().collect::<String>();
        format!("{}-{}-{}", part(0..4), part(4..6), part(6..8))
    } else {
        key.to_string()
    }
}

/// The last `n` valid bars of one board's index daily cache as `(YYYY-MM-DD, close)`, oldest
/// first — the bars [`index_close`] reads (null weekend/holiday bars and rows shorter than four
/// left out, in date order), for the index strip's small chart. `Err` = why there are none: no
/// cache, a damaged one, or a close that is not a number (never a shorter run that looks whole).
pub fn index_closes(outcome: &Outcome<Value>, n: usize) -> Result<Vec<(String, f64)>, String> {
    let raw = match outcome {
        Outcome::Missing => None,
        Outcome::Unreadable(error) => {
            return Err(py_clip(&format!("지수 캐시 손상: {error}"), 160));
        }
        Outcome::Loaded(raw) => Some(raw),
    };
    let bars = match raw.and_then(|raw| raw.get("bars")) {
        Some(Value::Object(bars)) if !bars.is_empty() => bars,
        _ => return Err("지수 캐시 없음(warmup_regime_index 미실행)".to_string()),
    };
    let mut dates: Vec<(&String, &Vec<Value>)> = bars
        .iter()
        .filter_map(|(date, row)| match row {
            Value::Array(row) if row.len() >= 4 => Some((date, row)),
            _ => None,
        })
        .collect();
    dates.sort_by(|a, b| a.0.cmp(b.0));
    if dates.is_empty() {
        return Err("지수 캐시에 유효 봉 없음".to_string());
    }
    let start = dates.len().saturating_sub(n);
    dates[start..]
        .iter()
        .map(|(date, row)| {
            bar_close(row)
                .map(|close| (bar_date(date), close))
                .ok_or_else(|| format!("지수 캐시 손상: {date} 종가가 수치가 아님"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn digest(document: Value) -> SurfaceDigest {
        super::super::surface::parse(document.to_string().as_bytes()).unwrap()
    }

    fn at(text: &str) -> i64 {
        super::super::py::parse_iso_text(text).unwrap()
    }

    #[test]
    fn freshness_levels_and_texts() {
        let now = at("2026-09-23T03:10:00+00:00");
        let live = digest(json!({
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-09-23T03:07:00+00:00",
            "section_health": {"a": "LIVE", "b": "UNSUPPORTED"}
        }));
        let freshness = data_freshness(&Snapshot::Live(&live), now);
        assert_eq!(freshness.level, "LIVE");
        assert_eq!(
            freshness.reason,
            "마지막 export 3분 전 — 전 구획 정상 관측. (아직 켜지지 않은 축 1개: b)"
        );
        let stale = digest(json!({
            "schema_version": "surface_snapshot.v1",
            "generated_at_utc": "2026-09-23T00:00:00+00:00"
        }));
        let freshness = data_freshness(&Snapshot::Live(&stale), now);
        assert_eq!(freshness.level, "STALE");
        assert_eq!(
            freshness.reason,
            "마지막 export 로부터 3.2시간 경과 — 화면의 값은 전부 그 시점의 기록이다(실시간 아님)."
        );
        assert_eq!(age_text(4000.0), "2.8일");
    }

    #[test]
    fn control_rule_is_fail_safe() {
        let now = at("2026-09-23T03:00:00Z");
        assert!(!kill_active(&Outcome::Missing, now));
        assert!(kill_active(&Outcome::Unreadable("x".into()), now));
        assert!(kill_active(&Outcome::Loaded(json!([1])), now));
        assert!(kill_active(&Outcome::Loaded(json!({"active": "yes"})), now));
        assert!(!kill_active(
            &Outcome::Loaded(json!({"active": false})),
            now
        ));
        assert!(kill_active(&Outcome::Loaded(json!({"active": true})), now));
        assert!(!kill_active(
            &Outcome::Loaded(json!({"active": true, "auto_release_at": "2026-09-23T02:00:00Z"})),
            now
        ));
        assert!(kill_active(
            &Outcome::Loaded(json!({"active": true, "auto_release_at": "garbage"})),
            now
        ));
    }

    /// The core's `read_pause_active` has no auto release: a passed
    /// `auto_release_at` leaves the pause on (S3).
    #[test]
    fn the_pause_follows_the_core_reader_without_auto_release() {
        assert!(!pause_active(&Outcome::Missing));
        assert!(pause_active(&Outcome::Unreadable("x".into())));
        assert!(pause_active(&Outcome::Loaded(json!("text"))));
        assert!(pause_active(&Outcome::Loaded(json!({"active": 1}))));
        assert!(!pause_active(&Outcome::Loaded(json!({"active": false}))));
        assert!(pause_active(&Outcome::Loaded(
            json!({"active": true, "auto_release_at": "2020-01-01T00:00:00Z"})
        )));
    }

    /// A fixed process-table answer (`None` = the query fails).
    struct FakeQuery {
        state: Option<ProcessState>,
        command: Option<&'static str>,
    }

    impl ProcessQuery for FakeQuery {
        fn state(&self, _pid: u32) -> io::Result<ProcessState> {
            self.state
                .ok_or_else(|| io::Error::new(io::ErrorKind::Unsupported, "unsupported"))
        }
        fn command_line(&self, _pid: u32) -> io::Result<String> {
            self.command
                .map(str::to_string)
                .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
        }
    }

    fn query(state: Option<ProcessState>, command: Option<&'static str>) -> FakeQuery {
        FakeQuery { state, command }
    }

    /// S1: liveness is the process table's answer, not the PID file's existence;
    /// S2-6: an unreadable PID file is unknown, never `false`.
    #[test]
    fn runner_liveness_checks_the_process_and_its_command_line() {
        let pid = |pid: Option<i64>| Outcome::Loaded(PidFile { pid });
        let runner = Some("python -m stockbot.app.runner --mode shadow");
        let other = Some("python -m http.server");

        let r = runner_process(&pid(Some(4242)), &query(Some(ProcessState::Alive), runner));
        assert_eq!((r.pid, r.alive, r.reason), (Some(4242), Some(true), None));
        let r = runner_process(&pid(Some(4242)), &query(Some(ProcessState::Alive), other));
        assert_eq!(r.alive, Some(false), "a reused pid is not the runner");
        let r = runner_process(&pid(Some(4242)), &query(Some(ProcessState::Gone), runner));
        assert_eq!((r.pid, r.alive), (Some(4242), Some(false)));
        let r = runner_process(&pid(Some(4242)), &query(Some(ProcessState::Opaque), None));
        assert_eq!(r.alive, None);
        assert!(r.reason.unwrap().contains("명령줄 조회 불가"));
        let r = runner_process(&pid(Some(4242)), &query(None, runner));
        assert_eq!(r.alive, None);
        assert!(r.reason.unwrap().contains("프로세스 조회 불가"));

        let r = runner_process(&Outcome::Missing, &query(Some(ProcessState::Gone), runner));
        assert_eq!((r.pid, r.alive), (None, Some(false)));
        let r = runner_process(
            &Outcome::Unreadable("denied".into()),
            &query(Some(ProcessState::Gone), runner),
        );
        assert_eq!(
            r.alive, None,
            "an unreadable PID file is unknown, not false"
        );
        assert!(r.reason.unwrap().starts_with("PID 파일 판독 불가"));
        let r = runner_process(&pid(None), &query(Some(ProcessState::Gone), runner));
        assert_eq!(r.alive, None);
        let r = runner_process(&pid(Some(0)), &query(Some(ProcessState::Alive), runner));
        assert_eq!(r.alive, Some(false));
    }

    /// S1: a watchdog verdict older than three check intervals is not current.
    #[test]
    fn a_stale_watchdog_check_is_not_shown_as_current() {
        let now = at("2026-09-23T03:00:00Z");
        let watchdog = |checked: Option<&str>, interval: Option<f64>| Watchdog {
            available: true,
            verdict: Some("healthy".into()),
            heartbeat_age_sec: Some(12.0),
            runner_alive: Some(true),
            last_check_at: checked.map(str::to_string),
            check_interval_sec: interval,
            blank_reason: None,
        };
        // 14 minutes < 3 × 300 s
        assert_eq!(
            watchdog_stale(&watchdog(Some("2026-09-23T02:46:00Z"), Some(300.0)), now),
            None
        );
        // 16 minutes > 15; the sentence names the check's KST time, not its age.
        assert_eq!(
            watchdog_stale(&watchdog(Some("2026-09-23T02:44:00Z"), Some(300.0)), now).as_deref(),
            Some("워치독 점검 2026-09-23 11:44:00 KST — 낡음(점검 주기 300초의 3배 초과)")
        );
        // no interval in the stamp → the worker's 300 s
        assert!(watchdog_stale(&watchdog(Some("2026-09-23T02:44:00Z"), None), now).is_some());
        // a shorter declared interval tightens the bound
        assert!(watchdog_stale(&watchdog(Some("2026-09-23T02:56:00Z"), Some(60.0)), now).is_some());
        assert!(watchdog_stale(&watchdog(None, Some(300.0)), now).is_some());
        assert!(watchdog_stale(&watchdog(Some("yesterday"), Some(300.0)), now).is_some());
    }

    /// S2-5: another installation's kill switch is never read as this one's.
    #[test]
    fn state_directories_are_compared_without_spelling_differences() {
        let producer = json!(r"C:\Users\x\repo\data\state");
        let same = if cfg!(windows) {
            Path::new(r"\\?\c:\users\x\repo\data\state\")
        } else {
            Path::new("C:/Users/x/repo/data/state/")
        };
        assert_eq!(state_dir_mismatch(Some(&producer), same), None);
        let other = Path::new("/Users/y/copy/data/state");
        let reason = state_dir_mismatch(Some(&producer), other).unwrap();
        assert!(reason.starts_with("경로 불일치 — 생산자 〈C:\\Users\\x\\repo\\data\\state〉"));
        assert_eq!(state_dir_mismatch(None, other), None);
        assert_eq!(state_dir_mismatch(Some(&json!("")), other), None);
    }

    #[test]
    fn index_close_follows_the_route() {
        let close = index_close(&Outcome::Loaded(json!({"bars": {
            "20260921": [1, 2, 0.5, 100.0], "20260922": [1, 2, 0.5, 110.0], "20260923": null
        }})));
        assert_eq!(close.close, Some(110.0));
        assert_eq!(close.prev_close, Some(100.0));
        // CPython: (110.0 - 100.0) / 100.0 * 100.0 == 10.0
        assert_eq!(close.change_pct, Some(10.0));
        assert_eq!(close.date.as_deref(), Some("2026-09-22"));
        assert_eq!(
            index_close(&Outcome::Missing).blank_reason.as_deref(),
            Some("지수 캐시 없음(warmup_regime_index 미실행)")
        );
    }

    #[test]
    fn index_closes_are_the_last_valid_bars_in_date_order() {
        let cache = Outcome::Loaded(json!({"bars": {
            "20260923": null, "20260922": [1, 2, 0.5, 110.0], "20260918": [1, 2, 0.5, 90.0],
            "20260921": [1, 2, 0.5, "100.0"], "20260919": [1, 2]
        }}));
        assert_eq!(
            index_closes(&cache, 2),
            Ok(vec![
                ("2026-09-21".to_string(), 100.0),
                ("2026-09-22".to_string(), 110.0)
            ])
        );
        assert_eq!(index_closes(&cache, 20).map(|c| c.len()), Ok(3));
        assert_eq!(
            index_closes(&Outcome::Missing, 20),
            Err("지수 캐시 없음(warmup_regime_index 미실행)".to_string())
        );
        let damaged = Outcome::Loaded(json!({"bars": {"20260922": [1, 2, 0.5, "x"]}}));
        assert_eq!(
            index_closes(&damaged, 20),
            Err("지수 캐시 손상: 20260922 종가가 수치가 아님".to_string())
        );
    }
}
