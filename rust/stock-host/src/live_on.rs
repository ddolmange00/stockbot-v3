//! The runtime's `LIVE_ENABLE` prerequisites (`plan/impl/STAGE-BOUNDARIES.md` §9-2, lead 6e
//! decision 1, 2026-10-14): what the live execd states of an account in its status file
//! (`<state_dir>/live-execd/live_venue_status.json`, [`LIVE_STATUS_FILE`] written by
//! `live_config::LiveStatusFile`), read **deny-only**.
//!
//! The file can refuse an ON, never grant one. Its directory is writable by every local account
//! on today's host (re-audit 2026-10-14; the ACL fix is deploy step p), so nothing written in it
//! may make an ON pass that the command's own checks — the five `IMP-60` §4 axes, an unmoved
//! revision, a declared live account with the live link open — did not pass. A file that is
//! missing, unparseable, of another schema, or not restated within the account's declared cash
//! validity (the desk's staleness rule, `surface_http::runtime::live`) refuses — `LIVE_STATUS_*`,
//! the stale class: an ON cannot be turned on while the live execd is not running. A venue the
//! file states not opened, or with an ON prerequisite blocked, refuses with the file's own code
//! (`reason_code`, `on_blockers`), passed through — never a fixed list, so a code the live execd
//! learns is refused with as it is written. Execd's own gate (check 5 under the approval reader)
//! stays: this read only spares an ON row execd would not honour.
//!
//! A `LIVE_DISABLE` never reads the file: a brake.
//!
//! A `LIVE_ENABLE` for an account already ON for its current declaration is refused
//! `LIVE_ALREADY_ON` ([`already_on`]): no second row restarts the ON's "since". An ON for a
//! changed declaration — which execd reads as not approved — is a re-approval and is taken; so
//! is one while the status file states the account's ON was given under another credential
//! (`approval_code` = [`LIVE_CREDENTIAL_CHANGED`], execd's `CredentialBoundApproval`) or has lost
//! its credential binding ([`LIVE_CREDENTIAL_BINDING_LOST`], safety audit 3 LOW-2) — the one
//! thing the file may make pass, and only past the five axes the command needs anyway.

use std::path::Path;

use crate::live_config::{
    LIVE_CREDENTIAL_BINDING_LOST, LIVE_CREDENTIAL_CHANGED, LIVE_STATUS_FILE, LIVE_STATUS_SCHEMA,
};

/// The prefix of a live account's new risk not ready because it is not ON (audit #3 LOW-4,
/// [`off_reason`]): the runner plans no new risk of it, and says so in the tick's plan notes.
pub const LIVE_OFF: &str = "LIVE_OFF";

/// The status file is not there: the live execd has not written it (not running, or not yet).
pub const LIVE_STATUS_ABSENT: &str = "LIVE_STATUS_ABSENT";
/// The status file could not be read or parsed, is of another schema, or lacks a field the
/// refusal is read from.
pub const LIVE_STATUS_UNREADABLE: &str = "LIVE_STATUS_UNREADABLE";
/// The status file was not restated within the account's cash validity, or claims a later
/// instant than the runtime's.
pub const LIVE_STATUS_STALE: &str = "LIVE_STATUS_STALE";
/// The status file states no venue of the account: the live execd does not run it.
pub const LIVE_VENUE_UNDECLARED: &str = "LIVE_VENUE_UNDECLARED";
/// The account's venue is not opened and the file names no code for it.
pub const LIVE_VENUE_DISABLED: &str = "LIVE_VENUE_DISABLED";
/// The account's ON is in force for this very declaration already: a second `LIVE_ENABLE` would
/// append a row and restart its "since" — the desk's ON time and the first hour's check (lead 6e
/// 10-14).
pub const LIVE_ALREADY_ON: &str = "LIVE_ALREADY_ON";

/// `LIVE_ALREADY_ON: …` when `account`'s latest approval row in `state_dir`'s `human.sqlite` is an
/// ON given for `declared`'s declaration — read by execd's own reader
/// (`execution::live_approval::HumanApprovalReader`), so the runtime and execd never disagree on
/// what is ON. `None` otherwise: OFF, no row, an ON given for another declaration (a
/// re-approval — how the owner accepts a changed declaration), an ON the live execd's status
/// file states was given under another credential or has lost its credential binding
/// ([`credential_lost`]: execd reads it OFF, `LIVE_CREDENTIAL_CHANGED` /
/// `LIVE_CREDENTIAL_BINDING_LOST`, so the owner's next ON re-approves it — lead 6e 10-14, 10-15),
/// or a ledger that does not read (never a refusal on a guess).
pub fn already_on(state_dir: &Path, account: &str, declared: &LiveDeclared) -> Option<String> {
    use crate::execution::live_approval::{
        HumanApprovalReader, LiveApprovalRead, LiveApprovalSource,
    };
    let read = HumanApprovalReader::in_state_dir(state_dir)
        .with_declarations([(account.to_owned(), declared.declaration_sha256.clone())])
        .approval(account, stock_execution::BrokerVenue::Toss);
    match read {
        LiveApprovalRead::On { .. }
            if credential_lost(&status_file(state_dir), account).is_some() =>
        {
            None
        }
        LiveApprovalRead::On {
            command_id,
            approved_at_ns,
            ..
        } => Some(format!(
            "{LIVE_ALREADY_ON}: {account} is ON for this declaration since {approved_at_ns} \
             ({command_id}); a second ON would restart it"
        )),
        LiveApprovalRead::Off { .. } | LiveApprovalRead::Unreadable { .. } => None,
    }
}

/// The code under which the status file at `path` states `account`'s ON no longer stands for the
/// credential the live execd holds: given under another one ([`LIVE_CREDENTIAL_CHANGED`]) or with
/// its binding lost ([`LIVE_CREDENTIAL_BINDING_LOST`]) — its entry's `approval_code`. A file that
/// does not read, or states anything else, says `None`: [`already_on`] and [`off_reason`] ask, and
/// [`refusal`] judges the file's freshness and blockers after it.
fn credential_lost(path: &Path, account: &str) -> Option<&'static str> {
    let bytes = std::fs::read(path).ok()?;
    let document = serde_json::from_slice::<serde_json::Value>(&bytes).ok()?;
    if document.get("schema").and_then(serde_json::Value::as_str) != Some(LIVE_STATUS_SCHEMA) {
        return None;
    }
    let code = document
        .get("venues")
        .and_then(serde_json::Value::as_array)
        .and_then(|venues| {
            venues.iter().find(|entry| {
                entry.get("account_id").and_then(serde_json::Value::as_str) == Some(account)
            })
        })
        .and_then(|entry| entry.get("approval_code"))
        .and_then(serde_json::Value::as_str)?;
    [LIVE_CREDENTIAL_CHANGED, LIVE_CREDENTIAL_BINDING_LOST]
        .into_iter()
        .find(|lost| *lost == code)
}

/// What the runtime knows of one declared live account (`[[live]]`) when it evaluates its ON.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveDeclared {
    /// The venue it is declared on.
    pub venue: String,
    /// Its declaration's sha256 (`LiveVenueDecl::declaration_sha256`).
    pub declaration_sha256: String,
    /// Its market (`LiveVenueDecl::market`): where its ON / OFF alert is shown (F25 LIVE-5).
    pub market: stock_domain::market::MarketId,
    /// How long its broker's cash may be used, ns (`cash_validity_ms`): past it an opened
    /// venue's status is stale, as the desk reads it.
    pub cash_validity_ns: i64,
}

/// The status file of the live execd beside the runtime whose state directory is `state_dir`.
pub fn status_file(state_dir: &Path) -> std::path::PathBuf {
    state_dir
        .join(crate::deploy::LIVE_EXECD_STATE_DIR)
        .join(LIVE_STATUS_FILE)
}

/// `CODE: detail` of the first reason `account`'s ON may not be turned on at `now_ns` that the
/// status file at `path` states (module doc); `None` = the file states none. Deny-only: `None`
/// never turns anything on by itself.
pub fn refusal(path: &Path, account: &str, declared: &LiveDeclared, now_ns: i64) -> Option<String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Some(format!(
                "{LIVE_STATUS_ABSENT}: {} is not there — the live execd is not running or has not \
                 written it",
                path.display()
            ));
        }
        Err(error) => {
            return Some(format!(
                "{LIVE_STATUS_UNREADABLE}: {} could not be read: {}",
                path.display(),
                error.kind()
            ));
        }
    };
    let unreadable = |why: &str| Some(format!("{LIVE_STATUS_UNREADABLE}: {why}"));
    let Ok(document) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return unreadable("the status file is not JSON");
    };
    if document.get("schema").and_then(serde_json::Value::as_str) != Some(LIVE_STATUS_SCHEMA) {
        return unreadable("the status file is not of the live_venue_status.v1 schema");
    }
    let Some(produced_at_ns) = document
        .get("produced_at_ns")
        .and_then(serde_json::Value::as_i64)
    else {
        return unreadable("the status file states no produced_at_ns");
    };
    let Some(venues) = document.get("venues").and_then(serde_json::Value::as_array) else {
        return unreadable("the status file states no venues");
    };
    let Some(entry) = venues
        .iter()
        .find(|entry| entry.get("account_id").and_then(serde_json::Value::as_str) == Some(account))
    else {
        return Some(format!(
            "{LIVE_VENUE_UNDECLARED}: the live execd's status file states no venue of {account}"
        ));
    };
    if entry.get("state").and_then(serde_json::Value::as_str) != Some("ENABLED") {
        let code = entry
            .get("reason_code")
            .and_then(serde_json::Value::as_str)
            .filter(|code| !code.trim().is_empty())
            .unwrap_or(LIVE_VENUE_DISABLED);
        return Some(format!(
            "{code}: the live execd has not opened the venue of {account}"
        ));
    }
    if produced_at_ns > now_ns {
        return Some(format!(
            "{LIVE_STATUS_STALE}: the status file claims {produced_at_ns}, after the runtime's \
             {now_ns}"
        ));
    }
    if now_ns.saturating_sub(produced_at_ns) > declared.cash_validity_ns {
        return Some(format!(
            "{LIVE_STATUS_STALE}: the live execd has not restated its status since \
             {produced_at_ns}, longer than the account's cash validity ({} ns)",
            declared.cash_validity_ns
        ));
    }
    let Some(blockers) = entry
        .get("on_blockers")
        .and_then(serde_json::Value::as_array)
    else {
        return unreadable("the account's entry states no on_blockers");
    };
    let codes: Vec<&str> = blockers
        .iter()
        .map(|blocker| blocker.as_str().unwrap_or(LIVE_STATUS_UNREADABLE))
        .collect();
    let first = codes.first()?;
    Some(format!(
        "{first}: the live execd blocks the ON of {account} ({})",
        codes.join(", ")
    ))
}

/// Why `account` is not ON now, read as the live execd reads it (audit #3 LOW-4): `source`'s
/// read of it on `declared`'s venue — the ledger against that declaration
/// (`execution::live_approval::HumanApprovalReader`; an ON for another declaration reads OFF) —
/// and an ON the status file beside `state_dir` states was given under another credential, or
/// lost its binding, reading OFF too (`LIVE_CREDENTIAL_CHANGED`, `LIVE_CREDENTIAL_BINDING_LOST`,
/// execd's `CredentialBoundApproval`). `LIVE_OFF: …` with why;
/// `None` when ON. A ledger that does not read is not ON (fail-closed, as check 5).
pub fn off_reason(
    source: &dyn crate::execution::live_approval::LiveApprovalSource,
    state_dir: &Path,
    account: &str,
    declared: &LiveDeclared,
) -> Option<String> {
    use crate::execution::live_approval::{LIVE_APPROVAL_UNREADABLE, LiveApprovalRead};
    let Some(venue) = stock_execution::BrokerVenue::ALL
        .into_iter()
        .find(|venue| venue.code() == declared.venue)
    else {
        return Some(format!(
            "{LIVE_OFF}: {account} is declared on {}, a venue this build does not know",
            declared.venue
        ));
    };
    match source.approval(account, venue) {
        LiveApprovalRead::On { command_id, .. } => {
            credential_lost(&status_file(state_dir), account).map(|code| {
                format!(
                    "{LIVE_OFF}: {code}: {account}'s ON ({command_id}) does not stand for the \
                     credential the live execd holds"
                )
            })
        }
        LiveApprovalRead::Off {
            command_id,
            revoked_at_ns,
            code,
        } => Some(match (code, command_id, revoked_at_ns) {
            (Some(code), command, _) => format!(
                "{LIVE_OFF}: {code}: {account}'s ON ({}) was given for another declaration",
                command.as_deref().unwrap_or("-")
            ),
            (None, Some(command), Some(at)) => {
                format!("{LIVE_OFF}: {account} was turned OFF by {command} at {at}")
            }
            _ => format!("{LIVE_OFF}: {account} was never turned ON"),
        }),
        LiveApprovalRead::Unreadable { reason } => {
            Some(format!("{LIVE_OFF}: {LIVE_APPROVAL_UNREADABLE}: {reason}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_760_000_000_000_000_000;
    const VALIDITY: i64 = 60_000_000_000;

    fn declared() -> LiveDeclared {
        LiveDeclared {
            venue: "TOSS".to_owned(),
            declaration_sha256: "a".repeat(64),
            cash_validity_ns: VALIDITY,
            market: stock_domain::market::MarketId::Kr,
        }
    }

    fn file(dir: &Path, document: &serde_json::Value) -> std::path::PathBuf {
        let path = dir.join(LIVE_STATUS_FILE);
        std::fs::write(&path, serde_json::to_vec(document).unwrap()).unwrap();
        path
    }

    fn status(produced_at_ns: i64, entry: serde_json::Value) -> serde_json::Value {
        serde_json::json!({
            "schema": LIVE_STATUS_SCHEMA, "produced_at_ns": produced_at_ns,
            "producer": "stock-execd-live:1", "venues": [entry],
        })
    }

    fn code(refused: Option<String>) -> String {
        refused
            .expect("refused")
            .split(':')
            .next()
            .unwrap()
            .to_owned()
    }

    /// Every way the file can fail to show an opened, current, unblocked venue refuses — the
    /// file's own code passed through — and only a current, opened, unblocked entry leaves the
    /// ON to the command's own checks.
    #[test]
    fn the_status_file_only_ever_refuses() {
        let dir = std::env::temp_dir().join(format!("live-on-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let open = |blockers: serde_json::Value| {
            serde_json::json!({
                "account_id": "KR-LIVE-1", "venue": "TOSS", "state": "ENABLED",
                "reason_code": null, "on_blockers": blockers,
            })
        };
        let path = dir.join(LIVE_STATUS_FILE);
        let _ = std::fs::remove_file(&path);
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_ABSENT
        );
        std::fs::write(&path, b"{not json").unwrap();
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_UNREADABLE
        );
        let path = file(
            &dir,
            &serde_json::json!({"schema": "other", "produced_at_ns": NOW, "venues": []}),
        );
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_UNREADABLE
        );
        let path = file(&dir, &status(NOW, open(serde_json::json!([]))));
        assert_eq!(
            code(refusal(&path, "KR-LIVE-2", &declared(), NOW)),
            LIVE_VENUE_UNDECLARED
        );
        let disabled = serde_json::json!({
            "account_id": "KR-LIVE-1", "venue": "TOSS", "state": "DISABLED",
            "reason_code": "LIVE_ISOLATION_REQUIRED", "on_blockers": [],
        });
        let path = file(&dir, &status(NOW, disabled));
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            "LIVE_ISOLATION_REQUIRED"
        );
        let path = file(
            &dir,
            &status(NOW - VALIDITY - 1, open(serde_json::json!([]))),
        );
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_STALE
        );
        let path = file(&dir, &status(NOW + 1, open(serde_json::json!([]))));
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_STALE
        );
        // A code the live execd learns later is refused with as written: no fixed list.
        let path = file(
            &dir,
            &status(
                NOW,
                open(serde_json::json!([
                    "LIVE_SOME_NEW_BLOCKER",
                    "LIVE_RECONCILE_OPEN"
                ])),
            ),
        );
        let refused = refusal(&path, "KR-LIVE-1", &declared(), NOW).expect("refused");
        assert!(
            refused.starts_with("LIVE_SOME_NEW_BLOCKER: ")
                && refused.contains("LIVE_RECONCILE_OPEN"),
            "{refused}"
        );
        let mut no_list = open(serde_json::json!([]));
        no_list.as_object_mut().unwrap().remove("on_blockers");
        let path = file(&dir, &status(NOW, no_list));
        assert_eq!(
            code(refusal(&path, "KR-LIVE-1", &declared(), NOW)),
            LIVE_STATUS_UNREADABLE
        );
        let path = file(&dir, &status(NOW - VALIDITY, open(serde_json::json!([]))));
        assert_eq!(refusal(&path, "KR-LIVE-1", &declared(), NOW), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
