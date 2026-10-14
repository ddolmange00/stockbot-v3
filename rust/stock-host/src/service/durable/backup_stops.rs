//! The live venue's backup-stop ledger on execd's own writer
//! (`execution.sqlite` `toss_backup_stops`, safety audit CRIT-1): one row per
//! (account, symbol), written before each conditional write
//! (`execution::toss_venue::backup`). The runtime's file has no such table and
//! is refused by name.

use rusqlite::params;
use stock_domain::numeric::{Price, Qty};
use stock_runtime::lifecycle::ServiceKind;

use super::{DurableExecution, invalid};
use crate::execution::toss_venue::{BackupState, BackupStop};
use crate::service::{HostError, Result, Time};

impl DurableExecution {
    fn backup_owner(&self) -> Result<()> {
        if self.kind != ServiceKind::Execd {
            return Err(HostError::Contract("the backup-stop ledger is execd's own"));
        }
        Ok(())
    }

    /// Writes `stop` of `account_id` as it stands now (inserted or replaced).
    pub fn put_backup_stop(
        &mut self,
        account_id: &str,
        stop: &BackupStop,
        now: Time,
    ) -> Result<()> {
        self.backup_owner()?;
        self.writer.write_transaction(|tx| {
            tx.execute(
                "INSERT INTO toss_backup_stops (account_id, symbol, instrument_id, state, \
                 conditional_id, client_order_id, qty_raw, qty_scale, trigger_raw, trigger_scale, \
                 expire_date, sent_at_ns, updated_at_ns) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13) \
                 ON CONFLICT (account_id, symbol) DO UPDATE SET \
                 instrument_id = excluded.instrument_id, state = excluded.state, \
                 conditional_id = excluded.conditional_id, \
                 client_order_id = excluded.client_order_id, qty_raw = excluded.qty_raw, \
                 qty_scale = excluded.qty_scale, trigger_raw = excluded.trigger_raw, \
                 trigger_scale = excluded.trigger_scale, expire_date = excluded.expire_date, \
                 sent_at_ns = excluded.sent_at_ns, updated_at_ns = excluded.updated_at_ns",
                params![
                    account_id,
                    stop.symbol,
                    stop.instrument,
                    stop.state.code(),
                    stop.conditional_id,
                    stop.client_order_id,
                    stop.qty.raw(),
                    i64::from(stop.qty.scale()),
                    stop.trigger.raw(),
                    i64::from(stop.trigger.scale()),
                    stop.expire_date,
                    stop.sent_at_ns,
                    now.unix_ns,
                ],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// Removes `symbol`'s row of `account_id`.
    pub fn remove_backup_stop(&mut self, account_id: &str, symbol: &str) -> Result<()> {
        self.backup_owner()?;
        self.writer.write_transaction(|tx| {
            tx.execute(
                "DELETE FROM toss_backup_stops WHERE account_id = ?1 AND symbol = ?2",
                params![account_id, symbol],
            )?;
            Ok(())
        })?;
        Ok(())
    }

    /// Every row of `account_id`, by symbol. A row that does not read is an
    /// error: a ledger that cannot be read seats nothing (and writes nothing).
    pub fn backup_stops(&self, account_id: &str) -> Result<Vec<BackupStop>> {
        self.backup_owner()?;
        Ok(self.writer.read(|conn| {
            let mut stmt = conn.prepare(
                "SELECT symbol, instrument_id, state, conditional_id, client_order_id, qty_raw, \
                 qty_scale, trigger_raw, trigger_scale, expire_date, sent_at_ns, updated_at_ns \
                 FROM toss_backup_stops WHERE account_id = ?1 ORDER BY symbol",
            )?;
            let rows = stmt
                .query_map([account_id], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, String>(4)?,
                        (r.get::<_, i64>(5)?, r.get::<_, i64>(6)?),
                        (r.get::<_, i64>(7)?, r.get::<_, i64>(8)?),
                        r.get::<_, String>(9)?,
                        r.get::<_, i64>(10)?,
                        r.get::<_, i64>(11)?,
                    ))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut stops = Vec::with_capacity(rows.len());
            for (
                symbol,
                instrument,
                state,
                conditional_id,
                client_order_id,
                (qty_raw, qty_scale),
                (trigger_raw, trigger_scale),
                expire_date,
                sent_at_ns,
                at_ns,
            ) in rows
            {
                let scale = |value: i64| {
                    u8::try_from(value).map_err(|_| invalid("a backup-stop scale is out of range"))
                };
                stops.push(BackupStop {
                    symbol,
                    instrument,
                    state: BackupState::parse(&state)
                        .ok_or_else(|| invalid("a backup-stop state this build does not know"))?,
                    conditional_id,
                    client_order_id,
                    qty: Qty::new(qty_raw, scale(qty_scale)?)?,
                    trigger: Price::new(trigger_raw, scale(trigger_scale)?)?,
                    expire_date,
                    sent_at_ns,
                    at_ns,
                });
            }
            Ok(stops)
        })?)
    }
}
