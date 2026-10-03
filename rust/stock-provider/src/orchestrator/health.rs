//! Provider health FSM (`plan/DAT.md` IN-0091, GPT-PROPOSAL-0001 §4).
//!
//! Recovery is **transport success AND schema AND freshness**, `hysteresis_n`
//! times in a row. A `200` carrying a stale or malformed body is a fault, not
//! a recovery, and for a provider that declares
//! [`ProviderFaultRow::requires_resync`] a reconnect alone counts for nothing
//! until the sequence gap has been closed.
//!
//! The canonical six-term vocabulary of `STRATEGY.md` §9
//! ([`stock_domain::quality::Quality`]) is the state. The two runtime
//! transients of `plan/impl/IMP-50-DATA.md` §16 live on a **separate** axis
//! ([`RuntimeTransient`]) so that "we are resyncing" never overwrites "the data
//! is stale".
//!
//! # A fault only ever makes things worse
//!
//! [`severity`] orders the six terms, and [`ProviderHealthFsm::on_fault`]
//! takes the **worse** of the current state and the fault outcome. Without
//! that, a `DEGRADED`-grade fault arriving after a `MISSING` one would read as
//! an improvement that nothing earned: recovery is the only thing allowed to
//! climb, and only through the hysteresis gate.
//!
//! `MISSING` and `UNSUPPORTED` are the same rank and never overwrite each
//! other — "we did not get it" and "this source cannot give it" are different
//! facts, and whichever arrived first is the one that was actually observed.
//! `CONFLICTED` is the top rank and no success clears it: providers
//! disagreeing is resolved by a human or a resolution revision
//! ([`crate::orchestrator::Orchestrator::clear_conflict`]), never by the next
//! poll happening to succeed.

use stock_domain::quality::Quality;

use crate::error::ProviderError;
use crate::orchestrator::fault_profile::{DamageScope, FaultKind, FaultProfile};
use crate::orchestrator::registry::ProviderId;

provider_enum! {
    /// Transient runtime conditions that are not datum quality.
    ///
    /// The live delta-stream state machine itself (`Healthy`/`GapDetected`/
    /// `Resyncing`/`DegradedNoSequence`/`Stale`,
    /// `plan/impl/IMP-50-DATA.md` §10) is S8 E-2's; this crate only needs to
    /// know whether a resync is outstanding, because that is what blocks
    /// recovery.
    pub enum RuntimeTransient {
        /// A sequence gap was detected; deltas may not keep being applied.
        GapDetected => "GAP_DETECTED",
        /// A snapshot + buffered contiguous replay is under way.
        Resyncing => "RESYNCING",
    }
}

/// Rank of a canonical state, worst last.
///
/// | rank | state |
/// |---|---|
/// | 0 | `HEALTHY` |
/// | 1 | `DEGRADED` |
/// | 2 | `STALE` |
/// | 3 | `MISSING`, `UNSUPPORTED` (same rank, never overwrite each other) |
/// | 4 | `CONFLICTED` |
pub const fn severity(state: Quality) -> u8 {
    match state {
        Quality::Healthy => 0,
        Quality::Degraded => 1,
        Quality::Stale => 2,
        Quality::Missing | Quality::Unsupported => 3,
        Quality::Conflicted => 4,
    }
}

/// The worse of two states. Equal ranks keep `current`, so `MISSING` is not
/// silently relabelled `UNSUPPORTED` (or the other way round) by a later fault.
pub fn worse_of(current: Quality, candidate: Quality) -> Quality {
    if severity(candidate) > severity(current) {
        candidate
    } else {
        current
    }
}

/// Health of one provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderHealthFsm {
    provider: ProviderId,
    state: Quality,
    transient: Option<RuntimeTransient>,
    clean_streak: u32,
    hysteresis_n: u32,
    requires_resync: bool,
    freshness_sla_ns: i64,
    last_good_at_ns: Option<i64>,
    watermark_ns: Option<i64>,
    /// A resync closed the gap but no clean streak has proven the stream since.
    /// Bookkeeping on the transient axis: the canonical state is untouched.
    resynced_unproven: bool,
}

/// Recorded health memory, not a deserializable live FSM. The only route back
/// into a live FSM is `restore_checkpoint`, which validates clocks and policy.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderHealthCheckpoint {
    provider: ProviderId,
    state: Quality,
    transient: Option<RuntimeTransient>,
    clean_streak: u32,
    hysteresis_n: u32,
    requires_resync: bool,
    freshness_sla_ns: i64,
    last_good_at_ns: Option<i64>,
    watermark_ns: Option<i64>,
    resynced_unproven: bool,
}

impl ProviderHealthCheckpoint {
    pub fn provider(&self) -> &ProviderId {
        &self.provider
    }
}

impl ProviderHealthFsm {
    /// Capture only state actually produced by this FSM, at a known receipt
    /// boundary. No synthetic success or backwards movement is performed.
    pub fn checkpoint(&self, at_ns: i64) -> Result<ProviderHealthCheckpoint, ProviderError> {
        let saved = ProviderHealthCheckpoint {
            provider: self.provider.clone(),
            state: self.state,
            transient: self.transient,
            clean_streak: self.clean_streak,
            hysteresis_n: self.hysteresis_n,
            requires_resync: self.requires_resync,
            freshness_sla_ns: self.freshness_sla_ns,
            last_good_at_ns: self.last_good_at_ns,
            watermark_ns: self.watermark_ns,
            resynced_unproven: self.resynced_unproven,
        };
        self.validate_checkpoint(&saved, at_ns)?;
        Ok(saved)
    }

    /// Restore memory after policy and timestamp validation. On failure no
    /// field changes. Freshness of serving samples remains the caller's check.
    pub fn restore_checkpoint(
        &mut self,
        saved: &ProviderHealthCheckpoint,
        at_ns: i64,
    ) -> Result<(), ProviderError> {
        self.validate_checkpoint(saved, at_ns)?;
        if self.watermark_ns.is_some() && self.checkpoint(at_ns)? != *saved {
            return Err(ProviderError::InvalidHealthCheckpoint {
                reason: "restore requires an unobserved FSM or an identical checkpoint".into(),
            });
        }
        self.state = saved.state;
        self.transient = saved.transient;
        self.clean_streak = saved.clean_streak;
        self.last_good_at_ns = saved.last_good_at_ns;
        self.watermark_ns = saved.watermark_ns;
        self.resynced_unproven = saved.resynced_unproven;
        Ok(())
    }

    fn validate_checkpoint(
        &self,
        saved: &ProviderHealthCheckpoint,
        at_ns: i64,
    ) -> Result<(), ProviderError> {
        let refused = |reason: &str| ProviderError::InvalidHealthCheckpoint {
            reason: reason.into(),
        };
        if saved.provider != self.provider
            || saved.hysteresis_n != self.hysteresis_n
            || saved.requires_resync != self.requires_resync
            || saved.freshness_sla_ns != self.freshness_sla_ns
        {
            return Err(refused("provider/recovery policy/freshness window changed"));
        }
        if at_ns < 0
            || saved.watermark_ns.is_some_and(|at| at < 0 || at > at_ns)
            || saved
                .last_good_at_ns
                .is_some_and(|good| good < 0 || saved.watermark_ns.is_none_or(|at| good > at))
        {
            return Err(refused(
                "receipt clocks are absent, negative or after the checkpoint",
            ));
        }
        if saved.watermark_ns.is_none()
            && (saved.state != Quality::Missing
                || saved.last_good_at_ns.is_some()
                || saved.clean_streak != 0
                || saved.transient.is_some()
                || saved.resynced_unproven)
        {
            return Err(refused("an unobserved provider claims recorded health"));
        }
        if (saved.state == Quality::Healthy && saved.last_good_at_ns.is_none())
            || (saved.clean_streak > 0 && saved.last_good_at_ns.is_none())
            || (saved.clean_streak >= saved.hysteresis_n && saved.state != Quality::Healthy)
            || (saved.state == Quality::Conflicted && saved.clean_streak != 0)
        {
            return Err(refused("state/clean streak/last clean receipt disagree"));
        }
        // Healthy with streak zero can be real: a gap or resync preserves the
        // canonical state, and a profile may resolve a benign fault Healthy.
        // `recovering()` and the serving layer still apply their own gates.
        Ok(())
    }
    /// Builds an FSM from the provider's row in `profile`.
    ///
    /// A provider starts [`Quality::Missing`]: nothing has been received yet,
    /// and starting `HEALTHY` would let the first decision run on an
    /// assumption.
    pub fn new(
        provider: ProviderId,
        profile: &FaultProfile,
        freshness_sla_ns: i64,
    ) -> Result<ProviderHealthFsm, ProviderError> {
        if freshness_sla_ns < 0 {
            return Err(ProviderError::NegativeWindow {
                what: "freshness_sla_ns",
                value: freshness_sla_ns,
            });
        }
        let row = profile.row(&provider)?;
        Ok(ProviderHealthFsm {
            state: Quality::Missing,
            transient: None,
            clean_streak: 0,
            hysteresis_n: row.hysteresis_n(),
            requires_resync: row.requires_resync(),
            freshness_sla_ns,
            last_good_at_ns: None,
            watermark_ns: None,
            resynced_unproven: false,
            provider,
        })
    }

    /// Provider this FSM tracks.
    pub const fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Current canonical state.
    pub const fn state(&self) -> Quality {
        self.state
    }

    /// Outstanding runtime transient, if any.
    pub const fn transient(&self) -> Option<RuntimeTransient> {
        self.transient
    }

    /// Consecutive clean results accumulated so far.
    pub const fn clean_streak(&self) -> u32 {
        self.clean_streak
    }

    /// Clean results still required before recovery.
    pub const fn hysteresis_n(&self) -> u32 {
        self.hysteresis_n
    }

    /// Records a fault whose blast radius is unknown.
    ///
    /// An unscoped `MALFORMED` is charged as whole-batch damage
    /// ([`DamageScope::Batch`] -> `MISSING`), the stricter of the two readings
    /// of the GPT §4 `D/M` row. Call [`ProviderHealthFsm::on_fault_scoped`]
    /// when the caller actually knows that only some rows were damaged.
    pub fn on_fault(
        &mut self,
        profile: &FaultProfile,
        kind: FaultKind,
        now_ns: i64,
    ) -> Result<Quality, ProviderError> {
        self.on_fault_scoped(profile, kind, DamageScope::Batch, now_ns)
    }

    /// Records a fault with a known blast radius.
    pub fn on_fault_scoped(
        &mut self,
        profile: &FaultProfile,
        kind: FaultKind,
        scope: DamageScope,
        now_ns: i64,
    ) -> Result<Quality, ProviderError> {
        self.advance(now_ns)?;
        let outcome = profile.row(&self.provider)?.outcome(&self.provider, kind)?;
        let age = self.last_good_age_ns(now_ns)?;
        let resolved = outcome.resolve(scope, age, self.freshness_sla_ns);
        // A fault never improves the state; only hysteresis-gated recovery can.
        self.state = worse_of(self.state, resolved);
        self.clean_streak = 0;
        Ok(self.state)
    }

    /// Records a completed call.
    ///
    /// `fresh` and `schema_ok` are the caller's verdicts on the body. Either
    /// one false makes this a fault (`STALE_CACHE` / `MALFORMED`), not a
    /// success — that is the whole point of the rule, and it is why this
    /// method needs the profile.
    pub fn on_success(
        &mut self,
        profile: &FaultProfile,
        fresh: bool,
        schema_ok: bool,
        now_ns: i64,
    ) -> Result<Quality, ProviderError> {
        if !schema_ok {
            return self.on_fault_scoped(profile, FaultKind::Malformed, DamageScope::Batch, now_ns);
        }
        if !fresh {
            return self.on_fault_scoped(
                profile,
                FaultKind::StaleCache,
                DamageScope::Batch,
                now_ns,
            );
        }
        self.advance(now_ns)?;
        self.last_good_at_ns = Some(now_ns);

        if self.state == Quality::Conflicted {
            // Two providers disagreeing is not cured by one of them answering
            // again. Only an explicit resolution clears it.
            self.clean_streak = 0;
            return Ok(self.state);
        }

        if self.requires_resync && self.transient.is_some() {
            // Data arrived, but the stream is still gapped: a contiguous
            // sequence has not been proven, so nothing counts toward recovery.
            self.clean_streak = 0;
            return Ok(self.state);
        }

        self.clean_streak = self
            .clean_streak
            .checked_add(1)
            .ok_or(ProviderError::Overflow("clean streak"))?;
        if self.clean_streak >= self.hysteresis_n {
            self.state = Quality::Healthy;
            self.resynced_unproven = false;
        }
        Ok(self.state)
    }

    /// Whether the stream is still recovering: a gap or resync is in flight, or
    /// a resync completed and `hysteresis_n` clean results have not yet proven
    /// it. Consumers treat a recovering provider as below contract without the
    /// canonical state having to change (IMP-50 §10 keeps the two axes apart).
    pub fn recovering(&self) -> bool {
        self.transient.is_some() || self.resynced_unproven
    }

    /// Clears a `CONFLICTED` state after the disagreement has been resolved
    /// upstream, dropping the provider back to `DEGRADED`: it answered, but
    /// nothing has yet earned a clean streak.
    pub fn clear_conflict(&mut self, now_ns: i64) -> Result<Quality, ProviderError> {
        self.advance(now_ns)?;
        if self.state == Quality::Conflicted {
            self.state = Quality::Degraded;
            self.clean_streak = 0;
        }
        Ok(self.state)
    }

    /// Records a detected sequence gap. Deltas must stop being applied.
    pub fn on_gap_detected(&mut self, now_ns: i64) -> Result<(), ProviderError> {
        self.advance(now_ns)?;
        self.transient = Some(RuntimeTransient::GapDetected);
        self.clean_streak = 0;
        Ok(())
    }

    /// Records that a snapshot + replay resync has started.
    pub fn on_resync_started(&mut self, now_ns: i64) -> Result<(), ProviderError> {
        self.advance(now_ns)?;
        self.transient = Some(RuntimeTransient::Resyncing);
        self.clean_streak = 0;
        Ok(())
    }

    /// Records that the gap was closed by a contiguous replay. Clean results
    /// may start counting again from zero.
    pub fn on_resync_complete(&mut self, now_ns: i64) -> Result<(), ProviderError> {
        self.advance(now_ns)?;
        self.transient = None;
        self.clean_streak = 0;
        self.resynced_unproven = true;
        Ok(())
    }

    fn last_good_age_ns(&self, now_ns: i64) -> Result<Option<i64>, ProviderError> {
        match self.last_good_at_ns {
            None => Ok(None),
            Some(at) => Ok(Some(
                now_ns
                    .checked_sub(at)
                    .ok_or(ProviderError::Overflow("last good age"))?,
            )),
        }
    }

    fn advance(&mut self, now_ns: i64) -> Result<(), ProviderError> {
        if let Some(watermark) = self.watermark_ns
            && now_ns < watermark
        {
            return Err(ProviderError::ClockWentBackward {
                now_ns,
                previous_ns: watermark,
            });
        }
        self.watermark_ns = Some(now_ns);
        Ok(())
    }
}
