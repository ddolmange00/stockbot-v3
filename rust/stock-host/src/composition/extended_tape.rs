//! The extended-session minutes of held instruments (SB-67, 정민님 결정 ⑦ 2026-10-13 17:0x: no new
//! entry in an extended session, but stops and profit protection hold there, breached below the
//! regular stop − 0.3 D1-ATR `[U]`; af data side, b6 judges `AFTER_H_BREACH` in `manage`).
//!
//! # What is read
//!
//! The collector's REST minute tape of the extended sessions (`stock_stream::tape::TAPE_EXT_DATASET`
//! = `bars_rest_ext`, partitions `market=<M>/tf=M1/date=<D>/bucket=<NN>`, `bars.v2`): KR the KRX
//! after-market prints from 16:00 (the KRX after-market, continuous 16:00–20:00 since 2026-09-14,
//! which replaced the 16:00–18:00 single-price session; 15:40–16:00 is the after-hours closing-price
//! session at the day's close, not read — b6 2026-10-13; the tape asks `J`, KRX only), US the
//! pre-market from 04:00 ET and the after-market to 20:00 ET; and NXT's own minutes ([`NXT_DATASET`]
//! = `bars_nxt`, the same layout and schema, 84's collector asking `NX`; 정민님 2026-10-14 D7): its
//! pre-market 08:00–08:50 and after-market from 15:40 KST (a minute the collector has not written
//! yet is no row — no data, never a price).
//!
//! The runner refreshes the book on every tick (F-6, lead 6e 2026-10-14): each bucket's `CURRENT`
//! is read once, in name order, and the bucket is read again only when it moved — the latency is
//! the collector's commit cycle. A new set of held instruments reads every bucket again (a bucket
//! keeps only the instruments it was read for).
//!
//! # One session ([`ExtendedSession`])
//!
//! Per instrument and extended session open at an instant: the session's kind and local trading
//! date, its start and the minutes the tape holds of the instrument that day
//! ([`stock_features::ExtendedTape`] — the feature layer reads the cumulative low from them:
//! `ext_low_session`, `ext_low_ns`), and the highest bucket generation read (the fact a sale
//! names). A tape the lake does not hold is `NotCollected` (NXT's sessions while the lake holds no
//! `bars_nxt` at all); a session with no minute while the last refresh failed is `Unreadable`.
//!
//! # The open estimate before the open ([`ExtendedTapeBook::open_estimate`], FIX-1025 D5)
//!
//! The same refresh reads, for the KR day, the collector's KRX opening-call expected prices of the
//! same instruments (`stock_stream::open_auction`, `open_auction/market=KR/tf=S1/date=<D>/
//! bucket=<NN>`, polled from 08:54:30 to 08:59:30 once a minute). An instrument's estimate at an
//! instant is its newest answer knowable then (`pit_available_at_ns <= at`, the highest
//! `(ts, revision)`): a price — `as_of` = the answer's receipt — or why none (the call stated `0`,
//! no `antc_cnpr`, not a number), never a zero price. Before the call answers (OVERHAUL-1103 D10:
//! the KR batch at 08:45, the call from 08:54:30) the KR estimate is NXT's pre-market
//! ([`ExtendedTapeBook::nxt_pre`]): the close of its last knowable traded minute, `as_of` = the
//! minute's end, once the session traded at least [`NxtFloor::min_minutes`] minutes and
//! [`NxtFloor::min_volume`] shares — fewer is no estimate (`BelowFloor` with what it traded, told
//! apart from `NotObserved` = no traded minute, O-29), never a thin print taken
//! for the open (measured 11-03, 16 held names · 5 sessions · 43 opens: NXT's last price before
//! 08:45 against the KRX open's gap, correlation 0.85, direction 88 %, error 0.57 %p;
//! `research/nxt_gap/`). The book reads NXT's minutes of the instruments it was asked for: the
//! runner adds the candidates seated for the morning batch to its lots before the open. The US estimate is the `US_PRE` session's
//! last knowable traded minute ([`stock_features::knowable_minutes`], the low's selection): its
//! close, `as_of` = the minute's end. No answer / minute yet = `NotObserved`; none and a failed
//! refresh = `Unreadable`. The book states no freshness: the gap-down check that reads it (D6) owns
//! its span and its age limit, here beside the estimate ([`open_check_due`],
//! [`OPEN_ESTIMATE_MAX_AGE_NS`]) so the clock's withdrawal of a resting entry
//! (`manage::judge::withdraw`, ladder w3g) and the planning pass's hold of one not yet placed
//! (`runner::resting`) read one rule.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use chrono::{NaiveDate, TimeZone, Timelike};
use stock_data::calendar::{MarketCalendar, SessionState, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_features::{
    ExtendedMinute, ExtendedTape, OpenEstimate, OpenEstimateGap, OpenEstimateSource,
    knowable_minutes,
};
use stock_stream::open_auction::{
    OPEN_AUCTION_DATASET, OpenAuctionRow, OpenAuctionState, read_committed_open_auction,
};
use stock_stream::pipeline::read_committed_bars_in;
use stock_stream::tape::TAPE_EXT_DATASET;

/// NXT's extended-session minutes (`stock_lake::schema::BARS_NXT_DATASET`, registered by 84 in
/// 064e5b941): `bars_rest_ext`'s layout and schema, KR only.
pub const NXT_DATASET: &str = "bars_nxt";

/// OVERHAUL-1103 D10: how much NXT's pre-market must have traded before its last minute is an open
/// estimate (module doc, "The open estimate"): the deploy's `runner.pre_open` (`nxt_min_minutes`,
/// `nxt_min_volume`), these defaults absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct NxtFloor {
    /// Traded minutes (volume > 0) of the session.
    pub min_minutes: u32,
    /// Shares traded over the session.
    pub min_volume: i64,
}

/// [`NxtFloor::min_minutes`] by default `[U]`: three traded minutes.
pub const NXT_MIN_MINUTES: u32 = 3;
/// [`NxtFloor::min_volume`] by default `[U]`: a thousand shares.
pub const NXT_MIN_VOLUME: i64 = 1_000;

impl Default for NxtFloor {
    fn default() -> NxtFloor {
        NxtFloor {
            min_minutes: NXT_MIN_MINUTES,
            min_volume: NXT_MIN_VOLUME,
        }
    }
}

/// What NXT's pre-market traded of one instrument up to an instant ([`ExtendedTapeBook::nxt_pre`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NxtPre {
    /// The last knowable minute that traded.
    pub last: ExtendedMinute,
    /// The session's traded minutes knowable then.
    pub minutes: u32,
    /// Their shares.
    pub volume: i64,
}

/// Rows one bucket generation may hold before it is refused unread (`[U]`, an extended day of a
/// bucket is a few thousand minutes).
const MAX_BUCKET_ROWS: u64 = 2_000_000;

/// One minute, ns.
const MINUTE_NS: i64 = 60_000_000_000;

/// The extended sessions (b6's names, 46 2026-10-13).
pub const KRX_AFTER: &str = "KRX_AFTER_MARKET";
/// NXT's pre-market.
pub const NXT_PRE: &str = "NXT_PRE";
/// NXT's after-market.
pub const NXT_AFTER: &str = "NXT_AFTER";
/// The US pre-market (04:00–09:30 ET).
pub const US_PRE: &str = "US_PRE";
/// The US after-market (16:00–20:00 ET).
pub const US_AFTER: &str = "US_AFTER";

/// FIX-1025 D6 (§2 D9): the gap-down check of a resting entry runs from this long before the
/// regular open until the open — KR 08:55, the US 09:25 ET on a day that opens at 09:00 / 09:30
/// (the calendar's open, so a late open moves it).
pub const OPEN_CHECK_LEAD_NS: i64 = 5 * MINUTE_NS;

/// FIX-1025 D6: an open estimate older than this at the instant judged is stale — recorded, never
/// acted on. `[U]` 3 min: the KR call is read once a minute, a US pre-market minute is knowable
/// once it ended (at 09:25 ET the 09:23 minute is the newest), a delivery late by a minute passes.
pub const OPEN_ESTIMATE_MAX_AGE_NS: i64 = 3 * MINUTE_NS;

/// Whether `now` lies in the gap-down check's span before `calendar`'s regular open
/// ([`OPEN_CHECK_LEAD_NS`]): not regular now, regular that long later.
pub fn open_check_due(calendar: &dyn MarketCalendar, now: i64) -> bool {
    calendar.session_state(now).ok() != Some(SessionState::Regular)
        && calendar
            .session_state(now.saturating_add(OPEN_CHECK_LEAD_NS))
            .ok()
            == Some(SessionState::Regular)
}

/// One extended session of one instrument open at an instant (module doc).
#[derive(Clone, Debug, PartialEq)]
pub struct ExtendedSession {
    /// [`KRX_AFTER`], [`NXT_PRE`], [`NXT_AFTER`], [`US_PRE`] or [`US_AFTER`].
    pub session_kind: &'static str,
    /// The local trading date the session belongs to.
    pub session_date: NaiveDate,
    /// The session's start and the instrument's minutes of the day, or why none.
    pub tape: ExtendedTape,
    /// The highest bucket generation that held the instrument's minutes.
    pub generation: Option<u64>,
}

struct Bucket {
    generation: u64,
    /// Instrument → its minutes.
    minutes: BTreeMap<String, Vec<ExtendedMinute>>,
}

/// One `open_auction` bucket generation as read (module doc, "The open estimate").
struct AuctionBucket {
    generation: u64,
    /// Instrument → its answers of the day.
    rows: BTreeMap<String, Vec<OpenAuctionRow>>,
}

/// The extended-session tape of the instruments asked (module doc).
#[derive(Default)]
pub struct ExtendedTapeBook {
    root: Option<PathBuf>,
    /// The instruments the buckets were read for.
    instruments: BTreeSet<String>,
    /// `(dataset, market code, date, bucket dir)` → what was read of it.
    buckets: BTreeMap<(&'static str, &'static str, NaiveDate, String), Bucket>,
    /// `(KR date, bucket dir)` → the KRX opening-call answers read of it.
    auction: BTreeMap<(NaiveDate, String), AuctionBucket>,
    /// The lake held [`NXT_DATASET`] at the last refresh.
    nxt_collected: bool,
    /// The last refresh's failure of the minutes, `None` once one succeeds.
    error: Option<String>,
    /// The last refresh's failure of the opening-call answers, apart: one dataset's failure never
    /// makes the other's reading unreadable.
    auction_error: Option<String>,
    /// OVERHAUL-1103 D10: the floor NXT's pre-market passes before it is a KR estimate.
    nxt_floor: NxtFloor,
}

impl ExtendedTapeBook {
    /// The tape the canonical lake `root` holds; nothing read until [`ExtendedTapeBook::refresh`].
    pub fn from_lake(root: Option<PathBuf>) -> ExtendedTapeBook {
        ExtendedTapeBook {
            root,
            instruments: BTreeSet::new(),
            buckets: BTreeMap::new(),
            auction: BTreeMap::new(),
            nxt_collected: false,
            error: None,
            auction_error: None,
            nxt_floor: NxtFloor::default(),
        }
    }

    /// Sets the floor NXT's pre-market passes before it is a KR open estimate (module doc, "The
    /// open estimate").
    pub fn set_nxt_floor(&mut self, floor: NxtFloor) {
        self.nxt_floor = floor;
    }

    /// The instruments the buckets are read for.
    pub fn instruments(&self) -> &BTreeSet<String> {
        &self.instruments
    }

    /// OVERHAUL-1103 D10: what NXT's pre-market traded of `instrument` up to `at_ns` (KR, before
    /// the open): its last knowable traded minute, the traded minutes and their shares; `None`
    /// with no traded minute, outside the pre-market's day, or while NXT is not collected.
    pub fn nxt_pre(&self, instrument: &str, at_ns: i64) -> Option<NxtPre> {
        let [pre, _] = self.sessions(MarketId::Kr, instrument, at_ns);
        let session = pre.filter(|session| session.session_kind == NXT_PRE)?;
        let ExtendedTape::Minutes { start_ns, minutes } = &session.tape else {
            return None;
        };
        let traded: Vec<ExtendedMinute> = knowable_minutes(*start_ns, minutes, at_ns)
            .into_values()
            .filter(|minute| minute.volume > 0)
            .collect();
        let last = *traded.last()?;
        Some(NxtPre {
            last,
            minutes: u32::try_from(traded.len()).unwrap_or(u32::MAX),
            volume: traded.iter().map(|minute| minute.volume).sum(),
        })
    }

    /// The last refresh's failure.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Reads again the buckets of `days` (market, local date) whose `CURRENT` moved — every one
    /// when `instruments` changed — keeping only `instruments`' minutes (and, for the KR day, their
    /// opening-call answers), and drops the dates not asked. `Err` names what could not be read;
    /// what was read stays.
    pub fn refresh(
        &mut self,
        days: &[(MarketId, NaiveDate)],
        instruments: &BTreeSet<String>,
    ) -> Result<(), String> {
        if self.instruments != *instruments {
            self.buckets.clear();
            self.auction.clear();
            self.instruments.clone_from(instruments);
        }
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        self.buckets.retain(|(_, code, date, _), _| {
            days.iter().any(|(m, d)| m.code() == *code && d == date)
        });
        self.auction
            .retain(|(date, _), _| days.iter().any(|(m, d)| *m == MarketId::Kr && d == date));
        self.nxt_collected = root.join(NXT_DATASET).is_dir();
        let mut problems = Vec::new();
        let sets: Vec<(&'static str, MarketId, NaiveDate)> = days
            .iter()
            .flat_map(|(market, date)| {
                let nxt = (*market == MarketId::Kr).then_some((NXT_DATASET, *market, *date));
                std::iter::once((TAPE_EXT_DATASET, *market, *date)).chain(nxt)
            })
            .collect();
        for (dataset, market, date) in &sets {
            let (dataset, market, date) = (*dataset, *market, *date);
            let dir = root
                .join(dataset)
                .join(format!("market={}", market.code()))
                .join("tf=M1")
                .join(format!("date={date}"));
            for (name, current) in bucket_currents(&dir, &mut problems) {
                let key = (dataset, market.code(), date, name.clone());
                if current.is_some() && self.buckets.get(&key).map(|b| b.generation) == current {
                    continue;
                }
                let partition = format!("market={}/tf=M1/date={date}/{name}", market.code());
                match read_committed_bars_in(&root, dataset, &partition, MAX_BUCKET_ROWS) {
                    Ok(Some(committed)) => {
                        let mut minutes: BTreeMap<String, Vec<ExtendedMinute>> = BTreeMap::new();
                        for row in committed.rows {
                            if !instruments.contains(&row.instrument_id) {
                                continue;
                            }
                            let (Ok(low), Ok(close)) = (
                                Price::new(row.low, row.price_scale),
                                Price::new(row.close, row.price_scale),
                            ) else {
                                problems.push(format!(
                                    "{dataset}/{partition}: {} low {} / close {} at scale {}",
                                    row.instrument_id, row.low, row.close, row.price_scale
                                ));
                                continue;
                            };
                            minutes
                                .entry(row.instrument_id)
                                .or_default()
                                .push(ExtendedMinute {
                                    ts_ns: row.ts_ns,
                                    low,
                                    close,
                                    volume: row.volume,
                                    received_ns: row
                                        .ingested_at_ns
                                        .unwrap_or(committed.committed_at_ns),
                                    revision: row.revision,
                                });
                        }
                        for list in minutes.values_mut() {
                            list.sort_by_key(|m| (m.ts_ns, m.revision));
                        }
                        if !committed.quarantined.is_empty() {
                            problems.push(format!(
                                "{dataset}/{partition}: quarantined {}",
                                committed.quarantined.join(", ")
                            ));
                        }
                        self.buckets.insert(
                            key,
                            Bucket {
                                generation: committed.generation,
                                minutes,
                            },
                        );
                    }
                    Ok(None) => {}
                    Err(error) => problems.push(format!("{dataset}/{partition}: {error}")),
                }
            }
        }
        // The KR day's opening-call answers of the same instruments (module doc, "The open
        // estimate"), their failures apart.
        let mut auction_problems = Vec::new();
        for (_, date) in days.iter().filter(|(market, _)| *market == MarketId::Kr) {
            let date = *date;
            let dir = root
                .join(OPEN_AUCTION_DATASET)
                .join("market=KR")
                .join("tf=S1")
                .join(format!("date={date}"));
            for (name, current) in bucket_currents(&dir, &mut auction_problems) {
                let key = (date, name.clone());
                if current.is_some() && self.auction.get(&key).map(|b| b.generation) == current {
                    continue;
                }
                let partition = format!("market=KR/tf=S1/date={date}/{name}");
                match read_committed_open_auction(&root, &partition) {
                    Ok(Some(committed)) => {
                        let mut rows: BTreeMap<String, Vec<OpenAuctionRow>> = BTreeMap::new();
                        for row in committed.rows {
                            if instruments.contains(&row.instrument_id) {
                                rows.entry(row.instrument_id.clone()).or_default().push(row);
                            }
                        }
                        if !committed.quarantined.is_empty() {
                            auction_problems.push(format!(
                                "{OPEN_AUCTION_DATASET}/{partition}: quarantined {}",
                                committed.quarantined.join(", ")
                            ));
                        }
                        self.auction.insert(
                            key,
                            AuctionBucket {
                                generation: committed.generation,
                                rows,
                            },
                        );
                    }
                    Ok(None) => {}
                    Err(error) => {
                        auction_problems
                            .push(format!("{OPEN_AUCTION_DATASET}/{partition}: {error}"));
                    }
                }
            }
        }
        self.error = (!problems.is_empty()).then(|| problems.join("; "));
        self.auction_error = (!auction_problems.is_empty()).then(|| auction_problems.join("; "));
        match (&self.error, &self.auction_error) {
            (None, None) => Ok(()),
            (Some(error), None) | (None, Some(error)) => Err(error.clone()),
            (Some(minutes), Some(auction)) => Err(format!("{minutes}; {auction}")),
        }
    }

    /// The extended sessions of `instrument` open at `at_ns` (module doc): KR from 15:40 NXT's
    /// after-market and from 16:00 the KRX after-market beside it, KR before the open NXT's
    /// pre-market, US before the open the pre-market and after the close the after-market;
    /// `[None, None]` during a regular session.
    pub fn sessions(
        &self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> [Option<ExtendedSession>; 2] {
        let local = local_datetime(at_ns, market_tz(market));
        let date = local.date_naive();
        let minutes = local.hour() * 60 + local.minute();
        let at = |hour: u32, minute: u32| -> Option<i64> {
            market_tz(market)
                .from_local_datetime(&date.and_hms_opt(hour, minute, 0)?)
                .single()?
                .timestamp_nanos_opt()
        };
        // NXT's session from its open, on NXT's own minutes; not collected while the lake holds
        // none of them.
        let nxt = |kind: &'static str, hour: u32, minute: u32| -> Option<ExtendedSession> {
            if !self.nxt_collected {
                return Some(ExtendedSession {
                    session_kind: kind,
                    session_date: date,
                    tape: ExtendedTape::NotCollected,
                    generation: None,
                });
            }
            at(hour, minute)
                .map(|from| self.session(NXT_DATASET, market, instrument, kind, date, from))
        };
        let ext = |kind: &'static str, hour: u32, minute: u32| -> Option<ExtendedSession> {
            at(hour, minute)
                .map(|from| self.session(TAPE_EXT_DATASET, market, instrument, kind, date, from))
        };
        match market {
            MarketId::Kr if minutes >= 16 * 60 => [ext(KRX_AFTER, 16, 0), nxt(NXT_AFTER, 15, 40)],
            MarketId::Kr if minutes >= 15 * 60 + 40 => [nxt(NXT_AFTER, 15, 40), None],
            MarketId::Kr if minutes < 9 * 60 => [nxt(NXT_PRE, 8, 0), None],
            MarketId::Us if (4 * 60..9 * 60 + 30).contains(&minutes) => [ext(US_PRE, 4, 0), None],
            MarketId::Us if minutes >= 16 * 60 => [ext(US_AFTER, 16, 0), None],
            _ => [None, None],
        }
    }

    /// `instrument`'s estimate of its regular open at `at_ns` (module doc, "The open estimate"): KR
    /// the newest knowable KRX opening-call answer, the US the pre-market's last knowable traded
    /// minute — or why none, never a zero price.
    pub fn open_estimate(
        &self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> Result<OpenEstimate, OpenEstimateGap> {
        let unobserved = |error: &Option<String>| match error {
            Some(error) => OpenEstimateGap::Unreadable(error.clone()),
            None => OpenEstimateGap::NotObserved,
        };
        match market {
            MarketId::Kr => {
                let date = local_datetime(at_ns, market_tz(market)).date_naive();
                let newest = self
                    .auction
                    .iter()
                    .filter(|((day, _), _)| *day == date)
                    .filter_map(|(_, bucket)| bucket.rows.get(instrument))
                    .flatten()
                    .filter(|row| row.pit_available_at_ns <= at_ns)
                    .max_by_key(|row| (row.ts_ns, row.revision));
                let Some(row) = newest else {
                    // D10: before the call answers, NXT's pre-market past its floor; a session
                    // that traded under it is `BelowFloor`, not "nothing observed" (O-29).
                    return match self.nxt_pre(instrument, at_ns) {
                        Some(pre)
                            if pre.minutes >= self.nxt_floor.min_minutes
                                && pre.volume >= self.nxt_floor.min_volume =>
                        {
                            Ok(OpenEstimate {
                                price: pre.last.close,
                                volume: Some(pre.volume),
                                as_of_ns: pre.last.ts_ns + MINUTE_NS,
                                received_ns: pre.last.received_ns,
                                source: OpenEstimateSource::NxtPreMinute,
                            })
                        }
                        Some(pre) => Err(OpenEstimateGap::BelowFloor {
                            minutes: pre.minutes,
                            volume: pre.volume,
                        }),
                        None => Err(unobserved(&self.auction_error)),
                    };
                };
                let received_ns = row.ingested_at_ns;
                match (row.state, row.expected_price) {
                    (OpenAuctionState::Estimate, Some(price)) => Ok(OpenEstimate {
                        price: Price::new(price, market.price_scale()).map_err(|error| {
                            OpenEstimateGap::Unreadable(format!(
                                "{OPEN_AUCTION_DATASET}: {instrument} {price}: {error}"
                            ))
                        })?,
                        volume: row.expected_volume,
                        as_of_ns: row.ts_ns,
                        received_ns,
                        source: OpenEstimateSource::KrxExpected,
                    }),
                    (OpenAuctionState::Zero, _) => Err(OpenEstimateGap::Zero { received_ns }),
                    (OpenAuctionState::Absent, _) => Err(OpenEstimateGap::Absent { received_ns }),
                    (OpenAuctionState::NotNumeric | OpenAuctionState::Estimate, _) => {
                        Err(OpenEstimateGap::NotNumeric { received_ns })
                    }
                }
            }
            MarketId::Us => {
                let [pre, _] = self.sessions(market, instrument, at_ns);
                let Some(session) = pre.filter(|session| session.session_kind == US_PRE) else {
                    return Err(OpenEstimateGap::NotObserved);
                };
                let ExtendedTape::Minutes { start_ns, minutes } = &session.tape else {
                    return Err(unobserved(&self.error));
                };
                knowable_minutes(*start_ns, minutes, at_ns)
                    .into_values()
                    .rev()
                    .find(|minute| minute.volume > 0)
                    .map(|minute| OpenEstimate {
                        price: minute.close,
                        volume: Some(minute.volume),
                        as_of_ns: minute.ts_ns + MINUTE_NS,
                        received_ns: minute.received_ns,
                        source: OpenEstimateSource::UsPreMinute,
                    })
                    .ok_or_else(|| unobserved(&self.error))
            }
        }
    }

    /// The `kind` session of `instrument` on `date` from `start_ns`: the minutes `dataset` holds of
    /// it that day, the highest generation that held them; none while the last refresh failed is
    /// unreadable.
    fn session(
        &self,
        dataset: &'static str,
        market: MarketId,
        instrument: &str,
        kind: &'static str,
        date: NaiveDate,
        start_ns: i64,
    ) -> ExtendedSession {
        let mut minutes = Vec::new();
        let mut generation: Option<u64> = None;
        for ((set, code, day, _), bucket) in &self.buckets {
            if *set != dataset || *code != market.code() || *day != date {
                continue;
            }
            let Some(list) = bucket.minutes.get(instrument) else {
                continue;
            };
            generation = Some(generation.unwrap_or(0).max(bucket.generation));
            minutes.extend_from_slice(list);
        }
        let tape = if minutes.is_empty() && self.error.is_some() {
            ExtendedTape::Unreadable
        } else {
            ExtendedTape::Minutes { start_ns, minutes }
        };
        ExtendedSession {
            session_kind: kind,
            session_date: date,
            tape,
            generation,
        }
    }
}

/// The `bucket=` directories of a partition date `dir`, in name order (the problems a refresh names
/// read the same on every host), each with its `CURRENT` generation (`None` = not a number); a
/// bucket without `CURRENT` is skipped and a date the lake does not hold has none. Any other
/// failure is named in `problems`.
fn bucket_currents(dir: &Path, problems: &mut Vec<String>) -> Vec<(String, Option<u64>)> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(error) => {
            problems.push(format!("{}: {error}", dir.display()));
            return Vec::new();
        }
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("bucket="))
        .collect();
    names.sort();
    let mut currents = Vec::with_capacity(names.len());
    for name in names {
        match std::fs::read_to_string(dir.join(&name).join("CURRENT")) {
            Ok(text) => currents.push((name, text.trim().parse::<u64>().ok())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => problems.push(format!("{}/{name}/CURRENT: {error}", dir.display())),
        }
    }
    currents
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE_NS: i64 = 60_000_000_000;

    fn kst(hour: u32, minute: u32) -> i64 {
        market_tz(MarketId::Kr)
            .with_ymd_and_hms(2026, 10, 13, hour, minute, 0)
            .single()
            .and_then(|t| t.timestamp_nanos_opt())
            .expect("an instant")
    }

    fn empty(start_ns: i64) -> ExtendedTape {
        ExtendedTape::Minutes {
            start_ns,
            minutes: Vec::new(),
        }
    }

    /// The sessions open at an instant, and what an empty tape hands for each: KR after the close
    /// the KRX after-market (no minute yet, from 16:00) beside NXT's (not collected); KR before
    /// the open NXT's pre-market; nothing during the regular session; the US pre-market from
    /// 04:00 ET.
    #[test]
    fn an_empty_tape_hands_each_open_session_its_start_and_no_minute() {
        let book = ExtendedTapeBook::from_lake(None);
        let [krx, nxt] = book.sessions(MarketId::Kr, "005930", kst(16, 0));
        let krx = krx.expect("the KRX after-market");
        assert_eq!(
            (krx.session_kind, &krx.tape, krx.generation),
            (KRX_AFTER, &empty(kst(16, 0)), None)
        );
        assert_eq!(
            krx.session_date,
            NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date")
        );
        let nxt = nxt.expect("NXT's after-market");
        assert_eq!(
            (nxt.session_kind, nxt.tape),
            (NXT_AFTER, ExtendedTape::NotCollected)
        );
        // 15:45: the closing-price session is not read; NXT's after-market is open
        let [nxt_only, none] = book.sessions(MarketId::Kr, "005930", kst(15, 45));
        assert_eq!(nxt_only.map(|s| s.session_kind), Some(NXT_AFTER));
        assert!(none.is_none());
        let [pre, none] = book.sessions(MarketId::Kr, "005930", kst(8, 30));
        assert_eq!(pre.map(|s| s.session_kind), Some(NXT_PRE));
        assert!(none.is_none());
        assert_eq!(
            book.sessions(MarketId::Kr, "005930", kst(11, 0)),
            [None, None]
        );
        let et = |hour: u32| {
            market_tz(MarketId::Us)
                .with_ymd_and_hms(2026, 10, 13, hour, 0, 0)
                .single()
                .and_then(|t| t.timestamp_nanos_opt())
                .expect("an instant")
        };
        let [us, _] = book.sessions(MarketId::Us, "AAPL", et(5));
        assert_eq!(
            us.map(|s| (s.session_kind, s.tape)),
            Some((US_PRE, empty(et(4))))
        );
    }

    /// D7 (정민님 2026-10-14): once the lake holds NXT's minutes, NXT's sessions hand them (the
    /// feature layer reads the low from the session's start) while the KRX after-market beside
    /// it hands its own tape — none here; a session with no minute after a failed refresh is
    /// unreadable.
    #[test]
    fn nxt_sessions_hand_nxts_own_minutes_once_collected() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let minute = |hour: u32, at: u32, low: i64| ExtendedMinute {
            ts_ns: kst(hour, at),
            low: Price::new(low, 0).expect("a price"),
            close: Price::new(low, 0).expect("a price"),
            volume: 100,
            received_ns: kst(hour, at) + MINUTE_NS,
            revision: 0,
        };
        let held = vec![
            minute(8, 10, 10_050),
            minute(15, 41, 9_980),
            minute(15, 45, 9_900),
        ];
        let mut book = ExtendedTapeBook::from_lake(None);
        book.nxt_collected = true;
        book.buckets.insert(
            (NXT_DATASET, "KR", date, "bucket=00".to_owned()),
            Bucket {
                generation: 3,
                minutes: BTreeMap::from([("005930".to_owned(), held.clone())]),
            },
        );
        let [krx, nxt] = book.sessions(MarketId::Kr, "005930", kst(16, 1));
        let nxt = nxt.expect("NXT's after-market");
        assert_eq!(
            (nxt.session_kind, nxt.tape, nxt.generation),
            (
                NXT_AFTER,
                ExtendedTape::Minutes {
                    start_ns: kst(15, 40),
                    minutes: held.clone()
                },
                Some(3)
            )
        );
        assert_eq!(
            krx.map(|s| (s.session_kind, s.tape)),
            Some((KRX_AFTER, empty(kst(16, 0)))),
            "NXT's prints are not the KRX after-market's"
        );
        let [pre, _] = book.sessions(MarketId::Kr, "005930", kst(8, 30));
        assert_eq!(
            pre.map(|s| (s.session_kind, s.tape)),
            Some((
                NXT_PRE,
                ExtendedTape::Minutes {
                    start_ns: kst(8, 0),
                    minutes: held
                }
            ))
        );
        book.error = Some("bars_rest_ext: unreadable".to_owned());
        let [krx, _] = book.sessions(MarketId::Kr, "005930", kst(16, 1));
        assert_eq!(
            krx.map(|s| s.tape),
            Some(ExtendedTape::Unreadable),
            "no minute and a failed refresh: unreadable, never an empty session"
        );
    }

    fn auction_row(at: i64, price: &str, revision: u32) -> OpenAuctionRow {
        let (state, expected_price) = stock_stream::open_auction::estimate_of(Some(price));
        OpenAuctionRow {
            instrument_id: "005930".to_owned(),
            market: "KR".to_owned(),
            ts_ns: at,
            state,
            expected_price,
            expected_volume: Some(1_000),
            book_at_ns: None,
            antc_cnpr: Some(price.to_owned()),
            antc_vol: Some("1000".to_owned()),
            antc_cntg_vrss: None,
            antc_cntg_vrss_sign: None,
            antc_mkop_cls_code: None,
            stck_sdpr: None,
            aspr_acpt_hour: None,
            pit_available_at_ns: at,
            ingested_at_ns: at,
            source_id: "kis-rest".to_owned(),
            revision,
        }
    }

    /// FIX-1025 D5, KR: the estimate is the newest opening-call answer knowable at the instant (its
    /// highest revision), as of its receipt; a `0` answer is no estimate with its receipt, never a
    /// price; before any answer nothing is observed, and nothing after a failed refresh is
    /// unreadable.
    #[test]
    fn the_kr_open_estimate_is_the_newest_knowable_call_answer() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let mut book = ExtendedTapeBook::from_lake(None);
        assert_eq!(
            book.open_estimate(MarketId::Kr, "005930", kst(8, 55)),
            Err(OpenEstimateGap::NotObserved)
        );
        book.auction.insert(
            (date, "bucket=03".to_owned()),
            AuctionBucket {
                generation: 2,
                rows: BTreeMap::from([(
                    "005930".to_owned(),
                    vec![
                        auction_row(kst(8, 55) + 2_000_000_000, "71500", 0),
                        auction_row(kst(8, 56) + 2_000_000_000, "70900", 0),
                        auction_row(kst(8, 56) + 2_000_000_000, "70800", 1),
                        auction_row(kst(8, 57) + 2_000_000_000, "0", 0),
                    ],
                )]),
            },
        );
        let at = kst(8, 56) + 3_000_000_000;
        let estimate = book
            .open_estimate(MarketId::Kr, "005930", at)
            .expect("an estimate");
        assert_eq!(
            (
                estimate.price,
                estimate.volume,
                estimate.as_of_ns,
                estimate.source
            ),
            (
                Price::new(70_800, 0).expect("a price"),
                Some(1_000),
                kst(8, 56) + 2_000_000_000,
                OpenEstimateSource::KrxExpected
            )
        );
        assert!(estimate.fresh_at(at, 30_000_000_000));
        assert_eq!(
            book.open_estimate(MarketId::Kr, "005930", kst(8, 58)),
            Err(OpenEstimateGap::Zero {
                received_ns: kst(8, 57) + 2_000_000_000
            }),
            "the call stated no price: no estimate, never zero"
        );
        assert_eq!(
            book.open_estimate(MarketId::Kr, "000660", at),
            Err(OpenEstimateGap::NotObserved)
        );
        book.error = Some("bars_rest_ext: unreadable".to_owned());
        assert_eq!(
            book.open_estimate(MarketId::Kr, "000660", at),
            Err(OpenEstimateGap::NotObserved),
            "the minutes' failure is not the call's"
        );
        book.auction_error = Some("open_auction: unreadable".to_owned());
        assert_eq!(
            book.open_estimate(MarketId::Kr, "000660", at),
            Err(OpenEstimateGap::Unreadable(
                "open_auction: unreadable".to_owned()
            ))
        );
    }

    /// OVERHAUL-1103 D10: before the KRX call answers, the KR estimate is NXT's pre-market — its last
    /// knowable traded minute's close, as of the minute's end, with the session's shares — once
    /// the session traded the floor's minutes and shares (fewer: none, never a thin print); the
    /// call's first answer replaces it.
    #[test]
    fn the_kr_estimate_is_nxts_pre_market_until_the_call_answers() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let minute = |at: u32, close: i64, volume: i64| ExtendedMinute {
            ts_ns: kst(8, at),
            low: Price::new(close - 50, 0).expect("a price"),
            close: Price::new(close, 0).expect("a price"),
            volume,
            received_ns: kst(8, at) + MINUTE_NS + 2_000_000_000,
            revision: 0,
        };
        let mut book = ExtendedTapeBook::from_lake(None);
        book.nxt_collected = true;
        book.buckets.insert(
            (NXT_DATASET, "KR", date, "bucket=00".to_owned()),
            Bucket {
                generation: 2,
                minutes: BTreeMap::from([(
                    "005930".to_owned(),
                    vec![
                        minute(10, 70_500, 400),
                        minute(20, 70_300, 0),
                        minute(30, 70_200, 300),
                        minute(43, 69_800, 500),
                        minute(44, 69_700, 900),
                    ],
                )]),
            },
        );
        let at = kst(8, 45) + 5_000_000_000;
        let estimate = book
            .open_estimate(MarketId::Kr, "005930", at)
            .expect("NXT's pre-market");
        assert_eq!(
            (
                estimate.price,
                estimate.volume,
                estimate.as_of_ns,
                estimate.source
            ),
            (
                Price::new(69_700, 0).expect("a price"),
                Some(2_100),
                kst(8, 45),
                OpenEstimateSource::NxtPreMinute
            ),
            "the 08:44 minute, four traded minutes, 2 100 shares"
        );
        assert!(estimate.fresh_at(at, OPEN_ESTIMATE_MAX_AGE_NS));
        let pre = book.nxt_pre("005930", at).expect("traded");
        assert_eq!((pre.minutes, pre.volume), (4, 2_100));
        // Under the floor: two traded minutes, 700 shares at 08:35 — no estimate, and it says
        // what traded (O-29: not "nothing observed").
        assert_eq!(
            book.open_estimate(MarketId::Kr, "005930", kst(8, 35)),
            Err(OpenEstimateGap::BelowFloor {
                minutes: 2,
                volume: 700,
            })
        );
        // Before any traded minute: nothing observed.
        assert_eq!(
            book.open_estimate(MarketId::Kr, "005930", kst(8, 5)),
            Err(OpenEstimateGap::NotObserved)
        );
        book.set_nxt_floor(NxtFloor {
            min_minutes: 2,
            min_volume: 500,
        });
        assert_eq!(
            book.open_estimate(MarketId::Kr, "005930", kst(8, 35))
                .map(|estimate| estimate.price),
            Ok(Price::new(70_200, 0).expect("a price")),
            "a lower floor takes the 08:30 minute"
        );
        // The call's answer replaces NXT's.
        book.auction.insert(
            (date, "bucket=03".to_owned()),
            AuctionBucket {
                generation: 1,
                rows: BTreeMap::from([(
                    "005930".to_owned(),
                    vec![auction_row(kst(8, 55) + 2_000_000_000, "69500", 0)],
                )]),
            },
        );
        let estimate = book
            .open_estimate(MarketId::Kr, "005930", kst(8, 55) + 3_000_000_000)
            .expect("the call");
        assert_eq!(
            (estimate.price, estimate.source),
            (
                Price::new(69_500, 0).expect("a price"),
                OpenEstimateSource::KrxExpected
            )
        );
    }

    /// FIX-1025 D5, the US (the same depth as KR): the estimate is the pre-market's last knowable
    /// traded minute's close, as of the minute's end; a minute without volume or still running is
    /// not read; outside the pre-market there is none.
    #[test]
    fn the_us_open_estimate_is_the_pre_markets_last_traded_minute() {
        let et = |hour: u32, minute: u32| {
            market_tz(MarketId::Us)
                .with_ymd_and_hms(2026, 10, 13, hour, minute, 0)
                .single()
                .and_then(|t| t.timestamp_nanos_opt())
                .expect("an instant")
        };
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let minute = |at: i64, close: i64, volume: i64| ExtendedMinute {
            ts_ns: at,
            low: Price::new(close - 5, 4).expect("a price"),
            close: Price::new(close, 4).expect("a price"),
            volume,
            received_ns: at + MINUTE_NS + 1_000_000_000,
            revision: 0,
        };
        let mut book = ExtendedTapeBook::from_lake(None);
        book.buckets.insert(
            (TAPE_EXT_DATASET, "US", date, "bucket=00".to_owned()),
            Bucket {
                generation: 4,
                minutes: BTreeMap::from([(
                    "AAPL".to_owned(),
                    vec![
                        minute(et(9, 20), 2_301_000, 300),
                        minute(et(9, 23), 2_299_000, 120),
                        minute(et(9, 24), 2_298_000, 0),
                        minute(et(9, 25), 2_290_000, 50),
                    ],
                )]),
            },
        );
        let estimate = book
            .open_estimate(MarketId::Us, "AAPL", et(9, 25) + 30_000_000_000)
            .expect("an estimate");
        assert_eq!(
            (
                estimate.price,
                estimate.as_of_ns,
                estimate.volume,
                estimate.source
            ),
            (
                Price::new(2_299_000, 4).expect("a price"),
                et(9, 24),
                Some(120),
                OpenEstimateSource::UsPreMinute
            ),
            "09:24 traded nothing and 09:25 is still running: the 09:23 minute"
        );
        assert_eq!(
            book.open_estimate(MarketId::Us, "AAPL", et(10, 0)),
            Err(OpenEstimateGap::NotObserved),
            "the regular session has no pre-market estimate"
        );
        assert_eq!(
            book.open_estimate(MarketId::Us, "MSFT", et(9, 25)),
            Err(OpenEstimateGap::NotObserved)
        );
    }

    /// A new set of held instruments reads every bucket again: a bucket kept only the
    /// instruments it was read for.
    #[test]
    fn a_new_set_of_held_instruments_reads_every_bucket_again() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let mut book = ExtendedTapeBook::from_lake(None);
        let held = BTreeSet::from(["005930".to_owned()]);
        book.refresh(&[(MarketId::Kr, date)], &held)
            .expect("no lake, nothing to read");
        book.buckets.insert(
            (TAPE_EXT_DATASET, "KR", date, "bucket=00".to_owned()),
            Bucket {
                generation: 1,
                minutes: BTreeMap::new(),
            },
        );
        book.refresh(&[(MarketId::Kr, date)], &held)
            .expect("the same set");
        assert_eq!(book.buckets.len(), 1, "the same set keeps what was read");
        let more = BTreeSet::from(["000660".to_owned(), "005930".to_owned()]);
        book.refresh(&[(MarketId::Kr, date)], &more)
            .expect("a new set");
        assert!(
            book.buckets.is_empty(),
            "a new set reads every bucket again"
        );
    }
}
