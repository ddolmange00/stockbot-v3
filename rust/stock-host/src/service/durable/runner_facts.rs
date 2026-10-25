//! The runner's display facts on the runtime's single writer (`runtime.sqlite`
//! generation 17, `composition::runner_facts`): each market's sector
//! cross-section with its members, the zone set, and the session floors. As
//! with the valuation snapshot (`valuation.rs`), a publication replaces the
//! one before in one transaction under the writer's lease, a fenced process
//! writes none, and no decision reads the rows back.

use rusqlite::params;
use stock_domain::error::DomainError;
use stock_strategy::runner_facts::{
    FloorStatus, RunnerSessionFloorDoc, RunnerZoneDoc, SectionStatus,
};

use super::DurableExecution;
use crate::composition::runner_facts::SectionPublication;
use crate::service::{HostError, Result};

fn invalid(field: &str, reason: impl std::fmt::Display) -> DomainError {
    DomainError::InvalidField {
        field: field.into(),
        reason: reason.to_string(),
    }
}

const fn status_code(status: SectionStatus) -> &'static str {
    match status {
        SectionStatus::Built => "BUILT",
        SectionStatus::NoMap => "NO_MAP",
    }
}

const fn floor_status_code(status: FloorStatus) -> &'static str {
    match status {
        FloorStatus::Ready => "READY",
        FloorStatus::NotReady => "NOT_READY",
    }
}

impl DurableExecution {
    /// Replaces each given market's section with its members, the zone set
    /// when given, the session floors when given, and the confluence set when
    /// given (generation 23, SB-55), in one transaction — a
    /// reader sees one publication or the other, never a mix. A document or
    /// row that does not validate is refused before the transaction.
    ///
    /// # Errors
    ///
    /// [`HostError::Contract`] for a non-runtime caller or a document that
    /// does not validate; [`HostError::Domain`] for a lost lease or a row the
    /// tables refuse.
    pub fn publish_runner_facts(
        &mut self,
        sections: &[&SectionPublication],
        zones: Option<&[RunnerZoneDoc]>,
        floors: Option<&[RunnerSessionFloorDoc]>,
        confluences: Option<&[stock_strategy::runner_facts::RunnerConfluenceDoc]>,
    ) -> Result<()> {
        self.runtime_seam()?;
        let mut prepared = Vec::with_capacity(sections.len());
        for section in sections {
            section.doc.validate().map_err(HostError::Contract)?;
            if section.doc.status == SectionStatus::NoMap && !section.members.is_empty() {
                return Err(HostError::Contract("a NO_MAP section has no member rows"));
            }
            for member in &section.members {
                member.validate().map_err(HostError::Contract)?;
            }
            let text = serde_json::to_string(&section.doc)
                .map_err(|e| invalid("runner_sector_rs.map_json", e))?;
            prepared.push((*section, text));
        }
        let mut zone_rows = Vec::new();
        for zone in zones.unwrap_or_default() {
            zone.validate().map_err(HostError::Contract)?;
            let text = serde_json::to_string(zone)
                .map_err(|e| invalid("runner_structure_zone.zone_json", e))?;
            zone_rows.push((zone, text));
        }
        let replace_zones = zones.is_some();
        let mut floor_rows = Vec::new();
        for floor in floors.unwrap_or_default() {
            floor.validate().map_err(HostError::Contract)?;
            let sample = i64::try_from(floor.sample_sessions)
                .map_err(|e| invalid("runner_session_floor.sample_sessions", e))?;
            let skipped = i64::try_from(floor.skipped_sessions)
                .map_err(|e| invalid("runner_session_floor.skipped_sessions", e))?;
            let text = serde_json::to_string(floor)
                .map_err(|e| invalid("runner_session_floor.floor_json", e))?;
            floor_rows.push((floor, (sample, skipped), text));
        }
        let replace_floors = floors.is_some();
        let mut confluence_rows = Vec::new();
        for confluence in confluences.unwrap_or_default() {
            confluence.validate().map_err(HostError::Contract)?;
            let bands = i64::try_from(confluence.bands.len())
                .map_err(|e| invalid("runner_structure_confluence.bands", e))?;
            let text = serde_json::to_string(confluence)
                .map_err(|e| invalid("runner_structure_confluence.confluence_json", e))?;
            confluence_rows.push((confluence, bands, text));
        }
        let replace_confluences = confluences.is_some();
        Ok(self.writer.write_transaction(|tx| {
            for (section, text) in &prepared {
                let doc = &section.doc;
                tx.execute(
                    "DELETE FROM runner_sector_member WHERE market = ?1",
                    params![doc.market],
                )?;
                tx.execute(
                    "DELETE FROM runner_sector_rs WHERE market = ?1",
                    params![doc.market],
                )?;
                tx.execute(
                    "INSERT INTO runner_sector_rs
                       (market, status, as_of_ns, computed_at_ns, published_at_ns, map_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        doc.market,
                        status_code(doc.status),
                        doc.as_of_ns,
                        doc.computed_at_ns,
                        doc.published_at_ns,
                        text,
                    ],
                )?;
                let mut insert = tx.prepare_cached(
                    "INSERT INTO runner_sector_member
                       (market, instrument_id, sector, return_pct, market_cap, left_out)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for member in &section.members {
                    insert.execute(params![
                        doc.market,
                        member.instrument_id,
                        member.sector,
                        member.return_pct,
                        member.market_cap,
                        member.left_out,
                    ])?;
                }
            }
            if replace_zones {
                tx.execute("DELETE FROM runner_structure_zone", [])?;
                let mut insert = tx.prepare_cached(
                    "INSERT INTO runner_structure_zone
                       (instrument_id, market, occurred_at_ns, available_at_ns, published_at_ns,
                        has_zone, zone_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )?;
                for (zone, text) in &zone_rows {
                    insert.execute(params![
                        zone.instrument_id,
                        zone.market,
                        zone.occurred_at_ns,
                        zone.available_at_ns,
                        zone.published_at_ns,
                        i64::from(zone.zone.is_some()),
                        text,
                    ])?;
                }
            }
            if replace_confluences {
                tx.execute("DELETE FROM runner_structure_confluence", [])?;
                let mut insert = tx.prepare_cached(
                    "INSERT INTO runner_structure_confluence
                       (instrument_id, market, occurred_at_ns, available_at_ns, published_at_ns,
                        quality, bands, confluence_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                )?;
                for (confluence, bands, text) in &confluence_rows {
                    insert.execute(params![
                        confluence.instrument_id,
                        confluence.market,
                        confluence.occurred_at_ns,
                        confluence.available_at_ns,
                        confluence.published_at_ns,
                        confluence.quality,
                        bands,
                        text,
                    ])?;
                }
            }
            if replace_floors {
                tx.execute("DELETE FROM runner_session_floor", [])?;
                let mut insert = tx.prepare_cached(
                    "INSERT INTO runner_session_floor
                       (market, session, instrument_id, status, floor_value, basis,
                        regular_share, raw_quantile, sample_sessions, skipped_sessions,
                        as_of_ns, computed_at_ns, published_at_ns, floor_json)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                )?;
                for (floor, (sample, skipped), text) in &floor_rows {
                    insert.execute(params![
                        floor.market,
                        floor.session.format("%Y-%m-%d").to_string(),
                        floor.instrument_id,
                        floor_status_code(floor.status),
                        floor.value,
                        floor.basis,
                        floor.regular_share,
                        floor.raw_quantile,
                        sample,
                        skipped,
                        floor.as_of_ns,
                        floor.computed_at_ns,
                        floor.published_at_ns,
                        text,
                    ])?;
                }
            }
            Ok(())
        })?)
    }
}
