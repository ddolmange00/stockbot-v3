//! The REST tape's NXT minutes (`bars_nxt`, lead 6e 2026-10-14, the contract with the
//! extended-session stop's owner): KR Nextrade prints in the NXT pre-market and after-market, kept
//! apart from every KRX bar — the extended-session NXT stop (decision ⑦) reads the completed
//! minutes' running low.
//!
//! # What, when, of whom
//!
//! * **Windows** ([`nxt_windows`]): the NXT pre-market `[08:00, 08:50)` and after-market
//!   `[15:40, 20:00)` KST (`stock_data::calendar::session` `KR_NXT_PRE_OPEN`..`KR_PRE_AUCTION`,
//!   `KR_NXT_AFTER_OPEN`..`KR_NXT_AFTER_CLOSE`). A minute's place is its start's; minutes outside
//!   the windows (NXT's main market 09:00–15:20) are read for the turnover chain only, never
//!   written. US has no NXT: no window.
//! * **Targets**: the tape's targets with [`crate::tape::TapeTarget::held_due`] — an open position
//!   or a working order claims them (`OPEN_POSITION` · `PENDING_ORDER`): the lots the stop guards —
//!   then those with [`crate::tape::TapeTarget::pre_open_due`] (OVERHAUL-1103 D10): the candidates
//!   seated for the morning batch, whose NXT pre-market price the batch reads (the lots first
//!   inside the call cap, so a capped cycle never starves a lot).
//! * **Source**: the KR minute chart `FHKST03010200` under division `NX` (NXT only — measured
//!   2026-09-28: `UN` = `J` + `NX` minute by minute), one page (30 minutes, newest first)
//!   anchored at the poll; a first contact pages back to the window's start (at most
//!   [`NXT_MAX_PAGES`]). Calls are capped at [`NXT_CALLS_PER_MINUTE`] a cycle, the targets taken in
//!   turn from where the last capped cycle stopped.
//!
//! # A bar
//!
//! `bars.v2` rows in `bars_nxt` (`market=KR/tf=M1/date=<KST session>/bucket=<NN>`, the
//! `bars_rest_ext` layout), `source_id` [`NXT_SOURCE_ID`] (`stock_data::volume_basis`: `NXT_ONLY`).
//! Only a complete minute (ended [`crate::tape::MINUTE_SETTLE_NS`] before the answer) with a trade
//! is a bar. Its turnover is the day's NXT cumulative traded value minus the previous minute's —
//! the previous row is the minute before, or, at a window's first minute, the newest row before it
//! (the day's first NXT minute chains to 0); an average price outside the bar, or no previous row,
//! leaves the turnover null and the bar `DEGRADED`, never a guessed value. A written minute an
//! answer changes is its next `revision` (the last [`crate::tape::REVISE_MINUTES`] only).
//!
//! **Not a KRX bar.** Nothing here is merged with `bars`, `bars_rest` or `bars_rest_ext`.

use std::collections::BTreeMap;

use serde::Serialize;
use stock_data::calendar::session::LocalMinute;
use stock_data::volume_basis::turnover_within_bar;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::lake::bars_partition_bucketed;
use stock_domain::market::MarketId;
use stock_feed::IdScheme;
use stock_lake::layout;

use crate::config::SessionSpec;
use crate::error::StreamError;
use crate::pipeline::{BARS_DATASET, BarRow, CommitUnit};
use crate::tape::{
    KR_MINUTE_PATH, KR_MINUTE_TR, MINUTE_SETTLE_NS, MinuteRow, QuoteApi, REVISE_MINUTES,
    TapeTarget, hhmmss_of, parse_kr_minutes,
};

/// Dataset of the tape's NXT minutes.
pub const NXT_DATASET: &str = stock_lake::schema::BARS_NXT_DATASET;
/// `source_id` of every NXT row.
pub const NXT_SOURCE_ID: &str = stock_data::volume_basis::KIS_REST_NX_SOURCE_ID;
/// The KIS market division of NXT's prints.
pub const NXT_DIVISION: &str = "NX";
/// Calls one cycle may spend on NXT minutes. `[U]`: as [`crate::tape::EXT_CALLS_PER_MINUTE`].
pub const NXT_CALLS_PER_MINUTE: u64 = 60;
/// Pages a first contact may take (30 rows each: the after-market's 260 minutes in 9).
pub const NXT_MAX_PAGES: usize = 10;

const MINUTE_NS: i64 = 60_000_000_000;

/// The NXT windows of `session`, Unix ns `[start, end)`: pre-market and after-market (KR); none for
/// US.
pub fn nxt_windows(session: &SessionSpec) -> Vec<(i64, i64)> {
    if session.market() != MarketId::Kr {
        return Vec::new();
    }
    let midnight = session.midnight_ns();
    let at =
        |minute: LocalMinute| midnight + i64::from(minute.minutes_since_midnight()) * MINUTE_NS;
    let hours = session.hours();
    vec![
        (at(hours.pre_open), at(hours.open_auction)),
        (at(hours.after_hours), at(hours.closed)),
    ]
}

/// The window a minute starting at `start_ns` belongs to, if any.
pub fn window_of(session: &SessionSpec, start_ns: i64) -> Option<(i64, i64)> {
    nxt_windows(session)
        .into_iter()
        .find(|(start, end)| (*start..*end).contains(&start_ns))
}

/// Whether a cycle at `now_ns` polls NXT minutes: from a window's first minute's end to
/// [`crate::tape::AFTER_CLOSE_NS`] after it closes (its last minute settles).
pub fn polls_at(session: &SessionSpec, now_ns: i64) -> bool {
    nxt_windows(session).into_iter().any(|(start, end)| {
        now_ns >= start + MINUTE_NS && now_ns <= end + crate::tape::AFTER_CLOSE_NS
    })
}

/// The NXT minutes' health, as the collector publishes it (beside [`crate::tape::TapeView`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct NxtView {
    /// Targets an open position or a working order claims (`held_due`), and the seated candidates
    /// (`pre_open_due`).
    pub targets: usize,
    /// NXT minute bars handed to the writer, this session.
    pub bars: u64,
    /// Calls spent on NXT minutes, this session.
    pub calls: u64,
    /// Cycles that stopped at [`NXT_CALLS_PER_MINUTE`].
    pub capped_cycles: u64,
    /// Polls whose answer held no minute inside an NXT window.
    pub empty_answers: u64,
    /// Targets whose last poll failed.
    pub failing: usize,
    /// Up to five failing instruments with their error, safe to show.
    pub errors: Vec<String>,
}

/// One instrument's NXT minutes.
#[derive(Clone, Debug, Default)]
struct NxtLane {
    /// Every row seen today (windows and the main market), by minute start — the turnover chain.
    rows: BTreeMap<i64, MinuteRow>,
    /// Written bars by start, the last few only.
    written: BTreeMap<i64, BarRow>,
    /// Start of the newest minute written.
    last_written_ns: Option<i64>,
    /// The last poll's error.
    last_error: Option<String>,
}

impl NxtLane {
    /// The bar of the row at `start` (module doc, "A bar"), or `None` for a no-trade minute.
    fn bar(
        &self,
        instrument: &str,
        session: &SessionSpec,
        start: i64,
        received_ns: i64,
    ) -> Option<BarRow> {
        let row = self.rows.get(&start)?;
        if row.volume <= 0
            || row.low > row.open.min(row.close)
            || row.high < row.open.max(row.close)
        {
            return None;
        }
        let window_start = window_of(session, start).map(|(from, _)| from);
        let previous = match self.rows.range(..start).next_back() {
            Some((previous, before)) if *previous == start - MINUTE_NS => before.cumulative,
            Some((_, before)) if window_start == Some(start) => before.cumulative,
            None if window_start == nxt_windows(session).first().map(|(from, _)| *from)
                && window_start == Some(start) =>
            {
                Some(0)
            }
            _ => None,
        };
        let turnover = match (row.cumulative, previous) {
            (Some(now), Some(before)) if now >= before => Some(now - before),
            _ => None,
        }
        .filter(|value| turnover_within_bar(row.low, row.high, row.volume, *value));
        Some(BarRow {
            instrument_id: instrument.to_string(),
            market: MarketId::Kr.code().to_string(),
            ts_ns: start,
            open: row.open,
            high: row.high,
            low: row.low,
            close: row.close,
            price_scale: 0,
            volume: row.volume,
            turnover,
            pit_available_at_ns: received_ns,
            quality: if turnover.is_some() {
                "HEALTHY"
            } else {
                "DEGRADED"
            }
            .to_string(),
            source_id: NXT_SOURCE_ID.to_string(),
            revision: 0,
            ingested_at_ns: Some(received_ns),
        })
    }

    /// Takes a page's rows and returns the bars they now make: every complete minute inside an NXT
    /// window after the newest written, and a changed recent one as its next revision.
    fn absorb(
        &mut self,
        instrument: &str,
        session: &SessionSpec,
        page: Vec<MinuteRow>,
        received_ns: i64,
    ) -> Vec<BarRow> {
        let complete_before = received_ns - MINUTE_SETTLE_NS - MINUTE_NS;
        // Only complete minutes are held (the KRX tape's `complete`): a forming minute's values
        // are partial, and held they would be written as its bar once its end passed without a
        // later answer for it.
        for row in page {
            if row.start_ns <= complete_before {
                self.rows.insert(row.start_ns, row);
            }
        }
        // The oldest written minute still revisable (never past the complete ones: a range whose
        // start passes its end would panic).
        let floor = self
            .written
            .keys()
            .next()
            .copied()
            .unwrap_or(i64::MIN)
            .min(complete_before);
        let starts: Vec<i64> = self
            .rows
            .range(floor..=complete_before)
            .map(|(start, _)| *start)
            .filter(|start| window_of(session, *start).is_some())
            .collect();
        let mut out = Vec::new();
        for start in starts {
            let Some(bar) = self.bar(instrument, session, start, received_ns) else {
                continue;
            };
            match self.written.get(&start) {
                Some(held)
                    if held.same_bar(&BarRow {
                        revision: held.revision,
                        ..bar.clone()
                    }) => {}
                Some(held) => {
                    let revised = BarRow {
                        revision: held.revision + 1,
                        ..bar
                    };
                    self.written.insert(start, revised.clone());
                    out.push(revised);
                }
                None if self.last_written_ns.is_none_or(|last| start > last) => {
                    self.written.insert(start, bar.clone());
                    self.last_written_ns = Some(start);
                    out.push(bar);
                }
                // Older than the revision window: closed.
                None => {}
            }
        }
        while self.written.len() > REVISE_MINUTES {
            self.written.pop_first();
        }
        out
    }
}

/// The tape's NXT minutes (module doc).
#[derive(Debug, Default)]
pub struct NxtTape {
    lanes: BTreeMap<String, NxtLane>,
    /// Where the next capped cycle starts in its targets.
    cursor: usize,
    view: NxtView,
}

impl NxtTape {
    /// The health so far.
    pub fn view(&self) -> &NxtView {
        &self.view
    }

    /// One cycle over the `held_due` targets (module doc): their new and revised NXT minutes as
    /// commit units of [`NXT_DATASET`], at most [`NXT_CALLS_PER_MINUTE`] calls, the targets in
    /// turn. A failed call is the instrument's, recorded and retried next cycle.
    ///
    /// # Errors
    ///
    /// The clock, or a row that cannot be placed in a partition.
    pub async fn cycle<A: QuoteApi>(
        &mut self,
        api: &mut A,
        session: &SessionSpec,
        buckets: u16,
        targets: &[TapeTarget],
        deadline: tokio::time::Instant,
    ) -> Result<Vec<CommitUnit>, StreamError> {
        let due = due_targets(targets);
        self.view.targets = due.len();
        let mut bars = Vec::new();
        if due.is_empty() {
            return Ok(Vec::new());
        }
        let calls_before = api.stats().calls;
        let first = self.cursor % due.len();
        let mut next = first;
        for step in 0..due.len() {
            let index = (first + step) % due.len();
            next = index;
            if tokio::time::Instant::now() >= deadline
                || api.stats().calls.saturating_sub(calls_before) >= NXT_CALLS_PER_MINUTE
            {
                self.view.capped_cycles += 1;
                break;
            }
            let instrument = due[index].instrument_id.clone();
            match self.poll(api, session, &instrument).await {
                Ok(found) => {
                    self.lanes.entry(instrument).or_default().last_error = None;
                    bars.extend(found);
                }
                Err(error) => {
                    tracing::warn!(instrument, error = %error, "NXT minute poll failed");
                    self.lanes.entry(instrument).or_default().last_error = Some(error.to_string());
                }
            }
            next = (index + 1) % due.len();
        }
        self.cursor = next;
        self.view.calls += api.stats().calls.saturating_sub(calls_before);
        self.view.bars += bars.len() as u64;
        let failing: Vec<(&String, &String)> = self
            .lanes
            .iter()
            .filter_map(|(id, lane)| lane.last_error.as_ref().map(|error| (id, error)))
            .collect();
        self.view.failing = failing.len();
        self.view.errors = failing
            .iter()
            .take(5)
            .map(|(id, error)| format!("{id}: {error}"))
            .collect();
        nxt_units(session, buckets, bars)
    }

    /// One instrument: the newest page, or — on first contact — pages back to the current (or last)
    /// window's start.
    async fn poll<A: QuoteApi>(
        &mut self,
        api: &mut A,
        session: &SessionSpec,
        instrument: &str,
    ) -> Result<Vec<BarRow>, StreamError> {
        let first_contact = self
            .lanes
            .get(instrument)
            .is_none_or(|lane| lane.rows.is_empty());
        let mut anchor = api.now_ns()?;
        let floor = nxt_windows(session)
            .into_iter()
            .filter(|(start, _)| *start <= anchor)
            .map(|(start, _)| start)
            .max()
            .unwrap_or(anchor);
        let mut page_rows: Vec<MinuteRow> = Vec::new();
        let mut received = anchor;
        let pages = if first_contact { NXT_MAX_PAGES } else { 1 };
        for _ in 0..pages {
            let label = hhmmss_of(anchor - session.midnight_ns());
            let body = api
                .get(
                    KR_MINUTE_PATH,
                    KR_MINUTE_TR,
                    &[
                        ("FID_ETC_CLS_CODE", ""),
                        ("FID_COND_MRKT_DIV_CODE", NXT_DIVISION),
                        ("FID_INPUT_ISCD", instrument),
                        ("FID_INPUT_HOUR_1", &label),
                        ("FID_PW_DATA_INCU_YN", "Y"),
                    ],
                )
                .await?;
            received = api.now_ns()?;
            let (page, held) = parse_kr_minutes(&body, session);
            let oldest = page.iter().map(|row| row.start_ns).min();
            page_rows.extend(page);
            match oldest {
                Some(oldest) if held >= crate::tape::KR_PAGE_ROWS && oldest > floor => {
                    anchor = oldest - MINUTE_NS;
                }
                _ => break,
            }
        }
        if !page_rows
            .iter()
            .any(|row| window_of(session, row.start_ns).is_some())
        {
            self.view.empty_answers += 1;
        }
        let lane = self.lanes.entry(instrument.to_string()).or_default();
        Ok(lane.absorb(instrument, session, page_rows, received))
    }
}

/// The targets a cycle polls (module doc, "Targets"): the `held_due` ones, then the `pre_open_due`
/// ones, each in the tape's order.
pub fn due_targets(targets: &[TapeTarget]) -> Vec<&TapeTarget> {
    targets
        .iter()
        .filter(|target| target.held_due)
        .chain(
            targets
                .iter()
                .filter(|target| !target.held_due && target.pre_open_due),
        )
        .collect()
}

/// Groups NXT minute bars into commit units by partition — the `bars_rest_ext` layout
/// (`market=KR/tf=M1/date=<D>/bucket=<NN>`), written by the [`NXT_DATASET`] writer.
///
/// # Errors
///
/// A row that cannot be placed in a partition.
pub fn nxt_units(
    session: &SessionSpec,
    buckets: u16,
    bars: Vec<BarRow>,
) -> Result<Vec<CommitUnit>, StreamError> {
    let market = session.market();
    let date = session.date_iso();
    let scheme = stock_symbol::id_scheme_marker(IdScheme::Raw.code());
    let mut units: BTreeMap<String, Vec<BarRow>> = BTreeMap::new();
    for row in bars {
        let domain =
            bars_partition_bucketed(market, Timeframe::M1, date, &row.instrument_id, buckets)?;
        let partition = layout::from_domain_partition(BARS_DATASET, &domain)?;
        units.entry(partition).or_default().push(row);
    }
    Ok(units
        .into_iter()
        .map(|(partition, mut rows)| {
            rows.sort_by_key(BarRow::key);
            let mut source_revisions = vec![
                format!("{NXT_SOURCE_ID}:{KR_MINUTE_TR}:{NXT_DIVISION}:{date}"),
                scheme.clone(),
            ];
            source_revisions.sort();
            CommitUnit {
                partition,
                rows,
                source_revisions,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kr_session() -> SessionSpec {
        SessionSpec::resolve(MarketId::Kr, "2026-10-14", true, false).expect("a KR session")
    }

    fn row(
        session: &SessionSpec,
        hh: i64,
        mm: i64,
        close: i64,
        volume: i64,
        cum: i64,
    ) -> MinuteRow {
        MinuteRow {
            start_ns: session.midnight_ns() + (hh * 60 + mm) * MINUTE_NS,
            open: close,
            high: close + 10,
            low: close - 10,
            close,
            volume,
            cumulative: Some(cum),
            value: None,
        }
    }

    /// The windows are the calendar's NXT pre- and after-market; KR only.
    #[test]
    fn the_windows_are_nxts_pre_and_after_market() {
        let session = kr_session();
        let at = |hh: i64, mm: i64| session.midnight_ns() + (hh * 60 + mm) * MINUTE_NS;
        assert_eq!(
            nxt_windows(&session),
            vec![(at(8, 0), at(8, 50)), (at(15, 40), at(20, 0))]
        );
        assert!(window_of(&session, at(8, 49)).is_some());
        assert!(window_of(&session, at(8, 50)).is_none());
        assert!(window_of(&session, at(10, 0)).is_none());
        assert!(window_of(&session, at(15, 40)).is_some());
        assert!(window_of(&session, at(19, 59)).is_some());
        assert!(!polls_at(&session, at(8, 0)));
        assert!(polls_at(&session, at(8, 1)));
        assert!(polls_at(&session, at(20, 3)));
        assert!(!polls_at(&session, at(12, 0)));
        let us =
            SessionSpec::resolve(MarketId::Us, "2026-10-14", true, false).expect("a US session");
        assert!(nxt_windows(&us).is_empty());
    }

    /// The cycle's targets (OVERHAUL-1103 D10): the lots and working orders first, then the
    /// candidates seated for the morning batch, each in the tape's order; another target is not
    /// polled.
    #[test]
    fn the_lots_come_before_the_seated_candidates() {
        let target = |id: &str, held_due: bool, pre_open_due: bool| TapeTarget {
            instrument_id: id.to_owned(),
            us_venue: None,
            ws_held: false,
            book_due: true,
            held_due,
            exit_due: false,
            pre_open_due,
        };
        let targets = [
            target("000100", false, true),
            target("000200", false, false),
            target("000300", true, false),
            target("000400", true, true),
            target("000500", false, true),
        ];
        let due: Vec<&str> = due_targets(&targets)
            .into_iter()
            .map(|target| target.instrument_id.as_str())
            .collect();
        assert_eq!(due, ["000300", "000400", "000100", "000500"]);
    }

    /// Complete window minutes become bars (the main market's minutes only chain the turnover):
    /// the day's first NXT minute chains to 0, a minute chains to the one before, the after-market's
    /// first minute to the newest row before it; a re-answered minute is its next revision.
    #[test]
    fn window_minutes_become_bars_and_a_changed_one_is_revised() {
        let session = kr_session();
        let at = |hh: i64, mm: i64| session.midnight_ns() + (hh * 60 + mm) * MINUTE_NS;
        let mut lane = NxtLane::default();
        let page = vec![
            row(&session, 8, 0, 70_000, 10, 700_000),
            row(&session, 8, 1, 70_100, 5, 1_050_500),
            // The forming minute (not complete at the receipt) is never written.
            row(&session, 8, 2, 70_200, 3, 1_261_100),
        ];
        let bars = lane.absorb("005930", &session, page, at(8, 2) + 30_000_000_000);
        assert_eq!(bars.len(), 2);
        assert_eq!(bars[0].turnover, Some(700_000));
        assert_eq!(bars[0].quality, "HEALTHY");
        assert_eq!(bars[1].turnover, Some(350_500));
        assert_eq!(bars[1].source_id, NXT_SOURCE_ID);
        // A main-market row then the after-market's first minute: chained to the newest row.
        let page = vec![
            row(&session, 15, 19, 71_000, 2, 2_000_000),
            row(&session, 15, 40, 71_500, 4, 2_286_000),
        ];
        let bars = lane.absorb("005930", &session, page, at(15, 41) + 5_000_000_000);
        assert_eq!(bars.len(), 1, "{bars:?}");
        assert_eq!(bars[0].ts_ns, at(15, 40));
        assert_eq!(bars[0].turnover, Some(286_000));
        // The same minute answered again with another close: its revision 1.
        let page = vec![row(&session, 15, 40, 71_600, 4, 2_286_400)];
        let bars = lane.absorb("005930", &session, page, at(15, 42));
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].revision, 1);
        assert_eq!(bars[0].close, 71_600);
    }

    /// No previous row (a first contact past the pre-market): the turnover is unknown — null and
    /// `DEGRADED`, never a guessed value.
    #[test]
    fn an_unchained_minute_is_degraded_not_guessed() {
        let session = kr_session();
        let at = |hh: i64, mm: i64| session.midnight_ns() + (hh * 60 + mm) * MINUTE_NS;
        let mut lane = NxtLane::default();
        let bars = lane.absorb(
            "005930",
            &session,
            vec![row(&session, 16, 5, 71_000, 3, 9_000_000)],
            at(16, 6) + 5_000_000_000,
        );
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0].turnover, None);
        assert_eq!(bars[0].quality, "DEGRADED");
    }
}
