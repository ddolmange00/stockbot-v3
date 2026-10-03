//! Conditional outcome frequencies of zone and market-structure evidence
//! (MEA-16, `plan/MEA.md`) — **display and research only**: nothing here is an
//! entry, stop, sizing, ranking or promotion input. A weight in any trading
//! path goes through the MEA-15 promotion route, not through this module.
//!
//! Method after LuxAlgo `edge-stats` (MIT): `P(outcome | condition)` with the
//! sample size, a Wilson 95 % interval, a minimum-sample rule, split-half
//! stability, per-year rates and a recent window beside the whole sample —
//! re-implemented here over the zone engine and DAT-25 structure; no LuxAlgo
//! code is used.
//!
//! * [`segments`] — where one instrument's daily series is not one continuous
//!   price path (a close ratio no session can produce, a calendar gap): events
//!   never span such a cut, they are censored at it.
//! * [`events`] — the event definitions ([`events::EDGE_EVENT_RULE`]): a zone
//!   retest, an order-block revisit, a fair-value-gap fill, a liquidity-sweep
//!   reversal and a break-of-structure retest, each labelled from its own bar
//!   on with completed bars only.
//! * [`stats`] — the frequency summary ([`stats::EDGE_STATS_RULE`]).
//!
//! Every parameter is a **prior** fixed by the rule version, not a value
//! fitted to the outcomes it reports.

pub mod events;
pub mod segments;
pub mod stats;
