//! Completed-bar history: the `&[Bar]` series every `stock_data` kernel reads.
//!
//! `TruthView::facts` holds **one fact per capability** (`truth.rs:167`) — the
//! latest observation of the serving provider. That is the right shape for a
//! health verdict and the wrong shape for an indicator: `wilder_atr` takes
//! `&[Bar]` (`stock-data/src/indicators.rs:139`) and a single latest datum can
//! never warm one up. This store is the missing piece: it keeps the completed
//! bars those facts carried, per instrument and timeframe, so the same truth
//! path feeds both.
//!
//! What it refuses to do is as much of the contract as what it keeps:
//!
//! * **no fabricated depth** — a lane short of the requested window answers
//!   [`BarsUnavailable::Warmup`], which carries `MISSING` +
//!   [`MissingReason::Warmup`] (`feature_registry.rs:14`). It never returns a
//!   padded or zero-filled slice.
//! * **no unfinished bar** — a fact that does not carry a whole OHLCV bar is
//!   rejected, and PIT-4 itself proves the interval closed before the decision
//!   (`occurred <= decision`). There is no "partial" state a later fact
//!   completes.
//! * **PIT-4 unchanged** — the three source clocks of the fact are stored as
//!   they arrived; a fact that would be look-ahead at `decision_at_ns` is
//!   refused by [`NormalizedFact::validate`], not clamped.
//! * **deterministic corrections** — a late revision of an interval already
//!   held replaces it only when its `revision` is strictly higher, and the
//!   replacement is written to an audit log ([`BarStore::revisions`]). A
//!   different bar arriving under a revision already stored is refused, exactly
//!   as the lake refuses to overwrite a published revision
//!   (`plan/impl/IMP-50-DATA.md` §9).
//!
//! # Capacity
//!
//! A ring size is not a tuning knob invented here. For each timeframe it is the
//! deepest `min_warmup_bars` any capability pinned to that timeframe declares
//! ([`CapabilityRegistry`], mirrored from `stock_data::feature_registry`), which
//! is exactly the depth the declared consumers need. A timeframe the registry
//! pins nothing for has **no derived capacity**: the caller states one with
//! [`BarStore::with_capacity`] or the store answers
//! [`BarsUnavailable::CapacityUnset`]. Guessing one would be a number with no
//! producer behind it.

use std::collections::{BTreeMap, VecDeque};

use stock_data::bar::Bar;
use stock_data::feature_registry::MissingReason;
use stock_data::resample::timeframe_minutes;
use stock_domain::arrow_schema::Timeframe;
use stock_domain::numeric::Price;
use stock_domain::quality::Quality;
use stock_strategy::registry::capability::{CapabilityId, CapabilityRegistry, OHLCV_FAMILY};
use stock_stream::facts::NormalizedFact;

use super::TruthView;

const NS_PER_SECOND: i64 = 1_000_000_000;
const NS_PER_MINUTE: i64 = 60 * NS_PER_SECOND;

/// Fields a bar fact must carry, in the spelling `NormalizedFact::from_bar`
/// writes (`stock-stream/src/facts.rs`). `turnover` is deliberately absent:
/// not every provider reports traded value, and absent stays absent.
const REQUIRED_FIELDS: [&str; 5] = ["open", "high", "low", "close", "volume"];
/// Optional traded value.
const TURNOVER: &str = "turnover";

/// The timeframe a capability id names, when it is a bar capability.
///
/// `OHLCV.<TF>` is the only bar family and its member **is** a
/// [`Timeframe::code`] (`stock-strategy/src/registry/capability.rs:58`), so this
/// is the one place the runtime decides whether a fact is a bar at all.
pub fn bar_timeframe(capability: &CapabilityId) -> Option<Timeframe> {
    let (family, member) = capability.split();
    if family != OHLCV_FAMILY {
        return None;
    }
    Timeframe::from_code(member?).ok()
}

/// Width of one bar of `tf`, or `None` when the calendar owns its boundaries.
///
/// `S1` is one second — the same constant `NormalizedFact::from_bar` adds to
/// reach the interval end. The minute grid comes from [`timeframe_minutes`].
/// `D1` and `W1` have no fixed width: a holiday or an early close moves their
/// boundaries, so an interval start cannot be derived by subtraction and this
/// store will not invent one.
pub const fn interval_ns(tf: Timeframe) -> Option<i64> {
    match tf {
        Timeframe::S1 => Some(NS_PER_SECOND),
        Timeframe::D1 | Timeframe::W1 => None,
        _ => match timeframe_minutes(tf) {
            Some(minutes) => Some(minutes as i64 * NS_PER_MINUTE),
            None => None,
        },
    }
}

/// Provenance of one stored bar, carried through from the fact unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarProvenance {
    /// Interval end (the fact's event clock).
    pub occurred_at_ns: i64,
    /// Instant the completed bar became knowable.
    pub available_at_ns: i64,
    /// Instant this process received it.
    pub ingested_at_ns: i64,
    /// Correction revision within the interval.
    pub revision: u32,
    /// Quality of the datum the bar came from.
    pub quality: Quality,
}

/// One completed bar with its provenance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompletedBar<'a> {
    /// The bar itself; `Bar::ts_ns` labels the interval **start**.
    pub bar: &'a Bar,
    /// Clocks and revision it was admitted with.
    pub provenance: BarProvenance,
}

/// One superseding correction, kept so a replaced bar stays auditable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionRecord {
    /// Instrument whose bar was corrected.
    pub instrument: String,
    /// Timeframe of the corrected bar.
    pub timeframe: Timeframe,
    /// Interval end of the corrected bar.
    pub occurred_at_ns: i64,
    /// Revision that was held.
    pub from_revision: u32,
    /// Revision that replaced it.
    pub to_revision: u32,
    /// Ingest clock of the correcting fact — a stored clock, never a wall read.
    pub observed_at_ns: i64,
}

/// What admitting a fact did to the history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Admitted {
    /// A new interval was stored (appended, or inserted in order when late).
    Appended,
    /// A held interval was replaced by a strictly higher revision.
    Revised {
        /// Revision that was held.
        from: u32,
        /// Revision now held.
        to: u32,
    },
    /// The same bar again: idempotent, and it does not re-enter history.
    Duplicate,
    /// An older revision of an interval already corrected. Ignored, not stored.
    Superseded {
        /// Revision the store keeps.
        stored: u32,
    },
}

/// Why a fact did not become a stored bar. Every variant leaves history intact.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BarRejected {
    /// The capability is not `OHLCV.<TF>`.
    #[error("{0} is not a bar capability")]
    NotABarCapability(CapabilityId),
    /// `D1`/`W1`: the trading calendar owns the interval, not arithmetic.
    #[error("{0} bar boundaries come from the calendar; this store takes fixed-width timeframes")]
    CalendarBoundedTimeframe(Timeframe),
    /// PIT-4 refused the fact at this decision instant.
    #[error("PIT-4 refused the fact: {0}")]
    Pit(String),
    /// The fact does not carry a whole bar.
    #[error("incomplete bar: {0}")]
    Incomplete(String),
    /// The datum itself is not an observation a series may be built from.
    #[error("a {0} datum is not a completed-bar observation")]
    Quality(Quality),
    /// The fact's numbers do not form a bar (inverted, mixed scale, negative).
    #[error("malformed bar: {0}")]
    Malformed(String),
    /// A different bar claims a revision already stored for that interval.
    #[error("revision {revision} of interval {occurred_at_ns} is already stored with other values")]
    RevisionConflict {
        /// Interval end.
        occurred_at_ns: i64,
        /// Disputed revision.
        revision: u32,
    },
    /// The interval is older than everything the lane can still hold.
    #[error("interval {occurred_at_ns} is older than the {capacity}-bar window")]
    LateBeyondWindow {
        /// Interval end.
        occurred_at_ns: i64,
        /// Lane capacity.
        capacity: usize,
    },
    /// No capacity is derived or declared for this timeframe.
    #[error("no capacity is declared for {0}")]
    CapacityUnset(Timeframe),
}

/// Why a requested series cannot be served. Never a shorter slice, never zeros.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BarsUnavailable {
    /// No capacity is derived or declared for this timeframe.
    #[error("no capacity is declared for {0}")]
    CapacityUnset(Timeframe),
    /// A zero-length series is not a question this store answers.
    #[error("a series of zero bars was requested")]
    EmptyWindow,
    /// More bars were asked for than the lane can ever hold.
    #[error("{requested} bars exceed the {capacity}-bar capacity of {timeframe}")]
    BeyondCapacity {
        /// Timeframe asked for.
        timeframe: Timeframe,
        /// Bars asked for.
        requested: usize,
        /// Bars the lane holds at most.
        capacity: usize,
    },
    /// Nothing has ever been observed for this lane.
    #[error("no bar has been observed for {instrument} {timeframe}")]
    NoInput {
        /// Instrument asked for.
        instrument: String,
        /// Timeframe asked for.
        timeframe: Timeframe,
    },
    /// The lane exists but is shorter than the requested window.
    #[error("{have} bars warmed of the {need} requested")]
    Warmup {
        /// Bars held.
        have: usize,
        /// Bars requested.
        need: usize,
    },
}

impl BarsUnavailable {
    /// The datum quality a consumer must report. Always `MISSING`: an absent
    /// series is absent, never a degraded number and never a zero.
    pub const fn quality(&self) -> Quality {
        Quality::Missing
    }

    /// Why it is missing, in the [`MissingReason`] vocabulary.
    pub const fn missing_reason(&self) -> MissingReason {
        match self {
            BarsUnavailable::Warmup { .. } => MissingReason::Warmup,
            BarsUnavailable::NoInput { .. } => MissingReason::NoInput,
            BarsUnavailable::CapacityUnset(_)
            | BarsUnavailable::EmptyWindow
            | BarsUnavailable::BeyondCapacity { .. } => MissingReason::InputRejected,
        }
    }
}

/// Warmup of one lane against the deepest declared requirement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WarmupState {
    /// The registry pins no minimum for this timeframe.
    Unpinned {
        /// Bars held.
        have: usize,
    },
    /// Fewer bars than the deepest declared consumer needs.
    Warming {
        /// Bars held.
        have: usize,
        /// Bars the deepest declared consumer needs.
        need: usize,
    },
    /// Enough bars for every declared consumer of this timeframe.
    Ready {
        /// Bars held.
        have: usize,
        /// Bars the deepest declared consumer needs.
        need: usize,
    },
}

impl WarmupState {
    /// `MISSING` while warming — the state a feature datum reports with
    /// [`MissingReason::Warmup`] instead of an early number.
    pub const fn quality(&self) -> Quality {
        match self {
            WarmupState::Warming { .. } => Quality::Missing,
            WarmupState::Unpinned { .. } | WarmupState::Ready { .. } => Quality::Healthy,
        }
    }
}

/// One instrument/timeframe series.
///
/// `bars` and `meta` are two views of one list and are only ever mutated
/// together by the three methods below, which is what lets [`BarStore::bars`]
/// hand a kernel a contiguous `&[Bar]` without copying or rebuilding it.
#[derive(Debug, Default)]
struct Lane {
    bars: Vec<Bar>,
    meta: Vec<BarProvenance>,
}

impl Lane {
    /// Position of the interval ending at `end_ns`, or where it would go.
    fn position(&self, end_ns: i64) -> Result<usize, usize> {
        self.meta
            .binary_search_by_key(&end_ns, |m| m.occurred_at_ns)
    }

    fn insert(&mut self, at: usize, bar: Bar, meta: BarProvenance) {
        self.bars.insert(at, bar);
        self.meta.insert(at, meta);
    }

    fn replace(&mut self, at: usize, bar: Bar, meta: BarProvenance) {
        self.bars[at] = bar;
        self.meta[at] = meta;
    }

    fn trim_front(&mut self, capacity: usize) {
        if self.bars.len() > capacity {
            let excess = self.bars.len() - capacity;
            self.bars.drain(..excess);
            self.meta.drain(..excess);
        }
    }
}

/// Completed-bar history per instrument and timeframe.
///
/// Both maps are keyed by [`Timeframe::code`] rather than by the enum:
/// `Timeframe` derives `Hash` but not `Ord` (`stock-domain/src/lib.rs`
/// `code_enum!`), and the contract string is the stable key the rest of the
/// platform already uses in partitions, schemas and capability ids.
#[derive(Debug, Default)]
pub struct BarStore {
    capacity: BTreeMap<&'static str, usize>,
    warmup: BTreeMap<&'static str, usize>,
    lanes: BTreeMap<String, BTreeMap<&'static str, Lane>>,
    revisions: VecDeque<RevisionRecord>,
}

impl BarStore {
    /// Capacity derived from the capability registry.
    ///
    /// For each timeframe: the deepest `min_warmup_bars` any capability pinned
    /// to it declares. `FEATURE.*` carry the `stock_data::feature_registry`
    /// numbers (`sma_240` = 240, `market_rv20_pctile` = 264, ...), so a `D1`
    /// lane sized from here serves every feature the platform produces.
    /// `OHLCV.*` declare no minimum, which is why a raw bar timeframe needs
    /// [`BarStore::with_capacity`] rather than a number chosen here.
    pub fn from_capabilities(registry: &CapabilityRegistry) -> Self {
        let mut warmup: BTreeMap<&'static str, usize> = BTreeMap::new();
        for spec in registry.specs.values() {
            if let (Some(tf), Some(bars)) = (spec.timeframe, spec.min_warmup_bars) {
                let entry = warmup.entry(tf.code()).or_default();
                *entry = (*entry).max(bars as usize);
            }
        }
        Self {
            capacity: warmup.clone(),
            warmup,
            lanes: BTreeMap::new(),
            revisions: VecDeque::new(),
        }
    }

    /// States a capacity for a timeframe the registry pins no minimum for.
    ///
    /// A capacity below a derived minimum is refused: it would starve a
    /// consumer the registry says exists. Above it is the caller's to state.
    pub fn with_capacity(mut self, timeframe: Timeframe, bars: usize) -> Result<Self, String> {
        if bars == 0 {
            return Err(format!("{timeframe} capacity must hold at least one bar"));
        }
        if let Some(required) = self.warmup.get(timeframe.code())
            && bars < *required
        {
            return Err(format!(
                "{timeframe} capacity {bars} is below the declared warmup of {required}"
            ));
        }
        self.capacity.insert(timeframe.code(), bars);
        Ok(self)
    }

    /// Bars this store keeps for `timeframe`, when one is derived or declared.
    pub fn capacity(&self, timeframe: Timeframe) -> Option<usize> {
        self.capacity.get(timeframe.code()).copied()
    }

    /// Admits every bar fact a drained view carries.
    ///
    /// The view's own `decision_at_ns` is the instant the facts are judged at,
    /// so a view and the history behind it always agree on what was knowable.
    /// Non-bar capabilities are skipped, not reported as failures.
    pub fn observe(
        &mut self,
        view: &TruthView,
    ) -> Vec<(CapabilityId, Result<Admitted, BarRejected>)> {
        let mut outcomes = Vec::new();
        for (capability, fact) in &view.facts {
            if bar_timeframe(capability).is_none() {
                continue;
            }
            let outcome = self.admit(capability, fact, view.decision_at_ns);
            outcomes.push((capability.clone(), outcome));
        }
        outcomes
    }

    /// Admits one bar fact.
    pub fn admit(
        &mut self,
        capability: &CapabilityId,
        fact: &NormalizedFact,
        decision_at_ns: i64,
    ) -> Result<Admitted, BarRejected> {
        let timeframe = bar_timeframe(capability)
            .ok_or_else(|| BarRejected::NotABarCapability(capability.clone()))?;
        let width =
            interval_ns(timeframe).ok_or(BarRejected::CalendarBoundedTimeframe(timeframe))?;
        let capacity = self
            .capacity
            .get(timeframe.code())
            .copied()
            .ok_or(BarRejected::CapacityUnset(timeframe))?;
        // The same validation common truth applies, repeated here because this
        // store is also reachable from a replay driver whose rows have not been
        // through `RuntimeComposition::enqueue`.
        fact.validate(decision_at_ns).map_err(BarRejected::Pit)?;
        match fact.quality {
            // A degraded bar is still a bar that closed: the aggregator marks
            // the second degraded when a confirmed outage overlapped it, and
            // dropping it would leave a hole indistinguishable from no-trade.
            Quality::Healthy | Quality::Degraded => {}
            other => return Err(BarRejected::Quality(other)),
        }
        // PIT-4 already proves the interval closed before the decision:
        // `occurred <= available <= ingested <= decision`. A separate
        // "is it finished" check here would be unreachable by construction.
        let end_ns = fact.occurred_at_ns;
        let start_ns = end_ns
            .checked_sub(width)
            .ok_or_else(|| BarRejected::Malformed("interval start underflows".into()))?;
        let bar = build_bar(fact, start_ns)?;
        let meta = BarProvenance {
            occurred_at_ns: end_ns,
            available_at_ns: fact.available_at_ns,
            ingested_at_ns: fact.ingested_at_ns,
            revision: fact.revision,
            quality: fact.quality,
        };
        let lane = self
            .lanes
            .entry(fact.instrument.clone())
            .or_default()
            .entry(timeframe.code())
            .or_default();
        let outcome = match lane.position(end_ns) {
            Ok(at) => {
                let held = lane.meta[at];
                if fact.revision < held.revision {
                    return Ok(Admitted::Superseded {
                        stored: held.revision,
                    });
                }
                if fact.revision == held.revision {
                    // A published revision is closed; a decision may already
                    // have read it. Identical values are a retransmit.
                    if lane.bars[at] == bar {
                        return Ok(Admitted::Duplicate);
                    }
                    return Err(BarRejected::RevisionConflict {
                        occurred_at_ns: end_ns,
                        revision: fact.revision,
                    });
                }
                lane.replace(at, bar, meta);
                Admitted::Revised {
                    from: held.revision,
                    to: fact.revision,
                }
            }
            Err(at) => {
                if at == 0 && lane.bars.len() >= capacity {
                    return Err(BarRejected::LateBeyondWindow {
                        occurred_at_ns: end_ns,
                        capacity,
                    });
                }
                lane.insert(at, bar, meta);
                lane.trim_front(capacity);
                Admitted::Appended
            }
        };
        if let Admitted::Revised { from, to } = outcome {
            // Bounded by the widest lane: a correction log is evidence, not a
            // second unbounded history.
            let bound = self.capacity.values().copied().max().unwrap_or(0);
            self.revisions.push_back(RevisionRecord {
                instrument: fact.instrument.clone(),
                timeframe,
                occurred_at_ns: end_ns,
                from_revision: from,
                to_revision: to,
                observed_at_ns: fact.ingested_at_ns,
            });
            while self.revisions.len() > bound {
                self.revisions.pop_front();
            }
        }
        Ok(outcome)
    }

    /// The last `n` completed bars, oldest first, or why there are none.
    pub fn bars(
        &self,
        instrument: &str,
        timeframe: Timeframe,
        n: usize,
    ) -> Result<&[Bar], BarsUnavailable> {
        let capacity = self
            .capacity
            .get(timeframe.code())
            .copied()
            .ok_or(BarsUnavailable::CapacityUnset(timeframe))?;
        if n == 0 {
            return Err(BarsUnavailable::EmptyWindow);
        }
        if n > capacity {
            return Err(BarsUnavailable::BeyondCapacity {
                timeframe,
                requested: n,
                capacity,
            });
        }
        let lane = self
            .lane(instrument, timeframe)
            .ok_or_else(|| BarsUnavailable::NoInput {
                instrument: instrument.to_string(),
                timeframe,
            })?;
        if lane.bars.len() < n {
            return Err(BarsUnavailable::Warmup {
                have: lane.bars.len(),
                need: n,
            });
        }
        Ok(&lane.bars[lane.bars.len() - n..])
    }

    /// The most recent completed bar of a lane, with its provenance.
    pub fn latest_completed(
        &self,
        instrument: &str,
        timeframe: Timeframe,
    ) -> Option<CompletedBar<'_>> {
        let lane = self.lane(instrument, timeframe)?;
        Some(CompletedBar {
            bar: lane.bars.last()?,
            provenance: *lane.meta.last()?,
        })
    }

    /// Warmup of one lane against the deepest requirement declared for its
    /// timeframe.
    pub fn warmup_state(&self, instrument: &str, timeframe: Timeframe) -> WarmupState {
        let have = self
            .lane(instrument, timeframe)
            .map_or(0, |lane| lane.bars.len());
        match self.warmup.get(timeframe.code()).copied() {
            None => WarmupState::Unpinned { have },
            Some(need) if have < need => WarmupState::Warming { have, need },
            Some(need) => WarmupState::Ready { have, need },
        }
    }

    fn lane(&self, instrument: &str, timeframe: Timeframe) -> Option<&Lane> {
        self.lanes.get(instrument)?.get(timeframe.code())
    }

    /// Corrections that replaced a stored bar, oldest first.
    pub fn revisions(&self) -> &VecDeque<RevisionRecord> {
        &self.revisions
    }
}

/// Rebuilds the bar a fact carries, inverting `NormalizedFact::from_bar`.
///
/// Every geometry rule (`low <= min(open, close)`, one price scale, no negative
/// volume) is `Bar::with_turnover`'s, so there is no second bar validator here.
fn build_bar(fact: &NormalizedFact, start_ns: i64) -> Result<Bar, BarRejected> {
    let missing: Vec<&str> = REQUIRED_FIELDS
        .iter()
        .copied()
        .filter(|field| !fact.values.contains_key(*field))
        .collect();
    if !missing.is_empty() {
        return Err(BarRejected::Incomplete(format!(
            "fact carries no {}",
            missing.join(", ")
        )));
    }
    let price = |field: &str| -> Price { fact.values[field] };
    let count = |field: &str| -> Result<i64, BarRejected> {
        let value = fact.values[field];
        if value.scale() != 0 {
            return Err(BarRejected::Malformed(format!(
                "{field} is a count and must carry scale 0, not {}",
                value.scale()
            )));
        }
        Ok(value.raw())
    };
    let turnover = match fact.values.get(TURNOVER) {
        None => None,
        Some(value) if value.scale() == price("close").scale() => Some(value.raw()),
        Some(value) => {
            return Err(BarRejected::Malformed(format!(
                "turnover scale {} does not match the price scale",
                value.scale()
            )));
        }
    };
    Bar::with_turnover(
        start_ns,
        price("open"),
        price("high"),
        price("low"),
        price("close"),
        count("volume")?,
        turnover,
    )
    .map_err(|error| BarRejected::Malformed(error.to_string()))
}
