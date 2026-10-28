//! Golden: the Shadow runner's lifecycle state (`runtime.sqlite` generation 9,
//! `migrations/lifecycle.sql`).
//!
//! What these tests defend is one sentence: **a restart continues the run it
//! interrupted.** The runner restores from these rows, so they may not say
//! anything the kernels could not have said — for every table that is the
//! success boundary and the very next failure boundary: the vocabulary the
//! owning enum defines and one string past it, a digest and one character off
//! it, the version that follows and the ones on either side of it, the JSON
//! authority and a column that disagrees with it or a document that leaves the
//! field out, a rewrite of history and the write that is still allowed.
//!
//! The documents are minimal on purpose. They carry the fields the DDL mirrors
//! and nothing else, because `stock-domain` stores the JSON the kernels
//! (`stock-strategy`, `stock-runtime`, `stock-position`) produce and never parses
//! it; whether a document is a valid `CandidateRecordWire` or `StepItem` is the
//! kernel's refusal, not this file's. The vocabularies owned above
//! `stock-domain` are copied here from their enums (file named beside each), the
//! same copy the DDL holds — a conformance test against the enums themselves
//! needs a crate that sees both.
//!
//! Rows are written through `WriterConnection::write_transaction`, so every case
//! also runs under the writer lease and with foreign keys enforced.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::params;
use stock_domain::candidate::{CandidateState, CandidateTerminalReason};
use stock_domain::discovery::DiscoveryAxis;
use stock_domain::entry::EntryState;
use stock_domain::error::DomainError;
use stock_domain::family::Family;
use stock_domain::scenario::Horizon;

use stock_domain::sqlite::{self, WriterConnection, WriterId};

/// A decision instant well inside `i64` nanoseconds.
const T0: i64 = 1_700_000_000_000_000_000;

/// The lifecycle tables generation 29 keeps, in `migrations/lifecycle.sql` order.
const LIFECYCLE_TABLES: [&str; 5] = [
    "engine_sequence",
    "candidate_record",
    "instrument_family",
    "position_state",
    "capital_allocation",
];

/// Parallel test threads share the pid, and a coarse clock (microseconds on
/// macOS) can hand two of them the same timestamp, so the in-process counter
/// is what keeps every scratch file distinct.
static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Session-scoped scratch file; removed on drop (including -wal/-shm siblings).
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        Scratch(std::env::temp_dir().join(format!(
            "stock-domain-lifecycle-{tag}-{}-{nanos}-{seq}.sqlite",
            std::process::id()
        )))
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn open(&self) -> WriterConnection {
        sqlite::open_with_wal(
            self.path(),
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
        )
        .expect("runtime ddl applies")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut name = self.0.clone().into_os_string();
            name.push(suffix);
            let _ = std::fs::remove_file(PathBuf::from(name));
        }
    }
}

// ── helpers ─────────────────────────────────────────────────────────────────

/// One statement in its own fenced write transaction.
fn exec<P: rusqlite::Params>(
    writer: &mut WriterConnection,
    sql: &str,
    params: P,
) -> Result<usize, DomainError> {
    writer.write_transaction(|tx| Ok(tx.execute(sql, params)?))
}

/// The SQLite message of a write that must fail as a constraint or a rule
/// trigger — not as a rewrite of a frozen row.
fn refusal<T: std::fmt::Debug>(result: Result<T, DomainError>) -> String {
    match result {
        Err(DomainError::Sqlite(message)) => message,
        other => panic!("expected a refused write, got {other:?}"),
    }
}

/// A refusal whose message names `fragment` (a rule sentence, a foreign or
/// unique key).
fn assert_refused<T: std::fmt::Debug>(result: Result<T, DomainError>, fragment: &str) {
    let message = refusal(result);
    assert!(
        message.contains(fragment),
        "expected a refusal naming {fragment:?}, got: {message}"
    );
}

/// A `CHECK` refusal whose expression contains `fragment`.
fn assert_check<T: std::fmt::Debug>(result: Result<T, DomainError>, fragment: &str) {
    let message = refusal(result);
    assert!(
        message.contains("CHECK constraint failed") && message.contains(fragment),
        "expected a CHECK on {fragment:?}, got: {message}"
    );
}

/// A rewrite refused by `table`'s own trigger.
fn assert_immutable<T: std::fmt::Debug>(result: Result<T, DomainError>, table: &str) {
    match result {
        Err(DomainError::ImmutableRecord { table: refused }) => {
            assert_eq!(refused, table, "the wrong table refused the rewrite");
        }
        other => panic!("expected {table} to refuse the rewrite, got {other:?}"),
    }
}

fn count(writer: &WriterConnection, table: &str) -> i64 {
    writer
        .read(|conn| {
            Ok(
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get(0)
                })?,
            )
        })
        .expect("count")
}

/// A distinct 64 lower-case hex digest per seed.
fn digest(seed: &str) -> String {
    let body: String = seed.bytes().map(|byte| format!("{byte:02x}")).collect();
    format!("{body:0<64.64}")
}

/// A `Pit4` whose four clocks are all `at`, as `serde_json` writes it.
fn pit(at: i64) -> String {
    format!(
        "{{\"occurred_at_ns\":{at},\"available_at_ns\":{at},\"ingested_at_ns\":{at},\
         \"decision_at_ns\":{at}}}"
    )
}

// ── candidate rows ──────────────────────────────────────────────────────────

/// One `candidate_record` row and the document it mirrors.
#[derive(Clone, Debug)]
struct Candidate {
    instrument: String,
    strategy: String,
    version: String,
    scope: String,
    horizon: &'static str,
    epoch: i64,
    state: &'static str,
    entry: Option<&'static str>,
    axis: &'static str,
    /// The discovery's decision instant, mirrored by `created_at_ns`.
    created_at_ns: i64,
    /// The discovery's other three clocks, which no column mirrors.
    knowable_at_ns: i64,
    observing_at_ns: Option<i64>,
    ready_at_ns: Option<i64>,
    /// The attached scenario's id, standing in for its envelope.
    scenario: Option<&'static str>,
    /// The attached scenario's revision (generation 25: its next revision may replace it).
    scenario_revision: u32,
    revision: i64,
    row_version: i64,
    terminal: Option<(&'static str, i64)>,
}

impl Candidate {
    /// A fresh discovery of `S04_SWING_BREAKOUT@1.0.0` on 005930.
    fn discovered(epoch: i64) -> Candidate {
        Candidate {
            instrument: "KRX:005930".to_owned(),
            strategy: "S04_SWING_BREAKOUT".to_owned(),
            version: "1.0.0".to_owned(),
            scope: "DAILY_BASE".to_owned(),
            horizon: "WEEKS",
            epoch,
            state: "DISCOVERED",
            entry: None,
            axis: "STRUCTURAL",
            created_at_ns: T0,
            knowable_at_ns: T0,
            observing_at_ns: None,
            ready_at_ns: None,
            scenario: None,
            scenario_revision: 1,
            revision: 0,
            row_version: 1,
            terminal: None,
        }
    }

    /// The same candidate discovered at `at`.
    fn created_at(self, at: i64) -> Candidate {
        Candidate {
            created_at_ns: at,
            knowable_at_ns: at,
            ..self
        }
    }

    /// The same candidate, closed for `reason` at `at`.
    fn closed(self, reason: &'static str, at: i64) -> Candidate {
        Candidate {
            state: "CLOSED",
            terminal: Some((reason, at)),
            revision: self.revision + 1,
            ..self
        }
    }

    /// The canonical `CandidateId` spelling.
    fn id(&self) -> String {
        format!(
            "{}:{}@{}:{}:{}:{}",
            self.instrument, self.strategy, self.version, self.scope, self.horizon, self.epoch
        )
    }

    /// The `CandidateRecordWire` fields the DDL mirrors or keeps, as
    /// `serde_json` spells them.
    fn json(&self) -> String {
        let text =
            |value: Option<&str>| value.map_or_else(|| "null".to_owned(), |v| format!("\"{v}\""));
        let number =
            |value: Option<i64>| value.map_or_else(|| "null".to_owned(), |v| v.to_string());
        let scenario = self.scenario.map_or_else(
            || "null".to_owned(),
            |id| {
                format!(
                    "{{\"scenario_id\":\"{id}\",\"revision\":{}}}",
                    self.scenario_revision
                )
            },
        );
        let terminal = self.terminal.map_or_else(
            || "null".to_owned(),
            |(reason, at)| format!("{{\"reason\":\"{reason}\",\"at_ns\":{at}}}"),
        );
        let (knowable, created) = (self.knowable_at_ns, self.created_at_ns);
        format!(
            "{{\"id\":\"{}\",\"state\":\"{}\",\"discovery_axis\":\"{}\",\
             \"created\":{{\"occurred_at_ns\":{knowable},\"available_at_ns\":{knowable},\
             \"ingested_at_ns\":{knowable},\"decision_at_ns\":{created}}},\
             \"revision\":{},\"observing_at_ns\":{},\"scenario\":{scenario},\
             \"ready_at_ns\":{},\"entry\":{},\"terminal\":{terminal}}}",
            self.id(),
            self.state,
            self.axis,
            self.revision,
            number(self.observing_at_ns),
            number(self.ready_at_ns),
            text(self.entry),
        )
    }

    /// The next write of the same content: `row_version` + 1.
    fn next(&self) -> Candidate {
        Candidate {
            row_version: self.row_version + 1,
            ..self.clone()
        }
    }

    fn insert(&self, writer: &mut WriterConnection) -> Result<usize, DomainError> {
        let (reason, ended) = self.terminal.unzip();
        self.insert_raw(writer, &self.id(), reason, ended, &self.json())
    }

    /// This row's columns with an arbitrary id, terminal pair and document.
    fn insert_raw(
        &self,
        writer: &mut WriterConnection,
        candidate_id: &str,
        terminal_reason: Option<&str>,
        ended_at_ns: Option<i64>,
        json: &str,
    ) -> Result<usize, DomainError> {
        exec(
            writer,
            "INSERT INTO candidate_record (candidate_id, instrument_id, strategy_id,
               strategy_version, structural_scope, horizon, discovery_epoch, state, entry_state,
               discovery_axis, created_at_ns, revision, row_version, terminal_reason, ended_at_ns,
               record_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            params![
                candidate_id,
                self.instrument,
                self.strategy,
                self.version,
                self.scope,
                self.horizon,
                self.epoch,
                self.state,
                self.entry,
                self.axis,
                self.created_at_ns,
                self.revision,
                self.row_version,
                terminal_reason,
                ended_at_ns,
                json,
            ],
        )
    }

    /// Writes this row's lifecycle columns and document over the stored row.
    fn update(&self, writer: &mut WriterConnection) -> Result<usize, DomainError> {
        let (reason, ended) = self.terminal.unzip();
        exec(
            writer,
            "UPDATE candidate_record
                SET state = ?2, entry_state = ?3, revision = ?4, row_version = ?5,
                    terminal_reason = ?6, ended_at_ns = ?7, record_json = ?8
              WHERE candidate_id = ?1",
            params![
                self.id(),
                self.state,
                self.entry,
                self.revision,
                self.row_version,
                reason,
                ended,
                self.json(),
            ],
        )
    }
}

fn stored_candidate(writer: &WriterConnection, id: &str) -> (String, i64, String) {
    writer
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT state, row_version, record_json FROM candidate_record
                  WHERE candidate_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        })
        .expect("the stored candidate")
}

// ── no-trade rows ───────────────────────────────────────────────────────────

// ── decision tape rows ──────────────────────────────────────────────────────

// ── position rows ───────────────────────────────────────────────────────────

/// One `position_state` row and the `PositionState` it mirrors.
#[derive(Clone, Debug)]
struct Position {
    id: String,
    account: String,
    instrument: String,
    lot: String,
    cursor: i64,
    row_version: i64,
    scenario_revision: i64,
    clock_ns: i64,
    sidecar: String,
}

impl Position {
    fn opened() -> Position {
        Position {
            id: "POS-1".to_owned(),
            account: "KR-CASH".to_owned(),
            instrument: "KRX:005930".to_owned(),
            lot: "LOT-1".to_owned(),
            cursor: 10,
            row_version: 1,
            scenario_revision: 1,
            clock_ns: T0,
            sidecar: "{\"stage\":0,\"high_water\":null,\"seen_sessions\":[]}".to_owned(),
        }
    }

    /// The pin and the instrument of a `PositionState`, plus its clock so two
    /// writes differ.
    fn state_json(&self) -> String {
        format!(
            "{{\"pin\":{{\"strategy_package_id\":\"S04_SWING_BREAKOUT\",\"package_hash\":\"{}\",\
             \"package_version\":\"1.0.0\",\"scenario_id\":\"SCN-1\",\"scenario_revision\":{},\
             \"position_policy_version\":\"PP-1\",\"entry_decision_id\":\"DEC-1\",\
             \"management_owner_strategy\":\"S04_SWING_BREAKOUT\"}},\"instrument_id\":\"{}\",\
             \"clock_ns\":{}}}",
            digest("package"),
            self.scenario_revision,
            self.instrument,
            self.clock_ns
        )
    }

    /// The next write: one version on, one event further, a later clock.
    fn next(&self) -> Position {
        Position {
            row_version: self.row_version + 1,
            cursor: self.cursor + 1,
            clock_ns: self.clock_ns + 1,
            ..self.clone()
        }
    }

    fn insert(&self, writer: &mut WriterConnection) -> Result<usize, DomainError> {
        self.insert_with(writer, &self.state_json())
    }

    fn insert_with(
        &self,
        writer: &mut WriterConnection,
        state_json: &str,
    ) -> Result<usize, DomainError> {
        exec(
            writer,
            "INSERT INTO position_state (position_id, account_id, instrument_id, lot_id,
               applied_cursor, row_version, updated_at_ns, state_json, sidecar_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                self.id,
                self.account,
                self.instrument,
                self.lot,
                self.cursor,
                self.row_version,
                self.clock_ns,
                state_json,
                self.sidecar,
            ],
        )
    }

    /// Writes every column of this row over the stored row of the same id.
    fn update(&self, writer: &mut WriterConnection) -> Result<usize, DomainError> {
        self.update_with(writer, &self.state_json())
    }

    fn update_with(
        &self,
        writer: &mut WriterConnection,
        state_json: &str,
    ) -> Result<usize, DomainError> {
        exec(
            writer,
            "UPDATE position_state
                SET account_id = ?2, instrument_id = ?3, lot_id = ?4, applied_cursor = ?5,
                    row_version = ?6, updated_at_ns = ?7, state_json = ?8, sidecar_json = ?9
              WHERE position_id = ?1",
            params![
                self.id,
                self.account,
                self.instrument,
                self.lot,
                self.cursor,
                self.row_version,
                self.clock_ns,
                state_json,
                self.sidecar,
            ],
        )
    }
}

// ── capital allocation rows ─────────────────────────────────────────────────

/// An `AllocationRecord` as `serde_json` writes it.
fn allocation_json(account: &str, input: &str, hash: &str) -> String {
    format!(
        "{{\"account_id\":\"{account}\",\"snapshot_revision\":3,\"grants\":[],\
         \"allocation_hash\":\"{hash}\",\"input_digest\":\"{input}\"}}"
    )
}

fn allocate(
    writer: &mut WriterConnection,
    allocation_id: &str,
    input: &str,
    hash: &str,
    json: &str,
) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO capital_allocation
           (allocation_id, account_id, decided_at_ns, input_digest, allocation_hash, record_json)
         VALUES (?1, 'KR-CASH', ?2, ?3, ?4, ?5)",
        params![allocation_id, T0, input, hash, json],
    )
}

// ── schema ──────────────────────────────────────────────────────────────────

/// Every generation-9 table is in the runtime file, STRICT, and starts empty —
/// and a reopen applies the DDL to a file that already has it without adding,
/// dropping or duplicating a single object or row.
#[test]
fn the_lifecycle_tables_are_part_of_the_runtime_file_and_reopen_unchanged() {
    // The lifecycle DDL is applied whole, in place, before the later generations' files that
    // generation 29 keeps (`sqlite::RUNTIME_DDL`).
    assert!(
        sqlite::RUNTIME_DDL.ends_with(&format!(
            "{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
            sqlite::LIFECYCLE_DDL,
            sqlite::IPC_RETENTION_DDL,
            sqlite::RECEIPT_RETENTION_DDL,
            sqlite::RUNNER_FACTS_DDL,
            sqlite::CANDIDATE_SUPERSESSION_DDL,
            sqlite::MANAGE_HOLD_DDL,
            sqlite::NAV_POINT_DDL,
            sqlite::LOT_ACTIONS_DDL,
            sqlite::RUNNER_CONFLUENCE_DDL,
            sqlite::KILL_SCOPES_DDL,
            sqlite::CANDIDATE_SCENARIO_RULE_DDL,
            sqlite::JUDGE_VIEW_DDL,
            sqlite::DAY_RECORDS_DDL,
            sqlite::RUNNER_CURSOR_DDL,
            sqlite::NAV_RESTATEMENT_DDL,
            sqlite::ACCOUNT_DAY_RESTATEMENT_DDL
        )),
        "the lifecycle DDL is followed only by the IPC and receipt retention indexes, the \
         runner facts, candidate supersessions, management holds, NAV points, lot actions, \
         runner confluence, scoped kills, the scenario rule, the judge view, the day's records, \
         the runner cursor, the closes' corrections and the account closes' corrections"
    );
    let scratch = Scratch::new("schema");
    let objects = |writer: &WriterConnection| -> Vec<(String, String)> {
        writer
            .read(|conn| {
                let tables = LIFECYCLE_TABLES
                    .map(|table| format!("'{table}'"))
                    .join(", ");
                let mut stmt = conn.prepare(&format!(
                    "SELECT type, name FROM sqlite_master WHERE tbl_name IN ({tables})
                      ORDER BY type, name"
                ))?;
                let rows = stmt
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect::<Result<Vec<(String, String)>, rusqlite::Error>>()?;
                Ok(rows)
            })
            .expect("schema objects")
    };

    let mut writer = scratch.open();
    for table in LIFECYCLE_TABLES {
        assert_eq!(count(&writer, table), 0, "{table} starts empty");
        let strict: i64 = writer
            .read(|conn| {
                Ok(conn.query_row(
                    "SELECT strict FROM pragma_table_list WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )?)
            })
            .expect("the table exists");
        assert_eq!(strict, 1, "{table} is STRICT");
    }
    let installed = objects(&writer);
    let triggers = installed
        .iter()
        .filter(|(kind, _)| kind == "trigger")
        .count();
    // Generation 25 keeps `candidate_record`'s document history rule in its own file
    // (`candidate_scenario_rule.sql`; generation 29 keeps no history).
    assert_eq!(
        triggers,
        sqlite::LIFECYCLE_DDL.matches("CREATE TRIGGER").count()
            + sqlite::CANDIDATE_SCENARIO_RULE_DDL
                .lines()
                .filter(|line| line.trim_end().ends_with(" ON candidate_record"))
                .count()
    );

    Candidate::discovered(1)
        .insert(&mut writer)
        .expect("a candidate");
    drop(writer);
    for _ in 0..2 {
        let writer = scratch.open();
        assert_eq!(objects(&writer), installed);
        assert_eq!(count(&writer, "candidate_record"), 1);
    }
}

/// `INSERT OR REPLACE` resolves a conflict by deleting the conflicting row.
/// The writer connection runs with `recursive_triggers` on, so that delete
/// fires the row's delete trigger and a REPLACE is refused exactly where a
/// DELETE is: every table here refuses a REPLACE of its own rows and an issued
/// sequence cannot be reset. (`position_state` takes deletes since generation 29:
/// a closed lot's row is pruned, FIX-1025 B10.)
#[test]
fn replace_is_refused_where_delete_is() {
    let scratch = Scratch::new("replace");
    let mut writer = scratch.open();
    let recursive: i64 = writer
        .read(|conn| Ok(conn.query_row("PRAGMA recursive_triggers", [], |row| row.get(0))?))
        .expect("the pragma");
    assert_eq!(recursive, 1);

    exec(
        &mut writer,
        "INSERT INTO engine_sequence (id, issued) VALUES (1, 6)",
        [],
    )
    .expect("six issued");
    let closed = Candidate::discovered(1).closed("SUPERSEDED", T0 + 1);
    closed.insert(&mut writer).expect("a closed candidate");
    upsert_family(&mut writer, "KRX:005930", "F01_TREND_CONTINUATION", T0).expect("a Family");
    let (input, hash) = (digest("input-1"), digest("allocation-1"));
    allocate(
        &mut writer,
        "ALLOC-1",
        &input,
        &hash,
        &allocation_json("KR-CASH", &input, &hash),
    )
    .expect("an allocation");

    for table in [
        "engine_sequence",
        "candidate_record",
        "instrument_family",
        "capital_allocation",
    ] {
        let before = count(&writer, table);
        assert!(before > 0, "{table} holds a row to replace");
        assert_immutable(
            exec(
                &mut writer,
                &format!("INSERT OR REPLACE INTO {table} SELECT * FROM {table}"),
                [],
            ),
            table,
        );
        assert_eq!(count(&writer, table), before, "{table} kept its rows");
    }
    assert_immutable(
        exec(
            &mut writer,
            "INSERT OR REPLACE INTO engine_sequence (id, issued) VALUES (1, 0)",
            [],
        ),
        "engine_sequence",
    );
    assert_eq!(
        stored_candidate(&writer, &closed.id()),
        ("CLOSED".to_owned(), closed.row_version, closed.json())
    );
}

// ── engine sequence ─────────────────────────────────────────────────────────

/// IN-0021's one allocator. No row is "nothing issued yet"; the counter only
/// moves forward — by one, or by a block reserved at once, including through
/// the upsert an allocator uses — and never by zero, never back, never away.
#[test]
fn the_engine_sequence_only_moves_forward() {
    let scratch = Scratch::new("engine-sequence");
    let mut writer = scratch.open();
    assert_eq!(count(&writer, "engine_sequence"), 0);

    assert_check(
        exec(
            &mut writer,
            "INSERT INTO engine_sequence (id, issued) VALUES (2, 0)",
            [],
        ),
        "id = 1",
    );
    assert_check(
        exec(
            &mut writer,
            "INSERT INTO engine_sequence (id, issued) VALUES (1, -1)",
            [],
        ),
        "issued >= 0",
    );
    exec(
        &mut writer,
        "INSERT INTO engine_sequence (id, issued) VALUES (1, 0)",
        [],
    )
    .expect("the row, nothing issued");
    assert_refused(
        exec(
            &mut writer,
            "INSERT INTO engine_sequence (id, issued) VALUES (1, 7)",
            [],
        ),
        "UNIQUE constraint failed: engine_sequence.id",
    );

    exec(&mut writer, "UPDATE engine_sequence SET issued = 1", []).expect("one number");
    exec(&mut writer, "UPDATE engine_sequence SET issued = 5", []).expect("a block of four");
    let issued: i64 = writer
        .write_transaction(|tx| {
            Ok(tx.query_row(
                "INSERT INTO engine_sequence (id, issued) VALUES (1, 1)
                 ON CONFLICT (id) DO UPDATE SET issued = issued + 1 RETURNING issued",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("the allocator's upsert");
    assert_eq!(issued, 6);

    for statement in [
        "UPDATE engine_sequence SET issued = 6",
        "UPDATE engine_sequence SET issued = 5",
        "DELETE FROM engine_sequence",
    ] {
        assert_immutable(exec(&mut writer, statement, []), "engine_sequence");
    }
    let stored: i64 = writer
        .read(
            |conn| Ok(conn.query_row("SELECT issued FROM engine_sequence", [], |row| row.get(0))?),
        )
        .expect("issued");
    assert_eq!(stored, 6);
}

// ── candidate registry ──────────────────────────────────────────────────────

/// A candidate walks DISCOVERED → OBSERVING → SCENARIO_READY, steps its entry,
/// resets it, and closes — each write exactly one `row_version` after the last.
/// What it already said cannot be rewritten: not its state, not its revision,
/// not its identity, not the history its document alone carries, and nothing
/// at all once it is CLOSED. It is never deleted.
#[test]
fn a_candidate_moves_one_write_at_a_time_and_closes_once() {
    let scratch = Scratch::new("candidate-walk");
    let mut writer = scratch.open();
    let discovered = Candidate {
        knowable_at_ns: T0 - 5,
        ..Candidate::discovered(1)
    };
    discovered.insert(&mut writer).expect("DISCOVERED");

    let observing = Candidate {
        state: "OBSERVING",
        observing_at_ns: Some(T0 + 10),
        revision: 1,
        ..discovered.next()
    };
    // The next write is row_version + 1: the same version and the one after it
    // are both refused.
    for row_version in [discovered.row_version, discovered.row_version + 2] {
        assert_immutable(
            Candidate {
                row_version,
                ..observing.clone()
            }
            .update(&mut writer),
            "candidate_record",
        );
    }
    observing.update(&mut writer).expect("OBSERVING");

    let ready = Candidate {
        state: "SCENARIO_READY",
        entry: Some("WATCH"),
        scenario: Some("SCN-1"),
        ready_at_ns: Some(T0 + 20),
        revision: 2,
        ..observing.next()
    };
    ready.update(&mut writer).expect("SCENARIO_READY");
    let armed = Candidate {
        entry: Some("ARMED"),
        revision: 3,
        ..ready.next()
    };
    armed.update(&mut writer).expect("an entry step");
    // Bookkeeping (a decision mark, a why_not marker) is a write, not a move:
    // the revision stays where it was.
    let marked = armed.next();
    marked.update(&mut writer).expect("a bookkeeping write");
    // The entry FSM's reset to WATCH is a move of the entry, not a rewind of
    // the candidate.
    let reset = Candidate {
        entry: Some("WATCH"),
        revision: 4,
        ..marked.next()
    };
    reset.update(&mut writer).expect("the entry resets");

    // History: the lifecycle state, the revision, the identity, the axis and
    // the creation instant are what the record already said.
    assert_immutable(
        Candidate {
            state: "OBSERVING",
            entry: None,
            ..reset.next()
        }
        .update(&mut writer),
        "candidate_record",
    );
    assert_immutable(
        Candidate {
            revision: 3,
            ..reset.next()
        }
        .update(&mut writer),
        "candidate_record",
    );
    for assignment in [
        "discovery_axis = 'QUALITY'",
        "created_at_ns = created_at_ns + 1",
        "candidate_id = candidate_id || 'x'",
        "structural_scope = 'WEEKLY_BASE'",
    ] {
        assert_immutable(
            exec(
                &mut writer,
                &format!("UPDATE candidate_record SET row_version = row_version + 1, {assignment}"),
                [],
            ),
            "candidate_record",
        );
    }
    // The history only the document carries: the discovery's other clocks,
    // and the observation, readiness and scenario once they were set —
    // changed or cleared.
    for rewrite in [
        Candidate {
            knowable_at_ns: T0 - 6,
            ..reset.next()
        },
        Candidate {
            observing_at_ns: Some(T0 + 11),
            ..reset.next()
        },
        Candidate {
            observing_at_ns: None,
            ..reset.next()
        },
        Candidate {
            ready_at_ns: Some(T0 + 21),
            ..reset.next()
        },
        Candidate {
            scenario: Some("SCN-2"),
            ..reset.next()
        },
        Candidate {
            scenario: None,
            ..reset.next()
        },
    ] {
        assert_immutable(rewrite.update(&mut writer), "candidate_record");
    }
    // A document that is not JSON is the CHECK's refusal, not a parse error
    // in the history trigger.
    assert_check(
        exec(
            &mut writer,
            "UPDATE candidate_record SET row_version = row_version + 1, record_json = '{'",
            [],
        ),
        "json_valid(record_json)",
    );
    assert_immutable(
        exec(&mut writer, "DELETE FROM candidate_record", []),
        "candidate_record",
    );

    // Generation 25 (c2, lead 46 2026-10-13): the scenario's next revision of the same scenario
    // is the one change of a set scenario admitted (TRADING-PIPELINE §7-3) — not a revision
    // skipped, not another scenario's — and the revision it replaced is kept, append-only.
    for rewrite in [
        Candidate {
            scenario_revision: 3,
            ..reset.next()
        },
        Candidate {
            scenario: Some("SCN-2"),
            scenario_revision: 2,
            ..reset.next()
        },
    ] {
        assert_immutable(rewrite.update(&mut writer), "candidate_record");
    }
    let revised = Candidate {
        scenario_revision: 2,
        ..reset.next()
    };
    revised
        .update(&mut writer)
        .expect("the scenario's next revision");
    let reset = revised;

    let closed = reset.next().closed("HORIZON_EXPIRED", T0 + 50);
    assert_eq!(closed.revision, 5);
    closed.update(&mut writer).expect("CLOSED");
    // Final: even a well-formed next write is a revival.
    assert_immutable(closed.next().update(&mut writer), "candidate_record");
    assert_immutable(
        exec(&mut writer, "DELETE FROM candidate_record", []),
        "candidate_record",
    );

    assert_eq!(
        stored_candidate(&writer, &closed.id()),
        ("CLOSED".to_owned(), closed.row_version, closed.json())
    );
}

/// Every column agrees with the document and with the id: a document that
/// disagrees on one mirrored field — or leaves it out — is refused, and so is a
/// row whose state and terminal fields do not belong together, one whose
/// counters sit one below their floor, or one whose id is not the canonical
/// spelling of its own identity columns.
#[test]
fn candidate_columns_agree_with_the_document_and_the_id() {
    let scratch = Scratch::new("candidate-checks");
    let mut writer = scratch.open();
    let row = Candidate::discovered(1);
    let insert_json = |writer: &mut WriterConnection, json: &str| {
        row.insert_raw(writer, &row.id(), None, None, json)
    };

    assert_check(
        insert_json(&mut writer, "{not json"),
        "json_valid(record_json)",
    );
    for (path, other) in [
        (
            "'$.id'",
            Candidate {
                epoch: 2,
                ..row.clone()
            },
        ),
        (
            "'$.state'",
            Candidate {
                state: "OBSERVING",
                ..row.clone()
            },
        ),
        (
            "'$.entry'",
            Candidate {
                entry: Some("WATCH"),
                ..row.clone()
            },
        ),
        (
            "'$.discovery_axis'",
            Candidate {
                axis: "QUALITY",
                ..row.clone()
            },
        ),
        (
            "'$.created.decision_at_ns'",
            Candidate {
                created_at_ns: T0 + 1,
                ..row.clone()
            },
        ),
        (
            "'$.revision'",
            Candidate {
                revision: 1,
                ..row.clone()
            },
        ),
        (
            "'$.terminal.reason'",
            Candidate {
                terminal: Some(("SUPERSEDED", T0)),
                ..row.clone()
            },
        ),
    ] {
        assert_check(insert_json(&mut writer, &other.json()), path);
    }
    // `IS`, not `=`: a document that omits a mirrored field is refused too.
    let without_revision = row.json().replace("\"revision\":0,", "");
    assert!(!without_revision.contains("revision"));
    assert_check(insert_json(&mut writer, &without_revision), "'$.revision'");
    // The terminal instant is mirrored as well as the reason.
    let closed = Candidate {
        state: "CLOSED",
        revision: 1,
        terminal: Some(("STRUCTURE_LOST", T0 + 5)),
        ..row.clone()
    };
    let later = Candidate {
        terminal: Some(("STRUCTURE_LOST", T0 + 6)),
        ..closed.clone()
    };
    assert_check(
        closed.insert_raw(
            &mut writer,
            &closed.id(),
            Some("STRUCTURE_LOST"),
            Some(T0 + 5),
            &later.json(),
        ),
        "'$.terminal.at_ns'",
    );

    // The id is the canonical spelling of the identity columns, and those
    // columns cannot carry the separators that would make it ambiguous.
    let epoch_two = Candidate {
        epoch: 2,
        ..row.clone()
    };
    assert_check(
        row.insert_raw(&mut writer, &epoch_two.id(), None, None, &epoch_two.json()),
        "candidate_id = instrument_id",
    );
    for (fragment, other) in [
        (
            "instr(strategy_id, ':')",
            Candidate {
                strategy: "S04:SWING".to_owned(),
                ..row.clone()
            },
        ),
        (
            "instr(strategy_version, ':')",
            Candidate {
                version: "1.0@0".to_owned(),
                ..row.clone()
            },
        ),
        (
            "instr(structural_scope, ':')",
            Candidate {
                scope: "BASE:D1".to_owned(),
                ..row.clone()
            },
        ),
    ] {
        assert_check(other.insert(&mut writer), fragment);
    }
    // No part is blank: empty, or nothing but whitespace. The document spells
    // the id with JSON escapes, so it is valid and agrees with the columns.
    for (fragment, other) in [
        (
            "trim(instrument_id,",
            Candidate {
                instrument: " \t".to_owned(),
                ..row.clone()
            },
        ),
        (
            "trim(strategy_id,",
            Candidate {
                strategy: String::new(),
                ..row.clone()
            },
        ),
        (
            "trim(strategy_version,",
            Candidate {
                version: "\r\n".to_owned(),
                ..row.clone()
            },
        ),
        (
            "trim(structural_scope,",
            Candidate {
                scope: "  ".to_owned(),
                ..row.clone()
            },
        ),
    ] {
        let json = other
            .json()
            .replace('\t', "\\t")
            .replace('\r', "\\r")
            .replace('\n', "\\n");
        assert_check(
            other.insert_raw(&mut writer, &other.id(), None, None, &json),
            fragment,
        );
    }

    // What each state carries.
    for (fragment, other) in [
        (
            "(state = 'CLOSED') = (terminal_reason IS NOT NULL)",
            Candidate {
                state: "CLOSED",
                ..row.clone()
            },
        ),
        (
            "(state = 'CLOSED') = (terminal_reason IS NOT NULL)",
            Candidate {
                terminal: Some(("SUPERSEDED", T0)),
                ..row.clone()
            },
        ),
        (
            "ended_at_ns IS NULL OR ended_at_ns >= created_at_ns",
            Candidate {
                terminal: Some(("SUPERSEDED", T0 - 1)),
                ..closed.clone()
            },
        ),
        (
            "state NOT IN ('DISCOVERED', 'OBSERVING') OR entry_state IS NULL",
            Candidate {
                entry: Some("WATCH"),
                ..row.clone()
            },
        ),
        (
            "state <> 'SCENARIO_READY' OR entry_state IS NOT NULL",
            Candidate {
                state: "SCENARIO_READY",
                ..row.clone()
            },
        ),
    ] {
        assert_check(other.insert(&mut writer), fragment);
    }
    assert_check(
        closed.insert_raw(
            &mut writer,
            &closed.id(),
            Some("STRUCTURE_LOST"),
            None,
            &closed.json(),
        ),
        "(terminal_reason IS NULL) = (ended_at_ns IS NULL)",
    );

    // One below each floor is refused; the floor itself is the row above.
    for (fragment, other) in [
        (
            "discovery_epoch >= 1",
            Candidate {
                epoch: 0,
                ..row.clone()
            },
        ),
        (
            "revision >= 0",
            Candidate {
                revision: -1,
                ..row.clone()
            },
        ),
        (
            "row_version >= 1",
            Candidate {
                row_version: 0,
                ..row.clone()
            },
        ),
        (
            "created_at_ns >= 0",
            Candidate {
                created_at_ns: -1,
                ..row.clone()
            },
        ),
    ] {
        assert_check(other.insert(&mut writer), fragment);
    }
    assert_eq!(count(&writer, "candidate_record"), 0, "nothing got through");
    row.insert(&mut writer).expect("the floors themselves");
    Candidate {
        scope: "WEEKLY_BASE".to_owned(),
        terminal: Some(("STRUCTURE_LOST", T0)),
        ..closed.clone()
    }
    .insert(&mut writer)
    .expect("a close at the creation instant itself");
}

/// Each vocabulary holds exactly the codes its `stock-domain` enum defines:
/// every one of them is storable, and one string past them is not.
#[test]
fn every_candidate_code_is_storable_and_one_past_them_is_not() {
    let scratch = Scratch::new("candidate-codes");
    let mut writer = scratch.open();
    // Every row an identity of its own, so no two are one open candidate.
    let mut scopes = 0;
    let mut fresh = |base: Candidate| {
        scopes += 1;
        Candidate {
            scope: format!("SCOPE_{scopes}"),
            ..base
        }
    };
    let base = Candidate::discovered(1);

    for state in CandidateState::ALL {
        let row = match state {
            CandidateState::Discovered | CandidateState::Observing => Candidate {
                state: state.code(),
                ..base.clone()
            },
            CandidateState::ScenarioReady => Candidate {
                state: state.code(),
                entry: Some(EntryState::Watch.code()),
                ..base.clone()
            },
            CandidateState::Closed => Candidate {
                state: state.code(),
                terminal: Some((CandidateTerminalReason::Superseded.code(), T0)),
                ..base.clone()
            },
        };
        fresh(row).insert(&mut writer).expect("a candidate state");
    }
    for entry in EntryState::ALL {
        fresh(Candidate {
            state: "SCENARIO_READY",
            entry: Some(entry.code()),
            ..base.clone()
        })
        .insert(&mut writer)
        .expect("an entry state");
    }
    for horizon in Horizon::ALL {
        fresh(Candidate {
            horizon: horizon.code(),
            ..base.clone()
        })
        .insert(&mut writer)
        .expect("a horizon");
    }
    for axis in DiscoveryAxis::ALL {
        fresh(Candidate {
            axis: axis.code(),
            ..base.clone()
        })
        .insert(&mut writer)
        .expect("a discovery axis");
    }
    for reason in CandidateTerminalReason::ALL {
        fresh(Candidate {
            state: "CLOSED",
            terminal: Some((reason.code(), T0)),
            ..base.clone()
        })
        .insert(&mut writer)
        .expect("a terminal reason");
    }
    let stored = count(&writer, "candidate_record");
    assert_eq!(
        usize::try_from(stored).expect("count"),
        CandidateState::ALL.len()
            + EntryState::ALL.len()
            + Horizon::ALL.len()
            + DiscoveryAxis::ALL.len()
            + CandidateTerminalReason::ALL.len()
    );

    for (fragment, row) in [
        (
            "'SCENARIO_READY', 'CLOSED'",
            Candidate {
                state: "REVIVED",
                ..base.clone()
            },
        ),
        (
            "'ORDER_PENDING', 'ACTIVE'",
            Candidate {
                state: "SCENARIO_READY",
                entry: Some("PAUSED"),
                ..base.clone()
            },
        ),
        (
            "'WEEKS', 'MONTHS'",
            Candidate {
                horizon: "YEARS",
                ..base.clone()
            },
        ),
        (
            "'QUALITY', 'ANOMALY'",
            Candidate {
                axis: "MOMENTUM",
                ..base.clone()
            },
        ),
        (
            "'GRADE_DEMOTED', 'SUPERSEDED'",
            Candidate {
                state: "CLOSED",
                terminal: Some(("GAVE_UP", T0)),
                ..base.clone()
            },
        ),
    ] {
        assert_check(fresh(row).insert(&mut writer), fragment);
    }
    assert_eq!(count(&writer, "candidate_record"), stored);
}

/// `CandidateRegistry::restore` refuses two open candidates of one identity,
/// and an epoch is one candidate: the second open epoch waits for the first to
/// close, and is then discovered strictly after that close.
#[test]
fn one_open_candidate_per_identity_and_each_epoch_once() {
    let scratch = Scratch::new("candidate-identity");
    let mut writer = scratch.open();
    let first = Candidate::discovered(1);
    first.insert(&mut writer).expect("epoch 1");

    let second = Candidate::discovered(2).created_at(T0 + 2);
    assert_refused(
        second.insert(&mut writer),
        "UNIQUE constraint failed: candidate_record.instrument_id",
    );
    Candidate {
        scope: "WEEKLY_BASE".to_owned(),
        ..second.clone()
    }
    .insert(&mut writer)
    .expect("another scope is another identity");
    // The same candidate twice: the id, the six-element identity and the open
    // identity all refuse it.
    assert_refused(
        first.insert(&mut writer),
        "UNIQUE constraint failed: candidate_record.",
    );

    first
        .next()
        .closed("EVIDENCE_STALE", T0 + 1)
        .update(&mut writer)
        .expect("epoch 1 closes");
    // At the close instant is not after it.
    assert_refused(
        Candidate::discovered(2)
            .created_at(T0 + 1)
            .insert(&mut writer),
        "must be discovered after the last close of its identity",
    );
    second
        .insert(&mut writer)
        .expect("epoch 2, discovered after epoch 1 closed");
    assert_eq!(count(&writer, "candidate_record"), 3);
}

/// The rest of `restore`'s snapshot rule, row against row and in either insert
/// order: the open candidate is its identity's newest epoch, and it was
/// discovered strictly after the identity's last close. Closed candidates bear
/// no order among themselves — a snapshot is written in id-text order, where
/// epoch 10 sorts before epoch 9.
#[test]
fn the_open_candidate_is_the_newest_epoch_and_follows_every_close() {
    let scratch = Scratch::new("candidate-snapshot");
    let mut writer = scratch.open();
    let newest = "must be the newest epoch of its identity";
    let after_close = "must be discovered after the last close of its identity";
    let identity = |scope: &str, epoch: i64| Candidate {
        scope: scope.to_owned(),
        ..Candidate::discovered(epoch)
    };

    // Open first, closed epochs after it — 10 before 9, as id-text order has
    // them.
    identity("OPEN_FIRST", 11)
        .created_at(T0 + 100)
        .insert(&mut writer)
        .expect("the open candidate");
    for (epoch, ended) in [(10, T0 + 50), (9, T0 + 40)] {
        identity("OPEN_FIRST", epoch)
            .closed("SUPERSEDED", ended)
            .insert(&mut writer)
            .expect("an older, earlier close");
    }
    assert_refused(
        identity("OPEN_FIRST", 12)
            .closed("SUPERSEDED", T0 + 60)
            .insert(&mut writer),
        newest,
    );
    assert_refused(
        identity("OPEN_FIRST", 8)
            .closed("SUPERSEDED", T0 + 100)
            .insert(&mut writer),
        after_close,
    );
    identity("OPEN_FIRST", 8)
        .closed("SUPERSEDED", T0 + 99)
        .insert(&mut writer)
        .expect("a close one instant before the discovery");

    // Closed epochs first, the open one after them.
    identity("CLOSED_FIRST", 10)
        .closed("SUPERSEDED", T0 + 50)
        .insert(&mut writer)
        .expect("a closed candidate");
    assert_refused(
        identity("CLOSED_FIRST", 9)
            .created_at(T0 + 60)
            .insert(&mut writer),
        newest,
    );
    assert_refused(
        identity("CLOSED_FIRST", 11)
            .created_at(T0 + 50)
            .insert(&mut writer),
        after_close,
    );
    identity("CLOSED_FIRST", 11)
        .created_at(T0 + 51)
        .insert(&mut writer)
        .expect("the newest epoch, discovered after the close");
    assert_eq!(count(&writer, "candidate_record"), 6);
}

// ── family ──────────────────────────────────────────────────────────────────

/// A `FamilyFact` (stock-host `composition::scan`) as `serde_json` writes it.
fn family_fact(instrument: &str, family: &str, at: i64) -> String {
    format!(
        "{{\"instrument\":\"{instrument}\",\"family\":\"{family}\",\"at\":{}}}",
        pit(at)
    )
}

/// The upsert a writer keeps one row per instrument with.
const FAMILY_UPSERT: &str = "INSERT INTO instrument_family
                               (instrument_id, family, decision_at_ns, fact_json)
                             VALUES (?1, ?2, ?3, ?4)
                             ON CONFLICT (instrument_id) DO UPDATE SET family = excluded.family,
                               decision_at_ns = excluded.decision_at_ns,
                               fact_json = excluded.fact_json";

/// `FAMILY_UPSERT` with columns and document agreeing.
fn upsert_family(
    writer: &mut WriterConnection,
    instrument: &str,
    family: &str,
    at: i64,
) -> Result<usize, DomainError> {
    exec(
        writer,
        FAMILY_UPSERT,
        params![instrument, family, at, family_fact(instrument, family, at)],
    )
}

/// One row per instrument holding its latest Family, its columns agreeing
/// with the `FamilyFact` document: the nine codes of
/// `stock_domain::family::Family` and nothing past them.
#[test]
fn the_instrument_family_mirrors_its_fact() {
    let scratch = Scratch::new("family-fact");
    let mut writer = scratch.open();
    for (index, family) in Family::ALL.into_iter().enumerate() {
        upsert_family(&mut writer, &format!("KRX:{index:06}"), family.code(), T0)
            .expect("a Family code");
    }
    assert_eq!(
        usize::try_from(count(&writer, "instrument_family")).expect("count"),
        Family::ALL.len()
    );

    let instrument = "KRX:999999";
    assert_check(
        upsert_family(&mut writer, instrument, "F09_MOMENTUM", T0),
        "'F08_RECLAIM_RECOVERY', 'UNRESOLVED'",
    );
    assert_check(
        upsert_family(&mut writer, instrument, "UNRESOLVED", -1),
        "decision_at_ns >= 0",
    );
    for (fragment, document) in [
        ("json_valid(fact_json)", "{".to_owned()),
        (
            "'$.instrument'",
            family_fact("KRX:000660", "UNRESOLVED", T0),
        ),
        ("'$.family'", family_fact(instrument, "F06_REVERSAL", T0)),
        (
            "'$.at.decision_at_ns'",
            family_fact(instrument, "UNRESOLVED", T0 + 1),
        ),
        (
            "'$.family'",
            family_fact(instrument, "UNRESOLVED", T0).replace(",\"family\":\"UNRESOLVED\"", ""),
        ),
    ] {
        assert_check(
            exec(
                &mut writer,
                FAMILY_UPSERT,
                params![instrument, "UNRESOLVED", T0, document],
            ),
            fragment,
        );
    }
    assert_eq!(
        usize::try_from(count(&writer, "instrument_family")).expect("count"),
        Family::ALL.len()
    );
}

/// `ScanRuntime::on_family`'s rule held by the table: a later decision
/// replaces the row, the same Family at the stored instant rewrites it, and an
/// earlier instant — or another Family at the stored instant
/// (`FAMILY_REGRESSION`) — is refused, through UPDATE and through the upsert
/// alike. The identity never moves and the row is never deleted.
#[test]
fn the_instrument_family_keeps_the_latest_decision() {
    let scratch = Scratch::new("family");
    let mut writer = scratch.open();
    let instrument = "KRX:005930";
    upsert_family(&mut writer, instrument, "F01_TREND_CONTINUATION", T0)
        .expect("the first decision");
    let set = |family: &str, at: i64| {
        format!(
            "UPDATE instrument_family SET family = '{family}', decision_at_ns = {at},
                    fact_json = '{}'
              WHERE instrument_id = '{instrument}'",
            family_fact(instrument, family, at)
        )
    };

    exec(&mut writer, &set("F01_TREND_CONTINUATION", T0), [])
        .expect("the same Family at the same instant");
    assert_immutable(
        exec(&mut writer, &set("F06_REVERSAL", T0), []),
        "instrument_family",
    );
    exec(&mut writer, &set("F06_REVERSAL", T0 + 10), []).expect("a later instant");
    assert_immutable(
        exec(&mut writer, &set("F06_REVERSAL", T0 + 9), []),
        "instrument_family",
    );

    upsert_family(&mut writer, instrument, "F07_RANGE_STATE", T0 + 20).expect("the upsert, later");
    upsert_family(&mut writer, instrument, "F07_RANGE_STATE", T0 + 20)
        .expect("the upsert, the same fact again");
    for (family, at) in [
        ("F02_BREAKOUT_CONTINUATION", T0 + 20),
        ("F07_RANGE_STATE", T0 + 19),
    ] {
        assert_immutable(
            upsert_family(&mut writer, instrument, family, at),
            "instrument_family",
        );
    }
    assert_immutable(
        exec(
            &mut writer,
            &format!(
                "UPDATE instrument_family SET instrument_id = 'KRX:000660'
                  WHERE instrument_id = '{instrument}'"
            ),
            [],
        ),
        "instrument_family",
    );
    assert_immutable(
        exec(&mut writer, "DELETE FROM instrument_family", []),
        "instrument_family",
    );

    let latest: (String, i64, String) = writer
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT family, decision_at_ns, fact_json FROM instrument_family
                  WHERE instrument_id = ?1",
                [instrument],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        })
        .expect("the row");
    assert_eq!(
        latest,
        (
            "F07_RANGE_STATE".to_owned(),
            T0 + 20,
            family_fact(instrument, "F07_RANGE_STATE", T0 + 20)
        )
    );
}

// ── No-Trade memory ─────────────────────────────────────────────────────────

// ── decision tape ───────────────────────────────────────────────────────────

// ── runner journal ──────────────────────────────────────────────────────────

// ── position state ──────────────────────────────────────────────────────────

/// A position moves one `row_version` at a time, its cursor never rewinds, its
/// identity and its pin never move, and it is never deleted — a closed
/// position keeps its last state.
#[test]
fn a_position_moves_one_version_at_a_time_and_keeps_its_pin() {
    let scratch = Scratch::new("position-walk");
    let mut writer = scratch.open();
    let opened = Position::opened();
    opened.insert(&mut writer).expect("opened");

    let next = opened.next();
    for row_version in [opened.row_version, opened.row_version + 2] {
        assert_immutable(
            Position {
                row_version,
                ..next.clone()
            }
            .update(&mut writer),
            "position_state",
        );
    }
    next.update(&mut writer).expect("the next version");
    // The management memory alone may change, at the same cursor.
    let remembered = Position {
        cursor: next.cursor,
        sidecar: "{\"stage\":1,\"high_water\":72000,\"seen_sessions\":[\"2026-09-24\"]}".to_owned(),
        ..next.next()
    };
    remembered
        .update(&mut writer)
        .expect("the same cursor, new memory");

    for rewrite in [
        Position {
            cursor: remembered.cursor - 1,
            ..remembered.next()
        },
        Position {
            scenario_revision: 2,
            ..remembered.next()
        },
        Position {
            account: "US-CASH".to_owned(),
            ..remembered.next()
        },
        Position {
            lot: "LOT-2".to_owned(),
            ..remembered.next()
        },
        Position {
            instrument: "KRX:000660".to_owned(),
            ..remembered.next()
        },
    ] {
        assert_immutable(rewrite.update(&mut writer), "position_state");
    }
    assert_immutable(
        exec(
            &mut writer,
            "UPDATE position_state SET position_id = 'POS-2', row_version = row_version + 1",
            [],
        ),
        "position_state",
    );
    // A document that is not JSON is the CHECK's refusal, not the pin trigger's
    // parse error.
    assert_check(
        remembered.next().update_with(&mut writer, "{"),
        "json_valid(state_json)",
    );

    let stored: (i64, i64, String) = writer
        .read(|conn| {
            Ok(conn.query_row(
                "SELECT row_version, applied_cursor, state_json FROM position_state",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        })
        .expect("the row");
    assert_eq!(
        stored,
        (
            remembered.row_version,
            remembered.cursor,
            remembered.state_json()
        )
    );
    // Generation 29 lets a closed lot's row go (FIX-1025 B10: pruned after its EXIT note).
    exec(&mut writer, "DELETE FROM position_state", []).expect("a position row may be deleted");
}

/// The columns agree with the `PositionState` document, which carries its pin;
/// each floor is refused one below it.
#[test]
fn position_columns_agree_with_the_document() {
    let scratch = Scratch::new("position-checks");
    let mut writer = scratch.open();
    let row = Position::opened();

    let other_instrument = Position {
        instrument: "KRX:000660".to_owned(),
        ..row.clone()
    };
    assert_check(
        row.insert_with(&mut writer, &other_instrument.state_json()),
        "'$.instrument_id'",
    );
    let pinless = format!(
        "{{\"instrument_id\":\"{}\",\"clock_ns\":{}}}",
        row.instrument, row.clock_ns
    );
    assert_check(row.insert_with(&mut writer, &pinless), "'$.pin'");
    assert_check(row.insert_with(&mut writer, "{"), "json_valid(state_json)");
    for (fragment, other) in [
        (
            "json_valid(sidecar_json)",
            Position {
                sidecar: "{".to_owned(),
                ..row.clone()
            },
        ),
        (
            "applied_cursor >= 0",
            Position {
                cursor: -1,
                ..row.clone()
            },
        ),
        (
            "row_version >= 1",
            Position {
                row_version: 0,
                ..row.clone()
            },
        ),
        (
            "updated_at_ns >= 0",
            Position {
                clock_ns: -1,
                ..row.clone()
            },
        ),
    ] {
        assert_check(other.insert(&mut writer), fragment);
    }
    assert_eq!(count(&writer, "position_state"), 0);
    Position {
        cursor: 0,
        ..row.clone()
    }
    .insert(&mut writer)
    .expect("the floors themselves");
}

// ── capital allocation ──────────────────────────────────────────────────────

/// One committed arbitration: its digests are digests and agree with its
/// document, one set of inputs is committed once, and the row is never
/// amended or removed.
#[test]
fn a_capital_allocation_is_committed_once_and_never_amended() {
    let scratch = Scratch::new("allocation");
    let mut writer = scratch.open();
    let input = digest("input-1");
    let hash = digest("allocation-1");
    let json = allocation_json("KR-CASH", &input, &hash);

    for (fragment, bad_input, bad_hash) in [
        (
            "length(input_digest) = 64",
            input[..63].to_owned(),
            hash.clone(),
        ),
        ("length(input_digest) = 64", "A".repeat(64), hash.clone()),
        (
            "length(allocation_hash) = 64",
            input.clone(),
            "g".repeat(64),
        ),
    ] {
        assert_check(
            allocate(
                &mut writer,
                "ALLOC-1",
                &bad_input,
                &bad_hash,
                &allocation_json("KR-CASH", &bad_input, &bad_hash),
            ),
            fragment,
        );
    }
    for (path, document) in [
        ("'$.account_id'", allocation_json("US-CASH", &input, &hash)),
        (
            "'$.input_digest'",
            allocation_json("KR-CASH", &digest("input-2"), &hash),
        ),
        (
            "'$.allocation_hash'",
            allocation_json("KR-CASH", &input, &digest("allocation-2")),
        ),
        ("json_valid(record_json)", "{".to_owned()),
    ] {
        assert_check(
            allocate(&mut writer, "ALLOC-1", &input, &hash, &document),
            path,
        );
    }
    assert_check(
        exec(
            &mut writer,
            "INSERT INTO capital_allocation
               (allocation_id, account_id, decided_at_ns, input_digest, allocation_hash,
                record_json)
             VALUES ('ALLOC-1', 'KR-CASH', -1, ?1, ?2, ?3)",
            params![input, hash, json],
        ),
        "decided_at_ns >= 0",
    );

    allocate(&mut writer, "ALLOC-1", &input, &hash, &json).expect("the allocation");
    // A retry under a fresh id would move the same capital twice.
    assert_refused(
        allocate(&mut writer, "ALLOC-2", &input, &hash, &json),
        "UNIQUE constraint failed: capital_allocation.input_digest",
    );
    for statement in [
        "UPDATE capital_allocation SET decided_at_ns = decided_at_ns + 1",
        "DELETE FROM capital_allocation",
    ] {
        assert_immutable(exec(&mut writer, statement, []), "capital_allocation");
    }
    assert_eq!(count(&writer, "capital_allocation"), 1);
}

// ── candidate tags (generation 15) ──────────────────────────────────────────

// ── runner display facts (generation 17) ────────────────────────────────────

/// A `runner_sector_rs.v1` document (`stock_strategy::runner_facts`): the
/// fields the DDL mirrors and `sectors` ranks `1..=sectors`.
fn section_json(
    market: &str,
    status: &str,
    clocks: (i64, i64, i64),
    why: Option<&str>,
    sectors: usize,
) -> String {
    let (as_of, computed, published) = clocks;
    let rows: Vec<String> = (1..=sectors)
        .map(|rank| format!("{{\"sector\":\"S{rank}\",\"rank\":{rank}}}"))
        .collect();
    format!(
        "{{\"schema\":\"runner_sector_rs.v1\",\"market\":\"{market}\",\"status\":\"{status}\",\
         \"why\":{},\"as_of_ns\":{as_of},\"computed_at_ns\":{computed},\
         \"published_at_ns\":{published},\"sectors\":[{}]}}",
        why.map_or_else(|| "null".to_owned(), |why| format!("\"{why}\"")),
        rows.join(",")
    )
}

fn insert_section(
    writer: &mut WriterConnection,
    market: &str,
    status: &str,
    clocks: (i64, i64, i64),
    json: &str,
) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO runner_sector_rs
           (market, status, as_of_ns, computed_at_ns, published_at_ns, map_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![market, status, clocks.0, clocks.1, clocks.2, json],
    )
}

fn insert_member(
    writer: &mut WriterConnection,
    market: &str,
    instrument: &str,
    member: (Option<&str>, Option<f64>, Option<f64>),
    left_out: Option<&str>,
) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO runner_sector_member
           (market, instrument_id, sector, return_pct, market_cap, left_out)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![market, instrument, member.0, member.1, member.2, left_out],
    )
}

/// A section says when it is of — its basis session, the instant it was
/// computed, the publication — and why when it could not be built; its
/// members follow a BUILT section and go before it; nothing is ever edited.
#[test]
fn a_runner_sector_section_says_when_it_is_of_and_carries_its_members() {
    let scratch = Scratch::new("runner-sector");
    let mut writer = scratch.open();
    let clocks = (T0, T0 + 60_000_000_000, T0 + 61_000_000_000);
    let built = section_json("KR", "BUILT", clocks, None, 2);
    let member = (Some("전기·전자"), Some(3.25), Some(4.1e14));
    // No section yet: a member cannot precede it.
    assert_refused(
        insert_member(&mut writer, "KR", "KR:005930", member, None),
        "runner_sector_member must belong to a BUILT runner_sector_rs",
    );
    // Computed before its basis session, published before it was computed.
    let early = (T0, T0 - 1, T0);
    assert_check(
        insert_section(
            &mut writer,
            "KR",
            "BUILT",
            early,
            &section_json("KR", "BUILT", early, None, 2),
        ),
        "computed_at_ns >= as_of_ns",
    );
    let unpublished = (T0, T0 + 2, T0 + 1);
    assert_check(
        insert_section(
            &mut writer,
            "KR",
            "BUILT",
            unpublished,
            &section_json("KR", "BUILT", unpublished, None, 2),
        ),
        "published_at_ns >= computed_at_ns",
    );
    // The columns are the document's.
    assert_check(
        insert_section(
            &mut writer,
            "KR",
            "BUILT",
            (T0 + 1, clocks.1, clocks.2),
            &built,
        ),
        "as_of_ns IS json_extract",
    );
    assert_check(
        insert_section(
            &mut writer,
            "KR",
            "RANKED",
            clocks,
            &section_json("KR", "RANKED", clocks, None, 2),
        ),
        "status IN",
    );
    // A BUILT section has no why; a NO_MAP one says why and ranks nothing.
    assert_check(
        insert_section(
            &mut writer,
            "KR",
            "BUILT",
            clocks,
            &section_json("KR", "BUILT", clocks, Some("섹터 소속 스냅샷 없음"), 2),
        ),
        "json_type(map_json, '$.why')",
    );
    assert_check(
        insert_section(
            &mut writer,
            "US",
            "NO_MAP",
            clocks,
            &section_json("US", "NO_MAP", clocks, None, 0),
        ),
        "json_type(map_json, '$.why')",
    );
    assert_check(
        insert_section(
            &mut writer,
            "US",
            "NO_MAP",
            clocks,
            &section_json("US", "NO_MAP", clocks, Some("시총 스냅샷 없음"), 1),
        ),
        "json_array_length",
    );
    insert_section(&mut writer, "KR", "BUILT", clocks, &built).expect("a BUILT section");
    insert_section(
        &mut writer,
        "US",
        "NO_MAP",
        clocks,
        &section_json("US", "NO_MAP", clocks, Some("시총 스냅샷 없음"), 0),
    )
    .expect("a NO_MAP section");
    // One section per market.
    assert_refused(
        insert_section(&mut writer, "KR", "BUILT", clocks, &built),
        "UNIQUE constraint failed: runner_sector_rs.market",
    );
    // A NO_MAP section has no members.
    assert_refused(
        insert_member(
            &mut writer,
            "US",
            "US:AAPL",
            (Some("Technology"), Some(1.0), Some(3.0e12)),
            None,
        ),
        "runner_sector_member must belong to a BUILT runner_sector_rs",
    );
    // A member names its sector (its own figures absent where they were not
    // finite); a left-out instrument names why and nothing it was not ranked
    // from; never both, never neither.
    insert_member(&mut writer, "KR", "KR:005930", member, None).expect("a member");
    insert_member(
        &mut writer,
        "KR",
        "KR:000660",
        (Some("전기·전자"), None, None),
        None,
    )
    .expect("a member whose own figures were not finite");
    insert_member(
        &mut writer,
        "KR",
        "KR:035720",
        (None, None, None),
        Some("시총 없음"),
    )
    .expect("a left-out instrument");
    assert_check(
        insert_member(
            &mut writer,
            "KR",
            "KR:000001",
            (Some("화학"), None, None),
            Some("시총 없음"),
        ),
        "(left_out IS NULL) IS (sector IS NOT NULL)",
    );
    assert_check(
        insert_member(&mut writer, "KR", "KR:000002", (None, None, None), None),
        "(left_out IS NULL) IS (sector IS NOT NULL)",
    );
    assert_check(
        insert_member(
            &mut writer,
            "KR",
            "KR:000003",
            (None, Some(1.0), None),
            Some("섹터 분류 없음"),
        ),
        "return_pct IS NULL AND market_cap IS NULL",
    );
    assert_refused(
        insert_member(&mut writer, "KR", "KR:005930", member, None),
        "UNIQUE constraint failed: runner_sector_member.market, runner_sector_member.instrument_id",
    );
    // Never edited.
    assert_immutable(
        exec(
            &mut writer,
            "UPDATE runner_sector_rs SET published_at_ns = published_at_ns + 1",
            [],
        ),
        "runner_sector_rs",
    );
    assert_immutable(
        exec(
            &mut writer,
            "UPDATE runner_sector_member SET sector = '화학'",
            [],
        ),
        "runner_sector_member",
    );
    // A section goes after its members, never under them …
    assert_refused(
        exec(
            &mut writer,
            "DELETE FROM runner_sector_rs WHERE market = 'KR'",
            [],
        ),
        "runner_sector_rs keeps its members",
    );
    // … and a publication replaces a market's section with its members in one
    // transaction, the other market untouched.
    let next = (
        T0 + 86_400_000_000_000,
        T0 + 86_460_000_000_000,
        T0 + 86_461_000_000_000,
    );
    let next_json = section_json("KR", "BUILT", next, None, 1);
    writer
        .write_transaction(|tx| {
            tx.execute("DELETE FROM runner_sector_member WHERE market = 'KR'", [])?;
            tx.execute("DELETE FROM runner_sector_rs WHERE market = 'KR'", [])?;
            tx.execute(
                "INSERT INTO runner_sector_rs
                   (market, status, as_of_ns, computed_at_ns, published_at_ns, map_json)
                 VALUES ('KR', 'BUILT', ?1, ?2, ?3, ?4)",
                params![next.0, next.1, next.2, next_json],
            )?;
            tx.execute(
                "INSERT INTO runner_sector_member (market, instrument_id, sector, return_pct, market_cap)
                 VALUES ('KR', 'KR:005930', '전기·전자', 1.5, 4.2e14)",
                [],
            )?;
            Ok(())
        })
        .expect("a publication replaces the market's section");
    assert_eq!(count(&writer, "runner_sector_rs"), 2);
    assert_eq!(count(&writer, "runner_sector_member"), 1);
}

/// A `runner_structure_zone.v1` document: the fields the DDL mirrors, the
/// anchor, and the zone when there is one.
fn zone_json(instrument: &str, clocks: (i64, i64, i64), capability: &str, zone: bool) -> String {
    let (occurred, available, published) = clocks;
    format!(
        "{{\"schema\":\"runner_structure_zone.v1\",\"capability\":\"{capability}\",\
         \"instrument_id\":\"{instrument}\",\"market\":\"KR\",\"occurred_at_ns\":{occurred},\
         \"available_at_ns\":{available},\"published_at_ns\":{published},\
         \"anchor\":{{\"raw\":7150000,\"scale\":2}},\"zone\":{}}}",
        if zone {
            "{\"lo\":{\"raw\":6900000,\"scale\":2},\"hi\":{\"raw\":7000000,\"scale\":2},\"role\":\"SUPPORT\"}"
        } else {
            "null"
        }
    )
}

fn insert_zone(
    writer: &mut WriterConnection,
    instrument: &str,
    clocks: (i64, i64, i64),
    has_zone: i64,
    json: &str,
) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO runner_structure_zone
           (instrument_id, market, occurred_at_ns, available_at_ns, published_at_ns, has_zone,
            zone_json)
         VALUES (?1, 'KR', ?2, ?3, ?4, ?5, ?6)",
        params![instrument, clocks.0, clocks.1, clocks.2, has_zone, json],
    )
}

/// A zone row is one instrument's latest STRUCTURE.ZONES fact with its own
/// clocks; `has_zone` is the document's zone; a publication replaces the set.
#[test]
fn a_runner_zone_is_its_fact_with_its_clocks_and_a_publication_replaces_the_set() {
    let scratch = Scratch::new("runner-zone");
    let mut writer = scratch.open();
    let clocks = (T0, T0 + 1_000_000_000, T0 + 2_000_000_000);
    // The fact's clocks run forward, then the publication.
    let backwards = (T0, T0 - 1, T0);
    assert_check(
        insert_zone(
            &mut writer,
            "KR:005930",
            backwards,
            1,
            &zone_json("KR:005930", backwards, "STRUCTURE.ZONES", true),
        ),
        "available_at_ns >= occurred_at_ns",
    );
    let unpublished = (T0, T0 + 2, T0 + 1);
    assert_check(
        insert_zone(
            &mut writer,
            "KR:005930",
            unpublished,
            1,
            &zone_json("KR:005930", unpublished, "STRUCTURE.ZONES", true),
        ),
        "published_at_ns >= available_at_ns",
    );
    // It is the zones capability's fact, and `has_zone` is the document's zone.
    assert_check(
        insert_zone(
            &mut writer,
            "KR:005930",
            clocks,
            1,
            &zone_json("KR:005930", clocks, "STRUCTURE.BREAKOUT", true),
        ),
        // SQLite names a CHECK that opens with a literal by that literal.
        "STRUCTURE.ZONES",
    );
    assert_check(
        insert_zone(
            &mut writer,
            "KR:005930",
            clocks,
            1,
            &zone_json("KR:005930", clocks, "STRUCTURE.ZONES", false),
        ),
        "has_zone IS",
    );
    assert_check(
        insert_zone(
            &mut writer,
            "KR:005930",
            clocks,
            0,
            &zone_json("KR:005930", clocks, "STRUCTURE.ZONES", true),
        ),
        "has_zone IS",
    );
    insert_zone(
        &mut writer,
        "KR:005930",
        clocks,
        1,
        &zone_json("KR:005930", clocks, "STRUCTURE.ZONES", true),
    )
    .expect("a zone below the anchor");
    insert_zone(
        &mut writer,
        "KR:000660",
        clocks,
        0,
        &zone_json("KR:000660", clocks, "STRUCTURE.ZONES", false),
    )
    .expect("an anchor with no support zone below it");
    // One row per instrument.
    assert_refused(
        insert_zone(
            &mut writer,
            "KR:005930",
            clocks,
            1,
            &zone_json("KR:005930", clocks, "STRUCTURE.ZONES", true),
        ),
        "UNIQUE constraint failed: runner_structure_zone.instrument_id",
    );
    // Never edited …
    assert_immutable(
        exec(
            &mut writer,
            "UPDATE runner_structure_zone SET published_at_ns = published_at_ns + 1",
            [],
        ),
        "runner_structure_zone",
    );
    // … replaced: an instrument the runner stopped deriving disappears.
    let later = (
        T0 + 3_600_000_000_000,
        T0 + 3_601_000_000_000,
        T0 + 3_602_000_000_000,
    );
    let later_json = zone_json("KR:005930", later, "STRUCTURE.ZONES", true);
    writer
        .write_transaction(|tx| {
            tx.execute("DELETE FROM runner_structure_zone", [])?;
            tx.execute(
                "INSERT INTO runner_structure_zone
                   (instrument_id, market, occurred_at_ns, available_at_ns, published_at_ns,
                    has_zone, zone_json)
                 VALUES ('KR:005930', 'KR', ?1, ?2, ?3, 1, ?4)",
                params![later.0, later.1, later.2, later_json],
            )?;
            Ok(())
        })
        .expect("a publication replaces the zone set");
    assert_eq!(count(&writer, "runner_structure_zone"), 1);
}

/// One `runner_session_floor` row: the columns and the `runner_session_floor.v1`
/// document (`stock_strategy::runner_facts`) they mirror.
struct FloorRow {
    market: &'static str,
    session: &'static str,
    instrument: Option<&'static str>,
    status: &'static str,
    value: Option<f64>,
    basis: Option<&'static str>,
    share: Option<f64>,
    quantile: Option<f64>,
    clocks: (i64, i64, i64),
    json: String,
}

/// A floor set — `(value, basis, share, quantile)` — or why not.
type FloorSet = Result<(f64, &'static str, Option<f64>, Option<f64>), &'static str>;

/// A row of `market`'s floor for `session` (of `instrument` for US).
fn floor_row(
    market: &'static str,
    session: &'static str,
    instrument: Option<&'static str>,
    set: FloorSet,
    clocks: (i64, i64, i64),
) -> FloorRow {
    let (status, value, basis, share, quantile, why) = match set {
        Ok((value, basis, share, quantile)) => {
            ("READY", Some(value), Some(basis), share, quantile, None)
        }
        Err(why) => ("NOT_READY", None, None, None, None, Some(why)),
    };
    let json = serde_json::json!({
        "schema": "runner_session_floor.v1",
        "market": market,
        "session": session,
        "instrument_id": instrument,
        "status": status,
        "value": value,
        "basis": basis,
        "raw_quantile": quantile,
        "regular_share": share,
        "sample_sessions": 14,
        "sample_first": value.map(|_| "2026-09-10"),
        "sample_last": value.map(|_| "2026-10-02"),
        "skipped_sessions": 0,
        "why": why,
        "anchor": null,
        "as_of_ns": clocks.0,
        "computed_at_ns": clocks.1,
        "published_at_ns": clocks.2,
    })
    .to_string();
    FloorRow {
        market,
        session,
        instrument,
        status,
        value,
        basis,
        share,
        quantile,
        clocks,
        json,
    }
}

fn insert_floor(writer: &mut WriterConnection, row: &FloorRow) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO runner_session_floor
           (market, session, instrument_id, status, floor_value, basis, regular_share,
            raw_quantile, sample_sessions, skipped_sessions, as_of_ns, computed_at_ns,
            published_at_ns, floor_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 14, 0, ?9, ?10, ?11, ?12)",
        params![
            row.market,
            row.session,
            row.instrument,
            row.status,
            row.value,
            row.basis,
            row.share,
            row.quantile,
            row.clocks.0,
            row.clocks.1,
            row.clocks.2,
            row.json,
        ],
    )
}

/// A session floor is the runner's X-1 floor for one KR session or one US
/// instrument and session: set with its value and its market's term, or not
/// and why; it says when it is of; a market's publication replaces its rows;
/// nothing is ever edited.
#[test]
fn a_runner_session_floor_is_one_per_kr_session_and_us_instrument_and_says_when() {
    let scratch = Scratch::new("runner-session-floor");
    let mut writer = scratch.open();
    let clocks = (T0, T0 + 1_000_000_000, T0 + 61_000_000_000);
    let kr = Ok((2.5e9, "regular_quantile_recalibrated", None, Some(2.5e9)));
    let us = Ok((4.1e6, "regular_volume_share_of_threshold", Some(0.41), None));
    insert_floor(
        &mut writer,
        &floor_row("KR", "2026-10-05", None, kr, clocks),
    )
    .expect("KR's floor for the session");
    insert_floor(
        &mut writer,
        &floor_row("US", "2026-10-05", Some("US:NVDA"), us, clocks),
    )
    .expect("an instrument's US floor");
    insert_floor(
        &mut writer,
        &floor_row(
            "US",
            "2026-10-05",
            Some("US:AAPL"),
            Err("9 usable sessions of the regular share, fewer than 10 (0 skipped)"),
            clocks,
        ),
    )
    .expect("an instrument's unset US floor, with why");

    // One per KR session, one per US instrument and session.
    for duplicate in [
        floor_row("KR", "2026-10-05", None, kr, clocks),
        floor_row("US", "2026-10-05", Some("US:NVDA"), us, clocks),
    ] {
        assert_refused(
            insert_floor(&mut writer, &duplicate),
            "UNIQUE constraint failed: index 'ux_runner_session_floor'",
        );
    }
    assert_check(
        insert_floor(
            &mut writer,
            &floor_row("KR", "2026-10-06", Some("KR:005930"), kr, clocks),
        ),
        "(market = 'KR') IS (instrument_id IS NULL)",
    );
    assert_check(
        insert_floor(
            &mut writer,
            &floor_row("US", "2026-10-06", None, us, clocks),
        ),
        "(market = 'KR') IS (instrument_id IS NULL)",
    );
    // Its clocks in order.
    let early = (T0, T0 - 1, T0);
    assert_check(
        insert_floor(&mut writer, &floor_row("KR", "2026-10-07", None, kr, early)),
        "computed_at_ns >= as_of_ns",
    );
    let unpublished = (T0, T0 + 2, T0 + 1);
    assert_check(
        insert_floor(
            &mut writer,
            &floor_row("KR", "2026-10-07", None, kr, unpublished),
        ),
        "published_at_ns >= computed_at_ns",
    );
    // The columns are the document's.
    let mut drifted = floor_row("KR", "2026-10-07", None, kr, clocks);
    drifted.value = Some(2.6e9);
    assert_check(
        insert_floor(&mut writer, &drifted),
        "floor_value IS json_extract",
    );
    // A set floor has its value and basis, an unset one why and neither; the
    // share is US's, the quantile KR's.
    let mut bare = floor_row("KR", "2026-10-07", None, kr, clocks);
    bare.basis = None;
    bare.json = bare
        .json
        .replace("\"regular_quantile_recalibrated\"", "null");
    assert_check(
        insert_floor(&mut writer, &bare),
        "(status = 'READY') IS (basis IS NOT NULL)",
    );
    let mut silent = floor_row("KR", "2026-10-07", None, Err("x"), clocks);
    silent.json = silent.json.replace("\"why\":\"x\"", "\"why\":null");
    assert_check(
        insert_floor(&mut writer, &silent),
        "(status = 'NOT_READY') IS (json_type(floor_json, '$.why') IS 'text')",
    );
    assert_check(
        insert_floor(
            &mut writer,
            &floor_row(
                "KR",
                "2026-10-07",
                None,
                Ok((2.5e9, "regular_quantile_recalibrated", Some(0.4), None)),
                clocks,
            ),
        ),
        "regular_share IS NULL OR market = 'US'",
    );
    assert_eq!(count(&writer, "runner_session_floor"), 3);

    // Never edited …
    assert_immutable(
        exec(
            &mut writer,
            "UPDATE runner_session_floor SET published_at_ns = published_at_ns + 1",
            [],
        ),
        "runner_session_floor",
    );
    // … replaced, one market at a time: the next session's rows take the
    // market's place and the other market's stand.
    let next = floor_row(
        "US",
        "2026-10-06",
        Some("US:NVDA"),
        us,
        (
            T0 + 86_400_000_000_000,
            T0 + 86_401_000_000_000,
            T0 + 86_402_000_000_000,
        ),
    );
    writer
        .write_transaction(|tx| {
            tx.execute("DELETE FROM runner_session_floor WHERE market = 'US'", [])?;
            tx.execute(
                "INSERT INTO runner_session_floor
                   (market, session, instrument_id, status, floor_value, basis, regular_share,
                    raw_quantile, sample_sessions, skipped_sessions, as_of_ns, computed_at_ns,
                    published_at_ns, floor_json)
                 VALUES ('US', ?1, ?2, 'READY', ?3, ?4, ?5, NULL, 14, 0, ?6, ?7, ?8, ?9)",
                params![
                    next.session,
                    next.instrument,
                    next.value,
                    next.basis,
                    next.share,
                    next.clocks.0,
                    next.clocks.1,
                    next.clocks.2,
                    next.json,
                ],
            )?;
            Ok(())
        })
        .expect("a publication replaces the market's floors");
    assert_eq!(count(&writer, "runner_session_floor"), 2);
}

// ── candidate supersession (generation 17) ──────────────────────────────────

/// A registered package row of `S04_SWING_BREAKOUT@version`, id `package_id`.
fn register_package(writer: &mut WriterConnection, package_id: &str, version: &str) {
    exec(
        writer,
        "INSERT INTO package_record (package_id, strategy_id, version, package_hash,
           fingerprint, ir_hash, manifest_json, spkg_pb, created_at_ns)
         VALUES (?1, 'S04_SWING_BREAKOUT', ?2, ?1, 'fp', 'ir', '{}', ?3, ?4)",
        params![package_id, version, vec![1_u8], T0],
    )
    .expect("a registered package");
}

fn insert_supersession(
    writer: &mut WriterConnection,
    candidate: &Candidate,
    (from, to, package): (&str, &str, &str),
    decided_at_ns: i64,
    actor: &str,
) -> Result<usize, DomainError> {
    exec(
        writer,
        "INSERT INTO candidate_supersession (candidate_id, strategy_id, from_version,
           to_version, to_package_id, decided_at_ns, actor, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'stockctl packages supersede')",
        params![
            candidate.id(),
            candidate.strategy,
            from,
            to,
            package,
            decided_at_ns,
            actor
        ],
    )
}

/// A supersession links a candidate closed `SUPERSEDED` at its instant, of
/// the strategy and version it names, to a registered package of that
/// strategy at another version — once, and never edited.
#[test]
fn a_supersession_links_a_superseded_candidate_to_the_registered_successor_once() {
    let scratch = Scratch::new("candidate-supersession");
    let mut writer = scratch.open();
    register_package(&mut writer, "pkg-100", "1.0.0");
    register_package(&mut writer, "pkg-130", "1.3.0");
    let at = T0 + 5_000_000_000;
    let superseded = Candidate::discovered(1);
    let expired = Candidate {
        scope: "OTHER_BASE".to_owned(),
        ..Candidate::discovered(1)
    };
    let open = Candidate {
        scope: "OPEN_BASE".to_owned(),
        ..Candidate::discovered(1)
    };
    for candidate in [&superseded, &expired, &open] {
        candidate.insert(&mut writer).expect("the candidate");
    }
    let link = ("1.0.0", "1.3.0", "pkg-130");
    let names_the_close = "must name a candidate of its strategy and version closed SUPERSEDED";
    // Only a candidate closed SUPERSEDED is linked: not one still open, not
    // one closed for another reason.
    assert_refused(
        insert_supersession(&mut writer, &superseded, link, at, "golden"),
        names_the_close,
    );
    superseded
        .clone()
        .closed("SUPERSEDED", at)
        .next()
        .update(&mut writer)
        .expect("closed SUPERSEDED");
    expired
        .clone()
        .closed("HORIZON_EXPIRED", at)
        .next()
        .update(&mut writer)
        .expect("closed HORIZON_EXPIRED");
    for candidate in [&expired, &open] {
        assert_refused(
            insert_supersession(&mut writer, candidate, link, at, "golden"),
            names_the_close,
        );
    }
    // At the close's own instant, of the version the candidate is pinned to.
    assert_refused(
        insert_supersession(&mut writer, &superseded, link, at + 1, "golden"),
        names_the_close,
    );
    assert_refused(
        insert_supersession(
            &mut writer,
            &superseded,
            ("1.2.0", "1.3.0", "pkg-130"),
            at,
            "golden",
        ),
        names_the_close,
    );
    // The successor is a registered package of the strategy at the version
    // the row names, and another version than the candidate's.
    assert_refused(
        insert_supersession(
            &mut writer,
            &superseded,
            ("1.0.0", "1.3.0", "pkg-100"),
            at,
            "golden",
        ),
        "must name a registered package of its strategy at its version",
    );
    assert_check(
        insert_supersession(
            &mut writer,
            &superseded,
            ("1.0.0", "1.0.0", "pkg-100"),
            at,
            "golden",
        ),
        "to_version <> from_version",
    );
    // Someone decided it.
    assert_check(
        insert_supersession(&mut writer, &superseded, link, at, " "),
        "trim(actor",
    );
    insert_supersession(&mut writer, &superseded, link, at, "golden").expect("the link");
    // Once.
    assert_refused(
        insert_supersession(&mut writer, &superseded, link, at, "golden"),
        "UNIQUE constraint failed: candidate_supersession.candidate_id",
    );
    for statement in [
        "UPDATE candidate_supersession SET actor = 'someone else'",
        "DELETE FROM candidate_supersession",
    ] {
        assert_immutable(exec(&mut writer, statement, []), "candidate_supersession");
    }
    assert_eq!(count(&writer, "candidate_supersession"), 1);
}
