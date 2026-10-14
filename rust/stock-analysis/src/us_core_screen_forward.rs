//! The US core screen's forward ledger — `<us learning>/us_core_screen_forward.json`
//! (`us_core_screen_forward.v1`), the port of `stockbot/learning/us_core_screen_forward.py`
//! (removed with this port; golden = `tests/fixtures/us_core_screen_parity.json`).
//!
//! One JSON file, written as `write_json` wrote it (`indent=2`, UTF-8 kept, NaN/Inf → `null`, the
//! platform's line ends, atomic replace), keys in the order the Python wrote and read them — so the
//! file's bytes do not change with the producer.
//!
//! * **register**: each screen's prediction is filed before its outcome exists — the top `N`, the
//!   cohort facts (families present, momentum coverage) and the judgment contract's hash. The
//!   document-level contract is frozen at its first write; a different contract stops the run (the
//!   Python `UsForwardContractChanged`; the deliberate-change path was never reachable from the
//!   screen and is not ported). Re-running a session replaces only that session's entry.
//! * **settle**: a `+5/+21/+63` session horizon is measured once the exchange calendar has reached
//!   it and every session of `[entry, exit]` is an available lake session; the return is
//!   `NEXT_OPEN_TO_CLOSE` (next session's open → exit close), a symbol whose window holds an adjacent
//!   `|ln| ≥ 0.4` jump or lacks its bars is dropped with the reason. Per horizon: top vs. mid-rank
//!   control, the whole cross-section's Spearman rank-IC and quintiles. A `MEASURED` horizon is kept
//!   as written. Cohorts: per contract and axis composition, the latest `+21` rank-IC of each
//!   calendar month; twelve months → mean, `t` (exact `statistics.stdev`) and the verdict.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use sha2::{Digest, Sha256};
use stock_data::bars_ingest::panel::DailyPanel;
use stock_data::calendar::UsRuleCalendar;
use stock_data::quant::numeric::fsum;
use stock_domain::market::MarketId;

use crate::core_screen;
use crate::daily_view::read_daily_panel;
use crate::py_compat::{Dumps, Layout, PyDict, PyValue, fmean, loads, median, py_round, stdev};
use crate::us_core_screen::{
    Bar, CORPORATE_ACTION_LOG_RETURN_LIMIT, DocumentRow, MARKET, ScreenDocument, ScreenError,
    available_sessions, bars_of, has_corporate_action_jump, path_text, read_document, ymd,
};

/// The ledger's schema.
pub const SCHEMA: &str = "us_core_screen_forward.v1";
/// The ledger's file name below the US learning directory.
pub const FILENAME: &str = "us_core_screen_forward.json";
/// Horizons registered for every screen (sessions).
pub const DEFAULT_HORIZONS: [i64; 3] = [5, 21, 63];
/// The judged horizon.
pub const PRIMARY_HORIZON_DAYS: i64 = 21;
/// The return measured.
pub const BASIS_NEXT_OPEN_TO_CLOSE: &str = "NEXT_OPEN_TO_CLOSE";
/// Monthly independent observations before a verdict.
pub const REQUIRED_MONTHLY_OBSERVATIONS: usize = 12;
const PRIMARY_ESTIMATOR: &str = "rank_ic_spearman";
const SCORE_LAYER: &str = "L1";
const STATUS_PENDING: &str = "PENDING";
const STATUS_MEASURED: &str = "MEASURED";
const DROP_NO_NEXT_OPEN: &str = "NO_NEXT_OPEN";
const DROP_NO_EXIT_BAR: &str = "NO_EXIT_BAR";
const DROP_BAD_PRICE: &str = "BAD_PRICE";
const DROP_CORPORATE_ACTION: &str = "CORPORATE_ACTION_SUSPECT";
/// The `settlement.owner` the ledger has always carried — the ledger's namespace string: the Python
/// module's name is kept for continuity with the rows already settled under it (lead 6e 2026-10-14),
/// so the file's bytes do not move either.
const SETTLEMENT_OWNER: &str = "stockbot.learning.us_core_screen_forward";
const CONTRACT_NOTE: &str = "월 독립관측 12개 축적 후 mean IC 의 t ≥ 2 로 판정한다. 그 전 표본으로 방향을 말하지 않는다. 지표 변경은 us_flow/plan.md 에 사유 등재 필수.";
const COHORT_NOTE: &str = "축 구성 국면이 바뀌면(예: 모멘텀 결측 100% → 0%) 그 전후는 서로 다른 신호이므로 관측 카운터를 분리해 센다 — 항목의 families_present_counts·momentum_coverage_pct 가 그 분리 키다. 두 국면을 한 표본으로 합쳐 t 를 만들지 않는다.";
const MONTHLY_SELECTION_RULE: &str = "같은 contract_hash·families_present_counts·momentum_coverage_pct 코호트에서 달력 월별 가장 늦은 MEASURED +21일 rank-IC 1건";

/// The screen facts a registration is made of.
#[derive(Clone, Debug)]
pub struct RegistrationSource {
    /// `trading_date` (`YYYY-MM-DD`).
    pub screen_date: String,
    /// The run's instant (`isoformat`).
    pub generated_at_utc: String,
    /// `price_asof` (`YYYYMMDD`).
    pub price_asof: String,
    /// Universe size.
    pub universe_count: usize,
    /// Ranked rows.
    pub ranked_count: usize,
    /// Listed top prefix.
    pub top_n: usize,
    /// The top prefix's symbols.
    pub top_symbols: Vec<String>,
    /// Ranked rows per family (value, quality, momentum).
    pub family_counts: [usize; 3],
}

/// What register + settle need besides the screen.
pub struct ForwardContext<'a> {
    /// `<us learning>`.
    pub learning_dir: &'a Path,
    /// The analysis lake the registered screens are read from.
    pub analysis_lake: &'a Path,
    /// The canonical lake (`D1` bars).
    pub canonical_lake: &'a Path,
    /// The exchange calendar.
    pub calendar: &'a UsRuleCalendar,
    /// The latest completed session (the run's listing date).
    pub latest: NaiveDate,
    /// Instruments a full session is measured against (the universe size).
    pub reference: usize,
    /// The run's instant (`isoformat`).
    pub generated_at_utc: &'a str,
    /// The screen's own `D1` read (its first session and its session counts / coverage), reused
    /// when it spans the settlement range.
    pub screen_sessions: Option<(NaiveDate, &'a DailyPanel)>,
}

/// What one settlement left in the ledger.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settled {
    /// The ledger file.
    pub path: PathBuf,
    /// Registrations.
    pub screen_count: usize,
    /// Measured horizon cells.
    pub measured_cell_count: usize,
    /// Pending horizon cells.
    pub pending_cell_count: usize,
}

fn input_err(message: impl Into<String>) -> ScreenError {
    ScreenError::Input(message.into())
}

// ── the contract ──────────────────────────────────────────────────────────────────────────

/// The judgment contract's terms (frozen; the bookkeeping fields are not part of them).
pub fn contract_terms() -> PyDict {
    let mut terms = PyDict::new();
    terms.set("primary_horizon_days", PRIMARY_HORIZON_DAYS);
    terms.set("primary_basis", BASIS_NEXT_OPEN_TO_CLOSE);
    terms.set("primary_estimator", PRIMARY_ESTIMATOR);
    terms.set(
        "required_monthly_observations",
        REQUIRED_MONTHLY_OBSERVATIONS,
    );
    terms.set(
        "secondary",
        PyValue::str_list(&[
            "quintile_spread_q1_q5",
            "horizon_5d",
            "horizon_63d",
            "top_vs_control_median",
        ]),
    );
    terms.set("note", CONTRACT_NOTE);
    terms.set("cohort_note", COHORT_NOTE);
    terms
}

/// `us-fwd-contract-` + the first 24 hex of the sha256 of the terms' canonical JSON
/// (`sort_keys`, `(",", ":")`, UTF-8 kept).
pub fn contract_hash(terms: &PyDict) -> String {
    let canonical = Dumps {
        layout: Layout::Compact,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(&PyValue::Dict(terms.clone()));
    let digest = hex::encode(Sha256::digest(canonical.as_bytes()));
    format!("us-fwd-contract-{}", &digest[..24])
}

fn judgment_contract(frozen_at: &str, revision: PyValue) -> PyDict {
    let mut contract = contract_terms();
    let hash = contract_hash(&contract);
    contract.set("contract_hash", hash);
    contract.set("contract_revision", revision);
    contract.set("frozen_at", frozen_at);
    contract
}

fn first_chars(text: &str, count: usize) -> String {
    text.chars().take(count).collect()
}

/// `(contract to write, prior contracts kept)`: frozen at the first write; a different contract
/// fails the run (`UsForwardContractChanged`).
fn frozen_contract(
    existing: Option<&PyDict>,
    generated_at_utc: &str,
) -> std::result::Result<(PyDict, Vec<PyValue>), ScreenError> {
    let terms = contract_terms();
    let digest = contract_hash(&terms);
    let today = first_chars(generated_at_utc, 10);
    let history = match existing.and_then(|d| d.get("contract_history")) {
        None => Vec::new(),
        Some(PyValue::List(items)) => items
            .iter()
            .filter(|item| matches!(item, PyValue::Dict(_)))
            .cloned()
            .collect(),
        // Iterating a str yields characters and a dict its keys — never a mapping.
        Some(PyValue::Str(_) | PyValue::Dict(_)) => Vec::new(),
        Some(other) => {
            return Err(input_err(format!(
                "contract_history is not iterable: {}",
                other.py_repr()
            )));
        }
    };
    let Some(PyValue::Dict(prior)) = existing.and_then(|d| d.get("contract")) else {
        return Ok((judgment_contract(&today, PyValue::Int(1)), history));
    };
    let prior_hash = match prior.get("contract_hash") {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    };
    let unchanged = if prior_hash.is_empty() {
        let mut prior_terms = PyDict::new();
        for (key, _) in terms.entries() {
            prior_terms.set(
                key.as_str(),
                prior.get(key).cloned().unwrap_or(PyValue::Null),
            );
        }
        PyValue::Dict(prior_terms).py_eq(&PyValue::Dict(terms.clone()))
    } else {
        prior_hash == digest
    };
    let revision = match prior.get("contract_revision") {
        Some(PyValue::Int(n)) if *n >= 1 => PyValue::Int(*n),
        Some(PyValue::Bool(true)) => PyValue::Bool(true),
        _ => PyValue::Int(1),
    };
    if !unchanged {
        return Err(input_err(format!(
            "판정 계약이 동결값과 다르다 — 결과를 본 뒤 지표를 갈아끼우는 경로를 막는다. 기존 revision={} hash={} · 새 hash={digest}. 정말 바꾸려면 us_flow/plan.md 에 사유를 등재하고 allow_contract_change=True 로 호출한다(구 revision 등록은 그대로 보존된다).",
            revision.py_str(),
            if prior_hash.is_empty() {
                "n/a"
            } else {
                prior_hash.as_str()
            }
        )));
    }
    let frozen = match prior.get("frozen_at") {
        Some(v) if v.truthy() => v.py_str(),
        _ => String::new(),
    };
    let frozen = if frozen.is_empty() { today } else { frozen };
    Ok((judgment_contract(&frozen, revision), history))
}

// ── the file ──────────────────────────────────────────────────────────────────────────────

/// `read_us_forward_report`: the ledger, or `None` when absent, unreadable, not JSON, not an object
/// or of another schema (never an empty stand-in).
pub fn read_report(path: &Path) -> Option<PyDict> {
    let text = String::from_utf8(std::fs::read(path).ok()?).ok()?;
    match loads(&text).ok()? {
        PyValue::Dict(doc) if doc.get("schema").and_then(PyValue::as_str) == Some(SCHEMA) => {
            Some(doc)
        }
        _ => None,
    }
}

/// `write_json(path, value)`: `indent=2` text + new line in the platform's line ends, written to a
/// temporary file beside the target, flushed to disk and renamed over it (a transient Windows
/// sharing denial is retried as the Python writer retried it).
fn write_json(path: &Path, value: &PyValue) -> std::result::Result<(), ScreenError> {
    let write_err = |e: std::io::Error| {
        ScreenError::Write(format!("atomic write failed for {}: {e}", path_text(path)))
    };
    let mut text = Dumps::WRITE_JSON.text(value);
    text.push('\n');
    if cfg!(windows) {
        text = text.replace('\n', "\r\n");
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir).map_err(write_err)?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let tmp = dir.join(format!(".{FILENAME}.{}.{nanos}.tmp", std::process::id()));
    let written = (|| {
        use std::io::Write;
        let mut file = std::fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(write_err(e));
    }
    let mut attempt = 0u32;
    loop {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if attempt + 1 < 6 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) => {
                std::thread::sleep(std::time::Duration::from_millis(10 << attempt));
                attempt += 1;
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(write_err(e));
            }
        }
    }
}

// ── register ──────────────────────────────────────────────────────────────────────────────

fn pending(days: PyValue, reason: String) -> PyValue {
    let mut out = PyDict::new();
    out.set("horizon_days", days);
    out.set("status", STATUS_PENDING);
    out.set("pending_reason", reason);
    PyValue::Dict(out)
}

fn registration(
    source: &RegistrationSource,
    snapshot_file: &str,
    contract_hash: &str,
    revision: i64,
) -> PyValue {
    let mut families = PyDict::new();
    for (family, index) in [("momentum", 2), ("quality", 1), ("value", 0)] {
        families.set(family, source.family_counts[index]);
    }
    let momentum_rows = source.family_counts[2];
    let mut out = PyDict::new();
    out.set("screen_date", source.screen_date.as_str());
    out.set("generated_at_utc", source.generated_at_utc.as_str());
    out.set("price_asof", source.price_asof.as_str());
    out.set("snapshot_file", snapshot_file);
    out.set("universe_count", source.universe_count);
    out.set("ranked_count", source.ranked_count);
    out.set("top_n", source.top_n);
    out.set("score_layer", SCORE_LAYER);
    out.set("contract_hash", contract_hash);
    out.set("contract_revision", revision);
    out.set("families_present_counts", families);
    out.set(
        "momentum_coverage_pct",
        (source.ranked_count > 0)
            .then(|| py_round(100.0 * momentum_rows as f64 / source.ranked_count as f64, 4)),
    );
    out.set("top_symbols", PyValue::str_list(&source.top_symbols));
    out.set(
        "horizons",
        DEFAULT_HORIZONS
            .iter()
            .map(|days| {
                pending(
                    PyValue::Int(*days),
                    format!("등재일 +{days}거래일 종가 미도래"),
                )
            })
            .collect::<Vec<_>>(),
    );
    PyValue::Dict(out)
}

/// `register_us_core_screen_forward`: files `source` (upserting its session) and returns the ledger path.
///
/// # Errors
///
/// A contract that differs from the frozen one, an unwritable ledger.
pub fn register(
    ctx: &ForwardContext<'_>,
    source: &RegistrationSource,
    snapshot_file: &str,
) -> std::result::Result<PathBuf, ScreenError> {
    let path = ctx.learning_dir.join(FILENAME);
    let existing = read_report(&path);
    let (contract, history) = frozen_contract(existing.as_ref(), ctx.generated_at_utc)?;
    let screen_date = PyValue::Str(source.screen_date.clone());
    let mut registrations: Vec<PyValue> =
        match existing.as_ref().and_then(|d| d.get("registrations")) {
            Some(PyValue::List(items)) => items
                .iter()
                .filter(|item| {
                    item.as_dict().is_some_and(|d| {
                        !d.get("screen_date")
                            .is_some_and(|value| value.py_eq(&screen_date))
                    })
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
    let hash = contract
        .get("contract_hash")
        .and_then(PyValue::as_str)
        .unwrap_or_default()
        .to_string();
    let revision = match contract.get("contract_revision") {
        Some(PyValue::Int(n)) => *n,
        _ => 1,
    };
    registrations.push(registration(source, snapshot_file, &hash, revision));
    registrations.sort_by_cached_key(|item| {
        item.as_dict()
            .and_then(|d| d.get("screen_date"))
            .map_or_else(String::new, PyValue::py_str)
    });
    let (settlement, measured, pending_cells) = settlement_metadata(&registrations)?;
    let mut payload = PyDict::new();
    payload.set("schema", SCHEMA);
    payload.set("market", MARKET);
    payload.set("generated_at_utc", ctx.generated_at_utc);
    payload.set("contract", contract);
    payload.set("settlement", settlement);
    payload.set("screen_count", registrations.len());
    payload.set("measured_cell_count", measured);
    payload.set("pending_cell_count", pending_cells);
    payload.set("registrations", registrations);
    if !history.is_empty() {
        payload.set("contract_history", history);
    }
    write_json(&path, &PyValue::Dict(payload))?;
    Ok(path)
}

// ── cohorts ───────────────────────────────────────────────────────────────────────────────

/// The registration's `+21` cross-section rank-IC when measured (`_primary_rank_ic`).
fn primary_rank_ic(registration: &PyDict) -> Option<f64> {
    let horizons = registration.get("horizons")?.as_list()?;
    for horizon in horizons {
        let Some(horizon) = horizon.as_dict() else {
            continue;
        };
        let primary = horizon
            .get("horizon_days")
            .is_some_and(|d| d.py_eq(&PyValue::Int(PRIMARY_HORIZON_DAYS)))
            && horizon.get("status").and_then(PyValue::as_str) == Some(STATUS_MEASURED);
        if !primary {
            continue;
        }
        let sections = horizon.get("cross_sections")?.as_list()?;
        for section in sections {
            let Some(section) = section.as_dict() else {
                continue;
            };
            if section.get("basis").and_then(PyValue::as_str) == Some(BASIS_NEXT_OPEN_TO_CLOSE)
                && section.get("score_layer").and_then(PyValue::as_str) == Some(SCORE_LAYER)
                && let Some(value) = section.get("rank_ic").and_then(PyValue::as_number)
                && value.is_finite()
            {
                return Some(value);
            }
        }
    }
    None
}

fn sorted_keys(value: &PyValue) -> String {
    Dumps {
        layout: Layout::Default,
        sort_keys: true,
        non_finite_null: false,
    }
    .text(value)
}

/// `_cohort_summaries`: per contract and axis composition, the latest measured `+21` rank-IC of each
/// calendar month.
fn cohort_summaries(registrations: &[PyValue]) -> Vec<PyValue> {
    struct Group {
        identity: PyDict,
        months: std::collections::BTreeMap<String, (String, f64)>,
    }
    let mut groups: std::collections::BTreeMap<String, Group> = std::collections::BTreeMap::new();
    for registration in registrations {
        let Some(reg) = registration.as_dict() else {
            continue;
        };
        let Some(rank_ic) = primary_rank_ic(reg) else {
            continue;
        };
        let screen_date = match reg.get("screen_date") {
            Some(v) if v.truthy() => v.py_str(),
            _ => String::new(),
        };
        if screen_date.chars().count() < 7 {
            continue;
        }
        let mut identity = PyDict::new();
        identity.set(
            "contract_hash",
            match reg.get("contract_hash") {
                Some(v) if v.truthy() => v.py_str(),
                _ => String::new(),
            },
        );
        identity.set(
            "contract_revision",
            reg.get("contract_revision")
                .cloned()
                .unwrap_or(PyValue::Null),
        );
        identity.set(
            "families_present_counts",
            match reg.get("families_present_counts") {
                Some(PyValue::Dict(d)) => PyValue::Dict(d.clone()),
                _ => PyValue::Dict(PyDict::new()),
            },
        );
        identity.set(
            "momentum_coverage_pct",
            reg.get("momentum_coverage_pct")
                .cloned()
                .unwrap_or(PyValue::Null),
        );
        let key = sorted_keys(&PyValue::Dict(identity.clone()));
        let group = groups.entry(key).or_insert_with(|| Group {
            identity,
            months: std::collections::BTreeMap::new(),
        });
        let month = first_chars(&screen_date, 7);
        let replace = group
            .months
            .get(&month)
            .is_none_or(|(prior, _)| screen_date > *prior);
        if replace {
            group.months.insert(month, (screen_date, rank_ic));
        }
    }
    groups
        .into_values()
        .map(|group| {
            let observations: Vec<&(String, f64)> = group.months.values().collect();
            let count = observations.len();
            let mut summary = group.identity.clone();
            summary.set("monthly_observation_count", count);
            summary.set(
                "required_monthly_observations",
                REQUIRED_MONTHLY_OBSERVATIONS,
            );
            summary.set(
                "judgment_status",
                if count >= REQUIRED_MONTHLY_OBSERVATIONS {
                    "EVALUABLE"
                } else {
                    STATUS_PENDING
                },
            );
            summary.set(
                "monthly_observations",
                observations
                    .iter()
                    .map(|(screen_date, rank_ic)| {
                        let mut item = PyDict::new();
                        item.set("screen_date", screen_date.as_str());
                        item.set("rank_ic", *rank_ic);
                        PyValue::Dict(item)
                    })
                    .collect::<Vec<_>>(),
            );
            if count >= REQUIRED_MONTHLY_OBSERVATIONS {
                let values: Vec<f64> = observations.iter().map(|(_, ic)| *ic).collect();
                let mean_ic = fmean(&values).unwrap_or(f64::NAN);
                let sd = stdev(&values).unwrap_or(f64::NAN);
                let t_stat = (sd > 0.0).then(|| mean_ic / (sd / (count as f64).sqrt()));
                summary.set("mean_rank_ic", mean_ic);
                summary.set("t_stat", t_stat);
                summary.set(
                    "verdict",
                    match t_stat {
                        Some(t) if t >= 2.0 => "SUPPORTED",
                        Some(_) => "NOT_SUPPORTED",
                        None => "UNDEFINED",
                    },
                );
            }
            PyValue::Dict(summary)
        })
        .collect()
}

/// `_settlement_metadata`: the `settlement` block and the measured / pending cell counts.
fn settlement_metadata(
    registrations: &[PyValue],
) -> std::result::Result<(PyDict, usize, usize), ScreenError> {
    let mut measured = 0usize;
    let mut pending_cells = 0usize;
    for registration in registrations {
        let Some(horizons) = registration
            .as_dict()
            .and_then(|d| d.get("horizons"))
            .and_then(PyValue::as_list)
        else {
            continue;
        };
        for horizon in horizons {
            let Some(horizon) = horizon.as_dict() else {
                continue;
            };
            if horizon.get("status").and_then(PyValue::as_str) == Some(STATUS_MEASURED) {
                measured += 1;
            } else {
                pending_cells += 1;
            }
        }
    }
    let mut settlement = PyDict::new();
    settlement.set("implemented", true);
    settlement.set("owner", SETTLEMENT_OWNER);
    settlement.set("basis", BASIS_NEXT_OPEN_TO_CLOSE);
    settlement.set("monthly_selection_rule", MONTHLY_SELECTION_RULE);
    settlement.set("cohorts", cohort_summaries(registrations));
    Ok((settlement, measured, pending_cells))
}

// ── settle ─────────────────────────────────────────────────────────────────────────────────

/// Python `int(v)` of a horizon's `horizon_days`.
fn py_int(value: Option<&PyValue>) -> std::result::Result<i64, ScreenError> {
    match value {
        Some(PyValue::Int(n)) => Ok(*n),
        Some(PyValue::Bool(b)) => Ok(i64::from(*b)),
        Some(PyValue::Float(f)) if f.is_finite() => Ok(f.trunc() as i64),
        Some(PyValue::Str(s)) => crate::py_compat::py_strip(s)
            .parse()
            .map_err(|_| input_err(format!("invalid literal for int(): {s:?}"))),
        _ => Err(input_err("horizon_days is missing or not a number")),
    }
}

/// `isinstance(days, int) and days > 0` → `(the value as written, its integer)`.
fn horizon_days(value: Option<&PyValue>) -> std::result::Result<(PyValue, i64), ScreenError> {
    match value {
        Some(PyValue::Int(n)) if *n > 0 => Ok((PyValue::Int(*n), *n)),
        Some(PyValue::Bool(true)) => Ok((PyValue::Bool(true), 1)),
        _ => Err(input_err("horizon_days must be int > 0")),
    }
}

fn locator(root: &Path, screen_date: &str) -> String {
    format!(
        "{}/core_screen market={MARKET} date={screen_date}",
        path_text(root)
    )
}

/// A registration whose horizons are due, waiting for the bars.
struct Job {
    index: usize,
    document: ScreenDocument,
    entry_date: String,
    next_date: String,
    computable: Vec<(PyValue, i64, String)>,
    max_exit: String,
}

/// `settle_us_core_screen_forward`: measures every due horizon and rewrites the ledger.
///
/// `calendar` = the exchange sessions (`YYYYMMDD`, ascending) from the oldest registration on;
/// `available` = those the lake holds as a cross-section.
///
/// # Errors
///
/// An absent or broken ledger, a registration that breaks the ledger's shape, an unreadable lake, an
/// unwritable ledger.
pub fn settle(
    ctx: &ForwardContext<'_>,
    calendar: &[String],
    available: &HashSet<String>,
) -> std::result::Result<Settled, ScreenError> {
    let path = ctx.learning_dir.join(FILENAME);
    let Some(mut report) = read_report(&path) else {
        let state = if path.exists() {
            "손상/스키마 불일치"
        } else {
            "부재"
        };
        return Err(input_err(format!(
            "US forward 등록부 {state}: {}",
            path_text(&path)
        )));
    };
    let sorted_unique = calendar.windows(2).all(|w| w[0] < w[1]);
    if calendar.is_empty()
        || !sorted_unique
        || calendar
            .iter()
            .any(|d| d.len() != 8 || !d.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(input_err(
            "calendar must be sorted unique YYYYMMDD sessions",
        ));
    }
    let session_index: HashMap<&str, usize> = calendar
        .iter()
        .enumerate()
        .map(|(i, d)| (d.as_str(), i))
        .collect();
    let Some(PyValue::List(raw_registrations)) = report.get("registrations").cloned() else {
        return Err(input_err("registrations must be a list"));
    };

    let mut registrations: Vec<PyDict> = Vec::with_capacity(raw_registrations.len());
    let mut updated_all: Vec<Vec<PyValue>> = Vec::with_capacity(raw_registrations.len());
    let mut jobs: Vec<Job> = Vec::new();
    for raw in &raw_registrations {
        let Some(registration) = raw.as_dict().cloned() else {
            return Err(input_err("registration must be an object"));
        };
        let Some(PyValue::List(raw_horizons)) = registration.get("horizons").cloned() else {
            return Err(input_err("registration.horizons must be a list"));
        };
        let entry_date = match registration.get("price_asof") {
            Some(v) if v.truthy() => v.py_str(),
            _ => String::new(),
        };
        let mut updated: Vec<PyValue> = Vec::new();
        let Some(&entry_index) = session_index.get(entry_date.as_str()) else {
            for horizon in &raw_horizons {
                if horizon
                    .as_dict()
                    .and_then(|h| h.get("status"))
                    .and_then(PyValue::as_str)
                    == Some(STATUS_MEASURED)
                {
                    updated.push(horizon.clone());
                    continue;
                }
                let (days, _) =
                    horizon_days(horizon.as_dict().and_then(|h| h.get("horizon_days")))?;
                updated.push(pending(
                    days,
                    format!(
                        "등재 기준일 {}이 거래소 캘린더에 없음",
                        if entry_date.is_empty() {
                            "—"
                        } else {
                            entry_date.as_str()
                        }
                    ),
                ));
            }
            registrations.push(registration);
            updated_all.push(updated);
            continue;
        };
        let next_date = calendar.get(entry_index + 1).cloned().unwrap_or_default();
        let mut computable: Vec<(PyValue, i64, String)> = Vec::new();
        for horizon in &raw_horizons {
            let Some(h) = horizon.as_dict() else {
                return Err(input_err("horizon must be an object"));
            };
            if h.get("status").and_then(PyValue::as_str) == Some(STATUS_MEASURED) {
                updated.push(horizon.clone());
                continue;
            }
            let (days_value, days) = horizon_days(h.get("horizon_days"))?;
            let shown = days_value.py_str();
            let exit_index = entry_index + usize::try_from(days).unwrap_or(usize::MAX / 2);
            if exit_index >= calendar.len() {
                let missing = exit_index - (calendar.len() - 1);
                updated.push(pending(
                    days_value,
                    format!("+{shown}거래일 미도래 — {missing}거래일 더 필요"),
                ));
                continue;
            }
            let missing: Vec<&String> = calendar[entry_index..=exit_index]
                .iter()
                .filter(|d| !available.contains(*d))
                .collect();
            if let Some(first) = missing.first() {
                updated.push(pending(
                    days_value,
                    format!(
                        "+{shown}거래일 원장 세션 {}개 부족 (첫 결측 {first})",
                        missing.len()
                    ),
                ));
                continue;
            }
            computable.push((days_value.clone(), days, calendar[exit_index].clone()));
            updated.push(pending(days_value, "정산 준비 중".to_string()));
        }
        if !computable.is_empty() {
            let screen_date = match registration.get("screen_date") {
                Some(v) if v.truthy() => v.py_str(),
                _ => String::new(),
            };
            let read = core_screen::get(ctx.analysis_lake, MARKET, &screen_date)
                .ok()
                .flatten()
                .and_then(|value| read_document(&PyValue::from(&value)).ok());
            let invalid = match &read {
                None => true,
                Some(doc) => {
                    doc.market != MARKET
                        || !registration
                            .get("screen_date")
                            .is_some_and(|d| d.py_eq(&PyValue::Str(doc.trading_date.clone())))
                        || doc.price_asof != entry_date
                }
            };
            let eligible = read.as_ref().map_or(0, |doc| eligible_rows(doc).len());
            let reason = if invalid {
                Some(format!(
                    "등록 스냅샷 부재·손상·계약 불일치({})",
                    locator(ctx.analysis_lake, &screen_date)
                ))
            } else if eligible == 0 {
                Some("등재일 종가가 있는 단면 행 0 — 정산 불가".to_string())
            } else {
                None
            };
            match (reason, read) {
                (Some(reason), _) => {
                    let due: Vec<&PyValue> = computable.iter().map(|(v, _, _)| v).collect();
                    let mut replaced = Vec::with_capacity(updated.len());
                    for item in updated {
                        let days = item.as_dict().and_then(|d| d.get("horizon_days"));
                        if days.is_some_and(|d| due.iter().any(|v| v.py_eq(d))) {
                            replaced.push(pending(PyValue::Int(py_int(days)?), reason.clone()));
                        } else {
                            replaced.push(item);
                        }
                    }
                    updated = replaced;
                }
                (None, Some(document)) => {
                    let max_exit = computable
                        .iter()
                        .map(|(_, _, exit)| exit.clone())
                        .max()
                        .unwrap_or_default();
                    jobs.push(Job {
                        index: registrations.len(),
                        document,
                        entry_date: entry_date.clone(),
                        next_date,
                        computable,
                        max_exit,
                    });
                }
                (None, None) => {}
            }
        }
        registrations.push(registration);
        updated_all.push(updated);
    }

    if !jobs.is_empty() {
        let symbols: HashSet<String> = jobs
            .iter()
            .flat_map(|job| {
                eligible_rows(&job.document)
                    .into_iter()
                    .map(|r| r.symbol.clone())
            })
            .collect();
        let start = jobs
            .iter()
            .map(|j| j.entry_date.clone())
            .min()
            .unwrap_or_default();
        let end = jobs
            .iter()
            .map(|j| j.max_exit.clone())
            .max()
            .unwrap_or_default();
        let day = |text: &str| {
            NaiveDate::parse_from_str(text, "%Y%m%d")
                .map_err(|_| input_err(format!("session {text:?} is not YYYYMMDD")))
        };
        let panel = read_daily_panel(
            ctx.canonical_lake,
            MarketId::Us,
            day(&start)?,
            day(&end)?,
            Some(symbols),
            None,
        )
        .map_err(|e| input_err(format!("D1 bars: {e}")))?
        .panel;
        for job in jobs {
            let rows = eligible_rows(&job.document);
            let bars: HashMap<&str, Vec<Bar>> = rows
                .iter()
                .map(|row| {
                    (
                        row.symbol.as_str(),
                        bars_of(&panel, &row.symbol, &job.entry_date, &job.max_exit),
                    )
                })
                .collect();
            let mut computed: Vec<(i64, PyValue)> = Vec::new();
            for (_, days, exit) in &job.computable {
                let value = evaluate_horizon(
                    &job.document,
                    &rows,
                    &bars,
                    *days,
                    &job.entry_date,
                    &job.next_date,
                    exit,
                    &session_index,
                );
                match computed.iter_mut().find(|(d, _)| d == days) {
                    Some(slot) => slot.1 = value,
                    None => computed.push((*days, value)),
                }
            }
            let mut replaced = Vec::with_capacity(updated_all[job.index].len());
            for item in std::mem::take(&mut updated_all[job.index]) {
                let days = py_int(item.as_dict().and_then(|d| d.get("horizon_days")))?;
                match computed.iter().find(|(d, _)| *d == days) {
                    Some((_, value)) => replaced.push(value.clone()),
                    None => replaced.push(item),
                }
            }
            updated_all[job.index] = replaced;
        }
    }

    let registrations: Vec<PyValue> = registrations
        .into_iter()
        .zip(updated_all)
        .map(|(mut registration, updated)| {
            registration.set("horizons", updated);
            PyValue::Dict(registration)
        })
        .collect();
    let (settlement, measured, pending_cells) = settlement_metadata(&registrations)?;
    let screen_count = registrations.len();
    report.set("generated_at_utc", ctx.generated_at_utc);
    report.set("settlement", settlement);
    report.set("screen_count", screen_count);
    report.set("measured_cell_count", measured);
    report.set("pending_cell_count", pending_cells);
    report.set("registrations", registrations);
    write_json(&path, &PyValue::Dict(report))?;
    Ok(Settled {
        path,
        screen_count,
        measured_cell_count: measured,
        pending_cell_count: pending_cells,
    })
}

/// Rows whose close is on the listing session, in score order (`_eligible_rows`).
fn eligible_rows(document: &ScreenDocument) -> Vec<&DocumentRow> {
    document
        .rows
        .iter()
        .filter(|row| row.close.is_some() && row.close_date == document.price_asof)
        .collect()
}

/// `NEXT_OPEN_TO_CLOSE` of one symbol, or why it was dropped (`_measure_return`).
fn measure_return(
    bars: &[Bar],
    entry_date: &str,
    next_date: &str,
    exit_date: &str,
    session_index: &HashMap<&str, usize>,
) -> (Option<f64>, Option<&'static str>) {
    let positive = |v: f64| v.is_finite() && v > 0.0;
    let relevant: Vec<&Bar> = bars
        .iter()
        .filter(|bar| entry_date <= bar.date.as_str() && bar.date.as_str() <= exit_date)
        .collect();
    if relevant.iter().any(|bar| !positive(bar.close)) {
        return (None, Some(DROP_BAD_PRICE));
    }
    for pair in relevant.windows(2) {
        let (previous, current) = (pair[0], pair[1]);
        let consecutive = match (
            session_index.get(previous.date.as_str()),
            session_index.get(current.date.as_str()),
        ) {
            (Some(p), Some(c)) => *c == p + 1,
            _ => false,
        };
        if consecutive
            && has_corporate_action_jump(
                &[
                    (previous.date.as_str(), previous.close),
                    (current.date.as_str(), current.close),
                ],
                CORPORATE_ACTION_LOG_RETURN_LIMIT,
            )
        {
            return (None, Some(DROP_CORPORATE_ACTION));
        }
    }
    let by_date = |date: &str| relevant.iter().rev().find(|bar| bar.date == date);
    let Some(next_bar) = by_date(next_date) else {
        return (None, Some(DROP_NO_NEXT_OPEN));
    };
    if !positive(next_bar.open) {
        return (None, Some(DROP_BAD_PRICE));
    }
    let Some(exit_bar) = by_date(exit_date) else {
        return (None, Some(DROP_NO_EXIT_BAR));
    };
    if !positive(exit_bar.close) {
        return (None, Some(DROP_BAD_PRICE));
    }
    let forward = exit_bar.close / next_bar.open - 1.0;
    if forward.is_finite() {
        (Some(forward), None)
    } else {
        (None, Some(DROP_BAD_PRICE))
    }
}

fn reason_counts(symbols: &[&str], reasons: &HashMap<&str, Option<&'static str>>) -> PyDict {
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for symbol in symbols {
        if let Some(Some(reason)) = reasons.get(symbol) {
            *counts.entry(reason).or_insert(0) += 1;
        }
    }
    let mut out = PyDict::new();
    for (reason, count) in counts {
        out.set(reason, count);
    }
    out
}

fn mean_and_median(values: &[f64]) -> (Option<f64>, Option<f64>) {
    (fmean(values), median(values))
}

fn aggregate_group(
    group: &str,
    symbols: &[&str],
    measured: &HashMap<&str, f64>,
    reasons: &HashMap<&str, Option<&'static str>>,
) -> PyDict {
    let values: Vec<f64> = symbols
        .iter()
        .filter_map(|s| measured.get(s).copied())
        .collect();
    let (mean, mid) = mean_and_median(&values);
    let mut out = PyDict::new();
    out.set("basis", BASIS_NEXT_OPEN_TO_CLOSE);
    out.set("group", group);
    out.set("n", values.len());
    out.set("listed", symbols.len());
    out.set("mean_return", mean);
    out.set("median_return", mid);
    out.set(
        "hit_rate",
        (!values.is_empty())
            .then(|| values.iter().filter(|v| **v > 0.0).count() as f64 / values.len() as f64),
    );
    out.set("dropped", reason_counts(symbols, reasons));
    out
}

fn number_of(dict: &PyDict, key: &str) -> Option<f64> {
    dict.get(key).and_then(PyValue::as_number)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_horizon(
    document: &ScreenDocument,
    rows: &[&DocumentRow],
    bars: &HashMap<&str, Vec<Bar>>,
    horizon: i64,
    entry_date: &str,
    next_date: &str,
    exit_date: &str,
    session_index: &HashMap<&str, usize>,
) -> PyValue {
    // Top N and an equally sized mid-rank control (`_select_groups`).
    let top: Vec<&str> = rows
        .iter()
        .take(document.top_n)
        .map(|r| r.symbol.as_str())
        .collect();
    let control: Vec<&str> = if document.top_n == 0 || rows.is_empty() {
        Vec::new()
    } else {
        let start = rows.len().saturating_sub(document.top_n) / 2;
        let top_set: HashSet<&str> = top.iter().copied().collect();
        rows.iter()
            .skip(start)
            .take(document.top_n)
            .map(|r| r.symbol.as_str())
            .filter(|s| !top_set.contains(s))
            .collect()
    };
    let empty: Vec<Bar> = Vec::new();
    let mut measured: HashMap<&str, f64> = HashMap::new();
    let mut reasons: HashMap<&str, Option<&'static str>> = HashMap::new();
    for row in rows {
        let (value, reason) = measure_return(
            bars.get(row.symbol.as_str()).unwrap_or(&empty),
            entry_date,
            next_date,
            exit_date,
            session_index,
        );
        reasons.insert(row.symbol.as_str(), reason);
        if let Some(value) = value {
            measured.insert(row.symbol.as_str(), value);
        }
    }
    let top_cell = aggregate_group("TOP", &top, &measured, &reasons);
    let control_cell = aggregate_group("CONTROL", &control, &measured, &reasons);

    // The whole cross-section.
    let ordered: Vec<&str> = rows.iter().map(|r| r.symbol.as_str()).collect();
    let paired: Vec<(f64, f64)> = rows
        .iter()
        .filter_map(|r| {
            measured
                .get(r.symbol.as_str())
                .map(|v| (r.composite_score, *v))
        })
        .collect();
    let rank_ic = if paired.is_empty() {
        None
    } else {
        let scores: Vec<f64> = paired.iter().map(|p| p.0).collect();
        let returns: Vec<f64> = paired.iter().map(|p| p.1).collect();
        spearman_ic(&scores, &returns)
    };
    let mut quintiles = Vec::with_capacity(5);
    for index in 0..5 {
        let start = ordered.len() * index / 5;
        let stop = ordered.len() * (index + 1) / 5;
        let values: Vec<f64> = ordered[start..stop]
            .iter()
            .filter_map(|s| measured.get(s).copied())
            .collect();
        let (mean, mid) = mean_and_median(&values);
        let mut bucket = PyDict::new();
        bucket.set("rank", index + 1);
        bucket.set("n", values.len());
        bucket.set("listed", stop - start);
        bucket.set("mean_return", mean);
        bucket.set("median_return", mid);
        quintiles.push(bucket);
    }
    let spread = |field: &str| match (
        number_of(&quintiles[0], field),
        number_of(&quintiles[4], field),
    ) {
        (Some(high), Some(low)) => Some(high - low),
        _ => None,
    };
    let mut section = PyDict::new();
    section.set("basis", BASIS_NEXT_OPEN_TO_CLOSE);
    section.set("score_layer", SCORE_LAYER);
    section.set("n", paired.len());
    section.set("listed", ordered.len());
    section.set("rank_ic", rank_ic);
    let (spread_mean, spread_median) = (spread("mean_return"), spread("median_return"));
    section.set(
        "quintiles",
        quintiles.into_iter().map(PyValue::Dict).collect::<Vec<_>>(),
    );
    section.set("spread_mean", spread_mean);
    section.set("spread_median", spread_median);
    section.set("dropped", reason_counts(&ordered, &reasons));

    let difference =
        |field: &str| match (number_of(&top_cell, field), number_of(&control_cell, field)) {
            (Some(t), Some(c)) => Some(t - c),
            _ => None,
        };
    let mut versus = PyDict::new();
    versus.set("mean_spread", difference("mean_return"));
    versus.set("median_spread", difference("median_return"));

    let mut out = PyDict::new();
    out.set("horizon_days", horizon);
    out.set("status", STATUS_MEASURED);
    out.set("entry_date", entry_date);
    out.set("next_open_date", next_date);
    out.set("exit_date", exit_date);
    out.set("cross_section_size", rows.len());
    out.set("ineligible_count", document.rows.len() - rows.len());
    out.set("top_symbols", PyValue::str_list(&top));
    out.set("control_symbols", PyValue::str_list(&control));
    out.set(
        "cells",
        vec![PyValue::Dict(top_cell), PyValue::Dict(control_cell)],
    );
    out.set("cross_sections", vec![PyValue::Dict(section)]);
    out.set("top_vs_control", versus);
    PyValue::Dict(out)
}

// ── Spearman (`stockbot/learning/information_coefficient.py`) ───────────────────────────────

/// Ranks with ties averaged (1-based), from a stable sort.
fn average_ranks(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| {
        values[a]
            .partial_cmp(&values[b])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut ranks = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && values[order[j + 1]] == values[order[i]] {
            j += 1;
        }
        let average = (i + j) as f64 / 2.0 + 1.0;
        for &k in &order[i..=j] {
            ranks[k] = average;
        }
        i = j + 1;
    }
    ranks
}

fn pearson(x: &[f64], y: &[f64]) -> Option<f64> {
    let mx = fmean(x)?;
    let my = fmean(y)?;
    let sxx = fsum(&x.iter().map(|v| (v - mx) * (v - mx)).collect::<Vec<_>>());
    let syy = fsum(&y.iter().map(|v| (v - my) * (v - my)).collect::<Vec<_>>());
    if sxx <= 0.0 || syy <= 0.0 {
        return None;
    }
    let sxy = fsum(
        &x.iter()
            .zip(y)
            .map(|(a, b)| (a - mx) * (b - my))
            .collect::<Vec<_>>(),
    );
    Some((sxy / (sxx * syy).sqrt()).clamp(-1.0, 1.0))
}

/// Spearman rank-IC of scores against forward returns (`spearman_ic`): Pearson of the tie-averaged
/// ranks; `None` with fewer than two pairs, a length mismatch or no rank variance.
pub fn spearman_ic(scores: &[f64], forwards: &[f64]) -> Option<f64> {
    if scores.len() != forwards.len() || scores.len() < 2 {
        return None;
    }
    pearson(&average_ranks(scores), &average_ranks(forwards))
}

// ── the run's forward step ────────────────────────────────────────────────────────────────

/// Register the screen, then settle every registration (`run_us_core_screen.py`'s forward step).
///
/// # Errors
///
/// As [`register`] and [`settle`]; a ledger without one valid `price_asof` after registering.
pub fn register_and_settle(
    ctx: &ForwardContext<'_>,
    source: &RegistrationSource,
    snapshot_file: &str,
    log: &mut dyn FnMut(&str),
) -> std::result::Result<Settled, ScreenError> {
    let path = register(ctx, source, snapshot_file)?;
    let asofs: Vec<String> = read_report(&path)
        .and_then(|report| match report.get("registrations") {
            Some(PyValue::List(items)) => Some(
                items
                    .iter()
                    .filter_map(|item| {
                        item.as_dict()?
                            .get("price_asof")?
                            .as_str()
                            .map(str::to_string)
                    })
                    .filter(|asof| asof.len() == 8 && asof.bytes().all(|b| b.is_ascii_digit()))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    let Some(first) = asofs.iter().min() else {
        let message = format!(
            "forward 등록부에 유효한 price_asof가 없다: {}",
            path_text(&path)
        );
        log(&message);
        return Err(input_err(message));
    };
    let start = NaiveDate::parse_from_str(first, "%Y%m%d").map_err(|_| {
        input_err(format!(
            "time data {first:?} does not match format '%Y%m%d'"
        ))
    })?;
    let calendar: Vec<String> = ctx
        .calendar
        .trading_days_in(start, ctx.latest)
        .map_err(|e| input_err(e.to_string()))?
        .into_iter()
        .map(ymd)
        .collect();
    let available: Vec<NaiveDate> = match ctx.screen_sessions {
        Some((screen_start, panel)) if screen_start <= start => {
            available_sessions(panel, ctx.calendar, start, ctx.latest, ctx.reference)
                .map_err(input_err)?
        }
        _ if start > ctx.latest => Vec::new(),
        _ => {
            let read = read_daily_panel(
                ctx.canonical_lake,
                MarketId::Us,
                start,
                ctx.latest,
                Some(HashSet::new()),
                None,
            )
            .map_err(|e| input_err(format!("D1 sessions: {e}")))?;
            available_sessions(&read.panel, ctx.calendar, start, ctx.latest, ctx.reference)
                .map_err(input_err)?
        }
    };
    let available: HashSet<String> = available.into_iter().map(ymd).collect();
    settle(ctx, &calendar, &available)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_hash_is_the_frozen_one() {
        assert_eq!(
            contract_hash(&contract_terms()),
            "us-fwd-contract-dfecdd62d256256aec2cb566"
        );
    }

    #[test]
    fn spearman_averages_ties_and_refuses_flat_input() {
        assert_eq!(spearman_ic(&[1.0, 2.0], &[3.0, 3.0]), None);
        assert_eq!(spearman_ic(&[1.0], &[2.0]), None);
        assert_eq!(
            average_ranks(&[10.0, 30.0, 30.0, 50.0]),
            vec![1.0, 2.5, 2.5, 4.0]
        );
        assert_eq!(spearman_ic(&[1.0, 2.0, 3.0], &[1.0, 2.0, 3.0]), Some(1.0));
    }
}
