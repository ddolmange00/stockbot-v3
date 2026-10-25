//! What the desk reads of a candidate's or a lot's record beside its machines (FIX-1025 E11,
//! runtime generation 29 — the decision tape is gone): the playbook card the runner kept for the
//! day (`candidate_day`, [`insert_day_card`]), the lot's last stop raise (`lot_note`
//! `STOP_RAISE`, [`insert_last_raise`]) and the capital action notes of a lot
//! (`manage_hold_record`, [`insert_rebase_notes`]). Rows are read by their owner's reader
//! (`stock_domain::sqlite::day_records`) where it has one; nothing is scored here.

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};
use stock_domain::sqlite::day_records::{CandidateDay, LotNote, StoredCandidateDay};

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
/// The SQLite error when the table does not read.
pub fn newest_day_card(
    conn: &Connection,
    market: &str,
    symbol: &str,
    strategy: &str,
) -> rusqlite::Result<Option<StoredCandidateDay>> {
    conn.query_row(
        "SELECT session, market, symbol, strategy, setup, grade, score_ppm, s_ppm, p_ppm, w_ppm, \
         indicators_json, scenario_json, first_seen_ns, updated_ns, last_grade, downgraded_ns \
         FROM candidate_day WHERE market = ?1 AND symbol = ?2 AND strategy = ?3 \
         ORDER BY session DESC LIMIT 1",
        params![market, symbol, strategy],
        |r| {
            Ok(StoredCandidateDay {
                row: CandidateDay {
                    session: r.get(0)?,
                    market: r.get(1)?,
                    symbol: r.get(2)?,
                    strategy: r.get(3)?,
                    setup: r.get(4)?,
                    grade: r.get(5)?,
                    score_ppm: r.get(6)?,
                    s_ppm: r.get(7)?,
                    p_ppm: r.get(8)?,
                    w_ppm: r.get(9)?,
                    indicators_json: r.get(10)?,
                    scenario_json: r.get(11)?,
                },
                first_seen_ns: r.get(12)?,
                updated_ns: r.get(13)?,
                last_grade: r.get(14)?,
                downgraded_ns: r.get(15)?,
            })
        },
    )
    .optional()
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
        "fell_to": stored.last_grade,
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
    found: rusqlite::Result<Option<StoredCandidateDay>>,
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
const REBASE_NOTES_CAP: i64 = 20;

/// `rebase_notes` of a position row: the lot's [`REBASE_NOTE_CODES`] records in
/// `manage_hold_record`, newest first, `{code, decided_at, text}` — `text` is the sentence
/// management stated (`detail_json.text`: the action id, the line before and after, or what was
/// dropped). An empty list = none recorded; a read that fails is `null` and why.
pub fn insert_rebase_notes(map: &mut Map<String, Value>, conn: &Connection, position_id: &str) {
    let read = || -> rusqlite::Result<Vec<Value>> {
        let mut statement = conn.prepare(
            "SELECT reason, decided_at_ns, detail_json FROM manage_hold_record \
             WHERE position_id = ?1 AND reason IN (?2, ?3) \
             ORDER BY decided_at_ns DESC, ordinal DESC LIMIT ?4",
        )?;
        let rows = statement.query_map(
            params![
                position_id,
                REBASE_NOTE_CODES[0],
                REBASE_NOTE_CODES[1],
                REBASE_NOTES_CAP
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                ))
            },
        )?;
        rows.map(|row| {
            row.map(|(code, at, detail)| {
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
        })
        .collect()
    };
    match read() {
        Ok(notes) => {
            map.insert("rebase_notes".into(), Value::Array(notes));
        }
        Err(error) => {
            map.insert("rebase_notes".into(), Value::Null);
            map.insert(
                "rebase_notes_blank_reason".into(),
                blank::error(
                    "로트의 관리 기록을 읽지 못함 — 자본 행위 재기준 알림을 읽지 못함",
                    "runtime.sqlite manage_hold_record",
                    &error.to_string(),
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
        let mut map = Map::new();
        insert_rebase_notes(&mut map, &conn, "P1");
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
        insert_rebase_notes(&mut none, &conn, "P3");
        assert_eq!(none["rebase_notes"], json!([]));
        let empty = Connection::open_in_memory().unwrap();
        let mut failed = Map::new();
        insert_rebase_notes(&mut failed, &empty, "P1");
        assert_eq!(failed["rebase_notes"], Value::Null);
        assert!(failed["rebase_notes_blank_reason"].is_object());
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
