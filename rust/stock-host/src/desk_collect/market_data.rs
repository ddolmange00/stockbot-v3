//! The desk's market-data axes in Rust (desk-collect stage 2, lead 6e 2026-10-14 — 정민님
//! "파이썬 메모리 경로 → Rust 최대한"): the five-minute axes and `public_figures` of the Python
//! job's step 1 (`stockbot/analysis/refresh_desk_market_data.py` `refresh_desk_market_data`).
//! With them here the Python desk job only keeps its 15-minute-and-slower axes and can run every
//! 15 minutes instead of every 5.
//!
//! # One run
//!
//! Every axis of [`MARKET_DATA_AXES`] is claimed in the shared lease table ([`SourceHealth`] —
//! the Python job claims its own axes there), run when due, and recorded: a result's `status`
//! and `row_count` on success (a designed blank keeps `last_success_at`), the error on failure
//! (retried after a minute). A failed axis never stops the others. Each axis writes the durable
//! file or store the Rust desk reads (`legacy_import::desk_projection`, `surface_http::atlas`), the
//! same JSON value the Python axis wrote ([`write_json`]: two-space indent, non-ASCII kept, a
//! trailing newline, written then renamed).
//!
//! # The axes (the Python coordinator's order)
//!
//! | axis | cadence | writes (below the state directory) | module |
//! |---|---|---|---|
//! | `us_market_brief` | 5 min | `us_market_brief.json` | [`super::us_market_brief`] |
//! | `kr_market_news` | 5 min | `kr_market_news.json` | [`super::kr_market_news`] |
//! | `kr_earnings` | 5 min | `kr_earnings_calendar.json` | [`super::kr_earnings`] |
//! | `earnings_events` | 5 min | `earnings_events/{US,KR}.json` (`earnings_events.v1`) | [`super::earnings_events`] |
//! | `public_figures` | 10 min | `public_figure_posts.sqlite3` | [`super::public_figures`] |
//! | `open_gap_forecast` | 5 min | `open_gap_forecast.json` | [`open_gap_forecast`] |
//! | `linked_ideas` | 5 min | `linked_ideas.json` | [`linked_ideas`] |
//!
//! The keyed axes read their producer keys ([`super::producer`]); `kr_earnings` reads the
//! analysis lake (`--analysis-root`, no network), `public_figures` and `linked_ideas` the config
//! directory's registries.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value, json};

use super::clock::iso_utc;
use super::health::SourceHealth;
use super::{DeskContext, DeskError, PublicJson};
use crate::legacy_import::py::{py_str, truthy};

/// The market-data axes this process runs, in the Python coordinator's order, with their
/// cadence (`_SOURCE_CADENCE_SECONDS`).
pub const MARKET_DATA_AXES: [(&str, i64); 7] = [
    ("us_market_brief", 300),
    ("kr_market_news", 300),
    ("kr_earnings", 300),
    // OVERHAUL-1103 O-17: after `kr_earnings`, whose calendar it reads.
    ("earnings_events", 300),
    ("public_figures", 600),
    ("open_gap_forecast", 300),
    ("linked_ideas", 300),
];

/// `open_gap_forecast.json` below the state directory.
pub const OPEN_GAP_FORECAST_FILE: &str = "open_gap_forecast.json";
/// Its `schema` (the desk projection checks it, `legacy_import::desk_projection::files`).
pub const OPEN_GAP_FORECAST_SCHEMA: &str = "open_gap_forecast.v1";
/// `linked_ideas.json` below the state directory.
pub const LINKED_IDEAS_FILE: &str = "linked_ideas.json";
/// The same file from the repository root, as the atlas watches it (`surface_http::atlas`).
pub const LINKED_IDEAS_REPO_PATH: &str = "data/state/linked_ideas.json";
/// Its `schema` (the atlas checks it, `surface_http::atlas::sources`).
pub const LINKED_IDEAS_SCHEMA: &str = "linked_ideas.v1";
/// The linked-asset registry below the config directory.
pub const LINKED_ASSET_REGISTRY: &str = "linked_asset_registry.json";

/// What one axis returned (the Python result dict's `status` and `row_count`, plus anything
/// else it reported).
#[derive(Clone, Debug, PartialEq)]
pub struct AxisOutcome {
    /// `status` (`OK`, `PARTIAL`, `EMPTY`, `UNAVAILABLE_*` …).
    pub status: String,
    /// `row_count`, when the axis counts rows.
    pub row_count: Option<i64>,
}

impl AxisOutcome {
    /// An outcome of `status` with `row_count` rows.
    pub fn new(status: impl Into<String>, row_count: Option<i64>) -> AxisOutcome {
        AxisOutcome {
            status: status.into(),
            row_count,
        }
    }

    /// The coordinator's reading of an axis' returned value (`isolate`):
    /// `str(result.get("status") or "OK").upper()` and an integer `row_count`; a value that is
    /// not a dict (`None` included) is `OK` without a count.
    pub fn of_result(result: Option<&Value>) -> AxisOutcome {
        let Some(Value::Object(result)) = result else {
            return AxisOutcome::new("OK", None);
        };
        let status = match result.get("status") {
            Some(status) if truthy(status) => py_str(status).to_uppercase(),
            _ => "OK".to_owned(),
        };
        let row_count = match result.get("row_count") {
            Some(Value::Number(count)) => count.as_i64(),
            Some(Value::Bool(flag)) => Some(i64::from(*flag)),
            _ => None,
        };
        AxisOutcome::new(status, row_count)
    }
}

/// What a run of the market-data axes did (`MarketDataRefreshReceipt`).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct MarketDataReceipt {
    /// The axes claimed and run, in order.
    pub attempted: Vec<String>,
    /// The axes that failed, with their error.
    pub failures: Vec<(String, String)>,
    /// Results whose recording was refused (the lease was lost to another process).
    pub unrecorded: Vec<String>,
}

/// Writes `value` as the Python `write_json` does (module doc), atomically: a temporary file in
/// the same directory, flushed to disk, renamed over the destination.
///
/// # Errors
///
/// The directory, the temporary file or the rename failed.
pub fn write_json(path: &Path, value: &Value) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
    text.push('\n');
    // The directory made, a temporary file beside the target written and synced, then renamed.
    stock_broker_view::ledger::write_atomic(path, text.as_bytes())
        .map_err(|error| error.to_string())
}

fn read_json(path: &Path) -> Option<Value> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
}

/// `refresh_open_gap_forecast`: the honest blank until an approved model writes a forecast — an
/// existing `open_gap_forecast.v1` file is reported as it is, else the blank is written. The
/// writer is the pre-open data job `scripts/ops/data_jobs/open_gap_forecast.py` (walk-forward
/// validated on lake history, `OBSERVE_ONLY`): its `OBSERVED` forecast or its measured
/// `UNAVAILABLE_VALIDATION_FAILED` / `UNAVAILABLE_INPUT_MISSING` is kept, never overwritten here.
///
/// # Errors
///
/// The blank cannot be written.
pub fn open_gap_forecast(state_dir: &Path, now: DateTime<Utc>) -> Result<AxisOutcome, String> {
    let path = state_dir.join(OPEN_GAP_FORECAST_FILE);
    if let Some(existing) = read_json(&path)
        && existing.get("schema").and_then(Value::as_str) == Some(OPEN_GAP_FORECAST_SCHEMA)
    {
        let status = existing
            .get("status")
            .and_then(Value::as_str)
            .filter(|status| !status.is_empty())
            .unwrap_or("UNAVAILABLE");
        let rows = i64::from(!existing.get("forecast_pct").is_none_or(Value::is_null));
        return Ok(AxisOutcome::new(status, Some(rows)));
    }
    let payload = json!({
        "schema": OPEN_GAP_FORECAST_SCHEMA,
        "status": "UNAVAILABLE_NO_APPROVED_MODEL",
        "as_of": iso_utc(now),
        "authority": "OBSERVE_ONLY",
        "forecast_pct": null,
        "interval_low": null,
        "interval_high": null,
        "prob_gap_up": null,
        "inputs_used": {},
        "excluded_inputs": {},
        "blank_reason": "60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다.",
    });
    write_json(&path, &payload)?;
    Ok(AxisOutcome::new("UNAVAILABLE_NO_APPROVED_MODEL", Some(0)))
}

/// `refresh_linked_ideas` (`build_linked_ideas(registry, series={})`): the registry's `ACTIVE`
/// relations with a primary `https://` evidence URL and a verification date, each with the
/// pair divergence of no price series — the Python job never fed one, so every row carries
/// `common_sessions: 0`, `spread_returns: []`, `zscore: null`.
///
/// # Errors
///
/// The registry cannot be read or is of another schema; the file cannot be written.
pub fn linked_ideas(
    config_dir: &Path,
    state_dir: &Path,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    let registry_path = config_dir.join(LINKED_ASSET_REGISTRY);
    let registry = std::fs::read(&registry_path)
        .map_err(|error| format!("FileNotFoundError: {LINKED_ASSET_REGISTRY}: {error}"))
        .and_then(|bytes| {
            serde_json::from_slice::<Value>(&bytes)
                .map_err(|error| format!("JSONDecodeError: {LINKED_ASSET_REGISTRY}: {error}"))
        })?;
    if registry.get("schema").and_then(Value::as_str) != Some("linked_asset_registry.v1") {
        return Err("ValueError: linked asset registry schema mismatch".to_owned());
    }
    let text = |source: &Map<String, Value>, key: &str| -> String {
        match source.get(key) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string(),
        }
    };
    let mut rows = Vec::new();
    for source in registry
        .get("relations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        if source.get("status").and_then(Value::as_str) != Some("ACTIVE") {
            continue;
        }
        if !text(source, "evidence_url").starts_with("https://")
            || text(source, "verified_at").is_empty()
        {
            continue;
        }
        let mut row = source.clone();
        row.insert("common_sessions".into(), json!(0));
        row.insert("spread_returns".into(), json!([]));
        row.insert("zscore".into(), Value::Null);
        rows.push(Value::Object(row));
    }
    let count = i64::try_from(rows.len()).unwrap_or(i64::MAX);
    let status = if rows.is_empty() { "EMPTY" } else { "OBSERVED" };
    let blank = if rows.is_empty() {
        json!("1차 근거로 활성화된 연계 관계가 없습니다.")
    } else {
        Value::Null
    };
    let payload = json!({
        "schema": LINKED_IDEAS_SCHEMA,
        "status": status,
        "rows": rows,
        "blank_reason": blank,
        "as_of": iso_utc(now),
    });
    write_json(&state_dir.join(LINKED_IDEAS_FILE), &payload)?;
    Ok(AxisOutcome::new(status, Some(count)))
}

/// Runs one axis by name.
async fn run_axis<H: PublicJson, A>(
    ctx: &mut DeskContext<H, A>,
    name: &str,
    now: DateTime<Utc>,
) -> Result<AxisOutcome, String> {
    let state_dir: PathBuf = ctx.state_dir.clone();
    match name {
        "us_market_brief" => super::us_market_brief::us_market_brief(ctx, now).await,
        "kr_market_news" => super::kr_market_news::kr_market_news(ctx, now).await,
        "kr_earnings" => super::kr_earnings::kr_earnings(ctx, now),
        "earnings_events" => super::earnings_events::earnings_events(ctx, now),
        "public_figures" => super::public_figures::public_figures(ctx, now).await,
        "open_gap_forecast" => open_gap_forecast(&state_dir, now),
        "linked_ideas" => {
            if ctx.config_dir.as_os_str().is_empty() {
                return Err("ConfigError: --config-dir not given".to_owned());
            }
            linked_ideas(&ctx.config_dir.clone(), &state_dir, now)
        }
        other => Err(format!("ConfigError: no market-data axis {other:?}")),
    }
}

/// Claims, runs and records every due axis of [`MARKET_DATA_AXES`] (module doc).
///
/// # Errors
///
/// The lease store cannot be opened or written (an axis' own failure is in the receipt).
pub async fn run_market_data<H: PublicJson, A>(
    ctx: &mut DeskContext<H, A>,
) -> Result<MarketDataReceipt, DeskError> {
    let health = SourceHealth::in_state_dir(&ctx.state_dir)?;
    let now = ctx.now();
    let mut receipt = MarketDataReceipt::default();
    for (name, cadence) in MARKET_DATA_AXES {
        let Some(token) = health.claim(name, now)? else {
            continue;
        };
        receipt.attempted.push(name.to_owned());
        let recorded = match run_axis(ctx, name, now).await {
            Ok(outcome) => health.succeed(
                name,
                now,
                cadence,
                token,
                outcome.row_count,
                &outcome.status,
            )?,
            Err(error) => {
                let error: String = error.chars().take(300).collect();
                receipt.failures.push((name.to_owned(), error.clone()));
                health.fail(name, now, &error, token)?
            }
        };
        if !recorded {
            receipt.unrecorded.push(name.to_owned());
        }
    }
    Ok(receipt)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "stock-host-desk-market-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ))
    }

    fn at(text: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(text)
            .expect("an instant")
            .with_timezone(&Utc)
    }

    /// `refresh_open_gap_forecast`: the blank is written once and an existing file is reported
    /// as it is (the Python axis' value on the same instant).
    #[test]
    fn the_open_gap_blank_as_the_python_axis_writes_it() {
        let state = dir("gap");
        let now = at("2026-10-14T00:30:05.250000Z");
        let first = open_gap_forecast(&state, now).expect("written");
        assert_eq!(
            first,
            AxisOutcome::new("UNAVAILABLE_NO_APPROVED_MODEL", Some(0))
        );
        let written = read_json(&state.join(OPEN_GAP_FORECAST_FILE)).expect("file");
        assert_eq!(
            written,
            json!({"schema": "open_gap_forecast.v1", "status": "UNAVAILABLE_NO_APPROVED_MODEL",
                "as_of": "2026-10-14T00:30:05.250000+00:00", "authority": "OBSERVE_ONLY",
                "forecast_pct": null, "interval_low": null, "interval_high": null,
                "prob_gap_up": null, "inputs_used": {}, "excluded_inputs": {},
                "blank_reason": "60개 이상 완료 세션으로 검증된 시가 갭 모델이 없습니다."})
        );
        write_json(
            &state.join(OPEN_GAP_FORECAST_FILE),
            &json!({"schema": "open_gap_forecast.v1", "status": "OK", "forecast_pct": 0.4}),
        )
        .expect("a model's file");
        assert_eq!(
            open_gap_forecast(&state, now).expect("read"),
            AxisOutcome::new("OK", Some(1))
        );
        let _ = std::fs::remove_dir_all(state);
    }

    /// The walk-forward job's snapshot (`open_gap_forecast.py`) — a forecast or a measured
    /// validation failure — is reported with its own status and never replaced by the blank.
    #[test]
    fn the_walk_forward_snapshot_is_reported_and_kept() {
        let state = dir("gap-wf");
        let now = at("2026-10-25T22:45:00Z");
        let path = state.join(OPEN_GAP_FORECAST_FILE);
        let observed = json!({"schema": "open_gap_forecast.v1", "status": "OBSERVED",
            "target_session": "2026-10-26", "forecast_pct": 0.277456, "interval_low": -1.47,
            "interval_high": 2.0, "prob_gap_up": 0.6, "authority": "OBSERVE_ONLY",
            "validation_summary": "2차 명세 C2 · 검증 250세션", "model": {"spec": "C2"}});
        write_json(&path, &observed).expect("the job's file");
        assert_eq!(
            open_gap_forecast(&state, now).expect("read"),
            AxisOutcome::new("OBSERVED", Some(1))
        );
        assert_eq!(read_json(&path).expect("kept"), observed);
        let failed = json!({"schema": "open_gap_forecast.v1",
            "status": "UNAVAILABLE_VALIDATION_FAILED", "forecast_pct": null,
            "validation_summary": "1차 명세 C · 80% 구간 적중 64%", "authority": "OBSERVE_ONLY"});
        write_json(&path, &failed).expect("the job's file");
        assert_eq!(
            open_gap_forecast(&state, now).expect("read"),
            AxisOutcome::new("UNAVAILABLE_VALIDATION_FAILED", Some(0))
        );
        assert_eq!(read_json(&path).expect("kept"), failed);
        let _ = std::fs::remove_dir_all(state);
    }

    /// `build_linked_ideas(registry, series={})`: only an `ACTIVE` relation with an https
    /// evidence URL and a verification date is a row, with the empty pair divergence; none =
    /// `EMPTY` with its reason; another schema refuses.
    #[test]
    fn linked_ideas_as_the_python_builder_makes_them() {
        let (config, state) = (dir("cfg"), dir("state"));
        std::fs::create_dir_all(&config).expect("config");
        let now = at("2026-10-14T00:30:00Z");
        let registry = json!({"schema": "linked_asset_registry.v1", "relations": [
            {"relation_id": "A", "kr_symbol": "005930", "linked_symbol": "NVDA",
             "evidence_url": "https://example.com/a", "verified_at": "2026-10-01", "status": "ACTIVE"},
            {"relation_id": "B", "kr_symbol": "000660", "linked_symbol": "MU",
             "evidence_url": null, "verified_at": null, "status": "DISABLED_NO_PRIMARY_EVIDENCE"},
            {"relation_id": "C", "kr_symbol": "035420", "linked_symbol": "GOOGL",
             "evidence_url": "http://example.com/c", "verified_at": "2026-10-01", "status": "ACTIVE"}]});
        write_json(&config.join(LINKED_ASSET_REGISTRY), &registry).expect("registry");
        assert_eq!(
            linked_ideas(&config, &state, now).expect("built"),
            AxisOutcome::new("OBSERVED", Some(1))
        );
        assert_eq!(
            read_json(&state.join(LINKED_IDEAS_FILE)).expect("file"),
            json!({"schema": "linked_ideas.v1", "status": "OBSERVED", "rows": [
                {"relation_id": "A", "kr_symbol": "005930", "linked_symbol": "NVDA",
                 "evidence_url": "https://example.com/a", "verified_at": "2026-10-01",
                 "status": "ACTIVE", "common_sessions": 0, "spread_returns": [], "zscore": null}],
                "blank_reason": null, "as_of": "2026-10-14T00:30:00+00:00"})
        );
        write_json(
            &config.join(LINKED_ASSET_REGISTRY),
            &json!({"schema": "linked_asset_registry.v1", "relations": []}),
        )
        .expect("empty registry");
        assert_eq!(
            linked_ideas(&config, &state, now).expect("built"),
            AxisOutcome::new("EMPTY", Some(0))
        );
        assert_eq!(
            read_json(&state.join(LINKED_IDEAS_FILE)).expect("file")["blank_reason"],
            "1차 근거로 활성화된 연계 관계가 없습니다."
        );
        write_json(
            &config.join(LINKED_ASSET_REGISTRY),
            &json!({"schema": "other"}),
        )
        .expect("x");
        assert!(linked_ideas(&config, &state, now).is_err());
        let _ = std::fs::remove_dir_all(config);
        let _ = std::fs::remove_dir_all(state);
    }

    /// The path the atlas watches is the file this axis writes (the two constants cannot drift).
    #[test]
    fn the_atlas_path_names_the_written_file() {
        assert_eq!(
            LINKED_IDEAS_REPO_PATH,
            format!("data/state/{LINKED_IDEAS_FILE}")
        );
    }
}
