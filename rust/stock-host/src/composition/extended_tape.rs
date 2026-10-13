//! The extended-session minutes of held instruments (SB-67, 정민님 결정 ⑦ 2026-10-13 17:0x: no new
//! entry in an extended session, but stops and profit protection hold there, breached below the
//! regular stop − 0.3 D1-ATR `[U]`; af data side, b6 judges `AFTER_H_BREACH` in `manage.rs`).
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
//! yet is no row — no data, never a price). Every bucket of the dates asked is read,
//! again only when its `CURRENT` moved; of each minute the highest revision, and only a row
//! received by the instant asked (`ingested_at_ns`, else the generation's commit) and whose minute
//! had ended then.
//!
//! # One observation ([`ExtendedObservation`])
//!
//! Per instrument and extended session, as of `at_ns`: the session's kind and local trading date,
//! the **cumulative** low since the session's start (`ext_low`) and the start of the minute that
//! set it (`ext_low_ns`) — so `ext_low < H − 0.3·ATR` first true is the first breach — the last
//! close, the volume and the minutes read, and the bucket generation read. A session the data
//! cannot speak for is an observation without values and with `ext_cause`: `NXT_NOT_COLLECTED`
//! (NXT's sessions while the lake holds no `bars_nxt` at all), `EXT_NO_PRINTS_YET` (open, no
//! minute yet), `EXT_TAPE_NOT_READ` (the lake could not be read). Plain `Copy` data: the runner hands it to `manage` (pure, no I/O) beside
//! the instrument's gates.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use chrono::{NaiveDate, TimeZone, Timelike};
use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_stream::pipeline::read_committed_bars_in;
use stock_stream::tape::TAPE_EXT_DATASET;

/// NXT's extended-session minutes (`stock_lake::schema::BARS_NXT_DATASET`, registered by 84 in
/// 064e5b941): `bars_rest_ext`'s layout and schema, KR only.
pub const NXT_DATASET: &str = "bars_nxt";

/// Rows one bucket generation may hold before it is refused unread (`[U]`, an extended day of a
/// bucket is a few thousand minutes).
const MAX_BUCKET_ROWS: u64 = 2_000_000;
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
/// `ext_cause`: the lake holds no NXT minutes at all ([`NXT_DATASET`] absent).
pub const NXT_NOT_COLLECTED: &str = "NXT_NOT_COLLECTED";
/// `ext_cause`: the session is open and no minute of it was received yet.
pub const EXT_NO_PRINTS_YET: &str = "EXT_NO_PRINTS_YET";
/// `ext_cause`: the tape could not be read (the book's error says why).
pub const EXT_TAPE_NOT_READ: &str = "EXT_TAPE_NOT_READ";

/// One extended session of one instrument as of an instant (module doc).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtendedObservation {
    /// [`KRX_AFTER`], [`NXT_PRE`], [`NXT_AFTER`], [`US_PRE`] or [`US_AFTER`].
    pub session_kind: &'static str,
    /// The local trading date the session belongs to.
    pub session_date: NaiveDate,
    /// The cumulative low since the session's start; `None` without a minute.
    pub ext_low: Option<Price>,
    /// The start of the minute that set `ext_low`.
    pub ext_low_ns: Option<i64>,
    /// The last minute's close.
    pub ext_last: Option<Price>,
    /// The session's volume so far.
    pub ext_volume: i64,
    /// Minutes read.
    pub ext_minutes: u32,
    /// The highest bucket generation read (`bars_rest_ext`, NXT's `bars_nxt`).
    pub ext_generation: Option<u64>,
    /// Why there is no value ([`NXT_NOT_COLLECTED`], [`EXT_NO_PRINTS_YET`], [`EXT_TAPE_NOT_READ`]).
    pub ext_cause: Option<&'static str>,
}

#[derive(Clone, Copy, Debug)]
struct ExtMinute {
    ts_ns: i64,
    low: i64,
    close: i64,
    volume: i64,
    scale: u8,
    received_ns: i64,
    revision: u32,
}

struct Bucket {
    generation: u64,
    /// Instrument → its minutes.
    minutes: BTreeMap<String, Vec<ExtMinute>>,
}

/// The extended-session tape of the instruments asked (module doc).
#[derive(Default)]
pub struct ExtendedTapeBook {
    root: Option<PathBuf>,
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
            buckets: BTreeMap::new(),
            nxt_collected: false,
            error: None,
        }
    }

    /// The last refresh's failure.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Reads again the buckets of `days` (market, local date) whose `CURRENT` moved, keeping only
    /// `instruments`' minutes, and drops the dates not asked. `Err` names what could not be read;
    /// what was read stays.
    pub fn refresh(
        &mut self,
        days: &[(MarketId, NaiveDate)],
        instruments: &BTreeSet<String>,
    ) -> Result<(), String> {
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
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !name.starts_with("bucket=") || !entry.path().join("CURRENT").exists() {
                    continue;
                }
                let partition = format!("market={}/tf=M1/date={date}/{name}", market.code());
                let current = std::fs::read_to_string(entry.path().join("CURRENT"))
                    .ok()
                    .and_then(|text| text.trim().parse::<u64>().ok());
                let key = (dataset, market.code(), date, name.clone());
                if current.is_some() && self.buckets.get(&key).map(|b| b.generation) == current {
                    continue;
                }
                match read_committed_bars_in(&root, dataset, &partition, MAX_BUCKET_ROWS) {
                    Ok(Some(committed)) => {
                        let mut minutes: BTreeMap<String, Vec<ExtMinute>> = BTreeMap::new();
                        for row in committed.rows {
                            if !instruments.contains(&row.instrument_id) {
                                continue;
                            }
                            minutes
                                .entry(row.instrument_id)
                                .or_default()
                                .push(ExtMinute {
                                    ts_ns: row.ts_ns,
                                    low: row.low,
                                    close: row.close,
                                    volume: row.volume,
                                    scale: row.price_scale,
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

    /// The extended sessions of `instrument` open at `at_ns` (module doc): KR from 15:30 NXT's
    /// after-market and from 16:00 the KRX after-market beside it, KR before the open NXT's
    /// pre-market, US before the open the pre-market and after the close the after-market;
    /// `[None, None]` during a regular session.
    pub fn observe(
        &self,
        market: MarketId,
        instrument: &str,
        at_ns: i64,
    ) -> [Option<ExtendedObservation>; 2] {
        let local = local_datetime(at_ns, market_tz(market));
        let date = local.date_naive();
        let minutes = local.hour() * 60 + local.minute();
        let at = |hour: u32, minute: u32| -> Option<i64> {
            market_tz(market)
                .from_local_datetime(&date.and_hms_opt(hour, minute, 0)?)
                .single()?
                .timestamp_nanos_opt()
        };
        let cause_only = |kind: &'static str, cause: &'static str| ExtendedObservation {
            session_kind: kind,
            session_date: date,
            ext_low: None,
            ext_low_ns: None,
            ext_last: None,
            ext_volume: 0,
            ext_minutes: 0,
            ext_generation: None,
            ext_cause: Some(cause),
        };
        // NXT's session from its open, on NXT's own minutes; not collected while the lake holds
        // none of them. A minute not received yet is no data (EXT_NO_PRINTS_YET), never a price.
        let nxt = |kind: &'static str, hour: u32, minute: u32| -> Option<ExtendedObservation> {
            if !self.nxt_collected {
                return Some(cause_only(kind, NXT_NOT_COLLECTED));
            }
            at(hour, minute)
                .map(|from| self.read(NXT_DATASET, market, instrument, kind, date, from, at_ns))
        };
        match market {
            MarketId::Kr if minutes >= 16 * 60 => [
                at(16, 0).map(|from| {
                    self.read(
                        TAPE_EXT_DATASET,
                        market,
                        instrument,
                        KRX_AFTER,
                        date,
                        from,
                        at_ns,
                    )
                }),
                nxt(NXT_AFTER, 15, 40),
            ],
            MarketId::Kr if minutes >= 15 * 60 + 40 => [nxt(NXT_AFTER, 15, 40), None],
            MarketId::Kr if minutes < 9 * 60 => [nxt(NXT_PRE, 8, 0), None],
            MarketId::Us if (4 * 60..9 * 60 + 30).contains(&minutes) => [
                at(4, 0).map(|from| {
                    self.read(
                        TAPE_EXT_DATASET,
                        market,
                        instrument,
                        US_PRE,
                        date,
                        from,
                        at_ns,
                    )
                }),
                None,
            ],
            MarketId::Us if minutes >= 16 * 60 => [
                at(16, 0).map(|from| {
                    self.read(
                        TAPE_EXT_DATASET,
                        market,
                        instrument,
                        US_AFTER,
                        date,
                        from,
                        at_ns,
                    )
                }),
                None,
            ],
            _ => [None, None],
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn read(
        &self,
        dataset: &'static str,
        market: MarketId,
        instrument: &str,
        kind: &'static str,
        date: NaiveDate,
        from_ns: i64,
        at_ns: i64,
    ) -> ExtendedObservation {
        let mut out = ExtendedObservation {
            session_kind: kind,
            session_date: date,
            ext_low: None,
            ext_low_ns: None,
            ext_last: None,
            ext_volume: 0,
            ext_minutes: 0,
            ext_generation: None,
            ext_cause: None,
        };
        // The highest revision of each minute received by `at_ns`, the minute ended by then.
        let mut best: BTreeMap<i64, ExtMinute> = BTreeMap::new();
        for ((set, code, day, _), bucket) in &self.buckets {
            if *set != dataset || *code != market.code() || *day != date {
                continue;
            }
            let Some(list) = bucket.minutes.get(instrument) else {
                continue;
            };
            out.ext_generation = Some(out.ext_generation.unwrap_or(0).max(bucket.generation));
            for m in list {
                if m.ts_ns < from_ns
                    || m.ts_ns.saturating_add(MINUTE_NS) > at_ns
                    || m.received_ns > at_ns
                {
                    continue;
                }
                if best
                    .get(&m.ts_ns)
                    .is_none_or(|kept| kept.revision < m.revision)
                {
                    best.insert(m.ts_ns, *m);
                }
            }
        }
        let mut low: Option<(i64, i64, u8)> = None;
        for m in best.values().filter(|m| m.volume > 0) {
            if low.is_none_or(|(l, ..)| m.low < l) {
                low = Some((m.low, m.ts_ns, m.scale));
            }
            out.ext_volume = out.ext_volume.saturating_add(m.volume);
            out.ext_minutes += 1;
            out.ext_last = Fixed::new(m.close, m.scale).ok();
        }
        match low {
            Some((raw, ts, scale)) => {
                out.ext_low = Fixed::new(raw, scale).ok();
                out.ext_low_ns = Some(ts);
            }
            None => {
                out.ext_cause = Some(if self.error.is_some() {
                    EXT_TAPE_NOT_READ
                } else {
                    EXT_NO_PRINTS_YET
                });
            }
        }
        out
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

    /// The sessions open at an instant, and what an empty tape says of each: KR after the close the
    /// KRX after-market (no minute yet) beside NXT's (not collected); KR before the open NXT's
    /// pre-market; nothing during the regular session; the US pre-market at 05:00 ET.
    #[test]
    fn an_empty_tape_names_why_each_open_session_has_no_value() {
        let book = ExtendedTapeBook::from_lake(None);
        let [krx, nxt] = book.observe(MarketId::Kr, "005930", kst(16, 0));
        let krx = krx.expect("the KRX after-market");
        assert_eq!(
            (
                krx.session_kind,
                krx.ext_cause,
                krx.ext_low,
                krx.ext_minutes
            ),
            (KRX_AFTER, Some(EXT_NO_PRINTS_YET), None, 0)
        );
        assert_eq!(
            krx.session_date,
            NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date")
        );
        let nxt = nxt.expect("NXT's after-market");
        assert_eq!(
            (nxt.session_kind, nxt.ext_cause),
            (NXT_AFTER, Some(NXT_NOT_COLLECTED))
        );
        // 15:45: the closing-price session is not read; NXT's after-market is open
        let [nxt_only, none] = book.observe(MarketId::Kr, "005930", kst(15, 45));
        assert_eq!(nxt_only.map(|o| o.session_kind), Some(NXT_AFTER));
        assert!(none.is_none());
        let [pre, none] = book.observe(MarketId::Kr, "005930", kst(8, 30));
        assert_eq!(pre.map(|o| o.session_kind), Some(NXT_PRE));
        assert!(none.is_none());
        assert_eq!(
            book.observe(MarketId::Kr, "005930", kst(11, 0)),
            [None, None]
        );
        let et = market_tz(MarketId::Us)
            .with_ymd_and_hms(2026, 10, 13, 5, 0, 0)
            .single()
            .and_then(|t| t.timestamp_nanos_opt())
            .expect("an instant");
        let [us, _] = book.observe(MarketId::Us, "AAPL", et);
        assert_eq!(
            us.map(|o| (o.session_kind, o.ext_cause)),
            Some((US_PRE, Some(EXT_NO_PRINTS_YET)))
        );
    }

    /// D7 (정민님 2026-10-14): once the lake holds NXT's minutes, NXT's after-market is read
    /// from them alone — its cumulative low since 15:40, the minute that set it, a minute not
    /// ended yet left out — while the KRX after-market beside it reads its own tape; NXT's
    /// pre-market from 08:00.
    #[test]
    fn nxt_sessions_read_nxts_own_minutes_once_collected() {
        let date = NaiveDate::from_ymd_opt(2026, 10, 13).expect("a date");
        let minute = |hour: u32, at: u32, low: i64, close: i64| ExtMinute {
            ts_ns: kst(hour, at),
            low,
            close,
            volume: 100,
            scale: 0,
            received_ns: kst(hour, at) + MINUTE_NS,
            revision: 0,
        };
        let mut book = ExtendedTapeBook::from_lake(None);
        book.nxt_collected = true;
        book.buckets.insert(
            (NXT_DATASET, "KR", date, "bucket=00".to_owned()),
            Bucket {
                generation: 3,
                minutes: BTreeMap::from([(
                    "005930".to_owned(),
                    vec![
                        minute(8, 10, 10_050, 10_060),
                        minute(15, 41, 9_980, 9_990),
                        minute(15, 45, 9_900, 9_950),
                        minute(16, 30, 9_970, 9_975),
                        minute(16, 31, 9_800, 9_810),
                    ],
                )]),
            },
        );
        let [krx, nxt] = book.observe(MarketId::Kr, "005930", kst(16, 31) + 30_000_000_000);
        let nxt = nxt.expect("NXT's after-market");
        assert_eq!(
            (
                nxt.session_kind,
                nxt.ext_cause,
                nxt.ext_low.map(|low| low.raw()),
                nxt.ext_low_ns,
                nxt.ext_minutes,
                nxt.ext_generation
            ),
            (NXT_AFTER, None, Some(9_900), Some(kst(15, 45)), 3, Some(3)),
            "16:31 has not ended: the low is 15:45's"
        );
        assert_eq!(
            krx.map(|o| (o.session_kind, o.ext_cause)),
            Some((KRX_AFTER, Some(EXT_NO_PRINTS_YET))),
            "NXT's prints are not the KRX after-market's"
        );
        let [pre, _] = book.observe(MarketId::Kr, "005930", kst(8, 30));
        let pre = pre.expect("NXT's pre-market");
        assert_eq!(
            (pre.session_kind, pre.ext_low.map(|low| low.raw())),
            (NXT_PRE, Some(10_050))
        );
    }
}
