//! What the Shadow runner publishes for a reader beside its decisions — facts
//! of its own that the desk would otherwise have to re-derive, or label "not
//! the runner's" (the desk-vs-runner audit, 2026-10-04 §A; `ARCHITECTURE.md`
//! §8 "러너 표시 사실"):
//!
//! * [`RunnerSectorRsDoc`] — the sector cross-section the §3-3 grade reads
//!   (`stock-host` `composition/derive_grade.rs`), exactly as the grade book
//!   holds it for its basis session: the session, the instant the book
//!   computed it, its sizes, and every ranked sector as the grade reads it
//!   ([`sector_reading_of`] — [`RunnerSectorRsDoc::reading`] gives back the
//!   very [`SectorReading`] a grade of that session carries). Beside it, one
//!   [`SectorMemberRow`] per instrument of the section: the sector the runner
//!   matched it to, or why the section left it out.
//! * [`RunnerZoneDoc`] — an instrument's latest `STRUCTURE.ZONES` fact as the
//!   runner holds it in common truth: the anchor (the close the zone was
//!   selected below) and the nearest support zone strictly below it — the
//!   derived producer (`composition/derive.rs`) states both and the role; a
//!   provider-fed route may carry the band alone, and the document says only
//!   what the fact says — with the fact's clocks and quality.
//!
//! Every document says when it is of — a section its basis session, how that
//! session was named ([`SectionBasis`]) and the instant it was computed, a
//! zone its fact's clocks — so a reader can show the as-of beside the values
//! and a stale snapshot never reads as current.
//!
//! `runtime.sqlite` generation 17 (`stock-domain/migrations/runner_facts.sql`):
//! display facts, a snapshot the runner's display pass replaces, read by no
//! decision.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use stock_data::sector_rs::{SectorMemberReturn, SectorRsParams, SectorRsSignal};
use stock_domain::numeric::Fixed;

use crate::candidate_grade::{SectorReading, sector_reading_of};

/// Document schema of a `runner_sector_rs` row.
pub const RUNNER_SECTOR_RS_SCHEMA: &str = "runner_sector_rs.v1";
/// Document schema of a `runner_structure_zone` row.
pub const RUNNER_STRUCTURE_ZONE_SCHEMA: &str = "runner_structure_zone.v1";
/// The capability a zone row is the fact of.
pub const ZONES_CAPABILITY: &str = "STRUCTURE.ZONES";
/// Why a member whose sector the section dropped (fewer members than
/// [`SectorRsParams::min_members`]) has no rank — the grade's own words
/// (`SectorReading::Unranked`).
pub const WHY_SECTOR_BELOW_FLOOR: &str = "섹터 구성종목 수가 하한(3) 미만이라 순위 없음";

/// Whether the grade book could build the section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SectionStatus {
    /// Built: its ranked sectors follow (none when nothing reached a rank).
    Built,
    /// Not built: an input it needs is not knowable (`SectorReading::NoMap`).
    NoMap,
}

/// How a section's basis session was named — so a reader can say which.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SectionBasis {
    /// The market benchmark's latest knowable completed daily bar: the section
    /// a grade of that session reads at the publication.
    BenchmarkSession,
    /// No benchmark bar to name it: the latest section the grade book held —
    /// what the grade last read, as it read it, its own session.
    GradeLastHeld,
}

/// The cuts the section was ranked under ([`SectorRsParams`]) and the return
/// window it measured.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectionParams {
    /// Sessions of the member returns (`SECTOR_RS_HORIZON`).
    pub horizon_sessions: usize,
    /// Members a sector needs to be ranked.
    pub min_members: usize,
    /// Ranked sectors needed before any is flagged leading or lagging.
    pub min_sectors_for_rank: usize,
    /// The leading band.
    pub leading_quantile: f64,
    /// The lagging band.
    pub lagging_quantile: f64,
}

impl SectionParams {
    /// `params` over a `horizon_sessions` window.
    pub const fn of(params: SectorRsParams, horizon_sessions: usize) -> SectionParams {
        SectionParams {
            horizon_sessions,
            min_members: params.min_members(),
            min_sectors_for_rank: params.min_sectors_for_rank(),
            leading_quantile: params.leading_quantile(),
            lagging_quantile: params.lagging_quantile(),
        }
    }
}

/// One ranked sector as the grade reads it: the section's row
/// ([`SectorRsSignal`]) and the percentile [`sector_reading_of`] derives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectorRow {
    /// The sector, as the membership snapshot names it.
    pub sector: String,
    /// 1 = strongest.
    pub rank: usize,
    /// Ranked sectors in the section.
    pub n_sectors: usize,
    /// The sector's cap-weighted return minus the market's, %.
    pub rs_pct: f64,
    /// The grade's percentile (`None` below the market's floor).
    pub pctile: Option<f64>,
    /// Flagged among the strongest.
    pub is_leading: bool,
    /// Flagged among the weakest.
    pub is_lagging: bool,
    /// The sector's cap-weighted window return, %.
    pub cap_weighted_return_pct: f64,
    /// The whole section's cap-weighted window return, %.
    pub market_return_pct: f64,
    /// Members the row was computed from.
    pub member_count: usize,
}

impl SectorRow {
    /// The row of `signal` in a section of `members` ranked inputs, `us` for
    /// the US floor — the percentile is [`sector_reading_of`]'s.
    pub fn of(signal: &SectorRsSignal, members: usize, us: bool) -> SectorRow {
        let pctile = match sector_reading_of(signal, members, us) {
            SectorReading::Rated { pctile, .. } => pctile,
            SectorReading::Unranked { .. } | SectorReading::NoMap { .. } => None,
        };
        SectorRow {
            sector: signal.sector.clone(),
            rank: signal.rank,
            n_sectors: signal.n_sectors,
            rs_pct: signal.rs_pct,
            pctile,
            is_leading: signal.is_leading,
            is_lagging: signal.is_lagging,
            cap_weighted_return_pct: signal.cap_weighted_return_pct,
            market_return_pct: signal.market_return_pct,
            member_count: signal.member_count,
        }
    }

    /// The section's row this was made from.
    pub fn signal(&self) -> SectorRsSignal {
        SectorRsSignal {
            sector: self.sector.clone(),
            cap_weighted_return_pct: self.cap_weighted_return_pct,
            market_return_pct: self.market_return_pct,
            rs_pct: self.rs_pct,
            rank: self.rank,
            n_sectors: self.n_sectors,
            member_count: self.member_count,
            is_leading: self.is_leading,
            is_lagging: self.is_lagging,
        }
    }
}

/// One `runtime.sqlite` `runner_sector_rs.map_json` document: a market's
/// sector cross-section as the grade book holds it for its basis session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerSectorRsDoc {
    /// [`RUNNER_SECTOR_RS_SCHEMA`].
    pub schema: String,
    /// `KR` or `US`.
    pub market: String,
    /// Built or not.
    pub status: SectionStatus,
    /// How its basis session was named.
    pub basis: SectionBasis,
    /// Why there is no section (NO_MAP only).
    pub why: Option<String>,
    /// The basis session: the timestamp of its completed daily bar (the
    /// market benchmark's latest).
    pub as_of_ns: i64,
    /// When the grade book computed the section it holds — the computation,
    /// not the read.
    pub computed_at_ns: i64,
    /// When the runner published it.
    pub published_at_ns: i64,
    /// The cuts and the window.
    pub params: SectionParams,
    /// Instruments of the market's universe (benchmarks left out).
    pub universe: usize,
    /// Of them, those whose latest knowable daily bar is the basis session.
    pub with_bar: usize,
    /// Of those, the members it ranked from (a sector, a window return, a cap).
    pub members: usize,
    /// Of those, the instruments it left out, each with why
    /// ([`SectorMemberRow::left_out`]).
    pub left_out: usize,
    /// Every ranked sector, rank ascending.
    pub sectors: Vec<SectorRow>,
}

/// What a member's row makes of it in its section.
#[derive(Clone, Debug, PartialEq)]
pub enum MemberReading<'a> {
    /// Its sector is ranked.
    Rated(&'a SectorRow),
    /// Not ranked: why (left out, or its sector below the member floor).
    Unranked(&'a str),
}

impl RunnerSectorRsDoc {
    /// Whether the section is of the US market (its percentile floor).
    pub fn is_us(&self) -> bool {
        self.market == "US"
    }

    /// The ranked row of `sector`.
    pub fn row(&self, sector: &str) -> Option<&SectorRow> {
        self.sectors.iter().find(|row| row.sector == sector)
    }

    /// The grade's [`SectorReading`] of a member of `sector` in this section
    /// — [`sector_reading_of`] over the published row, so it is the reading a
    /// grade of the basis session carries. `None` when the sector is not
    /// ranked here.
    pub fn reading(&self, sector: &str) -> Option<SectorReading> {
        self.row(sector)
            .map(|row| sector_reading_of(&row.signal(), self.members, self.is_us()))
    }

    /// What `member`'s row makes of it here.
    pub fn member_reading<'a>(&'a self, member: &'a SectorMemberRow) -> MemberReading<'a> {
        match (&member.sector, &member.left_out) {
            (_, Some(why)) => MemberReading::Unranked(why),
            (Some(sector), None) => match self.row(sector) {
                Some(row) => MemberReading::Rated(row),
                None => MemberReading::Unranked(WHY_SECTOR_BELOW_FLOOR),
            },
            (None, None) => MemberReading::Unranked("섹터도 빠진 이유도 없는 행"),
        }
    }

    /// The document's own consistency: its schema, market and status, its
    /// clocks in order, its sizes nested, and each row the section's —
    /// ranks `1..=n` in order, the percentile the grade's.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_SECTOR_RS_SCHEMA {
            return Err("runner_sector_rs: schema is not runner_sector_rs.v1");
        }
        if !matches!(self.market.as_str(), "KR" | "US") {
            return Err("runner_sector_rs: market is KR or US");
        }
        if self.as_of_ns < 0
            || self.computed_at_ns < self.as_of_ns
            || self.published_at_ns < self.computed_at_ns
        {
            return Err("runner_sector_rs: as_of <= computed_at <= published_at");
        }
        if self.with_bar > self.universe {
            return Err(
                "runner_sector_rs: more instruments with the session's bar than the universe",
            );
        }
        match self.status {
            SectionStatus::NoMap => {
                if self.why.as_deref().is_none_or(str::is_empty) {
                    return Err("runner_sector_rs: a NO_MAP section says why");
                }
                if !self.sectors.is_empty() || self.members != 0 || self.left_out != 0 {
                    return Err("runner_sector_rs: a NO_MAP section ranks nothing");
                }
            }
            SectionStatus::Built => {
                if self.why.is_some() {
                    return Err("runner_sector_rs: a BUILT section has no why");
                }
                if self.members + self.left_out != self.with_bar {
                    return Err(
                        "runner_sector_rs: each instrument with the session's bar is a member or left out",
                    );
                }
            }
        }
        let n = self.sectors.len();
        for (index, row) in self.sectors.iter().enumerate() {
            if row.rank != index + 1 || row.n_sectors != n {
                return Err("runner_sector_rs: rows are ranks 1..=n in order");
            }
            if row.member_count < self.params.min_members || row.member_count > self.members {
                return Err(
                    "runner_sector_rs: a row's members are within the floor and the section",
                );
            }
            if row.is_leading && row.is_lagging {
                return Err("runner_sector_rs: a sector is not both leading and lagging");
            }
            let expected = SectorRow::of(&row.signal(), self.members, self.is_us());
            if expected.pctile != row.pctile {
                return Err("runner_sector_rs: a row's percentile is the grade's");
            }
        }
        Ok(())
    }
}

/// One `runtime.sqlite` `runner_sector_member` row: an instrument of a BUILT
/// section — the sector the runner matched it to with the window return and
/// the cap it ranked from (absent where the runner's own value was not
/// finite), or why the section left it out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SectorMemberRow {
    /// The instrument.
    pub instrument_id: String,
    /// Its sector (a member).
    pub sector: Option<String>,
    /// Its window return, % (a member, finite).
    pub return_pct: Option<f64>,
    /// Its cap weight (a member, finite).
    pub market_cap: Option<f64>,
    /// Why the section left it out.
    pub left_out: Option<String>,
}

impl SectorMemberRow {
    /// The rule the table holds a row to.
    ///
    /// # Errors
    ///
    /// The first rule the row breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.instrument_id.is_empty() {
            return Err("runner_sector_member: an instrument");
        }
        match (&self.sector, &self.left_out) {
            (Some(sector), None) if !sector.is_empty() => {}
            (None, Some(why)) if !why.is_empty() => {
                if self.return_pct.is_some() || self.market_cap.is_some() {
                    return Err("runner_sector_member: a left-out instrument carries no figure");
                }
            }
            _ => return Err("runner_sector_member: a sector or why it was left out, one of them"),
        }
        if self.return_pct.is_some_and(|v| !v.is_finite())
            || self.market_cap.is_some_and(|v| !v.is_finite())
        {
            return Err("runner_sector_member: a figure is finite or absent");
        }
        Ok(())
    }
}

/// The member rows of a section: each ranked input with its sector, return
/// and cap (a non-finite value absent), then each instrument left out with
/// why — one row per instrument, in id order. A repeated member keeps its
/// last row, as the section's own lookup does
/// (`stock_data::sector_rs::SectorRsLookup::new`).
pub fn member_rows(
    members: &[SectorMemberReturn],
    left_out: &BTreeMap<String, &str>,
) -> Vec<SectorMemberRow> {
    let finite = |v: f64| v.is_finite().then_some(v);
    let mut rows: BTreeMap<&str, SectorMemberRow> = BTreeMap::new();
    for member in members {
        rows.insert(
            member.symbol.as_str(),
            SectorMemberRow {
                instrument_id: member.symbol.clone(),
                sector: Some(member.sector.clone()),
                return_pct: finite(member.return_pct),
                market_cap: finite(member.market_cap_krw),
                left_out: None,
            },
        );
    }
    for (instrument, why) in left_out {
        rows.entry(instrument.as_str())
            .or_insert_with(|| SectorMemberRow {
                instrument_id: instrument.clone(),
                sector: None,
                return_pct: None,
                market_cap: None,
                left_out: Some((*why).to_owned()),
            });
    }
    rows.into_values().collect()
}

/// A support zone below the anchor: its band and the role the level map
/// gave it, when the fact states one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZoneBand {
    /// The band's lower bound.
    pub lo: Fixed,
    /// The band's upper bound.
    pub hi: Fixed,
    /// `zone_role` as the fact carries it (`None` when it carries none).
    pub role: Option<String>,
}

/// One `runtime.sqlite` `runner_structure_zone.zone_json` document: an
/// instrument's latest `STRUCTURE.ZONES` fact as the runner published it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerZoneDoc {
    /// [`RUNNER_STRUCTURE_ZONE_SCHEMA`].
    pub schema: String,
    /// [`ZONES_CAPABILITY`].
    pub capability: String,
    /// The instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// The derived route the fact came in on.
    pub route: String,
    /// The fact's provider.
    pub provider: String,
    /// The anchoring bar's end.
    pub occurred_at_ns: i64,
    /// When the fact became knowable.
    pub available_at_ns: i64,
    /// When the runner received it.
    pub ingested_at_ns: i64,
    /// Its correction revision.
    pub revision: u32,
    /// Its quality.
    pub quality: String,
    /// The close the zone was selected below (`None` when the fact states
    /// none).
    pub anchor: Option<Fixed>,
    /// The nearest support zone strictly below the anchor, when there is one.
    pub zone: Option<ZoneBand>,
    /// When the runner published it.
    pub published_at_ns: i64,
}

impl RunnerZoneDoc {
    /// The document's own consistency: its schema and capability, its clocks
    /// in order, its band not inverted.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_STRUCTURE_ZONE_SCHEMA || self.capability != ZONES_CAPABILITY {
            return Err(
                "runner_structure_zone: a runner_structure_zone.v1 document of STRUCTURE.ZONES",
            );
        }
        if self.instrument_id.is_empty() || !matches!(self.market.as_str(), "KR" | "US") {
            return Err("runner_structure_zone: an instrument of KR or US");
        }
        if self.occurred_at_ns < 0
            || self.available_at_ns < self.occurred_at_ns
            || self.ingested_at_ns < self.available_at_ns
            || self.published_at_ns < self.ingested_at_ns
        {
            return Err("runner_structure_zone: occurred <= available <= ingested <= published");
        }
        if self.anchor.is_none() && self.zone.is_none() {
            return Err("runner_structure_zone: an anchor or a zone, at least");
        }
        if let Some(zone) = &self.zone {
            if zone.role.as_deref().is_some_and(str::is_empty) {
                return Err("runner_structure_zone: a role, when stated, is not blank");
            }
            let scale = zone.lo.scale().max(zone.hi.scale());
            let (Ok(lo), Ok(hi)) = (zone.lo.normalize_to(scale), zone.hi.normalize_to(scale))
            else {
                return Err("runner_structure_zone: a zone's bounds share a grid");
            };
            if lo.raw() > hi.raw() {
                return Err("runner_structure_zone: a zone's lower bound is not above its upper");
            }
        }
        Ok(())
    }
}
