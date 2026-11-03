//! The runner's watch and candidate lists (`plan/impl/FLOW-1018.md` §1-3, T1.3b; `runtime.sqlite`
//! generation 28, `stock_strategy::runner_facts::RunnerCandidateListDoc`): display facts derived
//! mechanically from the scan's candidate registry and the entry machine — never a judgement of
//! their own — published beside the decisions and never read back by them.
//!
//! * **Watch** — a candidate `SCENARIO_READY` whose entry is `WATCH`, or `ARMED` from an earlier
//!   session (the entry machine disarms only on a later scan; the candidate list is the
//!   session's — FLOW "오늘 목록은 하루치").
//! * **Candidate** — its entry `TRIGGERED` or `ORDER_PENDING`, or `ARMED` in the session now in
//!   progress (its last entry step at or after the session's open, before its close).
//! * Off both — closed (its terminal reason), the lot opened (`LOT_OPENED`), not yet ready.
//!
//! [`place`] is that rule for one record. The runner gathers a [`ListsPass`]; the display pass
//! keeps what it last published and makes the moves of [`publish_step`] — `WATCH_ADDED`,
//! `PROMOTED` (the entry state reached), `DEMOTED` (`ENTRY_WATCH` or `SESSION_PASSED`), `DROPPED`
//! (why it is off) — and each row's `since_ns`. A restarted display pass starts from the rows last
//! published ([`shown_of`]): display continuity only.
//!
//! Scores are the candidate's preview card (`C_preview`, `plan::preview_card`: what is known
//! without a trigger), cached by the runner; a row says `PREVIEW` — no trigger card is kept for a
//! row to state. The §1-1 screen is the junk filter's verdict on the listed candidate's instrument
//! now (`junk_filter.rs`, [`first_filter`]): passed = `PASS`; not judged = `UNJUDGED` with why
//! ([`FIRST_FILTER_UNJUDGED`]); a rule holding = the candidate leaves both lists
//! ([`FIRST_FILTER_FAILED`], FLOW §1-3 "1차 필터 탈락") — display only: the candidate keeps its life
//! (the first filter stops new discoveries and watch claims; "후보 수명은 지금 규칙"). The arm
//! distance is not stated by the entry kernel yet ([`ARM_DISTANCE_NOT_STATED`]).

use std::collections::BTreeMap;

use stock_domain::candidate::CandidateState;
use stock_domain::entry::EntryState;
use stock_strategy::lifecycle::CandidateRecord;
use stock_strategy::playbook::score::ScoreCard;
use stock_strategy::runner_facts::{
    RUNNER_CANDIDATE_LIST_EVENT_SCHEMA, RUNNER_CANDIDATE_LISTS_SCHEMA, RunnerCandidateListDoc,
    RunnerCandidateListEventDoc,
};

/// How often the display pass asks for the lists.
pub const LISTS_INTERVAL_NS: i64 = 60 * 1_000_000_000;

// The reasons the lists write — every blank reason and every move's reason — are owner `lists`
// codes of the reason registry (`rust/stock-reasons/registry/lists.toml`), spelled as they
// register; the desk reads their words there.

/// The registry owner of the lists' reasons.
pub const REASON_OWNER: &str = "lists";

/// The §1-1 screen is not judged — `LISTS_FIRST_FILTER_UNJUDGED{why=<the junk filter's code>}`
/// (`JUNK_RUN_NOT_READ` · `JUNK_RUN_STALE` · `JUNK_RULE_OTHER`, or `SESSION_NOT_PLACED`).
pub const FIRST_FILTER_UNJUDGED: &str = "LISTS_FIRST_FILTER_UNJUDGED";

/// Off: the §1-1 screen fails — `LISTS_FIRST_FILTER_FAILED{rule=<the holding junk rule's code>}`.
pub const FIRST_FILTER_FAILED: &str = "LISTS_FIRST_FILTER_FAILED";

/// The §1-1 screen passed with rules not judged (G2 strategy audit M10) —
/// `LISTS_FIRST_FILTER_PARTIAL{unjudged=<n>}` beside `PASS`.
pub const FIRST_FILTER_PARTIAL: &str = "LISTS_FIRST_FILTER_PARTIAL";

/// The entry kernel states no distance to the arm line yet.
pub const ARM_DISTANCE_NOT_STATED: &str = "LISTS_ARM_DISTANCE_NOT_STATED";

/// A candidate with no preview computed since it became ready (no view of its instrument came).
pub const PREVIEW_NOT_COMPUTED: &str = "LISTS_PREVIEW_NOT_COMPUTED";

/// The candidate's package version is not the active one: no preview.
pub const PACKAGE_VERSION_NOT_ACTIVE: &str = "LISTS_PACKAGE_VERSION_NOT_ACTIVE";

/// OVERHAUL-1103 O-20: the instrument's common-truth view, read for its preview facts when no
/// view has shown it since the boot, did not read (`Runner::fill_list_view_facts`): no preview,
/// tried again at the next refresh.
pub const PREVIEW_VIEW_UNREADABLE: &str = "LISTS_PREVIEW_VIEW_UNREADABLE";

/// The feature layer refused the preview's score supply.
pub const PREVIEW_SUPPLY_REFUSED: &str = "LISTS_PREVIEW_SUPPLY_REFUSED";

/// The playbook has no score table.
const NO_SCORE_TABLE: &str = "LISTS_NO_SCORE_TABLE";

/// No row of the score table is known.
const NO_KNOWN_ROW: &str = "LISTS_NO_KNOWN_ROW";

/// The card was scored without its story.
const NO_STORY_CARD: &str = "LISTS_NO_STORY_CARD";

/// No story item is known.
const NO_KNOWN_STORY_ITEM: &str = "LISTS_NO_KNOWN_STORY_ITEM";

/// Watched: the scenario is ready, the entry waits.
const ENTRY_WATCH: &str = "LISTS_ENTRY_WATCH";

/// Watched again: the session the entry armed in passed.
const SESSION_PASSED: &str = "LISTS_SESSION_PASSED";

/// Today's candidate: the entry armed in the session now in progress.
const ARMED_IN_SESSION: &str = "LISTS_ARMED_IN_SESSION";

/// Today's candidate: the entry triggered.
const ENTRY_TRIGGERED: &str = "LISTS_ENTRY_TRIGGERED";

/// Today's candidate: the entry's order is out.
const ENTRY_ORDER_PENDING: &str = "LISTS_ENTRY_ORDER_PENDING";

/// Off: the entry filled and the lot is open.
const LOT_OPENED: &str = "LISTS_LOT_OPENED";

/// Off: the scenario is not ready.
const NOT_SCENARIO_READY: &str = "LISTS_NOT_SCENARIO_READY";

/// Off: a ready candidate with no entry state (the registry's contract broken).
const NO_ENTRY: &str = "LISTS_NO_ENTRY";

/// Off: a placed candidate with no scenario (the registry's contract broken).
pub const NO_SCENARIO: &str = "LISTS_NO_SCENARIO";

/// Off: the candidate closed — `LISTS_CANDIDATE_CLOSED{terminal=<its terminal reason>}`, the
/// argument a candidate-machine code (`stock_domain::candidate::CandidateTerminalReason`).
const CANDIDATE_CLOSED: &str = "LISTS_CANDIDATE_CLOSED";

/// Off: the candidate left the registry.
const CANDIDATE_GONE: &str = "LISTS_CANDIDATE_GONE";

/// The facts of an instrument's view a preview card reads (the tick keeps them, the display pass
/// computes the card): the regime, breadth, tiers and confluence.
pub const PREVIEW_FACTS: [&str; 4] = [
    stock_features::score_inputs::REGIME_FACT,
    stock_features::score_inputs::BREADTH_FACT,
    stock_features::score_inputs::TIERS_FACT,
    "STRUCTURE.CONFLUENCE",
];

/// One of the two lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    /// The watch list.
    Watch,
    /// Today's candidate list.
    Candidate,
}

impl List {
    /// The table's spelling.
    pub const fn code(self) -> &'static str {
        match self {
            List::Watch => "WATCH",
            List::Candidate => "CANDIDATE",
        }
    }

    fn of(code: &str) -> Option<List> {
        match code {
            "WATCH" => Some(List::Watch),
            "CANDIDATE" => Some(List::Candidate),
            _ => None,
        }
    }
}

/// Where `record` is (module doc), `session` today's regular session of its market
/// (`(open, close)`, `None` = no session today) at `now`: the list and why it is on it (the entry
/// state reached, `LISTS_ENTRY_WATCH`, `LISTS_SESSION_PASSED`), or why it is on neither.
///
/// # Errors
///
/// Why the record is on neither list: `LISTS_CANDIDATE_CLOSED{terminal=…}`, `LISTS_LOT_OPENED`,
/// `LISTS_NOT_SCENARIO_READY`, `LISTS_NO_ENTRY`.
pub fn place(
    record: &CandidateRecord,
    session: Option<(i64, i64)>,
    now: i64,
) -> Result<(List, &'static str), String> {
    match record.state() {
        CandidateState::Closed => {
            return Err(record.terminal().map_or_else(
                || CANDIDATE_CLOSED.to_owned(),
                |(reason, _)| format!("{CANDIDATE_CLOSED}{{terminal={}}}", reason.code()),
            ));
        }
        CandidateState::ScenarioReady => {}
        CandidateState::Discovered | CandidateState::Observing => {
            return Err(NOT_SCENARIO_READY.to_owned());
        }
    }
    match record.entry() {
        None => Err(NO_ENTRY.to_owned()),
        Some(EntryState::Active) => Err(LOT_OPENED.to_owned()),
        Some(EntryState::Triggered) => Ok((List::Candidate, ENTRY_TRIGGERED)),
        Some(EntryState::OrderPending) => Ok((List::Candidate, ENTRY_ORDER_PENDING)),
        Some(EntryState::Armed) => {
            let today = session.is_some_and(|(open, close)| {
                now < close && record.last_step_at_ns().is_some_and(|step| step >= open)
            });
            Ok(if today {
                (List::Candidate, ARMED_IN_SESSION)
            } else {
                (List::Watch, SESSION_PASSED)
            })
        }
        Some(EntryState::Watch) => Ok((List::Watch, ENTRY_WATCH)),
    }
}

/// A candidate's preview scores, ppm, each or why it has none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListScores {
    /// `C`.
    pub c: Result<u32, String>,
    /// `P`.
    pub p: Result<u32, String>,
    /// `S`.
    pub s: Result<u32, String>,
    /// The story's coverage.
    pub coverage_s: Result<u32, String>,
    /// The card's grade.
    pub grade: Option<String>,
    /// The card's playbook.
    pub playbook: Option<String>,
    /// The story's context.
    pub story_context: Option<String>,
}

impl ListScores {
    /// Every score blank for `reason`.
    pub fn blank(reason: &str) -> ListScores {
        ListScores {
            c: Err(reason.to_owned()),
            p: Err(reason.to_owned()),
            s: Err(reason.to_owned()),
            coverage_s: Err(reason.to_owned()),
            grade: None,
            playbook: None,
            story_context: None,
        }
    }

    /// The scores of a preview card; `None` = the playbook has no table (`NO_SCORE_TABLE`).
    pub fn of(card: Option<&ScoreCard>) -> ListScores {
        let Some(card) = card else {
            return ListScores::blank(NO_SCORE_TABLE);
        };
        let known = |value: Option<u32>, why: &str| value.ok_or_else(|| why.to_owned());
        let story = card.story.as_ref();
        ListScores {
            c: known(card.score_ppm, NO_KNOWN_ROW),
            p: known(card.playbook_score_ppm, NO_KNOWN_ROW),
            s: story.map_or_else(
                || Err(NO_STORY_CARD.to_owned()),
                |story| known(story.score_ppm, NO_KNOWN_STORY_ITEM),
            ),
            coverage_s: story.map_or_else(
                || Err(NO_STORY_CARD.to_owned()),
                |story| Ok(story.coverage_ppm),
            ),
            grade: Some(card.grade.code().to_owned()),
            playbook: Some(card.playbook.code().to_owned()),
            story_context: story.map(|story| story.context.code().to_owned()),
        }
    }
}

/// A candidate's preview scores with what they were computed on — its scenario's revision, its
/// instrument's last completed `D1` bar, its story run's session and how many polled filings its
/// disclosure rows read — computed again only when one moves (the runner's cache, not carried).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListPreview {
    /// `(scenario revision, D1 bar end, story session, polled filings, (grade record as-of, AI
    /// reading's newest row, the selection run's judged session))` (`runner/rank.rs` `PreviewKey`).
    pub key: (u32, i64, Option<chrono::NaiveDate>, usize, (i64, i64, i64)),
    /// The scores.
    pub scores: ListScores,
}

/// One candidate on a list this pass.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// The candidate.
    pub candidate_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// Its package.
    pub strategy_id: String,
    /// Its list.
    pub list: List,
    /// Why it is on it ([`place`]).
    pub why: &'static str,
    /// Its entry state's spelling.
    pub entry_state: &'static str,
    /// Its scenario.
    pub scenario: (String, u32),
    /// Its preview scores.
    pub scores: ListScores,
    /// Its §1-1 screen ([`first_filter`]).
    pub first_filter: FirstFilter,
}

/// A candidate on neither list this pass, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Off {
    /// Its instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// Why.
    pub reason: String,
}

/// What the runner gathers for one display pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ListsPass {
    /// The listed candidates.
    pub members: Vec<Member>,
    /// Every other candidate the registry holds, by id.
    pub off: BTreeMap<String, Off>,
}

/// What the display pass keeps of a published row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// Its list.
    pub list: List,
    /// Since when.
    pub since_ns: i64,
    /// Its instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
}

/// What the display pass keeps of `docs` — the rows last published, read back at a restart.
pub fn shown_of(docs: &[RunnerCandidateListDoc]) -> BTreeMap<String, Shown> {
    docs.iter()
        .filter_map(|doc| {
            List::of(&doc.list).map(|list| {
                (
                    doc.candidate_id.clone(),
                    Shown {
                        list,
                        since_ns: doc.since_ns,
                        instrument_id: doc.instrument_id.clone(),
                        market: doc.market.clone(),
                    },
                )
            })
        })
        .collect()
}

fn split(score: &Result<u32, String>) -> (Option<u32>, Option<String>) {
    match score {
        Ok(ppm) => (Some(*ppm), None),
        Err(why) => (None, Some(why.clone())),
    }
}

/// One publication at `now` (module doc): the rows of `pass`, the moves since `shown`, and what to
/// keep after it.
pub fn publish_step(
    shown: &BTreeMap<String, Shown>,
    pass: &ListsPass,
    now: i64,
) -> (
    Vec<RunnerCandidateListDoc>,
    Vec<RunnerCandidateListEventDoc>,
    BTreeMap<String, Shown>,
) {
    let mut docs = Vec::with_capacity(pass.members.len());
    let mut events = Vec::new();
    let mut kept = BTreeMap::new();
    let event = |id: &str,
                 (instrument, market): (&str, &str),
                 kind: &str,
                 (from, to): (&str, &str),
                 reason: &str| {
        RunnerCandidateListEventDoc {
            schema: RUNNER_CANDIDATE_LIST_EVENT_SCHEMA.to_owned(),
            candidate_id: id.to_owned(),
            at_ns: now,
            kind: kind.to_owned(),
            instrument_id: instrument.to_owned(),
            market: market.to_owned(),
            from_list: from.to_owned(),
            to_list: to.to_owned(),
            reason: reason.to_owned(),
        }
    };
    for member in &pass.members {
        let id = member.candidate_id.as_str();
        let at = (member.instrument_id.as_str(), member.market.as_str());
        let to = member.list.code();
        let since = match shown.get(id) {
            // A row is never published before it was listed (a wall clock stepped back).
            Some(before) if before.list == member.list => before.since_ns.min(now),
            Some(before) => {
                let kind = match member.list {
                    List::Candidate => "PROMOTED",
                    List::Watch => "DEMOTED",
                };
                events.push(event(id, at, kind, (before.list.code(), to), member.why));
                now
            }
            None => {
                let kind = match member.list {
                    List::Watch => "WATCH_ADDED",
                    List::Candidate => "PROMOTED",
                };
                events.push(event(id, at, kind, ("NONE", to), member.why));
                now
            }
        };
        let (c_ppm, c_blank_reason) = split(&member.scores.c);
        let (p_ppm, p_blank_reason) = split(&member.scores.p);
        let (s_ppm, s_blank_reason) = split(&member.scores.s);
        let (coverage_s_ppm, coverage_s_blank_reason) = split(&member.scores.coverage_s);
        docs.push(RunnerCandidateListDoc {
            schema: RUNNER_CANDIDATE_LISTS_SCHEMA.to_owned(),
            candidate_id: member.candidate_id.clone(),
            instrument_id: member.instrument_id.clone(),
            market: member.market.clone(),
            strategy_id: member.strategy_id.clone(),
            list: to.to_owned(),
            entry_state: member.entry_state.to_owned(),
            score_basis: "PREVIEW".to_owned(),
            first_filter: member.first_filter.code().to_owned(),
            first_filter_reason: member.first_filter.reason(),
            scenario_id: member.scenario.0.clone(),
            scenario_revision: member.scenario.1,
            playbook: member.scores.playbook.clone(),
            grade: member.scores.grade.clone(),
            c_ppm,
            c_blank_reason,
            p_ppm,
            p_blank_reason,
            s_ppm,
            s_blank_reason,
            coverage_s_ppm,
            coverage_s_blank_reason,
            story_context: member.scores.story_context.clone(),
            arm_distance_atr_ppm: None,
            arm_distance_atr_blank_reason: Some(ARM_DISTANCE_NOT_STATED.to_owned()),
            since_ns: since,
            published_at_ns: now,
        });
        kept.insert(
            member.candidate_id.clone(),
            Shown {
                list: member.list,
                since_ns: since,
                instrument_id: member.instrument_id.clone(),
                market: member.market.clone(),
            },
        );
    }
    for (id, before) in shown {
        if kept.contains_key(id) {
            continue;
        }
        let reason = pass
            .off
            .get(id)
            .map_or(CANDIDATE_GONE, |off| off.reason.as_str());
        events.push(event(
            id,
            (before.instrument_id.as_str(), before.market.as_str()),
            "DROPPED",
            (before.list.code(), "NONE"),
            reason,
        ));
    }
    (docs, events, kept)
}

/// A listed candidate's §1-1 screen (the row's `first_filter`, `first_filter_reason`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FirstFilter {
    /// No rule holds; `unjudged` of the eight were not judged (G2 strategy audit M10: shown as
    /// `PASS` with `LISTS_FIRST_FILTER_PARTIAL{unjudged=<n>}`, never a bare pass).
    Pass {
        /// How many rules were not judged.
        unjudged: usize,
    },
    /// Not judged, and why ([`FIRST_FILTER_UNJUDGED`] text).
    Unjudged(String),
}

impl FirstFilter {
    /// The row's `first_filter`.
    pub const fn code(&self) -> &'static str {
        match self {
            FirstFilter::Pass { .. } => "PASS",
            FirstFilter::Unjudged(_) => "UNJUDGED",
        }
    }

    /// The row's `first_filter_reason`.
    pub fn reason(&self) -> Option<String> {
        match self {
            FirstFilter::Pass { unjudged: 0 } => None,
            FirstFilter::Pass { unjudged } => {
                Some(format!("{FIRST_FILTER_PARTIAL}{{unjudged={unjudged}}}"))
            }
            FirstFilter::Unjudged(why) => Some(why.clone()),
        }
    }
}

/// A listed candidate's §1-1 screen from the junk filter's verdict on its instrument (module doc):
/// passed, naming how many rules were not judged — every one of the eight not judged is no pass
/// but `UNJUDGED` (`ALL_RULES_UNJUDGED`, G2 strategy audit M10); not judged
/// ([`FIRST_FILTER_UNJUDGED`] with the filter's code); `Err(reason)` off both lists
/// ([`FIRST_FILTER_FAILED`] with the holding rule's code).
pub fn first_filter(verdict: &super::junk_filter::JunkVerdict) -> Result<FirstFilter, String> {
    use super::junk_filter::JunkVerdict;
    match verdict {
        JunkVerdict::Junk { code, .. } => Err(format!("{FIRST_FILTER_FAILED}{{rule={code}}}")),
        JunkVerdict::Pass { unjudged, .. }
            if unjudged.len() >= stock_analysis::junk::RULES.len() =>
        {
            Ok(FirstFilter::Unjudged(format!(
                "{FIRST_FILTER_UNJUDGED}{{why=ALL_RULES_UNJUDGED}}"
            )))
        }
        JunkVerdict::Pass { unjudged, .. } => Ok(FirstFilter::Pass {
            unjudged: unjudged.len(),
        }),
        // The filter's own text carries its argument in braces; the lists' argument is its code.
        JunkVerdict::Unjudged { reason } => Ok(FirstFilter::Unjudged(format!(
            "{FIRST_FILTER_UNJUDGED}{{why={}}}",
            reason.split('{').next().unwrap_or(reason)
        ))),
    }
}

/// The §1-1 screen of a candidate whose market places no completed session now: not judged.
pub fn first_filter_unplaced() -> FirstFilter {
    FirstFilter::Unjudged(format!("{FIRST_FILTER_UNJUDGED}{{why=SESSION_NOT_PLACED}}"))
}

/// The entry state's spelling on a list row.
pub const fn entry_code(state: EntryState) -> &'static str {
    match state {
        EntryState::Watch => "WATCH",
        EntryState::Armed => "ARMED",
        EntryState::Triggered => "TRIGGERED",
        EntryState::OrderPending => "ORDER_PENDING",
        EntryState::Active => "ACTIVE",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One expected move: the candidate, the kind, `from>to`, the reason.
    type Move = (&'static str, &'static str, &'static str, &'static str);

    /// One display pass: its instant, the pass, the moves it makes.
    type Step = (i64, ListsPass, Vec<Move>);

    fn member(id: &str, list: List, why: &'static str) -> Member {
        Member {
            candidate_id: id.to_owned(),
            instrument_id: "KRX:005930".to_owned(),
            market: "KR".to_owned(),
            strategy_id: "S03S_SWING_PULLBACK_BUY".to_owned(),
            list,
            why,
            entry_state: match list {
                List::Watch => "WATCH",
                List::Candidate => "ARMED",
            },
            scenario: ("scn-1".to_owned(), 1),
            scores: ListScores::blank(PREVIEW_NOT_COMPUTED),
            first_filter: FirstFilter::Pass { unjudged: 0 },
        }
    }

    fn kinds(events: &[RunnerCandidateListEventDoc]) -> Vec<(String, String, String, String)> {
        events
            .iter()
            .map(|e| {
                (
                    e.candidate_id.clone(),
                    e.kind.clone(),
                    format!("{}>{}", e.from_list, e.to_list),
                    e.reason.clone(),
                )
            })
            .collect()
    }

    /// FLOW-1018 §1-3 (`promotion_on_arm_and_demotion_at_session_end`,
    /// `dropped_on_x_break_names_the_reason`): a candidate joins the watch list, is promoted when
    /// its entry arms, demoted when the session passes, dropped with its terminal reason — each
    /// move once, `since_ns` reset on a move and kept otherwise, every document valid.
    #[test]
    fn the_lists_move_on_the_entry_and_the_session_and_say_why() {
        let mut shown = BTreeMap::new();
        let steps: [Step; 5] = [
            (
                100,
                ListsPass {
                    members: vec![member("c-1", List::Watch, ENTRY_WATCH)],
                    off: BTreeMap::new(),
                },
                vec![("c-1", "WATCH_ADDED", "NONE>WATCH", ENTRY_WATCH)],
            ),
            (
                200,
                ListsPass {
                    members: vec![member("c-1", List::Watch, ENTRY_WATCH)],
                    off: BTreeMap::new(),
                },
                vec![],
            ),
            (
                300,
                ListsPass {
                    members: vec![member("c-1", List::Candidate, ARMED_IN_SESSION)],
                    off: BTreeMap::new(),
                },
                vec![("c-1", "PROMOTED", "WATCH>CANDIDATE", ARMED_IN_SESSION)],
            ),
            (
                400,
                ListsPass {
                    members: vec![member("c-1", List::Watch, SESSION_PASSED)],
                    off: BTreeMap::new(),
                },
                vec![("c-1", "DEMOTED", "CANDIDATE>WATCH", SESSION_PASSED)],
            ),
            (
                500,
                ListsPass {
                    members: vec![],
                    off: BTreeMap::from([(
                        "c-1".to_owned(),
                        Off {
                            instrument_id: "KRX:005930".to_owned(),
                            market: "KR".to_owned(),
                            reason: "LISTS_CANDIDATE_CLOSED{terminal=THESIS_INVALIDATED}"
                                .to_owned(),
                        },
                    )]),
                },
                vec![(
                    "c-1",
                    "DROPPED",
                    "WATCH>NONE",
                    "LISTS_CANDIDATE_CLOSED{terminal=THESIS_INVALIDATED}",
                )],
            ),
        ];
        let mut since = Vec::new();
        for (now, pass, expected) in steps {
            let (docs, events, kept) = publish_step(&shown, &pass, now);
            for doc in &docs {
                doc.validate().expect("a valid row");
                since.push(doc.since_ns);
            }
            for event in &events {
                event.validate().expect("a valid move");
            }
            let expected: Vec<(String, String, String, String)> = expected
                .iter()
                .map(|(a, b, c, d)| ((*a).into(), (*b).into(), (*c).into(), (*d).into()))
                .collect();
            assert_eq!(kinds(&events), expected, "at {now}");
            shown = kept;
        }
        assert_eq!(
            since,
            [100, 100, 300, 400],
            "kept on no move, reset on a move"
        );
        assert!(shown.is_empty());
    }

    /// A restarted display pass starts from the rows last published: nothing moves, `since_ns`
    /// carries (`new_epoch_keeps_the_instrument_on_the_watch_list`'s continuity); a candidate the
    /// registry no longer holds is dropped `CANDIDATE_GONE`.
    #[test]
    fn a_restart_continues_from_the_published_rows() {
        let pass = ListsPass {
            members: vec![member("c-1", List::Watch, ENTRY_WATCH)],
            off: BTreeMap::new(),
        };
        let (docs, _, _) = publish_step(&BTreeMap::new(), &pass, 100);
        let seeded = shown_of(&docs);
        let (again, events, _) = publish_step(&seeded, &pass, 900);
        assert!(events.is_empty());
        assert_eq!(again[0].since_ns, 100);
        // A wall clock stepped back before the row was listed: never published before its listing.
        let (back, events, _) = publish_step(&seeded, &pass, 60);
        assert!(events.is_empty());
        assert_eq!((back[0].since_ns, back[0].published_at_ns), (60, 60));
        back[0].validate().expect("the row validates");
        let (_, events, kept) = publish_step(&seeded, &ListsPass::default(), 950);
        assert_eq!(
            kinds(&events),
            [(
                "c-1".to_owned(),
                "DROPPED".to_owned(),
                "WATCH>NONE".to_owned(),
                CANDIDATE_GONE.to_owned()
            )]
        );
        assert!(kept.is_empty());
    }

    /// [`place`] on a record as the registry moves it: not ready is off; ready with its entry
    /// `WATCH` is watched; `ARMED` in the session now in progress is a candidate, and the same
    /// `ARMED` once that session passed — at its close, before the next day's open, on a day with
    /// no session — is watched again; triggered is a candidate whatever the session; closed is
    /// off with its terminal reason.
    #[test]
    fn place_reads_the_entry_and_the_session_in_progress() {
        use stock_domain::candidate::CandidateTerminalReason;
        use stock_domain::discovery::DiscoveryAxis;
        use stock_domain::instrument::InstrumentId;
        use stock_domain::numeric::Price;
        use stock_domain::scenario::{
            Horizon, Invalidation, InvalidationKind, ScenarioCoordinates, ScenarioEnvelope,
        };
        use stock_domain::time::Pit4;
        use stock_strategy::ir::RawIdentity;
        use stock_strategy::lifecycle::{CandidateRegistry, DiscoverySignal};

        const OPEN: i64 = 1_000;
        const CLOSE: i64 = 2_000;
        let today = Some((OPEN, CLOSE));
        let mut registry = CandidateRegistry::new();
        let signal = DiscoverySignal::new(
            InstrumentId::new("KRX:005930").expect("instrument"),
            "base-1",
            Horizon::Days,
            Pit4::new(100, 100, 100, 100).expect("pit"),
        )
        .expect("signal");
        let identity = RawIdentity {
            strategy_id: "W01".into(),
            version: "1.0.0".into(),
        };
        let id = registry
            .discover(&signal, &identity, DiscoveryAxis::Structural)
            .expect("discovered")
            .candidate_id;
        let at = |registry: &CandidateRegistry, session: Option<(i64, i64)>, now: i64| {
            place(registry.get(&id).expect("the record"), session, now)
        };
        assert_eq!(
            at(&registry, today, 150),
            Err(NOT_SCENARIO_READY.to_owned())
        );
        registry
            .advance(&id, CandidateState::Observing, 200)
            .expect("observing");
        let coordinates = ScenarioCoordinates::new(
            Price::new(1_000, 0).expect("price"),
            Some(Price::new(900, 0).expect("price")),
            None,
            "await".to_owned(),
            i64::MAX,
        )
        .expect("coordinates");
        let scenario = ScenarioEnvelope::new(
            "SCN-1".to_owned(),
            1,
            id.clone(),
            Horizon::Days,
            String::new(),
            Vec::new(),
            coordinates,
            vec![Invalidation {
                kind: InvalidationKind::PriceStop,
                spec: "base_low".to_owned(),
            }],
            "1.0.0".to_owned(),
            Vec::new(),
        )
        .expect("scenario");
        registry.attach_scenario(&id, scenario, 300).expect("ready");
        assert_eq!(at(&registry, today, 400), Ok((List::Watch, ENTRY_WATCH)));
        registry
            .apply_entry_move(&id, EntryState::Watch, EntryState::Armed, 1_500)
            .expect("armed");
        assert_eq!(
            at(&registry, today, 1_600),
            Ok((List::Candidate, ARMED_IN_SESSION))
        );
        assert_eq!(
            at(&registry, today, CLOSE),
            Ok((List::Watch, SESSION_PASSED)),
            "the session closed"
        );
        assert_eq!(
            at(&registry, Some((5_000, 6_000)), 4_900),
            Ok((List::Watch, SESSION_PASSED)),
            "the next day, before its open"
        );
        assert_eq!(
            at(&registry, None, 1_600),
            Ok((List::Watch, SESSION_PASSED)),
            "no session today"
        );
        registry
            .apply_entry_move(&id, EntryState::Armed, EntryState::Triggered, 1_700)
            .expect("triggered");
        assert_eq!(
            at(&registry, None, 1_800),
            Ok((List::Candidate, ENTRY_TRIGGERED))
        );
        registry
            .close(&id, CandidateTerminalReason::ThesisInvalidated, 1_900)
            .expect("closed");
        assert_eq!(
            at(&registry, today, 1_950),
            Err(format!("{CANDIDATE_CLOSED}{{terminal=THESIS_INVALIDATED}}"))
        );
    }

    /// Every reason the lists write is an owner `lists` code of the reason registry
    /// (`rust/stock-reasons/registry/lists.toml`) in its text form — the desk reads the words
    /// there, one wording, the producer's — a closed candidate's with its terminal reason.
    #[test]
    fn every_reason_the_lists_write_is_registered() {
        let lists = stock_reasons::Owner::from_id(REASON_OWNER).expect("the lists owner");
        let mut written: Vec<String> = [
            ARM_DISTANCE_NOT_STATED,
            PREVIEW_NOT_COMPUTED,
            PACKAGE_VERSION_NOT_ACTIVE,
            PREVIEW_SUPPLY_REFUSED,
            NO_SCORE_TABLE,
            NO_KNOWN_ROW,
            NO_STORY_CARD,
            NO_KNOWN_STORY_ITEM,
            ENTRY_WATCH,
            SESSION_PASSED,
            ARMED_IN_SESSION,
            ENTRY_TRIGGERED,
            ENTRY_ORDER_PENDING,
            LOT_OPENED,
            NOT_SCENARIO_READY,
            NO_ENTRY,
            NO_SCENARIO,
            CANDIDATE_CLOSED,
            CANDIDATE_GONE,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for terminal in stock_domain::candidate::CandidateTerminalReason::ALL {
            written.push(format!(
                "{CANDIDATE_CLOSED}{{terminal={}}}",
                terminal.code()
            ));
        }
        for code in stock_analysis::junk::RULES.map(|(_, code)| code) {
            written.push(format!("{FIRST_FILTER_FAILED}{{rule={code}}}"));
        }
        for why in [
            "JUNK_RUN_NOT_READ",
            "JUNK_RUN_STALE",
            "JUNK_RULE_OTHER",
            "SESSION_NOT_PLACED",
        ] {
            written.push(format!("{FIRST_FILTER_UNJUDGED}{{why={why}}}"));
        }
        if let Some(why) = first_filter_unplaced().reason() {
            written.push(why);
        }
        written.push(format!("{FIRST_FILTER_PARTIAL}{{unjudged=3}}"));
        written.push(format!("{FIRST_FILTER_UNJUDGED}{{why=ALL_RULES_UNJUDGED}}"));
        for text in &written {
            assert!(
                stock_reasons::ReasonRef::parse_text(lists, text).is_some(),
                "{text}"
            );
        }
    }

    /// FLOW-1018 §1-1 / §1-3 (`watch_list_drops_a_junk_instrument`): the screen of a listed
    /// candidate's instrument — passed is `PASS`, not judged `UNJUDGED` with the filter's code, a
    /// holding rule takes the row off both lists (one `DROPPED` with the rule), the candidate
    /// itself untouched (the pass only displays).
    #[test]
    fn watch_list_drops_a_junk_instrument() {
        use super::super::junk_filter::JunkVerdict;
        let session = chrono::NaiveDate::from_ymd_opt(2026, 10, 16).expect("date");
        // G2 M10: a pass names the rules not judged; all eight not judged is no pass.
        let partial = first_filter(&JunkVerdict::Pass {
            session,
            unjudged: vec!["JUNK_J3_UNJUDGED{cause=WINDOW_SHORT}".to_owned()],
            recorded: Vec::new(),
        })
        .expect("a pass");
        assert_eq!(
            (partial.code(), partial.reason().as_deref()),
            ("PASS", Some("LISTS_FIRST_FILTER_PARTIAL{unjudged=1}"))
        );
        let blind = first_filter(&JunkVerdict::Pass {
            session,
            unjudged: (1..=8)
                .map(|n| format!("JUNK_J{n}_UNJUDGED{{cause=SOURCE_NOT_ACTIVE}}"))
                .collect(),
            recorded: Vec::new(),
        })
        .expect("listed");
        assert_eq!(
            (blind.code(), blind.reason().as_deref()),
            (
                "UNJUDGED",
                Some("LISTS_FIRST_FILTER_UNJUDGED{why=ALL_RULES_UNJUDGED}")
            )
        );
        let stale = first_filter(&JunkVerdict::Unjudged {
            reason: "JUNK_RUN_STALE{session=2026-10-14}".to_owned(),
        });
        assert_eq!(
            stale,
            Ok(FirstFilter::Unjudged(
                "LISTS_FIRST_FILTER_UNJUDGED{why=JUNK_RUN_STALE}".to_owned()
            ))
        );
        let failed = first_filter(&JunkVerdict::Junk {
            code: "JUNK_DILUTION_REPEAT",
            detail: "J3".to_owned(),
        })
        .expect_err("off the lists");
        assert_eq!(
            failed,
            "LISTS_FIRST_FILTER_FAILED{rule=JUNK_DILUTION_REPEAT}"
        );

        let mut watched = member("c-1", List::Watch, ENTRY_WATCH);
        watched.first_filter = stale.expect("unjudged");
        let mut partly = member("c-3", List::Watch, ENTRY_WATCH);
        partly.first_filter = partial;
        let first = ListsPass {
            members: vec![watched, member("c-2", List::Watch, ENTRY_WATCH), partly],
            off: BTreeMap::new(),
        };
        let (docs, _, shown) = publish_step(&BTreeMap::new(), &first, 1_000);
        assert_eq!(
            (
                docs[0].first_filter.as_str(),
                docs[0].first_filter_reason.as_deref()
            ),
            (
                "UNJUDGED",
                Some("LISTS_FIRST_FILTER_UNJUDGED{why=JUNK_RUN_STALE}")
            )
        );
        assert_eq!(
            (
                docs[1].first_filter.as_str(),
                docs[1].first_filter_reason.as_deref()
            ),
            ("PASS", None)
        );
        assert_eq!(
            (
                docs[2].first_filter.as_str(),
                docs[2].first_filter_reason.as_deref()
            ),
            ("PASS", Some("LISTS_FIRST_FILTER_PARTIAL{unjudged=1}"))
        );
        for doc in &docs {
            doc.validate().expect("the row validates");
        }
        let second = ListsPass {
            members: vec![
                member("c-1", List::Watch, ENTRY_WATCH),
                member("c-3", List::Watch, ENTRY_WATCH),
            ],
            off: BTreeMap::from([(
                "c-2".to_owned(),
                Off {
                    instrument_id: "KRX:005930".to_owned(),
                    market: "KR".to_owned(),
                    reason: failed.clone(),
                },
            )]),
        };
        let (docs, events, _) = publish_step(&shown, &second, 2_000);
        assert_eq!(docs.len(), 2);
        assert_eq!(
            kinds(&events),
            [(
                "c-2".to_owned(),
                "DROPPED".to_owned(),
                "WATCH>NONE".to_owned(),
                failed
            )]
        );
    }
}
