//! Adverse disclosures for the Shadow runner: the `STRATEGY.md` §5-1 A11
//! entry gate the planner holds new risk to ([`entry_gate`] →
//! `plan.rs` gate 3), the §7-1 ⑤ protective exit management issues
//! ([`ExitMemo::exit_trigger`] → `ManageRuntime::on_disclosure`) and the
//! §4-1 약화 · §7-1c freeze of a lot's new legs on a 감자·유증 filing
//! ([`ExitMemo::freeze_trigger`] → the runner's add block and
//! `InstrumentGates::warn_freeze`; the lot is kept). The rules are the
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
//! # The 300 s poll — the same session
//!
//! `STRATEGY.md` §7-1 ⑤ "폴 300초" and §9 "DART 공시 화이트리스트(… HOT 보유
//! 300s)": the poll (`stockbot_io.jobs.poll_adverse_disclosures`, lake
//! `events` `source=dart_list_poll`, read by `runner_inputs.rs`) records the
//! instant this system first saw each of today's filings of the instruments
//! it watches. Such a filing is usable from its admission instant — the same
//! session — whatever its date (`stock_strategy::disclosure`
//! `entry_gate_polled` / `exit_trigger_polled`): a block filing the poll holds
//! blocks new risk, and an exit filing fires the exit, also when no snapshot
//! is admissible. The poll watches a few instruments for one day, so it never
//! completes the A11 window: its silence proves nothing, and the date feed's
//! coverage still decides "clear". The entry instant of a lot is not kept, so
//! a polled filing counts for its exit when it is dated on or after the
//! entry's date — protection errs toward leaving. A hit the poll holds names
//! its source `dart_list_poll`.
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
//! exit never fires on unknown input ("assessment 없음 = 절대 발동 안 함"), and
//! a freeze neither — an add on unknown input is held by the A11 gate itself.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use stock_data::calendar::{MarketCalendar, local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{DecisionDay, Feed, Input};
use stock_strategy::disclosure::{self, EntryGate, ExitTrigger, FreezeTrigger, Hit, PolledFiling};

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

/// The source named for a hit: the poll when it holds the filing, else the
/// snapshot read.
fn source_of(hit: &Hit, polled: &[PolledFiling], snapshot: Option<&str>) -> String {
    if polled.iter().any(|filing| filing.filing == hit.filing) {
        POLL_SOURCE.to_owned()
    } else {
        snapshot.unwrap_or(POLL_SOURCE).to_owned()
    }
}

/// The source a polled hit names (module doc, "The 300 s poll").
pub const POLL_SOURCE: &str = "dart_list_poll";

/// Why no snapshot is read at `at_ns`.
fn no_snapshot(book: Option<&AccInputBook>, market: MarketId, at_ns: i64) -> String {
    if book.and_then(AccInputBook::dir).is_none() {
        "no acc_inputs.v1 directory is named — the disclosure list is not read".to_owned()
    } else {
        format!(
            "no {} acc_inputs.v1 snapshot is admissible at {at_ns}",
            market.code()
        )
    }
}

/// A11 for new risk on `instrument` at `at_ns` (module doc): the admissible
/// snapshot's date feed and the poll's filings of the instrument usable then.
pub fn entry_gate(
    book: Option<&AccInputBook>,
    polled: &[PolledFiling],
    calendar: &dyn MarketCalendar,
    market: MarketId,
    instrument: &str,
    at_ns: i64,
) -> DisclosureGate {
    if !applies(market) {
        return DisclosureGate::NotApplicable;
    }
    let Some(day) = decision_day(calendar, market, at_ns) else {
        return DisclosureGate::Unknown {
            reason: format!("the calendar cannot place the session before {at_ns}"),
        };
    };
    let snapshot = book.and_then(|book| book.admissible(market, at_ns));
    let missing: Input<Feed<Disclosure>>;
    let feed = match snapshot {
        Some(snapshot) => &snapshot.inputs(instrument).disclosures,
        None => {
            missing = Input::Missing(no_snapshot(book, market, at_ns));
            &missing
        }
    };
    let source = snapshot.map(|snapshot| snapshot.id.as_str());
    match disclosure::entry_gate_polled(feed, polled, day, at_ns) {
        EntryGate::Clear => DisclosureGate::Clear {
            source: source.unwrap_or(POLL_SOURCE).to_owned(),
        },
        EntryGate::Blocked(hit) => DisclosureGate::Blocked {
            source: source_of(&hit, polled, source),
            hit,
        },
        EntryGate::Unknown(why) => DisclosureGate::Unknown {
            reason: match source {
                Some(source) => format!("{source}: {why}"),
                None => why,
            },
        },
    }
}

/// What one lot's verdicts were read on: the admissible snapshot (none
/// read), the decision date and the polled filings usable then.
type ExitKey = (Option<String>, NaiveDate, usize);

/// One lot's verdicts on what its [`ExitKey`] names, each the source read
/// and the filing: the §7-1 ⑤ exit and the §7-1c freeze.
#[derive(Clone, Debug)]
struct LotVerdicts {
    exit: Option<(String, Hit)>,
    freeze: Option<(String, Hit)>,
}

/// The §7-1 ⑤ and §7-1c verdicts of the open lots, each kept with what it
/// was read on ([`ExitKey`]). A verdict is a function of the snapshot, the
/// date, the polled filings, the instrument and the lot's entry date, so the
/// runner's every tick reads it again only when one of them moves — a cache
/// of derived values, never state a restart needs.
#[derive(Clone, Debug, Default)]
pub struct ExitMemo {
    lots: BTreeMap<String, (ExitKey, LotVerdicts)>,
}

impl ExitMemo {
    /// §7-1 ⑤ for lot `position_id` of `instrument`, entered on `entered`:
    /// the source read and the filing to leave on, or `None` — no adverse
    /// filing since the entry, a market without the rule, or input that
    /// cannot decide (never fires). `polled` = the poll's filings of the
    /// instrument usable at `at_ns` (module doc, "The 300 s poll"): one of
    /// them fires with no snapshot admissible.
    #[allow(clippy::too_many_arguments)]
    pub fn exit_trigger(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        polled: &[PolledFiling],
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<(String, Hit)> {
        self.verdicts(
            position_id,
            book,
            polled,
            calendar,
            market,
            instrument,
            entered,
            at_ns,
        )
        .and_then(|verdicts| verdicts.exit)
    }

    /// §4-1 약화 · §7-1c for lot `position_id` of `instrument`, entered on
    /// `entered`, read as [`ExitMemo::exit_trigger`]: the source read and the
    /// 감자·유증 filing that freezes the lot's new legs, or `None` — none since
    /// the entry, a market without the rule, or input that cannot decide
    /// (never freezes).
    #[allow(clippy::too_many_arguments)]
    pub fn freeze_trigger(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        polled: &[PolledFiling],
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<(String, Hit)> {
        self.verdicts(
            position_id,
            book,
            polled,
            calendar,
            market,
            instrument,
            entered,
            at_ns,
        )
        .and_then(|verdicts| verdicts.freeze)
    }

    /// Both verdicts of one lot, read again only when its [`ExitKey`] moved.
    #[allow(clippy::too_many_arguments)]
    fn verdicts(
        &mut self,
        position_id: &str,
        book: Option<&AccInputBook>,
        polled: &[PolledFiling],
        calendar: &dyn MarketCalendar,
        market: MarketId,
        instrument: &str,
        entered: Option<NaiveDate>,
        at_ns: i64,
    ) -> Option<LotVerdicts> {
        if !applies(market) {
            return None;
        }
        let day = decision_day(calendar, market, at_ns)?;
        let snapshot = book.and_then(|book| book.admissible(market, at_ns));
        let key: ExitKey = (
            snapshot.map(|snapshot| snapshot.id.clone()),
            day.date,
            polled.len(),
        );
        if let Some((held, verdicts)) = self.lots.get(position_id)
            && *held == key
        {
            return Some(verdicts.clone());
        }
        let missing: Input<Feed<Disclosure>>;
        let feed = match snapshot {
            Some(snapshot) => &snapshot.inputs(instrument).disclosures,
            None => {
                missing = Input::Missing(no_snapshot(book, market, at_ns));
                &missing
            }
        };
        let exit = match disclosure::exit_trigger_polled(feed, polled, day, entered, None, at_ns) {
            ExitTrigger::Exit(hit) => Some((source_of(&hit, polled, key.0.as_deref()), hit)),
            ExitTrigger::None | ExitTrigger::Unknown(_) => None,
        };
        let freeze =
            match disclosure::freeze_trigger_polled(feed, polled, day, entered, None, at_ns) {
                FreezeTrigger::Freeze(hit) => {
                    Some((source_of(&hit, polled, key.0.as_deref()), hit))
                }
                FreezeTrigger::None | FreezeTrigger::Unknown(_) => None,
            };
        let verdicts = LotVerdicts { exit, freeze };
        self.lots
            .insert(position_id.to_owned(), (key, verdicts.clone()));
        Some(verdicts)
    }

    /// Forgets every lot not in `open`.
    pub fn retain(&mut self, open: &BTreeSet<String>) {
        self.lots
            .retain(|position_id, _| open.contains(position_id));
    }
}
