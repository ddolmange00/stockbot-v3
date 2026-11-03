//! Playbooks of the setup pairs (`plan/impl/STR-32-playbooks.md` §2, rule
//! [`PLAYBOOK_RULE`]): which playbook — arm, trigger, confirmation, order,
//! invalidation and management — a `STRUCTURE.SETUPS` pair is traded by, and
//! which `SETUP_SCENARIO_FACTORY_V2` variant draws its scenario.
//!
//! | playbook | pairs (STR-32 §2) | factory variant |
//! |---|---|---|
//! | `PB-PULL` swing pullback, laddered | C1 · C2 ×2 · C3 · C4 · C5 · C6 · D1 · D2 · D3 · E3 T3·T6 · E4 · C7 · C8 · D4 | [`Variant::Pull`] |
//! | `PB-BRK` base breakout (VCP included) | A1 · A2 · A3 ×4 · A4 · A5 T2·T3 · A6 · A7 · A8 · A9 · E5 | [`Variant::Brk`] |
//! | `PB-BRK-PB` pullback after a breakout | the `PB-BRK` pairs, once the D1 close confirmed the breakout | [`Variant::BrkPb`] |
//! | `PB-RET` retest | B1 · B2 | [`Variant::Ret`] |
//! | `PB-REV` reversal | E1 (S10) · E2 · F4 | [`Variant::Rev`] |
//! | `PB-EVT` event | F1 T1 · F2 T4 · F3 T6 | none — `SETUP_SCENARIO_FACTORY_V1` as before |
//! | `PB-MOM` intraday momentum | no setup pair: the intraday discovery rule (`INTRADAY_MOMENTUM_V1`, STR-32 §3) | [`Variant::Mom`] |
//!
//! Two pairs the §2 table does not place, placed here (c2 2026-10-13, for the
//! lead to confirm): `A4_TIGHT_AFTER_MOVE` (a line cross over a tight range
//! after a move) is a breakout, `PB-BRK`; `E2_FAILED_BREAKDOWN` (a close back
//! over a broken low) is a reversal, `PB-REV`. `D3_DOWNTREND_SUPPORT_LADDER`
//! is listed under both `PB-PULL` and `PB-REV` in §2; it is a resting support
//! ladder (T4), so it is `PB-PULL` here.
//!
//! Rule `playbook.2026-10-18.1` (`plan/impl/FLOW-1018.md` §1-2): the five pairs of setup rule
//! `scan-setups.2026-10-18.8` — C7 (Fibonacci 0.618), C8 (fair-value gap) and D4 (trendline) are
//! resting pullback ladders, `PB-PULL`; E5 (the early uptrend's break of structure, a line cross)
//! is `PB-BRK`; F4 (the adverse-news absorption reclaim, a close back over the absorption's high)
//! is `PB-REV`.
//!
//! The playbook is a property of the pair alone: [`of_pair`] reads no market
//! state. `PB-BRK-PB` is not a pair's first playbook — the same breakout pair
//! moves to it once its breakout is confirmed (the scan's decision, WP3 U3).
//!
//! **Filtering (정민님 2026-10-13 03:0x, STR-32 §0-1).** Each playbook filters
//! on one defining condition and one confirmation; every other condition of the
//! §2 table is recorded on the decision row, never gating.

use stock_data::screen::setups::Timing;

pub mod ai_selection;
pub mod earnings;
pub mod pm;
pub mod profile;
pub mod score;
pub mod story;
pub mod tp1;

/// Rule version of this module (bump on any change of the table).
pub const PLAYBOOK_RULE: &str = "playbook.2026-10-18.1";

/// A playbook of STR-32 §2.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Playbook {
    /// `PB-PULL`: swing pullback, legs resting on evidence bands.
    Pull,
    /// `PB-BRK`: base breakout — 2026-10-28: a resting limit inside the base under the pivot
    /// (the pre-breakout entry, `factory::v2`), the print-at-pivot entry gone.
    Brk,
    /// `PB-BRK-PB`: the first light-volume pullback after a confirmed breakout.
    BrkPb,
    /// `PB-RET`: a retest of a broken level.
    Ret,
    /// `PB-REV`: a spring or failed breakdown reclaimed.
    Rev,
    /// `PB-EVT`: disclosure and gap events.
    Evt,
    /// `PB-MOM`: intraday momentum (STR-32 §3).
    Mom,
}

impl Playbook {
    /// Every playbook, in the §2 table's order.
    pub const ALL: [Playbook; 7] = [
        Playbook::Pull,
        Playbook::Brk,
        Playbook::BrkPb,
        Playbook::Ret,
        Playbook::Rev,
        Playbook::Evt,
        Playbook::Mom,
    ];

    /// Stable code (`PB_PULL`), the decision rows' spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Playbook::Pull => "PB_PULL",
            Playbook::Brk => "PB_BRK",
            Playbook::BrkPb => "PB_BRK_PB",
            Playbook::Ret => "PB_RET",
            Playbook::Rev => "PB_REV",
            Playbook::Evt => "PB_EVT",
            Playbook::Mom => "PB_MOM",
        }
    }

    /// The `SETUP_SCENARIO_FACTORY_V2` variant drawing this playbook's
    /// scenario; `None` for `PB-EVT`, which keeps `SETUP_SCENARIO_FACTORY_V1`.
    pub const fn variant(self) -> Option<Variant> {
        match self {
            Playbook::Pull => Some(Variant::Pull),
            Playbook::Brk => Some(Variant::Brk),
            Playbook::BrkPb => Some(Variant::BrkPb),
            Playbook::Ret => Some(Variant::Ret),
            Playbook::Rev => Some(Variant::Rev),
            Playbook::Evt => None,
            Playbook::Mom => Some(Variant::Mom),
        }
    }
}

/// `SETUP_SCENARIO_FACTORY_V2`'s variants (`lifecycle::factory_v2`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Variant {
    /// `E` = the setup's line (leg 1), legs on evidence bands, `X` = the
    /// deepest leg's band low − buffer (the setup's `X` without bands).
    Pull,
    /// `E` = the pivot, `X` = the last contraction or base low.
    Brk,
    /// `E` = the top of the breakout band, `X` = the band's low − buffer.
    BrkPb,
    /// `E` = the level, `X` = under the level by the confirm buffer.
    Ret,
    /// `E` = the reclaim line, `X` = the spring low − buffer.
    Rev,
    /// `E` = the ORB high or the VWAP reclaim close, `X` = the M3 swing low or
    /// VWAP − buffer (`MomentumAnchor`).
    Mom,
}

impl Variant {
    /// Stable code, the provenance's spelling.
    pub const fn code(self) -> &'static str {
        match self {
            Variant::Pull => "PULL",
            Variant::Brk => "BRK",
            Variant::BrkPb => "BRK_PB",
            Variant::Ret => "RET",
            Variant::Rev => "REV",
            Variant::Mom => "MOM",
        }
    }
}

/// The PB-EVT package versions whose lots the playbook PM (`pm`, PM-BRK) manages though they
/// pin the setup factory V1 — PB-EVT has no V2 variant (`UNSUPPORTED_PLAYBOOK`). Lead 46 C3
/// review 3, decision (a): a new version, so the lots opened under 1.0.0 keep the V4 ladder
/// they were opened with and the management change is a new trial (the fingerprint's PM
/// axis takes `pm::PM_RULE`). 1.1.1 = 1.1.0 with the D1 warmup 60 and the W1 warmup 12 (lead 6e
/// 2026-10-14), managed alike; 1.2.0 = 1.1.1 in the V6 package round (FLOW-1018 §1-4 · §1-9: the
/// setup type table, and S08's T4 entry hold), managed alike; 1.3.0 = 1.2.0 in FIX-1025 C6(d)'s
/// V2-pin round (`SWING_INVALIDATION_LADDER_V2`: H6's pullback-low pyramid among them), managed
/// alike; 1.4.0 = 1.3.0 with the stock grade gate declared (`[entry] stock_grades`, 2026-10-28),
/// managed alike; 1.5.0 = 1.4.0 with `hard_stop_cushion_atr` 1.0 (the 10-29 cushion round, the
/// lead's PM-2), managed alike.
pub const EVT_PLAYBOOK_PM_PACKAGES: [(&str, &str); 12] = [
    ("S07_EVENT_GAP_FILL", "1.1.0"),
    ("S07_EVENT_GAP_FILL", "1.1.1"),
    ("S07_EVENT_GAP_FILL", "1.2.0"),
    ("S07_EVENT_GAP_FILL", "1.3.0"),
    ("S07_EVENT_GAP_FILL", "1.4.0"),
    ("S07_EVENT_GAP_FILL", "1.5.0"),
    ("S08_EVENT_CONTINUATION", "1.1.0"),
    ("S08_EVENT_CONTINUATION", "1.1.1"),
    ("S08_EVENT_CONTINUATION", "1.2.0"),
    ("S08_EVENT_CONTINUATION", "1.3.0"),
    ("S08_EVENT_CONTINUATION", "1.4.0"),
    ("S08_EVENT_CONTINUATION", "1.5.0"),
];

/// Whether `ir`'s lots are managed by the playbook PM variants (`pm`): a package that pins
/// `SETUP_SCENARIO_FACTORY_V2`, or a version of [`EVT_PLAYBOOK_PM_PACKAGES`].
pub fn playbook_pm(ir: &crate::ir::NormalizedStrategyIr) -> bool {
    ir.scenario
        .policy_refs
        .iter()
        .any(|pin| pin.id == crate::registry::policy::SETUP_SCENARIO_FACTORY_V2)
        || EVT_PLAYBOOK_PM_PACKAGES
            .iter()
            .any(|(id, version)| ir.identity.strategy_id == *id && ir.identity.version == *version)
}

/// The playbook and trigger timing a support scenario is traded by (TRADING-PIPELINE §7-3: its
/// coordinates' `SupportRevision` codes, lead 46 2026-10-13); `None` for a pair's own scenario,
/// and for codes this build does not know (the pair's own then — never a guess).
pub fn support_of(
    coordinates: &stock_domain::scenario::ScenarioCoordinates,
) -> Option<(Playbook, Timing)> {
    let support = coordinates.support()?;
    let playbook = Playbook::ALL
        .into_iter()
        .find(|playbook| playbook.code() == support.playbook)?;
    let timing = [
        Timing::OpenRange,
        Timing::LineCross,
        Timing::CloseConfirm,
        Timing::LimitAtLine,
        Timing::SignalBar,
        Timing::AtClose,
    ]
    .into_iter()
    .find(|timing| timing.code() == support.timing)?;
    Some((playbook, timing))
}

/// The wait label the pullback packages declare (`S03S_SWING_PULLBACK_BUY`,
/// `S06_SWING_TREND_FOLLOW`, `S12_STRUCTURE_PULLBACK` — `strategies/packages/*/strategy.toml`
/// `[scenario.coordinates] wait_label`, `plan/impl/STR-31-setups.md` §2): what a `PB-PULL` limit on
/// `T4` waits under.
pub const SUPPORT_WAIT_LABEL: &str = "SUPPORT_WAIT";

/// The wait label of a support band's scenario (TRADING-PIPELINE §7-3, OVERHAUL-1103 O-5): one
/// traded as `PB-PULL` on `T4` waits as the pullback it is, [`SUPPORT_WAIT_LABEL`] — never under its
/// pair's own label (017890's support pullback showed `BREAKOUT_WAIT`). `None` for the pair's own
/// scenario, a pre-breakout line among them (`SupportRevision::is_band`), and for a band traded by
/// another playbook or timing: the package's label stands.
pub fn support_wait_label(
    support: &stock_domain::scenario::SupportRevision,
) -> Option<&'static str> {
    (support.is_band()
        && support.playbook == Playbook::Pull.code()
        && support.timing == Timing::LimitAtLine.code())
    .then_some(SUPPORT_WAIT_LABEL)
}

/// The playbook a `(setup, timing)` pair is traded by (module doc table);
/// `None` for a pair the catalog does not emit.
pub fn of_pair(setup: &str, timing: Timing) -> Option<Playbook> {
    let playbook = match setup {
        "C1_HOLY_GRAIL"
        | "C2_EMA10_PULLBACK"
        | "C2_EMA21_PULLBACK"
        | "C3_SMA50_FIRST_TOUCH"
        | "C4_SUPPORT_ZONE"
        | "C5_H2_PULLBACK"
        | "C6_SURGE_PULLBACK"
        | "D1_BOX_BOTTOM"
        | "D2_CONFLUENCE_ZONE"
        | "D3_DOWNTREND_SUPPORT_LADDER"
        | "E3_CRR_RECLAIM"
        | "E4_RSI2_OVERSOLD"
        | "C7_FIB_618_RETRACE"
        | "C8_FVG_FILL"
        | "D4_TRENDLINE_SUPPORT" => Playbook::Pull,
        "A1_52W_HIGH"
        | "A2_BOX_BREAKOUT"
        | "A3_CUP_HANDLE"
        | "A3_VCP"
        | "A3_DOUBLE_BOTTOM"
        | "A3_FLAT_BASE"
        | "A4_TIGHT_AFTER_MOVE"
        | "A5_HIGH_TIGHT_FLAG"
        | "A6_DONCHIAN_20"
        | "A7_DONCHIAN_55"
        | "A8_STAGE2_WEEKLY"
        | "A9_CONVERGING_LINES"
        | "E5_EARLY_UPTREND_BOS" => Playbook::Brk,
        "B1_PIVOT_RETEST" | "B2_FLIP_RETEST" => Playbook::Ret,
        "E1_SPRING" | "E2_FAILED_BREAKDOWN" | "F4_ADVERSE_ABSORB_RECLAIM" => Playbook::Rev,
        "F1_EPISODIC_PIVOT" | "F2_POST_GAP_PULLBACK" | "F3_GAPDOWN_RECLAIM" => Playbook::Evt,
        _ => return None,
    };
    stock_data::screen::setups::SETUP_TIMINGS
        .contains(&(setup, timing))
        .then_some(playbook)
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_data::screen::setups::SETUP_TIMINGS;

    #[test]
    fn every_emitted_pair_has_one_playbook() {
        for (setup, timing) in SETUP_TIMINGS {
            let playbook = of_pair(setup, timing);
            assert!(playbook.is_some(), "{setup} {timing:?}");
            assert_ne!(playbook, Some(Playbook::Mom), "{setup}: Mom has no pair");
            assert_ne!(
                playbook,
                Some(Playbook::BrkPb),
                "{setup}: BrkPb is reached, not given"
            );
        }
    }

    #[test]
    fn a_pair_the_catalog_does_not_emit_has_none() {
        assert_eq!(of_pair("C3_SMA50_FIRST_TOUCH", Timing::LineCross), None);
        assert_eq!(of_pair("Z9_UNKNOWN", Timing::LimitAtLine), None);
    }

    #[test]
    fn the_table_rows() {
        assert_eq!(of_pair("A3_VCP", Timing::LineCross), Some(Playbook::Brk));
        assert_eq!(
            of_pair("A5_HIGH_TIGHT_FLAG", Timing::CloseConfirm),
            Some(Playbook::Brk)
        );
        assert_eq!(
            of_pair("B2_FLIP_RETEST", Timing::LimitAtLine),
            Some(Playbook::Ret)
        );
        assert_eq!(
            of_pair("E1_SPRING", Timing::CloseConfirm),
            Some(Playbook::Rev)
        );
        assert_eq!(
            of_pair("D3_DOWNTREND_SUPPORT_LADDER", Timing::LimitAtLine),
            Some(Playbook::Pull)
        );
        assert_eq!(
            of_pair("E3_CRR_RECLAIM", Timing::AtClose),
            Some(Playbook::Pull)
        );
        assert_eq!(
            of_pair("F1_EPISODIC_PIVOT", Timing::OpenRange),
            Some(Playbook::Evt)
        );
        assert_eq!(Playbook::Evt.variant(), None);
        assert_eq!(Playbook::Mom.variant(), Some(Variant::Mom));
    }
}
