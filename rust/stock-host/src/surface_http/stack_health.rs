//! `GET /api/v1/stack/health` — the platform's serving verdict as an HTTP
//! status, for a caller that can read nothing else (the orca commander center
//! judges a service "on" by a 2xx from a loopback URL; plan/UI.md §20).
//!
//! The verdict is `stockctl health`'s, from the same library function
//! ([`crate::supervisor::stack::stack_report`]) over every `--runtime-state`
//! directory: `200` only when every one is green, `503` with a short JSON
//! reason otherwise — no deployment named, a missing, unreadable or stale
//! document, a child that is not serving, a legacy flag. Read at request time
//! (documents and one read-only process query per directory, off the async
//! threads); never cached, never a pass on absence.
//!
//! One child is judged apart: the live execd the supervisor adopts
//! (`supervisor::adopt`). Not up, it is `stockctl health`'s `UNAVAILABLE` row
//! and makes that report not ok — but the stack serves without it (Shadow and
//! paper run without it; live is off until 정민님 turns an account on), so on
//! the desk it is not a stack failure (lead 2026-10-14): a deployment whose
//! only child down is that one stays green, and its `live_execd` says so with
//! the row's detail (the code it was not adopted for). Every other row's own
//! verdict is re-read ([`child_row`]; the supervisor's is its `SERVING`), so
//! nothing else down is ever hidden behind it.

use serde_json::{Value, json};

use crate::legacy_import::py::rfc3339_micros;
use crate::supervisor::config::Config;
use crate::supervisor::health::Child;
use crate::supervisor::stack::{Row, StackReport, child_row, stack_report};
use stock_runtime::lifecycle::ServiceKind;

use super::runtime::RuntimeConfig;

/// `(green, body)` for the configured deployments at `now_ns`.
pub fn stack_health(config: &RuntimeConfig, now_ns: i64) -> (bool, Value) {
    let observed_at = rfc3339_micros(now_ns.div_euclid(1_000));
    if !config.configured() {
        return (
            false,
            json!({
                "ok": false,
                "observed_at": observed_at,
                "reason": "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state",
                "deployments": [],
            }),
        );
    }
    // The supervisor's own `health_stale_after_ms` decides; this default only
    // applies to a document that does not publish one (`stockctl health`'s).
    let default_stale_after_ms = Config::default().health_stale_after_ms;
    let mut ok = true;
    let mut reasons = Vec::new();
    let mut deployments = Vec::new();
    for state_dir in &config.state_dirs {
        // The collector is judged when the supervisor's own `services` list
        // names it; this reader has no stockctl configuration of its own.
        let report = stack_report(state_dir, now_ns, default_stale_after_ms, false);
        let live = report.rows.iter().find(|row| live_unavailable(row));
        let green = report.ok || (live.is_some() && green_without_live(state_dir, &report, now_ns));
        ok &= green;
        if !green {
            let failed: Vec<String> = report
                .rows
                .iter()
                .filter(|row| !live_unavailable(row))
                .filter(|row| {
                    !matches!(
                        row.status.as_str(),
                        "SERVING" | "RUNNING" | "STARTING" | "IDLE" | "STREAMING"
                    )
                })
                .map(|row| format!("{} {}", row.document, row.status))
                .collect();
            reasons.push(format!(
                "{}: {}",
                state_dir.display(),
                if failed.is_empty() {
                    "not serving".to_string()
                } else {
                    failed.join(", ")
                }
            ));
        }
        let mut deployment = json!({
            "state_dir": state_dir.display().to_string(),
            "ok": green,
            "rows": report.rows.iter().map(|row| json!({
                "document": row.document,
                "status": row.status,
                "detail": row.detail,
            })).collect::<Vec<_>>(),
        });
        if let Some(row) = live {
            deployment["live_execd"] = json!({
                "status": row.status,
                "detail": row.detail,
                "note": "실거래 집행 미가동 — 스택 장애로 세지 않음(Shadow · 모의는 그것 없이 돈다)",
            });
        }
        deployments.push(deployment);
    }
    (
        ok,
        json!({
            "ok": ok,
            "observed_at": observed_at,
            "reason": if ok { Value::Null } else { Value::String(reasons.join(" · ")) },
            "deployments": deployments,
        }),
    )
}

/// The adopted live execd's row while it is not up (module doc).
fn live_unavailable(row: &Row) -> bool {
    row.document == Child::LiveExecd.file_name() && row.status == "UNAVAILABLE"
}

/// Whether every row but the live execd's is green, each by its own verdict: the
/// supervisor's row is green exactly when it is `SERVING` (`stack::supervisor_row`),
/// each child's is [`child_row`]'s, re-read now. A row this reader cannot name a
/// child for is not green.
fn green_without_live(state_dir: &std::path::Path, report: &StackReport, now_ns: i64) -> bool {
    let children: Vec<Child> = ServiceKind::ALL
        .into_iter()
        .map(Child::Service)
        .chain([Child::Collector, Child::BrokerView, Child::LiveExecd])
        .collect();
    report.rows.iter().all(|row| {
        if live_unavailable(row) {
            return true;
        }
        if row.document == "stockctl.json" {
            return row.status == "SERVING";
        }
        children
            .iter()
            .find(|child| child.file_name() == row.document)
            .is_some_and(|child| child_row(state_dir, *child, now_ns).2)
    })
}
