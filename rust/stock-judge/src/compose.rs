//! Composing one lot's machines in one tick (design §3, §3-1; STAGE-BOUNDARIES §2).
//!
//! Every machine of a lot decides on its own (`exit`, `extended`, `pm`, `zone.*`, `invalid`,
//! `ladder` …). Compose settles what the lot does, by data — the [`ComposeOrder`] table — not
//! by the order code happens to run in:
//!
//! 0. **One sell**, the first of the sell order (§3-1). Protective triggers sit at the top of
//!    the order and are independent rows: no other machine's UNJUDGED, and no other
//!    protective row's U, keeps one from deciding (property 9). Every other sell is recorded
//!    `<code>_SUPERSEDED`.
//! 1. With a sell, no raise, no add and no new legs: the tick's sell is the lot's decision
//!    (today every sell path returns before the raise and the add). Records are kept.
//! 2. Without a sell, **the highest raise** below the mark; equal levels go to the earlier row
//!    of the raise order (`raise_candidate` keeps the structure level unless break-even is
//!    strictly higher). Whether it moves the stop is the aligned level against the stop. The
//!    mark filter is the axis's ([`RaiseContext::filter_each`]): a V4 lot drops each candidate
//!    at or above the mark and takes the highest of the rest (`raise_candidate`); a playbook lot
//!    takes the highest offer of all and raises nothing when that one is at or above the mark
//!    (`pm::raise`'s highest offer, the zone and invalid proposals taken "while higher", then
//!    `walk_ladder`'s filter). Prices are compared as real numbers, at the larger of their
//!    scales; a pair that cannot be raised to one scale is not compared (no raise on it).
//! 3. **At most one add**, the first of the add order, after the raise. Where the axis says
//!    `add_after_raise = false` (a V4 lot that is no playbook lot) a tick whose raise moved the
//!    stop adds nothing (`walk_ladder` returns at the raise). Where it is true (a playbook lot,
//!    `bar_step` S30) the add rows are decided again on the raised stop before this step: the
//!    caller rebuilds the stop's atoms and calls [`compose_add`] with those decisions.
//! 4. **Scenario revisions** are derived here from the zone machine's transitions — one writer
//!    of the scenario (design §4, M7): a breakout strengthens, an acted rejection weakens.
//! 5. Every other action is kept, in machine then row order.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use stock_domain::numeric::Price;

use crate::action::{Action, Verb};
use crate::decide::{Decision, Decisions, Outcome};
use crate::error::JudgeError;
use crate::table::Machine;

/// A row of a machine: `machine` is the table's machine (`zone.resist`), `row` its id.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowRef {
    /// The machine.
    pub machine: String,
    /// The row id.
    pub row: String,
}

impl RowRef {
    /// Parses `machine.row` — the row id after the last `.` (`zone.resist.r3`).
    pub fn parse(text: &str) -> Result<RowRef, JudgeError> {
        match text.rsplit_once('.') {
            Some((machine, row)) if !machine.is_empty() && !row.is_empty() => Ok(RowRef {
                machine: machine.to_owned(),
                row: row.to_owned(),
            }),
            _ => Err(JudgeError::Document(format!(
                "`{text}` is not `machine.row`"
            ))),
        }
    }
}

impl core::fmt::Display for RowRef {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}.{}", self.machine, self.row)
    }
}

/// A scenario revision compose derives (design §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RevisionKind {
    /// The zone broke upward: the support moved up.
    Strengthen,
    /// A rejection the machine acted on.
    Weaken,
}

/// The compose table (module doc): the orders that settle a lot's tick.
#[derive(Clone, Debug)]
pub struct ComposeOrder {
    version: String,
    sells: Vec<RowRef>,
    raises: Vec<RowRef>,
    adds: Vec<RowRef>,
    revisions: BTreeMap<RowRef, RevisionKind>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComposeDoc {
    compose: OrderDoc,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrderDoc {
    version: String,
    sell: Vec<String>,
    #[serde(default)]
    raise: Vec<String>,
    #[serde(default)]
    add: Vec<String>,
    #[serde(default)]
    strengthen: Vec<String>,
    #[serde(default)]
    weaken: Vec<String>,
}

impl ComposeOrder {
    /// Loads the compose table: every list of `machine.row`, no row twice in a list.
    pub fn load(source: &str) -> Result<ComposeOrder, JudgeError> {
        let doc: ComposeDoc =
            toml::from_str(source).map_err(|error| JudgeError::Document(error.to_string()))?;
        let list = |texts: &[String]| -> Result<Vec<RowRef>, JudgeError> {
            let mut rows = Vec::with_capacity(texts.len());
            for text in texts {
                let row = RowRef::parse(text)?;
                if rows.contains(&row) {
                    return Err(JudgeError::Document(format!("`{text}` is listed twice")));
                }
                rows.push(row);
            }
            Ok(rows)
        };
        let mut revisions = BTreeMap::new();
        for (texts, kind) in [
            (&doc.compose.strengthen, RevisionKind::Strengthen),
            (&doc.compose.weaken, RevisionKind::Weaken),
        ] {
            for row in list(texts)? {
                if revisions.insert(row.clone(), kind).is_some() {
                    return Err(JudgeError::Document(format!(
                        "`{row}` both strengthens and weakens"
                    )));
                }
            }
        }
        Ok(ComposeOrder {
            version: doc.compose.version,
            sells: list(&doc.compose.sell)?,
            raises: list(&doc.compose.raise)?,
            adds: list(&doc.compose.add)?,
            revisions,
        })
    }

    /// The version name the document gives.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The sell order (step 0), first first.
    pub fn sells(&self) -> &[RowRef] {
        &self.sells
    }

    /// The scenario revision a transition of `row` derives (step 4), when it derives one.
    pub fn revision_of(&self, row: &RowRef) -> Option<RevisionKind> {
        self.revisions.get(row).copied()
    }

    /// Checks a loaded table's rows against the orders (property 2): every row that sells is
    /// in the sell order, every row that raises in the raise order, every row that asks for an
    /// add in the add order — so no action is settled by the order code happens to run in. The
    /// host runs it on every table when the table set loads, with
    /// [`ComposeOrder::check_coverage`] and [`check_sets`]: a mismatch refuses the set at load,
    /// never one lot's tick (`settle`'s rank refusal is the backstop).
    pub fn check_rows<'a>(
        &self,
        machine: &str,
        rows: impl IntoIterator<Item = (&'a str, &'a [Action])>,
    ) -> Result<(), JudgeError> {
        for (row, actions) in rows {
            let reference = RowRef {
                machine: machine.to_owned(),
                row: row.to_owned(),
            };
            for action in actions {
                let (list, what) = match action.verb {
                    Verb::SellProtective
                    | Verb::SellDiscretionary
                    | Verb::SellReduce
                    | Verb::SellGuard
                    | Verb::SellPart => (&self.sells, "sell"),
                    Verb::RaiseStop => (&self.raises, "raise"),
                    Verb::AskAdd => (&self.adds, "add"),
                    _ => continue,
                };
                if !list.contains(&reference) {
                    return Err(JudgeError::Property {
                        number: 2,
                        detail: format!(
                            "`{reference}` has a {what} the compose order does not rank"
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// The order's side of property 2: every row the sell, raise, add and revision lists name
    /// is a row of a loaded table (`loaded`: machine id → its row ids). With
    /// [`ComposeOrder::check_rows`] on every table the set is checked both ways at load.
    pub fn check_coverage(
        &self,
        loaded: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<(), JudgeError> {
        let named = self
            .sells
            .iter()
            .chain(&self.raises)
            .chain(&self.adds)
            .chain(self.revisions.keys());
        for reference in named {
            let present = loaded
                .get(&reference.machine)
                .is_some_and(|rows| rows.contains(&reference.row));
            if !present {
                return Err(JudgeError::Property {
                    number: 2,
                    detail: format!(
                        "the compose order names `{reference}`, which no loaded table has"
                    ),
                });
            }
        }
        Ok(())
    }
}

/// A machine's id and its states' spellings, as the table set knows it (`Machine::states`).
pub fn machine_states<M: Machine>() -> (String, Vec<String>) {
    (
        M::ID.to_owned(),
        M::states()
            .iter()
            .map(|(spelling, _)| (*spelling).to_owned())
            .collect(),
    )
}

/// Checks every `set(machine, State)` of one loaded table against the table set loaded beside
/// it (`machines`: id → state spellings, [`machine_states`]): the machine is loaded and the
/// state is one of its states. A misspelt target refuses the set at load.
pub fn check_sets<'a>(
    machines: &BTreeMap<String, Vec<String>>,
    machine: &str,
    rows: impl IntoIterator<Item = (&'a str, &'a [Action])>,
) -> Result<(), JudgeError> {
    for (row, actions) in rows {
        for action in actions {
            if action.verb != Verb::Set {
                continue;
            }
            let text = format!("set({})", action.args.join(", "));
            let refuse = |why: &'static str| {
                JudgeError::Action {
                    text: text.clone(),
                    why,
                }
                .in_row(&format!("{machine}.{row}"))
            };
            let [target, state] = action.args.as_slice() else {
                return Err(refuse("takes a machine and a state"));
            };
            let Some(states) = machines.get(target) else {
                return Err(refuse("names a machine the table set does not load"));
            };
            if !states.iter().any(|known| known == state) {
                return Err(refuse("names a state its machine does not have"));
            }
        }
    }
    Ok(())
}

/// One machine's decisions for one lot, with the state names compose reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineDecisions {
    /// The machine.
    pub machine: String,
    /// The chain's decision (none when UNJUDGED) and the independent rows that are true.
    pub decided: Vec<Decided>,
    /// The chain's row when it changed the state: `(from, to, row)`.
    pub transition: Option<(String, String, String)>,
}

/// One true row, type-erased for compose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decided {
    /// The row.
    pub row: RowRef,
    /// Its actions.
    pub actions: Vec<Action>,
    /// Its reason code.
    pub code: Option<String>,
    /// A protective trigger.
    pub protective: bool,
}

impl MachineDecisions {
    /// One subject's decisions of a table, with its state before them.
    pub fn of<M: Machine>(decisions: &Decisions<M>, before: M::State) -> MachineDecisions {
        let erase = |decision: &Decision<M>| Decided {
            row: RowRef {
                machine: M::ID.to_owned(),
                row: decision.row.clone(),
            },
            actions: decision.actions.clone(),
            code: decision.code.clone(),
            protective: decision.protective,
        };
        let mut decided = Vec::new();
        let mut transition = None;
        if let Outcome::Decided(decision) = &decisions.chain {
            decided.push(erase(decision));
            if decision.next != before {
                transition = Some((
                    spelling::<M>(before),
                    spelling::<M>(decision.next),
                    decision.row.clone(),
                ));
            }
        }
        decided.extend(decisions.independent.iter().map(erase));
        MachineDecisions {
            machine: M::ID.to_owned(),
            decided,
            transition,
        }
    }
}

fn spelling<M: Machine>(state: M::State) -> String {
    M::states()
        .iter()
        .find(|(_, candidate)| *candidate == state)
        .map_or_else(|| format!("{state:?}"), |(name, _)| (*name).to_owned())
}

/// What one lot's tick holds before the add (module doc, steps 0–2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    /// The sell, if any.
    pub sell: Option<PlannedSell>,
    /// The sells that lost, each to be recorded `<code>_SUPERSEDED`.
    pub superseded: Vec<(RowRef, Option<String>)>,
    /// The raise, if any.
    pub raise: Option<PlannedRaise>,
    /// The raises dropped: level unknown, or not below the mark.
    pub dropped_raises: Vec<(RowRef, &'static str)>,
    /// Whether the raise moves the stop (its aligned level above the stop).
    pub raise_moves_stop: bool,
    /// The scenario revisions derived from the transitions.
    pub revisions: Vec<(RevisionKind, RowRef)>,
    /// Every other action, in machine then row order.
    pub effects: Vec<(RowRef, Action)>,
    /// The add requests of these decisions, for [`compose_add`].
    pub asks: Vec<(RowRef, Action, Option<String>)>,
}

/// The sell compose chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedSell {
    /// The row.
    pub row: RowRef,
    /// The sell action (protective or discretionary, with its reason).
    pub action: Action,
    /// The row's code.
    pub code: Option<String>,
}

/// The raise compose chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedRaise {
    /// The row.
    pub row: RowRef,
    /// The level, as its level function priced it.
    pub level: Price,
    /// The row's code.
    pub code: Option<String>,
}

/// The add compose chose.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedAdd {
    /// The row.
    pub row: RowRef,
    /// The add action (its kind or trigger code).
    pub action: Action,
    /// The row's code.
    pub code: Option<String>,
}

/// One lot's tick, settled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LotPlan {
    /// Steps 0–2 and the kept effects.
    pub settled: Settled,
    /// The add, if any.
    pub add: Option<PlannedAdd>,
    /// The add requests that did not go: `(row, why)`.
    pub suppressed_adds: Vec<(RowRef, &'static str)>,
}

/// What a lot's raise is measured against.
pub struct RaiseContext<'a> {
    /// The lot's mark; a raise at or above it is dropped (`walk_ladder`'s filter).
    pub mark: Option<Price>,
    /// The lot's stop now.
    pub stop: Option<Price>,
    /// A level function's value for this lot; `None` when it cannot be priced.
    pub level: &'a dyn Fn(&str) -> Option<Price>,
    /// The level on the market's tick grid, as the stop would be set.
    pub align: &'a dyn Fn(Price) -> Option<Price>,
    /// `true`: each candidate at or above the mark is dropped before the highest is taken (V4);
    /// `false`: the highest is taken first and dropped when at or above the mark (a playbook
    /// lot) — module doc, step 2.
    pub filter_each: bool,
}

/// Steps 0–2, 4 and 5 (module doc).
pub fn settle(
    order: &ComposeOrder,
    machines: &[MachineDecisions],
    context: &RaiseContext<'_>,
) -> Result<Settled, JudgeError> {
    let decided: Vec<&Decided> = machines.iter().flat_map(|m| m.decided.iter()).collect();

    // 0 — one sell.
    let mut sells: Vec<(usize, &Decided, &Action)> = Vec::new();
    for &row in &decided {
        for action in &row.actions {
            if matches!(
                action.verb,
                Verb::SellProtective
                    | Verb::SellDiscretionary
                    | Verb::SellReduce
                    | Verb::SellGuard
                    | Verb::SellPart
            ) {
                let rank = rank(&order.sells, &row.row, "sell")?;
                sells.push((rank, row, action));
            }
        }
    }
    sells.sort_by_key(|(rank, _, _)| *rank);
    let mut sells = sells.into_iter();
    let sell = sells.next().map(|(_, row, action)| PlannedSell {
        row: row.row.clone(),
        action: action.clone(),
        code: row.code.clone(),
    });
    let superseded = sells
        .map(|(_, row, _)| (row.row.clone(), row.code.clone()))
        .collect();

    // 2 — the highest raise, only without a sell.
    let mut raise: Option<(usize, PlannedRaise)> = None;
    let mut dropped_raises = Vec::new();
    if sell.is_none() {
        for &row in &decided {
            for action in &row.actions {
                if action.verb != Verb::RaiseStop {
                    continue;
                }
                let rank = rank(&order.raises, &row.row, "raise")?;
                let Some(level) = action.args.first().and_then(|name| (context.level)(name)) else {
                    dropped_raises.push((row.row.clone(), "LEVEL_UNKNOWN"));
                    continue;
                };
                let below_mark = match context.mark {
                    None => Some(true),
                    Some(mark) => compare(level, mark).map(|order| order == Ordering::Less),
                };
                let Some(below_mark) = below_mark else {
                    dropped_raises.push((row.row.clone(), "LEVEL_UNKNOWN"));
                    continue;
                };
                if context.filter_each && !below_mark {
                    dropped_raises.push((row.row.clone(), "NOT_BELOW_MARK"));
                    continue;
                }
                let better = match &raise {
                    None => true,
                    Some((held_rank, held)) => match compare(level, held.level) {
                        Some(Ordering::Greater) => true,
                        Some(Ordering::Equal) => rank < *held_rank,
                        Some(Ordering::Less) | None => false,
                    },
                };
                if better {
                    raise = Some((
                        rank,
                        PlannedRaise {
                            row: row.row.clone(),
                            level,
                            code: row.code.clone(),
                        },
                    ));
                }
            }
        }
    }
    let mut raise = raise.map(|(_, raise)| raise);
    if !context.filter_each
        && let Some(highest) = &raise
        && context
            .mark
            .is_some_and(|mark| compare(highest.level, mark) != Some(Ordering::Less))
    {
        dropped_raises.push((highest.row.clone(), "NOT_BELOW_MARK"));
        raise = None;
    }
    let raise_moves_stop = raise.as_ref().is_some_and(|raise| {
        (context.align)(raise.level).is_some_and(|aligned| {
            context
                .stop
                .is_none_or(|stop| compare(aligned, stop) == Some(Ordering::Greater))
        })
    });

    // 4 — revisions from the transitions.
    let mut revisions = Vec::new();
    for machine in machines {
        if let Some((_, _, row)) = &machine.transition {
            let reference = RowRef {
                machine: machine.machine.clone(),
                row: row.clone(),
            };
            if let Some(kind) = order.revision_of(&reference) {
                revisions.push((kind, reference));
            }
        }
    }

    // 5 — everything else; with a sell, no new risk and no raise (step 1).
    let mut effects = Vec::new();
    let mut asks = Vec::new();
    for &row in &decided {
        for action in &row.actions {
            match action.verb {
                Verb::SellProtective
                | Verb::SellDiscretionary
                | Verb::SellReduce
                | Verb::SellGuard
                | Verb::SellPart
                | Verb::RaiseStop => {}
                Verb::AskAdd => {
                    if sell.is_none() {
                        asks.push((row.row.clone(), action.clone(), row.code.clone()));
                    }
                }
                Verb::SetX | Verb::LadderRevise | Verb::RearmRung if sell.is_some() => {}
                _ => effects.push((row.row.clone(), action.clone())),
            }
        }
    }
    Ok(Settled {
        sell,
        superseded,
        raise,
        dropped_raises,
        raise_moves_stop,
        revisions,
        effects,
        asks,
    })
}

/// Step 3: at most one add (module doc). `asks` are the add requests to choose from — the
/// settled ones, or the add rows decided again on the raised stop.
pub fn compose_add(
    order: &ComposeOrder,
    settled: Settled,
    asks: Vec<(RowRef, Action, Option<String>)>,
    add_after_raise: bool,
) -> Result<LotPlan, JudgeError> {
    let mut suppressed_adds = Vec::new();
    let mut ranked = Vec::with_capacity(asks.len());
    for (row, action, code) in asks {
        let rank = rank(&order.adds, &row, "add")?;
        ranked.push((rank, row, action, code));
    }
    ranked.sort_by_key(|(rank, _, _, _)| *rank);
    let add = if settled.sell.is_some() {
        suppressed_adds.extend(
            ranked
                .into_iter()
                .map(|(_, row, _, _)| (row, "SELL_THIS_TICK")),
        );
        None
    } else if settled.raise_moves_stop && !add_after_raise {
        suppressed_adds.extend(
            ranked
                .into_iter()
                .map(|(_, row, _, _)| (row, "RAISE_THIS_TICK")),
        );
        None
    } else {
        let mut ranked = ranked.into_iter();
        let add = ranked
            .next()
            .map(|(_, row, action, code)| PlannedAdd { row, action, code });
        suppressed_adds.extend(ranked.map(|(_, row, _, _)| (row, "ONE_ADD_A_TICK")));
        add
    };
    Ok(LotPlan {
        settled,
        add,
        suppressed_adds,
    })
}

/// `a` against `b` as real numbers: both raised to the larger scale, so no digit is dropped
/// (`Fixed` equality is literal per scale). `None` when the rescale overflows: the caller treats
/// such a pair as not comparable - a raise is not taken on it, the stop not called moved.
fn compare(a: Price, b: Price) -> Option<Ordering> {
    let scale = a.scale().max(b.scale());
    let a = a.normalize_to(scale).ok()?;
    let b = b.normalize_to(scale).ok()?;
    Some(a.raw().cmp(&b.raw()))
}

fn rank(list: &[RowRef], row: &RowRef, what: &str) -> Result<usize, JudgeError> {
    list.iter()
        .position(|listed| listed == row)
        .ok_or_else(|| JudgeError::Property {
            number: 2,
            detail: format!("`{row}` has a {what} the compose order does not rank"),
        })
}
