//! What a drain leaves working at the broker (SB-48 3(a), lead 46 2026-10-13).
//!
//! A drain no longer waits for every live order: a working **sell** (a
//! protective exit, an exit, a take-profit) keeps protecting the lot and stays
//! at the broker, and a cancel sent at the drain's start that the broker has
//! not answered within [`DRAIN_CANCEL_WINDOW_NS`] is left too — handed to a
//! person. What stayed is written down for a person and for the next boot:
//! [`DRAIN_LEFT_FILE`] in the service directory (`execd_drain_left.v1`, the
//! previous one rolled to `execd_drain_left.<unix_ns>.json`, one kept), and a
//! stack-log line `EXECD_DRAIN_RESULT` with `ORDERS_LEFT_WORKING:n` or
//! `CLEAN`. The orders' own rows stay in `execution.sqlite` as they were: the
//! file restates them, it is not the record of truth. The next execd boot
//! states on its log how many of them its book still holds
//! (`DRAIN_LEFT_ADOPTED:n/m`) — the orders the next reconcile takes back.
//!
//! Not this: the first-boot stop hang (`RECONCILE_PENDING_BROKER` with no
//! broker statement, SB-40) has another cause and is not changed here.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// How long a drain waits for the cancels it sent at its start.
pub const DRAIN_CANCEL_WINDOW_NS: i64 = 60 * 1_000_000_000;
/// The file the drain writes in the service directory.
pub const DRAIN_LEFT_FILE: &str = "execd_drain_left.json";
/// Its schema.
pub const DRAIN_LEFT_SCHEMA: &str = "execd_drain_left.v1";
/// A working sell left at the broker: it keeps protecting the lot.
pub const SELL_LEFT_WORKING: &str = "SELL_LEFT_WORKING";
/// A cancel the broker had not answered by the end of the window.
pub const CANCEL_TIMEOUT_60S: &str = "CANCEL_TIMEOUT_60S";
/// The operator-alert prefix (SB-49) of an order left past the cancel window.
pub const DRAIN_CANCEL_TIMEOUT_ALERT: &str = "DRAIN_CANCEL_TIMEOUT";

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
    /// `ORDERS_LEFT_WORKING:n` or `CLEAN`.
    pub result: String,
    pub orders: Vec<LeftOrder>,
    /// Set by the next boot that read it (`DRAIN_LEFT_ADOPTED:n/m`), so the
    /// line is stated once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adoption: Option<Adoption>,
}

/// What the next boot found of the listed orders.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Adoption {
    pub at_ns: i64,
    pub session_id: String,
    pub adopted: usize,
    pub listed: usize,
}

/// `ORDERS_LEFT_WORKING:n` or `CLEAN`.
pub fn result_of(left: &[LeftOrder]) -> String {
    if left.is_empty() {
        "CLEAN".to_owned()
    } else {
        format!("ORDERS_LEFT_WORKING:{}", left.len())
    }
}

/// The note a person reads for an order left with `reason` on `side`.
pub fn note_of(reason: &str, side: &str) -> String {
    match (reason, side) {
        (SELL_LEFT_WORKING, _) => {
            "a sell left at the broker: it keeps protecting the lot; the next boot's reconcile takes it back"
                .to_owned()
        }
        (_, "BUY") => format!(
            "{DRAIN_CANCEL_TIMEOUT_ALERT}: a BUY is live at the broker and may fill while the stack is down — \
             check the broker screen now; its capital reservation is kept"
        ),
        _ => format!(
            "{DRAIN_CANCEL_TIMEOUT_ALERT}: the cancel was not answered within 60 s — the order may still \
             work at the broker; check the broker screen"
        ),
    }
}

/// Writes `left` (rolling an existing file to `execd_drain_left.<unix_ns>.json`,
/// one kept) and states the result on the log. A failure is stated, never
/// raised: the drain's record must not hold the drain.
pub fn record(directory: &Path, left: &DrainLeft, now_unix_ns: i64) {
    let path = directory.join(DRAIN_LEFT_FILE);
    let outcome = (|| -> std::io::Result<()> {
        if path.exists() {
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
        let partial = directory.join(format!("{DRAIN_LEFT_FILE}.partial"));
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, &path)
    })();
    let line = serde_json::json!({
        "event": "EXECD_DRAIN_RESULT", "result": left.result, "left": left.orders.len(),
        "file": path.display().to_string(), "written": outcome.is_ok(),
        "error": outcome.as_ref().err().map(ToString::to_string),
    });
    eprintln!("{line}");
    for order in left
        .orders
        .iter()
        .filter(|order| order.reason == CANCEL_TIMEOUT_60S)
    {
        eprintln!(
            "{DRAIN_CANCEL_TIMEOUT_ALERT}: {} {} {} {} — {}",
            order.account_id, order.instrument_id, order.side, order.order_id, order.note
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
    if let Ok(text) = serde_json::to_string_pretty(&left) {
        let partial = directory.join(format!("{DRAIN_LEFT_FILE}.partial"));
        if std::fs::write(&partial, text).is_ok() {
            let _ = std::fs::rename(&partial, &path);
        }
    }
}
