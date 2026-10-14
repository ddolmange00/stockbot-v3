//! Validated roll-up memory. Engine state itself is never deserialized.
use stock_data::calendar::SessionState;

use super::*;

/// A [`BarLanes`] set's roll-up memory: its declared timeframes and policy, and each lane's
/// forming and correctable intervals.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BarLanesCheckpoint {
    declared: Vec<Timeframe>,
    policy: Vec<String>,
    minute: LaneCheckpoint,
    wider: Vec<LaneCheckpoint>,
    daily: Option<LaneCheckpoint>,
    weekly: Option<LaneCheckpoint>,
}

/// A [`WeeklyLane`]'s roll-up memory.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeeklyCheckpoint {
    lane: LaneCheckpoint,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LaneCheckpoint {
    source: Timeframe,
    target: Timeframe,
    forming: Option<IntervalCheckpoint>,
    finalized: Vec<IntervalCheckpoint>,
    horizon: Option<(i64, BarProvenance)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IntervalCheckpoint {
    start_ns: i64,
    end_ns: i64,
    cut_ns: Option<i64>,
    // A sequence, not a JSON map whose repeated keys silently replace proof.
    members: Vec<HeldBar>,
    witness: Option<BarProvenance>,
    emitted: Option<HeldBar>,
}

fn invalid(reason: &str) -> BarRejected {
    BarRejected::Malformed(format!("roll-up checkpoint: {reason}"))
}

/// The session states `policy` admits, by code — the policy's identity in a checkpoint.
pub fn policy_key(policy: SessionPolicy) -> Vec<String> {
    SessionState::ALL
        .into_iter()
        .filter(|state| policy.admits(*state))
        .map(|state| state.code().to_string())
        .collect()
}

fn provenance(row: BarProvenance, capture: i64) -> Result<(), BarRejected> {
    if row.occurred_at_ns < 0
        || row.occurred_at_ns > row.available_at_ns
        || row.available_at_ns > row.ingested_at_ns
        || row.ingested_at_ns > capture
        || !matches!(row.quality, Quality::Healthy | Quality::Degraded)
    {
        return Err(invalid("invalid provenance or future receipt"));
    }
    Ok(())
}

fn session_close(close: i64, calendar: &dyn MarketCalendar) -> Result<bool, BarRejected> {
    let date = local_datetime(close, market_tz(calendar.market())).date_naive();
    Ok(session_interval(Timeframe::D1, calendar, date)
        .map_err(kernel_refusal)?
        .is_some_and(|day| day.end_ns == close))
}

fn member(
    held: HeldBar,
    source: Timeframe,
    policy: SessionPolicy,
    calendar: &dyn MarketCalendar,
    capture: i64,
) -> Result<(), BarRejected> {
    provenance(held.provenance, capture)?;
    let start = held.bar.ts_ns();
    if start < 0 || start >= held.provenance.occurred_at_ns {
        return Err(invalid("invalid member start"));
    }
    let end = if let Some(width) = interval_ns(source) {
        start
            .checked_add(width)
            .ok_or_else(|| invalid("member end overflows"))?
    } else {
        let date = local_datetime(start, market_tz(calendar.market())).date_naive();
        let interval = session_interval(source, calendar, date)
            .map_err(kernel_refusal)?
            .ok_or_else(|| invalid("member has no calendar interval"))?;
        if interval.start_ns != start {
            return Err(invalid("member differs from calendar start"));
        }
        interval.end_ns
    };
    if held.provenance.session_truncated {
        if interval_ns(source).is_none()
            || held.provenance.occurred_at_ns >= end
            || !session_close(held.provenance.occurred_at_ns, calendar)?
            || admits_between(policy, calendar, held.provenance.occurred_at_ns, end)?
        {
            return Err(invalid("member has no valid session cut"));
        }
    } else if held.provenance.occurred_at_ns != end {
        return Err(invalid("member differs from its completion"));
    }
    Ok(())
}

impl IntervalCheckpoint {
    fn of(interval: &Interval) -> Self {
        Self {
            start_ns: interval.start_ns,
            end_ns: interval.end_ns,
            cut_ns: interval.cut_ns,
            members: interval.members.values().copied().collect(),
            witness: interval.witness,
            emitted: interval.emitted,
        }
    }

    fn restore(
        &self,
        lane: &DerivedLane,
        finalized: bool,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
        capture: i64,
    ) -> Result<Interval, BarRejected> {
        if self.start_ns < 0
            || self.end_ns <= self.start_ns
            || self.members.is_empty()
            || self.witness.is_some() != finalized
            || (!finalized && (self.cut_ns.is_some() || self.emitted.is_some()))
        {
            return Err(invalid("invalid interval phase"));
        }
        if let Some(cut) = self.cut_ns
            && (!session_close(cut, calendar)?
                || !lane.cuts(
                    &Interval {
                        start_ns: self.start_ns,
                        end_ns: self.end_ns,
                        cut_ns: None,
                        members: BTreeMap::new(),
                        witness: None,
                        emitted: None,
                    },
                    cut,
                    policy,
                    calendar,
                )?)
        {
            return Err(invalid("invalid interval cut"));
        }
        let mut interval = Interval {
            start_ns: self.start_ns,
            end_ns: self.end_ns,
            cut_ns: self.cut_ns,
            members: BTreeMap::new(),
            witness: self.witness,
            emitted: self.emitted,
        };
        let mut previous = None;
        for held in &self.members {
            member(*held, lane.source, policy, calendar, capture)?;
            let start = held.bar.ts_ns();
            if previous.is_some_and(|old| old >= start)
                || lane.bounds(start, policy, calendar)? != (self.start_ns, self.end_ns)
            {
                return Err(invalid("repeated, unordered or foreign interval member"));
            }
            interval.upsert(*held)?;
            previous = Some(start);
        }
        if let Some(witness) = self.witness {
            provenance(witness, capture)?;
            if witness.occurred_at_ns < self.cut_ns.unwrap_or(self.end_ns) {
                return Err(invalid("witness does not prove completion"));
            }
        }
        if let Some(emitted) = self.emitted {
            provenance(emitted.provenance, capture)?;
            if emitted.bar.ts_ns() != self.start_ns
                || emitted.provenance.occurred_at_ns != self.cut_ns.unwrap_or(self.end_ns)
                || emitted.provenance.session_truncated != self.cut_ns.is_some()
            {
                return Err(invalid("emission has another interval"));
            }
            let witness = self
                .witness
                .ok_or_else(|| invalid("emission lacks witness"))?;
            let available = self
                .members
                .iter()
                .fold(witness.available_at_ns, |max, row| {
                    max.max(row.provenance.available_at_ns)
                });
            let ingested = self
                .members
                .iter()
                .fold(witness.ingested_at_ns, |max, row| {
                    max.max(row.provenance.ingested_at_ns)
                });
            // An unchanged correction keeps the emission's original clocks.
            if emitted.provenance.available_at_ns > available
                || emitted.provenance.ingested_at_ns > ingested
            {
                return Err(invalid("emission clocks have no input proof"));
            }
        }
        Ok(interval)
    }
}

impl LaneCheckpoint {
    fn of(lane: &DerivedLane) -> Self {
        Self {
            source: lane.source,
            target: lane.target,
            forming: lane.forming.as_ref().map(IntervalCheckpoint::of),
            finalized: lane.finalized.iter().map(IntervalCheckpoint::of).collect(),
            horizon: lane.horizon,
        }
    }

    fn restore(
        &self,
        expected: &DerivedLane,
        policy: SessionPolicy,
        calendar: &dyn MarketCalendar,
        capture: i64,
    ) -> Result<DerivedLane, BarRejected> {
        if capture < 0
            || self.source != expected.source
            || self.target != expected.target
            || self.finalized.len() > REVISABLE_INTERVALS
            || (self.horizon.is_none() && (self.forming.is_some() || !self.finalized.is_empty()))
        {
            return Err(invalid("lane layout or revision window differs"));
        }
        if let Some((at, proof)) = self.horizon {
            provenance(proof, capture)?;
            if at < 0 || at > proof.occurred_at_ns {
                return Err(invalid("invalid horizon"));
            }
        }
        let mut lane = DerivedLane::new(self.source, self.target);
        lane.horizon = self.horizon;
        for saved in &self.finalized {
            if lane
                .finalized
                .back()
                .is_some_and(|prior| prior.end_ns > saved.start_ns)
                || self
                    .horizon
                    .is_none_or(|(at, _)| at < saved.cut_ns.unwrap_or(saved.end_ns))
            {
                return Err(invalid("unordered or unproven finalized intervals"));
            }
            let interval = saved.restore(&lane, true, policy, calendar, capture)?;
            lane.finalized.push_back(interval);
            let at = lane.finalized.len() - 1;
            // Verify a successful aggregate using the original kernel, without
            // altering the saved revision. A failed aggregate is real fault
            // memory: keep it so a later correction can recover it.
            let mut check = lane.clone();
            check.finalized[at].emitted = None;
            if let Ok(rebuilt) = check.derive(at, policy, calendar) {
                match (saved.emitted, rebuilt) {
                    (None, None) => {}
                    (Some(old), Some(new))
                        if old.bar == new.bar
                            && old.provenance.quality == new.provenance.quality => {}
                    _ => return Err(invalid("emission differs from its aggregate")),
                }
            }
        }
        if let Some(saved) = &self.forming {
            if lane
                .finalized
                .back()
                .is_some_and(|prior| prior.end_ns > saved.start_ns)
                || self.horizon.is_some_and(|(at, _)| at >= saved.end_ns)
            {
                return Err(invalid("forming interval is already over"));
            }
            lane.forming = Some(saved.restore(&lane, false, policy, calendar, capture)?);
        }
        Ok(lane)
    }
}

impl BarLanes {
    /// The lanes' roll-up memory under `spec`.
    pub fn checkpoint(&self, spec: &LaneSpec) -> BarLanesCheckpoint {
        BarLanesCheckpoint {
            declared: spec.declared.clone(),
            policy: policy_key(spec.policy),
            minute: LaneCheckpoint::of(&self.minute),
            wider: self.wider.iter().map(LaneCheckpoint::of).collect(),
            daily: self.daily.as_ref().map(LaneCheckpoint::of),
            weekly: self.weekly.as_ref().map(LaneCheckpoint::of),
        }
    }

    /// Lanes restored from `saved` for `spec` on `calendar`, each interval re-validated at
    /// `capture`.
    ///
    /// # Errors
    ///
    /// A checkpoint of other timeframes or policy, or an interval that does not validate.
    pub fn restore_checkpoint(
        saved: &BarLanesCheckpoint,
        spec: &LaneSpec,
        calendar: &dyn MarketCalendar,
        capture: i64,
    ) -> Result<Self, BarRejected> {
        let mut restored = Self::new(spec);
        if saved.declared != spec.declared
            || saved.policy != policy_key(spec.policy)
            || saved.wider.len() != restored.wider.len()
            || saved.daily.is_some() != restored.daily.is_some()
            || saved.weekly.is_some() != restored.weekly.is_some()
        {
            return Err(invalid("declared timeframes or session policy differs"));
        }
        restored.minute = saved
            .minute
            .restore(&restored.minute, spec.policy, calendar, capture)?;
        for (lane, row) in restored.wider.iter_mut().zip(&saved.wider) {
            *lane = row.restore(lane, spec.policy, calendar, capture)?;
        }
        if let (Some(lane), Some(row)) = (&mut restored.daily, &saved.daily) {
            *lane = row.restore(lane, spec.policy, calendar, capture)?;
        }
        if let (Some(lane), Some(row)) = (&mut restored.weekly, &saved.weekly) {
            *lane = row.restore(lane, spec.policy, calendar, capture)?;
        }
        Ok(restored)
    }
}

impl WeeklyLane {
    /// The lane's roll-up memory.
    pub fn checkpoint(&self) -> WeeklyCheckpoint {
        WeeklyCheckpoint {
            lane: LaneCheckpoint::of(&self.lane),
        }
    }

    /// A lane restored from `saved` on `calendar`, re-validated at `capture`.
    ///
    /// # Errors
    ///
    /// An interval that does not validate.
    pub fn restore_checkpoint(
        saved: &WeeklyCheckpoint,
        calendar: &dyn MarketCalendar,
        capture: i64,
    ) -> Result<Self, BarRejected> {
        // The duplicate memory is not part of the checkpoint (its format is
        // unchanged): it is rebuilt from the members the restored lane holds,
        // the bars the lane took within its correction window.
        Ok(Self::of_lane(saved.lane.restore(
            &Self::new().lane,
            SessionPolicy::RegularOnly,
            calendar,
            capture,
        )?))
    }
}
