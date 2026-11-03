//! The entry ATR of a lot whose entry froze none (OVERHAUL-1103 item 1).
//!
//! A lot freezes the daily ATR(14) its view carried at the entry decision
//! (`manage::entry_atr`, `ManageRuntime::open_entry`). Two openings froze none: the paper adoption
//! tool (`paper_adopt.rs`, 2026-10-21 — `068270`, a person's order adopted as a `HUMAN_MANUAL`
//! lot) and an entry whose view carried no actionable ATR. Such a lot's extended machine holds
//! every NXT / after-hours observation `EXT_ATR_UNKNOWN` (row `e1`, before the breach rows: the
//! session's breach is never judged — 068270 held so 35 times on 11-02 and 33 on 11-03), and its
//! take-profit window, focus band and stop-raise room read nothing.
//!
//! Once a process, at the first tick that holds the lot, the runner computes what the entry would
//! have frozen: `wilder_atr(D1, 14)` — `FEATURE.atr_14`'s own function (`derive.rs`) — over the
//! daily lane the daily facts read (the stored lane on its price basis from its last cut,
//! `derive::daily_lane`), cut to the sessions before the lot's entry date: nothing of the entry
//! session or after is read. Management freezes it on the stop's scale and records it
//! (`ManageRuntime::fill_entry_atr`, `PM_ENTRY_ATR_FILLED`). Too few sessions before the entry, no
//! lane, a lane the store cannot hand out: nothing is frozen and the tick line says why
//! (`TickReport::entry_atr_unfilled`, `SHADOW_RUNNER_TICK` `entry_atr_unfilled`) — never a guessed
//! or zero ATR; the lot keeps holding `EXT_ATR_UNKNOWN`. A restart tries again.

use chrono::NaiveDate;
use stock_data::bar::Bar;
use stock_data::indicators::wilder_atr;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_domain::time::Pit4;

use super::super::derive::{ATR_PERIOD, daily_lane, fixed_from_stat};
use super::{Gathered, Result, Runner, TickReport, local_date};

/// What the sessions before `entry_date` of `lane` give as the entry ATR: the ATR and the last
/// session it read, or why none (module doc).
pub(super) fn atr_before(
    market: MarketId,
    lane: &[Bar],
    entry_date: NaiveDate,
) -> std::result::Result<(Fixed, NaiveDate), String> {
    let end = lane.partition_point(|bar| local_date(market, bar.ts_ns()) < entry_date);
    let before = &lane[..end];
    let Some(last) = before.last() else {
        return Err(format!("no daily bar before the entry date {entry_date}"));
    };
    let through = local_date(market, last.ts_ns());
    match wilder_atr(before, ATR_PERIOD) {
        Ok(Some(atr)) => fixed_from_stat(atr.stat())
            .map(|atr| (atr, through))
            .map_err(|error| format!("the ATR through {through} is no number: {error}")),
        Ok(None) => Err(format!(
            "{} daily bars before the entry date {entry_date}, the ATR reads {}",
            before.len(),
            ATR_PERIOD + 1
        )),
        Err(error) => Err(format!("the daily lane through {through}: {error}")),
    }
}

impl Runner {
    /// Freezes the entry ATR of each held lot whose entry froze none, once a process (module
    /// doc): before management judges the tick, so the tick's extended observation reads it.
    pub(super) fn fill_entry_atrs(
        &mut self,
        at: Pit4,
        gathered: &mut Gathered,
        report: &mut TickReport,
    ) -> Result<()> {
        let now_ns = at.decision_at_ns();
        let due: Vec<_> = self
            .manage
            .lots_without_entry_atr()
            .into_iter()
            .filter(|(position_id, ..)| !self.entry_atr_tried.contains(position_id))
            .collect();
        for (position_id, market, instrument, entry_date) in due {
            self.entry_atr_tried.insert(position_id.clone());
            let calendar = self.composition.boot.calendar(market);
            let computed = match daily_lane(
                &self.bars,
                self.grades.price_basis(),
                &instrument,
                market,
                calendar,
                now_ns,
            ) {
                Ok(Some(lane)) => atr_before(market, &lane.bars, entry_date),
                Ok(None) => Err("no completed daily bar held".to_owned()),
                Err(error) => Err(format!("the daily lane: {error}")),
            };
            let why = match computed {
                Ok((atr, through)) => {
                    let mut seq = self.seq;
                    match self
                        .manage
                        .fill_entry_atr(&position_id, atr, through, &mut seq, at)
                    {
                        Ok((batch, why)) => {
                            self.seq = seq;
                            self.absorb(batch, at, gathered, report);
                            why
                        }
                        Err(error) => Some(error.to_string()),
                    }
                }
                Err(why) => Some(why),
            };
            if let Some(why) = why {
                report.entry_atr_unfilled.push(format!(
                    "{position_id} ({instrument}, entry {entry_date}): {why}"
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use chrono::{FixedOffset, NaiveDate, TimeZone};
    use stock_data::bar::Bar;
    use stock_domain::market::MarketId;
    use stock_domain::numeric::Price;

    use super::atr_before;

    /// A KR daily bar of `date` (09:00 KST open) with a range of `range` around 1,000.
    fn bar(date: NaiveDate, range: i64) -> Bar {
        let ts = FixedOffset::east_opt(9 * 3_600)
            .expect("KST")
            .from_local_datetime(&date.and_hms_opt(9, 0, 0).expect("time"))
            .single()
            .expect("instant")
            .timestamp_nanos_opt()
            .expect("ns");
        let price = |raw: i64| Price::new(raw, 0).expect("price");
        Bar::new(
            ts,
            price(1_000),
            price(1_000 + range),
            price(1_000 - range),
            price(1_000),
            100,
        )
        .expect("bar")
    }

    fn lane(days: u32) -> Vec<Bar> {
        (1..=days)
            .map(|day| {
                let date = NaiveDate::from_ymd_opt(2026, 10, 1).expect("date")
                    + chrono::Days::new(u64::from(day));
                // The entry session and after range far wider: never read.
                bar(date, if day >= 20 { 400 } else { 10 })
            })
            .collect()
    }

    #[test]
    fn the_entry_atr_reads_only_the_sessions_before_the_entry_date() {
        let entry = NaiveDate::from_ymd_opt(2026, 10, 21).expect("date");
        let (atr, through) = atr_before(MarketId::Kr, &lane(30), entry).expect("an ATR");
        assert_eq!(
            through,
            NaiveDate::from_ymd_opt(2026, 10, 20).expect("date")
        );
        // Every true range before the entry is 20 (high − low): the Wilder ATR is 20.
        assert_eq!(atr.raw(), 20 * 10_i64.pow(u32::from(atr.scale())));
    }

    #[test]
    fn too_few_sessions_before_the_entry_freeze_nothing() {
        let entry = NaiveDate::from_ymd_opt(2026, 10, 12).expect("date");
        let why = atr_before(MarketId::Kr, &lane(30), entry).expect_err("short");
        assert!(why.contains("10 daily bars"), "{why}");
        let first = NaiveDate::from_ymd_opt(2026, 9, 1).expect("date");
        let why = atr_before(MarketId::Kr, &lane(30), first).expect_err("none");
        assert!(why.contains("no daily bar"), "{why}");
    }
}
