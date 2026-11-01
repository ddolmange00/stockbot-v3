//! What the desk reads of a candidate's or a lot's record beside its machines (FIX-1025 E11,
//! runtime generation 29 — the decision tape is gone): the playbook card the runner kept for the
//! day (`candidate_day`, [`insert_day_card`]), the lot's last stop raise (`lot_note`
//! `STOP_RAISE`, [`insert_last_raise`]) and the capital action notes of a lot
//! (`manage_hold_record`, [`insert_rebase_notes`]). Rows are read by their owner's reader
//! (`stock_domain::sqlite::day_records`) where it has one; nothing is scored here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use stock_domain::error::DomainError;
use stock_domain::sqlite::day_records::{self, LotNote, StoredCandidateDay};

use super::{at_ns, at_value};
use crate::surface_http::blank;

/// A ppm figure as the 0..1 number the card's contract states.
fn ratio(ppm: u32) -> f64 {
    f64::from(ppm) / 1_000_000.0
}

/// The newest `candidate_day` row of `symbol` (the runner's instrument id) under `strategy`
/// (`ID@VERSION`) in `market`, any session — the card the runner last kept for it.
///
/// # Errors
///
/// The store's error when the table does not read.
pub fn newest_day_card(
    conn: &Connection,
    market: &str,
    symbol: &str,
    strategy: &str,
) -> Result<Option<StoredCandidateDay>, DomainError> {
    day_records::newest_candidate_day(conn, market, symbol, strategy)
}

/// One card row of `indicators_json` (`composition::day_book` `indicator`) as the score card's
/// `per_indicator` row: `f` and `weight` as 0..1 numbers, the status as written, a `STATED`
/// row's state code and a `COUNTED_IN_STORY` row's story item.
fn indicator_row(row: &Value) -> Option<Value> {
    let ppm = |key: &str| {
        row.get(key)
            .and_then(Value::as_u64)
            .map(|v| v as f64 / 1_000_000.0)
    };
    let status = row.get("status")?.as_str()?;
    let code = row.get("code").and_then(Value::as_str);
    Some(json!({
        "group": row.get("group").cloned().unwrap_or(Value::Null),
        "id": row.get("id")?.as_str()?,
        "f": ppm("f_ppm"),
        "weight": ppm("weight_ppm"),
        "status": status,
        "state": (status == "STATED").then_some(code).flatten(),
        "counted_in": (status == "COUNTED_IN_STORY").then_some(code).flatten(),
    }))
}

/// `score_card` of a day row (`ScoreCard` contract, `ui/desk` `scoreCard.ts`): the setup's
/// table, the session and when the row was written, the playbook rows, `C` with its basis, `P`,
/// the grade — and `S` with `w` in words (the day row keeps no story context or coverage).
pub fn day_card(stored: &StoredCandidateDay) -> Value {
    let row = &stored.row;
    let rows: Vec<Value> = serde_json::from_str::<Value>(&row.indicators_json)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let card_of = |card: &str| -> Vec<Value> {
        rows.iter()
            .filter(|r| r.get("card").and_then(Value::as_str) == Some(card))
            .filter_map(indicator_row)
            .collect()
    };
    let combined = row.s_ppm.is_some();
    let mut card = json!({
        "basis": "CANDIDATE_DAY",
        "session": row.session,
        "playbook": row.setup,
        "decided_at": at_ns(stored.updated_ns),
        "first_seen_at": at_ns(stored.first_seen_ns),
        "per_indicator": card_of("P"),
        "score": ratio(row.score_ppm),
        "score_basis": if combined { "COMBINED" } else { "PLAYBOOK_ONLY" },
        "score_label": if combined { "C(스토리 w · 플레이북)" } else { "P(플레이북)" },
        "playbook_score": row.p_ppm.map(ratio),
        "story": null,
        "grade": row.grade,
        // A fall to C or D (`last_grade`) is no candidate grade shown (2026-10-26): the letter
        // stays out, the fall is its instant and its reason.
        "fell_to": null,
        "fell_at": at_value(stored.downgraded_ns),
    });
    let story_items = card_of("S").len();
    blank::reason_nulls(&mut card, |key| match key {
        "playbook_score" => blank::not_applicable(
            "러너 일일 기록에 플레이북 점수 P 가 없음 — 아는 플레이북 지표 없음",
        ),
        "story" => blank::not_applicable(match (row.s_ppm, row.w_ppm) {
            (Some(s), Some(w)) => format!(
                "러너 일일 기록은 스토리 점수 S {:.2} · 가중 w {:.2} 와 항목 {story_items}개만 싣고 맥락·범위는 싣지 않음",
                ratio(s),
                ratio(w)
            ),
            _ => "이 카드에는 스토리 점수가 없음 — 점수 = 플레이북 점수 P".to_owned(),
        }),
        "fell_to" if stored.last_grade.is_some() => blank::not_applicable(
            "그날 A·B 에서 진입 등급 밖으로 내려감 — 진입 후보 등급이 아니라 내려간 등급은 싣지 않음(시각 = fell_at)",
        ),
        "fell_at" if stored.last_grade.is_some() => blank::unjudgeable(
            "내려간 시각이 러너 기록에 없거나 RFC 3339 로 쓸 수 없음",
            "runtime.sqlite candidate_day downgraded_ns",
            "값 없음",
        ),
        "fell_to" | "fell_at" => blank::not_applicable("그날 A·B 등급에서 내려가지 않음"),
        _ => blank::not_applicable("러너 일일 기록에 이 칸이 없음"),
    });
    card
}

/// `score_card` of a candidate or a lot (§15, FIX-1025 E11): the runner's newest day row of the
/// name under its package ([`newest_day_card`] → [`day_card`]), or `null` and why — the table
/// does not read, or the runner kept no A/B row for it (a C/D card or no card keeps none).
pub fn insert_day_card(
    map: &mut Map<String, Value>,
    found: Result<Option<StoredCandidateDay>, DomainError>,
) {
    let why = match found {
        Ok(Some(stored)) => {
            map.insert("score_card".into(), day_card(&stored));
            return;
        }
        Ok(None) => blank::not_applicable(
            "러너 일일 후보 기록에 이 종목·패키지의 A·B 행이 없음 — 러너는 A·B 카드만 행으로 남김(C·D 는 이름만)",
        ),
        Err(error) => blank::error(
            "러너 일일 후보 기록을 읽지 못함",
            "runtime.sqlite candidate_day",
            &error.to_string(),
            None,
        ),
    };
    map.insert("score_card".into(), Value::Null);
    map.insert("score_card_blank_reason".into(), why);
}

/// `last_raise` of a position row (§15, FIX-1025 E11): the lot's newest `STOP_RAISE` note
/// (`lot_note`, read by its owner) — `{code (its rule), decided_at, link_id (the note's key),
/// level, text}` — or `null` and why: none written for the lot, or the table does not read.
pub fn insert_last_raise(map: &mut Map<String, Value>, notes: Result<Vec<LotNote>, String>) {
    let why = match notes {
        Ok(notes) => {
            if let Some(note) = notes
                .iter()
                .filter(|n| n.kind == "STOP_RAISE")
                .max_by_key(|n| n.at_ns)
            {
                let values: Value = serde_json::from_str(&note.values_json).unwrap_or(Value::Null);
                let mut raise = json!({
                    "code": note.rule,
                    "decided_at": at_ns(note.at_ns),
                    "link_id": format!("{}:{}@{}", note.lot_id, note.kind, note.at_ns),
                    "level": values.get("level").and_then(Value::as_str),
                    "text": note.text,
                });
                blank::reason_nulls(&mut raise, |_| {
                    blank::not_applicable("러너 손절 상향 기록에 올린 가격이 없음")
                });
                map.insert("last_raise".into(), raise);
                return;
            }
            blank::not_applicable(
                "로트 기록에 이 로트의 손절 상향 행이 없음 — 손절을 올린 적이 없거나, 이 러너 빌드가 관리 단계에서 로트 기록을 아직 쓰지 않음",
            )
        }
        Err(error) => blank::error(
            "로트 기록을 읽지 못함",
            "runtime.sqlite lot_note",
            &error,
            None,
        ),
    };
    map.insert("last_raise".into(), Value::Null);
    map.insert("last_raise_blank_reason".into(), why);
}

/// The capital-action records a person must see (T1.7, `ManageMemory::rebased`): their
/// take-profit line moved to the new basis or gone (`HUMAN_TP_REBASED`), and the management
/// memories that could not be priced on it (`PM_REBASE_MEMORY_DROPPED`).
pub const REBASE_NOTE_CODES: [&str; 2] = ["HUMAN_TP_REBASED", "PM_REBASE_MEMORY_DROPPED"];

/// The newest rebase notes a row carries — a lot meets few capital actions.
const REBASE_NOTES_CAP: usize = 20;

/// The past reaches a kept [`RebaseIndex`] remembers: a read whose snapshot is older than the
/// newest reach (a concurrent answer's) checks its rows at the newest one at or before it.
const REACHES_KEPT: usize = 64;

/// One [`REBASE_NOTE_CODES`] row of `manage_hold_record` and its rowid.
#[derive(Clone, Debug)]
struct RebaseRow {
    rowid: i64,
    position_id: String,
    reason: String,
    decided_at_ns: i64,
    ordinal: i64,
    detail_json: String,
}

/// A `manage_hold_record` row's primary key `(position_id, decided_at_ns, ordinal)`: which row a
/// rowid held.
type RowKey = (String, i64, i64);

/// The capital-action rows of one runner database read so far, kept across answers
/// ([`RebaseNotes::read`]): every [`REBASE_NOTE_CODES`] row up to the newest rowid read, in rowid
/// order, and the rowids read through with the row each held (ascending, at most
/// [`REACHES_KEPT`]).
#[derive(Clone, Debug, Default)]
struct RebaseIndex {
    rows: Vec<RebaseRow>,
    reached: Vec<(i64, RowKey)>,
}

/// The capital-action notes of one runner database at one read's snapshot, by lot
/// ([`RebaseNotes::read`], shown by [`insert_rebase_notes`]).
#[derive(Clone, Debug)]
pub struct RebaseNotes {
    by_position: HashMap<String, Vec<RebaseRow>>,
    /// How the rows were read: `WHOLE` (every row up to the snapshot's newest), `TAIL` (the rows
    /// past the kept reach) or `KEPT` (none past it).
    how: &'static str,
    /// The rows read past the kept reach (`WHOLE`: every row).
    past: i64,
}

impl RebaseNotes {
    /// The [`REBASE_NOTE_CODES`] rows of `manage_hold_record` at `conn`'s snapshot — once per
    /// answer, for all its lots.
    ///
    /// DESK-1101-RUN P0-9 (serve log 2026-11-01: the portfolio's `notes` part 1.8–3.2 s a read,
    /// up to 11.8 s): the reader before this one asked each lot for its notes, and the primary
    /// key orders a lot's rows without their reason, so each lot's query fetched every hold row
    /// of the lot to test it — 21,392 rows for the KR account's 13 lots and 12,218 for the US
    /// account's 17 (`pre-deploy-20261101a` runtime.sqlite; no note among them), every answer, on
    /// a connection opened cold for the answer.
    ///
    /// The table is append-only (`manage_hold_record_no_update` / `_no_delete`), so a rowid read
    /// stays the row it was and the rows past the newest rowid read are the rows appended since:
    /// the notes are kept per database file and each read reads only the rows past the kept
    /// reach. The kept rows are trusted only while the row at a kept reach is the row it was (its
    /// primary key) — another file at the same path, a rebuilt table, a renumbering `VACUUM` —
    /// else every row is read again. A snapshot older than the newest reach (a concurrent
    /// answer's) shows the kept rows up to its own newest rowid, checked at the newest kept reach
    /// at or before it. A database with no file (in memory) is read whole each time.
    ///
    /// # Errors
    ///
    /// The store's error when the table does not read; nothing kept is shown past it.
    pub fn read(conn: &Connection) -> rusqlite::Result<RebaseNotes> {
        let last: Option<i64> =
            conn.query_row("SELECT max(rowid) FROM manage_hold_record", [], |r| {
                r.get(0)
            })?;
        let Some(last) = last else {
            return Ok(RebaseNotes::of(&[], i64::MIN, "WHOLE", 0));
        };
        let Some(slot) = rebase_slot(conn) else {
            let index = whole_index(conn, last)?;
            return Ok(RebaseNotes::of(&index.rows, last, "WHOLE", last));
        };
        let mut kept = slot.lock().unwrap_or_else(PoisonError::into_inner);
        let (fresh, how, past) = match kept.as_ref() {
            None => (Some(whole_index(conn, last)?), "WHOLE", last),
            Some(index) => match index.reached.last() {
                Some((reach, key)) if last >= *reach => {
                    if key_at(conn, *reach)?.as_ref() != Some(key) {
                        (Some(whole_index(conn, last)?), "WHOLE", last)
                    } else if last == *reach {
                        (None, "KEPT", 0)
                    } else if let Some(key) = key_at(conn, last)? {
                        let mut next = index.clone();
                        next.rows.extend(rebase_rows(conn, *reach, last)?);
                        next.reached.push((last, key));
                        let over = next.reached.len().saturating_sub(REACHES_KEPT);
                        next.reached.drain(..over);
                        (Some(next), "TAIL", last - *reach)
                    } else {
                        // No row at the snapshot's newest rowid to reach to (never, as rows are
                        // not deleted): every row, and nothing to extend from.
                        (Some(whole_index(conn, last)?), "WHOLE", last)
                    }
                }
                _ => match index.reached.iter().rev().find(|(at, _)| *at <= last) {
                    Some((at, key)) if key_at(conn, *at)?.as_ref() == Some(key) => {
                        (None, "KEPT", 0)
                    }
                    _ => (Some(whole_index(conn, last)?), "WHOLE", last),
                },
            },
        };
        if let Some(fresh) = fresh {
            *kept = Some(fresh);
        }
        let rows = kept.as_ref().map_or(&[][..], |index| index.rows.as_slice());
        Ok(RebaseNotes::of(rows, last, how, past))
    }

    /// The notes of `rows` up to rowid `last`, by lot.
    fn of(rows: &[RebaseRow], last: i64, how: &'static str, past: i64) -> RebaseNotes {
        let mut by_position: HashMap<String, Vec<RebaseRow>> = HashMap::new();
        for row in rows.iter().filter(|row| row.rowid <= last) {
            by_position
                .entry(row.position_id.clone())
                .or_default()
                .push(row.clone());
        }
        RebaseNotes {
            by_position,
            how,
            past,
        }
    }

    /// How the read went, for a slow answer's `blocking::Parts` note: `{how, past, notes}`.
    pub fn trace(&self) -> Value {
        let notes: usize = self.by_position.values().map(Vec::len).sum();
        json!({"how": self.how, "past": self.past, "notes": notes})
    }

    /// The `rebase_notes` of lot `position_id`: newest first (decision instant, then its place in
    /// the tick), at most [`REBASE_NOTES_CAP`].
    fn of_lot(&self, position_id: &str) -> Vec<Value> {
        let mut rows: Vec<&RebaseRow> = self
            .by_position
            .get(position_id)
            .map(|rows| rows.iter().collect())
            .unwrap_or_default();
        rows.sort_by_key(|row| std::cmp::Reverse((row.decided_at_ns, row.ordinal)));
        rows.into_iter()
            .take(REBASE_NOTES_CAP)
            .map(|row| {
                let text = serde_json::from_str::<Value>(&row.detail_json)
                    .ok()
                    .and_then(|detail| detail["text"].as_str().map(str::to_owned));
                let at = at_value(Some(row.decided_at_ns));
                let mut note = json!({"code": row.reason, "decided_at": at, "text": text});
                blank::reason_nulls(&mut note, |_| {
                    blank::unjudgeable(
                        "관리 기록에 문장(detail_json.text)이 없음",
                        "runtime.sqlite manage_hold_record detail_json",
                        "칸 없음",
                    )
                });
                note
            })
            .collect()
    }
}

/// The kept [`RebaseIndex`] slot of `conn`'s database file, `None` for a database with none.
fn rebase_slot(conn: &Connection) -> Option<Arc<Mutex<Option<RebaseIndex>>>> {
    type Slots = Mutex<HashMap<PathBuf, Arc<Mutex<Option<RebaseIndex>>>>>;
    static SLOTS: OnceLock<Slots> = OnceLock::new();
    let path = conn.path().filter(|path| !path.is_empty())?;
    Some(Arc::clone(
        SLOTS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(PathBuf::from(path))
            .or_default(),
    ))
}

/// Every [`REBASE_NOTE_CODES`] row up to rowid `last`, with `last` as the reach.
fn whole_index(conn: &Connection, last: i64) -> rusqlite::Result<RebaseIndex> {
    Ok(RebaseIndex {
        rows: rebase_rows(conn, i64::MIN, last)?,
        reached: key_at(conn, last)?
            .map(|key| vec![(last, key)])
            .unwrap_or_default(),
    })
}

/// The [`REBASE_NOTE_CODES`] rows past rowid `after` up to rowid `last`, in rowid order — a range
/// of the table's own rowid order, so only those rows are read.
fn rebase_rows(conn: &Connection, after: i64, last: i64) -> rusqlite::Result<Vec<RebaseRow>> {
    let mut statement = conn.prepare(
        "SELECT rowid, position_id, reason, decided_at_ns, ordinal, detail_json \
         FROM manage_hold_record WHERE rowid > ?1 AND rowid <= ?2 AND reason IN (?3, ?4) \
         ORDER BY rowid",
    )?;
    let rows = statement.query_map(
        params![after, last, REBASE_NOTE_CODES[0], REBASE_NOTE_CODES[1]],
        |row| {
            Ok(RebaseRow {
                rowid: row.get(0)?,
                position_id: row.get(1)?,
                reason: row.get(2)?,
                decided_at_ns: row.get(3)?,
                ordinal: row.get(4)?,
                detail_json: row.get(5)?,
            })
        },
    )?;
    rows.collect()
}

/// The primary key of the row at `rowid`, `None` when no row has it.
fn key_at(conn: &Connection, rowid: i64) -> rusqlite::Result<Option<RowKey>> {
    conn.query_row(
        "SELECT position_id, decided_at_ns, ordinal FROM manage_hold_record WHERE rowid = ?1",
        [rowid],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
}

/// `rebase_notes` of a position row: the lot's [`REBASE_NOTE_CODES`] records in
/// `manage_hold_record` (`notes`, read once for the answer: [`RebaseNotes::read`]), newest first,
/// `{code, decided_at, text}` — `text` is the sentence management stated (`detail_json.text`: the
/// action id, the line before and after, or what was dropped). An empty list = none recorded; a
/// read that failed is `null` and why.
pub fn insert_rebase_notes(
    map: &mut Map<String, Value>,
    notes: &Result<RebaseNotes, String>,
    position_id: &str,
) {
    match notes {
        Ok(notes) => {
            map.insert(
                "rebase_notes".into(),
                Value::Array(notes.of_lot(position_id)),
            );
        }
        Err(error) => {
            map.insert("rebase_notes".into(), Value::Null);
            map.insert(
                "rebase_notes_blank_reason".into(),
                blank::error(
                    "로트의 관리 기록을 읽지 못함 — 자본 행위 재기준 알림을 읽지 못함",
                    "runtime.sqlite manage_hold_record",
                    error,
                    None,
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebase_notes_are_the_lots_capital_action_records_newest_first() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE manage_hold_record (position_id TEXT, decided_at_ns INTEGER, \
             ordinal INTEGER, cause TEXT, reason TEXT, detail_json TEXT);
             INSERT INTO manage_hold_record VALUES
              ('P1', 2000, 0, 'HUMAN_TP', 'HUMAN_TP_REBASED',
               '{\"text\": \"CA-1: the take-profit line 50000 moved to 10000 on the new basis\"}'),
              ('P1', 2000, 1, 'LATTICE', 'PM_REBASE_MEMORY_DROPPED', '{}'),
              ('P1', 1000, 0, 'HUMAN_ADD', 'RISK_BUDGET_SETTLED', '{\"text\": \"x\"}'),
              ('P2', 3000, 0, 'HUMAN_TP', 'HUMAN_TP_REBASED', '{\"text\": \"other lot\"}');",
        )
        .unwrap();
        let read = RebaseNotes::read(&conn).map_err(|error| error.to_string());
        let mut map = Map::new();
        insert_rebase_notes(&mut map, &read, "P1");
        let notes = map["rebase_notes"].as_array().unwrap();
        assert_eq!(notes.len(), 2, "another reason and another lot stay out");
        assert_eq!(notes[0]["code"], "PM_REBASE_MEMORY_DROPPED");
        assert_eq!(notes[0]["text"], Value::Null);
        assert!(notes[0]["text_blank_reason"].is_object());
        assert_eq!(notes[1]["code"], "HUMAN_TP_REBASED");
        assert!(
            notes[1]["text"]
                .as_str()
                .unwrap()
                .contains("moved to 10000")
        );
        let mut none = Map::new();
        insert_rebase_notes(&mut none, &read, "P3");
        assert_eq!(none["rebase_notes"], json!([]));
        let empty = Connection::open_in_memory().unwrap();
        let unread = RebaseNotes::read(&empty).map_err(|error| error.to_string());
        let mut failed = Map::new();
        insert_rebase_notes(&mut failed, &unread, "P1");
        assert_eq!(failed["rebase_notes"], Value::Null);
        assert!(failed["rebase_notes_blank_reason"].is_object());
    }

    /// The per-lot query the notes were read with before DESK-1101-RUN P0-9 — the oracle of
    /// [`RebaseNotes::read`]: the same `rebase_notes` for every lot at the same snapshot.
    fn per_lot_query(conn: &Connection, position_id: &str) -> Value {
        let mut statement = conn
            .prepare(
                "SELECT reason, decided_at_ns, detail_json FROM manage_hold_record \
                 WHERE position_id = ?1 AND reason IN (?2, ?3) \
                 ORDER BY decided_at_ns DESC, ordinal DESC LIMIT 20",
            )
            .unwrap();
        let rows = statement
            .query_map(
                params![position_id, REBASE_NOTE_CODES[0], REBASE_NOTE_CODES[1]],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .unwrap();
        let notes: Vec<Value> = rows
            .map(|row| {
                let (code, at, detail) = row.unwrap();
                let text = serde_json::from_str::<Value>(&detail)
                    .ok()
                    .and_then(|detail| detail["text"].as_str().map(str::to_owned));
                let mut note =
                    json!({"code": code, "decided_at": at_value(Some(at)), "text": text});
                blank::reason_nulls(&mut note, |_| {
                    blank::unjudgeable(
                        "관리 기록에 문장(detail_json.text)이 없음",
                        "runtime.sqlite manage_hold_record detail_json",
                        "칸 없음",
                    )
                });
                note
            })
            .collect();
        Value::Array(notes)
    }

    /// One hold row of `position_id` at `at` (ordinal `ordinal`) for `reason`.
    fn hold(conn: &Connection, position_id: &str, at: i64, ordinal: i64, reason: &str) {
        let detail = json!({"text": format!("{position_id} {reason} @{at}/{ordinal}")});
        conn.execute(
            "INSERT INTO manage_hold_record (position_id, account_id, instrument_id, \
             candidate_id, decided_at_ns, ordinal, cause, reason, detail_json) \
             VALUES (?1, 'KR-PAPER-1', 'KR:005930', 'C1', ?2, ?3, 'LATTICE', ?4, ?5)",
            params![position_id, at, ordinal, reason, detail.to_string()],
        )
        .unwrap();
    }

    /// Every lot's notes as the read shows them equal the per-lot query's at the same snapshot.
    fn assert_same(read: &RebaseNotes, conn: &Connection, lots: &[&str]) {
        let read = Ok(read.clone());
        for lot in lots {
            let mut map = Map::new();
            insert_rebase_notes(&mut map, &read, lot);
            assert_eq!(map["rebase_notes"], per_lot_query(conn, lot), "{lot}");
        }
    }

    /// DESK-1101-RUN P0-9: the notes are kept per database file and each read reads the rows past
    /// the kept reach — the same notes as the per-lot query at every step: the first read (every
    /// row), rows appended since (the tail: a new note shows, another reason does not, the cap of
    /// 20 holds), nothing appended (kept), a snapshot older than a concurrent read's (only its own
    /// rows) and another file at the same path (every row again).
    #[test]
    fn kept_rebase_notes_equal_the_per_lot_query() {
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("evidence-rebase-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("runtime.sqlite");
        let lots = ["P1", "P2", "P3", "P4", "P9"];
        let writer = || {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "journal_mode", "WAL").unwrap();
            conn.execute_batch(stock_domain::sqlite::MANAGE_HOLD_DDL)
                .unwrap();
            conn
        };
        let reader = || {
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
        };
        let w = writer();
        hold(&w, "P1", 1_000, 0, "HUMAN_TP_REBASED");
        hold(&w, "P1", 1_000, 1, "PM_REBASE_MEMORY_DROPPED");
        hold(&w, "P1", 1_500, 0, "CASH_SHORT");
        hold(&w, "P2", 1_200, 0, "HUMAN_TP_REBASED");
        for at in 0..25 {
            hold(&w, "P4", 2_000 + at, 0, "PM_REBASE_MEMORY_DROPPED");
            hold(&w, "P3", 2_000 + at, 0, "UNKNOWN_PASSED");
        }

        let r = reader();
        let first = RebaseNotes::read(&r).unwrap();
        assert_eq!(first.how, "WHOLE");
        assert_same(&first, &r, &lots);
        let mut p4 = Map::new();
        insert_rebase_notes(&mut p4, &Ok(first.clone()), "P4");
        assert_eq!(p4["rebase_notes"].as_array().unwrap().len(), 20, "the cap");
        assert_eq!(p4["rebase_notes"][0]["decided_at"], at_value(Some(2_024)));

        // Appended since: a note of P3 and another reason of P1.
        hold(&w, "P3", 3_000, 0, "HUMAN_TP_REBASED");
        hold(&w, "P1", 3_000, 0, "VI_ACTIVE");
        let tail = RebaseNotes::read(&r).unwrap();
        assert_eq!((tail.how, tail.past), ("TAIL", 2));
        assert_same(&tail, &r, &lots);
        let kept = RebaseNotes::read(&r).unwrap();
        assert_eq!(kept.how, "KEPT");
        assert_same(&kept, &r, &lots);

        // A snapshot between two kept reaches (its newest row read by no one yet), behind a note
        // another read has already seen: its own rows only, checked at the reach before it.
        hold(&w, "P4", 3_500, 0, "HUMAN_TP_REBASED");
        let older = reader();
        older.execute_batch("BEGIN").unwrap();
        let _: i64 = older
            .query_row("SELECT count(*) FROM manage_hold_record", [], |row| {
                row.get(0)
            })
            .unwrap();
        hold(&w, "P2", 4_000, 0, "PM_REBASE_MEMORY_DROPPED");
        let newer = RebaseNotes::read(&r).unwrap();
        assert_eq!((newer.how, newer.past), ("TAIL", 2));
        assert_same(&newer, &r, &lots);
        let behind = RebaseNotes::read(&older).unwrap();
        assert_eq!(behind.how, "KEPT");
        assert_same(&behind, &older, &lots);
        assert_eq!(per_lot_query(&older, "P2").as_array().unwrap().len(), 1);
        assert_eq!(per_lot_query(&r, "P2").as_array().unwrap().len(), 2);
        assert_eq!(
            per_lot_query(&older, "P4")[0]["decided_at"],
            at_value(Some(3_500))
        );
        older.execute_batch("COMMIT").unwrap();
        drop(older);

        // Another file at the same path (its rows at the kept reaches are other rows).
        drop((r, w));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(dir.join(format!("runtime.sqlite{suffix}")));
        }
        let w = writer();
        for at in 0..60 {
            hold(&w, "P9", 10 + at, 0, "UNKNOWN_PASSED");
        }
        hold(&w, "P9", 100, 0, "HUMAN_TP_REBASED");
        let r = reader();
        let other = RebaseNotes::read(&r).unwrap();
        assert_eq!(other.how, "WHOLE");
        assert_same(&other, &r, &lots);
        assert_eq!(per_lot_query(&r, "P1"), json!([]));
        drop((r, w));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn day_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(stock_domain::sqlite::DAY_RECORDS_DDL)
            .unwrap();
        conn
    }

    /// FIX-1025 E11: the card is the runner's newest A/B day row of the name under its package —
    /// the playbook rows in their card, C with its basis, P, the grade; S and w in words.
    #[test]
    fn the_score_card_is_the_runners_newest_day_row() {
        let conn = day_db();
        let rows = json!([
            {"card": "P", "group": "trend", "id": "ema_stack", "f_ppm": 800_000, "weight_ppm": 250_000, "status": "KNOWN"},
            {"card": "P", "group": "zone", "id": "band_above", "f_ppm": 1_000_000, "weight_ppm": 250_000, "status": "STATED", "code": "NO_BAND_ABOVE"},
            {"card": "S", "group": null, "id": "adverse_clear", "f_ppm": 1_000_000, "weight_ppm": 500_000, "status": "KNOWN"}
        ]);
        for (session, score) in [("2026-10-23", 610_000), ("2026-10-26", 720_000)] {
            conn.execute(
                "INSERT INTO candidate_day (session, market, symbol, strategy, setup, grade, score_ppm, \
                 s_ppm, p_ppm, w_ppm, indicators_json, scenario_json, first_seen_ns, updated_ns) \
                 VALUES (?1, 'KR', 'KRX:005930', 'S04@1.9.0', 'PB-BRK', 'A', ?2, 600000, 750000, 300000, ?3, NULL, 10, 20)",
                params![session, score, rows.to_string()],
            )
            .unwrap();
        }
        let mut map = Map::new();
        insert_day_card(
            &mut map,
            newest_day_card(&conn, "KR", "KRX:005930", "S04@1.9.0"),
        );
        let card = &map["score_card"];
        assert_eq!(card["session"], "2026-10-26");
        assert_eq!(card["score"], 0.72);
        assert_eq!(card["score_basis"], "COMBINED");
        assert_eq!(card["playbook_score"], 0.75);
        assert_eq!(card["grade"], "A");
        let ids: Vec<&str> = card["per_indicator"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            ["ema_stack", "band_above"],
            "the story item is not a playbook row"
        );
        assert_eq!(card["per_indicator"][1]["state"], "NO_BAND_ABOVE");
        assert!(
            card["story_blank_reason"]["text"]
                .as_str()
                .unwrap()
                .contains("S 0.60")
        );
        // No row for another package: null and why, never an empty card.
        let mut none = Map::new();
        insert_day_card(
            &mut none,
            newest_day_card(&conn, "KR", "KRX:005930", "S03S@1.5.0"),
        );
        assert_eq!(none["score_card"], Value::Null);
        assert!(none["score_card_blank_reason"].is_object());
    }

    /// FIX-1025 E11: the last raise is the lot's newest `STOP_RAISE` note, its text the runner's.
    #[test]
    fn the_last_raise_is_the_lots_newest_stop_raise_note() {
        let note = |kind: &str, at: i64, text: &str| LotNote {
            lot_id: "L1".into(),
            account_id: "KR-PAPER-1".into(),
            market: "KR".into(),
            symbol: "KRX:005930".into(),
            strategy: "S04@1.9.0".into(),
            kind: kind.into(),
            at_ns: at,
            rule: "PM_ZONE_RAISE".into(),
            text: text.into(),
            values_json: r#"{"level": "49500"}"#.into(),
        };
        let mut map = Map::new();
        insert_last_raise(
            &mut map,
            Ok(vec![
                note("ENTRY", 1, "e"),
                note("STOP_RAISE", 2, "older"),
                note("STOP_RAISE", 3, "newer"),
            ]),
        );
        assert_eq!(map["last_raise"]["text"], "newer");
        assert_eq!(map["last_raise"]["level"], "49500");
        assert_eq!(map["last_raise"]["code"], "PM_ZONE_RAISE");
        let mut none = Map::new();
        insert_last_raise(&mut none, Ok(vec![note("ENTRY", 1, "e")]));
        assert_eq!(none["last_raise"], Value::Null);
        assert!(none["last_raise_blank_reason"].is_object());
    }
}
