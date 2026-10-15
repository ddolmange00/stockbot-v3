//! The judgment layer's display, `judge_view` (runtime.sqlite generation 26, judgment-layer design
//! §14-2 G13, `stock-domain/migrations/judge_view.sql`): the one read of it — what a restarted
//! runner continues from and what the desk builds its reader on — and the rows a tick's
//! transaction replaces (`commit_tick`).
//!
//! The JSON columns are written from [`serde_json::Value`]s, whose objects keep their keys sorted,
//! so one statement is one byte string: a replay compares rows.

use rusqlite::{Connection, Transaction, params};
use stock_domain::error::DomainError;

use crate::execution::{
    self as chain, JudgeEntityKind, JudgeLastDecision, JudgeViewRow, JudgeViewSubject,
};

const COLUMNS: &str = "entity_kind, entity_id, account_id, instrument_id, machine, state, \
     state_args_json, memory_json, last_row, last_owner, last_code, last_truth_json, last_at_ns, \
     waiting_json, table_hash, decided_at_ns";

/// Every `judge_view` row — only `account_id`'s when it names one — by entity kind, entity id and
/// machine (the primary key's order). Read-only: the desk opens its own read-only connection and
/// calls this on it.
///
/// # Errors
///
/// A storage failure, or a row its own CHECKs should have kept out (an unknown entity kind,
/// a JSON column that does not parse, a last decision in part).
pub(crate) fn read(
    conn: &Connection,
    account_id: Option<&str>,
) -> Result<Vec<JudgeViewRow>, DomainError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM judge_view WHERE ?1 IS NULL OR account_id = ?1 \
         ORDER BY entity_kind, entity_id, machine"
    ))?;
    let rows = stmt
        .query_map([account_id], raw)?
        .collect::<rusqlite::Result<Vec<Raw>>>()?;
    rows.into_iter().map(Raw::decode).collect()
}

/// The `judge_view` rows of `instruments` — only `account_id`'s when it names one — in [`read`]'s
/// order: what the desk draws of the instruments it shows, read on `ix_judge_view_instrument`
/// rather than the whole table (84, G13). No instrument, no row.
///
/// # Errors
///
/// As [`read`]'s.
pub(crate) fn read_instruments(
    conn: &Connection,
    account_id: Option<&str>,
    instruments: &[&str],
) -> Result<Vec<JudgeViewRow>, DomainError> {
    if instruments.is_empty() {
        return Ok(Vec::new());
    }
    let listed = serde_json::to_string(instruments)
        .map_err(|error| chain::invalid(format!("judge_view instruments: {error}")))?;
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM judge_view \
         WHERE instrument_id IN (SELECT value FROM json_each(?2)) \
           AND (?1 IS NULL OR account_id = ?1) \
         ORDER BY entity_kind, entity_id, machine"
    ))?;
    let rows = stmt
        .query_map(params![account_id, listed], raw)?
        .collect::<rusqlite::Result<Vec<Raw>>>()?;
    rows.into_iter().map(Raw::decode).collect()
}

/// One stored row's columns, in [`COLUMNS`]' order.
fn raw(r: &rusqlite::Row<'_>) -> rusqlite::Result<Raw> {
    Ok(Raw {
        entity_kind: r.get(0)?,
        entity_id: r.get(1)?,
        account_id: r.get(2)?,
        instrument_id: r.get(3)?,
        machine: r.get(4)?,
        state: r.get(5)?,
        state_args: r.get(6)?,
        memory: r.get(7)?,
        last_row: r.get(8)?,
        last_owner: r.get(9)?,
        last_code: r.get(10)?,
        last_truth: r.get(11)?,
        last_at_ns: r.get(12)?,
        waiting: r.get(13)?,
        table_hash: r.get(14)?,
        decided_at_ns: r.get(15)?,
    })
}

/// One stored row, before its columns are parsed.
struct Raw {
    entity_kind: String,
    entity_id: String,
    account_id: String,
    instrument_id: String,
    machine: String,
    state: String,
    state_args: String,
    memory: String,
    last_row: Option<String>,
    last_owner: Option<String>,
    last_code: Option<String>,
    last_truth: Option<String>,
    last_at_ns: Option<i64>,
    waiting: String,
    table_hash: String,
    decided_at_ns: i64,
}

impl Raw {
    fn decode(self) -> Result<JudgeViewRow, DomainError> {
        let entity_kind = JudgeEntityKind::from_code(&self.entity_kind).ok_or_else(|| {
            chain::invalid(format!("judge_view entity kind `{}`", self.entity_kind))
        })?;
        let json = |column: &str, text: &str| -> Result<serde_json::Value, DomainError> {
            serde_json::from_str(text)
                .map_err(|error| chain::invalid(format!("judge_view {column}: {error}")))
        };
        let last = match (
            self.last_row,
            self.last_owner,
            self.last_code,
            self.last_truth,
            self.last_at_ns,
        ) {
            (None, None, None, None, None) => None,
            (Some(row), Some(owner), Some(code), Some(truth), Some(at_ns)) => {
                Some(JudgeLastDecision {
                    row,
                    owner,
                    code,
                    truth: json("last_truth_json", &truth)?,
                    at_ns,
                })
            }
            _ => {
                return Err(chain::invalid(format!(
                    "judge_view {}/{} {}: a last decision in part",
                    self.entity_kind, self.entity_id, self.machine
                )));
            }
        };
        Ok(JudgeViewRow {
            entity_kind,
            state_args: json("state_args_json", &self.state_args)?,
            memory: json("memory_json", &self.memory)?,
            waiting: json("waiting_json", &self.waiting)?,
            entity_id: self.entity_id,
            account_id: self.account_id,
            instrument_id: self.instrument_id,
            machine: self.machine,
            state: self.state,
            last,
            table_hash: self.table_hash,
            decided_at_ns: self.decided_at_ns,
        })
    }
}

/// A row judged for its tick: its JSON columns as they are written.
pub(super) struct Encoded<'a> {
    row: &'a JudgeViewRow,
    state_args: String,
    memory: String,
    waiting: String,
    truth: Option<String>,
}

/// Whether `text` is 1 to `max` characters (SQLite's `length` on text).
fn sized(text: &str, max: usize) -> bool {
    (1..=max).contains(&text.chars().count())
}

/// A machine id or a registry owner: `[a-z0-9_.]`, 1 to 64 characters.
fn table_id(text: &str) -> bool {
    sized(text, 64)
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// `row` held to the table's contract (`judge_view.sql`) — so a row the CHECKs would refuse is
/// the tick's refusal, before its transaction — and its JSON columns encoded.
pub(super) fn encode(row: &JudgeViewRow) -> Result<Encoded<'_>, &'static str> {
    if !sized(&row.entity_id, 512) {
        return Err("a judge_view row's entity id is 1 to 512 characters");
    }
    if !sized(&row.account_id, 128) || !sized(&row.instrument_id, 128) {
        return Err("a judge_view row names its account and instrument");
    }
    if !table_id(&row.machine) {
        return Err("a judge_view machine is spelt as a table id");
    }
    if !sized(&row.state, 64) {
        return Err("a judge_view state is 1 to 64 characters");
    }
    if !row.state_args.is_object() || !row.memory.is_object() || !row.waiting.is_array() {
        return Err("a judge_view row's arguments and memory are objects, its waits an array");
    }
    if row.table_hash.len() != 64
        || !row
            .table_hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("a judge_view table hash is 64 lower-case hex digits");
    }
    if row.decided_at_ns < 0 {
        return Err("a judge_view row's instant is not negative");
    }
    let truth = match &row.last {
        None => None,
        Some(last) => {
            if !sized(&last.row, 128)
                || !table_id(&last.owner)
                || !sized(&last.code, 128)
                || !last
                    .code
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'<' | b'>'))
                || !last.truth.is_object()
                || last.at_ns < 0
            {
                return Err("a judge_view row's last decision is not of its contract");
            }
            Some(last.truth.to_string())
        }
    };
    Ok(Encoded {
        row,
        state_args: row.state_args.to_string(),
        memory: row.memory.to_string(),
        waiting: row.waiting.to_string(),
        truth,
    })
}

/// Whether `row` is of the table's contract ([`encode`]'s checks): the runner states a lot one of
/// whose rows is not as unstated (`JUDGE_VIEW_UNSTATED`) rather than hand the tick a row its
/// commit refuses whole (safety audit #7 2.7, lead 6e 10-15); the commit stays strict.
///
/// # Errors
///
/// What of the contract the row breaks.
pub(crate) fn check(row: &JudgeViewRow) -> Result<(), &'static str> {
    encode(row).map(|_| ())
}

/// Replaces every stored row of `subject`'s entity with `rows`, inside the tick's transaction.
pub(super) fn replace(
    tx: &Transaction<'_>,
    subject: &JudgeViewSubject,
    rows: &[Encoded<'_>],
) -> Result<(), DomainError> {
    tx.execute(
        "DELETE FROM judge_view WHERE entity_kind = ?1 AND entity_id = ?2",
        params![subject.entity_kind.code(), subject.entity_id],
    )?;
    for encoded in rows {
        let row = encoded.row;
        let last = row.last.as_ref();
        tx.execute(
            &format!(
                "INSERT INTO judge_view ({COLUMNS}) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)"
            ),
            params![
                row.entity_kind.code(),
                row.entity_id,
                row.account_id,
                row.instrument_id,
                row.machine,
                row.state,
                encoded.state_args,
                encoded.memory,
                last.map(|last| last.row.as_str()),
                last.map(|last| last.owner.as_str()),
                last.map(|last| last.code.as_str()),
                encoded.truth,
                last.map(|last| last.at_ns),
                encoded.waiting,
                row.table_hash,
                row.decided_at_ns,
            ],
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;
    use serde_json::json;

    use super::{check, encode, read, read_instruments, replace};
    use crate::execution::{JudgeEntityKind, JudgeLastDecision, JudgeViewRow, JudgeViewSubject};

    fn row(entity: &str, account: &str, instrument: &str) -> JudgeViewRow {
        JudgeViewRow {
            entity_kind: JudgeEntityKind::Lot,
            entity_id: entity.to_owned(),
            account_id: account.to_owned(),
            instrument_id: instrument.to_owned(),
            machine: "pm".to_owned(),
            state: "Live".to_owned(),
            state_args: json!({}),
            memory: json!({ "values": {}, "frozen": {}, "recorded": {} }),
            last: None,
            waiting: json!([]),
            table_hash: "a".repeat(64),
            decided_at_ns: 1,
        }
    }

    /// 84 (G13): the desk reads the rows of the instruments it shows — an account's when it
    /// names one — in `read`'s order, on the instrument index; no instrument, no row.
    #[test]
    fn the_rows_of_named_instruments_are_read_alone() {
        let mut conn = Connection::open_in_memory().expect("memory");
        conn.execute_batch(stock_domain::sqlite::JUDGE_VIEW_DDL)
            .expect("the generation-26 table");
        let rows = [
            row("lot-a", "KR-1", "KRX:005930"),
            row("lot-b", "KR-1", "KRX:000660"),
            row("lot-c", "KR-2", "KRX:005930"),
        ];
        let tx = conn.transaction().expect("transaction");
        for stated in &rows {
            let subject = JudgeViewSubject {
                entity_kind: JudgeEntityKind::Lot,
                entity_id: stated.entity_id.clone(),
                rows: vec![stated.clone()],
            };
            let encoded = vec![encode(stated).expect("of the contract")];
            replace(&tx, &subject, &encoded).expect("written");
        }
        tx.commit().expect("committed");
        let ids = |rows: Vec<JudgeViewRow>| -> Vec<String> {
            rows.into_iter().map(|row| row.entity_id).collect()
        };
        assert_eq!(
            ids(read_instruments(&conn, None, &["KRX:005930"]).expect("read")),
            ["lot-a", "lot-c"]
        );
        assert_eq!(
            ids(
                read_instruments(&conn, Some("KR-1"), &["KRX:005930", "KRX:000660"]).expect("read")
            ),
            ["lot-a", "lot-b"]
        );
        assert!(read_instruments(&conn, None, &[]).expect("read").is_empty());
        assert_eq!(ids(read(&conn, None).expect("read")).len(), 3);
        let indexes: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'index' \
                 AND tbl_name = 'judge_view' AND sql IS NOT NULL ORDER BY name",
            )
            .expect("master")
            .query_map([], |r| r.get(0))
            .expect("indexes")
            .collect::<rusqlite::Result<_>>()
            .expect("names");
        assert_eq!(
            indexes,
            ["ix_judge_view_account", "ix_judge_view_instrument"]
        );
    }

    /// Safety audit #7 2.7 (lead 6e 10-15): `check` holds a row to the contract the commit
    /// does — a last decision whose code is no code fails it, the same row with a code passes.
    #[test]
    fn a_row_off_the_contract_fails_its_check() {
        let mut decided = row("lot-a", "KR-1", "KRX:005930");
        decided.last = Some(JudgeLastDecision {
            row: "g9".to_owned(),
            owner: "pm".to_owned(),
            code: "HOLD".to_owned(),
            truth: json!({}),
            at_ns: 1,
        });
        assert_eq!(check(&decided), Ok(()));
        if let Some(last) = decided.last.as_mut() {
            last.code = "NOT A CODE".to_owned();
        }
        assert_eq!(
            check(&decided),
            Err("a judge_view row's last decision is not of its contract")
        );
    }
}
