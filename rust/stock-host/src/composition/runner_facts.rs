//! The runner's display facts (`runtime.sqlite` generation 17,
//! `stock-domain/migrations/runner_facts.sql`, documents
//! `stock_strategy::runner_facts`): facts of its own that the desk would
//! otherwise re-derive or label "not the runner's" (the desk-vs-runner audit,
//! 2026-10-04 §A).
//!
//! * **The sector cross-section** of each market — the one the §3-3 grade
//!   reads, as the grade book holds it
//!   ([`GradeBook::sector_snapshot`](super::derive_grade::GradeBook::sector_snapshot):
//!   the basis session is the market benchmark's latest knowable completed
//!   daily bar, `BENCHMARK_SESSION`; without one, the latest section the book
//!   holds, `GRADE_LAST_HELD`), with the instant the book computed it, each
//!   ranked sector as the grade reads it and each member's sector or why it
//!   was left out ([`section_publication`]).
//! * **The zones** — each attributed instrument's latest `STRUCTURE.ZONES`
//!   fact in common truth, the one the scan reads, with its own clocks
//!   ([`zone_doc`]).
//! * **The session floors** — the X-1 floor the runner set for a session
//!   (`regular_sessions.rs`, `STRATEGY.md` §5-1): KR one per session, US one
//!   per instrument and session, exactly as the session's inputs carry it,
//!   held when the inputs are set ([`hold_floor`]) and published for each
//!   market's newest session — the one in progress, or between sessions the
//!   last ([`floor_docs`]).
//!
//! Nothing here decides. The display pass
//! ([`super::valuation::DisplayPublisher`]) asks for a pass every
//! [`RUNNER_FACTS_INTERVAL_NS`] and publishes what changed; the decision side
//! never reads the rows back (`tests/runner.rs`
//! `the_runner_facts_change_no_decision`).

use std::collections::BTreeMap;

use chrono::NaiveDate;
use stock_data::sector_rs::SectorRsParams;
use stock_domain::market::MarketId;
use stock_strategy::runner_facts::{
    RUNNER_SECTOR_RS_SCHEMA, RUNNER_STRUCTURE_ZONE_SCHEMA, RunnerSectorRsDoc,
    RunnerSessionFloorDoc, RunnerZoneDoc, SectionParams, SectionStatus, SectorMemberRow, SectorRow,
    ZONES_CAPABILITY, ZoneBand, member_rows,
};
use stock_strategy::x1_floor::X1Floor;
use stock_stream::facts::NormalizedFact;

use super::derive::{ZONE_ANCHOR, ZONE_HI, ZONE_LO, ZONE_ROLE};
use super::derive_grade::{SECTOR_RS_HORIZON, SectorSnapshot};

/// How often the display pass asks for the runner's facts.
pub const RUNNER_FACTS_INTERVAL_NS: i64 = 60 * 1_000_000_000;

/// One market's section as it is published: the document and, of a BUILT
/// section, its member rows.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionPublication {
    /// The `runner_sector_rs.v1` document.
    pub doc: RunnerSectorRsDoc,
    /// Its `runner_sector_member` rows (none for a NO_MAP section).
    pub members: Vec<SectorMemberRow>,
}

impl SectionPublication {
    /// What tells one publication of the market's section from the next: its
    /// session, its computation instant and its status.
    pub fn identity(&self) -> (i64, i64, SectionStatus) {
        (self.doc.as_of_ns, self.doc.computed_at_ns, self.doc.status)
    }
}

/// What one pass found.
#[derive(Clone, Debug, Default)]
pub struct RunnerFactsPass {
    /// Each market's section.
    pub sections: Vec<SectionPublication>,
    /// Each attributed instrument's latest zone fact.
    pub zones: Vec<RunnerZoneDoc>,
    /// Each attributed instrument's latest confluence fact with its bands (generation 23, SB-55).
    pub confluences: Vec<stock_strategy::runner_facts::RunnerConfluenceDoc>,
    /// Each market's newest session floors.
    pub floors: Vec<RunnerSessionFloorDoc>,
    /// The instruments whose truth could not be viewed, and the floors that
    /// would not validate, and why.
    pub refusals: Vec<String>,
}

/// An X-1 floor as the runner set it for a session, held for the display
/// pass from the moment the session's inputs are set
/// (`runner.rs` `ensure_session_inputs`) — no decision reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldFloor {
    /// The market.
    pub market: MarketId,
    /// The floor the session's inputs carry.
    pub floor: X1Floor,
    /// KR: the month anchor the cross-sections end at.
    pub anchor: Option<NaiveDate>,
    /// What it is knowable at: the session's regular open.
    pub as_of_ns: i64,
    /// The decision instant of the view that set the session's inputs.
    pub computed_at_ns: i64,
}

/// The held floors by `(market code, session, instrument)` — KR's instrument
/// `None`, one floor for the session.
pub type HeldFloors = BTreeMap<(&'static str, NaiveDate, Option<String>), HeldFloor>;

/// Holds `floor` for its market's `session` (of `instrument` for US) unless
/// one is held already — the first setting is the one the session measures
/// against — and keeps only the market's newest session.
pub fn hold_floor(
    held: &mut HeldFloors,
    session: NaiveDate,
    instrument: Option<&str>,
    floor: HeldFloor,
) {
    let code = floor.market.code();
    held.entry((code, session, instrument.map(str::to_owned)))
        .or_insert(floor);
    if let Some(newest) = held
        .keys()
        .filter(|(market, _, _)| *market == code)
        .map(|(_, session, _)| *session)
        .max()
    {
        held.retain(|(market, session, _), _| *market != code || *session >= newest);
    }
}

/// Each held floor's `runner_session_floor.v1` document, published at
/// `published_at_ns`; one that does not validate goes to `refusals`, not to a
/// row.
pub fn floor_docs(
    held: &HeldFloors,
    published_at_ns: i64,
    refusals: &mut Vec<String>,
) -> Vec<RunnerSessionFloorDoc> {
    let mut docs = Vec::with_capacity(held.len());
    for ((_, session, instrument), floor) in held {
        let doc = RunnerSessionFloorDoc {
            published_at_ns,
            ..RunnerSessionFloorDoc::of(
                floor.market,
                *session,
                instrument.as_deref(),
                &floor.floor,
                floor.anchor,
                floor.as_of_ns,
                floor.computed_at_ns,
            )
        };
        match doc.validate() {
            Ok(()) => docs.push(doc),
            Err(why) => refusals.push(format!(
                "runner_facts.floors: {} {session} {}: {why}",
                floor.market.code(),
                instrument.as_deref().unwrap_or("-")
            )),
        }
    }
    docs
}

/// What tells one floor from the next: its market, session, instrument and
/// the instant the runner set it (a restart sets the same floor again, at a
/// new instant, and publishes it).
pub type FloorIdentity = (String, NaiveDate, Option<String>, i64);

/// The [`FloorIdentity`] of `doc`.
pub fn floor_identity(doc: &RunnerSessionFloorDoc) -> FloorIdentity {
    (
        doc.market.clone(),
        doc.session,
        doc.instrument_id.clone(),
        doc.computed_at_ns,
    )
}

/// What tells one confluence fact from the next: the instrument, the fact's event time,
/// revision, availability and the quality it was judged by.
pub type ConfluenceIdentity = (String, i64, u32, i64, String);

/// The [`ConfluenceIdentity`] of `doc`.
pub fn confluence_identity(
    doc: &stock_strategy::runner_facts::RunnerConfluenceDoc,
) -> ConfluenceIdentity {
    (
        doc.instrument_id.clone(),
        doc.occurred_at_ns,
        doc.revision,
        doc.available_at_ns,
        doc.quality.clone(),
    )
}

/// What tells one zone fact from the next: the instrument, the fact's event
/// time, revision and availability.
pub fn zone_identity(doc: &RunnerZoneDoc) -> (String, i64, u32, i64) {
    (
        doc.instrument_id.clone(),
        doc.occurred_at_ns,
        doc.revision,
        doc.available_at_ns,
    )
}

/// `market`'s section document and member rows from the grade book's
/// `snapshot`, published at `published_at_ns`. Each ranked row carries the
/// percentile the grade derives ([`SectorRow::of`]).
pub fn section_publication(
    market: MarketId,
    snapshot: &SectorSnapshot,
    published_at_ns: i64,
) -> SectionPublication {
    let us = matches!(market, MarketId::Us);
    let base = RunnerSectorRsDoc {
        schema: RUNNER_SECTOR_RS_SCHEMA.to_owned(),
        market: market.code().to_owned(),
        status: SectionStatus::NoMap,
        basis: snapshot.basis,
        why: None,
        as_of_ns: snapshot.as_of_ns,
        computed_at_ns: snapshot.computed_at_ns,
        published_at_ns,
        params: SectionParams::of(SectorRsParams::default(), SECTOR_RS_HORIZON),
        universe: snapshot.universe,
        with_bar: snapshot.with_bar,
        members: 0,
        left_out: 0,
        sectors: Vec::new(),
    };
    match &snapshot.sectors {
        Ok(rows) => {
            let members = rows.members.len();
            SectionPublication {
                doc: RunnerSectorRsDoc {
                    status: SectionStatus::Built,
                    members,
                    left_out: rows.left_out.len(),
                    sectors: rows
                        .signals
                        .iter()
                        .map(|signal| SectorRow::of(signal, members, us))
                        .collect(),
                    ..base
                },
                members: member_rows(&rows.members, &rows.left_out),
            }
        }
        Err(why) => SectionPublication {
            doc: RunnerSectorRsDoc {
                why: Some((*why).to_owned()),
                ..base
            },
            members: Vec::new(),
        },
    }
}

/// The `runner_structure_confluence.v1` document of a `STRUCTURE.CONFLUENCE` fact (generation 23,
/// SB-55), published at `published_at_ns`: the bands the runner's factory reads from it
/// (`discovery::confluence_bands_of`, the same reading) and `quality`, the capability's state the
/// runner judged it by (its discovery reads a `HEALTHY` one only); and the zone a person's
/// playbook would run on (§9-3 X3, `human::band_of_fact`, the runner's own rule).
pub fn confluence_doc(
    fact: &NormalizedFact,
    quality: stock_domain::quality::Quality,
    published_at_ns: i64,
) -> stock_strategy::runner_facts::RunnerConfluenceDoc {
    use stock_strategy::runner_facts::{
        CONFLUENCE_CAPABILITY, ConfluenceBand, RUNNER_STRUCTURE_CONFLUENCE_SCHEMA,
        RunnerConfluenceDoc,
    };
    let mut faults = Vec::new();
    let bands = super::discovery::confluence_bands_of(fact, &fact.instrument, &mut faults)
        .into_iter()
        .map(|band| ConfluenceBand {
            k: band.k,
            lo: band.lo,
            hi: band.hi,
            strength: band.strength,
            evidence_n: band.evidence_n,
            state: band.state.code().to_owned(),
            tfs: band.tfs,
        })
        .collect();
    RunnerConfluenceDoc {
        schema: RUNNER_STRUCTURE_CONFLUENCE_SCHEMA.to_owned(),
        capability: CONFLUENCE_CAPABILITY.to_owned(),
        instrument_id: fact.instrument.clone(),
        market: fact.market.code().to_owned(),
        route: fact.route.clone(),
        provider: fact.provider.as_str().to_owned(),
        occurred_at_ns: fact.occurred_at_ns,
        available_at_ns: fact.available_at_ns,
        ingested_at_ns: fact.ingested_at_ns,
        revision: fact.revision,
        quality: quality.code().to_owned(),
        anchor: fact.values.get(super::derive::CONF_ANCHOR).copied(),
        bands,
        unreadable: faults.into_iter().map(|fault| fault.detail).collect(),
        published_at_ns,
        playbook_zone: super::human::band_of_fact(fact)
            .as_ref()
            .map(super::human::playbook_zone),
    }
}

/// The `runner_structure_zone.v1` document of a `STRUCTURE.ZONES` fact,
/// published at `published_at_ns`: what the fact states of the anchor, and
/// the band (with its role when stated) when a support zone lies below it.
/// `None` for a fact that states neither.
pub fn zone_doc(fact: &NormalizedFact, published_at_ns: i64) -> Option<RunnerZoneDoc> {
    let anchor = fact.values.get(ZONE_ANCHOR).copied();
    let zone = match (fact.values.get(ZONE_LO), fact.values.get(ZONE_HI)) {
        (Some(lo), Some(hi)) => Some(ZoneBand {
            lo: *lo,
            hi: *hi,
            role: fact.codes.get(ZONE_ROLE).cloned(),
        }),
        _ => None,
    };
    if anchor.is_none() && zone.is_none() {
        return None;
    }
    Some(RunnerZoneDoc {
        schema: RUNNER_STRUCTURE_ZONE_SCHEMA.to_owned(),
        capability: ZONES_CAPABILITY.to_owned(),
        instrument_id: fact.instrument.clone(),
        market: fact.market.code().to_owned(),
        route: fact.route.clone(),
        provider: fact.provider.as_str().to_owned(),
        occurred_at_ns: fact.occurred_at_ns,
        available_at_ns: fact.available_at_ns,
        ingested_at_ns: fact.ingested_at_ns,
        revision: fact.revision,
        quality: fact.quality.code().to_owned(),
        anchor,
        zone,
        published_at_ns,
    })
}
