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
//!
//! Nothing here decides. The display pass
//! ([`super::valuation::DisplayPublisher`]) asks for a pass every
//! [`RUNNER_FACTS_INTERVAL_NS`] and publishes what changed; the decision side
//! never reads the rows back (`tests/runner.rs`
//! `the_runner_facts_change_no_decision`).

use stock_data::sector_rs::SectorRsParams;
use stock_domain::market::MarketId;
use stock_strategy::runner_facts::{
    RUNNER_SECTOR_RS_SCHEMA, RUNNER_STRUCTURE_ZONE_SCHEMA, RunnerSectorRsDoc, RunnerZoneDoc,
    SectionParams, SectionStatus, SectorMemberRow, SectorRow, ZONES_CAPABILITY, ZoneBand,
    member_rows,
};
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
    /// The instruments whose truth could not be viewed, and why.
    pub refusals: Vec<String>,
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
