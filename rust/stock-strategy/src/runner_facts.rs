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
//! * [`RunnerSessionFloorDoc`] — the X-1 floor the runner set for a session
//!   (`STRATEGY.md` §5-1, [`crate::x1_floor`]; `stock-host`
//!   `composition/regular_sessions.rs`): KR one per session from the cohort's
//!   regular-session turnover, US one per instrument from its regular volume
//!   share — the value and its basis with what it read, or why there is none
//!   ([`RunnerSessionFloorDoc::of`] maps the very [`X1Floor`] the session's
//!   inputs carry).
//!
//! Every document says when it is of — a section its basis session, how that
//! session was named ([`SectionBasis`]) and the instant it was computed, a
//! zone its fact's clocks, a floor its session, the open it is knowable at and
//! the instant the runner set it — so a reader can show the as-of beside the
//! values and a stale snapshot never reads as current.
//!
//! `runtime.sqlite` generation 17 (`stock-domain/migrations/runner_facts.sql`):
//! display facts, a snapshot the runner's display pass replaces, read by no
//! decision.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use stock_data::sector_rs::{SectorMemberReturn, SectorRsParams, SectorRsSignal};
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;

use crate::candidate_grade::{SectorReading, sector_reading_of};
use crate::x1_floor::{X1Basis, X1Floor};

/// Document schema of a `runner_sector_rs` row.
pub const RUNNER_SECTOR_RS_SCHEMA: &str = "runner_sector_rs.v1";
/// Document schema of a `runner_structure_zone` row.
pub const RUNNER_STRUCTURE_ZONE_SCHEMA: &str = "runner_structure_zone.v1";
/// Document schema of a `runner_session_floor` row.
pub const RUNNER_SESSION_FLOOR_SCHEMA: &str = "runner_session_floor.v1";
/// Document schema of a `runner_structure_confluence` row (generation 23, SB-55).
pub const RUNNER_STRUCTURE_CONFLUENCE_SCHEMA: &str = "runner_structure_confluence.v1";
/// The capability a confluence row is the fact of.
pub const CONFLUENCE_CAPABILITY: &str = "STRUCTURE.CONFLUENCE";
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

/// Whether the runner could set a session's X-1 floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FloorStatus {
    /// Set: its value and basis follow, with what it read.
    Ready,
    /// Not set (too few usable sessions, ...): the session's activity is
    /// published not ready and the X-1 guard cannot decide.
    NotReady,
}

/// One `runtime.sqlite` `runner_session_floor.floor_json` document: the X-1
/// floor the runner set for a session, as its [`X1Floor`] gave it — KR one
/// per session (`instrument_id` `None`), US one per instrument and session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerSessionFloorDoc {
    /// [`RUNNER_SESSION_FLOOR_SCHEMA`].
    pub schema: String,
    /// `KR` or `US`.
    pub market: String,
    /// The session: the exchange's local trading date.
    pub session: NaiveDate,
    /// US: the instrument the floor is of; KR: `None` — one floor for every
    /// instrument of the session.
    pub instrument_id: Option<String>,
    /// Set, or not.
    pub status: FloorStatus,
    /// The floor, in the market's money units (KRW, USD).
    pub value: Option<f64>,
    /// Where it comes from ([`X1Basis::code`]).
    pub basis: Option<String>,
    /// KR: the cohort quantile before the clamp.
    pub raw_quantile: Option<f64>,
    /// US: the median regular volume share.
    pub regular_share: Option<f64>,
    /// Usable sessions read.
    pub sample_sessions: usize,
    /// The oldest usable session read (a set floor).
    pub sample_first: Option<NaiveDate>,
    /// The newest usable session read (a set floor).
    pub sample_last: Option<NaiveDate>,
    /// Sessions read and skipped.
    pub skipped_sessions: usize,
    /// Why there is no floor.
    pub why: Option<String>,
    /// KR: the month anchor the cross-sections end at (`None` when the
    /// calendar did not know a day of the month).
    pub anchor: Option<NaiveDate>,
    /// What was knowable: the session's regular open — the days committed
    /// and the caps at or before it.
    pub as_of_ns: i64,
    /// When the runner set it: the decision instant of the view that set the
    /// session's inputs.
    pub computed_at_ns: i64,
    /// When the runner published it.
    pub published_at_ns: i64,
}

impl RunnerSessionFloorDoc {
    /// The document of `floor`, `market`'s X-1 floor for `session` — of
    /// `instrument_id` for US, `None` for KR — knowable at `as_of_ns` (the
    /// session's regular open) and set at `computed_at_ns`; `anchor` is KR's
    /// month anchor. Published at `computed_at_ns` until a publisher stamps
    /// its own instant.
    pub fn of(
        market: MarketId,
        session: NaiveDate,
        instrument_id: Option<&str>,
        floor: &X1Floor,
        anchor: Option<NaiveDate>,
        as_of_ns: i64,
        computed_at_ns: i64,
    ) -> RunnerSessionFloorDoc {
        let base = RunnerSessionFloorDoc {
            schema: RUNNER_SESSION_FLOOR_SCHEMA.to_owned(),
            market: market.code().to_owned(),
            session,
            instrument_id: instrument_id.map(str::to_owned),
            status: FloorStatus::NotReady,
            value: None,
            basis: None,
            raw_quantile: None,
            regular_share: None,
            sample_sessions: 0,
            sample_first: None,
            sample_last: None,
            skipped_sessions: 0,
            why: None,
            anchor,
            as_of_ns,
            computed_at_ns,
            published_at_ns: computed_at_ns,
        };
        match floor {
            X1Floor::Ready(reading) => RunnerSessionFloorDoc {
                status: FloorStatus::Ready,
                value: Some(reading.value),
                basis: Some(reading.basis.code().to_owned()),
                raw_quantile: reading.raw_quantile,
                regular_share: reading.regular_share,
                sample_sessions: reading.sample_sessions,
                sample_first: reading.sample_first,
                sample_last: reading.sample_last,
                skipped_sessions: reading.skipped_sessions,
                ..base
            },
            X1Floor::NotReady(not_ready) => RunnerSessionFloorDoc {
                why: Some(not_ready.reason.clone()),
                sample_sessions: not_ready.sample_sessions,
                skipped_sessions: not_ready.skipped_sessions,
                ..base
            },
        }
    }

    /// The document's own consistency: one floor per KR session and per US
    /// instrument and session, its clocks in order, a set floor with its
    /// value, its market's basis and the sessions it read, an unset one with
    /// why and no figure.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_SESSION_FLOOR_SCHEMA {
            return Err("runner_session_floor: schema is not runner_session_floor.v1");
        }
        let us = match self.market.as_str() {
            "KR" => false,
            "US" => true,
            _ => return Err("runner_session_floor: market is KR or US"),
        };
        match &self.instrument_id {
            None if !us => {}
            Some(id) if us && !id.is_empty() => {}
            _ => return Err("runner_session_floor: KR one per session, US one per instrument"),
        }
        if us && self.anchor.is_some() {
            return Err("runner_session_floor: a month anchor is KR's");
        }
        if self.as_of_ns < 0
            || self.computed_at_ns < self.as_of_ns
            || self.published_at_ns < self.computed_at_ns
        {
            return Err("runner_session_floor: as_of <= computed_at <= published_at");
        }
        match self.status {
            FloorStatus::Ready => self.validate_set(us),
            FloorStatus::NotReady => {
                if !self.why.as_deref().is_some_and(|why| !why.is_empty()) {
                    return Err("runner_session_floor: an unset floor says why");
                }
                if self.value.is_some()
                    || self.basis.is_some()
                    || self.raw_quantile.is_some()
                    || self.regular_share.is_some()
                    || self.sample_first.is_some()
                    || self.sample_last.is_some()
                {
                    return Err("runner_session_floor: an unset floor carries no figure");
                }
                Ok(())
            }
        }
    }

    fn validate_set(&self, us: bool) -> Result<(), &'static str> {
        if self.why.is_some() {
            return Err("runner_session_floor: a set floor has no why");
        }
        if !self
            .value
            .is_some_and(|value| value.is_finite() && value > 0.0)
        {
            return Err("runner_session_floor: a set floor is positive and finite");
        }
        let bases: &[X1Basis] = if us {
            &[X1Basis::RegularVolumeShareOfThreshold]
        } else {
            &[
                X1Basis::RegularQuantileRecalibrated,
                X1Basis::RegularQuantileClampedLow,
                X1Basis::RegularQuantileClampedHigh,
            ]
        };
        if !bases
            .iter()
            .any(|basis| self.basis.as_deref() == Some(basis.code()))
        {
            return Err("runner_session_floor: a set floor names its market's basis");
        }
        let terms = match (us, self.regular_share, self.raw_quantile) {
            (true, Some(share), None) => share > 0.0 && share <= 1.0,
            (false, None, quantile) => quantile.is_none_or(f64::is_finite),
            _ => false,
        };
        if !terms {
            return Err("runner_session_floor: US carries its share in (0, 1], KR its quantile");
        }
        match (self.sample_first, self.sample_last) {
            (Some(first), Some(last)) if first <= last && self.sample_sessions > 0 => Ok(()),
            _ => Err("runner_session_floor: a set floor names the sessions it read"),
        }
    }
}

/// One support band of a published `STRUCTURE.CONFLUENCE` fact, as the runner's V2 factory reads
/// it (`stock-host` `discovery::confluence_bands`, the `sup<k>_*` keys).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfluenceBand {
    /// `k` of `sup<k>_*` (1 = nearest under the anchor).
    pub k: u8,
    /// The band's lower edge.
    pub lo: Fixed,
    /// The band's upper edge.
    pub hi: Fixed,
    /// `sup<k>_strength`, raw at scale 3.
    pub strength: i64,
    /// `sup<k>_evidence_n`.
    pub evidence_n: u32,
    /// `sup<k>_state` (`UNTESTED`, `TESTED`, `BROKEN`, `FLIPPED`).
    pub state: String,
    /// `sup<k>_tfs`.
    pub tfs: String,
}

/// The zone a person's playbook runs on as a `STRUCTURE.CONFLUENCE` fact states it
/// (`plan/impl/STAGE-BOUNDARIES.md` §9-3 X3, the runner's rule, `composition::human::band_of_fact`):
/// the band holding the price (`in_*`), else the nearest support below it (`sup1_*`). Its `X` is
/// `lo` on the tick grid (`composition::human::playbook_x`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaybookZone {
    /// The band's lower edge.
    pub lo: Fixed,
    /// The band's upper edge.
    pub hi: Fixed,
    /// The band holds the price (`in_*`); `false` = the support below it (`sup1_*`).
    pub holds_price: bool,
}

/// One `runtime.sqlite` `runner_structure_confluence.confluence_json` document (generation 23,
/// SB-55): an instrument's latest `STRUCTURE.CONFLUENCE` fact with the support bands the runner's
/// factory reads from it, so the desk's pattern scenario draws on the runner's own levels.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerConfluenceDoc {
    /// [`RUNNER_STRUCTURE_CONFLUENCE_SCHEMA`].
    pub schema: String,
    /// [`CONFLUENCE_CAPABILITY`].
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
    /// Its quality: the runner's factory reads a `HEALTHY` fact only.
    pub quality: String,
    /// `conf_anchor`, when the fact states it.
    pub anchor: Option<Fixed>,
    /// The support bands under the anchor, nearest first (empty = the fact found none).
    pub bands: Vec<ConfluenceBand>,
    /// The bands the runner could not read, and why (`CONFLUENCE_UNREADABLE` faults).
    pub unreadable: Vec<String>,
    /// When the runner published it.
    pub published_at_ns: i64,
    /// The zone a person's playbook would run on, as the fact states it ([`PlaybookZone`],
    /// whatever its quality — a reader holds a `HEALTHY` one only, as the runner does); `None`
    /// when it states neither band. Absent in a document written before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playbook_zone: Option<PlaybookZone>,
}

impl RunnerConfluenceDoc {
    /// The document's own consistency: its schema and capability, its clocks in order, its
    /// bands not inverted and in `k` order.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_STRUCTURE_CONFLUENCE_SCHEMA
            || self.capability != CONFLUENCE_CAPABILITY
        {
            return Err(
                "runner_structure_confluence: a runner_structure_confluence.v1 document of \
                 STRUCTURE.CONFLUENCE",
            );
        }
        if self.instrument_id.is_empty() || !matches!(self.market.as_str(), "KR" | "US") {
            return Err("runner_structure_confluence: an instrument of KR or US");
        }
        if self.occurred_at_ns < 0
            || self.available_at_ns < self.occurred_at_ns
            || self.ingested_at_ns < self.available_at_ns
            || self.published_at_ns < self.ingested_at_ns
        {
            return Err(
                "runner_structure_confluence: occurred <= available <= ingested <= published",
            );
        }
        let mut last_k = 0;
        for band in &self.bands {
            if band.k <= last_k {
                return Err("runner_structure_confluence: bands in increasing k");
            }
            last_k = band.k;
            let scale = band.lo.scale().max(band.hi.scale());
            let (Ok(lo), Ok(hi)) = (band.lo.normalize_to(scale), band.hi.normalize_to(scale))
            else {
                return Err("runner_structure_confluence: a band's edges share a grid");
            };
            if lo.raw() > hi.raw() {
                return Err(
                    "runner_structure_confluence: a band's lower edge is not above its upper",
                );
            }
            if crate::lifecycle::BandState::parse(&band.state).is_none() {
                return Err("runner_structure_confluence: a band state of the level engine");
            }
        }
        if let Some(zone) = &self.playbook_zone {
            let scale = zone.lo.scale().max(zone.hi.scale());
            let (Ok(lo), Ok(hi)) = (zone.lo.normalize_to(scale), zone.hi.normalize_to(scale))
            else {
                return Err("runner_structure_confluence: the playbook zone's edges share a grid");
            };
            if lo.raw() <= 0 || lo.raw() > hi.raw() {
                return Err(
                    "runner_structure_confluence: the playbook zone is positive, not inverted",
                );
            }
        }
        Ok(())
    }

    /// The factory's level input, as the runner read the fact: its bands, or
    /// [`LevelInput::Absent`](crate::lifecycle::LevelInput) when the fact is not `HEALTHY` (the
    /// runner's discovery reads a healthy fact only).
    pub fn level_input(&self) -> crate::lifecycle::LevelInput {
        if self.quality != "HEALTHY" {
            return crate::lifecycle::LevelInput::Absent;
        }
        crate::lifecycle::LevelInput::Bands(
            self.bands
                .iter()
                .filter_map(|band| {
                    Some(crate::lifecycle::LevelBand {
                        k: band.k,
                        lo: band.lo,
                        hi: band.hi,
                        strength: band.strength,
                        evidence_n: band.evidence_n,
                        state: crate::lifecycle::BandState::parse(&band.state)?,
                        tfs: band.tfs.clone(),
                    })
                })
                .collect(),
        )
    }
}

// ── the watch and candidate lists (generation 28, `plan/impl/FLOW-1018.md` §1-3) ───

/// Document schema of a `runner_candidate_lists` row (generation 28, FLOW-1018 §1-3).
pub const RUNNER_CANDIDATE_LISTS_SCHEMA: &str = "runner_candidate_lists.v1";
/// Document schema of a `runner_candidate_list_events` row (generation 28).
pub const RUNNER_CANDIDATE_LIST_EVENT_SCHEMA: &str = "runner_candidate_list_event.v1";

/// One candidate on the runner's watch or candidate list (FLOW-1018 §1-3): derived from the scan's
/// registry and the entry machine — never a judgement of its own — with its scores. Each score is
/// its value (ppm) or, when it has none, the reason (`*_blank_reason`, never both, never neither).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerCandidateListDoc {
    /// [`RUNNER_CANDIDATE_LISTS_SCHEMA`].
    pub schema: String,
    /// The candidate.
    pub candidate_id: String,
    /// Its instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// The package that found it.
    pub strategy_id: String,
    /// `WATCH` or `CANDIDATE`.
    pub list: String,
    /// Its entry machine's state: `WATCH` · `ARMED` (a watch row's only from an earlier session) ·
    /// `TRIGGERED` · `ORDER_PENDING`.
    pub entry_state: String,
    /// `PREVIEW` (scored on what is known without a trigger) or `TRIGGER` (its trigger's card) —
    /// the runner writes `PREVIEW` only: no trigger card is kept for a row to state.
    pub score_basis: String,
    /// The §1-1 screen: `PASS` or `UNJUDGED` (a FAIL never lists — the junk filter's holding rule
    /// takes the row off both lists, T1.1).
    pub first_filter: String,
    /// Why the screen is unjudged (`LISTS_FIRST_FILTER_UNJUDGED{why=…}`); on `PASS`, `None` when
    /// every rule was judged, else how many were not (`LISTS_FIRST_FILTER_PARTIAL{unjudged=<n>}`,
    /// G2 strategy audit M10).
    pub first_filter_reason: Option<String>,
    /// Its scenario `(id, revision)`.
    pub scenario_id: String,
    /// See [`RunnerCandidateListDoc::scenario_id`].
    pub scenario_revision: u32,
    /// The playbook its card is scored on; `None` without a card.
    pub playbook: Option<String>,
    /// Its card's grade (`A`–`D`); `None` without a card.
    pub grade: Option<String>,
    /// The combined score `C`, ppm.
    pub c_ppm: Option<u32>,
    /// Why `C` is blank.
    pub c_blank_reason: Option<String>,
    /// The playbook score `P`, ppm.
    pub p_ppm: Option<u32>,
    /// Why `P` is blank.
    pub p_blank_reason: Option<String>,
    /// The story score `S`, ppm.
    pub s_ppm: Option<u32>,
    /// Why `S` is blank.
    pub s_blank_reason: Option<String>,
    /// The story's coverage, ppm.
    pub coverage_s_ppm: Option<u32>,
    /// Why the coverage is blank.
    pub coverage_s_blank_reason: Option<String>,
    /// The story's context (`BREAKOUT` …); `None` without a story card.
    pub story_context: Option<String>,
    /// The distance to the arm line in D1 ATRs, ppm.
    pub arm_distance_atr_ppm: Option<i64>,
    /// Why the arm distance is blank.
    pub arm_distance_atr_blank_reason: Option<String>,
    /// Since when it is on this list.
    pub since_ns: i64,
    /// When the runner published it.
    pub published_at_ns: i64,
}

/// One value or its reason: exactly one is stated.
fn one_of<T>(value: Option<&T>, reason: Option<&String>) -> bool {
    match (value, reason) {
        (Some(_), None) => true,
        (None, Some(reason)) => !reason.is_empty(),
        _ => false,
    }
}

impl RunnerCandidateListDoc {
    /// The document's own consistency, as the table's CHECKs read it, and each score stated or
    /// its blank reason.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_CANDIDATE_LISTS_SCHEMA {
            return Err("runner_candidate_lists: a runner_candidate_lists.v1 document");
        }
        if self.candidate_id.is_empty()
            || self.instrument_id.is_empty()
            || self.strategy_id.is_empty()
            || self.scenario_id.is_empty()
            || !matches!(self.market.as_str(), "KR" | "US")
        {
            return Err(
                "runner_candidate_lists: a candidate, its instrument, package and scenario, KR or US",
            );
        }
        let watch = match self.list.as_str() {
            "WATCH" => true,
            "CANDIDATE" => false,
            _ => return Err("runner_candidate_lists: the list is WATCH or CANDIDATE"),
        };
        if !matches!(
            self.entry_state.as_str(),
            "WATCH" | "ARMED" | "TRIGGERED" | "ORDER_PENDING"
        ) || !matches!(self.score_basis.as_str(), "PREVIEW" | "TRIGGER")
        {
            return Err("runner_candidate_lists: an entry state and a score basis of the table");
        }
        if watch
            && (!matches!(self.entry_state.as_str(), "WATCH" | "ARMED")
                || self.score_basis != "PREVIEW")
        {
            return Err(
                "runner_candidate_lists: a watch row's entry is WATCH or ARMED, scored PREVIEW",
            );
        }
        match (self.first_filter.as_str(), &self.first_filter_reason) {
            ("PASS", None) => {}
            ("PASS", Some(reason)) if reason.starts_with("LISTS_FIRST_FILTER_PARTIAL") => {}
            ("UNJUDGED", Some(reason)) if !reason.is_empty() => {}
            _ => {
                return Err(
                    "runner_candidate_lists: PASS (naming the rules not judged), or UNJUDGED with why",
                );
            }
        }
        if !(one_of(self.c_ppm.as_ref(), self.c_blank_reason.as_ref())
            && one_of(self.p_ppm.as_ref(), self.p_blank_reason.as_ref())
            && one_of(self.s_ppm.as_ref(), self.s_blank_reason.as_ref())
            && one_of(
                self.coverage_s_ppm.as_ref(),
                self.coverage_s_blank_reason.as_ref(),
            )
            && one_of(
                self.arm_distance_atr_ppm.as_ref(),
                self.arm_distance_atr_blank_reason.as_ref(),
            ))
        {
            return Err("runner_candidate_lists: every score stated, or its blank reason");
        }
        if self.since_ns < 0 || self.published_at_ns < self.since_ns {
            return Err("runner_candidate_lists: 0 <= since <= published");
        }
        Ok(())
    }
}

/// One move on or off the runner's lists (FLOW-1018 §1-3 "전이 기록"): its kind, the lists it
/// left and joined (`NONE` = on neither) and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunnerCandidateListEventDoc {
    /// [`RUNNER_CANDIDATE_LIST_EVENT_SCHEMA`].
    pub schema: String,
    /// The candidate.
    pub candidate_id: String,
    /// When the publication saw the move.
    pub at_ns: i64,
    /// `WATCH_ADDED` · `PROMOTED` · `DEMOTED` · `DROPPED`.
    pub kind: String,
    /// Its instrument.
    pub instrument_id: String,
    /// `KR` or `US`.
    pub market: String,
    /// The list it left: `NONE` · `WATCH` · `CANDIDATE`.
    pub from_list: String,
    /// The list it joined: `NONE` · `WATCH` · `CANDIDATE`.
    pub to_list: String,
    /// Why: the entry state reached, `ENTRY_BACK_TO_WATCH`, `SESSION_PASSED`, the candidate's
    /// terminal reason, `LOT_OPENED`, `FIRST_FILTER_FAILED`, `CANDIDATE_GONE`.
    pub reason: String,
}

impl RunnerCandidateListEventDoc {
    /// The move the table admits for the kind, and a reason.
    ///
    /// # Errors
    ///
    /// The first rule the document breaks.
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.schema != RUNNER_CANDIDATE_LIST_EVENT_SCHEMA {
            return Err("runner_candidate_list_events: a runner_candidate_list_event.v1 document");
        }
        if self.candidate_id.is_empty()
            || self.instrument_id.is_empty()
            || self.reason.is_empty()
            || self.at_ns < 0
            || !matches!(self.market.as_str(), "KR" | "US")
        {
            return Err(
                "runner_candidate_list_events: a candidate, its instrument, KR or US, a reason, an instant",
            );
        }
        let legal = match self.kind.as_str() {
            "WATCH_ADDED" => self.from_list == "NONE" && self.to_list == "WATCH",
            "PROMOTED" => {
                matches!(self.from_list.as_str(), "NONE" | "WATCH") && self.to_list == "CANDIDATE"
            }
            "DEMOTED" => self.from_list == "CANDIDATE" && self.to_list == "WATCH",
            "DROPPED" => {
                matches!(self.from_list.as_str(), "WATCH" | "CANDIDATE") && self.to_list == "NONE"
            }
            _ => false,
        };
        if !legal {
            return Err("runner_candidate_list_events: a move the kind admits");
        }
        Ok(())
    }
}

#[cfg(test)]
mod confluence_tests {
    use super::*;

    fn doc(quality: &str) -> RunnerConfluenceDoc {
        let price = |raw: i64| Fixed::new(raw, 0).expect("price");
        RunnerConfluenceDoc {
            schema: RUNNER_STRUCTURE_CONFLUENCE_SCHEMA.to_owned(),
            capability: CONFLUENCE_CAPABILITY.to_owned(),
            instrument_id: "005930".to_owned(),
            market: "KR".to_owned(),
            route: "derived".to_owned(),
            provider: "HOST".to_owned(),
            occurred_at_ns: 10,
            available_at_ns: 10,
            ingested_at_ns: 11,
            revision: 0,
            quality: quality.to_owned(),
            anchor: Some(price(10_000)),
            bands: vec![
                ConfluenceBand {
                    k: 1,
                    lo: price(9_800),
                    hi: price(9_900),
                    strength: 1_250,
                    evidence_n: 3,
                    state: "TESTED".to_owned(),
                    tfs: "D1+H1".to_owned(),
                },
                ConfluenceBand {
                    k: 2,
                    lo: price(9_400),
                    hi: price(9_500),
                    strength: 800,
                    evidence_n: 2,
                    state: "UNTESTED".to_owned(),
                    tfs: "W1".to_owned(),
                },
            ],
            unreadable: Vec::new(),
            published_at_ns: 12,
            playbook_zone: None,
        }
    }

    /// SB-55: the published bands read back as the runner's factory reads them — a healthy
    /// fact's bands in order, anything else no fact — and the document checks its own shape.
    #[test]
    fn a_published_confluence_reads_back_as_the_factory_input() {
        let healthy = doc("HEALTHY");
        assert_eq!(healthy.validate(), Ok(()));
        let crate::lifecycle::LevelInput::Bands(bands) = healthy.level_input() else {
            panic!("a healthy fact gives bands");
        };
        assert_eq!(bands.iter().map(|band| band.k).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(bands[0].state, crate::lifecycle::BandState::Tested);
        assert_eq!(bands[0].strength, 1_250);
        assert_eq!(
            doc("STALE").level_input(),
            crate::lifecycle::LevelInput::Absent
        );
        let text = serde_json::to_string(&healthy).expect("json");
        assert_eq!(
            serde_json::from_str::<RunnerConfluenceDoc>(&text).expect("parse"),
            healthy
        );

        let mut inverted = doc("HEALTHY");
        inverted.bands[0].lo = Fixed::new(9_950, 0).expect("price");
        assert!(inverted.validate().is_err());
        let mut out_of_order = doc("HEALTHY");
        out_of_order.bands.reverse();
        assert!(out_of_order.validate().is_err());
        let mut unknown_state = doc("HEALTHY");
        unknown_state.bands[1].state = "HOLDING".to_owned();
        assert!(unknown_state.validate().is_err());
    }
}
