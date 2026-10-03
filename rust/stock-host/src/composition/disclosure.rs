//! Adverse disclosures for the Shadow runner: the `STRATEGY.md` §5-1 A11
//! entry gate the planner holds new risk to ([`entry_gate`] →
//! `plan.rs` gate 3) and the §7-1 ⑤ protective exit management issues
//! ([`ExitMemo::exit_trigger`] → `ManageRuntime::on_disclosure`). The rules are the
//! kernel's (`stock_strategy::disclosure`); this module only finds their
//! input and the decision day.
//!
//! # Input
//!
//! The `disclosures` input of the `acc_inputs.v1` snapshot admissible at the
//! decision instant (`acc_inputs.rs`, `AccInputBook::admissible`) — the DART
//! list (`pblntf_ty` B 주요사항보고 and I 거래소공시) the producer writes for every
//! listed KR filer, the same feed the §7-2 thesis reads. Rows are dated
//! without an instant, so a filing is used from the session after its date
//! (DAT-11); a snapshot is admitted only `ADMISSION_DELAY_NS` after it was
//! produced, which a replay of the same instants reproduces exactly.
//!
//! # Markets
//!
//! The rule is a DART title rule: it applies to KR. `STRATEGY.md` §9 gives
//! the US no `RISK_ONLY` disclosure source (SEC 8-K is weight 0, a Research
//! Gate trigger), and the US snapshot states the input `UNSUPPORTED`; a US
//! decision is [`DisclosureGate::NotApplicable`] — not "clear", and not a
//! refusal the canon does not define.
//!
//! # Unknown
//!
//! KR with no snapshot admissible, no snapshot directory, an instrument the
//! snapshot does not list, a feed short of the window or a decision date the
//! calendar cannot place is [`DisclosureGate::Unknown`]: the planner refuses
//! new risk `DATA_NOT_READY` (`STRATEGY.md` §5-1 "NA = 절대 PASS 아님"). An
//! exit never fires on unknown input ("assessment 없음 = 절대 발동 안 함").

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_strategy::accumulate::DecisionDay;
use stock_strategy::disclosure::{self, EntryGate, ExitTrigger, Hit};

use super::acc_inputs::AccInputBook;
use super::derive_acc::walk;

/// Whether the A11 and §7-1 ⑤ rules apply to `market` (module doc).
pub const fn applies(market: MarketId) -> bool {
    matches!(market, MarketId::Kr)
}

/// What the planner reads for one instrument.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisclosureGate {
    /// No disclosure rule for the market (module doc, "Markets").
    NotApplicable,
    /// Every filing of the window is held and none blocks.
    Clear {
        /// The snapshot read (`AccSnapshot::id`).
        source: String,
    },
    /// A block filing is in the window.
    Blocked {
        /// The snapshot read.
        source: String,
        /// The filing.
        hit: Hit,
    },
    /// The input cannot decide (why).
    Unknown {
        /// Why, with the snapshot when one was read.
        reason: String,
    },
}

/// The decision day of `at_ns` on `calendar`: the market-local date and the
/// trading day before it.
fn decision_day(
    calendar: &dyn MarketCalendar,
    market: MarketId,
    at_ns: i64,
) -> Option<DecisionDay> {
    let date = local_datetime(at_ns, market_tz(market)).date_naive();
    let previous_session = walk(calendar, date, false)?;
    Some(DecisionDay {
        date,
        previous_session,
    })
}

/// A11 for new risk on `instrument` at `at_ns` (module doc).
pub fn entry_gate(
    book: Option<&AccInputBook>,
    calendar: &dyn MarketCalendar,
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> DisclosureGate {
    if !applies(market) {
        return DisclosureGate::NotApplicable;
    }
    let Some(book) = book.filter(|book| book.dir().is_some()) else {
        return DisclosureGate::Unknown {
            reason: "no acc_inputs.v1 directory is named — the disclosure list is not read"
                .to_owned(),
        };
    };
    let Some(snapshot) = book.admissible(market, at_ns) else {
        return DisclosureGate::Unknown {
            reason: format!(
                "no {} acc_inputs.v1 snapshot is admissible at {at_ns}",
                market.code()
            ),
        };
    };
    let Some(day) = decision_day(calendar, market, at_ns) else {
        return DisclosureGate::Unknown {
            reason: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    let source = snapshot.id.clone();
    match disclosure::entry_gate(&snapshot.inputs(instrument).disclosures, day) {
        EntryGate::Clear => DisclosureGate::Clear { source },
        EntryGate::Blocked(hit) => DisclosureGate::Blocked { source, hit },
        EntryGate::Unknown(why) => DisclosureGate::Unknown {
            reason: format!("{source}: {why}"),
        },
    }
}

/// The §7-1 ⑤ verdicts of the open lots, each kept with the snapshot and the
/// decision date it was read on. A verdict is a function of the snapshot,
/// the date, the instrument and the lot's entry date, so the runner's every
/// tick reads it again only when the admissible snapshot or the date moves —
/// a cache of derived values, never state a restart needs.
#[derive(Clone, Debug, Default)]
pub struct ExitMemo {
    lots: BTreeMap<String, (String, NaiveDate, Option<Hit>)>,
}

impl ExitMemo {
    /// §7-1 ⑤ for lot `position_id` of `instrument`, entered on `entered`:
    /// the snapshot read and the filing to leave on, or `None` — no adverse
    /// filing since the entry, a market without the rule, or input that
    /// cannot decide (never fires).
    #[allow(clippy::too_many_arguments)]
    pub fn exit_trigger(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<(String, Hit)> {
        if !applies(market) {
            return None;
        }
        let snapshot = book?.admissible(market, at_ns)?;
        let day = decision_day(calendar, market, at_ns)?;
        if let Some((source, date, hit)) = self.lots.get(position_id)
            && *source == snapshot.id
            && *date == day.date
        {
            return hit.clone().map(|hit| (source.clone(), hit));
        }
        let hit = match disclosure::exit_trigger(
            &snapshot.inputs(instrument).disclosures,
            day,
            entered,
        ) {
            ExitTrigger::Exit(hit) => Some(hit),
            ExitTrigger::None | ExitTrigger::Unknown(_) => None,
        };
        self.lots.insert(
            position_id.to_owned(),
            (snapshot.id.clone(), day.date, hit.clone()),
        );
        hit.map(|hit| (snapshot.id.clone(), hit))
    }

    /// Forgets every lot not in `open`.
    pub fn retain(&mut self, open: &BTreeSet<String>) {
        self.lots
            .retain(|position_id, _| open.contains(position_id));
    }
}
