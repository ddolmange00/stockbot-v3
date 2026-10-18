//! The read-only runner adapter (`plan/UI.md` §16): what one poll reads from
//! a Rust Shadow runner's state directory, and nothing else.
//!
//! * **Never a writer.** A database is opened `SQLITE_OPEN_READ_ONLY` with
//!   `query_only`, a short busy timeout, and every poll's queries share one
//!   deferred read transaction that ends before the poll returns: no write
//!   lock, no checkpoint, no migration, no lease row, no file created. WAL
//!   readers do not block the runtime's writer.
//! * **A generation is checked, never assumed.** `PRAGMA user_version` must
//!   be exactly the generation this build reads
//!   ([`stock_domain::sqlite::RUNTIME_SCHEMA_VERSION`] and
//!   [`stock_domain::sqlite::EXECUTION_SCHEMA_VERSION`]); an older or newer
//!   file is `UNREADABLE` and its facts are absent (NOT_READY upstream), not
//!   empty.
//! * **Documents through their owners.** `candidate_record.record_json` is
//!   read as [`CandidateRecordWire`] and `position_state.state_json` as
//!   [`PositionState`] — the owning kernel's own parse and checks — and a row
//!   that fails is a [`Defect`], not a dropped fact.
//! * **Market attribution is the deployment's.** The runtime keeps no market
//!   column on a candidate; the runner itself maps an instrument to its
//!   market through `shadow_config.v1` `instruments[]`, so the adapter reads
//!   that list ([`InstrumentMap`]) and never guesses.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::Value;
use stock_position::PositionState;
use stock_runtime::tape::StepItem;
use stock_strategy::lifecycle::CandidateRecordWire;
use stock_strategy::runner_facts::{
    RunnerCandidateListDoc, RunnerCandidateListEventDoc, RunnerConfluenceDoc, RunnerSectorRsDoc,
    RunnerSessionFloorDoc, RunnerZoneDoc,
};

use crate::composition::valuation::MarkDoc;
use crate::legacy_import::SourceStatus;
use crate::supervisor::health::{ChildHealth, SupervisorHealth};

/// `runtime.sqlite`.
pub const RUNTIME_DB: &str = "runtime.sqlite";
/// `execution.sqlite`.
pub const EXECUTION_DB: &str = "execution.sqlite";
/// `human.sqlite` (generation only — its rows are the surface's own ledger).
pub const HUMAN_DB: &str = "human.sqlite";

/// What a state database is called on screen (never its file name or folder).
pub fn db_text(db: &str) -> &'static str {
    match db {
        RUNTIME_DB => "러너 기록",
        EXECUTION_DB => "주문 실행 기록",
        HUMAN_DB => "운영 명령 기록",
        _ => "상태 기록",
    }
}
/// How long a read waits on a lock before it is reported, not retried.
pub const BUSY_TIMEOUT: Duration = Duration::from_millis(250);

/// Rows of one kind a poll reads at most (a bound, not a tuned figure): past
/// it the newest are kept and the count says so.
pub const ROW_CAP: usize = 2_000;
/// The no-trade window a poll reads (the P-05 date picker's 23 days, with room).
pub const NO_TRADE_WINDOW_NS: i64 = 32 * 24 * 3_600 * 1_000_000_000;
/// How far back a closed candidate still shows on the timeline.
pub const TIMELINE_WINDOW_NS: i64 = 3 * 24 * 3_600 * 1_000_000_000;

/// `raw` at `scale` as a decimal string (`"15000.25"`), no rounding.
pub fn decimal(raw: i64, scale: i64) -> String {
    if scale <= 0 {
        return raw.to_string();
    }
    let scale = usize::try_from(scale).unwrap_or(0).min(18);
    let negative = raw < 0;
    let digits = raw.unsigned_abs().to_string();
    let padded = if digits.len() <= scale {
        format!("{}{digits}", "0".repeat(scale + 1 - digits.len()))
    } else {
        digits
    };
    let (whole, fraction) = padded.split_at(padded.len() - scale);
    format!("{}{whole}.{fraction}", if negative { "-" } else { "" })
}

/// Every `<name>_at_ns` column of a carried row becomes `<name>_at`, RFC 3339
/// UTC (`null` when absent): a published time is never a raw integer.
pub fn at_columns(row: &mut Row) {
    let keys: Vec<String> = row
        .keys()
        .filter(|key| key.ends_with("_at_ns"))
        .cloned()
        .collect();
    for key in keys {
        let value = row.remove(&key);
        let at = value
            .as_ref()
            .and_then(Value::as_i64)
            .and_then(|ns| crate::legacy_import::py::rfc3339_micros(ns.div_euclid(1_000)))
            .map_or(Value::Null, Value::String);
        row.insert(key.trim_end_matches("_ns").to_string(), at);
    }
}

/// A `Fixed` (price, money, qty) as a decimal string.
pub fn fixed(value: stock_domain::numeric::Fixed) -> String {
    decimal(value.raw(), i64::from(value.scale()))
}

/// One database file as a poll found it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbFile {
    /// `runtime.sqlite`, …
    pub db: &'static str,
    /// The file.
    pub path: PathBuf,
    /// `OK` (open, the expected generation), `MISSING`, `UNREADABLE`.
    pub status: SourceStatus,
    /// `PRAGMA user_version`, when it could be read.
    pub generation: Option<i64>,
    /// The generation this build reads.
    pub expected: i64,
    /// Why it is not `OK`.
    pub reason: Option<String>,
}

impl DbFile {
    fn failed(
        db: &'static str,
        path: PathBuf,
        expected: i64,
        status: SourceStatus,
        reason: String,
    ) -> DbFile {
        DbFile {
            db,
            path,
            status,
            generation: None,
            expected,
            reason: Some(reason),
        }
    }
}

/// Opens `db` of the state directory `dir` read-only (never creating it) and
/// checks its generation. `Some(conn)` only for an `OK` file. `execution.sqlite`
/// is execd's, in its own directory once deploy moved it there
/// (`crate::deploy::execd_state_dir`, item A).
pub fn open_checked(dir: &Path, db: &'static str, expected: i64) -> (DbFile, Option<Connection>) {
    let path = if db == EXECUTION_DB {
        crate::deploy::execd_state_dir(dir).join(db)
    } else {
        dir.join(db)
    };
    open_path(path, db, expected)
}

/// [`open_checked`] of the file at `path` — the live execd's book
/// (`live-execd/execution.sqlite`, `super::live_book`), which
/// [`crate::deploy::execd_state_dir`] does not name.
pub fn open_path(path: PathBuf, db: &'static str, expected: i64) -> (DbFile, Option<Connection>) {
    if !path.is_file() {
        return (
            DbFile::failed(
                db,
                path,
                expected,
                SourceStatus::Missing,
                format!(
                    "{} 없음 — 아직 만들어지지 않음(자동매매 시작 전)",
                    db_text(db)
                ),
            ),
            None,
        );
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let opened = Connection::open_with_flags(&path, flags).and_then(|conn| {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        conn.pragma_update(None, "query_only", true)?;
        let generation: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        Ok((conn, generation))
    });
    match opened {
        Err(error) => (
            DbFile::failed(
                db,
                path,
                expected,
                SourceStatus::Unreadable,
                format!("{}을 읽기 전용으로 열 수 없음 — {error}", db_text(db)),
            ),
            None,
        ),
        Ok((conn, generation)) if generation == expected => (
            DbFile {
                db,
                path,
                status: SourceStatus::Ok,
                generation: Some(generation),
                expected,
                reason: None,
            },
            Some(conn),
        ),
        Ok((_, generation)) => (
            DbFile {
                db,
                path,
                status: SourceStatus::Unreadable,
                generation: Some(generation),
                expected,
                reason: Some(if generation < expected {
                    format!(
                        "{}이 옛 판(세대 {generation}) — 자동매매가 새 판으로 시작하면 올라감(데스크는 세대 {expected})",
                        db_text(db)
                    )
                } else {
                    format!(
                        "{}이 데스크보다 새 판(세대 {generation}, 데스크는 세대 {expected}) — 데스크 갱신 필요",
                        db_text(db)
                    )
                }),
            },
            None,
        ),
    }
}

/// A row that did not pass its owner's parse.
#[derive(Clone, Debug, PartialEq)]
pub struct Defect {
    /// Table.
    pub table: &'static str,
    /// Its key.
    pub key: String,
    /// Why.
    pub reason: String,
}

// ── deployment inputs ───────────────────────────────────────────────────────

/// `instrument_id → (market, venue symbol)` from the deployment's
/// `shadow_config.v1` files.
#[derive(Clone, Debug, Default)]
pub struct InstrumentMap {
    map: BTreeMap<String, (String, String)>,
    /// Each file read: `(path, status, reason)`.
    pub files: Vec<(PathBuf, SourceStatus, Option<String>)>,
    /// The paper venues the files declare (`shadow_config.v1` `paper[]`),
    /// in file then list order — what the desk's paper model needs of them.
    pub paper: Vec<PaperDecl>,
    /// The live accounts the files declare (`shadow_config.v1` `live[]`,
    /// `crate::live_config::LiveVenueDecl` parsed whole — its env file and
    /// token cache are never read or shown), in file then list order.
    pub live: Vec<crate::live_config::LiveVenueDecl>,
    /// Each `live[]` entry that did not parse: `(file, why)` as one sentence.
    pub live_defects: Vec<String>,
}

/// What the desk reads of one declared paper venue (`shadow_config.v1`
/// `paper[]`, `crate::shadow_config::PaperVenueDecl`): never the env file or
/// anything it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaperDecl {
    /// The internal account label.
    pub account_id: String,
    /// `KR` · `US`, as declared.
    pub market: Option<String>,
    /// The contest whose tradable list gates new risk (`hantoo_mtb_2026`).
    pub contest: Option<String>,
    /// The canonical lake root the contest list is read from.
    pub contest_lake_root: Option<PathBuf>,
    /// How long execd's cash observation may be used, ms (its heartbeat is
    /// half of it, so the status file is restated at least that often).
    pub cash_validity_ms: Option<u64>,
}

impl PaperDecl {
    fn of(item: &Value) -> Option<PaperDecl> {
        let text = |key: &str| item.get(key).and_then(Value::as_str).map(str::to_string);
        Some(PaperDecl {
            account_id: text("account_id")?,
            market: text("market"),
            contest: text("contest"),
            contest_lake_root: text("contest_lake_root").map(PathBuf::from),
            cash_validity_ms: item.get("cash_validity_ms").and_then(Value::as_u64),
        })
    }
}

impl InstrumentMap {
    /// Reads every file whole, then closes it (the runtime and execd read the
    /// same file; nothing holds it open). An instrument named with two
    /// different markets is dropped from the map and reported on its file.
    pub fn load(paths: &[PathBuf]) -> InstrumentMap {
        let mut out = InstrumentMap::default();
        let mut conflicts: Vec<String> = Vec::new();
        for path in paths {
            let text = match std::fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    out.files.push((
                        path.clone(),
                        SourceStatus::Missing,
                        Some("배포 설정 파일 없음".to_string()),
                    ));
                    continue;
                }
                Err(error) => {
                    out.files.push((
                        path.clone(),
                        SourceStatus::Unreadable,
                        Some(format!("읽을 수 없음 — {error}")),
                    ));
                    continue;
                }
            };
            let document: Value = match serde_json::from_slice(&text) {
                Ok(value) => value,
                Err(error) => {
                    out.files.push((
                        path.clone(),
                        SourceStatus::Unreadable,
                        Some(format!("JSON 아님 — {error}")),
                    ));
                    continue;
                }
            };
            out.paper.extend(
                document
                    .get("paper")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(PaperDecl::of),
            );
            for (i, item) in document
                .get("live")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .enumerate()
            {
                match serde_json::from_value::<crate::live_config::LiveVenueDecl>(item.clone()) {
                    Ok(decl) => out.live.push(decl),
                    Err(error) => out.live_defects.push(format!(
                        "{} live[{i}] 형식이 실거래 선언과 다름 — {error}",
                        path.display()
                    )),
                }
            }
            let Some(instruments) = document.get("instruments").and_then(Value::as_array) else {
                out.files.push((
                    path.clone(),
                    SourceStatus::Unreadable,
                    Some("instruments 목록 없음".to_string()),
                ));
                continue;
            };
            let mut skipped = 0usize;
            for item in instruments {
                let id = item.get("instrument_id").and_then(Value::as_str);
                let venue = item.get("venue_symbol");
                let market = venue.and_then(|v| v.get("market")).and_then(Value::as_str);
                let symbol = venue.and_then(|v| v.get("symbol")).and_then(Value::as_str);
                let (Some(id), Some(market @ ("KR" | "US")), Some(symbol)) = (id, market, symbol)
                else {
                    skipped += 1;
                    continue;
                };
                match out.map.get(id) {
                    Some((known, _)) if known != market => conflicts.push(id.to_string()),
                    _ => {
                        out.map
                            .insert(id.to_string(), (market.to_string(), symbol.to_string()));
                    }
                }
            }
            let reason = (skipped > 0).then(|| format!("형식이 맞지 않는 종목 {skipped}건 제외"));
            out.files.push((path.clone(), SourceStatus::Ok, reason));
        }
        for id in &conflicts {
            out.map.remove(id);
        }
        if !conflicts.is_empty()
            && let Some(last) = out.files.last_mut()
        {
            let note = format!(
                "종목의 시장이 설정마다 다름 — 귀속하지 않음: {}",
                conflicts.join(", ")
            );
            last.2 = Some(match last.2.take() {
                Some(reason) => format!("{reason}; {note}"),
                None => note,
            });
        }
        out
    }

    /// [`InstrumentMap::load`], parsed again only when a file's length or
    /// modification time moved (the deployment's `shadow_config.v1` is
    /// ~0.5 MB and changes on a redeploy, not every poll).
    pub fn load_cached(paths: &[PathBuf]) -> InstrumentMap {
        type Key = Vec<(PathBuf, Option<(u64, std::time::SystemTime)>)>;
        static CACHE: std::sync::Mutex<Option<(Key, InstrumentMap)>> = std::sync::Mutex::new(None);
        let key: Key = paths
            .iter()
            .map(|path| {
                let meta = std::fs::metadata(path)
                    .ok()
                    .and_then(|m| Some((m.len(), m.modified().ok()?)));
                (path.clone(), meta)
            })
            .collect();
        let mut cache = CACHE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((known, map)) = cache.as_ref()
            && *known == key
            && key.iter().all(|(_, meta)| meta.is_some())
        {
            return map.clone();
        }
        let map = InstrumentMap::load(paths);
        *cache = Some((key, map.clone()));
        map
    }

    /// The declared paper venue of `account_id`, when a file declares one.
    pub fn paper_decl(&self, account_id: &str) -> Option<&PaperDecl> {
        self.paper.iter().find(|decl| decl.account_id == account_id)
    }

    /// Whether the files declare `account_id` live (`live[]`): its orders are its own execd's
    /// (`live-execd/execution.sqlite`), never the deployment's Shadow / paper book.
    pub fn is_live(&self, account_id: &str) -> bool {
        self.live.iter().any(|decl| decl.account_id == account_id)
    }

    /// The market of `instrument_id`, when the deployment names it.
    pub fn market(&self, instrument_id: &str) -> Option<&str> {
        self.map
            .get(instrument_id)
            .map(|(market, _)| market.as_str())
    }

    /// The venue symbol of `instrument_id`.
    pub fn symbol(&self, instrument_id: &str) -> Option<&str> {
        self.map
            .get(instrument_id)
            .map(|(_, symbol)| symbol.as_str())
    }

    /// The instrument ids the deployment names with this market and venue
    /// symbol (the instrument page's reverse lookup, plan/UI.md §19).
    pub fn ids_of(&self, market: &str, symbol: &str) -> Vec<String> {
        self.map
            .iter()
            .filter(|(_, (m, s))| m == market && s == symbol)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Every attributed instrument: `(instrument_id, market, venue symbol)`
    /// (the atlas marks the ones a deployment names — plan/UI.md §21).
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.map
            .iter()
            .map(|(id, (market, symbol))| (id.as_str(), market.as_str(), symbol.as_str()))
    }

    /// Whether any deployment configuration was given.
    pub fn configured(&self) -> bool {
        !self.files.is_empty()
    }
}

/// One published health document.
#[derive(Clone, Debug)]
pub enum Doc<T> {
    /// Absent.
    Missing,
    /// Present but not the published shape.
    Unreadable(String),
    /// Parsed; also the raw document (the child's own statement is carried
    /// verbatim, `supervisor/health.rs`).
    Loaded(Box<T>, Value),
}

fn read_doc<T: serde::de::DeserializeOwned>(path: &Path) -> Doc<T> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Doc::Missing,
        Err(error) => return Doc::Unreadable(format!("읽을 수 없음 — {error}")),
    };
    let raw: Value = match serde_json::from_slice(&bytes) {
        Ok(raw) => raw,
        Err(error) => return Doc::Unreadable(format!("JSON 아님 — {error}")),
    };
    match serde_json::from_value::<T>(raw.clone()) {
        Ok(parsed) => Doc::Loaded(Box::new(parsed), raw),
        Err(error) => Doc::Unreadable(format!("감독기 문서 형식이 아님 — {error}")),
    }
}

/// `<state-dir>/health/*.json` as the supervisor published them.
#[derive(Clone, Debug)]
pub struct HealthDocs {
    /// `health/stockctl.json`.
    pub stockctl: Doc<SupervisorHealth>,
    /// Every other `health/*.json`, by file stem, in name order.
    pub children: Vec<(String, Doc<ChildHealth>)>,
}

impl HealthDocs {
    /// Reads the directory; each file is read whole and closed.
    pub fn read(state_dir: &Path) -> HealthDocs {
        let dir = crate::supervisor::health::directory(state_dir);
        let stockctl = read_doc::<SupervisorHealth>(&dir.join("stockctl.json"));
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok())
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| {
                        // `sla.json` is the SLA sampler's report (`observability::SLA_FILE`), not a
                        // service's health document.
                        name.ends_with(".json")
                            && name != "stockctl.json"
                            && name != crate::observability::SLA_FILE
                            && !name.starts_with('.')
                    })
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        let children = names
            .into_iter()
            .map(|name| {
                let stem = name.trim_end_matches(".json").to_string();
                (stem, read_doc::<ChildHealth>(&dir.join(&name)))
            })
            .collect();
        HealthDocs { stockctl, children }
    }

    /// The child document of `stem` (`stock-runtime`, …).
    pub fn child(&self, stem: &str) -> Option<&Doc<ChildHealth>> {
        self.children
            .iter()
            .find(|(name, _)| name == stem)
            .map(|(_, doc)| doc)
    }
}

// ── rows ────────────────────────────────────────────────────────────────────

/// `execution_accounts`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub account_id: String,
    pub market: String,
    pub currency: String,
    pub scale: i64,
    pub opening: i64,
    pub cash: i64,
    pub reserved: i64,
    pub deployed: i64,
    pub open_fee_basis: i64,
    pub accrued_fee: i64,
    pub realized_pnl: i64,
    pub revision: i64,
}

/// `kill_switch` + `human_account_control` of one account.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Control {
    pub kill: Option<(bool, String, String, i64)>,
    pub human: Option<(i64, bool, bool, i64)>,
    /// The engaged scoped kills (`kill_scopes`, lead 46 2026-10-13):
    /// `(<kind>:<id>, reason, actor, engaged_at_unix_s)`, by scope.
    pub scopes: Vec<(String, String, String, i64)>,
}

/// One account's controls as the runtime itself reads them
/// (`service::durable::control::account_control` — the reader `kill_view`
/// uses for every new-risk gate). The raw rows above are what is written;
/// this is what they mean: a lost, one-sided, negative-revision or
/// receipt-contradicted pair is [`ControlView::Unreadable`], which every gate
/// treats as an engaged kill (`STRATEGY.md` §8 판독불가 = ACTIVE).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ControlView {
    /// No control was ever put on the account: the open state.
    Absent,
    /// The authoritative control.
    Read {
        revision: u64,
        kill_engaged: bool,
        paused: bool,
        reconcile_requested: bool,
    },
    /// The rows cannot be trusted; why.
    Unreadable(String),
}

impl ControlView {
    /// The runtime's reading of `account_id` on `conn` (read-only).
    pub fn of(conn: &Connection, account_id: &str) -> ControlView {
        match crate::service::durable::control::account_control(conn, account_id) {
            Ok(None) => ControlView::Absent,
            Ok(Some(control)) => ControlView::Read {
                revision: control.revision,
                kill_engaged: control.kill_engaged,
                paused: control.paused,
                reconcile_requested: control.reconcile_requested,
            },
            Err(error) => ControlView::Unreadable(error.to_string()),
        }
    }

    /// `ABSENT|CLEAR|ENGAGED|UNREADABLE` — the four states `KillView` names.
    pub const fn code(&self) -> &'static str {
        match self {
            ControlView::Absent => "ABSENT",
            ControlView::Read {
                kill_engaged: true, ..
            } => "ENGAGED",
            ControlView::Read { .. } => "CLEAR",
            ControlView::Unreadable(_) => "UNREADABLE",
        }
    }

    /// The revision the runtime compares a command against: 0 for no row
    /// (`human_revision`), none for rows it cannot read — never coerced.
    pub const fn revision(&self) -> Option<u64> {
        match self {
            ControlView::Absent => Some(0),
            ControlView::Read { revision, .. } => Some(*revision),
            ControlView::Unreadable(_) => None,
        }
    }
}

/// One candidate row, parsed by its owner.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub instrument_id: String,
    pub record: CandidateRecordWire,
}

/// `position_state`, parsed by its owner.
#[derive(Clone, Debug)]
pub struct Position {
    pub position_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub lot_id: String,
    pub applied_cursor: i64,
    pub row_version: i64,
    pub updated_at_ns: i64,
    pub state: PositionState,
    pub state_raw: Value,
    pub sidecar: Value,
}

/// `no_trade_record` (lenient: the table's CHECKs already hold the keys).
#[derive(Clone, Debug, PartialEq)]
pub struct NoTrade {
    pub candidate_id: String,
    pub instrument_id: String,
    pub decided_at_ns: i64,
    pub counterfactual: String,
    pub data_quality: String,
    pub reasons: Vec<String>,
    pub record: Value,
    pub outcome: Option<(i64, Value)>,
}

/// `open_positions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lot {
    pub position_id: String,
    pub account_id: String,
    pub market: String,
    pub instrument_id: String,
    pub qty: String,
    pub avg_price: String,
    pub strategy: String,
    pub package_version: String,
    pub scenario_id: String,
    pub scenario_revision: i64,
    pub opened_at_ns: i64,
    pub updated_at_ns: i64,
    pub state_revision: i64,
}

/// A runtime-side row carried as JSON (reservations, pending buys, open orders).
pub type Row = serde_json::Map<String, Value>;

/// `decision_run` + its tape's recency.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub run_id: String,
    pub account_id: String,
    pub replay_mode: String,
    pub opened_at_ns: i64,
    pub sealed_at_ns: Option<i64>,
    pub link_count: i64,
    pub last_seq: Option<i64>,
    pub last_kind: Option<String>,
}

/// `writer_lease`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub db: &'static str,
    pub writer: String,
    pub pid: i64,
    pub acquired_at_ns: i64,
    pub heartbeat_ns: i64,
}

/// `alerts`.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    pub alert_id: String,
    pub severity: String,
    pub state: String,
    pub incident_id: Option<String>,
    pub first_seen_ns: i64,
    pub last_seen_ns: i64,
    pub count: i64,
    pub evidence: Value,
}

/// The registry's active deployment set.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packages {
    pub active_revision: Option<i64>,
    /// `(strategy_id, package_id, version, runtime_state)`.
    pub members: Vec<(String, String, Option<String>, String)>,
}

/// `runtime_heartbeat` (generation 10: the runtime writes it once a second
/// while a Shadow runner is booted).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heartbeat {
    pub writer: String,
    pub pid: i64,
    pub sequence: i64,
    pub execution_mode: String,
    pub sent_at_ns: i64,
    pub phase: String,
}

/// The runner's display valuation (generation 10, `valuation.sql`), each
/// document read through its owner where it has one (`MarkDoc`).
#[derive(Clone, Debug, Default)]
pub struct DisplayFacts {
    /// `instrument_id → mark`.
    pub marks: BTreeMap<String, MarkDoc>,
    /// `(scope, subject_id) → document`.
    pub valuations: BTreeMap<(String, String), Value>,
    /// The publication instant the rows state (one per snapshot; the newest
    /// when a torn read ever saw two).
    pub published_at_ns: Option<i64>,
}

/// One instrument's place in its market's published sector cross-section
/// (`runner_sector_member`, generation 17): the sector the runner matched it
/// to, or why the section left it out.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct RunnerMember {
    /// Its sector (a member).
    pub sector: Option<String>,
    /// Why the section left it out.
    pub left_out: Option<String>,
}

/// The runner's published sector cross-sections (generation 17,
/// `runner_sector_rs` · `runner_sector_member`), each section read through
/// its owner (`RunnerSectorRsDoc`, validated) — a section that is not is a
/// [`Defect`] and left out with its members.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunnerSections {
    /// `market → section`.
    pub sections: BTreeMap<String, RunnerSectorRsDoc>,
    /// `(market, instrument_id) → member row` of a section read.
    pub members: BTreeMap<(String, String), RunnerMember>,
}

/// One open order as a person's `ORDER_CANCEL` / `ORDER_MODIFY` is evaluated against it
/// (STAGE-BOUNDARIES §9-3) — read by the runtime's own reader
/// (`service::durable::control::human_orders`, de bc4cdb31a), never by a copy of its rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrderReading {
    /// Its plan is a person's: only such an order is cancelled or corrected by a command.
    pub human: bool,
    /// Working at the venue: not ended, no cancel pending, its state known.
    pub working: bool,
    /// A cancel of it is in flight (an attempt the venue has not refused).
    pub cancelling: bool,
    /// The lot it was placed for (`<account>:<lot id>`).
    pub position_id: String,
    /// Filled so far, a decimal at the quantity's scale.
    pub filled: String,
    /// A person's take-profit (`HUMAN_TP`, §9-3 U9): the lot's resting `LIMIT` sell of its whole
    /// quantity — a correction moves its price alone, a cancel retires the line.
    pub take_profit: bool,
}

/// What one poll read from `runtime.sqlite`.
#[derive(Clone, Debug, Default)]
pub struct RuntimeFacts {
    /// The runner's marks and valuation (generation 10).
    pub display: DisplayFacts,
    /// The runner's sector cross-sections (generation 17).
    pub runner: RunnerSections,
    /// This deployment's `runtime_heartbeat` row, when one was written.
    pub heartbeat: Option<Heartbeat>,
    pub accounts: Vec<Account>,
    pub controls: BTreeMap<String, Control>,
    /// The runtime's reading of each account's controls ([`ControlView`]).
    pub control_views: BTreeMap<String, ControlView>,
    /// Every open candidate.
    pub open: Vec<Candidate>,
    /// Closed candidates ended within [`TIMELINE_WINDOW_NS`] (the newest [`ROW_CAP`]).
    pub recently_closed: Vec<Candidate>,
    /// `(instrument_id, terminal_reason, count)` over every closed candidate.
    pub closed_counts: Vec<(String, String, i64)>,
    /// `instrument_id → (family, decision_at_ns)`.
    pub families: BTreeMap<String, (String, i64)>,
    /// No-trade records decided within [`NO_TRADE_WINDOW_NS`] (the newest [`ROW_CAP`]).
    pub no_trades: Vec<NoTrade>,
    /// Every `position_state` row whose phase is not CLOSED.
    pub positions: Vec<Position>,
    /// The runner's watch and candidate lists as last published (generation 28,
    /// [`candidate_list_rows`]): both markets, every row that validates.
    pub lists: Vec<RunnerCandidateListDoc>,
    /// Closed positions per account.
    pub closed_positions: BTreeMap<String, i64>,
    pub lots: Vec<Lot>,
    pub reservations: Vec<(String, Row)>,
    pub pending_buys: Vec<(String, Row)>,
    pub open_orders: Vec<(String, Row)>,
    /// `intent_id →` how a person's `ORDER` command reads that open order ([`OrderReading`]),
    /// or why its account and instrument could not be read. An open order with no entry has no
    /// execution record.
    pub order_readings: BTreeMap<String, Result<OrderReading, String>>,
    pub runs: Vec<Run>,
    pub issued_seq: Option<i64>,
    pub journal_at_ns: Option<i64>,
    pub alerts: Vec<Alert>,
    pub packages: Packages,
    pub lease: Option<Lease>,
    pub defects: Vec<Defect>,
}

/// `execution.sqlite fills`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fill {
    pub fill_id: String,
    pub order_id: String,
    pub account_id: String,
    pub instrument_id: String,
    pub side: String,
    pub qty: String,
    pub price: String,
    pub fee: String,
    pub attribution: String,
    pub occurred_at_ns: i64,
}

/// What one poll read from `execution.sqlite`.
#[derive(Clone, Debug, Default)]
pub struct ExecFacts {
    /// The newest [`ROW_CAP`] fills.
    pub fills: Vec<Fill>,
    /// The newest [`ROW_CAP`] orders, as JSON rows, with their account.
    pub orders: Vec<(String, Row)>,
    pub lease: Option<Lease>,
}

// ── queries ─────────────────────────────────────────────────────────────────

pub(crate) type Sql<T> = rusqlite::Result<T>;

fn lease(conn: &Connection, db: &'static str) -> Sql<Option<Lease>> {
    conn.query_row(
        "SELECT writer, pid, acquired_at_ns, heartbeat_ns FROM writer_lease LIMIT 1",
        [],
        |r| {
            Ok(Lease {
                db,
                writer: r.get(0)?,
                pid: r.get(1)?,
                acquired_at_ns: r.get(2)?,
                heartbeat_ns: r.get(3)?,
            })
        },
    )
    .optional()
}

pub(crate) fn candidate_rows(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
    defects: &mut Vec<Defect>,
) -> Sql<Vec<Candidate>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(args, |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (candidate_id, instrument_id, json) = row?;
        match serde_json::from_str::<CandidateRecordWire>(&json) {
            Ok(record) => out.push(Candidate {
                instrument_id,
                record,
            }),
            Err(error) => defects.push(Defect {
                table: "candidate_record",
                key: candidate_id,
                reason: format!("CandidateRecordWire 로 읽을 수 없음 — {error}"),
            }),
        }
    }
    Ok(out)
}

/// One open candidate by id (request-time).
pub fn candidate_by_id(
    conn: &Connection,
    candidate_id: &str,
) -> Sql<Option<Result<Candidate, String>>> {
    conn.query_row(
        "SELECT instrument_id, record_json FROM candidate_record WHERE candidate_id = ?1",
        [candidate_id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
    )
    .optional()
    .map(|found| {
        found.map(|(instrument_id, json)| {
            serde_json::from_str::<CandidateRecordWire>(&json)
                .map(|record| Candidate {
                    instrument_id,
                    record,
                })
                .map_err(|error| format!("CandidateRecordWire 로 읽을 수 없음 — {error}"))
        })
    })
}

/// The candidate's `candidate_tag` row (`candidate_tags.v1`, runtime generation 15 — recorded once
/// after discovery by the display publisher, `composition/candidate_tags.rs`): `None` before it is
/// recorded, the parse error when the document is not a `CandidateTagsDoc`.
pub fn candidate_tags_of(
    conn: &Connection,
    candidate_id: &str,
) -> Sql<Option<Result<stock_strategy::candidate_tags::CandidateTagsDoc, String>>> {
    conn.query_row(
        "SELECT tags_json FROM candidate_tag WHERE candidate_id = ?1",
        [candidate_id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map(|found| {
        found.map(|json| {
            serde_json::from_str(&json)
                .map_err(|error| format!("candidate_tags.v1 로 읽을 수 없음 — {error}"))
        })
    })
}

/// Candidates of one lane, newest first (request-time). `state` and the
/// optional `entry_state`/`terminal_reason` are the table's own vocabulary.
pub fn lane_rows(
    conn: &Connection,
    state: &str,
    detail: Option<&str>,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<Candidate>> {
    let order = if state == "CLOSED" {
        "ended_at_ns DESC"
    } else {
        "created_at_ns DESC"
    };
    let (filter, arg) = match (state, detail) {
        ("CLOSED", Some(reason)) => ("state = 'CLOSED' AND terminal_reason = ?1", Some(reason)),
        ("SCENARIO_READY", Some(entry)) => {
            ("state = 'SCENARIO_READY' AND entry_state = ?1", Some(entry))
        }
        _ => ("state = ?1", Some(state)),
    };
    let sql = format!(
        "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE {filter} ORDER BY {order}, candidate_id"
    );
    let arg = arg.unwrap_or(state).to_string();
    candidate_rows(conn, &sql, &[&arg], defects)
}

pub(crate) fn position_rows(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
    defects: &mut Vec<Defect>,
) -> Sql<Vec<Position>> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(args, |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (
            position_id,
            account_id,
            instrument_id,
            lot_id,
            applied_cursor,
            row_version,
            updated_at_ns,
            state_json,
            sidecar_json,
        ) = row?;
        let parsed = serde_json::from_str::<PositionState>(&state_json)
            .map_err(|error| format!("PositionState 로 읽을 수 없음 — {error}"))
            .and_then(|state| {
                let raw: Value =
                    serde_json::from_str(&state_json).map_err(|error| error.to_string())?;
                let sidecar: Value = serde_json::from_str(&sidecar_json)
                    .map_err(|error| format!("sidecar_json — {error}"))?;
                Ok((state, raw, sidecar))
            });
        match parsed {
            Ok((state, state_raw, sidecar)) => out.push(Position {
                position_id,
                account_id,
                instrument_id,
                lot_id,
                applied_cursor,
                row_version,
                updated_at_ns,
                state,
                state_raw,
                sidecar,
            }),
            Err(reason) => defects.push(Defect {
                table: "position_state",
                key: position_id,
                reason,
            }),
        }
    }
    Ok(out)
}

pub(crate) const POSITION_COLUMNS: &str = "position_id, account_id, instrument_id, lot_id, applied_cursor, row_version, updated_at_ns, state_json, sidecar_json";

/// One position by id (request-time).
pub fn position_by_id(
    conn: &Connection,
    position_id: &str,
) -> Sql<Option<Result<Position, String>>> {
    let mut defects = Vec::new();
    let rows = position_rows(
        conn,
        &format!("SELECT {POSITION_COLUMNS} FROM position_state WHERE position_id = ?1"),
        &[&position_id],
        &mut defects,
    )?;
    Ok(
        match (rows.into_iter().next(), defects.into_iter().next()) {
            (Some(position), _) => Some(Ok(position)),
            (None, Some(defect)) => Some(Err(defect.reason)),
            (None, None) => None,
        },
    )
}

/// Positions of one account and instrument (request-time, for P-02).
pub fn position_ids_for(conn: &Connection, instrument_id: &str) -> Sql<Vec<(String, String)>> {
    let mut stmt = conn.prepare("SELECT position_id, account_id FROM position_state WHERE instrument_id = ?1 ORDER BY updated_at_ns DESC, position_id")?;
    let rows = stmt.query_map([instrument_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The runner's watch and candidate lists (generation 28, `runner_candidate_lists`,
/// `plan/impl/FLOW-1018.md` §1-3) of `market` (`None` = both), in candidate order: each
/// `list_json` read as its owner's document ([`RunnerCandidateListDoc`]) and validated by it — a
/// row that does not parse or validate is a [`Defect`], never a dropped fact.
pub fn candidate_list_rows(
    conn: &Connection,
    market: Option<&str>,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<RunnerCandidateListDoc>> {
    let mut stmt = conn.prepare(
        "SELECT candidate_id, list_json FROM runner_candidate_lists \
         WHERE ?1 IS NULL OR market = ?1 ORDER BY candidate_id",
    )?;
    let rows = stmt.query_map([market], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (candidate_id, json) = row?;
        let doc = serde_json::from_str::<RunnerCandidateListDoc>(&json)
            .map_err(|error| format!("runner_candidate_lists.v1 로 읽을 수 없음 — {error}"))
            .and_then(|doc| {
                doc.validate()
                    .map(|()| doc)
                    .map_err(|rule| format!("목록 행이 문서 규칙을 어김 — {rule}"))
            });
        match doc {
            Ok(doc) => out.push(doc),
            Err(reason) => defects.push(Defect {
                table: "runner_candidate_lists",
                key: candidate_id,
                reason,
            }),
        }
    }
    Ok(out)
}

/// The moves on and off the runner's lists (generation 28, `runner_candidate_list_events`) of
/// `market` at or after `since_ns`, newest first (then by candidate): each `event_json` read as
/// [`RunnerCandidateListEventDoc`] and validated — a row that does not is a [`Defect`].
pub fn candidate_list_events(
    conn: &Connection,
    market: &str,
    since_ns: i64,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<RunnerCandidateListEventDoc>> {
    let mut stmt = conn.prepare(
        "SELECT candidate_id, at_ns, kind, event_json FROM runner_candidate_list_events \
         WHERE market = ?1 AND at_ns >= ?2 ORDER BY at_ns DESC, candidate_id, kind",
    )?;
    let rows = stmt.query_map(params![market, since_ns], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (candidate_id, at_ns, kind, json) = row?;
        let doc = serde_json::from_str::<RunnerCandidateListEventDoc>(&json)
            .map_err(|error| format!("runner_candidate_list_event.v1 로 읽을 수 없음 — {error}"))
            .and_then(|doc| {
                doc.validate()
                    .map(|()| doc)
                    .map_err(|rule| format!("목록 이동 행이 문서 규칙을 어김 — {rule}"))
            });
        match doc {
            Ok(doc) => out.push(doc),
            Err(reason) => defects.push(Defect {
                table: "runner_candidate_list_events",
                key: format!("{candidate_id}@{at_ns}#{kind}"),
                reason,
            }),
        }
    }
    Ok(out)
}

fn no_trade_from(
    row: (
        String,
        i64,
        String,
        String,
        String,
        Option<i64>,
        Option<String>,
    ),
) -> Result<NoTrade, Defect> {
    let (candidate_id, decided_at_ns, counterfactual, data_quality, json, labeled, label) = row;
    let record: Value = serde_json::from_str(&json).map_err(|error| Defect {
        table: "no_trade_record",
        key: format!("{candidate_id}@{decided_at_ns}"),
        reason: format!("record_json — {error}"),
    })?;
    let reasons = record
        .get("reasons")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let instrument_id = record
        .get("instrument_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let outcome = match (labeled, label) {
        (Some(at), Some(text)) => Some((at, serde_json::from_str(&text).unwrap_or(Value::Null))),
        _ => None,
    };
    Ok(NoTrade {
        candidate_id,
        instrument_id,
        decided_at_ns,
        counterfactual,
        data_quality,
        reasons,
        record,
        outcome,
    })
}

const NO_TRADE_SELECT: &str = "SELECT r.candidate_id, r.decided_at_ns, r.counterfactual, r.data_quality, r.record_json, o.labeled_at_ns, o.label_json \
     FROM no_trade_record r LEFT JOIN no_trade_outcome o ON o.candidate_id = r.candidate_id AND o.decided_at_ns = r.decided_at_ns";

pub(crate) fn no_trade_rows(
    conn: &Connection,
    filter: &str,
    args: &[&dyn rusqlite::ToSql],
    limit: usize,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<NoTrade>> {
    let sql = format!(
        "{NO_TRADE_SELECT} {filter} ORDER BY r.decided_at_ns DESC, r.candidate_id LIMIT {limit}"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(args, |r| {
        Ok((
            r.get(0)?,
            r.get(1)?,
            r.get(2)?,
            r.get(3)?,
            r.get(4)?,
            r.get(5)?,
            r.get(6)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        match no_trade_from(row?) {
            Ok(record) => out.push(record),
            Err(defect) => defects.push(defect),
        }
    }
    Ok(out)
}

/// No-trade records decided in `[from_ns, to_ns)` (request-time, P-05).
pub fn no_trades_between(
    conn: &Connection,
    from_ns: i64,
    to_ns: i64,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<NoTrade>> {
    no_trade_rows(
        conn,
        "WHERE r.decided_at_ns >= ?1 AND r.decided_at_ns < ?2",
        &[&from_ns, &to_ns],
        ROW_CAP * 5,
        defects,
    )
}

/// No-trade records of one candidate, newest first (request-time, P-02).
pub fn no_trades_of(
    conn: &Connection,
    candidate_id: &str,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<NoTrade>> {
    no_trade_rows(
        conn,
        "WHERE r.candidate_id = ?1",
        &[&candidate_id],
        100,
        defects,
    )
}

/// Tape links naming `needle` in their id, newest first (request-time, P-02).
pub fn tape_links_naming(conn: &Connection, needle: &str) -> Sql<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT run_id, link_id, parent_link_id, kind, engine_delivery_seq FROM decision_tape_link \
         WHERE instr(link_id, ?1) > 0 ORDER BY engine_delivery_seq DESC, priority_class DESC, source_seq DESC, stable_id DESC LIMIT 100",
    )?;
    let rows = stmt.query_map([needle], |r| {
        let mut row = Row::new();
        row.insert("run_id".into(), Value::String(r.get(0)?));
        row.insert("link_id".into(), Value::String(r.get(1)?));
        row.insert(
            "parent_link_id".into(),
            r.get::<_, Option<String>>(2)?
                .map_or(Value::Null, Value::String),
        );
        row.insert("kind".into(), Value::String(r.get(3)?));
        row.insert(
            "engine_delivery_seq".into(),
            Value::from(r.get::<_, i64>(4)?),
        );
        Ok(row)
    })?;
    rows.collect()
}

/// Links one decision-tree read carries at most, newest first (a bound, not
/// a tuned figure): past it the newest are kept and the read says so.
pub const TREE_CAP: usize = 300;

/// Where a decision tree is read from ([`decision_tree`]).
#[derive(Clone, Copy, Debug)]
pub enum TreeAnchor<'a> {
    /// Every path a candidate's decisions opened: its `CANDIDATE_TRANSITION`
    /// roots in every run — `<candidate_id>@<ns>`, an arm's
    /// `entry-arm:<candidate_id>@<ns>` (`composition/scan.rs` "Tape links")
    /// — and every link below them.
    Candidate(&'a str),
    /// A position's entry, in its account's runs: the entry's
    /// `SCENARIO_REVISION` link (the parent of
    /// `ENTRY_PM_INTENT:<entry_decision_id>`), every link above it and every
    /// link below it — the entry with its capital decision, order, fill,
    /// mutations and outcome, and the lot's PM decisions, whose parent is the
    /// entry's scenario link (`composition/manage.rs` "Tape links") — and the
    /// lot's zone revisions, each a `SCENARIO_REVISION` following the one
    /// before it (`after`, `composition/manage.rs` `zone_revision_link`).
    Entry {
        entry_decision_id: &'a str,
        account_id: &'a str,
    },
}

/// One `decision_tape_link` row of a decision tree and its run's account:
/// the StepItem through its owner's parse (`stock_runtime::tape::StepItem`),
/// the market fact ids as stored. A document that does not parse is the
/// row's reason, never a dropped link.
#[derive(Clone, Debug)]
pub struct TapeRow {
    pub run_id: String,
    pub account_id: String,
    pub link_id: String,
    pub parent_link_id: Option<String>,
    pub after_link_id: Option<String>,
    pub kind: String,
    pub engine_delivery_seq: i64,
    pub item: Result<StepItem, String>,
    pub market_fact_ids: Result<Vec<String>, String>,
}

/// The decision tree at `anchor`, newest first (the tape's ordering key), at
/// most [`TREE_CAP`] links, and whether more were there (request-time, P-02 ·
/// P-03).
pub fn decision_tree(conn: &Connection, anchor: TreeAnchor<'_>) -> Sql<(Vec<TapeRow>, bool)> {
    const SELECT: &str = "SELECT l.run_id, r.account_id, l.link_id, l.parent_link_id, l.after_link_id, \
         l.kind, l.engine_delivery_seq, l.item_json, l.market_fact_ids_json FROM tree t \
         JOIN decision_tape_link l ON l.run_id = t.run_id AND l.link_id = t.link_id \
         JOIN decision_run r ON r.run_id = l.run_id \
         ORDER BY l.engine_delivery_seq DESC, l.priority_class DESC, l.source_seq DESC, l.stable_id DESC \
         LIMIT ?3";
    let (sql, first, second) = match anchor {
        // A root's id is the prefix and the decision instant's digits, nothing
        // else: a candidate id is never matched as part of a longer one.
        TreeAnchor::Candidate(candidate_id) => (
            format!(
                "WITH RECURSIVE \
                 named(run_id, link_id, rest) AS ( \
                   SELECT run_id, link_id, substr(link_id, length(?1) + 1) FROM decision_tape_link \
                    WHERE kind = 'CANDIDATE_TRANSITION' AND substr(link_id, 1, length(?1)) = ?1 \
                   UNION ALL \
                   SELECT run_id, link_id, substr(link_id, length(?2) + 1) FROM decision_tape_link \
                    WHERE kind = 'CANDIDATE_TRANSITION' AND substr(link_id, 1, length(?2)) = ?2), \
                 tree(run_id, link_id) AS ( \
                   SELECT run_id, link_id FROM named \
                    WHERE rest GLOB '[0-9]*' AND rest NOT GLOB '*[^0-9]*' \
                   UNION \
                   SELECT l.run_id, l.link_id FROM decision_tape_link l \
                     JOIN tree t ON l.run_id = t.run_id AND l.parent_link_id = t.link_id) {SELECT}"
            ),
            format!("CANDIDATE_TRANSITION:{candidate_id}@"),
            format!("CANDIDATE_TRANSITION:entry-arm:{candidate_id}@"),
        ),
        TreeAnchor::Entry {
            entry_decision_id,
            account_id,
        } => (
            format!(
                "WITH RECURSIVE \
                 entry(run_id, anchor) AS ( \
                   SELECT l.run_id, l.parent_link_id FROM decision_tape_link l \
                     JOIN decision_run r ON r.run_id = l.run_id \
                    WHERE l.link_id = ?1 AND r.account_id = ?2 AND l.parent_link_id IS NOT NULL), \
                 down(run_id, link_id) AS ( \
                   SELECT run_id, anchor FROM entry \
                   UNION \
                   SELECT l.run_id, l.link_id FROM decision_tape_link l \
                     JOIN down d ON l.run_id = d.run_id AND l.parent_link_id = d.link_id \
                   UNION \
                   SELECT l.run_id, l.link_id FROM decision_tape_link l \
                     JOIN down d ON l.run_id = d.run_id AND l.after_link_id = d.link_id \
                    WHERE l.kind = 'SCENARIO_REVISION'), \
                 up(run_id, link_id) AS ( \
                   SELECT run_id, anchor FROM entry \
                   UNION \
                   SELECT l.run_id, l.parent_link_id FROM decision_tape_link l \
                     JOIN up u ON l.run_id = u.run_id AND l.link_id = u.link_id \
                    WHERE l.parent_link_id IS NOT NULL), \
                 tree(run_id, link_id) AS ( \
                   SELECT run_id, link_id FROM down UNION SELECT run_id, link_id FROM up) {SELECT}"
            ),
            format!("ENTRY_PM_INTENT:{entry_decision_id}"),
            account_id.to_string(),
        ),
    };
    let cap = i64::try_from(TREE_CAP + 1).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt
        .query_map(params![first, second, cap], |r| {
            let item: String = r.get(7)?;
            let facts: String = r.get(8)?;
            Ok(TapeRow {
                run_id: r.get(0)?,
                account_id: r.get(1)?,
                link_id: r.get(2)?,
                parent_link_id: r.get(3)?,
                after_link_id: r.get(4)?,
                kind: r.get(5)?,
                engine_delivery_seq: r.get(6)?,
                item: serde_json::from_str::<StepItem>(&item)
                    .map_err(|error| format!("item_json 을 결정 항목으로 읽지 못함 — {error}")),
                market_fact_ids: serde_json::from_str::<Vec<String>>(&facts)
                    .map_err(|error| format!("market_fact_ids_json 을 읽지 못함 — {error}")),
            })
        })?
        .collect::<Sql<Vec<_>>>()?;
    let cut = rows.len() > TREE_CAP;
    rows.truncate(TREE_CAP);
    Ok((rows, cut))
}

/// `execution_accounts` `(account_id, market)` (request-time venue,
/// `runtime::request_venue`).
pub fn account_markets(conn: &Connection) -> Sql<Vec<(String, String)>> {
    let mut stmt = conn
        .prepare("SELECT account_id, market FROM execution_accounts ORDER BY market, account_id")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

/// The `execution_mode` of one account's newest [`ROW_CAP`] orders
/// (request-time venue, `runtime::request_venue`).
pub fn order_modes_of(conn: &Connection, account_id: &str) -> Sql<BTreeSet<String>> {
    let cap = i64::try_from(ROW_CAP).unwrap_or(i64::MAX);
    let mut stmt = conn.prepare(
        "SELECT DISTINCT execution_mode FROM (SELECT execution_mode FROM orders WHERE account_id = ?1 \
         ORDER BY updated_at_ns DESC, order_id LIMIT ?2)",
    )?;
    let rows = stmt.query_map(params![account_id, cap], |r| r.get::<_, String>(0))?;
    rows.collect()
}

/// `execution_lot_events` of one account and instrument, causal order (request-time, P-03).
pub fn lot_events(conn: &Connection, account_id: &str, instrument_id: &str) -> Sql<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT causal_seq, fill_id, price_raw, price_scale, allocator_json FROM execution_lot_events \
         WHERE account_id = ?1 AND instrument_id = ?2 ORDER BY causal_seq LIMIT 500",
    )?;
    let rows = stmt.query_map(params![account_id, instrument_id], |r| {
        let mut row = Row::new();
        row.insert("causal_seq".into(), Value::from(r.get::<_, i64>(0)?));
        row.insert("fill_id".into(), Value::String(r.get(1)?));
        row.insert("price".into(), Value::String(decimal(r.get(2)?, r.get(3)?)));
        let allocator: String = r.get(4)?;
        row.insert(
            "allocator".into(),
            serde_json::from_str(&allocator).unwrap_or(Value::Null),
        );
        Ok(row)
    })?;
    rows.collect()
}

fn json_rows(
    conn: &Connection,
    sql: &str,
    args: &[&dyn rusqlite::ToSql],
    money: &[(&str, &str, &str)],
) -> Sql<Vec<(String, Row)>> {
    let mut stmt = conn.prepare(sql)?;
    let names: Vec<String> = stmt
        .column_names()
        .into_iter()
        .map(str::to_string)
        .collect();
    let rows = stmt.query_map(args, |r| {
        let mut row = Row::new();
        for (index, name) in names.iter().enumerate() {
            let value = match r.get_ref(index)? {
                rusqlite::types::ValueRef::Null => Value::Null,
                rusqlite::types::ValueRef::Integer(n) => Value::from(n),
                rusqlite::types::ValueRef::Real(x) => Value::from(x),
                rusqlite::types::ValueRef::Text(text) => {
                    Value::String(String::from_utf8_lossy(text).into_owned())
                }
                rusqlite::types::ValueRef::Blob(_) => Value::Null,
            };
            row.insert(name.clone(), value);
        }
        // `<raw column>`, `<scale column>` → a decimal under `<name>`.
        for (name, raw, scale) in money {
            let raw_value = row.remove(*raw);
            let scale_value = row.get(*scale).and_then(Value::as_i64);
            let decimal_value = match (raw_value.as_ref().and_then(Value::as_i64), scale_value) {
                (Some(raw), Some(scale)) => Value::String(decimal(raw, scale)),
                _ => Value::Null,
            };
            row.insert((*name).to_string(), decimal_value);
        }
        for (_, _, scale) in money {
            row.remove(*scale);
        }
        at_columns(&mut row);
        let account = row
            .get("account_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok((account, row))
    })?;
    rows.collect()
}

/// Everything the published models need from `runtime.sqlite`, in one read
/// transaction. `now_ns` bounds the no-trade and timeline windows.
pub fn runtime_facts(conn: &Connection, now_ns: i64) -> Sql<RuntimeFacts> {
    let tx = conn.unchecked_transaction()?;
    let mut facts = RuntimeFacts::default();
    {
        let mut stmt = tx.prepare(
            "SELECT account_id, market, currency, scale, opening_raw, cash_raw, reserved_raw, deployed_raw, \
             open_fee_basis_raw, accrued_fee_raw, realized_pnl_raw, revision FROM execution_accounts ORDER BY market, account_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Account {
                account_id: r.get(0)?,
                market: r.get(1)?,
                currency: r.get(2)?,
                scale: r.get(3)?,
                opening: r.get(4)?,
                cash: r.get(5)?,
                reserved: r.get(6)?,
                deployed: r.get(7)?,
                open_fee_basis: r.get(8)?,
                accrued_fee: r.get(9)?,
                realized_pnl: r.get(10)?,
                revision: r.get(11)?,
            })
        })?;
        facts.accounts = rows.collect::<Sql<_>>()?;
    }
    {
        let mut stmt = tx.prepare(
            "SELECT account_id, engaged, reason, actor, engaged_at_unix_s FROM kill_switch",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })? {
            let (account, engaged, reason, actor, at) = row?;
            facts.controls.entry(account).or_default().kill =
                Some((engaged == 1, reason, actor, at));
        }
        let mut stmt = tx.prepare("SELECT account_id, revision, paused, reconcile_requested, updated_at_ns FROM human_account_control")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, i64>(4)?,
            ))
        })? {
            let (account, revision, paused, reconcile, at) = row?;
            facts.controls.entry(account).or_default().human =
                Some((revision, paused == 1, reconcile == 1, at));
        }
        let mut stmt = tx.prepare(
            "SELECT account_id, scope_kind, scope_id, reason, actor, engaged_at_unix_s \
             FROM kill_scopes WHERE engaged=1 ORDER BY account_id, scope_kind, scope_id",
        )?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                format!("{}:{}", r.get::<_, String>(1)?, r.get::<_, String>(2)?),
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)?,
            ))
        })? {
            let (account, scope, reason, actor, at) = row?;
            facts
                .controls
                .entry(account)
                .or_default()
                .scopes
                .push((scope, reason, actor, at));
        }
        // What those rows mean, per the runtime's own reader — every opened
        // account and every account a row names.
        let mut ids: Vec<String> = facts
            .accounts
            .iter()
            .map(|a| a.account_id.clone())
            .collect();
        ids.extend(facts.controls.keys().cloned());
        ids.sort();
        ids.dedup();
        for id in ids {
            let view = ControlView::of(&tx, &id);
            facts.control_views.insert(id, view);
        }
    }
    let mut defects = Vec::new();
    facts.open = candidate_rows(
        &tx,
        "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE state <> 'CLOSED' ORDER BY created_at_ns DESC, candidate_id",
        &[],
        &mut defects,
    )?;
    let since = now_ns.saturating_sub(TIMELINE_WINDOW_NS);
    facts.recently_closed = candidate_rows(
        &tx,
        &format!(
            "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE state = 'CLOSED' AND ended_at_ns >= ?1 ORDER BY ended_at_ns DESC, candidate_id LIMIT {ROW_CAP}"
        ),
        &[&since],
        &mut defects,
    )?;
    {
        let mut stmt = tx.prepare("SELECT instrument_id, terminal_reason, count(*) FROM candidate_record WHERE state = 'CLOSED' GROUP BY instrument_id, terminal_reason")?;
        facts.closed_counts = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Sql<_>>()?;
        let mut stmt =
            tx.prepare("SELECT instrument_id, family, decision_at_ns FROM instrument_family")?;
        for row in stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })? {
            let (instrument, family, at) = row?;
            facts.families.insert(instrument, (family, at));
        }
    }
    let window = now_ns.saturating_sub(NO_TRADE_WINDOW_NS);
    facts.no_trades = no_trade_rows(
        &tx,
        "WHERE r.decided_at_ns >= ?1",
        &[&window],
        ROW_CAP * 5,
        &mut defects,
    )?;
    facts.positions = position_rows(
        &tx,
        &format!(
            "SELECT {POSITION_COLUMNS} FROM position_state WHERE json_extract(state_json, '$.phase') IS NOT 'CLOSED' ORDER BY updated_at_ns DESC, position_id"
        ),
        &[],
        &mut defects,
    )?;
    {
        let mut stmt = tx.prepare("SELECT account_id, count(*) FROM position_state WHERE json_extract(state_json, '$.phase') IS 'CLOSED' GROUP BY account_id")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))? {
            let (account, count) = row?;
            facts.closed_positions.insert(account, count);
        }
        let mut stmt = tx.prepare(
            "SELECT position_id, account_id, market, instrument_id, qty_raw, qty_scale, avg_price_raw, price_scale, \
             management_owner_strategy, package_version, originating_scenario_id, originating_scenario_revision, \
             opened_at_ns, updated_at_ns, state_revision FROM open_positions ORDER BY opened_at_ns DESC, position_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Lot {
                position_id: r.get(0)?,
                account_id: r.get(1)?,
                market: r.get(2)?,
                instrument_id: r.get(3)?,
                qty: decimal(r.get(4)?, r.get(5)?),
                avg_price: decimal(r.get(6)?, r.get(7)?),
                strategy: r.get(8)?,
                package_version: r.get(9)?,
                scenario_id: r.get(10)?,
                scenario_revision: r.get(11)?,
                opened_at_ns: r.get(12)?,
                updated_at_ns: r.get(13)?,
                state_revision: r.get(14)?,
            })
        })?;
        facts.lots = rows.collect::<Sql<_>>()?;
    }
    facts.reservations = json_rows(
        &tx,
        "SELECT reservation_id, account_id, strategy_id, scenario_id, scenario_revision, amount_raw, amount_scale, currency, \
         reservation_class, state, created_at_ns, expires_at_ns FROM capital_reservations \
         WHERE state IN ('REQUESTED','PREPARED','SUBMITTING','BROKER_ACK','PARTIAL','UNKNOWN','RECOVERY_LOCK') \
         ORDER BY created_at_ns DESC, reservation_id",
        &[],
        &[("amount", "amount_raw", "amount_scale")],
    )?;
    facts.pending_buys = json_rows(
        &tx,
        "SELECT pending_id, account_id, instrument_id, intent_id, reservation_id, qty_raw, qty_scale, rung_id, created_at_ns \
         FROM pending_buys ORDER BY created_at_ns DESC, pending_id",
        &[],
        &[("qty", "qty_raw", "qty_scale")],
    )?;
    facts.open_orders = json_rows(
        &tx,
        "SELECT intent_id, account_id, instrument_id, side, order_kind, qty_raw, qty_scale, limit_price_raw, price_scale, state, \
         scenario_id, scenario_revision, rung_id, created_at_ns, updated_at_ns FROM open_orders \
         WHERE state NOT IN ('FILLED','CANCELLED','REJECTED') ORDER BY created_at_ns DESC, intent_id",
        &[],
        &[
            ("qty", "qty_raw", "qty_scale"),
            ("limit_price", "limit_price_raw", "price_scale"),
        ],
    )?;
    // How a person's ORDER command reads each open order (§9-3): the runtime's own reader, once
    // per account and instrument with an open order, inside this snapshot. A reader error is
    // that pair's orders' reason, never the poll's failure.
    let pairs: BTreeSet<(String, String)> = facts
        .open_orders
        .iter()
        .filter_map(|(account, row)| {
            let instrument = row.get("instrument_id")?.as_str()?;
            Some((account.clone(), instrument.to_string()))
        })
        .collect();
    for (account, instrument) in pairs {
        match crate::service::durable::control::human_orders(&tx, &account, &instrument) {
            Ok(rows) => {
                for row in rows {
                    facts.order_readings.insert(
                        row.order.intent_id.clone(),
                        Ok(OrderReading {
                            human: row.order.human,
                            working: row.order.working,
                            cancelling: row.cancelling,
                            position_id: row.order.position_id.clone(),
                            filled: fixed(row.order.filled),
                            take_profit: row.order.take_profit,
                        }),
                    );
                }
            }
            Err(error) => {
                for (owner, row) in &facts.open_orders {
                    let here = *owner == account
                        && row.get("instrument_id").and_then(Value::as_str)
                            == Some(instrument.as_str());
                    if let Some(id) = row
                        .get("intent_id")
                        .and_then(Value::as_str)
                        .filter(|_| here)
                    {
                        facts
                            .order_readings
                            .insert(id.to_string(), Err(error.to_string()));
                    }
                }
            }
        }
    }
    {
        let mut stmt = tx.prepare(
            "SELECT r.run_id, r.account_id, r.replay_mode, r.opened_at_ns, s.sealed_at_ns, \
             (SELECT count(*) FROM decision_tape_link l WHERE l.run_id = r.run_id), \
             (SELECT max(engine_delivery_seq) FROM decision_tape_link l WHERE l.run_id = r.run_id), \
             (SELECT kind FROM decision_tape_link l WHERE l.run_id = r.run_id \
                ORDER BY engine_delivery_seq DESC, priority_class DESC, source_seq DESC, stable_id DESC LIMIT 1) \
             FROM decision_run r LEFT JOIN decision_tape_seal s ON s.run_id = r.run_id ORDER BY r.opened_at_ns DESC, r.run_id LIMIT 50",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Run {
                run_id: r.get(0)?,
                account_id: r.get(1)?,
                replay_mode: r.get(2)?,
                opened_at_ns: r.get(3)?,
                sealed_at_ns: r.get(4)?,
                link_count: r.get(5)?,
                last_seq: r.get(6)?,
                last_kind: r.get(7)?,
            })
        })?;
        facts.runs = rows.collect::<Sql<_>>()?;
        facts.issued_seq = tx
            .query_row("SELECT issued FROM engine_sequence WHERE id = 1", [], |r| {
                r.get(0)
            })
            .optional()?;
        // The newest entry by its primary key (the journal only appends —
        // `runner_journal_appends_only`): one index step. `max(recorded_at_ns)`
        // has no index and scanned every entry's JSON — 0.1–0.8 s of read
        // transaction on every poll (2026-09-29, 20 k entries).
        facts.journal_at_ns = tx
            .query_row(
                "SELECT recorded_at_ns FROM runner_journal ORDER BY journal_seq DESC LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
    }
    {
        let mut stmt = tx.prepare(
            "SELECT alert_id, severity, state, incident_id, first_seen_ns, last_seen_ns, count, evidence_json FROM alerts \
             ORDER BY last_seen_ns DESC, alert_id LIMIT 200",
        )?;
        let rows = stmt.query_map([], |r| {
            let evidence: String = r.get(7)?;
            Ok(Alert {
                alert_id: r.get(0)?,
                severity: r.get(1)?,
                state: r.get(2)?,
                incident_id: r.get(3)?,
                first_seen_ns: r.get(4)?,
                last_seen_ns: r.get(5)?,
                count: r.get(6)?,
                evidence: serde_json::from_str(&evidence).unwrap_or(Value::String(evidence)),
            })
        })?;
        facts.alerts = rows.collect::<Sql<_>>()?;
    }
    {
        facts.packages.active_revision = tx
            .query_row(
                "SELECT revision FROM active_pointer WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(revision) = facts.packages.active_revision {
            let mut stmt = tx.prepare(
                "SELECT m.strategy_id, m.package_id, p.version, m.runtime_state FROM deployment_member m \
                 LEFT JOIN package_record p ON p.package_id = m.package_id WHERE m.revision = ?1 ORDER BY m.strategy_id",
            )?;
            facts.packages.members = stmt
                .query_map([revision], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
                })?
                .collect::<Sql<_>>()?;
        }
    }
    facts.lease = lease(&tx, RUNTIME_DB)?;
    facts.lists = candidate_list_rows(&tx, None, &mut defects)?;
    facts.display = display_facts(&tx, &mut defects)?;
    facts.runner = runner_sections(&tx, &mut defects)?;
    facts.heartbeat = heartbeat(&tx)?;
    facts.defects = defects;
    tx.finish()?;
    Ok(facts)
}

/// `runtime_heartbeat`'s row of the runtime writer, if any.
pub(crate) fn heartbeat(conn: &Connection) -> Sql<Option<Heartbeat>> {
    conn.query_row(
        "SELECT writer, pid, sequence, execution_mode, sent_at_ns, phase FROM runtime_heartbeat \
         ORDER BY sent_at_ns DESC LIMIT 1",
        [],
        |r| {
            Ok(Heartbeat {
                writer: r.get(0)?,
                pid: r.get(1)?,
                sequence: r.get(2)?,
                execution_mode: r.get(3)?,
                sent_at_ns: r.get(4)?,
                phase: r.get(5)?,
            })
        },
    )
    .optional()
}

/// The runner's published marks and valuation rows. A mark that does not
/// parse as `MarkDoc`, or a valuation that is not a JSON object, is a
/// [`Defect`] and left out.
pub(crate) fn display_facts(conn: &Connection, defects: &mut Vec<Defect>) -> Sql<DisplayFacts> {
    let mut out = DisplayFacts::default();
    let mut stmt = conn.prepare(
        "SELECT instrument_id, published_at_ns, mark_json FROM runtime_mark ORDER BY instrument_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    for row in rows {
        let (instrument, at, text) = row?;
        match serde_json::from_str::<MarkDoc>(&text) {
            Ok(mark) => {
                out.published_at_ns = out.published_at_ns.max(Some(at));
                out.marks.insert(instrument, mark);
            }
            Err(error) => defects.push(Defect {
                table: "runtime_mark",
                key: instrument,
                reason: format!("MarkDoc 로 읽을 수 없음 — {error}"),
            }),
        }
    }
    let mut stmt = conn.prepare(
        "SELECT scope, subject_id, published_at_ns, valuation_json FROM runtime_valuation ORDER BY scope, subject_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, String>(3)?,
        ))
    })?;
    for row in rows {
        let (scope, subject, at, text) = row?;
        match serde_json::from_str::<Value>(&text) {
            Ok(doc @ Value::Object(_)) => {
                out.published_at_ns = out.published_at_ns.max(Some(at));
                out.valuations.insert((scope, subject), doc);
            }
            Ok(_) | Err(_) => defects.push(Defect {
                table: "runtime_valuation",
                key: format!("{scope}/{subject}"),
                reason: "문서가 JSON 객체가 아님".to_string(),
            }),
        }
    }
    Ok(out)
}

/// The runner's published sector cross-sections ([`RunnerSections`]).
pub(crate) fn runner_sections(conn: &Connection, defects: &mut Vec<Defect>) -> Sql<RunnerSections> {
    let mut out = RunnerSections::default();
    let mut stmt = conn.prepare("SELECT market, map_json FROM runner_sector_rs ORDER BY market")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (market, text) = row?;
        let doc = serde_json::from_str::<RunnerSectorRsDoc>(&text)
            .map_err(|error| error.to_string())
            .and_then(|doc| doc.validate().map(|()| doc).map_err(str::to_owned));
        match doc {
            Ok(doc) => {
                out.sections.insert(market, doc);
            }
            Err(reason) => defects.push(Defect {
                table: "runner_sector_rs",
                key: market,
                reason: format!("RunnerSectorRsDoc 로 읽을 수 없음 — {reason}"),
            }),
        }
    }
    let mut stmt = conn.prepare(
        "SELECT market, instrument_id, sector, left_out FROM runner_sector_member \
         ORDER BY market, instrument_id",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (market, instrument, sector, left_out) = row?;
        if out.sections.contains_key(&market) {
            out.members
                .insert((market, instrument), RunnerMember { sector, left_out });
        }
    }
    Ok(out)
}

/// The runner's latest `STRUCTURE.ZONES` fact of each of `instrument_ids`
/// (generation 17, `runner_structure_zone`), read on request; a document
/// that does not parse or validate as `RunnerZoneDoc` is a [`Defect`].
pub fn runner_zones(
    conn: &Connection,
    instrument_ids: &[String],
    defects: &mut Vec<Defect>,
) -> Sql<Vec<RunnerZoneDoc>> {
    let mut out = Vec::new();
    let mut stmt =
        conn.prepare("SELECT zone_json FROM runner_structure_zone WHERE instrument_id = ?1")?;
    for id in instrument_ids {
        let Some(text) = stmt
            .query_row(params![id], |r| r.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let doc = serde_json::from_str::<RunnerZoneDoc>(&text)
            .map_err(|error| error.to_string())
            .and_then(|doc| doc.validate().map(|()| doc).map_err(str::to_owned));
        match doc {
            Ok(doc) => out.push(doc),
            Err(reason) => defects.push(Defect {
                table: "runner_structure_zone",
                key: id.clone(),
                reason: format!("RunnerZoneDoc 로 읽을 수 없음 — {reason}"),
            }),
        }
    }
    Ok(out)
}

/// The runner's latest `STRUCTURE.CONFLUENCE` fact of `instrument_id` with its bands (generation
/// 23, `runner_structure_confluence`, SB-55), read on request; `Ok(None)` when the runner
/// published none of it. A document that does not parse or validate is `Err` with why.
pub fn runner_confluence(
    conn: &Connection,
    instrument_id: &str,
) -> Sql<Result<Option<RunnerConfluenceDoc>, String>> {
    let text = conn
        .query_row(
            "SELECT confluence_json FROM runner_structure_confluence WHERE instrument_id = ?1",
            params![instrument_id],
            |r| r.get::<_, String>(0),
        )
        .optional()?;
    Ok(match text {
        None => Ok(None),
        Some(text) => serde_json::from_str::<RunnerConfluenceDoc>(&text)
            .map_err(|error| error.to_string())
            .and_then(|doc| doc.validate().map(|()| Some(doc)).map_err(str::to_owned)),
    })
}

/// The runner's published X-1 floors (generation 17, `runner_session_floor`)
/// that apply to an instrument of `market` named by `instrument_ids`: KR's
/// session floor (one for every instrument), a US instrument's own — each
/// read through its owner (`RunnerSessionFloorDoc`, validated); one that does
/// not parse or validate is a [`Defect`].
pub fn runner_floors(
    conn: &Connection,
    market: &str,
    instrument_ids: &[String],
    defects: &mut Vec<Defect>,
) -> Sql<Vec<RunnerSessionFloorDoc>> {
    let mut rows: Vec<(String, String)> = Vec::new();
    if market == "KR" {
        let mut stmt = conn.prepare(
            "SELECT session, floor_json FROM runner_session_floor
              WHERE market = 'KR' AND instrument_id IS NULL ORDER BY session",
        )?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (session, text) = row?;
            rows.push((format!("KR {session}"), text));
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT session, floor_json FROM runner_session_floor
              WHERE market = ?1 AND instrument_id = ?2 ORDER BY session",
        )?;
        for id in instrument_ids {
            for row in stmt.query_map(params![market, id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })? {
                let (session, text) = row?;
                rows.push((format!("{market} {session} {id}"), text));
            }
        }
    }
    let mut out = Vec::with_capacity(rows.len());
    for (key, text) in rows {
        let doc = serde_json::from_str::<RunnerSessionFloorDoc>(&text)
            .map_err(|error| error.to_string())
            .and_then(|doc| doc.validate().map(|()| doc).map_err(str::to_owned));
        match doc {
            Ok(doc) => out.push(doc),
            Err(reason) => defects.push(Defect {
                table: "runner_session_floor",
                key,
                reason: format!("RunnerSessionFloorDoc 로 읽을 수 없음 — {reason}"),
            }),
        }
    }
    Ok(out)
}

const FILL_COLUMNS: &str = "fill_id, order_id, account_id, instrument_id, side, qty_raw, qty_scale, price_raw, price_scale, fee_raw, fee_scale, attribution, occurred_at_ns";

fn fill_of(r: &rusqlite::Row<'_>) -> Sql<Fill> {
    Ok(Fill {
        fill_id: r.get(0)?,
        order_id: r.get(1)?,
        account_id: r.get(2)?,
        instrument_id: r.get(3)?,
        side: r.get(4)?,
        qty: decimal(r.get(5)?, r.get(6)?),
        price: decimal(r.get(7)?, r.get(8)?),
        fee: decimal(r.get(9)?, r.get(10)?),
        attribution: r.get(11)?,
        occurred_at_ns: r.get(12)?,
    })
}

/// Fills of one account and instrument, newest first (request-time, P-03).
pub fn fills_of(conn: &Connection, account_id: &str, instrument_id: &str) -> Sql<Vec<Fill>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {FILL_COLUMNS} FROM fills WHERE account_id = ?1 AND instrument_id = ?2 ORDER BY occurred_at_ns DESC, fill_id LIMIT 500"
    ))?;
    let rows = stmt.query_map(params![account_id, instrument_id], fill_of)?;
    rows.collect()
}

/// The newest `cap` fills of one account, newest first (request-time, `super::live_book`).
pub fn account_fills(conn: &Connection, account_id: &str, cap: usize) -> Sql<Vec<Fill>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {FILL_COLUMNS} FROM fills WHERE account_id = ?1 ORDER BY occurred_at_ns DESC, fill_id LIMIT {cap}"
    ))?;
    let rows = stmt.query_map(params![account_id], fill_of)?;
    rows.collect()
}

/// Everything the published models need from `execution.sqlite`.
pub fn exec_facts(conn: &Connection) -> Sql<ExecFacts> {
    let tx = conn.unchecked_transaction()?;
    let mut facts = ExecFacts::default();
    {
        let mut stmt = tx.prepare(&format!(
            "SELECT {FILL_COLUMNS} FROM fills ORDER BY occurred_at_ns DESC, fill_id LIMIT {ROW_CAP}"
        ))?;
        facts.fills = stmt.query_map([], fill_of)?.collect::<Sql<_>>()?;
    }
    facts.orders = json_rows(
        &tx,
        &format!(
            "SELECT order_id, broker_order_id, intent_id, account_id, instrument_id, side, order_kind, qty_raw, qty_scale, filled_qty_raw, \
             limit_price_raw, price_scale, state, execution_mode, submitted_at_ns, updated_at_ns FROM orders \
             ORDER BY updated_at_ns DESC, order_id LIMIT {ROW_CAP}"
        ),
        &[],
        &[],
    )?
    .into_iter()
    .map(|(account, mut row)| {
        let scale = row.remove("qty_scale").and_then(|v| v.as_i64()).unwrap_or(0);
        let price_scale = row.remove("price_scale").and_then(|v| v.as_i64()).unwrap_or(0);
        for (name, raw, s) in [("qty", "qty_raw", scale), ("filled_qty", "filled_qty_raw", scale), ("limit_price", "limit_price_raw", price_scale)] {
            let value = row.remove(raw).and_then(|v| v.as_i64()).map_or(Value::Null, |raw| Value::String(decimal(raw, s)));
            row.insert(name.to_string(), value);
        }
        (account, row)
    })
    .collect();
    facts.lease = lease(&tx, EXECUTION_DB)?;
    tx.finish()?;
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimals_keep_every_digit() {
        assert_eq!(decimal(20_000_000, 0), "20000000");
        assert_eq!(decimal(1_500_025, 2), "15000.25");
        assert_eq!(decimal(5, 3), "0.005");
        assert_eq!(decimal(-5, 3), "-0.005");
        assert_eq!(decimal(-1_500_025, 2), "-15000.25");
        assert_eq!(decimal(0, 2), "0.00");
        assert_eq!(decimal(i64::MIN, 0), i64::MIN.to_string());
    }
}
