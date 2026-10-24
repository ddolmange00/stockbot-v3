//! `stockctl health`'s verdict as a library function: whether the platform a
//! state directory names is serving, judged only from what the supervisor and
//! its children published.
//!
//! One rule, two readers: `stockctl health` prints it (table or `--json`) and
//! `stock-surface serve` answers it on `GET /api/v1/stack/health` for a caller
//! that can only read an HTTP status (plan/UI.md §20 — the orca commander
//! center). The rows are exactly the ones `stockctl health` always printed;
//! they moved here from `bin/stockctl.rs` unchanged.
//!
//! Green needs every one of:
//!
//! * `stockctl.owner.json` naming a live supervisor process, and
//!   `stockctl.json` fresh (its own `health_stale_after_ms`), phase `SERVING`,
//!   `legacy_daemon_detected`/`legacy_autostart_detected` false and
//!   `legacy_scan_incomplete` published as `false` (absent = incomplete);
//! * every child the supervisor starts — the three §1 services, and the
//!   collector when the configuration or the supervisor's own `services` list
//!   names it — running, not `health_stale`, with a state this build knows,
//!   and serving by [`health::child_serving`].
//!
//! A missing or unreadable document is a failed row, never a pass.

use std::path::Path;

use serde_json::{Value, json};
use stock_runtime::lifecycle::{ServiceKind, ServiceState};

use super::health::{self, Child};
use super::lock;

/// One line of the report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// The document judged (`stockctl.json`, `stock-runtime.json`, …).
    pub document: String,
    /// Its status word (`SERVING`, `RUNNING`, `STALE`, `DRAINING`, `MISSING`, …).
    pub status: String,
    /// What the operator reads.
    pub detail: String,
    /// This row's own verdict — the report's `ok` is every row's (`stack_report`). A reader that
    /// judges one row apart (the desk's stack health, the adopted live execd) reads it here.
    pub ok: bool,
}

/// The whole verdict.
#[derive(Clone, Debug)]
pub struct StackReport {
    /// Green.
    pub ok: bool,
    /// When it was judged, Unix nanoseconds.
    pub observed_at_ns: i64,
    /// Supervisor first, then the children in start order.
    pub rows: Vec<Row>,
    /// Every document read, by stem (`stockctl`, `stock-runtime`, …); `null`
    /// when it could not be read.
    pub documents: serde_json::Map<String, Value>,
}

impl StackReport {
    /// The `stockctl health --json` document.
    pub fn to_json(&self, state_dir: &Path) -> Value {
        json!({
            "ok": self.ok,
            "observed_at_ns": self.observed_at_ns,
            "state_dir": state_dir,
            "rows": self.rows.iter().map(|row| json!({
                "document": row.document,
                "status": row.status,
                "detail": row.detail,
            })).collect::<Vec<_>>(),
            "documents": Value::Object(self.documents.clone()),
        })
    }
}

/// Age of a published document, in milliseconds, from its `observed_at_ns`.
pub fn age_ms(document: &Value, now_ns: i64) -> Option<i64> {
    let observed = document
        .get("observed_at_ns")
        .or_else(|| document.pointer("/supervisor/observed_at_ns"))
        .and_then(Value::as_i64)?;
    Some(now_ns.saturating_sub(observed) / 1_000_000)
}

/// How the administrator's seal was judged in the scan this document carries.
///
/// A document that does not publish the verdict is read as `unknown`, for the
/// same reason a missing `legacy_scan_incomplete` is read as incomplete: an
/// absent field is not evidence.
pub fn attestation_detail(body: &Value) -> String {
    let attested = body.pointer("/legacy/attested");
    let files = attested
        .and_then(|a| a.get("files"))
        .and_then(Value::as_u64)
        .unwrap_or_default();
    match attested
        .and_then(|a| a.get("status"))
        .and_then(Value::as_str)
    {
        Some("NOT_NEEDED") => "not_needed".to_string(),
        Some("MATCHED") => format!("matched({files})"),
        Some("ABSENT") => format!("absent({files} unread)"),
        Some("MISMATCH") => "mismatch".to_string(),
        _ => "unknown".to_string(),
    }
}

/// The supervisor's row. `default_stale_after_ms` applies only when
/// `stockctl.json` does not publish its own budget.
pub fn supervisor_row(
    state_dir: &Path,
    now_ns: i64,
    default_stale_after_ms: u64,
) -> (Row, Option<Value>, bool) {
    let record = match lock::read_record(state_dir) {
        Ok(record) => record,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "MISSING".into(),
                    detail: format!(
                        "{} does not exist: no supervisor has ever owned this directory",
                        lock::record_path(state_dir).display()
                    ),
                    ok: false,
                },
                None,
                false,
            );
        }
        Err(error) => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "UNREADABLE".into(),
                    detail: format!("{}: {error}", lock::record_path(state_dir).display()),
                    ok: false,
                },
                None,
                false,
            );
        }
    };
    let live = match record.is_live() {
        Ok(live) => live,
        Err(error) => {
            return (
                Row {
                    document: "stockctl.owner.json".to_string(),
                    status: "UNREADABLE".into(),
                    detail: format!("pid {} liveness: {error}", record.pid),
                    ok: false,
                },
                None,
                false,
            );
        }
    };
    let document = health::read(state_dir, "stockctl.json").ok();
    let Some(body) = document else {
        return (
            Row {
                document: "stockctl.json".to_string(),
                status: "MISSING".into(),
                detail: format!(
                    "pid {} {}; no health document was ever published",
                    record.pid,
                    if live { "is alive" } else { "is gone" }
                ),
                ok: false,
            },
            None,
            false,
        );
    };
    let phase = body
        .get("phase")
        .and_then(Value::as_str)
        .unwrap_or("UNKNOWN")
        .to_string();
    let stale_after = body
        .get("health_stale_after_ms")
        .and_then(Value::as_u64)
        .unwrap_or(default_stale_after_ms);
    let age = age_ms(&body, now_ns);
    let stale = age.is_none_or(|age| age > i64::try_from(stale_after).unwrap_or(i64::MAX));
    let legacy_daemon = body.get("legacy_daemon_detected") == Some(&Value::Bool(true));
    let legacy_autostart = body.get("legacy_autostart_detected") == Some(&Value::Bool(true));
    // Absence of a field is not evidence that the scan completed: a document
    // written by something that does not publish `legacy_scan_incomplete` is
    // read as incomplete, never as clean (GPT-AUTO-CHECK-0056 P0-6).
    let legacy_unknown = body.get("legacy_scan_incomplete") != Some(&Value::Bool(false));
    let fault = body
        .get("fault")
        .and_then(Value::as_str)
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    let attestation = attestation_detail(&body);
    // FIX-1025 F3: the children down or faulted under a serving platform, on
    // this one line (the watchdog reads only it). Absent field = an older
    // supervisor: said as unknown, never as none.
    let degraded = match body.get("degraded_children").and_then(Value::as_array) {
        None => " degraded=?".to_string(),
        Some(children) if children.is_empty() => String::new(),
        Some(children) => format!(
            " degraded={}",
            children
                .iter()
                .map(|child| {
                    let code = child["service"].as_str().unwrap_or("?");
                    if child["exhausted"] == Value::Bool(true) {
                        format!("{code}:EXHAUSTED")
                    } else if child["running"] == Value::Bool(true) {
                        format!("{code}:FAULT")
                    } else {
                        format!("{code}:DOWN")
                    }
                })
                .collect::<Vec<_>>()
                .join(",")
        ),
    };
    let detail = format!(
        "pid {} {} phase={phase} age={}ms legacy_daemon={legacy_daemon} \
         legacy_autostart={legacy_autostart} legacy_scan_incomplete={legacy_unknown} \
         legacy_attestation={attestation}{degraded}{fault}",
        record.pid,
        if live { "alive" } else { "GONE" },
        age.map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    let ok = live
        && !stale
        && !legacy_daemon
        && !legacy_autostart
        && !legacy_unknown
        && phase == "SERVING";
    let status = if !live {
        "NOT_RUNNING"
    } else if legacy_daemon || legacy_autostart {
        "LEGACY_DAEMON"
    } else if legacy_unknown {
        "LEGACY_UNKNOWN"
    } else if stale {
        "STALE"
    } else if ok {
        "SERVING"
    } else {
        "DEGRADED"
    };
    (
        Row {
            document: "stockctl.json".to_string(),
            status: status.to_string(),
            detail,
            ok,
        },
        Some(body),
        ok,
    )
}

/// One supervised child's row.
///
/// Two services are judged on the execution handshake and the others are not
/// ([`health::owns_execution_state`]): the read model and the collector have
/// no transport at all, so `execution_connected=false` there is the absence of
/// machinery rather than a link that broke, and §8 declares no readiness
/// conditions for them, so `STARTING` is their steady state and not a failure
/// (`local.rs::surface`, `IMP-60` §1/§8). What still fails for every child is
/// absence: a missing or unreadable document, an unparseable state, a child
/// that exited and a snapshot older than the staleness budget — and a child
/// that is up but not serving ([`health::child_serving`]): a service that is
/// `DEGRADED`, `DRAINING` or `STOPPED`, a read model in any state but its
/// steady one, a collector whose feed is not delivering (GPT-AUTO-CHECK
/// A-0070/B-0072).
pub fn child_row(state_dir: &Path, child: Child, now_ns: i64) -> (Row, Option<Value>, bool) {
    let name = child.file_name();
    let linked = child.owns_execution_state();
    let body = match health::read(state_dir, name) {
        Ok(body) => body,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return (
                Row {
                    document: name.to_string(),
                    status: "MISSING".into(),
                    detail: format!(
                        "{} does not exist",
                        health::directory(state_dir).join(name).display()
                    ),
                    ok: false,
                },
                None,
                false,
            );
        }
        Err(error) => {
            return (
                Row {
                    document: name.to_string(),
                    status: "UNREADABLE".into(),
                    detail: error.to_string(),
                    ok: false,
                },
                None,
                false,
            );
        }
    };
    let running = body.pointer("/supervisor/running") == Some(&Value::Bool(true));
    let stale = body.pointer("/supervisor/health_stale") == Some(&Value::Bool(true));
    let lifecycle = body
        .pointer("/snapshot/lifecycle_state")
        .and_then(Value::as_str);
    // A state this build does not know is not health either; `declared` is the
    // §8 state the child published, parsed rather than echoed.
    let declared = lifecycle.and_then(|code| ServiceState::from_code(code).ok());
    let connected = body.pointer("/snapshot/execution_connected") == Some(&Value::Bool(true));
    let restarts = body
        .pointer("/supervisor/restarts")
        .and_then(Value::as_u64)
        .unwrap_or_default();
    // Two different authors: the supervisor's verdict about the child, and the child's own
    // fault code. A running service that refuses its host sample — an unproven rollback, an
    // incomplete inventory — has only the latter, and it is the one an operator acts on.
    let fault = body
        .pointer("/supervisor/fault")
        .and_then(Value::as_str)
        .or_else(|| body.pointer("/snapshot/fault").and_then(Value::as_str))
        .map(|f| format!(" fault={f}"))
        .unwrap_or_default();
    // The collector's own verdict on its feed, published beside its lifecycle.
    let collector_state = body
        .pointer("/snapshot/collector_state")
        .and_then(Value::as_str);
    // The account reader's verdict on its last sync.
    let broker_state = body
        .pointer("/snapshot/broker_state")
        .and_then(Value::as_str);
    let detail = format!(
        "lifecycle={}{}{} execution_connected={connected} restarts={restarts} age={}ms{fault}",
        lifecycle.unwrap_or("NO_SNAPSHOT"),
        collector_state
            .map(|state| format!(" collector={state}"))
            .unwrap_or_default(),
        broker_state
            .map(|state| format!(" broker={state}"))
            .unwrap_or_default(),
        age_ms(&body, now_ns).map_or_else(|| "?".to_string(), |age| age.to_string()),
    );
    // Execd's driver failing tick after tick (lead 46 2026-10-13): red
    // whatever the lifecycle says.
    let stall = body
        .pointer("/snapshot/driver_stall")
        .filter(|stall| stall["stalled"] == Value::Bool(true));
    let detail = match stall {
        Some(stall) => format!(
            "{detail} driver_stalled={} failed_ticks={} since_ns={}",
            stall["code"].as_str().unwrap_or("?"),
            stall["failed_ticks"].as_u64().unwrap_or_default(),
            stall["since_unix_ns"].as_i64().unwrap_or_default(),
        ),
        None => detail,
    };
    // A child the supervisor adopted (the live execd, execd under
    // `[execd_task]`, `supervisor::adopt`): up while its control pipe is; not
    // up, it is UNAVAILABLE with its code.
    let adopted = body.pointer("/supervisor/adopted");
    let detail = match adopted {
        Some(adopted) => format!(
            "{detail} adopted task={} control_connected={} status_file_age={}ms",
            adopted["task"].as_str().unwrap_or("?"),
            adopted["control_connected"] == Value::Bool(true),
            adopted["status_file_age_ms"]
                .as_i64()
                .map_or_else(|| "?".to_string(), |age| age.to_string()),
        ),
        None => detail,
    };
    let serving = stall.is_none()
        && body
            .get("snapshot")
            .is_some_and(|snapshot| health::child_serving(child, snapshot));
    let status: String = match declared {
        _ if adopted.is_some() && !running => "UNAVAILABLE".to_string(),
        None if lifecycle.is_none() => "NO_SNAPSHOT".to_string(),
        None => "UNKNOWN_STATE".to_string(),
        Some(_) if !running => "EXITED".to_string(),
        Some(_) if stale => "STALE".to_string(),
        Some(_) if stall.is_some() => "DRIVER_STALLED".to_string(),
        // The collector answers with its feed's state while it is up; once it
        // is leaving, its lifecycle says so.
        Some(ServiceState::Starting) if child == Child::Collector => {
            collector_state.unwrap_or("NO_COLLECTOR_STATE").to_string()
        }
        Some(ServiceState::Starting) if child == Child::BrokerView => {
            broker_state.unwrap_or("NO_BROKER_STATE").to_string()
        }
        // The read model answers for itself: its own §8 state is the status.
        // Only its steady state is green ([`health::child_serving`]).
        Some(state) if !linked => state.code().to_string(),
        // A service that is leaving or lost a condition says which.
        Some(state @ (ServiceState::Degraded | ServiceState::Draining | ServiceState::Stopped)) => {
            state.code().to_string()
        }
        Some(_) if connected => "RUNNING".to_string(),
        Some(_) => "DEGRADED".to_string(),
    };
    let ok = running && !stale && declared.is_some() && serving;
    (
        Row {
            document: name.to_string(),
            status,
            detail,
            ok,
        },
        Some(body),
        ok,
    )
}

/// The full verdict for `state_dir` at `now_ns`. `collector_configured` is
/// whether the reader's own configuration names a collector; the supervisor's
/// `services` list can name one too, and either makes it a row — skipping a
/// collector the supervisor manages would call an unwatched feed green.
pub fn stack_report(
    state_dir: &Path,
    now_ns: i64,
    default_stale_after_ms: u64,
    collector_configured: bool,
) -> StackReport {
    let mut rows = Vec::new();
    let mut documents = serde_json::Map::new();
    let (row, body, mut ok) = supervisor_row(state_dir, now_ns, default_stale_after_ms);
    let managed = |code: &str| {
        body.as_ref()
            .and_then(|overview| overview.get("services"))
            .and_then(Value::as_array)
            .is_some_and(|services| {
                services
                    .iter()
                    .any(|service| service.as_str() == Some(code))
            })
    };
    let collector = collector_configured || managed(health::COLLECTOR_CODE);
    // The account reader is a row whenever the supervisor says it manages one.
    let broker_view = managed(health::BROKER_VIEW_CODE);
    // So is the live execd.
    let live_execd = managed(health::LIVE_EXECD_CODE);
    documents.insert("stockctl".to_string(), body.unwrap_or(Value::Null));
    rows.push(row);
    // Every child the supervisor starts, in start order.
    let children = ServiceKind::ALL
        .into_iter()
        .map(Child::Service)
        .chain(collector.then_some(Child::Collector))
        .chain(broker_view.then_some(Child::BrokerView))
        .chain(live_execd.then_some(Child::LiveExecd));
    for child in children {
        let name = child.file_name();
        let (row, body, child_ok) = child_row(state_dir, child, now_ns);
        documents.insert(
            name.trim_end_matches(".json").to_string(),
            body.unwrap_or(Value::Null),
        );
        rows.push(row);
        ok = ok && child_ok;
    }
    StackReport {
        ok,
        observed_at_ns: now_ns,
        rows,
        documents,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An adopted live execd whose control pipe is not connected is
    /// UNAVAILABLE — never green, never a missing row — and names its task
    /// and its code.
    #[test]
    fn an_adopted_live_execd_that_is_not_up_is_unavailable() {
        let dir = std::env::temp_dir().join(format!("stack-adopted-{}", std::process::id()));
        let meta = health::ChildMeta {
            observed_at_ns: 10,
            running: false,
            fault: Some(
                "LIVE_EXECD_TASK_RUN_FAILED: schtasks /Run /TN STOCK-Live-execd exit \
                 Some(1)"
                    .to_string(),
            ),
            adopted: Some(health::AdoptedMeta {
                task: "STOCK-Live-execd".to_string(),
                control_connected: false,
                status_file_age_ms: None,
            }),
            ..health::ChildMeta::default()
        };
        let document = health::ChildHealth {
            service: Child::LiveExecd.code().to_string(),
            supervisor: meta,
            snapshot: None,
        };
        health::publish(
            &dir,
            Child::LiveExecd.file_name(),
            &serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
        let (row, _, ok) = child_row(&dir, Child::LiveExecd, 20);
        assert_eq!(row.status, "UNAVAILABLE");
        assert!(!ok);
        assert!(
            row.detail.contains("LIVE_EXECD_TASK_RUN_FAILED"),
            "{}",
            row.detail
        );
        assert!(
            row.detail.contains("control_connected=false"),
            "{}",
            row.detail
        );
        // Every other child's document carries no `adopted` key at all.
        let plain = serde_json::to_value(health::ChildMeta::default()).unwrap();
        assert!(plain.get("adopted").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Owner decision 7: execd adopted under `[execd_task]` and not up is its
    /// own row's UNAVAILABLE with its code and task — red, as an execd that
    /// exited is.
    #[test]
    fn an_adopted_execd_that_is_not_up_is_unavailable() {
        let dir = std::env::temp_dir().join(format!("stack-adopted-execd-{}", std::process::id()));
        let execd = Child::Service(ServiceKind::Execd);
        let meta = health::ChildMeta {
            observed_at_ns: 10,
            running: false,
            fault: Some(
                "PAPER_EXECD_NOT_ADOPTED: no control pipe within 900000ms of running \
                 \\STOCK\\STOCK Paper execd"
                    .to_string(),
            ),
            adopted: Some(health::AdoptedMeta {
                task: "\\STOCK\\STOCK Paper execd".to_string(),
                control_connected: false,
                status_file_age_ms: None,
            }),
            ..health::ChildMeta::default()
        };
        let document = health::ChildHealth {
            service: execd.code().to_string(),
            supervisor: meta,
            snapshot: None,
        };
        health::publish(
            &dir,
            execd.file_name(),
            &serde_json::to_vec(&document).unwrap(),
        )
        .unwrap();
        let (row, _, ok) = child_row(&dir, execd, 20);
        assert_eq!(row.status, "UNAVAILABLE");
        assert!(!ok);
        assert!(
            row.detail.contains("PAPER_EXECD_NOT_ADOPTED"),
            "{}",
            row.detail
        );
        assert!(
            row.detail
                .contains("adopted task=\\STOCK\\STOCK Paper execd"),
            "{}",
            row.detail
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
