//! What a drain leaves working at the broker (SB-48 3(a), lead 46 2026-10-13).
//!
//! A drain no longer waits for every live order: a working **sell** (a
//! protective exit, an exit, a take-profit) stays resting at the exchange,
//! and a cancel sent at the drain's start that the broker has not answered
//! within [`DRAIN_CANCEL_WINDOW_NS`] is left too — handed to a person. What
//! stays is only that resting order: while the stack is down no software stop
//! runs, and a `DAY` order ends at the close. A sell left in `PENDING_CANCEL`
//! (a cancel-and-replace caught midway) may leave its lot with no exit order
//! at all — flagged [`PROTECTION_GAP`].
//!
//! The window runs from the drain's start, not from each cancel's receipt: a
//! cancel that arrives late in the drain gets less of it (lead review NOTE 4,
//! deferred — the receipts are keyed by a derived idempotency key, not
//! joinable by intent in the count).
//!
//! What stayed is written down for a person and for the next boot, right
//! before the lease is released (nothing after that can send or take an
//! order): [`DRAIN_LEFT_FILE`] in the service directory
//! (`execd_drain_left.v1`; another drain's file is rolled to
//! `execd_drain_left.<unix_ns>.json`, one kept; the same drain written again
//! overwrites its own), and a stack-log line `EXECD_DRAIN_RESULT` with
//! `ORDERS_LEFT_WORKING:n`, `CLEAN`, or [`DRAIN_LEFT_READ_FAILED`] when the
//! orders could not be read (never `CLEAN` then). The orders' own rows stay in
//! `execution.sqlite`: the file restates them, it is not the record of truth.
//! The next execd boot states how many of them its book still holds
//! (`DRAIN_LEFT_ADOPTED:n/m`). A buy left in `PENDING_CANCEL` is
//! `UNKNOWN_RECOVERY` after that boot until the reconcile settles it — by
//! design.
//!
//! A live execd's drain also waits for the backup stop of a symbol whose
//! take-profit touch order it (or a lease) cancelled to stand again — at most
//! `live_config::LIVE_BUY_CANCEL_GRACE` per symbol (safety audit #7 F1). One
//! still not standing then is written down as well
//! ([`DrainLeft::backup_restore_pending`], [`DRAIN_BACKUP_RESTORE_TIMEOUT`]
//! with its lots), and the drain is never `CLEAN`; a live touch order its
//! cancel did not end within the window is left as a [`CANCEL_TIMEOUT_60S`]
//! [`PROTECTION_GAP`] (its lot's backup stays reduced by it).
//!
//! The broker's readiness statements and its reconcile findings never hold
//! the drain (FIX-1025 A1/A2, 2026-10-25): that ended the first-boot stop
//! hang (`RECONCILE_PENDING_BROKER` with no broker statement, SB-40) and the
//! 10-25 one (four unresolved findings with no order).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::execution::toss_venue::BackupRestoreWait;

/// How long a drain waits for the cancels it sent at its start.
pub const DRAIN_CANCEL_WINDOW_NS: i64 = 60 * 1_000_000_000;
/// The file the drain writes in the service directory.
pub const DRAIN_LEFT_FILE: &str = "execd_drain_left.json";
/// Its schema.
pub const DRAIN_LEFT_SCHEMA: &str = "execd_drain_left.v1";
/// A working sell left resting at the exchange.
pub const SELL_LEFT_WORKING: &str = "SELL_LEFT_WORKING";
/// A cancel the broker had not answered by the end of the window.
pub const CANCEL_TIMEOUT_60S: &str = "CANCEL_TIMEOUT_60S";
/// The operator-alert prefix (SB-49) of an order left past the cancel window.
pub const DRAIN_CANCEL_TIMEOUT_ALERT: &str = "DRAIN_CANCEL_TIMEOUT";
/// A sell left in `PENDING_CANCEL`: its lot may have no exit order while the
/// stack is down.
pub const PROTECTION_GAP: &str = "PROTECTION_GAP";
/// The orders left could not be read: the drain is not `CLEAN`, a person
/// checks the broker.
pub const DRAIN_LEFT_READ_FAILED: &str = "DRAIN_LEFT_READ_FAILED";
/// The operator-alert prefix — and the result's part — of a live symbol whose
/// backup stop was not placed again within the drain's grace after its
/// take-profit touch order ended (safety audit #7 F1): the drain stopped
/// waiting, and its lots have no broker-side backup stop (or a reduced one)
/// while the stack is down.
pub const DRAIN_BACKUP_RESTORE_TIMEOUT: &str = "DRAIN_BACKUP_RESTORE_TIMEOUT";

/// One order a drain left working (the `orders` row, restated).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeftOrder {
    pub order_id: String,
    pub broker_order_id: Option<String>,
    pub intent_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub side: String,
    pub order_kind: String,
    pub qty_raw: i64,
    pub qty_scale: i64,
    pub limit_price_raw: Option<i64>,
    pub price_scale: i64,
    pub filled_qty_raw: i64,
    pub state: String,
    /// [`SELL_LEFT_WORKING`] or [`CANCEL_TIMEOUT_60S`].
    pub reason: String,
    /// A sell left in `PENDING_CANCEL` ([`PROTECTION_GAP`]).
    #[serde(default)]
    pub protection_gap: bool,
    /// For a person: what being left means for this order.
    pub note: String,
}

/// The file (module doc).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DrainLeft {
    pub schema: String,
    pub session_id: String,
    pub drain_started_at_ns: i64,
    pub drain_ended_at_ns: i64,
    /// `ORDERS_LEFT_WORKING:n`, `DRAIN_BACKUP_RESTORE_TIMEOUT:n`, both, `CLEAN`,
    /// or `DRAIN_LEFT_READ_FAILED: …`.
    pub result: String,
    /// How many of `orders` are a [`PROTECTION_GAP`].
    #[serde(default)]
    pub protection_gaps: usize,
    pub orders: Vec<LeftOrder>,
    /// The live symbols whose backup stop was not placed again within the
    /// drain's grace (safety audit #7 F1): the drain stopped waiting on them.
    #[serde(default)]
    pub backup_restore_pending: Vec<BackupRestoreWait>,
    /// Each broker account's last balance and open-orders reads at the end of
    /// the drain (FIX-1025 A2): what rests at the broker is the broker's, and
    /// this says how recently execd read it. The broker's readiness never
    /// holds a drain.
    #[serde(default)]
    pub broker_reads: Vec<BrokerReadAge>,
    /// Set by the next boot that read it (`DRAIN_LEFT_ADOPTED:n/m`), so the
    /// line is stated once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adoption: Option<Adoption>,
}

/// One account's broker reads as the drain ended ([`DrainLeft::broker_reads`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokerReadAge {
    pub account_id: String,
    /// How long before the drain's end the balance last answered; `None` = never.
    pub balance_age_ms: Option<i64>,
    /// How long before the drain's end the open orders (today's order rows)
    /// last answered; `None` = never.
    pub orders_age_ms: Option<i64>,
    /// The latest attempt of both reads answered.
    pub ok: bool,
}

/// What the next boot found of the listed orders.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adoption {
    pub at_ns: i64,
    pub session_id: String,
    pub adopted: usize,
    pub listed: usize,
}

/// `ORDERS_LEFT_WORKING:n`, `DRAIN_BACKUP_RESTORE_TIMEOUT:n`, both
/// (space-separated), or `CLEAN` — never `CLEAN` while a backup stop is left
/// unplaced (safety audit #7 F1).
pub fn result_of(left: &[LeftOrder], restores: &[BackupRestoreWait]) -> String {
    let mut parts = Vec::new();
    if !left.is_empty() {
        parts.push(format!("ORDERS_LEFT_WORKING:{}", left.len()));
    }
    if !restores.is_empty() {
        parts.push(format!("{DRAIN_BACKUP_RESTORE_TIMEOUT}:{}", restores.len()));
    }
    if parts.is_empty() {
        "CLEAN".to_owned()
    } else {
        parts.join(" ")
    }
}

/// The note a person reads for a live take-profit touch order the drain's
/// cancel did not end within the window (safety audit #7 F1).
pub fn touch_note() -> String {
    format!(
        "{DRAIN_CANCEL_TIMEOUT_ALERT} {PROTECTION_GAP}: the drain's cancel of a take-profit touch \
         order did not end it within 60 s — it rests at the broker, and while it does its lot's \
         broker-side backup stop is reduced by it (none at all for a whole lot); check the broker \
         screen now; the next boot's reconcile takes it back"
    )
}

/// The alert a person reads for `restore` (safety audit #7 F1).
pub fn restore_note(restore: &BackupRestoreWait) -> String {
    let lots = if restore.lots.is_empty() {
        "no lot as last handed in".to_owned()
    } else {
        restore
            .lots
            .iter()
            .map(|lot| format!("{} {} share(s), stop {}", lot.lot_key, lot.qty, lot.stop))
            .collect::<Vec<_>>()
            .join("; ")
    };
    format!(
        "{DRAIN_BACKUP_RESTORE_TIMEOUT}: {} {} — the drain stopped waiting for its backup stop, \
         not placed again after its take-profit touch order ended; lots: {lots}; backup at the \
         broker: {} — these lots have no broker-side backup stop as they should while the stack \
         is down; check the broker screen now (the next boot's sync places it again)",
        restore.account_id,
        restore.symbol,
        restore.backup.as_deref().unwrap_or("none stands"),
    )
}

/// The note a person reads for an order left with `reason` on `side`.
pub fn note_of(reason: &str, side: &str) -> String {
    match (reason, side) {
        (SELL_LEFT_WORKING, _) => "a sell left resting at the exchange: only this order stays (a DAY \
                                   order ends at the close) — no software stop runs while the stack \
                                   is down; the next boot's reconcile takes it back"
            .to_owned(),
        (_, "BUY") => format!(
            "{DRAIN_CANCEL_TIMEOUT_ALERT}: a BUY is live at the broker and may fill while the stack is \
             down — check the broker screen now; its capital reservation is kept; after the next boot \
             it is UNKNOWN_RECOVERY until the reconcile settles it (by design)"
        ),
        _ => format!(
            "{DRAIN_CANCEL_TIMEOUT_ALERT} {PROTECTION_GAP}: the cancel of a sell was not answered within \
             60 s — the lot may have no exit order at the broker while the stack is down; check the \
             broker screen now; after the next boot it is UNKNOWN_RECOVERY until the reconcile settles \
             it (by design)"
        ),
    }
}

/// Writes `text` to `path` durably: a sibling written and synced, then renamed.
fn write_durably(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let partial = path.with_extension("json.partial");
    let mut file = std::fs::File::create(&partial)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&partial, path)
}

/// Writes `left` and states the result on the log (module doc). A failure is
/// stated, never raised: the drain's record must not hold the drain.
pub fn record(directory: &Path, left: &DrainLeft, now_unix_ns: i64) {
    let path = directory.join(DRAIN_LEFT_FILE);
    // The same drain written again (a step that failed and ran on the next
    // tick) overwrites its own file; only another drain's is rolled aside.
    let same_drain = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<DrainLeft>(&text).ok())
        .is_some_and(|previous| {
            previous.session_id == left.session_id
                && previous.drain_started_at_ns == left.drain_started_at_ns
        });
    let outcome = (|| -> std::io::Result<()> {
        if path.exists() && !same_drain {
            if let Ok(entries) = std::fs::read_dir(directory) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name.starts_with("execd_drain_left.")
                        && name.ends_with(".json")
                        && name != DRAIN_LEFT_FILE
                    {
                        std::fs::remove_file(entry.path())?;
                    }
                }
            }
            std::fs::rename(
                &path,
                directory.join(format!("execd_drain_left.{now_unix_ns}.json")),
            )?;
        }
        let text = serde_json::to_string_pretty(left).map_err(std::io::Error::other)?;
        write_durably(&path, &text)
    })();
    let line = serde_json::json!({
        "event": "EXECD_DRAIN_RESULT", "result": left.result, "left": left.orders.len(),
        "protection_gaps": left.protection_gaps,
        "backup_restore_pending": left.backup_restore_pending.len(),
        "file": path.display().to_string(), "written": outcome.is_ok(),
        "error": outcome.as_ref().err().map(ToString::to_string),
    });
    eprintln!("{line}");
    for order in left
        .orders
        .iter()
        .filter(|order| order.reason == CANCEL_TIMEOUT_60S)
    {
        let prefix = if order.protection_gap {
            format!("{DRAIN_CANCEL_TIMEOUT_ALERT} {PROTECTION_GAP}")
        } else {
            DRAIN_CANCEL_TIMEOUT_ALERT.to_owned()
        };
        eprintln!(
            "{prefix}: {} {} {} {} — {}",
            order.account_id, order.instrument_id, order.side, order.order_id, order.note
        );
    }
    // Safety audit #7 F1: each symbol the drain stopped waiting on, with its
    // lots — one loud line apiece, never folded into the count alone.
    for restore in &left.backup_restore_pending {
        eprintln!("{}", restore_note(restore));
    }
    if left.result.starts_with(DRAIN_LEFT_READ_FAILED) {
        eprintln!(
            "{}: check the broker screen for orders left working",
            left.result
        );
    }
}

/// At an execd boot: the last drain's file, if not adopted yet — how many of
/// its orders `known` (execd's book) still holds, stated once
/// (`DRAIN_LEFT_ADOPTED:n/m`) and written back into the file.
pub fn adopt(directory: &Path, session_id: &str, now_unix_ns: i64, known: impl Fn(&str) -> bool) {
    let path = directory.join(DRAIN_LEFT_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let mut left: DrainLeft = match serde_json::from_str(&text) {
        Ok(left) => left,
        Err(error) => {
            eprintln!("DRAIN_LEFT_UNREADABLE: {} — {error}", path.display());
            return;
        }
    };
    if left.adoption.is_some() || left.orders.is_empty() {
        return;
    }
    let listed = left.orders.len();
    let adopted = left
        .orders
        .iter()
        .filter(|order| known(&order.order_id))
        .count();
    eprintln!(
        "DRAIN_LEFT_ADOPTED:{adopted}/{listed} (from {})",
        path.display()
    );
    left.adoption = Some(Adoption {
        at_ns: now_unix_ns,
        session_id: session_id.to_owned(),
        adopted,
        listed,
    });
    if let Ok(text) = serde_json::to_string_pretty(&left)
        && let Err(error) = write_durably(&path, &text)
    {
        eprintln!(
            "DRAIN_LEFT_ADOPTION_UNWRITTEN: {} — {error}",
            path.display()
        );
    }
}
