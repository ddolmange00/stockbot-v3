//! Deterministic drain order across the priority classes
//! (`aibrain/intake/IN-0021.md`, `plan/OPS.md` OPS-15).
//!
//! # The order
//!
//! Strict priority, highest class first: P0 → P1 → P2 → P3 → P4. Inside a class
//! the order is `stock_domain::time::OrderingKey` and nothing else — not the
//! event id, not arrival — so the same event tape drains in the same order
//! whether it was pushed in sequence, shuffled, or produced by several threads:
//! "같은 priority 내부 ordering 은 OrderingKey 로만 결정하고 OS thread wake-up
//! 순서에 맡기지 않는다" (`IN-0021`).
//!
//! # The starvation budget
//!
//! `IN-0021` asks for two different things and the difference is the whole
//! design:
//!
//! > starvation budget 을 둔다. P4/P5 가 영구 굶지 않도록 **최대 지연을 계측**
//! > 하되 P0~P2 안전성은 침해하지 않는다.
//!
//! So safety is absolute and the budget is a measurement, not a licence to
//! preempt. The kernel implements exactly that:
//!
//! * **A pending P0, P1 or P2 event is never passed over.** The budget cannot
//!   fire while any of the three holds work — not once, not after any amount of
//!   waiting.
//! * **The budget only rearranges P3 and P4 relative to each other.** When
//!   every higher class is idle and P4 has yielded to P3
//!   [`StarvationBudget::max_consecutive_higher`] times in a row while holding
//!   work, P4 is served once ahead of P3.
//! * **When the higher classes stay busy, P3 and P4 simply wait** and
//!   [`StarvationStats::max_wait_events`] grows. That number *is* the deliverable
//!   `IN-0021` asks for: the maximum delay, measured and displayed, so a
//!   deployment can see the starvation instead of trading safety away to hide
//!   it. It is tracked for every class, P0~P2 included.
//!
//! [`StarvationBudget::never`] switches the P3/P4 rearrangement off entirely.
//! Choosing the number is a runtime-configuration decision, not a kernel one —
//! there is deliberately no default here.

use crate::error::RuntimeError;
use crate::event::EngineEvent;
use crate::queue::{Admit, BoundedQueue, CoalesceIdentity, Overload, PriorityClass, QueueStats};

/// How long a low-priority class may be passed over before it is served once
/// out of turn.
#[derive(
    Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct StarvationBudget {
    max_consecutive_higher: u32,
}

impl StarvationBudget {
    /// Builds a budget. Zero is refused: it would mean "serve the lowest class
    /// first", which inverts the priority order instead of bounding it.
    pub fn new(max_consecutive_higher: u32) -> Result<StarvationBudget, RuntimeError> {
        if max_consecutive_higher == 0 {
            return Err(RuntimeError::invalid(
                "StarvationBudget.max_consecutive_higher",
                "must be greater than zero",
            ));
        }
        Ok(StarvationBudget {
            max_consecutive_higher,
        })
    }

    /// A budget that never fires: pure strict priority, with P4 given no
    /// rearrangement ahead of P3 at all. Safety is unaffected either way — the
    /// budget can never reach P0~P2.
    pub const fn never() -> StarvationBudget {
        StarvationBudget {
            max_consecutive_higher: u32::MAX,
        }
    }

    /// The configured bound.
    pub const fn max_consecutive_higher(self) -> u32 {
        self.max_consecutive_higher
    }
}

/// What the priority order cost each class.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct StarvationStats {
    /// Per class (indexed by [`PriorityClass::index`]): the largest number of
    /// consecutive services of *other* classes ever observed while this class
    /// held work. This is the "최대 지연" `IN-0021` asks to measure, in events.
    pub max_wait_events: [u64; PriorityClass::COUNT],
    /// Per class: how many times the budget served this class out of turn,
    /// ahead of a higher class that had work.
    pub forced_services: [u64; PriorityClass::COUNT],
    /// Per class: how many envelopes were handed to a consumer.
    pub services: [u64; PriorityClass::COUNT],
}

/// The five in-process queues plus the drain order over them.
pub struct Scheduler<P> {
    queues: [BoundedQueue<P>; 5],
    budget: StarvationBudget,
    waiting: [u32; PriorityClass::COUNT],
    stats: StarvationStats,
}

impl<P> Scheduler<P> {
    /// Builds a scheduler whose queues carry the capacities of `IMP-40` §3.
    pub fn new(budget: StarvationBudget) -> Result<Scheduler<P>, RuntimeError> {
        Ok(Scheduler {
            queues: [
                BoundedQueue::for_class(PriorityClass::Safety)?,
                BoundedQueue::for_class(PriorityClass::Execution)?,
                BoundedQueue::for_class(PriorityClass::Position)?,
                BoundedQueue::for_class(PriorityClass::HotMarket)?,
                BoundedQueue::for_class(PriorityClass::Scan)?,
            ],
            budget,
            waiting: [0; PriorityClass::COUNT],
            stats: StarvationStats::default(),
        })
    }

    /// Builds a scheduler from queues the caller tuned (OPS-15 ties queue bytes
    /// to the resource budget).
    ///
    /// Each queue must serve the class of its slot, in
    /// [`PriorityClass::IN_PROCESS`] order — a mis-slotted queue would make the
    /// scheduler route by one class and admit by another.
    pub fn from_queues(
        budget: StarvationBudget,
        queues: [BoundedQueue<P>; 5],
    ) -> Result<Scheduler<P>, RuntimeError> {
        for (slot, queue) in PriorityClass::IN_PROCESS.iter().zip(queues.iter()) {
            if queue.class() != *slot {
                return Err(RuntimeError::invalid(
                    "Scheduler.queues",
                    &format!("slot {slot} holds a {} queue", queue.class()),
                ));
            }
        }
        Ok(Scheduler {
            queues,
            budget,
            waiting: [0; PriorityClass::COUNT],
            stats: StarvationStats::default(),
        })
    }

    /// The configured starvation budget.
    pub const fn budget(&self) -> StarvationBudget {
        self.budget
    }

    /// The queue of `class`, or `None` for P5 (no in-process queue).
    pub fn queue(&self, class: PriorityClass) -> Option<&BoundedQueue<P>> {
        self.slot(class).and_then(|index| self.queues.get(index))
    }

    /// Mutable access — for pinning revisions
    /// ([`BoundedQueue::pin_revision`]) and for inspection.
    pub fn queue_mut(&mut self, class: PriorityClass) -> Option<&mut BoundedQueue<P>> {
        self.slot(class)
            .and_then(|index| self.queues.get_mut(index))
    }

    /// Metrics of one class's queue, or `None` for P5.
    pub fn queue_stats(&self, class: PriorityClass) -> Option<QueueStats> {
        self.queue(class).map(BoundedQueue::stats)
    }

    /// Fairness metrics.
    pub const fn starvation(&self) -> StarvationStats {
        self.stats
    }

    /// Envelopes queued across every class.
    pub fn len(&self) -> usize {
        self.queues.iter().map(BoundedQueue::len).sum()
    }

    /// Whether every queue is empty.
    pub fn is_empty(&self) -> bool {
        self.queues.iter().all(BoundedQueue::is_empty)
    }

    /// Routes an envelope to the queue of its own class.
    pub fn push(&mut self, event: EngineEvent<P>, bytes: u64) -> Result<Admit<P>, Overload<P>> {
        match self.slot(event.priority_class()) {
            Some(index) => self.queues[index].push(event, bytes),
            None => Err(Overload::OutOfProcess { event }),
        }
    }

    /// Routes a coalescible envelope (P3 market deltas) to its queue.
    pub fn push_coalescible(
        &mut self,
        event: EngineEvent<P>,
        bytes: u64,
        identity: CoalesceIdentity,
    ) -> Result<Admit<P>, Overload<P>> {
        match self.slot(event.priority_class()) {
            Some(index) => self.queues[index].push_coalescible(event, bytes, identity),
            None => Err(Overload::OutOfProcess { event }),
        }
    }

    /// Serves one envelope: strict priority, with the starvation budget as the
    /// single exception.
    ///
    /// Named `next` because that is the name `IMP-40`'s scheduler contract
    /// uses. It is not `Iterator::next`: an iterator would have to hand out
    /// the class and the envelope while the scheduler keeps mutating its
    /// fairness counters, and the borrow would outlive the call.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Option<(PriorityClass, EngineEvent<P>)> {
        let (class, forced) = self.choose()?;
        let index = self.slot(class)?;
        let event = self.queues[index].pop()?;
        if forced {
            self.stats.forced_services[class.index()] += 1;
        }
        self.stats.services[class.index()] += 1;
        self.account(class);
        Some((class, event))
    }

    /// Drains everything, in order. Used by the goldens to prove that the whole
    /// tape comes out in one fixed sequence.
    pub fn drain(&mut self) -> Vec<(PriorityClass, EngineEvent<P>)> {
        let mut served = Vec::with_capacity(self.len());
        while let Some(next) = self.next() {
            served.push(next);
        }
        served
    }

    /// In-process slot of a class.
    fn slot(&self, class: PriorityClass) -> Option<usize> {
        match class {
            PriorityClass::Research => None,
            other => Some(other.index()),
        }
    }

    /// The class to serve next, and whether the budget forced it.
    fn choose(&self) -> Option<(PriorityClass, bool)> {
        let natural = PriorityClass::IN_PROCESS
            .into_iter()
            .find(|class| !self.queues[class.index()].is_empty())?;
        // `IN-0021`: the budget may not touch P0~P2. `natural` is the highest
        // class holding work, so the only state in which a forced service is
        // even considered is "P0, P1 and P2 are all empty and P3 is next" —
        // anything else returns the natural choice untouched and the waiting
        // classes keep accumulating measured delay instead.
        if natural != PriorityClass::HotMarket {
            return Some((natural, false));
        }
        let scan = PriorityClass::Scan;
        if !self.queues[scan.index()].is_empty()
            && self.waiting[scan.index()] >= self.budget.max_consecutive_higher()
        {
            return Some((scan, true));
        }
        Some((natural, false))
    }

    /// Resets the served class's wait counter and ages every other class that
    /// still holds work.
    fn account(&mut self, served: PriorityClass) {
        for class in PriorityClass::IN_PROCESS {
            let index = class.index();
            if class == served {
                self.waiting[index] = 0;
                continue;
            }
            if self.queues[index].is_empty() {
                continue;
            }
            self.waiting[index] = self.waiting[index].saturating_add(1);
            let waited = u64::from(self.waiting[index]);
            if waited > self.stats.max_wait_events[index] {
                self.stats.max_wait_events[index] = waited;
            }
        }
    }
}
