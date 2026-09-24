//! Family classifier v0 (`STRATEGY.md` §3-5 8 Core Family + `UNRESOLVED`).
//!
//! One rule, and no threshold of its own:
//!
//! | inputs | Family |
//! |---|---|
//! | a live `STRUCTURE.BREAKOUT` detection **and** the latest completed primary-timeframe close `>= breakout_level` | `F02_BREAKOUT_CONTINUATION` |
//! | anything else — no live detection, no completed primary bar, or a close below the level | `UNRESOLVED` |
//!
//! The detection itself is the hysteresis `STRATEGY.md` §3-5 asks for (BREAK →
//! `PROVISIONAL` → ACCEPT → `COMMIT F02`): a detection is a completed D1
//! close judged by a detector. The rectangle detector fires only once that
//! close has crossed the boundary, which is the ACCEPT; the 52-week momentum
//! detector may fire on a close up to 1 % under its level
//! (`stock_data::structure::breakout`), and there the classifier's own
//! primary-timeframe close `>=` the level is the ACCEPT. Either way the
//! primary-timeframe close keeps the Family honest between two daily closes —
//! a price back under the boundary no longer continues a breakout. v0 emits no
//! other Family: an instrument that is not continuing a live breakout is
//! `UNRESOLVED` (the explicit "not one of the eight" state), never a guessed
//! `F03` or `F07`.
//!
//! The classifier is versioned apart from the packages that read its output
//! ([`FAMILY_CLASSIFIER_V0`], the evidence a Family fact carries). The host
//! feeds the result to the scan's `on_family` per instrument.
//!
//! The decision fingerprint's `family_classifier_version` axis is **not** this
//! constant: it is the engine profile (`fingerprint.rs:142`, the
//! [`crate::ENGINE_VERSION`] a production compilation runs under). A change to
//! this classifier's rule therefore needs a new classifier constant and an
//! `ENGINE_VERSION` bump; otherwise packages judged before and after the
//! change share one fingerprint.

use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::numeric::Price;

use super::BreakoutDetection;

/// The classifier a Family fact was produced by.
pub const FAMILY_CLASSIFIER_V0: &str = "FAMILY_CLASSIFIER_V0";

/// The instrument's Family under [`FAMILY_CLASSIFIER_V0`] (module doc).
///
/// `live_breakout` is the instrument's live detection, if any;
/// `primary_close` the close of its latest completed primary-timeframe bar,
/// if one exists. The two prices are compared as integers at the larger of
/// their scales; a rescale that leaves `i64` is refused, never guessed.
pub fn classify_family_v0(
    live_breakout: Option<&BreakoutDetection>,
    primary_close: Option<Price>,
) -> Result<Family, DomainError> {
    let (Some(breakout), Some(close)) = (live_breakout, primary_close) else {
        return Ok(Family::Unresolved);
    };
    let level = breakout.breakout_level;
    let scale = close.scale().max(level.scale());
    if close.normalize_to(scale)?.raw() >= level.normalize_to(scale)?.raw() {
        Ok(Family::F02BreakoutContinuation)
    } else {
        Ok(Family::Unresolved)
    }
}
