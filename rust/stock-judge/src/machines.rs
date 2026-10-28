//! The machines the shipped tables are for (design §3, `strategies/judge`): each a state enum
//! and a [`Machine`] whose id is its table document's `machine` and whose states are the
//! table's spellings. The host decides with these, and [`crate::tableset::TableSet`] loads one
//! table for each.

use crate::table::Machine;

macro_rules! machine {
    (
        $(#[$doc:meta])*
        $name:ident, $state:ident, $id:literal,
        [$($(#[$variant_doc:meta])* $variant:ident),+ $(,)?]
    ) => {
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name;

        #[doc = concat!("The states of the `", $id, "` machine.")]
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum $state {
            $($(#[$variant_doc])* $variant),+
        }

        impl Machine for $name {
            const ID: &'static str = $id;
            type State = $state;

            fn states() -> &'static [(&'static str, $state)] {
                &[$((stringify!($variant), $state::$variant)),+]
            }
        }
    };
}

machine!(
    /// A held lot's exits (design appendix C): the protective triggers, the discretionary
    /// exits, the closing judgement of `X`.
    Exit, ExitState, "exit",
    [
        /// Held, no exit decided.
        Holding,
        /// `X` broke on the close under the average: EXIT_BY_AVG_STOP_LOSS kept until it goes.
        XBrokenLoss,
        /// `X` broke on the close at or over the average: EXIT_BY_AVG_TAKE_PROFIT kept.
        XBrokenProfit,
        /// A starter lot whose scenario closed invalidated: its exit wanted until a sell goes.
        StarterExitWanted,
        /// FLOW-1018 §1-7 '구현 10-18 — 프로필': a strong band's confirmed rejection at a profit:
        /// the whole lot's take-profit (EXIT_BAND_REJECT_TAKE_PROFIT) kept until it goes.
        BandRejected,
    ]
);

machine!(
    /// A held lot's extended-session breach (design appendix C, ext_step).
    Extended, ExtendedState, "extended",
    [
        /// No breach waiting (a breach the account orders in asks its sell on every
        /// observation until one goes).
        Quiet,
        /// A breach the account cannot order in: judged again at the regular open.
        BreachedUnorderable,
    ]
);

machine!(
    /// A held lot's management (design appendix B): the V4 ladder and the playbook variants.
    Pm, PmState, "pm",
    [
        /// The one state: everything it keeps is memory.
        Live,
    ]
);

machine!(
    /// The zone's resistance side (design appendix A).
    ZoneResist, ZoneResistState, "zone.resist",
    [
        /// No band watched.
        Idle,
        /// A band near, watched.
        Watching,
        /// The watched band touched.
        Touched,
    ]
);

machine!(
    /// The band the zone broke (design appendix A).
    ZoneSupport, ZoneSupportState, "zone.support",
    [
        /// No band broken.
        None,
        /// A band broken.
        Broken,
        /// The broken band retested.
        Retested,
    ]
);

machine!(
    /// The add a zone event asks for (design appendix A).
    ZoneAdd, ZoneAddState, "zone.add",
    [
        /// No add pending.
        None,
        /// The breakout's add pending.
        PendingBreakout,
        /// The retest's add pending.
        PendingRetest,
    ]
);

machine!(
    /// A held playbook lot's core invalidation (map B.3).
    Invalid, InvalidState, "invalid",
    [
        /// The one state: the conditions taken are its recorded codes.
        Watching,
    ]
);

machine!(
    /// One rung of a lot - a leg, the main entry, a pyramid add - or the lot's own entry
    /// (design appendix D); its state is the reducer's rung status.
    Ladder, RungState, "ladder",
    [
        /// Planned, no order.
        Planned,
        /// Its order works.
        Working,
        /// A cancel asked.
        CancelPending,
        /// Filled.
        Filled,
        /// Ended by the venue (expired, cancelled).
        Reaped,
        /// Written off.
        Discarded,
    ]
);

machine!(
    /// A lot's re-arm latch (map C7.3, C10.1).
    LadderRearm, LadderRearmState, "ladder.rearm",
    [
        /// Legs may be re-armed.
        On,
        /// Off for good: a kill engaged on the lot.
        OffKill,
        /// Off for good: the candidate's scenario closed.
        OffScenarioClosed,
    ]
);

machine!(
    /// One request through the gates (map I).
    Gate, GateState, "gate",
    [
        /// Judged fresh.
        Requested,
        /// A trigger held for its broker truth.
        HeldTruth,
    ]
);

machine!(
    /// A candidate's entry (design appendix G; the kernel table of lifecycle/entry.rs at
    /// 96f3731d4, which `step_entry` was): the scan decides it on a view.
    Entry, EntryState, "entry",
    [
        /// Watched.
        Watch,
        /// Armed.
        Armed,
        /// Triggered: capital, execution and management take over.
        Triggered,
        /// Its order pending.
        OrderPending,
        /// Its lot active.
        Active,
    ]
);

machine!(
    /// A candidate's or a held lot's scenario: its one writer (design appendix E).
    Scenario, ScenarioState, "scenario",
    [
        /// The scenario as composed.
        Own,
        /// Revised to its breakout's pullback.
        BrkPb,
        /// Revised to a support band.
        Support,
        /// Closed.
        Closed,
    ]
);

machine!(
    /// A candidate identity (design appendix E).
    Candidate, CandidateState, "candidate",
    [
        /// No open candidate for the identity.
        Absent,
        /// Discovered.
        Discovered,
        /// Observed, no scenario yet.
        Observing,
        /// A scenario attached.
        ScenarioReady,
        /// Closed.
        Closed,
    ]
);

machine!(
    /// One sized request in an account's arbitration (design appendix F).
    Arbitration, ArbitrationState, "arbitration",
    [
        /// The one state.
        Requested,
    ]
);

machine!(
    /// FLOW-1018 §1-7 (정민님 2026-10-18 #7; lead T1.7 decision: one lot, the TP1 guard): a
    /// playbook lot's TP1 — its lines drawn once at the first bar after the fill (the host), its
    /// guard set at the first actionable print at or over TP1.
    Tp1, Tp1State, "pm.tp1",
    [
        /// No TP lines drawn yet.
        Unset,
        /// TP1 and TP2 drawn, TP1 not reached.
        Set,
        /// TP1 reached while a sale or a buy of the lot worked: the guard waits (recorded with
        /// its cause) and is set on the first print it no longer works.
        Deferred,
        /// The guard set (the reducer's `Tp1GuardSet`).
        Guarded,
        /// No guard: TP1 reached with fewer than two shares, or the lines could not be drawn.
        Waived,
        /// FLOW-1018 §1-7 '구현 10-18 — 프로필': a day lot's TP1 reached — the whole lot's stop
        /// raised to the TP1 line (no guard: every share leaves at the line).
        Lined,
        /// 2026-10-29 (the lead's PM-1, the YouTube rulebook): TP1 reached — the lot's first
        /// partial (a swing lot's third, a day lot's half) is the exit table's on its next bar
        /// (`x14s`, `x14d`) and the rest's stop goes to break-even once it sold. Since then a touch
        /// sets no guard and raises no line (`Guarded`, `Lined` and `Deferred` are older lots').
        PartDue,
    ]
);
