//! Provider call budget (`plan/DAT.md` IN-0046).
//!
//! Five ceilings guard every provider — requests per second, concurrency, a
//! daily call quota, a **monthly call quota** and a monthly cost cap — plus a
//! sixth gate that is a *policy*, not a ceiling: **budget priority**. IN-0046
//! names 일/월 quota **and** 월 비용 separately, so a provider whose monthly
//! call allowance runs out before its spend cap does is refused on the
//! allowance, with that reason. IN-0046 requires the
//! remaining budget to be reserved for `REQUIRED live truth` before
//! `active enrichment`, and both before `optional research`, so optional work
//! is refused while headroom is still nominally available.
//!
//! [`BudgetLedger::try_acquire`] is a pure function of `(state, now_ns)`: the
//! rate limiter is an integer token bucket that carries its refill remainder,
//! so a replay of the same instants grants and refuses exactly the same calls.
//!
//! # What this module deliberately does not do
//!
//! It owns no calendar. "Today" and "this month" are exchange/billing
//! concepts, and this crate reads no clock and carries no timezone database,
//! so the caller rolls the periods with [`BudgetLedger::begin_day`] /
//! [`BudgetLedger::begin_month`]. Forgetting to roll fails **closed** — the
//! counters keep climbing and the provider is refused — which is the safe
//! direction for a quota.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;

use crate::error::ProviderError;
use crate::orchestrator::registry::ProviderId;

const NS_PER_SEC: i128 = 1_000_000_000;
/// Sub-token resolution of the rate bucket; one request costs `1000` milli-tokens.
const MILLI: i64 = 1_000;

/// Consumption above which `OPTIONAL_RESEARCH` calls are refused, in percent
/// of the tightest period budget.
///
/// **S8 E design default** for IN-0046 ("비용 초과 예상 시 optional 부터
/// degrade"), not a provider-published number.
pub const OPTIONAL_RESEARCH_CEILING_PCT: u64 = 70;

/// Consumption above which `ACTIVE_ENRICHMENT` calls are refused as well.
/// `REQUIRED_LIVE_TRUTH` keeps the remainder until the hard ceiling.
///
/// **S8 E design default**, same source as
/// [`OPTIONAL_RESEARCH_CEILING_PCT`].
pub const ACTIVE_ENRICHMENT_CEILING_PCT: u64 = 90;

provider_enum! {
    /// Which ceiling refused the call. IN-0046 degrades optional work first,
    /// which needs to know *which* budget ran out, not just that one did.
    ///
    /// Declaration order is evaluation order, so a call that trips more than
    /// one gate always reports the same reason.
    pub enum BudgetKind {
        /// The remaining budget is reserved for higher-priority work.
        PriorityFloor => "PRIORITY_FLOOR",
        /// Requests-per-second bucket is empty.
        RatePerSec => "RATE_PER_SEC",
        /// All concurrency slots are in flight.
        Concurrent => "CONCURRENT",
        /// Daily call quota is spent.
        DailyQuota => "DAILY_QUOTA",
        /// Monthly call quota is spent.
        MonthlyQuota => "MONTHLY_QUOTA",
        /// Monthly cost cap is reached.
        MonthlyCost => "MONTHLY_COST",
    }
}

provider_enum! {
    /// What the call is for, in IN-0046 priority order (most important first).
    pub enum BudgetPriority {
        /// Facts a live decision cannot be made without.
        RequiredLiveTruth => "REQUIRED_LIVE_TRUTH",
        /// Enrichment of work already in flight.
        ActiveEnrichment => "ACTIVE_ENRICHMENT",
        /// Research and backfill that can always wait.
        OptionalResearch => "OPTIONAL_RESEARCH",
    }
}

impl BudgetPriority {
    /// Consumption percentage above which this class stops being served.
    /// `None` means "until the hard ceiling".
    pub const fn consumption_ceiling_pct(self) -> Option<u64> {
        match self {
            BudgetPriority::RequiredLiveTruth => None,
            BudgetPriority::ActiveEnrichment => Some(ACTIVE_ENRICHMENT_CEILING_PCT),
            BudgetPriority::OptionalResearch => Some(OPTIONAL_RESEARCH_CEILING_PCT),
        }
    }

    /// Whether `self` may stand in for work declared at `declared`.
    ///
    /// A caller may always ask for *less* privilege than the route declares;
    /// asking for more would let research spend the live-truth reserve.
    pub fn is_within(self, declared: BudgetPriority) -> bool {
        self >= declared
    }
}

/// Declared ceilings for one provider.
///
/// `cost_per_request` is required whenever `monthly_cost_cap` is: a cap with
/// no price is unenforceable, and shipping an unenforceable cap is how a
/// billing surprise gets called "budgeted". Both are [`Fixed`] money at the
/// same scale.
///
/// Fields are public but serde routes through [`BudgetWire`], so a ceiling
/// that can never grant cannot arrive from a config file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "BudgetWire")]
pub struct Budget {
    /// Sustained request rate ceiling.
    pub req_per_sec: u32,
    /// Maximum simultaneous in-flight calls.
    pub concurrent: u32,
    /// Calls allowed per day.
    pub daily_quota: u64,
    /// Calls allowed per billing month. Independent of the cost cap: a free
    /// provider can still have a hard call allowance.
    pub monthly_quota: u64,
    /// Spend ceiling per month, in money minor units.
    pub monthly_cost_cap: Fixed,
    /// Price of one call, in the same units as `monthly_cost_cap`.
    pub cost_per_request: Fixed,
}

/// Untrusted on-the-wire shape of [`Budget`]; only reachable through
/// `TryFrom`, so `req_per_sec = 0` is a deserialization error rather than a
/// provider that can never be called.
#[derive(Clone, Copy, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BudgetWire {
    /// Sustained request rate ceiling.
    pub req_per_sec: u32,
    /// Maximum simultaneous in-flight calls.
    pub concurrent: u32,
    /// Calls allowed per day.
    pub daily_quota: u64,
    /// Calls allowed per billing month.
    pub monthly_quota: u64,
    /// Spend ceiling per month.
    pub monthly_cost_cap: Fixed,
    /// Price of one call.
    pub cost_per_request: Fixed,
}

impl TryFrom<BudgetWire> for Budget {
    type Error = ProviderError;

    fn try_from(wire: BudgetWire) -> Result<Self, Self::Error> {
        let budget = Budget {
            req_per_sec: wire.req_per_sec,
            concurrent: wire.concurrent,
            daily_quota: wire.daily_quota,
            monthly_quota: wire.monthly_quota,
            monthly_cost_cap: wire.monthly_cost_cap,
            cost_per_request: wire.cost_per_request,
        };
        budget.validate(&ProviderId::wire_placeholder())?;
        Ok(budget)
    }
}

impl Budget {
    /// Refuses ceilings that cannot bound anything.
    pub fn validate(&self, provider: &ProviderId) -> Result<(), ProviderError> {
        let invalid = |field: &'static str, reason: &str| ProviderError::InvalidBudget {
            provider: provider.to_string(),
            field,
            reason: reason.to_string(),
        };
        if self.req_per_sec == 0 {
            return Err(invalid("req_per_sec", "0 can never acquire"));
        }
        if self.concurrent == 0 {
            return Err(invalid("concurrent", "0 can never acquire"));
        }
        if self.daily_quota == 0 {
            return Err(invalid("daily_quota", "0 can never acquire"));
        }
        if self.monthly_quota == 0 {
            return Err(invalid("monthly_quota", "0 can never acquire"));
        }
        if self.monthly_quota < self.daily_quota {
            return Err(invalid(
                "monthly_quota",
                "a month cannot allow fewer calls than a single day",
            ));
        }
        if self.monthly_cost_cap.raw() < 0 {
            return Err(invalid("monthly_cost_cap", "a negative cap is not a cap"));
        }
        if self.cost_per_request.raw() < 0 {
            return Err(invalid("cost_per_request", "a call cannot earn money"));
        }
        if self.monthly_cost_cap.scale() != self.cost_per_request.scale() {
            return Err(ProviderError::InconsistentScale {
                what: "budget money",
                left: self.monthly_cost_cap.scale(),
                right: self.cost_per_request.scale(),
            });
        }
        Ok(())
    }
}

/// Permission to make exactly one call.
///
/// A permit must be handed back with [`BudgetLedger::release`]. Release is
/// explicit rather than `Drop`-based so a lost permit shows up as exhausted
/// concurrency — a visible stall — instead of silently freeing a slot that is
/// still in flight. A permit that is never released is swept by
/// [`BudgetLedger::expire`], which **reports** what it reclaimed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Permit {
    provider: ProviderId,
    seq: u64,
    granted_at_ns: i64,
}

impl Permit {
    /// Provider the permit is for.
    pub const fn provider(&self) -> &ProviderId {
        &self.provider
    }

    /// Monotonic permit number, unique per ledger.
    pub const fn seq(&self) -> u64 {
        self.seq
    }

    /// Instant the permit was granted.
    pub const fn granted_at_ns(&self) -> i64 {
        self.granted_at_ns
    }
}

/// A permit reclaimed by [`BudgetLedger::expire`] because it outlived its TTL.
///
/// Reported rather than silently dropped: a leak is a bug in the caller, and a
/// ledger that quietly frees slots hides it until the provider is being
/// hammered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpiredPermit {
    /// Provider the permit belonged to.
    pub provider: ProviderId,
    /// Permit sequence number.
    pub seq: u64,
    /// Instant the permit was granted.
    pub granted_at_ns: i64,
    /// How long it had been outstanding when it was reclaimed.
    pub age_ns: i64,
}

#[derive(Clone, Debug)]
struct ProviderState {
    budget: Budget,
    /// Milli-tokens currently in the bucket.
    tokens_milli: i64,
    /// Instant the bucket was last credited.
    refilled_at_ns: i64,
    /// Outstanding permit sequence -> grant instant.
    in_flight: BTreeMap<u64, i64>,
    calls_today: u64,
    calls_this_month: u64,
    spent_this_month: Fixed,
}

/// Deterministic multi-provider budget ledger.
#[derive(Clone, Debug)]
pub struct BudgetLedger {
    providers: BTreeMap<ProviderId, ProviderState>,
    next_seq: u64,
    watermark_ns: i64,
}

impl BudgetLedger {
    /// Builds a ledger with every bucket full at `started_at_ns`.
    pub fn new(
        budgets: &BTreeMap<ProviderId, Budget>,
        started_at_ns: i64,
    ) -> Result<BudgetLedger, ProviderError> {
        let mut providers = BTreeMap::new();
        for (provider, budget) in budgets {
            budget.validate(provider)?;
            let zero = Fixed::new(0, budget.monthly_cost_cap.scale())?;
            providers.insert(
                provider.clone(),
                ProviderState {
                    budget: *budget,
                    tokens_milli: capacity_milli(budget)?,
                    refilled_at_ns: started_at_ns,
                    in_flight: BTreeMap::new(),
                    calls_today: 0,
                    calls_this_month: 0,
                    spent_this_month: zero,
                },
            );
        }
        Ok(BudgetLedger {
            providers,
            next_seq: 0,
            watermark_ns: started_at_ns,
        })
    }

    /// Requests permission to call `provider` at `now_ns` for `priority` work.
    ///
    /// All gates are evaluated before any of them is charged, so a refusal
    /// never consumes a rate token. They are checked in [`BudgetKind::ALL`]
    /// order, which makes the reported `kind` deterministic when more than one
    /// is exhausted.
    ///
    /// An unknown provider is reported **before** the clock moves: a typo must
    /// not advance the ledger's watermark.
    pub fn try_acquire(
        &mut self,
        provider: &ProviderId,
        priority: BudgetPriority,
        now_ns: i64,
    ) -> Result<Permit, ProviderError> {
        if !self.providers.contains_key(provider) {
            return Err(ProviderError::UnknownProvider(provider.to_string()));
        }
        if now_ns < self.watermark_ns {
            return Err(ProviderError::ClockWentBackward {
                now_ns,
                previous_ns: self.watermark_ns,
            });
        }
        self.watermark_ns = now_ns;
        let seq = self.next_seq;
        let state = self
            .providers
            .get_mut(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))?;
        state.refill(now_ns)?;

        let projected_spend = add_money(state.spent_this_month, state.budget.cost_per_request)?;
        let consumption_pct = state.consumption_pct(&projected_spend)?;
        for kind in BudgetKind::ALL {
            let hit = match kind {
                BudgetKind::PriorityFloor => priority
                    .consumption_ceiling_pct()
                    .is_some_and(|ceiling| consumption_pct > ceiling),
                BudgetKind::RatePerSec => state.tokens_milli < MILLI,
                BudgetKind::Concurrent => {
                    state.in_flight.len() as u64 >= u64::from(state.budget.concurrent)
                }
                BudgetKind::DailyQuota => state.calls_today >= state.budget.daily_quota,
                BudgetKind::MonthlyQuota => state.calls_this_month >= state.budget.monthly_quota,
                BudgetKind::MonthlyCost => {
                    projected_spend.raw() > state.budget.monthly_cost_cap.raw()
                }
            };
            if hit {
                return Err(ProviderError::Exhausted {
                    provider: provider.to_string(),
                    kind,
                });
            }
        }

        state.tokens_milli -= MILLI;
        state.calls_today += 1;
        state.calls_this_month += 1;
        state.spent_this_month = projected_spend;
        state.in_flight.insert(seq, now_ns);
        self.next_seq += 1;
        Ok(Permit {
            provider: provider.clone(),
            seq,
            granted_at_ns: now_ns,
        })
    }

    /// Returns a concurrency slot.
    ///
    /// Releasing an unknown or already-released permit is an error: accepting
    /// it would free a slot that is still occupied.
    pub fn release(&mut self, permit: &Permit) -> Result<(), ProviderError> {
        let state = self
            .providers
            .get_mut(&permit.provider)
            .ok_or_else(|| ProviderError::UnknownProvider(permit.provider.to_string()))?;
        if state.in_flight.remove(&permit.seq).is_none() {
            return Err(ProviderError::UnknownPermit {
                provider: permit.provider.to_string(),
                seq: permit.seq,
            });
        }
        Ok(())
    }

    /// Reclaims every permit outstanding for longer than `ttl_ns` and reports
    /// what was reclaimed, oldest first.
    pub fn expire(
        &mut self,
        now_ns: i64,
        ttl_ns: i64,
    ) -> Result<Vec<ExpiredPermit>, ProviderError> {
        if ttl_ns < 0 {
            return Err(ProviderError::NegativeWindow {
                what: "permit ttl_ns",
                value: ttl_ns,
            });
        }
        let mut expired = Vec::new();
        for (provider, state) in &mut self.providers {
            let stale: Vec<(u64, i64)> = state
                .in_flight
                .iter()
                .filter(|(_, granted)| now_ns.saturating_sub(**granted) > ttl_ns)
                .map(|(seq, granted)| (*seq, *granted))
                .collect();
            for (seq, granted_at_ns) in stale {
                state.in_flight.remove(&seq);
                expired.push(ExpiredPermit {
                    provider: provider.clone(),
                    seq,
                    granted_at_ns,
                    age_ns: now_ns.saturating_sub(granted_at_ns),
                });
            }
        }
        expired.sort_by_key(|permit| (permit.granted_at_ns, permit.seq));
        Ok(expired)
    }

    /// Age of every outstanding permit for `provider`, oldest first.
    pub fn in_flight_ages(
        &self,
        provider: &ProviderId,
        now_ns: i64,
    ) -> Result<Vec<i64>, ProviderError> {
        let mut ages: Vec<i64> = self
            .state(provider)?
            .in_flight
            .values()
            .map(|granted| now_ns.saturating_sub(*granted))
            .collect();
        ages.sort_unstable_by(|left, right| right.cmp(left));
        Ok(ages)
    }

    /// Starts a new quota day for every provider.
    pub fn begin_day(&mut self) {
        for state in self.providers.values_mut() {
            state.calls_today = 0;
        }
    }

    /// Starts a new billing month for every provider: both the call counter
    /// and the spend counter.
    pub fn begin_month(&mut self) -> Result<(), ProviderError> {
        for state in self.providers.values_mut() {
            state.calls_this_month = 0;
            state.spent_this_month = Fixed::new(0, state.budget.monthly_cost_cap.scale())?;
        }
        Ok(())
    }

    /// Calls charged to `provider` in the current quota day.
    pub fn calls_today(&self, provider: &ProviderId) -> Result<u64, ProviderError> {
        Ok(self.state(provider)?.calls_today)
    }

    /// Calls charged to `provider` in the current billing month.
    pub fn calls_this_month(&self, provider: &ProviderId) -> Result<u64, ProviderError> {
        Ok(self.state(provider)?.calls_this_month)
    }

    /// Spend charged to `provider` in the current billing month.
    pub fn spent_this_month(&self, provider: &ProviderId) -> Result<Fixed, ProviderError> {
        Ok(self.state(provider)?.spent_this_month)
    }

    /// Permits currently outstanding for `provider`.
    pub fn in_flight(&self, provider: &ProviderId) -> Result<usize, ProviderError> {
        Ok(self.state(provider)?.in_flight.len())
    }

    fn state(&self, provider: &ProviderId) -> Result<&ProviderState, ProviderError> {
        self.providers
            .get(provider)
            .ok_or_else(|| ProviderError::UnknownProvider(provider.to_string()))
    }
}

impl ProviderState {
    /// Consumption of the **tightest** period budget, in percent, as it would
    /// stand after this call: daily calls, monthly calls and monthly spend.
    ///
    /// A free provider (`monthly_cost_cap == 0` with a `0` price) has no cost
    /// dimension, so only the call quotas count.
    fn consumption_pct(&self, projected_spend: &Fixed) -> Result<u64, ProviderError> {
        let daily = u128::from(self.calls_today)
            .checked_add(1)
            .ok_or(ProviderError::Overflow("budget consumption"))?;
        let monthly = u128::from(self.calls_this_month)
            .checked_add(1)
            .ok_or(ProviderError::Overflow("budget consumption"))?;
        let daily_pct = u64::try_from(daily * 100 / u128::from(self.budget.daily_quota))
            .map_err(|_| ProviderError::Overflow("budget consumption"))?;
        let monthly_pct = u64::try_from(monthly * 100 / u128::from(self.budget.monthly_quota))
            .map_err(|_| ProviderError::Overflow("budget consumption"))?;
        let quota_pct = daily_pct.max(monthly_pct);
        let cap = self.budget.monthly_cost_cap.raw();
        if cap <= 0 {
            return Ok(quota_pct);
        }
        let spend = i128::from(projected_spend.raw()).max(0);
        let cost_pct = u64::try_from(spend * 100 / i128::from(cap))
            .map_err(|_| ProviderError::Overflow("budget consumption"))?;
        Ok(quota_pct.max(cost_pct))
    }

    /// Credits the bucket for the elapsed time, carrying the sub-token
    /// remainder in `refilled_at_ns` so the long-run rate is exactly
    /// `req_per_sec` rather than drifting down with every partial call.
    fn refill(&mut self, now_ns: i64) -> Result<(), ProviderError> {
        let capacity = capacity_milli(&self.budget)?;
        let elapsed = i128::from(now_ns) - i128::from(self.refilled_at_ns);
        if elapsed <= 0 {
            return Ok(());
        }
        let rate_milli_per_sec = i128::from(self.budget.req_per_sec) * i128::from(MILLI);
        let gain = elapsed * rate_milli_per_sec / NS_PER_SEC;
        if gain <= 0 {
            return Ok(());
        }
        let consumed_ns = gain * NS_PER_SEC / rate_milli_per_sec;
        let tokens = i128::from(self.tokens_milli) + gain;
        if tokens >= i128::from(capacity) {
            self.tokens_milli = capacity;
            self.refilled_at_ns = now_ns;
            return Ok(());
        }
        self.tokens_milli =
            i64::try_from(tokens).map_err(|_| ProviderError::Overflow("budget refill"))?;
        self.refilled_at_ns = self
            .refilled_at_ns
            .checked_add(
                i64::try_from(consumed_ns).map_err(|_| ProviderError::Overflow("budget refill"))?,
            )
            .ok_or(ProviderError::Overflow("budget refill"))?;
        Ok(())
    }
}

fn capacity_milli(budget: &Budget) -> Result<i64, ProviderError> {
    i64::from(budget.req_per_sec)
        .checked_mul(MILLI)
        .ok_or(ProviderError::Overflow("budget capacity"))
}

fn add_money(left: Fixed, right: Fixed) -> Result<Fixed, ProviderError> {
    if left.scale() != right.scale() {
        return Err(ProviderError::InconsistentScale {
            what: "budget money",
            left: left.scale(),
            right: right.scale(),
        });
    }
    let raw = left
        .raw()
        .checked_add(right.raw())
        .ok_or(ProviderError::Overflow("budget spend"))?;
    Ok(Fixed::new(raw, left.scale())?)
}
