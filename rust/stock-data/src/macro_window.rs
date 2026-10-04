//! The macro event window of `STRATEGY.md` §9 ("매크로 이벤트(BEA·ForexFactory·KR
//! 캘린더) | 발표 직후 슬리피지 회피 | 이벤트 창 사이징 다이얼 0.5"): *at this
//! instant, is a scheduled official release's window open for this market — and
//! can that question be answered at all?*
//!
//! The windows are [`crate::event_windows`]' **ledger-derived** ones only
//! (`PRE`/`POST` arms and the KR overnight-carry window of a scheduled release);
//! the KR rule windows (option expiry, quad witching, MSCI, earnings season) are
//! not macro releases and are left out. Widths are that module's
//! UNMEASURED_PRIOR table, unchanged.
//!
//! # Point in time
//!
//! A schedule row is usable at `now` only when it was known (`known_at_ns`, the
//! collector's receipt — the `available_at_ns` of the lake event) at or before
//! `now`. A later revision of the same `event_id` replaces an earlier one only
//! from its own receipt on.
//!
//! # Not ready is not inactive
//!
//! "No window open" is a claim about every tracked release, so it is made only
//! when the schedule could show one:
//!
//! * the ledger was refreshed within `max_ledger_age_ns` of `now`
//!   ([`MAX_LEDGER_AGE_NS`] by default) — a collector that stopped cannot list a
//!   release scheduled after it stopped;
//! * every kind in [`required_kinds`] has a known row scheduled at or after
//!   `now` — the schedule reaches past the instant for that kind.
//!
//! Otherwise the answer is [`MacroWindow::NotReady`] with what is missing. A
//! window the ledger does show open is [`MacroWindow::Active`] regardless —
//! an open window is a fact even when another kind is uncovered.
//!
//! `US_CORE_CPI` is not required: BLS publishes it in the CPI release at the
//! same instant, so the CPI row's window is the core CPI's window.

use stock_domain::market::MarketId;

use crate::error::KernelError;
use crate::event_windows::{
    EventKind, EventWindow, MacroReleaseRow, WindowSource, active_event_windows,
};

/// Rule version of this reading (coverage set, ledger age, revision choice).
pub const MACRO_WINDOW_RULE: &str = "macro-window.2026-10-04.1";

/// Default oldest ledger receipt still trusted to list upcoming releases: 8
/// days. `[U]` prior — the collector runs daily; one missed week plus a day.
pub const MAX_LEDGER_AGE_NS: i64 = 8 * 24 * 3_600 * 1_000_000_000;

/// The kinds whose schedule must reach past `now` before "inactive" can be
/// said. KR decisions see US releases through the overnight-carry window, so
/// the KR set holds both.
pub fn required_kinds(market: MarketId) -> &'static [EventKind] {
    const US: [EventKind; 6] = [
        EventKind::UsFomc,
        EventKind::UsCpi,
        EventKind::UsNfp,
        EventKind::UsPpi,
        EventKind::UsPce,
        EventKind::UsGdp,
    ];
    const KR: [EventKind; 9] = [
        EventKind::KrCpi,
        EventKind::KrEmployment,
        EventKind::KrIndustrialActivity,
        EventKind::UsFomc,
        EventKind::UsCpi,
        EventKind::UsNfp,
        EventKind::UsPpi,
        EventKind::UsPce,
        EventKind::UsGdp,
    ];
    match market {
        MarketId::Kr => &KR,
        MarketId::Us => &US,
    }
}

/// One schedule row with the instant it became known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleRow {
    /// Receipt of the schedule (the lake event's `available_at_ns`).
    pub known_at_ns: i64,
    /// The ledger row.
    pub row: MacroReleaseRow,
}

/// The answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MacroWindow {
    /// At least one ledger window contains `now`.
    Active {
        /// The open windows, in [`active_event_windows`] order.
        windows: Vec<EventWindow>,
    },
    /// The schedule covers every required kind past `now` and no window is open.
    Inactive,
    /// The schedule cannot show that no window is open.
    NotReady {
        /// Required kinds with no known row scheduled at or after `now`.
        uncovered: Vec<EventKind>,
        /// The newest known receipt is older than the age limit (or there is none).
        stale: bool,
    },
}

impl MacroWindow {
    /// `ACTIVE` / `INACTIVE` / `NOT_READY`.
    pub const fn code(&self) -> &'static str {
        match self {
            MacroWindow::Active { .. } => "ACTIVE",
            MacroWindow::Inactive => "INACTIVE",
            MacroWindow::NotReady { .. } => "NOT_READY",
        }
    }
}

/// The macro window of `market` at `now_utc_ns` (module doc).
///
/// # Errors
///
/// The kernel's own arithmetic errors ([`active_event_windows`]).
pub fn macro_window(
    now_utc_ns: i64,
    market: MarketId,
    rows: &[ScheduleRow],
    max_ledger_age_ns: i64,
) -> Result<MacroWindow, KernelError> {
    // Latest known revision per event id (receipt order; equal receipts keep
    // the later row of the input).
    let mut latest: Vec<&ScheduleRow> = Vec::new();
    for row in rows.iter().filter(|r| r.known_at_ns <= now_utc_ns) {
        let id = row.row.event_id.as_deref().unwrap_or("");
        match latest
            .iter_mut()
            .find(|held| !id.is_empty() && held.row.event_id.as_deref() == Some(id))
        {
            Some(held) if held.known_at_ns <= row.known_at_ns => *held = row,
            Some(_) => {}
            None => latest.push(row),
        }
    }
    let known: Vec<MacroReleaseRow> = latest.iter().map(|r| r.row.clone()).collect();
    let scan = active_event_windows(now_utc_ns, market, &known, None)?;
    let windows: Vec<EventWindow> = scan
        .windows()
        .iter()
        .filter(|w| matches!(w.source, WindowSource::Ledger(_)))
        .cloned()
        .collect();
    if !windows.is_empty() {
        return Ok(MacroWindow::Active { windows });
    }
    let newest = latest.iter().map(|r| r.known_at_ns).max();
    let stale = newest.is_none_or(|n| now_utc_ns - n > max_ledger_age_ns);
    let uncovered: Vec<EventKind> = required_kinds(market)
        .iter()
        .copied()
        .filter(|kind| {
            !latest.iter().any(|r| {
                let country = match r.row.country.as_deref() {
                    None | Some("") => "US".to_string(),
                    Some(c) => c.trim().to_uppercase(),
                };
                MarketId::from_code(&country)
                    .ok()
                    .and_then(|c| EventKind::from_ledger(c, r.row.kind.trim()))
                    == Some(*kind)
                    && r.row.scheduled_at_utc_ns.is_some_and(|s| s >= now_utc_ns)
            })
        })
        .collect();
    if stale || !uncovered.is_empty() {
        return Ok(MacroWindow::NotReady { uncovered, stale });
    }
    Ok(MacroWindow::Inactive)
}
