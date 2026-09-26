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

use serde_json::{Value, json};

use crate::legacy_import::py::rfc3339_micros;
use crate::supervisor::config::Config;
use crate::supervisor::stack::stack_report;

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
        ok &= report.ok;
        if !report.ok {
            let failed: Vec<String> = report
                .rows
                .iter()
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
        deployments.push(json!({
            "state_dir": state_dir.display().to_string(),
            "ok": report.ok,
            "rows": report.rows.iter().map(|row| json!({
                "document": row.document,
                "status": row.status,
                "detail": row.detail,
            })).collect::<Vec<_>>(),
        }));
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
