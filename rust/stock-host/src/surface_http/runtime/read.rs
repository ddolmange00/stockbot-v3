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
use stock_strategy::lifecycle::CandidateRecordWire;
use stock_strategy::runner_facts::{
    RunnerConfluenceDoc, RunnerSectorRsDoc, RunnerSessionFloorDoc, RunnerZoneDoc,
};

use crate::legacy_import::SourceStatus;
use crate::supervisor::health::{ChildHealth, SupervisorHealth};

/// `runtime.sqlite`.
pub const RUNTIME_DB: &str = "runtime.sqlite";
/// The runner's last-tick receipt in `idempotency_keys` (`service::durable::tick`).
const TICK_MARK: &str = "stock-host.runner.v1:last-tick";
/// Its scope.
const TICK_SCOPE: &str = "stock-host.runner.v1";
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
    /// A file this process did not read, with why (the command surface's folder the desk's tick
    /// does not read).
    pub fn unread(db: &'static str, path: PathBuf, expected: i64, reason: String) -> DbFile {
        DbFile::failed(db, path, expected, SourceStatus::Missing, reason)
    }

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

/// The runner's stores' change markers (`read_cache::Version::runner`, FIX-1021 B1), per state
/// directory in order: of `runtime.sqlite` the engine sequence, the candidate rows (their count
/// and the sum of their versions — every rewrite moves one), the newest execution event, the
/// newest position update, the newest open-order update, the newest day-record update, the
/// execution cursor's commit, the newest gate verdict on a day row, the newest alert instant and
/// the newest name verdict of the gate (FIX-1025 E9 · E10)
/// (runtime generation 29 keeps no journal, tape, no-trade rows, valuation or lists); of
/// `execution.sqlite` the newest execution event, order update and fill; and
/// the modification times of the paper status files. A store that does not open marks `i64::MIN`
/// (it appearing moves the marker); an empty table `0`.
pub fn change_marks(state_dirs: &[PathBuf]) -> Vec<i64> {
    use stock_domain::sqlite::{EXECUTION_SCHEMA_VERSION, RUNTIME_SCHEMA_VERSION};
    fn marks(conn: Option<&Connection>, sql: &str, count: usize, out: &mut Vec<i64>) {
        let read = conn.and_then(|conn| {
            conn.query_row(sql, [], |r| {
                (0..count)
                    .map(|i| r.get::<_, Option<i64>>(i).map(|v| v.unwrap_or(0)))
                    .collect::<Sql<Vec<i64>>>()
            })
            .ok()
        });
        out.extend(read.unwrap_or_else(|| vec![i64::MIN; count]));
    }
    let mut out = Vec::new();
    for dir in state_dirs {
        let (_, runtime) = open_checked(dir, RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
        marks(
            runtime.as_ref(),
            "SELECT (SELECT max(issued) FROM engine_sequence), \
                    (SELECT count(*) FROM candidate_record), \
                    (SELECT sum(row_version) FROM candidate_record), \
                    (SELECT max(causal_seq) FROM execution_events), \
                    (SELECT max(updated_at_ns) FROM position_state), \
                    (SELECT max(updated_at_ns) FROM open_orders), \
                    (SELECT max(updated_ns) FROM candidate_day), \
                    (SELECT max(committed_at_ns) FROM runner_cursor), \
                    (SELECT max(gate_at_ns) FROM candidate_day), \
                    (SELECT max(at_ns) FROM alert_event), \
                    (SELECT max(at_ns) FROM candidate_day_gate)",
            11,
            &mut out,
        );
        let (_, execution) = open_checked(dir, EXECUTION_DB, EXECUTION_SCHEMA_VERSION);
        marks(
            execution.as_ref(),
            "SELECT (SELECT max(causal_seq) FROM execution_events), \
                    (SELECT max(updated_at_ns) FROM orders), \
                    (SELECT max(rowid) FROM fills)",
            3,
            &mut out,
        );
        for file in [
            dir.join("paper_account_status.json"),
            crate::deploy::execd_state_dir(dir).join("paper_venue_status.json"),
        ] {
            out.extend(file_stamp(&file));
        }
    }
    out
}

/// A file's modification time (ns since the epoch) and length; `i64::MIN` twice when it is not
/// there.
pub fn file_stamp(path: &Path) -> [i64; 2] {
    let Ok(meta) = std::fs::metadata(path) else {
        return [i64::MIN; 2];
    };
    let modified = meta
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|at| i64::try_from(at.as_nanos()).ok())
        .unwrap_or(i64::MIN);
    [modified, i64::try_from(meta.len()).unwrap_or(i64::MAX)]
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
    /// The first trading date of the account's cost schedule (`cost_effective_from`: the
    /// schedule execd books the account's fills with, `shadow_config::paper_costs`).
    pub cost_effective_from: Option<String>,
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
            cost_effective_from: text("cost_effective_from"),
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
    /// `deployment_held` (FIX-1025 C6(c)): the older versions the revision keeps loaded `NO_NEW`
    /// beside their strategy's member to manage the lots and candidates they still own —
    /// `(strategy_id, package_id, version)`. Empty on a ledger without the table (a revision
    /// before C6(c) holds none).
    pub held: Vec<(String, String, Option<String>)>,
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
    /// Every `position_state` row whose phase is not CLOSED.
    pub positions: Vec<Position>,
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
    /// When the runner last committed a tick (generation 29: the tick receipt's
    /// `settled_at_ns`, `stock-host.runner.v1:last-tick` — the journal is gone).
    pub tick_at_ns: Option<i64>,
    pub alerts: Vec<Alert>,
    pub packages: Packages,
    pub lease: Option<Lease>,
    pub defects: Vec<Defect>,
    /// The newest session each account has a close row of (`account_day`), by account id —
    /// what a closed session not yet recorded is judged against (`broker_book`'s provisional
    /// US total).
    pub account_days: BTreeMap<String, chrono::NaiveDate>,
}

/// `execution.sqlite fills`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fill {
    pub fill_id: String,
    pub order_id: String,
    /// The broker's fill id (`broker_fill_id`) — the id the runtime's lot events name the fill
    /// by (`execution_lot_events.fill_id`); `None` where execd recorded none.
    pub broker_fill_id: Option<String>,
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
    /// The newest [`ROW_CAP`] orders, as JSON rows, with their account; `has_fill_row` = execd
    /// holds a fill row of the order.
    pub orders: Vec<(String, Row)>,
    /// Each account's orders that ended with nothing executed, by state ([`Unexecuted`]).
    pub unexecuted: Vec<Unexecuted>,
    pub lease: Option<Lease>,
}

/// An account's orders that ended executing nothing — `REJECTED`, or `CANCELLED` with no share
/// filled and no fill row — in one state: how many and the newest one's last change. The desk's
/// order and fill record lists executions; these are counted beside it, not listed as `0 / N`
/// rows (정민님 2026-10-28 "매수 0 매도 0 이딴 게 체결기록에 왜 있노").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unexecuted {
    /// The account.
    pub account_id: String,
    /// `CANCELLED` or `REJECTED`.
    pub state: String,
    /// How many orders.
    pub count: i64,
    /// The newest one's `updated_at_ns`.
    pub last_at_ns: i64,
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

/// The term of `ix_candidate_record_open_identity`'s `WHERE` (`lifecycle.sql`): a query whose own
/// `WHERE` holds it reads the open rows off that partial index. `state = 'SCENARIO_READY'` alone
/// does not imply it for SQLite's planner, which then scans the whole table — every closed row
/// (2026-11-03: 45,683 rows, most closed; each lane read and each importer tick's lists read paid
/// that scan).
pub const OPEN_ROWS: &str = "state <> 'CLOSED'";

/// Every open candidate, newest first — read off the open rows' index ([`OPEN_ROWS`]).
pub(crate) const OPEN_CANDIDATES: &str = "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE state <> 'CLOSED' ORDER BY created_at_ns DESC, candidate_id";

/// Candidates of one lane, newest first (request-time). `state` and the
/// optional `entry_state`/`terminal_reason` are the table's own vocabulary. An open lane is read off
/// the open rows' index ([`OPEN_ROWS`] — the same rows: no open state is `CLOSED`).
pub fn lane_rows(
    conn: &Connection,
    state: &str,
    detail: Option<&str>,
    defects: &mut Vec<Defect>,
) -> Sql<Vec<Candidate>> {
    let (sql, arg) = lane_sql(state, detail);
    candidate_rows(conn, &sql, &[&arg], defects)
}

/// [`lane_rows`]' query and its one argument.
pub(crate) fn lane_sql(state: &str, detail: Option<&str>) -> (String, String) {
    let order = if state == "CLOSED" {
        "ended_at_ns DESC"
    } else {
        "created_at_ns DESC"
    };
    let (filter, arg) = match (state, detail) {
        ("CLOSED", Some(reason)) => (
            "state = 'CLOSED' AND terminal_reason = ?1".to_string(),
            Some(reason),
        ),
        ("SCENARIO_READY", Some(entry)) => (
            format!("{OPEN_ROWS} AND state = 'SCENARIO_READY' AND entry_state = ?1"),
            Some(entry),
        ),
        ("CLOSED", None) => ("state = ?1".to_string(), Some(state)),
        _ => (format!("{OPEN_ROWS} AND state = ?1"), Some(state)),
    };
    let sql = format!(
        "SELECT candidate_id, instrument_id, record_json FROM candidate_record WHERE {filter} ORDER BY {order}, candidate_id"
    );
    (sql, arg.unwrap_or(state).to_string())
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

/// The closed candidates a runtime read states ([`closed_candidates`]).
#[derive(Debug, Default)]
pub(crate) struct ClosedCandidates {
    /// Closed at or after the window's start, `ended_at_ns` newest first then the id, at most
    /// [`ROW_CAP`] (a row that does not decode is a defect, as [`candidate_rows`] says it).
    pub(crate) recent: Vec<Candidate>,
    /// `(instrument, terminal reason, count)` of every closed candidate, by instrument then reason.
    pub(crate) counts: Vec<(String, String, i64)>,
}

/// The closed candidates of `candidate_record` as two reads stated them — the timeline's newest
/// closes from `since` on (`state = 'CLOSED' AND ended_at_ns >= since ORDER BY ended_at_ns DESC,
/// candidate_id LIMIT ROW_CAP`) and the closes counted by instrument and reason (`GROUP BY
/// instrument_id, terminal_reason`) — off one pass over the closed rows' key columns, the
/// documents of the rows kept read by key after. No index leads to a closed row, so each of those
/// reads was a scan of the whole table, the documents of every close in the window carried
/// through its sort (2026-11-03: 45,683 rows, most closed; every importer tick read it whole).
pub(crate) fn closed_candidates(
    conn: &Connection,
    since: i64,
    defects: &mut Vec<Defect>,
) -> Sql<ClosedCandidates> {
    let mut counts: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    let mut window: Vec<(i64, String)> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT instrument_id, terminal_reason, ended_at_ns, candidate_id FROM candidate_record \
             WHERE state = 'CLOSED'",
        )?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            count_close(
                &mut counts,
                row.get_ref(0)?.as_str()?,
                row.get_ref(1)?.as_str()?,
            );
            let ended: i64 = row.get(2)?;
            if ended >= since {
                window.push((ended, row.get(3)?));
            }
        }
    }
    window.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    window.truncate(ROW_CAP);
    let mut recent = Vec::with_capacity(window.len());
    {
        let mut stmt = conn.prepare(
            "SELECT instrument_id, record_json FROM candidate_record WHERE candidate_id = ?1",
        )?;
        for (_, candidate_id) in window {
            let Some((instrument_id, json)) = stmt
                .query_row([&candidate_id], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })
                .optional()?
            else {
                continue;
            };
            match serde_json::from_str::<CandidateRecordWire>(&json) {
                Ok(record) => recent.push(Candidate {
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
    }
    let counts = counts
        .into_iter()
        .flat_map(|(instrument, by_reason)| {
            by_reason
                .into_iter()
                .map(move |(reason, count)| (instrument.clone(), reason, count))
        })
        .collect();
    Ok(ClosedCandidates { recent, counts })
}

/// One more close of `instrument` for `reason` (the keys copied only when first seen).
fn count_close(
    counts: &mut BTreeMap<String, BTreeMap<String, i64>>,
    instrument: &str,
    reason: &str,
) {
    if let Some(by_reason) = counts.get_mut(instrument) {
        if let Some(count) = by_reason.get_mut(reason) {
            *count += 1;
            return;
        }
        by_reason.insert(reason.to_string(), 1);
        return;
    }
    counts.insert(
        instrument.to_string(),
        BTreeMap::from([(reason.to_string(), 1)]),
    );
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
        // The newest close row of each account; a session text that is no date is left out.
        let mut stmt =
            tx.prepare("SELECT account_id, max(session) FROM account_day GROUP BY account_id")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (account, session) = row?;
            if let Ok(session) = chrono::NaiveDate::parse_from_str(&session, "%Y-%m-%d") {
                facts.account_days.insert(account, session);
            }
        }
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
    facts.open = candidate_rows(&tx, OPEN_CANDIDATES, &[], &mut defects)?;
    let closed = closed_candidates(&tx, now_ns.saturating_sub(TIMELINE_WINDOW_NS), &mut defects)?;
    facts.recently_closed = closed.recent;
    facts.closed_counts = closed.counts;
    {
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
    // Each open order's plan purpose (the runner's own request), in one query.
    let purposes = plan_purposes(
        &tx,
        facts
            .open_orders
            .iter()
            .filter_map(|(_, row)| row.get("intent_id").and_then(Value::as_str)),
    );
    let (purposes, purpose_error) = match purposes {
        Ok(purposes) => (purposes, None),
        Err(error) => (BTreeMap::new(), Some(error.to_string())),
    };
    for (_, row) in &mut facts.open_orders {
        put_purpose(row, &purposes, purpose_error.as_deref());
    }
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
    facts.tick_at_ns = tick_mark(&tx)?;
    facts.alerts = alerts(&tx)?;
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
            let has_held: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'deployment_held')",
                [],
                |r| r.get(0),
            )?;
            if has_held {
                let mut stmt = tx.prepare(
                    "SELECT h.strategy_id, h.package_id, p.version FROM deployment_held h                      LEFT JOIN package_record p ON p.package_id = h.package_id WHERE h.revision = ?1                      ORDER BY h.strategy_id, h.package_id",
                )?;
                facts.packages.held = stmt
                    .query_map([revision], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Sql<_>>()?;
            }
        }
    }
    facts.lease = lease(&tx, RUNTIME_DB)?;
    facts.runner = runner_sections(&tx, &mut defects)?;
    facts.heartbeat = heartbeat(&tx)?;
    facts.defects = defects;
    tx.finish()?;
    Ok(facts)
}

/// The last committed tick (generation 29 keeps no journal): the tick receipt's settle instant,
/// rewritten inside every committed tick (`service::durable::tick` `mark_tick`) — the one row of
/// `idempotency_keys` the read reads, restated on every tick (`change_gate::RUNTIME_RESTATED`).
pub(crate) fn tick_mark(conn: &Connection) -> Sql<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT settled_at_ns FROM idempotency_keys WHERE idempotency_key = ?1 AND scope = ?2",
            params![TICK_MARK, TICK_SCOPE],
            |r| r.get::<_, Option<i64>>(0),
        )
        .optional()?
        .flatten())
}

/// Each open order's reading again ([`RuntimeFacts::order_readings`]), by its intent
/// (`control::order_of`, what `control::human_orders` reads each order by): whether a cancel of
/// it is in flight counts its cancel attempts' `idempotency_keys` rows, which the change gate
/// restates rather than reading the store whole on (`change_gate::RUNTIME_RESTATED`). An order
/// whose record or events changed moved another table, which reads the store whole; a reading
/// the last read could not make stands.
pub(crate) fn restate_order_readings(conn: &Connection, facts: &mut RuntimeFacts) {
    for (intent_id, reading) in &mut facts.order_readings {
        if reading.is_err() {
            continue;
        }
        match crate::service::durable::control::order_of(conn, intent_id) {
            Ok(Some(row)) => {
                *reading = Ok(OrderReading {
                    human: row.order.human,
                    working: row.order.working,
                    cancelling: row.cancelling,
                    position_id: row.order.position_id.clone(),
                    filled: fixed(row.order.filled),
                    take_profit: row.order.take_profit,
                });
            }
            Ok(None) => {}
            Err(error) => *reading = Err(error.to_string()),
        }
    }
}

/// The newest 200 `alerts` rows (`change_gate::RUNTIME_ALERTS`: read again alone when they are
/// the only rows besides the restated ones that moved).
pub(crate) fn alerts(conn: &Connection) -> Sql<Vec<Alert>> {
    let mut stmt = conn.prepare(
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
    rows.collect()
}

/// The rows a store's writer restates on a clock (`change_gate::LIVENESS_TABLES`): the runtime's
/// heartbeat (of `runtime.sqlite` only) and the writer lease — what a tick whose change gate saw
/// nothing else commit reads again (`super::RuntimeRead::poll_reusing`).
pub(crate) fn liveness(
    conn: &Connection,
    db: &'static str,
) -> Sql<(Option<Heartbeat>, Option<Lease>)> {
    let lease = lease(conn, db)?;
    let heartbeat = if db == RUNTIME_DB {
        heartbeat(conn)?
    } else {
        None
    };
    Ok((heartbeat, lease))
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

const FILL_COLUMNS: &str = "fill_id, order_id, account_id, instrument_id, side, qty_raw, qty_scale, price_raw, price_scale, fee_raw, fee_scale, attribution, occurred_at_ns, broker_fill_id";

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
        broker_fill_id: r.get(13)?,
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

/// What the runner's request of one order states of its purpose ([`plan_purposes`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlanPurpose {
    /// `$.plan.purpose` — `ADD`, `REDUCE`, `PROTECTIVE_EXIT`, `EXIT`; `None` when the field does
    /// not read.
    pub purpose: Option<String>,
    /// The request carries the broker's record of an order it already made (`$.adopted`,
    /// `IntentHandoff::adopted` — `stockctl paper adopt`): the order was taken into the books,
    /// never sent, so a `BUY` of it is no new entry.
    pub adopted: bool,
}

/// What the runner's request of each of `intent_ids` states (`runtime.sqlite`
/// `execution_intents.request_json`: `$.plan.purpose` and whether `$.adopted` is set), in one
/// query: an intent with no row is absent from the map.
pub fn plan_purposes<'a>(
    runtime: &Connection,
    intent_ids: impl IntoIterator<Item = &'a str>,
) -> Sql<BTreeMap<String, PlanPurpose>> {
    let ids: BTreeSet<&str> = intent_ids.into_iter().collect();
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let ids = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".to_string());
    let mut stmt = runtime.prepare(
        "SELECT intent_id, json_extract(request_json, '$.plan.purpose'), \
         coalesce(json_type(request_json, '$.adopted') = 'object', 0) FROM execution_intents \
         WHERE intent_id IN (SELECT value FROM json_each(?1))",
    )?;
    let rows = stmt.query_map([ids], |r| {
        Ok((
            r.get::<_, String>(0)?,
            PlanPurpose {
                purpose: r.get(1)?,
                adopted: r.get(2)?,
            },
        ))
    })?;
    rows.collect()
}

/// Puts on each order row (`intent_id`, `side`) its plan's purpose and whether it is an adopted
/// broker order ([`plan_purposes`] — `purposes`, or why either is blank: `read_error` when the
/// runner's intents did not read): a `SELL` is never read as an entry for want of it (2026-10-26:
/// an adopted sell showed as 신규 진입), nor an adopted `BUY` (2026-10-27).
pub fn put_purpose(
    row: &mut Row,
    purposes: &BTreeMap<String, PlanPurpose>,
    read_error: Option<&str>,
) {
    let intent = row.get("intent_id").and_then(Value::as_str);
    let found = intent.and_then(|id| purposes.get(id)).cloned();
    if let Some(found) = &found {
        row.insert("adopted".into(), Value::Bool(found.adopted));
    }
    let found = found.map(|found| found.purpose);
    let why = match (found.as_ref(), read_error) {
        (Some(Some(purpose)), _) => {
            row.insert("purpose".into(), Value::String(purpose.clone()));
            return;
        }
        (_, Some(error)) => crate::surface_http::blank::error(
            "주문의 집행 의도(목적)를 읽지 못함",
            "runtime.sqlite execution_intents",
            error,
            None,
        ),
        (Some(None), None) => crate::surface_http::blank::unjudgeable(
            "주문의 집행 의도에 계획 목적(plan.purpose)이 없음",
            "runtime.sqlite execution_intents",
            "값 없음",
        ),
        (None, None) => crate::surface_http::blank::unjudgeable(
            "주문의 집행 의도가 러너 기록에 없음 — 목적을 읽을 행이 없음",
            "runtime.sqlite execution_intents",
            "행 없음",
        ),
    };
    if !row.contains_key("adopted") {
        // No request read: whether the order was adopted is as unknown as its purpose.
        row.insert("adopted".into(), Value::Null);
        row.insert("adopted_blank_reason".into(), why.clone());
    }
    row.insert("purpose".into(), Value::Null);
    row.insert("purpose_blank_reason".into(), why);
}

/// Each fill's candidate by order id ([`fill_candidates`]): the candidate id, or why there is
/// none (a blank-reason object).
pub type FillCandidates = BTreeMap<String, Result<String, Value>>;

/// The candidate behind each order of `fills` (FIX-1021 B4, a fill row's `candidate_id`): the
/// order's intent (`execution.sqlite` `orders.intent_id`) → the decision that made the intent
/// (`runtime.sqlite` `execution_intents` `$.plan.decision.candidate_transition.id`, written
/// `[starter:]<candidate>@<decided ns>` by the planner, `composition/plan.rs`) → that candidate,
/// confirmed by its own record. Each step is one key lookup; a step that does not read is the
/// fill's reason.
pub fn fill_candidates(
    runtime: &Connection,
    execution: &Connection,
    fills: &[Fill],
) -> FillCandidates {
    const INTENTS: &str = "runtime.sqlite execution_intents";
    let mut out = FillCandidates::new();
    let (Ok(mut order), Ok(mut intent), Ok(mut record)) = (
        execution.prepare("SELECT intent_id FROM orders WHERE order_id = ?1"),
        runtime.prepare(
            "SELECT json_extract(request_json, '$.plan.decision.candidate_transition.id') \
             FROM execution_intents WHERE intent_id = ?1",
        ),
        runtime.prepare("SELECT 1 FROM candidate_record WHERE candidate_id = ?1"),
    ) else {
        return out;
    };
    for fill in fills {
        if out.contains_key(&fill.order_id) {
            continue;
        }
        let found = (|| -> Result<String, Value> {
            let intent_id: String = match order.query_row([&fill.order_id], |r| r.get(0)).optional()
            {
                Ok(Some(id)) => id,
                Ok(None) => {
                    return Err(crate::surface_http::blank::unjudgeable(
                        "체결의 주문이 주문 실행 기록에 없음 — 의도를 잇지 못함",
                        "execution.sqlite orders",
                        "행 없음",
                    ));
                }
                Err(error) => {
                    return Err(crate::surface_http::blank::error(
                        "체결의 주문을 읽지 못함",
                        "execution.sqlite orders",
                        &error.to_string(),
                        None,
                    ));
                }
            };
            let transition: Option<String> = match intent
                .query_row([&intent_id], |r| r.get::<_, Option<String>>(0))
                .optional()
            {
                Ok(Some(transition)) => transition,
                Ok(None) => {
                    return Err(crate::surface_http::blank::unjudgeable(
                        "주문의 집행 의도가 러너 기록에 없음",
                        INTENTS,
                        "행 없음",
                    ));
                }
                Err(error) => {
                    return Err(crate::surface_http::blank::error(
                        "주문의 집행 의도를 읽지 못함",
                        INTENTS,
                        &error.to_string(),
                        None,
                    ));
                }
            };
            let Some(transition) = transition else {
                return Err(crate::surface_http::blank::not_applicable(
                    "후보 결정 없이 낸 주문(집행 의도에 후보 전이가 없음)",
                ));
            };
            let bare = transition.strip_prefix("starter:").unwrap_or(&transition);
            let candidate = match bare.rsplit_once('@') {
                Some((id, at)) if !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit()) => id,
                _ => bare,
            };
            match record.query_row([candidate], |_| Ok(())).optional() {
                Ok(Some(())) => Ok(candidate.to_string()),
                Ok(None) => Err(crate::surface_http::blank::unjudgeable(
                    format!("결정이 가리키는 후보 {candidate} 의 기록이 없음"),
                    "runtime.sqlite candidate_record",
                    "행 없음",
                )),
                Err(error) => Err(crate::surface_http::blank::error(
                    "후보 기록을 읽지 못함",
                    "runtime.sqlite candidate_record",
                    &error.to_string(),
                    None,
                )),
            }
        })();
        out.insert(fill.order_id.clone(), found);
    }
    out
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
             limit_price_raw, price_scale, state, execution_mode, submitted_at_ns, updated_at_ns, \
             EXISTS (SELECT 1 FROM fills f WHERE f.order_id = orders.order_id) AS has_fill_row FROM orders \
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
        // Whether execd holds a fill row of the order - read here, not from a capped fill list.
        let has_fill_row = row.remove("has_fill_row").and_then(|v| v.as_i64());
        row.insert(
            "has_fill_row".to_string(),
            has_fill_row.map_or(Value::Null, |n| Value::Bool(n != 0)),
        );
        (account, row)
    })
    .collect();
    {
        let mut stmt = tx.prepare(
            "SELECT account_id, state, count(*), max(updated_at_ns) FROM orders o \
             WHERE state IN ('CANCELLED', 'REJECTED') AND filled_qty_raw = 0 \
             AND NOT EXISTS (SELECT 1 FROM fills f WHERE f.order_id = o.order_id) \
             GROUP BY account_id, state ORDER BY account_id, state",
        )?;
        facts.unexecuted = stmt
            .query_map([], |r| {
                Ok(Unexecuted {
                    account_id: r.get(0)?,
                    state: r.get(1)?,
                    count: r.get(2)?,
                    last_at_ns: r.get(3)?,
                })
            })?
            .collect::<Sql<_>>()?;
    }
    facts.lease = lease(&tx, EXECUTION_DB)?;
    tx.finish()?;
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An order's plan purpose in one query: a row's `$.plan.purpose`; no row, no field and an
    /// unread store each a named blank — never an entry by default (2026-10-26).
    #[test]
    fn an_order_carries_its_plan_purpose_or_why_not() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE execution_intents (intent_id TEXT PRIMARY KEY, request_json TEXT);
             INSERT INTO execution_intents VALUES
               ('adopt-sell:9#KR-PAPER', '{\"plan\":{\"purpose\":\"EXIT\"},\"adopted\":{\"broker_order_id\":\"kis-paper:1:9\"}}'),
               ('buy:adopted#KR-PAPER', '{\"plan\":{\"purpose\":\"ADD\"},\"adopted\":{\"broker_order_id\":\"kis-paper:1:8\"}}'),
               ('e#KR-PAPER', '{\"plan\":{\"purpose\":\"ADD\"},\"adopted\":null}'),
               ('bare#KR-PAPER', '{\"plan\":{}}');",
        )
        .unwrap();
        let ids = [
            "adopt-sell:9#KR-PAPER",
            "buy:adopted#KR-PAPER",
            "e#KR-PAPER",
            "bare#KR-PAPER",
            "gone#KR-PAPER",
        ];
        let purposes = plan_purposes(&conn, ids).unwrap();
        assert_eq!(purposes.len(), 4, "{purposes:?}");
        let row = |id: &str, error: Option<&str>| {
            let mut row = Row::new();
            row.insert("intent_id".into(), Value::String(id.into()));
            put_purpose(&mut row, &purposes, error);
            row
        };
        assert_eq!(row("adopt-sell:9#KR-PAPER", None)["purpose"], "EXIT");
        assert_eq!(row("adopt-sell:9#KR-PAPER", None)["adopted"], true);
        // An adopted BUY states ADD and adopted: the desk reads it as no new entry.
        let adopted_buy = row("buy:adopted#KR-PAPER", None);
        assert_eq!(adopted_buy["purpose"], "ADD");
        assert_eq!(adopted_buy["adopted"], true);
        assert_eq!(row("e#KR-PAPER", None)["purpose"], "ADD");
        assert_eq!(row("e#KR-PAPER", None)["adopted"], false);
        assert_eq!(row("bare#KR-PAPER", None)["adopted"], false);
        for (id, needle) in [("bare#KR-PAPER", "값 없음"), ("gone#KR-PAPER", "행 없음")] {
            let r = row(id, None);
            assert_eq!(r["purpose"], Value::Null, "{id}");
            assert_eq!(r["purpose_blank_reason"]["quality"], needle, "{id}");
        }
        let gone = row("gone#KR-PAPER", None);
        assert_eq!(gone["adopted"], Value::Null);
        assert_eq!(gone["adopted_blank_reason"]["quality"], "행 없음");
        let unread = row("gone#KR-PAPER", Some("database is locked"));
        assert_eq!(unread["purpose_blank_reason"]["code"], "ERROR");
        assert_eq!(unread["adopted_blank_reason"]["code"], "ERROR");
        assert!(plan_purposes(&conn, []).unwrap().is_empty());
    }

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
