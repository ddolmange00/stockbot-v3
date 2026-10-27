//! The action vocabulary of a row (design §7): only verbs the effector knows, each with the
//! arguments it takes, checked when the table loads — a level function the catalogue does not
//! provide, or a reason code the registry does not hold, refuses the table.
//!
//! An action is written `verb` or `verb(arg, …)`. Only the scenario machine writes `revise`
//! (refused in any other table): one writer of the scenario (design §4). The zone machine's
//! breakout and acted rejections reach it through `compose`, which derives the revision kind
//! from their transitions. A core invalidation's withdrawal revises nothing today; its record
//! names the support revision's cause (`SCENARIO_NEXT_SUPPORT`, the effector's detail).

use crate::catalogue::{Catalogue, CodeCatalogue};
use crate::error::JudgeError;

/// What a verb's arguments are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Args {
    /// No argument.
    None,
    /// One level function the catalogue provides (design §7-2).
    Level,
    /// One registered reason code.
    Code,
    /// One of a closed set of words.
    OneOf(&'static [&'static str]),
    /// One of a closed set of words, or a registered reason code.
    OneOfOrCode(&'static [&'static str]),
    /// Two words, one of each closed set: `first, second`.
    Pair(&'static [&'static str], &'static [&'static str]),
    /// One observation name: lower-case identifier.
    Observation,
    /// A machine and one of its states, `machine, State` (checked against the loaded table set:
    /// `compose::check_sets`).
    MachineState,
}

/// A verb of the action vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Verb {
    /// Raise the stop to a level (raise-only; compose takes the highest of a tick).
    RaiseStop,
    /// Move the lot's invalidation line `X` to a level (the zone breakout's `X′`).
    SetX,
    /// A protective full sell in the event's session.
    SellProtective,
    /// A discretionary full sell, with its exit reason.
    SellDiscretionary,
    /// A protective partial sell of the commanded quantity (a human reduce command).
    SellReduce,
    /// FLOW-1018 §1-7: a protective partial sell of the TP1 guard's shares at or under its line.
    SellGuard,
    /// FLOW-1018 §0-4 / §1-5: a discretionary partial sell of a portion of the lot, for a reason —
    /// `sell.part(THIRD, ADVERSE)`, a third on a reduce filing — outside the protective chain;
    /// §1-7 '구현 10-18 — 프로필': `sell.part(HALF, TAKE_PROFIT)` (a swing lot's unclear verdict at
    /// a strong band) and `sell.part(THIRD, TAKE_PROFIT)` (a day lot's surge), on a bar. The host
    /// takes `ADVERSE` on a filing's event only and `TAKE_PROFIT` on a bar's only.
    SellPart,
    /// FLOW-1018 §1-7: set the TP1 guard — half the lot's shares guarded at a level.
    GuardSet,
    /// Ask for an add: a structural, ladder-leg or main entry, or a playbook trigger code.
    AskAdd,
    /// Withdraw the lot's planned and resting legs, with the cause.
    WithdrawLegs,
    /// Write off a planned rung, with the cause.
    DiscardRung,
    /// Plan a reaped ladder leg again.
    RearmRung,
    /// Cancel a working order, with the cancel reason.
    Cancel,
    /// Arm the protection deadline.
    ArmDeadline,
    /// Hold, with the reason.
    Hold,
    /// Record a code. The machine's memory keeps each code its rows recorded, with the first
    /// time: a once-a-lot condition's `*_taken` state predicate reads it (`invalid`'s held set).
    Record,
    /// Record a numeric observation.
    Emit,
    /// Freeze a level's value into the machine's memory; from then on the level reads the
    /// frozen value (the entry bar low, the gap midpoint, a core invalidation's raise).
    Freeze,
    /// Escalate once per episode, with the code.
    Escalate,
    /// Set another machine's state (zone sub-machines; compose applies it).
    Set,
    /// Release the candidate's trigger, with the marker.
    ReleaseTrigger,
    /// Close the candidate, with the reason.
    CandidateClose,
    /// Mark the candidate invalidated.
    CandidateInvalidate,
    /// Lay a holding revision's new legs (D3; `PositionEvent::LadderRevised`), priced by a level
    /// function.
    LadderRevise,
    /// Write off the unsent main and ladder rungs.
    LadderDiscardUnsent,
    /// Revise the scenario, with the kind: the scenario machine's alone (one writer, design §4).
    Revise,
}

impl Verb {
    /// Every verb.
    pub const ALL: [Verb; 26] = [
        Verb::RaiseStop,
        Verb::SetX,
        Verb::SellProtective,
        Verb::SellDiscretionary,
        Verb::SellReduce,
        Verb::SellGuard,
        Verb::SellPart,
        Verb::GuardSet,
        Verb::AskAdd,
        Verb::WithdrawLegs,
        Verb::DiscardRung,
        Verb::RearmRung,
        Verb::Cancel,
        Verb::ArmDeadline,
        Verb::Hold,
        Verb::Record,
        Verb::Emit,
        Verb::Freeze,
        Verb::Escalate,
        Verb::Set,
        Verb::ReleaseTrigger,
        Verb::CandidateClose,
        Verb::CandidateInvalidate,
        Verb::LadderRevise,
        Verb::LadderDiscardUnsent,
        Verb::Revise,
    ];

    /// The table spelling.
    pub const fn spelling(self) -> &'static str {
        match self {
            Verb::RaiseStop => "raise_stop",
            Verb::SetX => "set_x",
            Verb::SellProtective => "sell.protective",
            Verb::SellDiscretionary => "sell.discretionary",
            Verb::SellReduce => "sell.reduce",
            Verb::SellGuard => "sell.guard",
            Verb::SellPart => "sell.part",
            Verb::GuardSet => "guard.set",
            Verb::AskAdd => "ask_add",
            Verb::WithdrawLegs => "withdraw_legs",
            Verb::DiscardRung => "discard_rung",
            Verb::RearmRung => "rearm_rung",
            Verb::Cancel => "cancel",
            Verb::ArmDeadline => "arm_deadline",
            Verb::Hold => "hold",
            Verb::Record => "record",
            Verb::Emit => "emit",
            Verb::Freeze => "freeze",
            Verb::Escalate => "escalate",
            Verb::Set => "set",
            Verb::ReleaseTrigger => "candidate.release_trigger",
            Verb::CandidateClose => "candidate.close",
            Verb::CandidateInvalidate => "candidate.invalidate",
            Verb::LadderRevise => "ladder.revise",
            Verb::LadderDiscardUnsent => "ladder.discard_unsent",
            Verb::Revise => "revise",
        }
    }

    const fn args(self) -> Args {
        match self {
            Verb::RaiseStop | Verb::SetX | Verb::Freeze | Verb::LadderRevise | Verb::GuardSet => {
                Args::Level
            }
            Verb::SellProtective
            | Verb::SellReduce
            | Verb::SellGuard
            | Verb::RearmRung
            | Verb::ArmDeadline
            | Verb::CandidateInvalidate
            | Verb::LadderDiscardUnsent => Args::None,
            Verb::SellDiscretionary => {
                Args::OneOf(&["TAKE_PROFIT", "THESIS_INVALIDATED", "EXIT", "BY_AVG"])
            }
            Verb::SellPart => Args::Pair(&["THIRD", "HALF"], &["ADVERSE", "TAKE_PROFIT"]),
            Verb::AskAdd => Args::OneOfOrCode(&["STRUCTURAL", "LEG", "MAIN"]),
            Verb::WithdrawLegs
            | Verb::DiscardRung
            | Verb::Cancel
            | Verb::Hold
            | Verb::Record
            | Verb::Escalate
            | Verb::ReleaseTrigger
            | Verb::CandidateClose => Args::Code,
            Verb::Emit => Args::Observation,
            Verb::Set => Args::MachineState,
            Verb::Revise => Args::OneOf(&[
                "BRK_TO_BRK_PB",
                "NEXT_SUPPORT",
                "D1_BASIS_REVISED",
                "STRENGTHENED",
                "WEAKENED",
            ]),
        }
    }

    fn named(spelling: &str) -> Option<Verb> {
        Verb::ALL
            .into_iter()
            .find(|verb| verb.spelling() == spelling)
    }
}

/// One action of a row: a verb and its checked arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    /// The verb.
    pub verb: Verb,
    /// Its arguments, as written.
    pub args: Vec<String>,
}

impl Action {
    /// Parses and checks `text` against the vocabulary, the catalogue's level functions and the
    /// registry's codes of `owner`.
    pub fn parse(
        text: &str,
        catalogue: &Catalogue,
        codes: &dyn CodeCatalogue,
        owner: &str,
    ) -> Result<Action, JudgeError> {
        let refuse = |why: &'static str| JudgeError::Action {
            text: text.to_owned(),
            why,
        };
        let text_trimmed = text.trim();
        let (name, args) = match text_trimmed.find('(') {
            None => (text_trimmed, Vec::new()),
            Some(open) => {
                let inner = text_trimmed[open + 1..]
                    .strip_suffix(')')
                    .ok_or_else(|| refuse("an argument list ends with `)`"))?;
                let args = if inner.trim().is_empty() {
                    Vec::new()
                } else {
                    inner.split(',').map(|arg| arg.trim().to_owned()).collect()
                };
                (text_trimmed[..open].trim(), args)
            }
        };
        let verb = Verb::named(name).ok_or_else(|| refuse("no such verb"))?;
        if verb == Verb::Revise && owner != "scenario" {
            return Err(refuse("only the scenario machine revises the scenario"));
        }
        if args.iter().any(String::is_empty) {
            return Err(refuse("an argument is empty"));
        }
        let one = |args: &[String]| -> Result<String, JudgeError> {
            match args {
                [only] => Ok(only.clone()),
                _ => Err(refuse("takes exactly one argument")),
            }
        };
        match verb.args() {
            Args::None => {
                if !args.is_empty() {
                    return Err(refuse("takes no argument"));
                }
            }
            Args::Level => {
                let level = one(&args)?;
                if !catalogue.has_level(&level) {
                    return Err(JudgeError::LevelUnprovided { name: level });
                }
            }
            Args::Code => {
                let code = one(&args)?;
                require_code(codes, owner, &code)?;
            }
            Args::OneOf(words) => {
                let word = one(&args)?;
                if !words.contains(&word.as_str()) {
                    return Err(refuse("the argument is not one of the verb's words"));
                }
            }
            Args::OneOfOrCode(words) => {
                let word = one(&args)?;
                if !words.contains(&word.as_str()) {
                    require_code(codes, owner, &word)?;
                }
            }
            Args::Pair(firsts, seconds) => match args.as_slice() {
                [first, second]
                    if firsts.contains(&first.as_str()) && seconds.contains(&second.as_str()) => {}
                [_, _] => return Err(refuse("an argument is not one of the verb's words")),
                _ => return Err(refuse("takes two arguments")),
            },
            Args::Observation => {
                let name = one(&args)?;
                let lower = name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_');
                if !lower || name.starts_with(|c: char| c.is_ascii_digit()) {
                    return Err(refuse("an observation name is a lower-case identifier"));
                }
            }
            Args::MachineState => {
                if args.len() != 2 {
                    return Err(refuse("takes a machine and a state"));
                }
            }
        }
        Ok(Action { verb, args })
    }
}

/// Refuses a code the registry does not hold for `owner`.
pub(crate) fn require_code(
    codes: &dyn CodeCatalogue,
    owner: &str,
    code: &str,
) -> Result<(), JudgeError> {
    if codes.knows(owner, code) {
        Ok(())
    } else {
        Err(JudgeError::CodeUnregistered {
            owner: owner.to_owned(),
            code: code.to_owned(),
        })
    }
}
