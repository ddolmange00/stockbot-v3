//! The day's records the runner states (FIX-1025 B6, 정민님 2026-10-25 "A,B등급 후보 저장해서
//! 검색식·가중·점수·시나리오 알 수 있게만"; runtime generation 29,
//! `stock-domain/migrations/day_records.sql`): of every session, each candidate its card grades A
//! or B — its setup, score `C`, story `S`, playbook `P`, story weight `w`, the card's rows and its
//! scenario (`candidate_day`) —, the grade such a name later falls to (`last_grade`), and the
//! names graded C or D, one list a grade (`candidate_day_names`).
//!
//! **Where the rows come from.** The candidate previews the grade floor and the lists already
//! compute (`Runner::refresh_list_previews`: `plan::preview_card`, on the instrument's latest view,
//! again only when the scenario's revision, the last `D1` bar or the story's session moved) — the
//! same card, never a second scorer. A row is stated where the card says something the file does
//! not hold: a new A/B name, or one whose grade, setup or scenario moved (a score that moved within
//! its grade keeps the morning's row, as the store does — `day_records::write_candidate_day`); a
//! fall to C or D of a name held A/B; a C/D name new to its grade's list. The lists only grow over
//! a session: a name once graded C is a C name of that session.
//!
//! **Where they go.** Into the tick's own commit (`TickCommit::day`), written in its transaction.
//! What a commit refused is stated again at the next one.
//!
//! **A restart.** The book starts from the rows the file holds for each market's latest session
//! (`RunnerState::day_candidates`, `day_names`), so a restarted runner, grading the same cards
//! again, states nothing the file already says.
//!
//! **The gate's verdicts and the runner's alert instants (FIX-1025 E9, E10).** The gate preview's
//! verdict of an A/B candidate goes on its row (`candidate_day.gate_*`) when its codes move
//! ([`DayBook::note_gate`]; a candidate with no row has no document, and its verdict waits for
//! one). A name the §2 gate left out is its own row, once per code ([`DayBook::note_gate_name`]);
//! the junk census of a session is its one row, stated when it moved ([`DayBook::note_census`]).
//! These are display: they ride the next commit the runner makes for another reason and never ask
//! for one ([`DayBook::is_pending`]) — a tick that decided nothing still commits nothing. An arm
//! and a scenario revision are the tick's own (they go with the scan's moves, never carried past a
//! refused commit — `Runner::scan_outputs`).
//!
//! Nothing here decides, and no decision reads it.

use std::collections::{BTreeMap, BTreeSet};

use stock_domain::market::MarketId;
use stock_domain::sqlite::day_records::{
    AlertEvent, CANDIDATE_DAY_GRADES, CANDIDATE_NAME_GRADES, CandidateDay, CandidateGate,
    CandidateNames, GateName, StoredCandidateDay,
};
use stock_strategy::lifecycle::CandidateRecord;
use stock_strategy::playbook::score::{IndicatorReading, IndicatorStatus, ScoreCard};

use crate::execution::{CandidateDrop, DayRecords};

/// `(session, market, symbol, strategy)`: one `candidate_day` slot.
type Slot = (String, String, String, String);

/// `(session, market, symbol, kind)`: one `candidate_day_gate` slot.
type NameSlot = (String, String, String, String);

/// What the file holds of an A/B slot, as far as a rewrite is concerned.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Held {
    grade: String,
    setup: String,
    scenario_json: Option<String>,
    last_grade: Option<String>,
}

/// What one graded card says of the day's records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum DayNote {
    /// An A/B card: its row.
    Row(CandidateDay),
    /// A C/D card.
    Low {
        session: String,
        market: String,
        symbol: String,
        strategy: String,
        grade: String,
    },
}

/// The day's records as the file holds them, and what the next commit states (module doc).
#[derive(Clone, Debug, Default)]
pub(super) struct DayBook {
    held: BTreeMap<Slot, Held>,
    names: BTreeMap<(String, String, String), BTreeSet<String>>,
    /// The `(session, market, grade)` lists a name joined since the last commit.
    moved_names: BTreeSet<(String, String, String)>,
    pending: DayRecords,
    /// The gate verdict codes the file holds of each A/B slot.
    gates: BTreeMap<Slot, String>,
    /// The verdicts noted since the last commit that moved, by slot (module doc).
    moved_gates: BTreeMap<Slot, CandidateGate>,
    /// The code each name verdict holds.
    gate_names: BTreeMap<NameSlot, String>,
    /// The name verdicts noted since the last commit that are new or moved, by slot.
    moved_gate_names: BTreeMap<NameSlot, GateName>,
    /// The junk census that moved since the last commit, the latest by subject.
    census: BTreeMap<String, AlertEvent>,
}

impl DayBook {
    /// The book of the rows the file holds (module doc, "A restart").
    pub(super) fn from_rows(candidates: &[StoredCandidateDay], names: &[CandidateNames]) -> Self {
        let mut book = DayBook::default();
        for stored in candidates {
            let row = &stored.row;
            book.held.insert(
                (
                    row.session.clone(),
                    row.market.clone(),
                    row.symbol.clone(),
                    row.strategy.clone(),
                ),
                Held {
                    grade: row.grade.clone(),
                    setup: row.setup.clone(),
                    scenario_json: row.scenario_json.clone(),
                    last_grade: stored.last_grade.clone(),
                },
            );
            if let Some(gate) = &stored.gate {
                book.gates.insert(
                    (
                        row.session.clone(),
                        row.market.clone(),
                        row.symbol.clone(),
                        row.strategy.clone(),
                    ),
                    gate.codes.clone(),
                );
            }
        }
        for list in names {
            book.names
                .entry((
                    list.session.clone(),
                    list.market.clone(),
                    list.grade.clone(),
                ))
                .or_default()
                .extend(list.symbols.iter().cloned());
        }
        book
    }

    /// Takes what one graded card says (module doc, "Where the rows come from").
    pub(super) fn note(&mut self, note: DayNote) {
        match note {
            DayNote::Row(row) => {
                let slot = (
                    row.session.clone(),
                    row.market.clone(),
                    row.symbol.clone(),
                    row.strategy.clone(),
                );
                let held = Held {
                    grade: row.grade.clone(),
                    setup: row.setup.clone(),
                    scenario_json: row.scenario_json.clone(),
                    last_grade: None,
                };
                if self.held.get(&slot) == Some(&held) {
                    return;
                }
                self.held.insert(slot.clone(), held);
                self.pending.dropped.retain(|drop| {
                    (&drop.session, &drop.market, &drop.symbol, &drop.strategy)
                        != (&slot.0, &slot.1, &slot.2, &slot.3)
                });
                self.pending.candidates.retain(|stated| {
                    (
                        &stated.session,
                        &stated.market,
                        &stated.symbol,
                        &stated.strategy,
                    ) != (&slot.0, &slot.1, &slot.2, &slot.3)
                });
                self.pending.candidates.push(row);
            }
            DayNote::Low {
                session,
                market,
                symbol,
                strategy,
                grade,
            } => {
                let slot = (session.clone(), market.clone(), symbol.clone(), strategy);
                if let Some(held) = self.held.get_mut(&slot)
                    && held.last_grade.as_deref() != Some(grade.as_str())
                {
                    held.last_grade = Some(grade.clone());
                    self.pending.dropped.retain(|drop| {
                        (&drop.session, &drop.market, &drop.symbol, &drop.strategy)
                            != (&slot.0, &slot.1, &slot.2, &slot.3)
                    });
                    self.pending.dropped.push(CandidateDrop {
                        session: slot.0.clone(),
                        market: slot.1.clone(),
                        symbol: slot.2.clone(),
                        strategy: slot.3.clone(),
                        grade: grade.clone(),
                    });
                }
                let list = (session, market, grade);
                if self.names.entry(list.clone()).or_default().insert(symbol) {
                    self.moved_names.insert(list);
                }
            }
        }
    }

    /// The gate preview's verdict of an A/B slot's candidate (module doc): stated when its codes
    /// differ from the file's; a slot the book holds no row of states nothing.
    pub(super) fn note_gate(&mut self, gate: CandidateGate) {
        let slot = (
            gate.session.clone(),
            gate.market.clone(),
            gate.symbol.clone(),
            gate.strategy.clone(),
        );
        if !self.held.contains_key(&slot) {
            return;
        }
        if self.gates.get(&slot) == Some(&gate.gate.codes) {
            self.moved_gates.remove(&slot);
            return;
        }
        self.moved_gates.insert(slot, gate);
    }

    /// A §2 gate verdict on a name that is no candidate: stated the first time its slot is seen and
    /// when its code moves.
    pub(super) fn note_gate_name(&mut self, name: GateName) {
        let slot = (
            name.session.clone(),
            name.market.clone(),
            name.symbol.clone(),
            name.kind.clone(),
        );
        if self.gate_names.get(&slot) == Some(&name.code) {
            return;
        }
        self.gate_names.insert(slot.clone(), name.code.clone());
        self.moved_gate_names.insert(slot, name);
    }

    /// A session's junk census that moved: its one row, the latest state.
    pub(super) fn note_census(&mut self, census: AlertEvent) {
        self.census.insert(census.subject.clone(), census);
    }

    /// Whether the next commit states a record of its own (the gate's verdicts and the census do
    /// not ask for a commit — module doc).
    pub(super) fn is_pending(&self) -> bool {
        !self.pending.is_empty() || !self.moved_names.is_empty()
    }

    /// What the next commit states: the rows noted since the last commit, every list a name
    /// joined, whole, and the gate verdicts that moved.
    pub(super) fn pending(&self) -> DayRecords {
        let mut records = self.pending.clone();
        records.gates = self.moved_gates.values().cloned().collect();
        records.gate_names = self.moved_gate_names.values().cloned().collect();
        records.alerts = self.census.values().cloned().collect();
        for list in &self.moved_names {
            if let Some(symbols) = self.names.get(list) {
                records.names.push(CandidateNames {
                    session: list.0.clone(),
                    market: list.1.clone(),
                    grade: list.2.clone(),
                    symbols: symbols.iter().cloned().collect(),
                });
            }
        }
        records
    }

    /// The commit that stated [`DayBook::pending`] went in.
    pub(super) fn committed(&mut self) {
        self.pending = DayRecords::default();
        self.moved_names.clear();
        self.moved_gate_names.clear();
        self.census.clear();
        for (slot, gate) in std::mem::take(&mut self.moved_gates) {
            self.gates.insert(slot, gate.gate.codes);
        }
    }
}

/// What `card`, graded for `record` on `market`'s `session` (`YYYY-MM-DD`), says of the day's
/// records: its A/B row, or its C/D grade. `None` for a card that read no row at all (no `C`):
/// there is no score to keep, and its D is the want of data, not a grade.
pub(super) fn note_of(
    session: &str,
    market: MarketId,
    record: &CandidateRecord,
    card: &ScoreCard,
) -> Option<DayNote> {
    let score_ppm = card.score_ppm?;
    let id = record.id();
    let symbol = id.instrument_id().to_owned();
    let strategy = format!("{}@{}", id.strategy_id(), id.strategy_version());
    let grade = card.grade.code();
    if CANDIDATE_NAME_GRADES.contains(&grade) {
        return Some(DayNote::Low {
            session: session.to_owned(),
            market: market.code().to_owned(),
            symbol,
            strategy,
            grade: grade.to_owned(),
        });
    }
    if !CANDIDATE_DAY_GRADES.contains(&grade) {
        return None;
    }
    let story = card.story.as_ref();
    let mut rows: Vec<serde_json::Value> = card
        .per_indicator
        .iter()
        .map(|reading| indicator(reading, "P"))
        .collect();
    if let Some(story) = story {
        rows.extend(story.per_item.iter().map(|reading| indicator(reading, "S")));
    }
    Some(DayNote::Row(CandidateDay {
        session: session.to_owned(),
        market: market.code().to_owned(),
        symbol,
        strategy,
        setup: card.playbook.code().to_owned(),
        grade: grade.to_owned(),
        score_ppm,
        s_ppm: story.and_then(|story| story.score_ppm),
        p_ppm: card.playbook_score_ppm,
        w_ppm: story.map(|story| story.w_ppm),
        indicators_json: serde_json::Value::Array(rows).to_string(),
        scenario_json: record
            .scenario()
            .and_then(|scenario| serde_json::to_string(scenario).ok()),
    }))
}

/// One card row: the card it belongs to (`P` the playbook's, `S` the story's), its indicator
/// and measure, `f` in ppm (null when not known), its weight in ppm and why it counts or not.
fn indicator(reading: &IndicatorReading, card: &str) -> serde_json::Value {
    let (status, code) = match reading.status {
        IndicatorStatus::Known => ("KNOWN", None),
        IndicatorStatus::Unknown => ("UNKNOWN", None),
        IndicatorStatus::NotSupplied => ("NOT_SUPPLIED", None),
        IndicatorStatus::NonFinite => ("NON_FINITE", None),
        IndicatorStatus::Duplicate => ("DUPLICATE", None),
        IndicatorStatus::Stated(code) => ("STATED", Some(code)),
        IndicatorStatus::CountedInStory(item) => ("COUNTED_IN_STORY", Some(item)),
    };
    let mut row = serde_json::json!({
        "card": card,
        "group": reading.group,
        "id": reading.id,
        "f_ppm": reading.f_ppm,
        "weight_ppm": reading.weight_ppm,
        "status": status,
    });
    if let (Some(code), Some(object)) = (code, row.as_object_mut()) {
        object.insert("code".to_owned(), serde_json::Value::from(code));
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(grade: &str, scenario: Option<&str>) -> CandidateDay {
        CandidateDay {
            session: "2026-10-26".to_owned(),
            market: "KR".to_owned(),
            symbol: "KRX:005930".to_owned(),
            strategy: "S04_SWING_BREAKOUT@1.5.0".to_owned(),
            setup: "PB-BRK".to_owned(),
            grade: grade.to_owned(),
            score_ppm: 700_000,
            s_ppm: None,
            p_ppm: Some(700_000),
            w_ppm: None,
            indicators_json: "[]".to_owned(),
            scenario_json: scenario.map(str::to_owned),
        }
    }

    fn low(symbol: &str, grade: &str) -> DayNote {
        DayNote::Low {
            session: "2026-10-26".to_owned(),
            market: "KR".to_owned(),
            symbol: symbol.to_owned(),
            strategy: "S04_SWING_BREAKOUT@1.5.0".to_owned(),
            grade: grade.to_owned(),
        }
    }

    /// A new A/B row is stated once; the same card again states nothing; a moved scenario is a
    /// rewrite; a fall to C is a drop and a C name; a commit clears what it stated.
    #[test]
    fn a_row_is_stated_where_the_card_moves_and_once() {
        let mut book = DayBook::default();
        book.note(DayNote::Row(row("A", None)));
        assert_eq!(book.pending().candidates, [row("A", None)]);
        book.committed();
        book.note(DayNote::Row(row("A", None)));
        assert!(!book.is_pending(), "the same card states nothing");
        book.note(DayNote::Row(row("A", Some("{}"))));
        assert_eq!(book.pending().candidates, [row("A", Some("{}"))]);
        book.committed();
        book.note(low("KRX:005930", "C"));
        let stated = book.pending();
        assert!(stated.candidates.is_empty());
        assert_eq!(stated.dropped.len(), 1);
        assert_eq!(stated.dropped[0].grade, "C");
        assert_eq!(stated.names.len(), 1);
        assert_eq!(stated.names[0].symbols, ["KRX:005930"]);
        book.committed();
        book.note(low("KRX:005930", "C"));
        assert!(!book.is_pending(), "the same fall states nothing");
        // A C name that was never A/B joins the list, whole.
        book.note(low("KRX:000660", "C"));
        let stated = book.pending();
        assert!(stated.dropped.is_empty());
        assert_eq!(stated.names[0].symbols, ["KRX:000660", "KRX:005930"]);
    }

    /// A book started from the file's rows states nothing for the same cards (a restart).
    #[test]
    fn a_book_of_the_stored_rows_states_nothing_again() {
        let stored = StoredCandidateDay {
            row: row("B", Some("{}")),
            first_seen_ns: 1,
            updated_ns: 1,
            last_grade: None,
            downgraded_ns: None,
            gate: None,
        };
        let names = CandidateNames {
            session: "2026-10-26".to_owned(),
            market: "KR".to_owned(),
            grade: "D".to_owned(),
            symbols: vec!["KRX:000660".to_owned()],
        };
        let mut book = DayBook::from_rows(&[stored], &[names]);
        book.note(DayNote::Row(row("B", Some("{}"))));
        book.note(low("KRX:000660", "D"));
        assert!(!book.is_pending());
        book.note(DayNote::Row(row("A", Some("{}"))));
        assert_eq!(book.pending().candidates, [row("A", Some("{}"))]);
    }

    fn gate(symbol: &str, codes: &str, at_ns: i64) -> CandidateGate {
        CandidateGate {
            session: "2026-10-26".to_owned(),
            market: "KR".to_owned(),
            symbol: symbol.to_owned(),
            strategy: "S04_SWING_BREAKOUT@1.5.0".to_owned(),
            gate: stock_domain::sqlite::day_records::GateVerdict {
                verdict: "REFUSED".to_owned(),
                codes: codes.to_owned(),
                detail_json: format!(r#"{{"at": {at_ns}}}"#),
                at_ns,
            },
        }
    }

    /// FIX-1025 E9: a gate verdict is stated once per change of its codes — the same codes again,
    /// at a later instant with other numbers, states nothing; a verdict that moved and came back
    /// before a commit states nothing; a candidate with no A/B row has no document; a verdict
    /// never asks for a commit of its own, and a restarted book holds the file's codes.
    #[test]
    fn a_gate_verdict_is_stated_once_per_change_and_only_on_a_row() {
        let mut book = DayBook::default();
        book.note(DayNote::Row(row("A", None)));
        book.committed();
        book.note_gate(gate("KRX:005930", "GATE_3;SAFETY_DENY", 10));
        book.note_gate(gate("KRX:000660", "PASS", 10));
        assert!(!book.is_pending(), "a verdict rides another commit");
        assert_eq!(
            book.pending().gates,
            [gate("KRX:005930", "GATE_3;SAFETY_DENY", 10)],
            "no row, no document"
        );
        book.committed();
        book.note_gate(gate("KRX:005930", "GATE_3;SAFETY_DENY", 25));
        assert!(
            book.pending().gates.is_empty(),
            "the same codes state nothing"
        );
        book.note_gate(gate("KRX:005930", "PASS", 40));
        book.note_gate(gate("KRX:005930", "GATE_3;SAFETY_DENY", 55));
        assert!(
            book.pending().gates.is_empty(),
            "moved and back before a commit"
        );
        book.note_gate(gate("KRX:005930", "PASS", 70));
        assert_eq!(book.pending().gates, [gate("KRX:005930", "PASS", 70)]);

        let stored = StoredCandidateDay {
            row: row("A", None),
            first_seen_ns: 1,
            updated_ns: 1,
            last_grade: None,
            downgraded_ns: None,
            gate: Some(gate("KRX:005930", "PASS", 70).gate),
        };
        let mut restarted = DayBook::from_rows(&[stored], &[]);
        restarted.note_gate(gate("KRX:005930", "PASS", 90));
        assert!(restarted.pending().is_empty(), "the file already says it");
    }

    /// FIX-1025 E9 · E10: a name the gate left out is stated once per code; a census is its
    /// session's one pending row, the latest.
    #[test]
    fn a_name_verdict_once_per_code_and_a_census_its_latest() {
        let name = |code: &str, at_ns: i64| GateName {
            session: "2026-10-26".to_owned(),
            market: "KR".to_owned(),
            symbol: "KRX:000157".to_owned(),
            kind: "UNIVERSE_EXCLUDED".to_owned(),
            code: code.to_owned(),
            detail: None,
            strategy: Some("S04_SWING_BREAKOUT".to_owned()),
            at_ns,
        };
        let census = |judged: u32, at_ns: i64| AlertEvent {
            market: "KR".to_owned(),
            kind: "JUNK_HEALTH".to_owned(),
            subject: "KR:2026-10-26".to_owned(),
            symbol: None,
            session: "2026-10-26".to_owned(),
            at_ns,
            code: "OK".to_owned(),
            detail_json: format!(r#"{{"judged": {judged}}}"#),
        };
        let mut book = DayBook::default();
        book.note_gate_name(name("BELOW_LIQUIDITY", 1));
        book.note_gate_name(name("BELOW_LIQUIDITY", 2));
        book.note_census(census(3, 1));
        book.note_census(census(4, 2));
        assert!(!book.is_pending(), "display rides another commit");
        let stated = book.pending();
        assert_eq!(stated.gate_names, [name("BELOW_LIQUIDITY", 1)]);
        assert_eq!(stated.alerts, [census(4, 2)]);
        book.committed();
        book.note_gate_name(name("BELOW_LIQUIDITY", 3));
        assert!(book.pending().is_empty(), "the same code states nothing");
        book.note_gate_name(name("DESIGNATED", 4));
        assert_eq!(book.pending().gate_names, [name("DESIGNATED", 4)]);
    }
}
