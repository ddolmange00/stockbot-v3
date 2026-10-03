//! Common-truth projection inside the existing single-writer tick transaction.
//! Only changed rows are written. Policy validation/engine reconstruction are
//! the composition/runner's responsibility, not invented by this store.
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use stock_domain::error::DomainError;
use stock_runtime::config::digest;

use super::DurableExecution;
use crate::composition::{StoredTruthCheckpoint, TruthCheckpointDelta, TruthLaneCheckpoint};
use crate::execution as chain;
use crate::service::{HostError, Result};

struct Header {
    tick: i64,
    journal: i64,
    epoch: i64,
    config: String,
    at: i64,
    watermark: i64,
    lanes: i64,
    json: String,
    digest: String,
}

impl Header {
    fn checksum(&self) -> std::result::Result<String, DomainError> {
        Ok(digest(
            &serde_json::to_vec(&(
                self.tick,
                self.journal,
                self.epoch,
                &self.config,
                self.at,
                self.watermark,
                self.lanes,
                &self.json,
            ))
            .map_err(chain::invalid)?,
        ))
    }
}

fn header(conn: &Connection) -> std::result::Result<Option<Header>, DomainError> {
    Ok(conn.query_row(
        "SELECT tick_seq,journal_seq,epoch_tick_seq,semantic_config_hash,captured_at_ns,\
         delivery_watermark,lane_count,header_json,header_digest FROM truth_checkpoint_header WHERE id=1",
        [],
        |r| Ok(Header {
            tick: r.get(0)?, journal: r.get(1)?, epoch: r.get(2)?, config: r.get(3)?,
            at: r.get(4)?, watermark: r.get(5)?, lanes: r.get(6)?, json: r.get(7)?, digest: r.get(8)?,
        }),
    ).optional()?)
}

pub(super) fn judge(
    conn: &Connection,
    delta: &TruthCheckpointDelta,
    tick: u64,
    now: i64,
) -> Result<()> {
    delta
        .validate()
        .map_err(|_| HostError::Contract("invalid truth checkpoint"))?;
    if tick == 0
        || i64::try_from(tick).is_err()
        || i64::try_from(delta.delivery_watermark()).is_err()
        || delta.captured_at_ns() > now
    {
        return Err(HostError::Contract(
            "invalid truth checkpoint tick/clock/watermark",
        ));
    }
    if let Some(old) = header(conn)? {
        if old.checksum()? != old.digest {
            return Err(HostError::Contract(
                "stored truth checkpoint header is corrupt",
            ));
        }
        let saved: TruthCheckpointDelta = chain::decode(&old.json)?;
        saved.validate().map_err(chain::invalid)?;
        if old.tick >= tick as i64
            || old.at > delta.captured_at_ns()
            || (old.config == delta.semantic_config_hash()
                && old.watermark > delta.delivery_watermark() as i64)
        {
            return Err(HostError::Contract(
                "truth checkpoint cannot move backwards",
            ));
        }
    }
    Ok(())
}

pub(super) fn write(
    tx: &Transaction<'_>,
    delta: &TruthCheckpointDelta,
    tick: u64,
    journal: u64,
) -> std::result::Result<(), DomainError> {
    let tick = i64::try_from(tick).map_err(chain::invalid)?;
    let journal = i64::try_from(journal).map_err(chain::invalid)?;
    let watermark = i64::try_from(delta.delivery_watermark()).map_err(chain::invalid)?;
    let old = header(tx)?;
    let same = old
        .as_ref()
        .is_some_and(|h| h.config == delta.semantic_config_hash());
    let epoch = old.as_ref().filter(|_| same).map_or(tick, |h| h.epoch);
    let mut count = old.as_ref().filter(|_| same).map_or(0, |h| h.lanes);
    for lane in delta.lanes() {
        let prior = tx.query_row(
            "SELECT semantic_config_hash,tick_seq FROM truth_checkpoint_lane WHERE route=?1 AND instrument_id=?2",
            params![lane.route(), lane.instrument()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        ).optional()?;
        if !prior.is_some_and(|(config, at)| config == delta.semantic_config_hash() && at >= epoch)
        {
            count = count
                .checked_add(1)
                .ok_or_else(|| chain::invalid("truth checkpoint count overflow"))?;
        }
        let json = serde_json::to_string(lane).map_err(chain::invalid)?;
        tx.execute(
            "INSERT INTO truth_checkpoint_lane \
             (route,instrument_id,semantic_config_hash,tick_seq,captured_at_ns,checkpoint_json,checkpoint_digest) \
             VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(route,instrument_id) DO UPDATE SET \
             semantic_config_hash=excluded.semantic_config_hash,tick_seq=excluded.tick_seq,\
             captured_at_ns=excluded.captured_at_ns,checkpoint_json=excluded.checkpoint_json,\
             checkpoint_digest=excluded.checkpoint_digest",
            params![lane.route(), lane.instrument(), delta.semantic_config_hash(), tick,
                lane.captured_at_ns(), json, digest(json.as_bytes())],
        )?;
    }
    let json = serde_json::to_string(&delta.header_only()).map_err(chain::invalid)?;
    let checksum = Header {
        tick,
        journal,
        epoch,
        config: delta.semantic_config_hash().into(),
        at: delta.captured_at_ns(),
        watermark,
        lanes: count,
        json: json.clone(),
        digest: String::new(),
    }
    .checksum()?;
    tx.execute(
        "INSERT INTO truth_checkpoint_header \
         (id,tick_seq,journal_seq,epoch_tick_seq,semantic_config_hash,captured_at_ns,\
          delivery_watermark,lane_count,header_json,header_digest) \
         VALUES (1,?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(id) DO UPDATE SET \
         tick_seq=excluded.tick_seq,journal_seq=excluded.journal_seq,epoch_tick_seq=excluded.epoch_tick_seq,\
         semantic_config_hash=excluded.semantic_config_hash,captured_at_ns=excluded.captured_at_ns,\
         delivery_watermark=excluded.delivery_watermark,lane_count=excluded.lane_count,\
         header_json=excluded.header_json,header_digest=excluded.header_digest",
        params![tick, journal, epoch, delta.semantic_config_hash(), delta.captured_at_ns(),
            watermark, count, json, checksum],
    )?;
    Ok(())
}

impl DurableExecution {
    pub fn truth_checkpoint(&self) -> Result<Option<StoredTruthCheckpoint>> {
        self.runtime_seam()?;
        Ok(self.writer.read(|conn| {
            let Some(stored) = header(conn)? else { return Ok(None); };
            if stored.checksum()? != stored.digest {
                return Err(chain::invalid("truth checkpoint header checksum mismatch"));
            }
            let h: TruthCheckpointDelta = chain::decode(&stored.json)?;
            h.validate().map_err(chain::invalid)?;
            if !h.lanes().is_empty() || h.semantic_config_hash() != stored.config
                || h.captured_at_ns() != stored.at || h.delivery_watermark() != stored.watermark as u64
            {
                return Err(chain::invalid("truth checkpoint header identity mismatch"));
            }
            let anchor: Option<i64> = conn.query_row(
                "SELECT recorded_at_ns FROM runner_journal WHERE journal_seq=?1", [stored.journal], |r| r.get(0),
            ).optional()?;
            if anchor.is_none_or(|at| at < stored.at) {
                return Err(chain::invalid("truth checkpoint journal anchor missing or earlier than capture"));
            }
            let mut stmt = conn.prepare(
                "SELECT route,instrument_id,captured_at_ns,checkpoint_json,checkpoint_digest,tick_seq \
                 FROM truth_checkpoint_lane WHERE semantic_config_hash=?1 AND tick_seq>=?2 \
                 ORDER BY route,instrument_id",
            )?;
            let lanes = stmt.query_map(params![stored.config, stored.epoch], |r| Ok((
                r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?,
                r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i64>(5)?,
            )))?.map(|row| {
                let (route, instrument, captured, json, checksum, tick) = row?;
                if digest(json.as_bytes()) != checksum {
                    return Err(chain::invalid("truth checkpoint lane checksum mismatch"));
                }
                let lane: TruthLaneCheckpoint = chain::decode(&json)?;
                lane.validate_boundary().map_err(chain::invalid)?;
                if lane.route() != route || lane.instrument() != instrument
                    || lane.semantic_config_hash() != stored.config || lane.captured_at_ns() != captured
                    || captured > stored.at || tick > stored.tick
                {
                    return Err(chain::invalid("truth checkpoint lane identity/boundary mismatch"));
                }
                Ok(lane)
            }).collect::<std::result::Result<Vec<_>, DomainError>>()?;
            if i64::try_from(lanes.len()).map_err(chain::invalid)? != stored.lanes {
                return Err(chain::invalid("truth checkpoint lane coverage is incomplete"));
            }
            Ok(Some(StoredTruthCheckpoint {
                tick_seq: u64::try_from(stored.tick).map_err(chain::invalid)?,
                journal_seq: u64::try_from(stored.journal).map_err(chain::invalid)?,
                header: h, lanes,
            }))
        })?)
    }
}
