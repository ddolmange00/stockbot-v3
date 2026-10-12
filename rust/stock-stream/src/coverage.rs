//! What the collector's realtime socket covered — the `stream_coverage`
//! dataset (`stream_coverage.v1`, SB-47, owner principle "모르는 값이 없게").
//!
//! The pipeline writes only traded seconds to `bars` (`crate::pipeline`, "Which
//! bars are written"): an S1 second with no row is either a second nobody
//! traded, an instrument the socket was not carrying, or a feed that was not
//! proven alive. The pipeline tells these apart in memory and counts them; the
//! lake did not, so a reader could not. This dataset states it.
//!
//! # A row
//!
//! One interval during which one instrument was subscribed on one trade TR
//! (`H0STCNT0` KR, `HDFSCNT0` US …), keyed by (`instrument_id`, `tr`,
//! `subscribed_from_ns`, `revision`):
//!
//! * `subscribed_from_ns` — the subscription's acceptance; `subscribed_to_ns`
//!   its end (an unsubscribe, an eviction, the socket's end), `None` while
//!   open. An interval that ends and opens again is **two rows** — a gap is
//!   never covered over ([`CoverageTracker`]).
//! * `feed_alive_through_ns` — the latest market event time of **the same TR**
//!   received while the interval was open (any instrument's print on it: the
//!   pipeline's own liveness rule, [`crate::pipeline`] "heartbeat"), capped at
//!   the interval's end. It means "a print of this instrument on this TR up
//!   to here would have been received". Only the same TR proves it: another
//!   TR, a quote, a `PINGPONG` keepalive or the market's clock never do.
//!   `None` = nothing proven yet in this interval. `[U]`: KIS dropping one
//!   instrument's subscription while the socket and the TR keep flowing is not
//!   observable here (never seen).
//! * `pit_available_at_ns` / `ingested_at_ns` — the generation's commit, the
//!   instant of the `bars` generation it is committed beside. A reader at
//!   decision time `t` reads the generation committed at or before `t`; a row
//!   written after `t` is never evidence for a decision at `t`.
//!
//! # Reading it
//!
//! [`classify_empty_second`]: for an S1 second with no `bars` row, `NO_TRADE`
//! (covered and the TR proven alive through the second's end),
//! `NOT_WS_SUBSCRIBED` (no interval covers it — with the last covered end, if
//! any) or `FEED_MISSING` (covered, the TR not proven alive through it — with
//! how far short).
//!
//! # Layout
//!
//! The quotes' segments ([`crate::quotes::quotes_partition`]):
//! `stream_coverage/market=<M>/tf=S1/date=<D>/bucket=<NN>` — an instrument's
//! bars, book, VI state and coverage sit in same-named partitions.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
pub use stock_lake::schema::{STREAM_COVERAGE_DATASET, STREAM_COVERAGE_V1};

/// `source_id` of every row this collector writes.
pub const COVERAGE_SOURCE_ID: &str = "stock-stream-ws";

const SECOND_NS: i64 = 1_000_000_000;

/// One committed coverage row, in the column order of `stream_coverage.v1`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRow {
    pub instrument_id: String,
    pub market: String,
    pub tr: String,
    pub subscribed_from_ns: i64,
    pub subscribed_to_ns: Option<i64>,
    pub feed_alive_through_ns: Option<i64>,
    pub pit_available_at_ns: i64,
    pub ingested_at_ns: i64,
    pub source_id: String,
    pub revision: u32,
}

impl CoverageRow {
    /// Whether the interval covers the whole of `[start_ns, end_ns)`.
    fn covers(&self, start_ns: i64, end_ns: i64) -> bool {
        self.subscribed_from_ns <= start_ns && self.subscribed_to_ns.is_none_or(|to| to >= end_ns)
    }
}

/// What an S1 second with no `bars` row was (module doc, "Reading it").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cause", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EmptySecond {
    /// Subscribed and the TR proven alive through the second: nobody traded.
    NoTrade,
    /// No interval covers the second; `last_subscribed_to_ns` = the latest
    /// end of an interval before it, if any.
    NotWsSubscribed { last_subscribed_to_ns: Option<i64> },
    /// Covered, but the TR was proven alive only to `alive_through_ns`
    /// (`None` = not at all), `short_ns` short of the second's end.
    FeedMissing {
        alive_through_ns: Option<i64>,
        short_ns: i64,
    },
}

impl EmptySecond {
    /// The stable code (`NO_TRADE`, `NOT_WS_SUBSCRIBED`, `FEED_MISSING`).
    pub const fn code(self) -> &'static str {
        match self {
            EmptySecond::NoTrade => "NO_TRADE",
            EmptySecond::NotWsSubscribed { .. } => "NOT_WS_SUBSCRIBED",
            EmptySecond::FeedMissing { .. } => "FEED_MISSING",
        }
    }
}

/// The cause of an empty S1 second `[second_start_ns, +1 s)` of `instrument`
/// on `tr`, from the coverage rows a reader may use (those committed at or
/// before its decision time — the caller's PIT filter).
pub fn classify_empty_second(
    rows: &[CoverageRow],
    instrument: &str,
    tr: &str,
    second_start_ns: i64,
) -> EmptySecond {
    let end = second_start_ns.saturating_add(SECOND_NS);
    let mine = rows
        .iter()
        .filter(|row| row.instrument_id == instrument && row.tr == tr);
    let mut last_to = None;
    for row in mine {
        if row.covers(second_start_ns, end) {
            return match row.feed_alive_through_ns {
                Some(alive) if alive >= end => EmptySecond::NoTrade,
                alive => EmptySecond::FeedMissing {
                    alive_through_ns: alive,
                    short_ns: end.saturating_sub(alive.unwrap_or(row.subscribed_from_ns)),
                },
            };
        }
        if let Some(to) = row.subscribed_to_ns
            && to <= second_start_ns
        {
            last_to = Some(last_to.map_or(to, |last: i64| last.max(to)));
        }
    }
    EmptySecond::NotWsSubscribed {
        last_subscribed_to_ns: last_to,
    }
}

/// An interval being built.
#[derive(Clone, Copy, Debug)]
struct Open {
    from_ns: i64,
}

/// Turns the socket's subscription and liveness events into rows (module doc,
/// "A row"). Pure: the collector hands it what happened and when.
#[derive(Clone, Debug, Default)]
pub struct CoverageTracker {
    market: String,
    open: BTreeMap<(String, String), Open>,
    closed: Vec<(String, String, i64, i64, Option<i64>)>,
    /// The latest market event time seen on each TR.
    alive: BTreeMap<String, i64>,
}

impl CoverageTracker {
    /// A tracker for `market`'s session.
    pub fn new(market: &str) -> CoverageTracker {
        CoverageTracker {
            market: market.to_owned(),
            ..CoverageTracker::default()
        }
    }

    /// `instrument` was accepted on `tr` at `at_ns`. Already open: nothing.
    pub fn subscribed(&mut self, instrument: &str, tr: &str, at_ns: i64) {
        self.open
            .entry((instrument.to_owned(), tr.to_owned()))
            .or_insert(Open { from_ns: at_ns });
    }

    /// `instrument` left `tr` at `at_ns`: its interval closes — a later
    /// subscribe opens a new one.
    pub fn unsubscribed(&mut self, instrument: &str, tr: &str, at_ns: i64) {
        if let Some(open) = self.open.remove(&(instrument.to_owned(), tr.to_owned())) {
            let alive = self.alive_within(tr, open.from_ns, at_ns);
            self.closed.push((
                instrument.to_owned(),
                tr.to_owned(),
                open.from_ns,
                at_ns,
                alive,
            ));
        }
    }

    /// The socket ended at `at_ns`: every open interval closes.
    pub fn socket_ended(&mut self, at_ns: i64) {
        let open: Vec<(String, String)> = self.open.keys().cloned().collect();
        for (instrument, tr) in open {
            self.unsubscribed(&instrument, &tr, at_ns);
        }
    }

    /// A print on `tr` carried market time `event_ns`: the TR is proven alive
    /// to there (any instrument's print — the pipeline's heartbeat).
    pub fn print_seen(&mut self, tr: &str, event_ns: i64) {
        let alive = self.alive.entry(tr.to_owned()).or_insert(event_ns);
        *alive = (*alive).max(event_ns);
    }

    /// How far `tr` is proven alive within `[from_ns, to_ns]`.
    fn alive_within(&self, tr: &str, from_ns: i64, to_ns: i64) -> Option<i64> {
        self.alive
            .get(tr)
            .copied()
            .filter(|alive| *alive >= from_ns)
            .map(|alive| alive.min(to_ns))
    }

    /// Every row of the session so far, stamped with the generation's commit
    /// `committed_at_ns` (closed intervals, then the open ones), in key order.
    pub fn rows(&self, committed_at_ns: i64) -> Vec<CoverageRow> {
        let row = |instrument: &str, tr: &str, from: i64, to: Option<i64>, alive: Option<i64>| {
            CoverageRow {
                instrument_id: instrument.to_owned(),
                market: self.market.clone(),
                tr: tr.to_owned(),
                subscribed_from_ns: from,
                subscribed_to_ns: to,
                feed_alive_through_ns: alive,
                pit_available_at_ns: committed_at_ns,
                ingested_at_ns: committed_at_ns,
                source_id: COVERAGE_SOURCE_ID.to_owned(),
                revision: 0,
            }
        };
        let mut rows: Vec<CoverageRow> = self
            .closed
            .iter()
            .map(|(instrument, tr, from, to, alive)| row(instrument, tr, *from, Some(*to), *alive))
            .chain(self.open.iter().map(|((instrument, tr), open)| {
                let alive = self.alive_within(tr, open.from_ns, i64::MAX);
                row(instrument, tr, open.from_ns, None, alive)
            }))
            .collect();
        rows.sort_by(|a, b| {
            (&a.instrument_id, &a.tr, a.subscribed_from_ns).cmp(&(
                &b.instrument_id,
                &b.tr,
                b.subscribed_from_ns,
            ))
        });
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S: i64 = SECOND_NS;
    const TR: &str = "HDFSCNT0";

    #[test]
    fn an_interval_that_ends_and_opens_again_is_two_rows() {
        let mut tracker = CoverageTracker::new("US");
        tracker.subscribed("AAPL", TR, 10 * S);
        tracker.print_seen(TR, 15 * S);
        tracker.unsubscribed("AAPL", TR, 20 * S);
        tracker.subscribed("AAPL", TR, 30 * S);
        tracker.print_seen(TR, 35 * S);
        let rows = tracker.rows(40 * S);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(
            (
                rows[0].subscribed_from_ns,
                rows[0].subscribed_to_ns,
                rows[0].feed_alive_through_ns
            ),
            (10 * S, Some(20 * S), Some(15 * S))
        );
        assert_eq!(
            (
                rows[1].subscribed_from_ns,
                rows[1].subscribed_to_ns,
                rows[1].feed_alive_through_ns
            ),
            (30 * S, None, Some(35 * S))
        );
        assert!(rows.iter().all(|row| row.pit_available_at_ns == 40 * S));
    }

    #[test]
    fn an_empty_second_is_no_trade_not_subscribed_or_feed_missing() {
        let mut tracker = CoverageTracker::new("US");
        tracker.subscribed("AAPL", TR, 10 * S);
        tracker.print_seen(TR, 25 * S);
        tracker.unsubscribed("AAPL", TR, 30 * S);
        tracker.subscribed("AAPL", TR, 40 * S);
        let rows = tracker.rows(50 * S);
        // Subscribed, the TR alive past the second's end.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 20 * S),
            EmptySecond::NoTrade
        );
        // Between the two intervals: not carried, last end 30 s.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 33 * S),
            EmptySecond::NotWsSubscribed {
                last_subscribed_to_ns: Some(30 * S)
            }
        );
        // Subscribed again, but nothing on the TR since: not proven alive.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 45 * S),
            EmptySecond::FeedMissing {
                alive_through_ns: None,
                short_ns: 6 * S
            }
        );
        // Covered, the TR alive only to 25 s: the second ending at 28 s is 3 s short.
        assert_eq!(
            classify_empty_second(&rows, "AAPL", TR, 27 * S),
            EmptySecond::FeedMissing {
                alive_through_ns: Some(25 * S),
                short_ns: 3 * S
            }
        );
        // Another TR's prints prove nothing about this one.
        let mut other = CoverageTracker::new("US");
        other.subscribed("AAPL", TR, 0);
        other.print_seen("HDFSASP0", 100 * S);
        assert_eq!(
            classify_empty_second(&other.rows(100 * S), "AAPL", TR, 5 * S).code(),
            "FEED_MISSING"
        );
    }
}
