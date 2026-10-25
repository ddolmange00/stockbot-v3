//! The columns the feature layer supplies (`docs/research/2026-10-14-feature-predicates.md` §1–§4,
//! with de's S4d invalid conditions and S4f state codes): each one's name (the published key where
//! one exists — `atr_14`, `tick_rvol`, `res1_*`), what its cells hold, how it is made, and the input
//! its `INPUT_*` causes name (the reason registry's `inputs.toml`).
//!
//! Every comparison of a predicate is the judgment layer's definition; a column here is a value, a
//! state code, or a kernel's verdict on an order pattern the guard language cannot write.

/// The scale a number column's values are at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberScale {
    /// The subject's price scale (prices, price distances).
    Price,
    /// The subject's price scale plus this many decimals (a mean of prices: a price compares with
    /// it as with the exact mean, not with a mean rounded to the tick).
    PriceFiner(u8),
    /// A fixed number of decimals (ratios, scores).
    Decimals(u8),
    /// UTC nanoseconds (instants, ages).
    Nanos,
}

/// What a column's cells hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKind {
    /// A number per subject.
    Number(NumberScale),
    /// A Kleene truth per subject.
    Bool,
    /// A code per subject, of the closed set when one is given (`None` = free text, for an
    /// explanation only — no predicate reads it).
    Code(Option<&'static [&'static str]>),
}

/// How a column is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provision {
    /// A value of the instrument's lanes or facts (the predicate table's `F`).
    Value,
    /// A value over a window a subject's anchor starts (`F·닻`).
    Anchored,
    /// A kernel's verdict on an order pattern (`F·커널`).
    Kernel,
    /// A state of a source, as a code of its closed set.
    State,
}

/// One column of the catalogue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColumnSpec {
    /// Its name — the identifier the judgment layer's definitions and tables read.
    pub name: &'static str,
    /// What its cells hold.
    pub kind: ColumnKind,
    /// How it is made.
    pub provision: Provision,
    /// The input its `INPUT_*` causes name (`inputs.toml`).
    pub input: &'static str,
    /// The other columns it is computed from (the plan's edges, [`crate::plan`]).
    pub reads: &'static [&'static str],
    /// What it is, in one line.
    pub meaning: &'static str,
}

const fn col(
    name: &'static str,
    kind: ColumnKind,
    provision: Provision,
    input: &'static str,
    reads: &'static [&'static str],
    meaning: &'static str,
) -> ColumnSpec {
    ColumnSpec {
        name,
        kind,
        provision,
        input,
        reads,
        meaning,
    }
}

use ColumnKind::{Bool, Code, Number};
use NumberScale::{Decimals, Nanos, Price, PriceFiner};
use Provision::{Anchored, Kernel, State, Value};

const PRICE: ColumnKind = Number(Price);

/// The decimals the session VWAP keeps past the instrument's price scale.
pub const VWAP_EXTRA_DECIMALS: u8 = 6;

/// The execution truth's states (de S4f).
pub const TRUTH_STATES: &[&str] = &[
    "MATCHED",
    "LAPSED",
    "MISSING",
    "DIVERGED",
    "RECOVERING",
    "UNREADABLE",
];
/// The quote's states, in the order they are decided: future, age, quality (de S4f).
pub const QUOTE_STATES: &[&str] = &["USABLE", "ABSENT", "AHEAD", "STALE", "UNHEALTHY"];
/// The volatility interruption's states (`vi_hold`'s `ViUnknown` kept as they are, de S4f).
pub const VI_STATES: &[&str] = &[
    "ACTIVE",
    "RESUMING",
    "CLEAR",
    "NO_SOURCE",
    "NO_OBSERVATION",
    "STALE",
    "UNREADABLE",
    "LAKE_UNREADABLE",
];
/// The KR designation verdict's kinds (`kr_status::Designation`), and the reader's two unobserved
/// answers (the gate's `observed: false` — de's Replay exemption reads them).
pub const DESIGNATION_STATES: &[&str] =
    &["BLOCKED", "CLEAR", "UNKNOWN", "NO_SOURCE", "NO_OBSERVATION"];
/// The A11 entry gate's verdicts (`stock_strategy::disclosure::EntryGate`).
pub const DISCLOSURE_GATES: &[&str] = &["CLEAR", "BLOCKED", "UNKNOWN"];
/// The breakout detectors (`stock_data::structure::breakout::Detector`).
pub const BREAKOUT_DETECTORS: &[&str] = &["MOMENTUM_52W", "RECTANGLE"];

/// Every column the layer supplies, by section of the predicate table.
pub const CATALOGUE: &[ColumnSpec] = &[
    // ── §1 price and structure ──
    col(
        "mark",
        PRICE,
        Value,
        "quote",
        &[],
        "the last trade of actionable quality at the subject's price scale and session (received ≤ now)",
    ),
    col(
        "mark_raw",
        PRICE,
        Value,
        "quote",
        &[],
        "the last trade whatever its quality (arms the protective deadline on an unactionable breach)",
    ),
    col(
        "mark_actionable",
        Bool,
        Value,
        "quote",
        &[],
        "the last trade is of actionable quality, at the subject's scale and session",
    ),
    col(
        "close_window_print",
        PRICE,
        Value,
        "quote",
        &[],
        "the close-window print (KR closing auction + VI 2 min, US after 15:55 ET)",
    ),
    col(
        "close_window_print_actionable",
        Bool,
        Value,
        "quote",
        &[],
        "a close-window print exists and is of actionable quality",
    ),
    col(
        "m15_close",
        PRICE,
        Value,
        "bars_m15",
        &[],
        "the latest completed M15 bar's close",
    ),
    col(
        "m15_high_since_judged",
        PRICE,
        Anchored,
        "bars_m15",
        &[],
        "the highest M15 high after last_judged_m15_end_ns",
    ),
    col(
        "d1_close",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "the latest completed D1 bar's close",
    ),
    col(
        "ema10_d1",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "the D1 EMA10 to the latest completed bar (the PM switch's fast line)",
    ),
    col(
        "ema20_d1",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "the D1 EMA20 to the latest completed bar (the PM overheat line's base)",
    ),
    col(
        "ema21_d1",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "the D1 EMA21 to the latest completed bar (the PM switch's slow line)",
    ),
    col(
        "ema50_d1",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "the D1 EMA50 to the latest completed bar (FIX-1025 H6: the pyramid's trend)",
    ),
    col(
        "trigger_close",
        PRICE,
        Value,
        "bars_trigger",
        &[],
        "the latest completed trigger-timeframe bar's close",
    ),
    col(
        "atr_14",
        PRICE,
        Value,
        "bars_d1",
        &[],
        "FEATURE.atr_14: the D1 ATR14 (Wilder), live",
    ),
    col(
        "res1_ready",
        Bool,
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1 is ready",
    ),
    col(
        "res1_occurred_ns",
        Number(Nanos),
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1's occurrence",
    ),
    col(
        "res1_lo",
        PRICE,
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1's low edge, at the lot's price scale (when res1_ready)",
    ),
    col(
        "res1_hi",
        PRICE,
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1's high edge, at the lot's price scale (when res1_ready)",
    ),
    col(
        "res1_strength",
        Number(NumberScale::Decimals(3)),
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1's strength, scale 3 (when res1_ready)",
    ),
    col(
        "res1_id",
        Code(None),
        Value,
        "structure_confluence",
        &[],
        "STRUCTURE.CONFLUENCE res1's band id (af; the zone machine's same-band test, when res1_ready)",
    ),
    col(
        "m5_reclaim_band",
        Bool,
        Kernel,
        "bars_m5",
        &["atr_14"],
        "confirm::reclaim of the broken band confirmed on the latest M5 bar (M1 roll-up, session grid)",
    ),
    col(
        "m5_reclaim_protected",
        Bool,
        Kernel,
        "bars_m5",
        &["atr_14"],
        "confirm::reclaim of a held playbook lot's protected zone confirmed on any M5 bar since it was taken (FLOW-1018 §1-6)",
    ),
    col(
        "pullback_since_last_add_or_tp1",
        Bool,
        Anchored,
        "bars_trail",
        &[],
        "a higher confirmed trail low since the TP1 guard or the latest add after it (FLOW-1018 §1-7 pyramid guard 2)",
    ),
    col(
        "wide_up_bars_3",
        Bool,
        Kernel,
        "bars_d1",
        &["atr_14"],
        "the last three completed D1 bars each wide (range >= 1.5 ATR14) and closed in their top quarter (FLOW-1018 §1-7 overheat)",
    ),
    col(
        "pullback_low_d1",
        PRICE,
        Anchored,
        "bars_d1",
        &["atr_14"],
        "FIX-1025 H6: the low of the D1 pullback since the lot's latest add (else its first fill) - the lowest low after the highest high since, at least 0.75 ATR14 under it",
    ),
    col(
        "pullback_low_confirmed",
        Bool,
        Anchored,
        "bars_d1",
        &["atr_14", "ema20_d1"],
        "FIX-1025 H6: that pullback's low confirmed on the latest completed D1 bar - the first up bar after the low closing over its previous bar's high, or the low's own bar a lower-wick rebound closing up over EMA20 or the entry line",
    ),
    col(
        "m5_reclaim_protected_failed",
        Bool,
        Kernel,
        "bars_m5",
        &["atr_14"],
        "that reclaim invalidated: an M5 close under the zone's floor came first, so it can never confirm (FLOW-1018 §1-6)",
    ),
    col(
        "breakout_failed",
        Bool,
        Kernel,
        "bars_m15",
        &[],
        "confirm::failed_breakout(M15, breakout_bar, pivot, buffer) confirmed",
    ),
    col(
        "trail_close",
        PRICE,
        Anchored,
        "bars_trail",
        &[],
        "the trail lane's last completed close since the first fill (the PM variant's: PB-MOM's M3 on the fill day, then M15; M3 = M1 rolled on the UTC grid, whole buckets)",
    ),
    col(
        "trail_high_before_last",
        PRICE,
        Anchored,
        "bars_trail",
        &[],
        "the trail lane's highest high since the first fill, before its last bar",
    ),
    col(
        "trail_swing_low",
        PRICE,
        Anchored,
        "bars_trail",
        &[],
        "the trail lane's last confirmed fractal low begun since the first fill (k = pivot_bars)",
    ),
    col(
        "pullback_high",
        PRICE,
        Anchored,
        "bars_d1",
        &[],
        "the highest high of the last 10 completed D1 bars ending at or before the first fill (fewer when fewer)",
    ),
    col(
        "pullback_high_broken",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "PM-PULL's add: the last trail close since the fill over the pullback high, the one before it (since the fill) not; a lone bar breaks on its close",
    ),
    col(
        "brk_pb_reclaim",
        Bool,
        Kernel,
        "bars_m1",
        &["atr_14"],
        "PM-BRK's add: after the fill, the M5 (M1 rolled, UTC grid) reclaim of pivot ± ⌊ATR/2⌋ from its first touch, confirmed on the latest bar",
    ),
    col(
        "ext_low_session",
        PRICE,
        Anchored,
        "bars_ext",
        &[],
        "the extended session's lowest minute with volume (NXT, US pre/after)",
    ),
    col(
        "ext_low_present",
        Bool,
        Anchored,
        "bars_ext",
        &["ext_low_session"],
        "the extended session has a traded minute",
    ),
    col(
        "ext_low_ns",
        Number(Nanos),
        Anchored,
        "bars_ext",
        &[],
        "the start of the minute that set ext_low_session (the earliest of equal lows)",
    ),
    col(
        "tick_rvol",
        Number(Decimals(4)),
        Value,
        "session_activity",
        &[],
        "SESSION.ACTIVITY tick_rvol (this session, actionable quality, available ≤ now)",
    ),
    col(
        "session_structure_low_m3",
        PRICE,
        Anchored,
        "bars_m1",
        &[],
        "the first session's latest confirmed M3 fractal low (M1 roll-up), else its M3 low",
    ),
    // ── §2 data and market state ──
    col(
        "truth_state",
        Code(Some(TRUTH_STATES)),
        State,
        "broker_truth",
        &[],
        "the broker reconciliation of the account × instrument",
    ),
    col(
        "quote_state",
        Code(Some(QUOTE_STATES)),
        State,
        "quote",
        &[],
        "the quote's state (STALE past quote_max_age 30 s, a column-key parameter)",
    ),
    col(
        "market_event_age_ns",
        Number(Nanos),
        Value,
        "market_event",
        &[],
        "now − the last material market event (the request grade's threshold is the definition's)",
    ),
    col(
        "vi_state",
        Code(Some(VI_STATES)),
        State,
        "vi_state",
        &[],
        "the volatility interruption's state (RESUMING within vi_resume_ns 60 s of CLEAR, a column-key parameter)",
    ),
    col(
        "designation_state",
        Code(Some(DESIGNATION_STATES)),
        State,
        "kr_designation",
        &[],
        "the KR designation verdict's kind",
    ),
    // ── §3 entry ──
    col(
        "setup_arm",
        Bool,
        Kernel,
        "bars_trigger",
        &["after_breakout_now"],
        "the setup kernel's arm (PE::decide on V2 packages - a resting limit at E decides without an intraday bar - SE::arm_fire otherwise) on the price lane",
    ),
    col(
        "setup_fire",
        Bool,
        Kernel,
        "bars_trigger",
        &["after_breakout_now"],
        "the setup kernel's fire (a V2 fire past the chase cap held back)",
    ),
    col(
        "entry_chase_exceeded",
        Bool,
        Kernel,
        "bars_trigger",
        &["after_breakout_now"],
        "the entry verdict (PB-MOM's, else the setup table's) held its fire back for the chase cap",
    ),
    col(
        "setup_x_broken",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "SE::x_broken (daily ground): since ready a D1 close under X less the buffer or a D1 low at H, or a price-lane low at or under H",
    ),
    col(
        "x_close_broken_since_ready",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "discovery's close leg: a D1 bar begun after ready closed under X less the buffer on X's scale (close·10⁴ < X·(10⁴−b))",
    ),
    col(
        "after_breakout_now",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "breakout_confirmed(E, detected_ns, D1 bars completed now); the PB-BRK pair is the definition's",
    ),
    col(
        "after_breakout_at_ready",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "breakout_confirmed over the D1 bars ended by ready_ns; the PB-BRK pair is the definition's",
    ),
    col(
        "trigger_break_first",
        Bool,
        Kernel,
        "bars_trigger",
        &[],
        "scan weakened_link: the trigger lane's last completed bar is the first to close under the break line since the touch (E, from ready_ns)",
    ),
    col(
        "mom_arm",
        Bool,
        Kernel,
        "bars_trigger",
        &[],
        "PE MOM's arm: a close at or over E since the anchor (observation − timeframe width)",
    ),
    col(
        "mom_fire",
        Bool,
        Kernel,
        "bars_trigger",
        &[],
        "PE MOM: a close at or over E since the anchor (observation − timeframe width)",
    ),
    col(
        "mom_x_broken",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "SE::x_broken on the price lane cut at ready (no M15 merge) and D1: a D1 close under X less the buffer, or a low at or under H",
    ),
    col(
        "in_starter_band",
        Bool,
        Kernel,
        "quote",
        &[],
        "SL::decide_starter_band (the approach side an axis parameter)",
    ),
    col(
        "score_table",
        Bool,
        Value,
        "score",
        &["after_breakout_now"],
        "the candidate's playbook (support's, else the pair's, PB-BRK confirmed = PB-BRK-PB) has a score table",
    ),
    col(
        "score_known",
        Bool,
        Value,
        "score",
        &["after_breakout_now"],
        "the score card read a row (ScoreCard::scored)",
    ),
    col(
        "score_enters",
        Bool,
        Value,
        "score",
        &["after_breakout_now"],
        "the score card's grade is above D (ScoreCard::enters)",
    ),
    col(
        "score_ppm",
        Number(Decimals(0)),
        Value,
        "score",
        &["after_breakout_now"],
        "the playbook score over the known rows (stock_strategy::playbook::score), ppm",
    ),
    col(
        "score_coverage_ppm",
        Number(Decimals(0)),
        Value,
        "score",
        &["after_breakout_now"],
        "the share of the score's weight its known rows carry, ppm",
    ),
    // ── §4 new ──
    col(
        "vwap_turnover_session",
        Number(PriceFiner(VWAP_EXTRA_DECIMALS)),
        Value,
        "session_activity",
        &[],
        "the session VWAP from turnover totals missing no bar (Healthy only)",
    ),
    col(
        "detection_live",
        Bool,
        Value,
        "discovery",
        &[],
        "a HEALTHY discovery fact with breakout_detected, level > 0, a known detector, 0 < detected_at ≤ occurred",
    ),
    col(
        "breakout_detector",
        Code(Some(BREAKOUT_DETECTORS)),
        Value,
        "discovery",
        &["detection_live"],
        "the live detection's detector",
    ),
    col(
        "setup_pair_live",
        Bool,
        Value,
        "structure_setups",
        &[],
        "STRUCTURE.SETUPS / SETUPS_M15 judged and naming the rule's (setup, timing) pair (with detection_live: the discovery row's signal)",
    ),
    col(
        "adverse_disclosure",
        Bool,
        Kernel,
        "disclosures",
        &[],
        "disclosure::exit_trigger_polled since the entry date (the six exit categories; KR the DART snapshot and poll, US the 8-Ks over the SEC receipts)",
    ),
    col(
        "disclosure_freeze",
        Bool,
        Kernel,
        "disclosures",
        &[],
        "disclosure::freeze_trigger_polled since the entry date (감자·유증: the lot's new legs freeze)",
    ),
    col(
        "held_brk_setup_fired",
        Bool,
        Kernel,
        "structure_setups",
        &[],
        "FLOW-1018 §1-8: the held lot's instrument's judged STRUCTURE.SETUPS names a breakout-family pair (A* · E5 · B1 · B2) that fired, its E over the lot's average and its X over the lot's stop",
    ),
    col(
        "held_absorb_fired",
        Bool,
        Kernel,
        "structure_setups",
        &[],
        "FLOW-1018 §1-5 rule 4: the held lot's instrument's judged STRUCTURE.SETUPS names F4_ADVERSE_ABSORB_RECLAIM fired - the absorption reclaim confirmed (its quality gate the judge's)",
    ),
    col(
        "adverse_reduce_filing",
        Bool,
        Kernel,
        "disclosures",
        &[],
        "disclosure::reduce_trigger_polled since the entry date, without the filings the lot trimmed on (FLOW-1018 §1-5: 감자·불성실공시·유증·CB/BW → a third)",
    ),
    col(
        "disclosure_gate",
        Code(Some(DISCLOSURE_GATES)),
        State,
        "disclosures",
        &[],
        "A11 for new risk (disclosure::entry_gate_polled over the 90-day window): CLEAR, BLOCKED or UNKNOWN",
    ),
    // ── the values PB-MOM and PB-EVT freeze (de's levels take the frozen value, else these) ──
    col(
        "fill_bar_low",
        PRICE,
        Anchored,
        "bars_m1",
        &[],
        "PB-MOM: the low of the completed M1 bar the first fill fell in",
    ),
    col(
        "gap_midpoint",
        PRICE,
        Anchored,
        "bars_d1",
        &[],
        "PB-EVT: the midpoint of the latest gap open of the D1 bars ended at or before the first fill",
    ),
    // ── the invalidation conditions (de S4d; the kernels of composition/invalid.rs, one implementation) ──
    col(
        "invalid_brk_b2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &["atr_14"],
        "PB-BRK B2: within the window after the breakout bar a D1 close under the pivot, none before over pivot + 1 ATR",
    ),
    col(
        "invalid_brkpb_p2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "PB-BRK-PB P2: the pullback volume ratio over its limit",
    ),
    col(
        "invalid_ret_p2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "PB-RET P2: the pullback volume ratio over its limit",
    ),
    col(
        "invalid_ret_p3_condition",
        Bool,
        Kernel,
        "bars_m15",
        &[],
        "PB-RET P3: the last P3 M15 closes since the fill under the level less the buffer, X unbroken",
    ),
    col(
        "invalid_pull_l1_condition",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "PB-PULL L1: a confirmed lower low under the average after the fill",
    ),
    col(
        "invalid_pull_l2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &["atr_14"],
        "PB-PULL L2: the pullback depth over its ATR multiple (the open legs are the definition's)",
    ),
    col(
        "invalid_rev_r2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &[],
        "PB-REV R2: R2 D1 bars after the fill and none closed over the range low",
    ),
    col(
        "invalid_mom_m2_condition",
        Bool,
        Kernel,
        "bars_m15",
        &["vwap_turnover_session", "tick_rvol"],
        "PB-MOM M2: the last M15 bar since the fill under the VWAP with the session RVOL under its minimum",
    ),
    col(
        "invalid_evt_e2_condition",
        Bool,
        Kernel,
        "bars_d1",
        &["gap_midpoint"],
        "PB-EVT E2: the last D1 bar since the fill closed under the gap midpoint",
    ),
];

/// The column named `name`.
pub fn spec(name: &str) -> Option<&'static ColumnSpec> {
    CATALOGUE.iter().find(|spec| spec.name == name)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_name_is_once_an_identifier_and_reads_only_catalogued_columns() {
        let mut seen = BTreeSet::new();
        for spec in CATALOGUE {
            assert!(seen.insert(spec.name), "{} twice", spec.name);
            let mut bytes = spec.name.bytes();
            assert!(
                bytes.next().is_some_and(|b| b.is_ascii_lowercase())
                    && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "{} is no identifier",
                spec.name
            );
            for read in spec.reads {
                assert!(spec_exists(read), "{} reads unknown {read}", spec.name);
            }
            assert!(!spec.input.is_empty() && !spec.meaning.is_empty());
        }
    }

    fn spec_exists(name: &str) -> bool {
        spec(name).is_some()
    }

    #[test]
    fn state_columns_carry_closed_code_sets_and_kernels_are_truths() {
        for spec in CATALOGUE {
            match spec.provision {
                Provision::Kernel => assert_eq!(spec.kind, ColumnKind::Bool, "{}", spec.name),
                Provision::State => {
                    assert!(matches!(spec.kind, ColumnKind::Code(_)), "{}", spec.name)
                }
                Provision::Value | Provision::Anchored => {}
            }
        }
        assert_eq!(
            spec("truth_state").map(|s| s.kind),
            Some(ColumnKind::Code(Some(TRUTH_STATES)))
        );
    }

    #[test]
    fn the_breakout_detectors_are_the_kernels() {
        let kernel: Vec<&str> = stock_data::structure::breakout::Detector::ALL
            .into_iter()
            .map(|detector| detector.code())
            .collect();
        assert_eq!(kernel, BREAKOUT_DETECTORS);
    }
}
