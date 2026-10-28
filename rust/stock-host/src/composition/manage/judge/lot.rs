//! A held lot as a subject of its machines (`exit` on a print, a bar, the clock, the close window
//! and an extended session's observation; `pm` on a bar; `extended` on an observation and the
//! first regular print): the event it is judged on and the host's arms for it — each predicate
//! the catalogue says the host supplies, one Rust expression over the lot's books, memory,
//! package and gates, and on a bar over the bar's facts (`bar::BarFacts`: the forecast, the V4
//! structure, the playbook variant). On an extended observation the subject is the lot in that
//! session (D7: KRX's and NXT's after-markets overlap and are judged apart).

use std::collections::BTreeMap;

use stock_data::calendar::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price, Qty};
use stock_execution::OrderSession;
use stock_features::{BrokenBand, DecisionPrice, Subject, SubjectAnchors, params};
use stock_judge::Cell;
use stock_judge::columns::{input_missing, input_unsupported};
use stock_position::policies::LotGeometry;
use stock_position::policies::giveback::{ReverseSignalInputs, should_reverse_signal_exit};
use stock_position::policies::ladder::{
    LadderParams, RaiseInputs, absorb_add_qty, average_cap, sized_add_within, structure_stage,
};
use stock_position::policies::pyramid::{PyramidInputs, PyramidRefusal, PyramidVerdict};
use stock_position::{PositionError, PositionPhase, RungKind, RungStatus, Sleeve, StrategyParams};
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::pm::{
    AddTrigger, Invalidation, MovingAverage, PYRAMID_ROOM_ATR_PPM, PYRAMID_UPPER_LIMIT_BPS,
    PmVariant,
};
use stock_strategy::playbook::profile::TradeProfile;

use super::super::{
    BreakoutBar, BreakoutMark, Cause, EXT_BREACH_ATR_PPM, Grid, InstrumentGates, ManagedLot,
    PmPackage, ProtectRequest, ZONE_APPROACH_ATR_PPM, ZONE_TP_MIN_STRENGTH_MILLI, ZoneBand,
    ZoneMemory, before_rebase, deadline_passed, fixed_statistic, human_line_above,
    ladder_legs_done, ladder_legs_filled, lot_playbook, lot_rule, playbook_risk, x_judged_on,
};
use super::bar::{BarFacts, EMPTY_LADDER_FACTS};
use super::close::CloseFacts;
use super::zone::{judged_band, same_band};
use super::{Family, FeatureRow, FeatureSubject, Number, StateArm, Truth, number, truth};

/// One held lot judged on one event.
pub(in crate::composition::manage) struct LotCtx<'a> {
    /// The lot.
    pub(super) lot: &'a ManagedLot,
    /// Its package.
    pub(super) package: &'a PmPackage,
    /// Its instrument's gates.
    pub(super) instrument: &'a InstrumentGates,
    /// The price the event carries (a print, a bar's close), when it carries one.
    pub(super) price: Option<DecisionPrice>,
    /// The observe step's LIVE-12 3b verdict: the event's price cannot be a trade on the lot's
    /// basis.
    pub(super) suspected: bool,
    /// A bar's facts, on a bar.
    pub(super) bar: Option<&'a BarFacts>,
    /// A closing judgement's facts, on the close window (and x10's on a bar).
    pub(super) close: Option<&'a CloseFacts>,
    /// The extended session observed, on an extended observation.
    pub(super) ext: Option<&'a ExtFacts>,
    /// The human protective command, on a command.
    pub(super) command: Option<&'a ProtectRequest>,
    /// The candidate's scenario ended invalidated (`true`) or otherwise, on its close.
    pub(super) invalidated: Option<bool>,
    /// The kill switch engages (`true`) or is released, on a kill.
    pub(super) kill: Option<bool>,
    /// The decision instant.
    pub(super) now: i64,
}

/// The extended session a lot is judged in (`ext_step`'s).
pub(in crate::composition::manage) struct ExtFacts {
    /// The session's kind (`extended_tape`'s names: `KRX_AFTER_MARKET`, `NXT_PRE` …).
    pub(super) kind: &'static str,
    /// Its order session; `None` for a kind no order session spells (`NXT_NOT_SUPPORTED`).
    pub(super) session: Option<OrderSession>,
    /// The lot's account takes orders in extended sessions (`AccountGates::extended_orders`;
    /// KIS 모의투자 does not — D6).
    pub(super) orders: bool,
}

/// The cause of a bar fact an arm reads and does not find (or cannot compute).
fn bars() -> String {
    input_missing("bars_trigger")
}

/// A V4 raise stage (`ladder::structure_stage`).
type Stage = fn(&RaiseInputs<'_>) -> Result<Option<Price>, PositionError>;

impl LotCtx<'_> {
    /// The package's §7-1 thresholds (a SWING grid).
    fn strategy(&self) -> Option<&StrategyParams> {
        match &self.package.grid {
            Grid::Swing(params) => Some(params),
            Grid::Accumulate => None,
        }
    }

    /// The structural ladder's thresholds (`SWING_PM_V4`).
    pub(super) fn v4(&self) -> Option<LadderParams> {
        self.strategy().and_then(|params| params.ladder)
    }

    /// The bar's facts.
    fn bar(&self) -> Cell<&BarFacts> {
        self.bar.ok_or_else(bars)
    }

    /// The closing judgement's facts.
    fn close(&self) -> Cell<&CloseFacts> {
        self.close.ok_or_else(|| input_missing("quote"))
    }

    /// The extended session's facts.
    fn ext(&self) -> Cell<&ExtFacts> {
        self.ext.ok_or_else(|| input_missing("bars_ext"))
    }

    /// The lot's ATR at entry on its stop's scale (`ext_step`: another scale is no ATR).
    fn ext_atr(&self) -> Option<Price> {
        let stop = self.lot.state.stop()?;
        self.lot
            .memory
            .atr_at_entry
            .filter(|atr| atr.scale() == stop.scale())
    }

    /// The lot's geometry at the event's price ([`LotGeometry::of`]): the memory's high water —
    /// this bar's already counted — and risk anchor.
    fn geometry(&self) -> Cell<Option<LotGeometry>> {
        let price = self.price.ok_or_else(|| input_missing("quote"))?;
        LotGeometry::of(
            &self.lot.state,
            price.price,
            self.lot.memory.high_water,
            self.lot.memory.risk_anchor,
        )
        .map_err(|_| input_unsupported("quote"))
    }

    /// Whether the V4 raise `stage` asks for its level (`walk_ladder`: the bar's structure, or
    /// none known).
    fn raise_ready(&self, stage: Stage) -> Cell<bool> {
        let bar = self.bar()?;
        let (Some(geometry), Some(params)) = (self.geometry()?, self.v4()) else {
            return Ok(false);
        };
        let facts = bar.ladder.unwrap_or(EMPTY_LADDER_FACTS);
        let mfe_numerator = geometry.mfe_numerator().map_err(|_| bars())?;
        let inputs = RaiseInputs {
            mark: geometry.mark,
            avg: geometry.entry,
            per_share_risk: geometry.per_share_risk,
            mfe_numerator,
            facts: &facts,
            params: &params,
        };
        stage(&inputs)
            .map(|level| level.is_some())
            .map_err(|_| bars())
    }

    /// An add's inputs on `geometry` (`walk_ladder`'s `PyramidInputs`): `None` without a pyramid
    /// book.
    pub(super) fn add_inputs(&self, geometry: &LotGeometry) -> Cell<Option<PyramidInputs>> {
        let bar = self.bar()?;
        let state = &self.lot.state;
        let Some(book) = state.pyramid_book() else {
            return Ok(None);
        };
        let shares = |raw: i64| Qty::new(raw, 0).map_err(|_| bars());
        Ok(Some(PyramidInputs {
            market: self.lot.market(),
            mark: geometry.mark,
            prior_high_water: geometry.high_water,
            entry: geometry.entry,
            per_share_risk: geometry.per_share_risk,
            current_stop: geometry.stop,
            qty_open: state.qty(),
            cost_basis: state.cost_basis(),
            risk_1r: state.initial_risk_1r(),
            base_qty: shares(book.base_qty)?,
            last_add_qty: book.last_add_qty.map(shares).transpose()?,
            adds_taken: book.adds_taken,
            lean: Some(bar.forecast.lean),
        }))
    }

    /// FIX-1025 H6: an add's inputs at the stop the pullback-low pyramid brings — the higher of
    /// the stop and `pyramid_pullback_stop` (pm `b5_pb` raises first; S30 decides the add again on
    /// the raised stop, which these inputs then are); `None` without a geometry or a pyramid book.
    fn pullback_add_inputs(&self, row: &FeatureRow<'_>) -> Cell<Option<PyramidInputs>> {
        let Some(geometry) = self.geometry()? else {
            return Ok(None);
        };
        let Some(mut inputs) = self.add_inputs(&geometry)? else {
            return Ok(None);
        };
        let level = super::levels::pyramid_pullback_stop(self, row)
            .ok_or_else(|| input_missing("pullback_low_d1"))?;
        if level.scale() != inputs.current_stop.scale() {
            return Err(input_unsupported("pullback_low_d1"));
        }
        if level.raw() > inputs.current_stop.raw() {
            inputs.current_stop = level;
        }
        Ok(Some(inputs))
    }

    /// The lot's geometry at the event's price, for the effector's add.
    pub(super) fn add_geometry(&self) -> Cell<Option<LotGeometry>> {
        self.geometry()
    }

    /// A person's lot: pinned to `HUMAN_MANUAL` (lead 10-18 — the system adds no risk to it).
    pub(super) fn human_manual(&self) -> bool {
        self.lot.state.pin().is_human_manual()
    }

    /// FLOW-1018 §1-5 rule 4: the filing the lot last trimmed on, with its trim's record.
    pub(super) fn absorb_trim(&self) -> Option<(&String, &super::super::AbsorbTrim)> {
        let filing = self.lot.memory.adverse_reduced.last()?;
        Some((filing, self.lot.memory.adverse_trims.get(filing)?))
    }

    /// FLOW-1018 §1-5 rule 4: the shares that trim sold, on today's basis (G2 audit MED 2), once
    /// it is done — the reducer reads the same (`PositionState::sold_now`); `None` without a trim
    /// whose sale registered and ended.
    pub(super) fn absorb_sold(&self) -> Option<i64> {
        let (_, trim) = self.absorb_trim()?;
        let order = stock_position::OrderId::new(trim.intent.clone()).ok()?;
        let (sold, done) = self.lot.state.sold_now(&order)?;
        done.then_some(sold.raw())
    }

    /// FLOW-1018 §1-5 rule 4: the absorption add's shares at the event's price over the stop in
    /// force (`absorb_add_qty`: at most the trim's sold shares, the open risk within the frozen
    /// 1R); `None` without the add's inputs or a trim that sold.
    pub(super) fn absorb_qty(&self) -> Cell<Option<i64>> {
        let Some(sold) = self.absorb_sold() else {
            return Ok(None);
        };
        let Some(geometry) = self.geometry()? else {
            return Ok(None);
        };
        let Some(inputs) = self.add_inputs(&geometry)? else {
            return Ok(None);
        };
        absorb_add_qty(&inputs, sold).map(Some).map_err(|_| bars())
    }

    /// FLOW-1018 §1-5 rule 4: what the absorption add answers — the filing the lot last trimmed
    /// on, the shares its trim sold, the reclaim's floor; `None` when one is missing.
    pub(super) fn absorb_grant(&self) -> Option<stock_position::AbsorbGrant> {
        if self.human_manual() {
            return None;
        }
        let (filing, trim) = self.absorb_trim()?;
        self.absorb_sold().filter(|sold| *sold > 0)?;
        let floor = super::levels::absorb_floor(self)?;
        Some(stock_position::AbsorbGrant {
            filing: filing.clone(),
            trim: stock_position::OrderId::new(trim.intent.clone()).ok()?,
            floor,
        })
    }

    /// The add's size and stop (`sized_add`) on the ladder's thresholds; `None` without them.
    fn sized(&self) -> Cell<Option<PyramidVerdict>> {
        let (Some(geometry), Some(params)) = (self.geometry()?, self.v4()) else {
            return Ok(None);
        };
        let Some(inputs) = self.add_inputs(&geometry)? else {
            return Ok(None);
        };
        // FLOW-1018 §1-7 pyramid guard 5: a playbook add is held to the average cap, as
        // `propose_playbook_add` sizes it.
        let cap = if self.bar()?.playbook.is_some() {
            Some(average_cap(&inputs).map_err(|_| bars())?)
        } else {
            None
        };
        sized_add_within(&inputs, &params, cap)
            .map(Some)
            .map_err(|_| bars())
    }

    /// A playbook variant's MFE in R as ppm (`pm::raise`): the high water — none yet: the
    /// average — over the plan's R; `None` without a defined R or off the lot's scale.
    fn playbook_mfe_ppm(&self) -> Option<i128> {
        let state = &self.lot.state;
        let average = state.avg_price();
        let risk = playbook_risk(state.initial_stop(), average)?;
        let high_water = self.lot.memory.high_water.unwrap_or(average);
        if risk.scale() != average.scale() || high_water.scale() != average.scale() {
            return None;
        }
        let risk = i128::from(risk.raw());
        (risk > 0)
            .then(|| (i128::from(high_water.raw()) - i128::from(average.raw())) * 1_000_000 / risk)
    }

    /// FLOW-1018 §1-7 '구현 10-18 — 프로필': the lot's management profile (`manage/profile.rs`; none
    /// before its first actionable bar, and for every lot that is no playbook lot).
    pub(super) fn profile(&self) -> Option<TradeProfile> {
        super::super::profile::lot_profile(self.lot)
    }

    /// The average plus the round trip a true break-even keeps (FLOW-1018 §1-6; the playbook
    /// variant's cost, rounded down as its old break-even level was); `None` for a lot that is
    /// no playbook lot on this bar.
    pub(super) fn true_breakeven_line(&self) -> Cell<Option<i128>> {
        let Some(playbook) = self.bar()?.playbook.as_ref() else {
            return Ok(None);
        };
        let average = i128::from(self.lot.state.avg_price().raw());
        Ok(Some(
            average + average * i128::from(playbook.breakeven_cost_bps) / 10_000,
        ))
    }

    /// The stop in force at or over the average plus the round trip — a true break-even.
    /// The trail lane's confirmed swing low (8f's `trail_swing_low`) at or over the average plus
    /// the round trip (a day lot's trail start once its TP lines are waived).
    fn trail_low_over_breakeven(&self, row: &FeatureRow<'_>) -> Cell<bool> {
        let (Some(low), Some(line)) = (row.number("trail_swing_low"), self.true_breakeven_line()?)
        else {
            return Ok(false);
        };
        Ok(low.scale() == self.lot.state.avg_price().scale() && i128::from(low.raw()) >= line)
    }

    fn true_breakeven_done(&self) -> Cell<bool> {
        let (Some(line), Some(stop)) = (self.true_breakeven_line()?, self.lot.state.stop()) else {
            return Ok(false);
        };
        Ok(stop.scale() == self.lot.state.avg_price().scale() && i128::from(stop.raw()) >= line)
    }

    /// The protected zone taken and open — neither used nor failed
    /// ([`super::super::ProtectedZone`]).
    fn protected_zone(&self) -> Option<(Price, Price, i64)> {
        self.lot
            .memory
            .protected_zone
            .as_ref()
            .filter(|zone| zone.open())
            .map(|zone| (zone.lo, zone.hi, zone.at_ns))
    }

    /// The pyramid book's adds taken.
    fn adds_taken(&self) -> Option<u32> {
        self.lot.state.pyramid_book().map(|book| book.adds_taken)
    }

    /// The lot's zone memory.
    fn zone(&self) -> Cell<&ZoneMemory> {
        self.lot
            .memory
            .zone
            .as_ref()
            .ok_or_else(|| input_missing("zone"))
    }

    /// The playbook the core invalidation reads the lot by (`invalid_step`'s): PB-BRK entered
    /// after its D1 confirmation is PB-BRK-PB.
    fn invalid_kind(&self) -> Option<Playbook> {
        let rule = lot_rule(&self.package.ladder?, self.lot)?;
        let kind = lot_playbook(self.lot, &rule)?;
        let confirmed = matches!(
            self.lot.memory.breakout,
            Some(BreakoutMark {
                bar: Some(BreakoutBar::AfterConfirmed),
                ..
            })
        );
        Some(if kind == Playbook::Brk && confirmed {
            Playbook::BrkPb
        } else {
            kind
        })
    }

    /// `it` is one of the lot's playbook's core invalidations.
    fn invalid_applies(&self, it: Invalidation) -> bool {
        self.invalid_kind()
            .is_some_and(|kind| Invalidation::of(kind).contains(&it))
    }

    /// The level `it` froze when it first held, and whether it held (the memory's held marks).
    pub(super) fn invalid_raise_or_taken(&self, it: Invalidation) -> (Option<Price>, bool) {
        let mark = self
            .lot
            .memory
            .invalid
            .as_ref()
            .and_then(|memory| memory.held.iter().find(|mark| mark.code == it.code()));
        (mark.and_then(|mark| mark.raise_to), mark.is_some())
    }

    /// The entry's cushion `X − H`: the zone's, else the entry structure low less the initial
    /// stop (`invalid_step`'s).
    pub(super) fn cushion(&self) -> Option<i64> {
        super::super::entry_cushion(self.lot)
    }

    /// The band the zone's resistance rows judge (`zone::judged_band`).
    fn band(&self, row: &FeatureRow<'_>) -> Cell<ZoneBand> {
        judged_band(self.lot, row).ok_or_else(|| input_missing("structure_confluence"))
    }
}

/// FLOW-1018 §1-7: what would make the reducer refuse the TP1 guard now (`Tp1GuardSet`) — the
/// lot not `OPEN` (a sale works), its entry or a leg working, an unknown buy — named for the
/// deferral's record; `None` when nothing does.
pub(super) fn tp1_guard_blocker(lot: &ManagedLot) -> Option<&'static str> {
    if lot.state.stop().is_none() {
        return Some("NO_STOP");
    }
    if lot.state.phase() != PositionPhase::Open {
        return Some("SALE_WORKING");
    }
    if lot
        .state
        .entry()
        .is_some_and(|entry| entry.status().is_open())
    {
        return Some("ENTRY_WORKING");
    }
    if lot
        .state
        .ladder()
        .rungs()
        .iter()
        .any(|rung| rung.status().is_open())
    {
        return Some("LEG_WORKING");
    }
    if lot.state.has_unknown_buy() {
        return Some("BUY_UNKNOWN");
    }
    if lot
        .state
        .exit_orders()
        .values()
        .any(|sale| sale.outstanding_raw() > 0)
    {
        return Some("SALE_WORKING");
    }
    None
}

impl Family for LotCtx<'_> {
    fn features(machine: &str, event: &str) -> &'static [&'static str] {
        match (machine, event) {
            // The level functions and the V4 add's overheat line (levels.rs, the pm arms).
            ("pm", "bar") => &[
                "atr_14",
                "ema10_d1",
                "ema20_d1",
                "ema21_d1",
                "trail_swing_low",
                // FIX-1025 H6: the pullback-low pyramid's stop (`pyramid_pullback_stop`).
                "pullback_low_d1",
            ],
            // The session low's minute (`ext_low_before_rebase`; the fact a sale names).
            ("exit" | "extended", "ext") => &["ext_low_ns"],
            // The band a watch takes and its approach (`zone::judged_band`, `band_lo_less_approach`).
            // The values the freeze event freezes (`entry_bar_low`, `gap_mid`).
            ("invalid", "freeze") => &["fill_bar_low", "gap_midpoint"],
            ("zone.resist" | "zone.support", "bar") => {
                &["res1_lo", "res1_hi", "res1_strength", "res1_id", "atr_14"]
            }
            _ => &[],
        }
    }

    #[allow(clippy::too_many_lines)]
    fn supplied(name: &str) -> Option<Truth<Self>> {
        match name {
            // ── the lot ──
            "deadline_passed" => truth(|c, _| Ok(deadline_passed(c.lot, c.now))),
            "price_suspected" => truth(|c, _| Ok(c.suspected)),
            "lot_holds_shares" => truth(|c, _| Ok(c.lot.state.qty().raw() > 0)),
            "lot_exiting_or_terminal" => truth(|c, _| {
                let phase = c.lot.state.phase();
                Ok(phase == PositionPhase::Exiting || phase.is_terminal())
            }),
            "accumulate_lot" => truth(|c, _| Ok(matches!(c.package.grid, Grid::Accumulate))),
            "ladder_lot" => truth(|c, _| Ok(c.lot.memory.ladder.is_some())),
            "x_model" => truth(|c, _| Ok(c.package.invalidation.is_some())),
            "ca_suspect_active" => truth(|c, _| Ok(c.lot.memory.ca_suspect_since.is_some())),
            // Lead decision 10-18: a person cancelled a system take-profit sale this session.
            "person_take_profit_held" => {
                truth(|c, _| Ok(super::super::profile::person_hold_today(c.lot, c.now)))
            }
            "playbook_lot" => truth(|c, _| {
                Ok(c.package
                    .ladder
                    .and_then(|spec| lot_rule(&spec, c.lot))
                    .is_some_and(|rule| lot_playbook(c.lot, &rule).is_some()))
            }),
            // ── exit on a bar: the failed breakout, the anticipatory stop ──
            "failed_breakout_applies" => truth(|c, _| {
                Ok(c.package.invalidation.is_some()
                    && c.lot.memory.breakout.is_some_and(|mark| mark.bar.is_some()))
            }),
            // 2026-10-29 (the position-management audit's #8): PB-BRK's failed breakout on a
            // completed D1 close (`d1_breakout_failed`).
            "breakout_failed_d1" => truth(|c, _| {
                Ok(super::super::d1_breakout_failed(
                    c.lot.memory.breakout.as_ref(),
                    c.bar()?.last_d1,
                    c.lot.memory.atr_at_entry,
                ))
            }),
            "bar_judgeable" => truth(|c, _| Ok(c.bar()?.judgeable)),
            "x_focus" => truth(|c, _| Ok(c.bar()?.x_focus)),
            "x_known" => truth(|c, _| Ok(c.lot.memory.entry_structure_lo.is_some())),
            "below_streak_ge_confirm" => {
                truth(|c, _| Ok(c.lot.memory.below_streak >= c.package.anticipatory.confirm))
            }
            // ── exit on the close window: the closing judgement of `X` (x_confirm_step) ──
            "in_close_judgement_span" => truth(|c, _| Ok(c.close()?.in_span)),
            "x_judged_once_a_day" => truth(|c, _| Ok(c.lot.market() == MarketId::Us)),
            "x_judged_today" => truth(|c, _| {
                Ok(c.close()?
                    .date
                    .is_some_and(|date| x_judged_on(&c.lot.memory, date)))
            }),
            "x_confirmed" => truth(|c, _| {
                let close = c.close()?;
                // A person's invalidation line's model, else the package's (owner ticket design
                // 2026-10-19, `x_line`).
                let Some((_, policy)) = super::super::x_line(c.lot, c.package) else {
                    return Ok(false);
                };
                Ok(c.lot.memory.x_confirm.is_some_and(|confirm| {
                    close.date == Some(confirm.date)
                        && confirm.broken
                        && confirm.closes_before.saturating_add(1) >= policy.confirm_bars
                }))
            }),
            "x_close_to_record" => truth(|c, _| Ok(c.close()?.x_close_to_record)),
            // 2026-10-28 (coordinator D, x10u): the settled D1 close does not break the X line by
            // its buffer; a closing judgement's X sell sold a share.
            "x_settled_close_holds" => truth(|c, _| {
                let Some(settled) = c.close()?.settled_close else {
                    return Ok(false);
                };
                let Some((x, policy)) = super::super::x_line(c.lot, c.package) else {
                    return Ok(false);
                };
                Ok(settled.scale() == x.scale()
                    && !super::super::x_broken(settled, x, policy.buffer_bps))
            }),
            "x_exit_sold_part" => truth(|c, _| Ok(super::super::x_exit_sold(c.lot))),
            // ── the re-arm latch on a kill (kill_step) ──
            "kill_engaged" => truth(|c, _| c.kill.ok_or_else(|| input_missing("kill"))),
            // ── exit on the candidate's close (candidate_closed_step) ──
            "scenario_invalidated" => {
                truth(|c, _| c.invalidated.ok_or_else(|| input_missing("candidate")))
            }
            // ── exit on a human command: the whole lot or more protects it, less reduces it ──
            "human_protect_full" => truth(|c, _| {
                let command = c.command.ok_or_else(|| input_missing("command"))?;
                Ok(command.quantity.raw() >= c.lot.state.qty().raw())
            }),
            "human_protect_partial" => truth(|c, _| {
                let command = c.command.ok_or_else(|| input_missing("command"))?;
                Ok(command.quantity.raw() < c.lot.state.qty().raw())
            }),
            // ── extended: an extended session's observation (ext_step) ──
            "atr_at_entry_known" => truth(|c, _| Ok(c.ext_atr().is_some())),
            "ext_session_known" => truth(|c, _| Ok(c.ext()?.session.is_some())),
            "account_orders_session" => truth(|c, _| Ok(c.ext()?.orders)),
            "ext_low_before_rebase" => truth(|c, row| {
                let at = row
                    .number("ext_low_ns")
                    .ok_or_else(|| input_missing("bars_ext"))?;
                Ok(before_rebase(c.lot, at.raw()))
            }),
            // ── pm: the V4 ladder (walk_ladder) ──
            "reverse_signal_fires" => truth(|c, _| {
                let bar = c.bar()?;
                let (Some(geometry), Some(params)) = (c.geometry()?, c.strategy()) else {
                    return Ok(false);
                };
                let structure_broken = c
                    .lot
                    .memory
                    .entry_structure_lo
                    .is_some_and(|level| geometry.mark.raw() < level.raw());
                let mfe_numerator = geometry.mfe_numerator().map_err(|_| bars())?;
                should_reverse_signal_exit(&ReverseSignalInputs {
                    lean: Some(bar.forecast.lean),
                    mfe_numerator,
                    per_share_risk: geometry.per_share_risk,
                    structure_broken,
                    forecast_axes: bar.forecast.axes,
                    min_mfe_r: params.reverse_signal_min_mfe_r,
                    min_axes: params.reverse_signal_min_axes,
                })
                .map_err(|_| bars())
            }),
            "structure_raise_ready" => truth(|c, _| c.raise_ready(structure_stage)),
            "pyramid_enabled" => {
                truth(|c, _| Ok(c.bar()?.pyramid_on && c.lot.state.pyramid_book().is_some()))
            }
            "sleeve_swing" => truth(|c, _| Ok(c.lot.state.sleeve() == Sleeve::Swing)),
            "adds_lt_max" => truth(|c, _| {
                Ok(c.v4()
                    .zip(c.adds_taken())
                    .is_some_and(|(params, taken)| taken < params.max_adds))
            }),
            "stop_ge_avg" => truth(|c, _| {
                Ok(c.lot
                    .state
                    .stop()
                    .is_some_and(|stop| stop.raw() >= c.lot.state.avg_price().raw()))
            }),
            "new_high_close_and_mark" => truth(|c, _| {
                let bar = c.bar()?;
                let Some(geometry) = c.geometry()? else {
                    return Ok(false);
                };
                Ok(bar.ladder.and_then(|facts| facts.add).is_some_and(|add| {
                    let high = add.prior_swing_high.raw();
                    add.daily_close.raw() > high && geometry.mark.raw() > high
                }))
            }),
            "overheat_known" => truth(|_, row| {
                Ok(row.number("ema20_d1").is_some() && row.number("atr_14").is_some())
            }),
            "add_qty_ge_1" => truth(|c, _| {
                Ok(c.sized()?.is_some_and(|verdict| {
                    !matches!(
                        verdict,
                        PyramidVerdict::Refused(PyramidRefusal::AddQtyBelowOne)
                    )
                }))
            }),
            "projected_stop_lt_mark" => truth(|c, _| {
                Ok(c.sized()?
                    .is_some_and(|verdict| matches!(verdict, PyramidVerdict::Add { .. })))
            }),
            // ── pm: the playbook variants (pm::raise) ──
            "pb_risk_defined" => truth(|c, _| {
                Ok(playbook_risk(c.lot.state.initial_stop(), c.lot.state.avg_price()).is_some())
            }),
            // ── FLOW-1018 §1-7: the TP1 guard ──
            "tp1_guard_set" => truth(|c, _| Ok(c.lot.state.tp1_guard().is_some())),
            "tp1_guard_stop_selling" => truth(|c, _| {
                Ok(c.lot
                    .state
                    .tp1_guard()
                    .and_then(|guard| guard.order())
                    .and_then(|order| c.lot.memory.exits.get(order.as_str()))
                    .is_some_and(|ticket| {
                        ticket.cause == Cause::Tp1GuardStop && ticket.order.working()
                    }))
            }),
            // ── owner ticket design 2026-10-19: a person's higher stop lines (exit x3h) ──
            "human_lines_set" => truth(|c, _| Ok(human_line_above(c.lot).is_some())),
            "human_line_selling" => {
                truth(|c, _| {
                    Ok(c.lot.memory.exits.values().any(|ticket| {
                        ticket.cause == Cause::HumanStopLine && ticket.order.working()
                    }))
                })
            }
            "lot_qty_ge_2" => truth(|c, _| Ok(c.lot.state.qty().raw() >= 2)),
            "tp1_guard_blocked" => truth(|c, _| Ok(tp1_guard_blocker(c.lot).is_some())),
            // ── FLOW-1018 §1-7: the pyramid guard ('안전할 때만') ──
            // 1: after TP1 — the guard set, the day line set (G2 strategy audit M8: `Lined` is
            //    after TP1 too — a lot promoted to swing then reads its overheat and pyramid rows;
            //    a day lot still adds nothing, its rows' `profile_swing`), or waived (fewer than
            //    two shares, no lines) with a true break-even.
            "tp1_guard_or_waived" => truth(|c, _| {
                Ok(match c.lot.memory.tp.as_ref().map(|tp| tp.state.as_str()) {
                    Some("Guarded" | "Lined") => true,
                    Some("Waived") => c.true_breakeven_done()?,
                    _ => false,
                })
            }),
            // 3: not within PYRAMID_UPPER_LIMIT_BPS under the KR day's upper limit (a US lot has
            //    none); the band unknown is unknown.
            "price_clear_of_upper_limit" => truth(|c, _| {
                if c.lot.market() != MarketId::Kr {
                    return Ok(true);
                }
                let band = c
                    .instrument
                    .price_band
                    .map_err(|_| input_missing("price_band"))?;
                let price = c.price.ok_or_else(|| input_missing("bars"))?.price;
                if band.upper.scale() != price.scale() {
                    return Err(input_unsupported("price_band"));
                }
                Ok(i128::from(price.raw()) * 10_000
                    < i128::from(band.upper.raw()) * i128::from(10_000 - PYRAMID_UPPER_LIMIT_BPS))
            }),
            // 4: the price at least PYRAMID_ROOM_ATR_PPM of the D1 ATR over the stop.
            "room_over_stop" => truth(|c, _| {
                let atr = c
                    .bar()?
                    .ladder
                    .and_then(|facts| facts.daily_atr)
                    .ok_or_else(|| input_missing("atr_14"))?;
                let price = c.price.ok_or_else(|| input_missing("bars"))?.price;
                let stop = c.lot.state.stop().ok_or_else(|| input_missing("package"))?;
                if atr.scale() != price.scale() || stop.scale() != price.scale() {
                    return Err(input_unsupported("atr_14"));
                }
                Ok(
                    (i128::from(price.raw()) - i128::from(stop.raw())) * 1_000_000
                        >= i128::from(atr.raw()) * i128::from(PYRAMID_ROOM_ATR_PPM),
                )
            }),
            // 5: at least one share keeps the new average at or under the stop (`average_cap`).
            "add_keeps_average_under_stop" => truth(|c, _| {
                let Some(geometry) = c.geometry()? else {
                    return Ok(false);
                };
                let Some(inputs) = c.add_inputs(&geometry)? else {
                    return Ok(false);
                };
                Ok(average_cap(&inputs).map_err(|_| bars())? >= 1)
            }),
            // ── FIX-1025 H6 (정민님 O16): the pullback-low pyramid (pm b5_pb) ──
            // The package's V2 tranche pin decides which adds the lot has (`PmPackage::ladder_v2`).
            "pyramid_rule_v1" => truth(|c, _| Ok(!c.package.ladder_v2)),
            "pyramid_rule_v2" => truth(|c, _| Ok(c.package.ladder_v2)),
            // At the stop the add brings, one share or more keeps the new average at or under it.
            "pullback_stop_keeps_average" => truth(|c, row| {
                let Some(inputs) = c.pullback_add_inputs(row)? else {
                    return Ok(false);
                };
                Ok(average_cap(&inputs).map_err(|_| bars())? >= 1)
            }),
            // The add sized there (the previous leg × the size ratio, held to the average cap) is
            // one share or more, its stop under the price.
            "pullback_add_sized" => truth(|c, row| {
                let (Some(inputs), Some(params)) = (c.pullback_add_inputs(row)?, c.v4()) else {
                    return Ok(false);
                };
                let cap = average_cap(&inputs).map_err(|_| bars())?;
                Ok(matches!(
                    sized_add_within(&inputs, &params, Some(cap)).map_err(|_| bars())?,
                    PyramidVerdict::Add { .. }
                ))
            }),
            // A person's lot (HUMAN_MANUAL, lead 10-18): the system adds no risk to it.
            "human_manual_lot" => truth(|c, _| Ok(c.human_manual())),
            // ── FLOW-1018 §1-7 '구현 10-18 — 프로필' (manage/profile.rs) ──
            "profile_day" => truth(|c, _| Ok(c.profile() == Some(TradeProfile::Day))),
            "profile_swing" => truth(|c, _| Ok(c.profile() == Some(TradeProfile::Swing))),
            // A day lot's trail runs from TP1 (its whole stop at the line), its surge, or — no TP
            // lines to touch — a true break-even.
            // 2026-10-29 (audit #4): a day lot whose TP lines are waived starts its trail once the
            // trail lane's confirmed low stands over the average plus the round trip — the trail
            // (b3d) takes that low itself; no break-even lift (b8be) starts it any more.
            "day_trail_started" => truth(|c, row| {
                let state = c.lot.memory.tp.as_ref().map(|tp| tp.state.as_str());
                Ok(match state {
                    Some("Lined") => true,
                    _ if c.lot.memory.day_surge.is_some() => true,
                    Some("Waived") => c.trail_low_over_breakeven(row)?,
                    _ => false,
                })
            }),
            "swing_trail_known" => truth(|c, _| Ok(super::levels::swing_trail(c).is_some())),
            // 2026-10-29 (the position-management audit's #9): the swing third — a completed D1
            // close since the fill 2 D1 ATR (at entry) over the average, not taken yet; taken.
            "swing_third_due" => truth(|c, _| {
                let (Some((close, end)), Some(first), Some(atr)) = (
                    c.bar()?.last_d1,
                    c.lot.memory.first_fill_ns,
                    c.lot.memory.atr_at_entry,
                ) else {
                    return Ok(false);
                };
                Ok(!c.lot.memory.swing_third_taken
                    && end > first
                    && stock_strategy::playbook::profile::swing_third_due(
                        close,
                        c.lot.state.avg_price(),
                        atr,
                    ))
            }),
            "swing_third_taken" => truth(|c, _| Ok(c.lot.memory.swing_third_taken)),
            // G2 strategy audit L2: a day lot's intraday climax latched (pm `b10d`).
            "day_climax_seen" => truth(|c, _| Ok(c.lot.memory.day_climax.is_some())),
            // The surge's third: once, on the surge itself (2026-10-29, audit #4: the break-even
            // it waited for, b8s, is gone).
            "day_surge_part_due" => truth(|c, _| {
                Ok(c.lot
                    .memory
                    .day_surge
                    .as_ref()
                    .is_some_and(|surge| !surge.part_taken))
            }),
            "band_breakout_floor_known" => {
                truth(|c, _| Ok(super::levels::band_floor(c.lot).is_some()))
            }
            "band_reject_due" => truth(|c, _| {
                Ok(c.lot
                    .memory
                    .band
                    .as_ref()
                    .is_some_and(|band| band.reject_due))
            }),
            // G2 safety audit 2 LOW 3: never once the guard's stop sold the guard's shares (the
            // half) — the host settles it taken (`profile::settle_half_by_guard`).
            "band_half_due" => truth(|c, _| {
                Ok(c.lot
                    .memory
                    .band
                    .as_ref()
                    .is_some_and(|band| band.half_due && !band.half_taken)
                    && !super::super::profile::half_sold_by_guard(c.lot))
            }),
            // ── FLOW-1018 §1-5 rule 4: the absorption add (lead 10-18 decision B) ──
            // The filing the lot last trimmed on: its trim done, at least one share sold.
            "adverse_trim_filled" => truth(|c, _| Ok(c.absorb_sold().is_some_and(|sold| sold > 0))),
            // G2 audit MED 3: the reclaim judged on or after the trim's day.
            "absorb_reclaim_after_trim" => truth(|c, _| {
                let Some((_, trim)) = c.absorb_trim() else {
                    return Ok(false);
                };
                Ok(c.bar()?.setups_as_of.is_some_and(|as_of| as_of >= trim.day))
            }),
            // Once a filing.
            "absorb_add_taken_for_filing" => truth(|c, _| {
                Ok(c.lot
                    .memory
                    .adverse_reduced
                    .last()
                    .is_some_and(|filing| c.lot.memory.absorb_adds.contains_key(filing)))
            }),
            "absorb_add_price_gt_stop" => truth(|c, _| {
                let price = c.price.ok_or_else(|| input_missing("bars"))?.price;
                let stop = c.lot.state.stop().ok_or_else(|| input_missing("package"))?;
                Ok(price.scale() == stop.scale() && price.raw() > stop.raw())
            }),
            "absorb_add_within_initial_r" => {
                truth(|c, _| Ok(c.absorb_qty()?.is_some_and(|qty| qty >= 1)))
            }
            // ── pm: the support-confirmed break-even (FLOW-1018 §1-6) ──
            "protected_zone_frozen" => truth(|c, _| Ok(c.protected_zone().is_some())),
            "zone_raise_gt_stop" => truth(|c, _| {
                let (Some(level), Some(stop)) =
                    (super::levels::protected_zone_level(c), c.lot.state.stop())
                else {
                    return Ok(false);
                };
                Ok(level.scale() == stop.scale() && level.raw() > stop.raw())
            }),
            "zone_raise_ge_true_be" => truth(|c, _| {
                let (Some(level), Some(line)) = (
                    super::levels::protected_zone_level(c),
                    c.true_breakeven_line()?,
                ) else {
                    return Ok(false);
                };
                Ok(level.scale() == c.lot.state.avg_price().scale()
                    && i128::from(level.raw()) >= line)
            }),
            "true_breakeven_done" => truth(|c, _| c.true_breakeven_done()),
            "pm_variant_mom" => truth(|c, _| {
                Ok(c.bar()?
                    .playbook
                    .as_ref()
                    .is_some_and(|playbook| playbook.params.variant == PmVariant::Mom))
            }),
            "pb_switched" => truth(|c, _| {
                let Some(playbook) = c.bar()?.playbook.as_ref() else {
                    return Ok(false);
                };
                let params = &playbook.params;
                if params.switch_ma.is_none() {
                    return Ok(false);
                }
                match params.switch_r_ppm {
                    Some(r) => Ok(c.playbook_mfe_ppm().is_some_and(|mfe| mfe >= i128::from(r))),
                    None => c.true_breakeven_done(),
                }
            }),
            "switch_ma_known" => truth(|c, row| {
                let Some(playbook) = c.bar()?.playbook.as_ref() else {
                    return Ok(false);
                };
                let column = match playbook.params.switch_ma {
                    Some(MovingAverage::D1Ema(10)) => "ema10_d1",
                    Some(MovingAverage::D1Ema(21)) => "ema21_d1",
                    _ => return Ok(false),
                };
                Ok(row.number(column).is_some())
            }),
            "legs_done" => truth(|c, _| Ok(ladder_legs_done(&c.lot.state))),
            "legs_filled" => truth(|c, _| Ok(ladder_legs_filled(&c.lot.state))),
            // FIX-1025 H4: the price strictly over the lot's average plus one D1 ATR — the bar's
            // daily ATR, else the one frozen at the entry; none on the lot's scale is not over.
            "price_over_entry_plus_1atr" => truth(|c, _| {
                let price = c.price.ok_or_else(|| input_missing("bars"))?.price;
                let avg = c.lot.state.avg_price();
                let atr = c
                    .bar()
                    .ok()
                    .and_then(|bar| bar.ladder)
                    .and_then(|facts| facts.daily_atr)
                    .filter(|atr| atr.scale() == avg.scale())
                    .or_else(|| {
                        c.lot
                            .memory
                            .atr_at_entry
                            .filter(|atr| atr.scale() == avg.scale())
                    });
                let Some(atr) = atr else {
                    return Ok(false);
                };
                if price.scale() != avg.scale() {
                    return Err(input_unsupported("bars"));
                }
                Ok(i128::from(price.raw()) > i128::from(avg.raw()) + i128::from(atr.raw()))
            }),
            "trail_swing_low_known" => truth(|_, row| Ok(row.number("trail_swing_low").is_some())),
            "mom_after_first_session" => truth(|c, _| {
                let Some(playbook) = c.bar()?.playbook.as_ref() else {
                    return Ok(false);
                };
                let Some(first) = c.lot.memory.first_fill_ns else {
                    return Ok(false);
                };
                let tz = market_tz(c.lot.market());
                Ok(playbook.params.after_close.is_some()
                    && local_datetime(c.now, tz).date_naive()
                        > local_datetime(first, tz).date_naive())
            }),
            "mom_day_low_known" => truth(|c, _| {
                let scale = c.lot.state.avg_price().scale();
                Ok(c.lot
                    .memory
                    .mom_day_low
                    .is_some_and(|low| low.scale() == scale))
            }),
            "pb_add_pullback_high_break" => truth(|c, _| {
                Ok(c.bar()?
                    .playbook
                    .as_ref()
                    .is_some_and(|playbook| playbook.params.add == AddTrigger::PullbackHighBreak))
            }),
            "pb_add_new_high_on_volume" => truth(|c, _| {
                Ok(c.bar()?
                    .playbook
                    .as_ref()
                    .is_some_and(|playbook| playbook.params.add == AddTrigger::NewHighOnVolume))
            }),
            "pb_add_breakout_pullback_reclaim" => truth(|c, _| {
                Ok(c.bar()?.playbook.as_ref().is_some_and(|playbook| {
                    playbook.params.add == AddTrigger::BreakoutPullbackReclaim
                }))
            }),
            // ── the core invalidation (invalid: preservation map B.3) ──
            // bar_step's gate (the manage window, an actionable bar, the lot filled) and
            // invalid_step's: the memory of the entry's level on the lot's scale.
            "invalid_ready" => truth(|c, _| {
                let scale = c.lot.state.avg_price().scale();
                Ok(c.bar()?.judgeable
                    && c.lot.memory.first_fill_ns.is_some()
                    && c.lot
                        .memory
                        .invalid
                        .as_ref()
                        .is_some_and(|memory| memory.level.scale() == scale))
            }),
            "legs_open" => truth(|c, _| {
                Ok(c.lot.state.ladder().rungs().iter().any(|rung| {
                    rung.kind() == RungKind::Ladder
                        && matches!(
                            rung.status(),
                            RungStatus::Planned | RungStatus::Working | RungStatus::CancelPending
                        )
                }))
            }),
            "entry_bar_low_to_freeze" => truth(|c, row| {
                Ok(c.invalid_kind() == Some(Playbook::Mom)
                    && c.lot
                        .memory
                        .invalid
                        .as_ref()
                        .is_some_and(|memory| memory.entry_bar_low.is_none())
                    && row.number("fill_bar_low").is_some())
            }),
            "gap_mid_to_freeze" => truth(|c, row| {
                Ok(c.invalid_kind() == Some(Playbook::Evt)
                    && c.lot
                        .memory
                        .invalid
                        .as_ref()
                        .is_some_and(|memory| memory.gap_mid.is_none())
                    && row.number("gap_midpoint").is_some())
            }),
            "invalid_brk_b2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::BrkB2))),
            "invalid_brk_b2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::BrkB2).1))
            }
            "invalid_brkpb_p2_applies" => {
                truth(|c, _| Ok(c.invalid_applies(Invalidation::BrkPbP2)))
            }
            "invalid_brkpb_p2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::BrkPbP2).1))
            }
            "invalid_ret_p2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::RetP2))),
            "invalid_ret_p2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::RetP2).1))
            }
            "invalid_ret_p3_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::RetP3))),
            "invalid_ret_p3_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::RetP3).1))
            }
            "invalid_pull_l1_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::PullL1))),
            "invalid_pull_l1_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::PullL1).1))
            }
            "invalid_pull_l2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::PullL2))),
            "invalid_pull_l2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::PullL2).1))
            }
            "invalid_rev_r2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::RevR2))),
            "invalid_rev_r2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::RevR2).1))
            }
            "invalid_mom_m2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::MomM2))),
            "invalid_mom_m2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::MomM2).1))
            }
            "invalid_evt_e2_applies" => truth(|c, _| Ok(c.invalid_applies(Invalidation::EvtE2))),
            "invalid_evt_e2_taken" => {
                truth(|c, _| Ok(c.invalid_raise_or_taken(Invalidation::EvtE2).1))
            }
            // ── the zone machine (zone.*: preservation map B.2) ──
            "zone_init_ready" => truth(|c, _| Ok(c.lot.memory.zone.is_some())),
            // An M15 bar the zone machine has not judged yet.
            "m15_fresh" => truth(|c, _| {
                let zone = c.zone()?;
                Ok(c.bar()?
                    .zone
                    .m15_end
                    .is_some_and(|end| zone.last_m15_end_ns.is_none_or(|last| end > last)))
            }),
            // Lead 6e D2: every ladder leg filled, or a band broken.
            "machine_started" => {
                truth(|c, _| Ok(ladder_legs_done(&c.lot.state) || c.zone()?.broken.is_some()))
            }
            "band_is_support" => truth(|c, row| {
                let band = c.band(row)?;
                Ok(c.zone()?
                    .broken
                    .as_ref()
                    .is_some_and(|broken| same_band(broken, &band)))
            }),
            "zone_watching" => truth(|c, _| Ok(c.zone()?.watch.is_some())),
            "support_awaiting_retest" => truth(|c, _| {
                let zone = c.zone()?;
                Ok(zone.broken.is_some() && !zone.retested)
            }),
            "adds_taken_since_pending" => {
                truth(|c, _| Ok(c.adds_taken().unwrap_or(0) != c.zone()?.adds_at_pending))
            }
            "adds_lt_pb_max" => truth(|c, _| {
                let Some(playbook) = c.bar()?.playbook.as_ref() else {
                    return Ok(false);
                };
                Ok(c.adds_taken()
                    .is_some_and(|taken| taken < playbook.params.max_adds))
            }),
            "brk_pb_reclaim_ready" => truth(|c, _| {
                Ok(c.lot.memory.breakout.is_some()
                    && c.bar()?
                        .ladder
                        .is_some_and(|facts| facts.daily_atr.is_some())
                    && c.package.invalidation.is_some())
            }),
            _ => None,
        }
    }

    fn state(name: &str) -> Option<StateArm<Self>> {
        match name {
            "stop" => Some(StateArm::Number(|c, _| {
                c.lot.state.stop().ok_or_else(|| input_missing("package"))
            })),
            "avg_price" => Some(StateArm::Number(|c, _| Ok(c.lot.state.avg_price()))),
            // Owner ticket design 2026-10-19: a person's highest stop line in force above the lot's
            // stop (exit x3h's breach line).
            "human_line" => Some(StateArm::Number(|c, _| {
                human_line_above(c.lot).ok_or_else(|| input_missing("package"))
            })),
            // FLOW-1018 §1-7: the TP1 guard's line (the reducer's) and the lot's TP1.
            "guard_line" => Some(StateArm::Number(|c, _| {
                c.lot
                    .state
                    .tp1_guard()
                    .map(|guard| guard.line())
                    .ok_or_else(|| input_missing("tp1_guard"))
            })),
            "tp1_line" => Some(StateArm::Number(|c, _| {
                c.lot
                    .memory
                    .tp
                    .as_ref()
                    .and_then(|tp| tp.tp1)
                    .ok_or_else(|| input_missing("tp_lines"))
            })),
            // FLOW-1018 §1-6: the protected zone's high (the trigger close back over it).
            "protected_zone_hi" => Some(StateArm::Number(|c, _| {
                c.protected_zone()
                    .map(|(_, hi, _)| hi)
                    .ok_or_else(|| input_missing("structure_confluence"))
            })),
            // 정민님 결정 ⑦: stop − ⌈0.3 · ATR at entry⌉ (a breach needs the full buffer).
            "ext_breach_line" => Some(StateArm::Number(|c, _| {
                let stop = c.lot.state.stop().ok_or_else(|| input_missing("package"))?;
                let atr = c.ext_atr().ok_or_else(|| input_missing("atr_at_entry"))?;
                let buffer =
                    (i128::from(atr.raw()) * i128::from(EXT_BREACH_ATR_PPM) + 999_999) / 1_000_000;
                let line = i64::try_from(i128::from(stop.raw()) - buffer)
                    .map_err(|_| input_unsupported("atr_at_entry"))?;
                Fixed::new(line, stop.scale()).map_err(|_| input_unsupported("atr_at_entry"))
            })),
            // ── the zone machine's band (the watched one, else the first resistance) ──
            "band_lo" => Some(StateArm::Number(|c, row| Ok(c.band(row)?.lo))),
            "band_hi" => Some(StateArm::Number(|c, row| Ok(c.band(row)?.hi))),
            "band_strength" => Some(StateArm::Number(|c, row| {
                let milli = c
                    .band(row)?
                    .strength_milli
                    .ok_or_else(|| input_missing("structure_confluence"))?;
                Fixed::new(milli, 3).map_err(|_| input_unsupported("structure_confluence"))
            })),
            // The rejection line: `⌈lo × (10⁴ − b) / 10⁴⌉` — a close under it is under
            // `lo × (1 − b)` exactly.
            "band_lo_less_buffer" => Some(StateArm::Number(|c, row| {
                let lo = c.band(row)?.lo;
                let buffer =
                    i128::from(c.package.invalidation.map_or(0, |policy| policy.buffer_bps));
                let raw = (i128::from(lo.raw()) * (10_000 - buffer) + 9_999).div_euclid(10_000);
                let raw =
                    i64::try_from(raw).map_err(|_| input_unsupported("structure_confluence"))?;
                Fixed::new(raw, lo.scale()).map_err(|_| input_unsupported("structure_confluence"))
            })),
            // The watch's reach: `lo − ⌊ATR × 0.3⌋` (ZONE_APPROACH_ATR_PPM), the ATR on the
            // band's scale (a finer ATR floored to it).
            "band_lo_less_approach" => Some(StateArm::Number(|c, row| {
                let lo = c.band(row)?.lo;
                let atr = row
                    .number("atr_14")
                    .ok_or_else(|| input_missing("bars_d1"))?;
                let mut approach = i128::from(atr.raw()) * ZONE_APPROACH_ATR_PPM;
                let mut divisor: i128 = 1_000_000;
                match atr.scale().cmp(&lo.scale()) {
                    core::cmp::Ordering::Less => {
                        approach *= 10_i128.pow(u32::from(lo.scale() - atr.scale()));
                    }
                    core::cmp::Ordering::Greater => {
                        divisor *= 10_i128.pow(u32::from(atr.scale() - lo.scale()));
                    }
                    core::cmp::Ordering::Equal => {}
                }
                let raw = i64::try_from(i128::from(lo.raw()) - approach.div_euclid(divisor))
                    .map_err(|_| input_unsupported("bars_d1"))?;
                Fixed::new(raw, lo.scale()).map_err(|_| input_unsupported("bars_d1"))
            })),
            "first_fill_ns" => Some(StateArm::Number(|c, _| {
                let first = c
                    .lot
                    .memory
                    .first_fill_ns
                    .ok_or_else(|| input_missing("position"))?;
                Fixed::new(first, 0).map_err(|_| input_unsupported("position"))
            })),
            "support_band_lo" => Some(StateArm::Number(|c, _| {
                c.zone()?
                    .broken
                    .as_ref()
                    .map(|band| band.lo)
                    .ok_or_else(|| input_missing("zone"))
            })),
            "touched_memory" => Some(StateArm::Truth(|c, _| Ok(c.zone()?.touched))),
            // §7-1b: EMA20 plus `overheat_atr` D1 ATR, floored (propose_structural_add).
            "overheat_line" => Some(StateArm::Number(|c, row| {
                let params = c.v4().ok_or_else(|| input_missing("package"))?;
                let ema20 = row
                    .number("ema20_d1")
                    .ok_or_else(|| input_missing("bars_d1"))?;
                let atr = row
                    .number("atr_14")
                    .ok_or_else(|| input_missing("bars_d1"))?;
                let atr = atr.normalize_to(ema20.scale()).map_err(|_| bars())?;
                let lift = params
                    .overheat_atr
                    .mul_floor(atr.raw())
                    .map_err(|_| bars())?;
                let raw = ema20.raw().checked_add(lift).ok_or_else(bars)?;
                Fixed::new(raw, ema20.scale()).map_err(|_| bars())
            })),
            _ => None,
        }
    }

    fn param(name: &str) -> Option<Number<Self>> {
        match name {
            // §7-1 ① and the playbook adds' RVOL floor: the package's (`Anticipatory::rvol_min`).
            "rvol_min" | "anticipatory_rvol_min" => number(|c, _| {
                fixed_statistic(c.package.anticipatory.rvol_min)
                    .map_err(|_| input_unsupported("package"))
            }),
            // §19 ①: the band strength a rejection takes the profit from (6 ln 2).
            "tp_min_strength" => number(|_, _| {
                Fixed::new(ZONE_TP_MIN_STRENGTH_MILLI, 3).map_err(|_| input_unsupported("package"))
            }),
            _ => None,
        }
    }
}

impl FeatureSubject for LotCtx<'_> {
    fn subject(&self) -> Subject {
        let lot = self.lot;
        let mut subject_params = BTreeMap::new();
        subject_params.insert(
            params::INVALIDATION_BUFFER_BPS,
            self.package
                .invalidation
                .map_or(0, |policy| i64::from(policy.buffer_bps)),
        );
        // The ladder's pivot bars: the trail lane's fractal swings (`trail_swing_low`,
        // `pullback_since_last_add_or_tp1`) — without it every one of them was the package
        // input missing.
        if let Some(bars) = self
            .package
            .ladder
            .and_then(|spec| i64::try_from(spec.pivot_bars).ok())
        {
            subject_params.insert(params::PIVOT_BARS, bars);
        }
        Subject {
            market: lot.market(),
            instrument: lot.instrument().to_owned(),
            session: self.ext.map(|ext| ext.kind.to_owned()),
            anchors: SubjectAnchors {
                first_fill_ns: lot.memory.first_fill_ns,
                entry_date: lot.memory.entry_date,
                // FLOW-1018 §1-8: a breakout signal counts with its X over the stop.
                stop: lot.state.stop(),
                avg_price: Some(lot.state.avg_price()),
                x: lot.memory.entry_structure_lo,
                h: lot.state.initial_stop(),
                pivot: lot.memory.breakout.map(|mark| mark.pivot),
                broken_band: lot
                    .memory
                    .zone
                    .as_ref()
                    .and_then(|zone| zone.broken.as_ref())
                    .map(|band| BrokenBand {
                        lo: band.lo,
                        hi: band.hi,
                        at_ns: band.at_ns,
                    }),
                protected_zone: self.protected_zone().map(|(lo, hi, at_ns)| BrokenBand {
                    lo,
                    hi,
                    at_ns,
                }),
                last_judged_m15_end_ns: lot
                    .memory
                    .zone
                    .as_ref()
                    .and_then(|zone| zone.last_m15_end_ns),
                cushion: self.cushion(),
                // The core invalidation's: the entry's level, the frozen entry bar low and gap
                // midpoint, PB-BRK's breakout bar.
                entry_e: lot.memory.invalid.as_ref().map(|memory| memory.level),
                entry_bar_low: lot
                    .memory
                    .invalid
                    .as_ref()
                    .and_then(|memory| memory.entry_bar_low),
                gap_mid: lot
                    .memory
                    .invalid
                    .as_ref()
                    .and_then(|memory| memory.gap_mid),
                breakout_bar: match lot.memory.breakout {
                    Some(BreakoutMark {
                        bar: Some(BreakoutBar::Found { low, end_ns }),
                        ..
                    }) => Some(stock_features::BreakoutBar { low, end_ns }),
                    _ => None,
                },
                decision_price: self.price,
                trigger_tf: Some(self.package.trigger_tf),
                // The bar a bar decision is of (`trigger_close` reads that bar only); none on a
                // print, a clock or a command.
                event_bar_end_ns: self.bar.map(|bar| bar.event_bar_end_ns),
                // FLOW-1018 §1-7 pyramid guard 2: the next add's pullback counts from here.
                pyramid_since_ns: lot.memory.tp.as_ref().and_then(|tp| tp.pyramid_since_ns),
                // FIX-1025 H6: the pullback-low pyramid's D1 pullback counts from the latest add
                // taken, else the first fill.
                pullback_from_ns: lot.memory.last_add_ns.or(lot.memory.first_fill_ns),
                // The playbook the lot is managed by (`lot_playbook`): its PM variant's trail lane
                // — without it every trail feature was `FEATURE_UNDEFINED{no_playbook}`.
                playbook: self
                    .package
                    .ladder
                    .and_then(|spec| lot_rule(&spec, lot))
                    .and_then(|rule| lot_playbook(lot, &rule)),
                // FLOW-1018 §1-5: the filings the lot trimmed on — once per filing.
                adverse_reduced: lot.memory.adverse_reduced.clone(),
                ..SubjectAnchors::default()
            },
            params: subject_params,
            // A held lot: no candidate setup, no score read.
            setup: None,
            score: None,
        }
    }
}
