//! How late the runner judges and enters (lead 46 2026-10-13, HOT proximity A-1 7 and
//! TRADING-PIPELINE §0-3 · §9-1 "지연 3시각"): two observation rows the desk and the weekly
//! report split an entry's delay by.
//!
//! | row | when | what |
//! |---|---|---|
//! | `JUDGE_LAG` ([`JudgeLag`]) | a deciding tick finds an open `OBSERVING` / `SCENARIO_READY` candidate whose newest completed `M1` ended more than one bar and [`JUDGE_LAG_GRACE_NS`] before the decision, inside its market's regular session — once per such bar | the lag, the bar it last had, and where its minute waits (`lane_cause`: the socket's or the tape's slot and age, a KR tape's no-trade minutes) |
//! | `ENTRY_LATENCY` ([`EntryLatency`]) | an entry plan the tick committed | the freshest intraday bar the decision could read (`M1`, `M5`, `M15`): its end, the instant it became knowable; the decision; the commit of the order intent — `bar end → available` is the feed's delay, `available → decided` the runner's, `decided → committed` the plan's and the commit's. The broker's submission is the driver's (`OrderRecord`), later |
//!
//! Neither decides anything: rows for the record (decision h). The decision tape's contract
//! (`golden_decision_tape.v2`) is untouched (lead 46).

use serde::Serialize;

/// A minute bar is due one bar after the last; past that by this much the candidate's
/// judgment is late (`[U]`: the tape polls every minute, two seconds after the boundary).
pub const JUDGE_LAG_GRACE_NS: i64 = 60 * 1_000_000_000;

/// One late judgment (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct JudgeLag {
    /// The candidate.
    pub candidate: String,
    /// Its instrument.
    pub instrument: String,
    /// Its strategy.
    pub strategy: String,
    /// The end of its newest completed `M1`, Unix ns; `None` = none today.
    pub last_bar_end_ns: Option<i64>,
    /// The decision instant, Unix ns.
    pub decided_ns: i64,
    /// `decided_ns` − the later of that end and the session's open, ms.
    pub lag_ms: i64,
    /// Where its minute waits (`lane_cause`), or why that was not read.
    pub cause: String,
}

/// One committed entry's three instants (module doc).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EntryLatency {
    /// The candidate (the plan's `CANDIDATE_TRANSITION`), or its intent id when the plan
    /// names none.
    pub candidate: String,
    /// The instrument.
    pub instrument: String,
    /// The timeframe of the freshest intraday bar held at the decision (`M1`/`M5`/`M15`);
    /// `None` = none held.
    pub fact_tf: Option<&'static str>,
    /// That bar's end, Unix ns.
    pub bar_end_ns: Option<i64>,
    /// The instant that bar became knowable, Unix ns.
    pub fact_available_ns: Option<i64>,
    /// The decision, Unix ns.
    pub decided_ns: i64,
    /// The commit of the order intent, Unix ns.
    pub committed_ns: i64,
}

impl EntryLatency {
    /// `bar end → available`, `available → decided`, `decided → committed`, ms (`None` where
    /// an end is not known).
    pub fn segments_ms(&self) -> (Option<i64>, Option<i64>, i64) {
        let ms = |ns: i64| ns / 1_000_000;
        (
            self.bar_end_ns
                .zip(self.fact_available_ns)
                .map(|(end, available)| ms(available - end)),
            self.fact_available_ns
                .map(|available| ms(self.decided_ns - available)),
            ms(self.committed_ns - self.decided_ns),
        )
    }

    /// The row's detail.
    pub fn detail(&self) -> String {
        let text = |value: Option<i64>| value.map_or_else(|| "-".to_owned(), |v| v.to_string());
        let (feed, runner, plan) = self.segments_ms();
        format!(
            "tf={} bar_end_ns={} available_ns={} decided_ns={} committed_ns={} \
             feed_ms={} runner_ms={} plan_ms={plan}",
            self.fact_tf.unwrap_or("NO_INTRADAY_BAR"),
            text(self.bar_end_ns),
            text(self.fact_available_ns),
            self.decided_ns,
            self.committed_ns,
            text(feed),
            text(runner),
        )
    }
}

/// The lag of a judgment at `at_ns` whose newest completed bar of width `width_ns` ended at
/// `last_end_ns`, inside a regular session `[open_ns, close_ns)` (module doc): `None` outside
/// the session, before its first bar is due, or within one bar and [`JUDGE_LAG_GRACE_NS`].
pub fn judge_lag_ns(
    at_ns: i64,
    last_end_ns: Option<i64>,
    (open_ns, close_ns): (i64, i64),
    width_ns: i64,
) -> Option<i64> {
    if at_ns >= close_ns || at_ns < open_ns + width_ns {
        return None;
    }
    let reference = last_end_ns.map_or(open_ns, |end| end.max(open_ns));
    let lag = at_ns - reference;
    (lag > width_ns + JUDGE_LAG_GRACE_NS).then_some(lag)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: i64 = 60 * 1_000_000_000;

    #[test]
    fn a_judgment_is_late_past_one_bar_and_the_grace() {
        let session = (0, 390 * MIN);
        assert_eq!(judge_lag_ns(10 * MIN, Some(9 * MIN), session, MIN), None);
        assert_eq!(judge_lag_ns(10 * MIN, Some(8 * MIN), session, MIN), None);
        assert_eq!(
            judge_lag_ns(10 * MIN, Some(7 * MIN), session, MIN),
            Some(3 * MIN)
        );
        // No bar today: from the open.
        assert_eq!(judge_lag_ns(5 * MIN, None, session, MIN), Some(5 * MIN));
        // Before the first bar is due, and after the close: not judged.
        assert_eq!(judge_lag_ns(MIN / 2, None, session, MIN), None);
        assert_eq!(judge_lag_ns(400 * MIN, None, session, MIN), None);
    }

    #[test]
    fn an_entry_states_its_three_segments() {
        let entry = EntryLatency {
            candidate: "c".to_owned(),
            instrument: "005930".to_owned(),
            fact_tf: Some("M1"),
            bar_end_ns: Some(10 * MIN),
            fact_available_ns: Some(10 * MIN + 3_000_000_000),
            decided_ns: 10 * MIN + 5_000_000_000,
            committed_ns: 10 * MIN + 5_250_000_000,
        };
        assert_eq!(entry.segments_ms(), (Some(3_000), Some(2_000), 250));
        assert!(
            entry
                .detail()
                .ends_with("feed_ms=3000 runner_ms=2000 plan_ms=250")
        );
    }
}
