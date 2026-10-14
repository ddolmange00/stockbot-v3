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

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{NaiveDate, TimeZone, Timelike};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::Price;
use stock_features::{ExtendedMinute, ExtendedTape};
use stock_stream::pipeline::read_committed_bars_in;
use stock_stream::tape::TAPE_EXT_DATASET;

/// NXT's extended-session minutes (`stock_lake::schema::BARS_NXT_DATASET`, registered by 84 in
/// 064e5b941): `bars_rest_ext`'s layout and schema, KR only.
pub const NXT_DATASET: &str = "bars_nxt";

/// Rows one bucket generation may hold before it is refused unread (`[U]`, an extended day of a
/// bucket is a few thousand minutes).
const MAX_BUCKET_ROWS: u64 = 2_000_000;

/// One minute, ns: a minute row is stamped with its start.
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

/// The extended-session tape of the instruments asked (module doc).
#[derive(Default)]
pub struct ExtendedTapeBook {
    root: Option<PathBuf>,
    /// The instruments the buckets were read for.
    instruments: BTreeSet<String>,
    /// `(dataset, market code, date, bucket dir)` → what was read of it.
    buckets: BTreeMap<(&'static str, &'static str, NaiveDate, String), Bucket>,
    /// The lake held [`NXT_DATASET`] at the last refresh.
    nxt_collected: bool,
    /// The last refresh's failure, `None` once one succeeds.
    error: Option<String>,
}

impl ExtendedTapeBook {
    /// The tape the canonical lake `root` holds; nothing read until [`ExtendedTapeBook::refresh`].
    pub fn from_lake(root: Option<PathBuf>) -> ExtendedTapeBook {
        ExtendedTapeBook {
            root,
            instruments: BTreeSet::new(),
            buckets: BTreeMap::new(),
            nxt_collected: false,
            error: None,
        }
    }

    /// The last refresh's failure.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Reads again the buckets of `days` (market, local date) whose `CURRENT` moved — every one
    /// when `instruments` changed — keeping only `instruments`' minutes, and drops the dates not
    /// asked. `Err` names what could not be read; what was read stays.
    pub fn refresh(
        &mut self,
        days: &[(MarketId, NaiveDate)],
        instruments: &BTreeSet<String>,
    ) -> Result<(), String> {
        if self.instruments != *instruments {
            self.buckets.clear();
            self.instruments.clone_from(instruments);
        }
        let Some(root) = self.root.clone() else {
            return Ok(());
        };
        self.buckets.retain(|(_, code, date, _), _| {
            days.iter().any(|(m, d)| m.code() == *code && d == date)
        });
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
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    problems.push(format!("{}: {error}", dir.display()));
                    continue;
                }
            };
            // Name order: the problems a refresh names read the same on every host.
            let mut names: Vec<String> = entries
                .flatten()
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("bucket="))
                .collect();
            names.sort();
            for name in names {
                let current = match std::fs::read_to_string(dir.join(&name).join("CURRENT")) {
                    Ok(text) => text.trim().parse::<u64>().ok(),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(error) => {
                        problems.push(format!("{}/{name}/CURRENT: {error}", dir.display()));
                        continue;
                    }
                };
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
                            let Ok(low) = Price::new(row.low, row.price_scale) else {
                                problems.push(format!(
                                    "{dataset}/{partition}: {} low {} at scale {}",
                                    row.instrument_id, row.low, row.price_scale
                                ));
                                continue;
                            };
                            minutes
                                .entry(row.instrument_id)
                                .or_default()
                                .push(ExtendedMinute {
                                    ts_ns: row.ts_ns,
                                    low,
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
        self.error = (!problems.is_empty()).then(|| problems.join("; "));
        match &self.error {
            Some(error) => Err(error.clone()),
            None => Ok(()),
        }
    }

    /// The end of `instrument`'s newest `bars_rest_ext` minute of `market`'s session `date`
    /// received by `now_ns`: the M1 receipt's extended side (`rest_coverage.rs` — a bar of the
    /// lane proves every minute before it received; NXT's tape is another venue's, not the lane).
    pub fn newest_minute_end(
        &self,
        market: MarketId,
        date: NaiveDate,
        instrument: &str,
        now_ns: i64,
    ) -> Option<i64> {
        self.buckets
            .iter()
            .filter(|((dataset, code, day, _), _)| {
                *dataset == TAPE_EXT_DATASET && *code == market.code() && *day == date
            })
            .filter_map(|(_, bucket)| bucket.minutes.get(instrument))
            .flatten()
            .filter(|minute| minute.received_ns <= now_ns)
            .map(|minute| minute.ts_ns + MINUTE_NS)
            .max()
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

#[cfg(test)]
mod tests {
    use super::*;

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
