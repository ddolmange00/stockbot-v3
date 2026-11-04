//! The AI's scenario adjustment recorded beside the scenario's own plan, once, when the review is
//! decided (OVERHAUL-1103 O-28 — the 11-04 measurement found 1–2 verdict sessions and nothing that
//! kept the original arm's TP1: `ai_adjust_counterfactual`, [`super::store::put_counterfactual`]).
//!
//! | `original_plan_json` | from |
//! |---|---|
//! | `entry` · `x` · `stop` | the scenario's `E`, `structure_floor` and `H` (`adjust::AdjustCheck::before`) — the V2 factory's `X` already holds `E − X ≥ 1 D1 ATR` (`X_MIN_ROOM_ATR_PPM`): it is the deployed `X′`, the lot's frozen `entry_structure_lo` |
//! | `legs` | the scenario's frozen ladder legs (`coordinates.ladder_legs`), high to low |
//! | `targets` | the scenario's own target (`[]` for a T4 pullback: no target) |
//! | `atr` | the D1 ATR the facts read (the desk chart's) |
//! | `tp1` · `tp1_source` | `null` · `RUNNER_AT_FIRST_FILL`: the runner draws TP1 for a lot at its first fill from `STRUCTURE.CONFLUENCE` resistance bands (`playbook::tp1::locate`), which the batch does not read — a filled lot's TP1 is its `lot_note` `EXIT` note's `tp1`. The chart's resistance bands and swing high (`chart_resistances`, `chart_swing_high`) are kept as the inputs of a labelled proxy only |
//!
//! `ai_plan_json` = the picks' `E`, `X`, `H` and targets (`AdjustCheck::after`). The lot link
//! ([`link_fills`]) is read from the runner's `ENTRY` notes — `runtime.sqlite` opened read-only —
//! once a run; the outcomes of both plans are computed offline from the lake.

use serde_json::{Value, json};
use stock_domain::sqlite::RUNTIME_SCHEMA_VERSION;

use super::adjust::AdjustCheck;
use super::candidates::Candidate;
use super::facts::MenuItem;
use super::store::{self, CounterfactualRow, EntryFill};
use crate::surface_http::runtime::RuntimeConfig;
use crate::surface_http::runtime::read;

/// `tp1_source` of a decision-time record: the runner's TP1 is drawn at the lot's first fill.
pub const TP1_AT_FIRST_FILL: &str = "RUNNER_AT_FIRST_FILL";

/// The scenario's frozen ladder legs (`coordinates.ladder_legs`, `{raw, scale}`), as prices.
fn legs(scenario: &Value) -> Vec<f64> {
    scenario["coordinates"]["ladder_legs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|leg| {
            let raw = leg["raw"].as_i64()?;
            let scale = i32::try_from(leg["scale"].as_u64().unwrap_or(0)).ok()?;
            Some(raw as f64 / 10f64.powi(scale))
        })
        .collect()
}

/// The row of a decided review (module doc).
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn row(
    review_id: &str,
    cand: &Candidate,
    scenario_id: &str,
    scenario_rev: i64,
    decided_at_us: i64,
    check: &AdjustCheck,
    atr: Option<f64>,
    menu: &[MenuItem],
) -> CounterfactualRow {
    let resistances: Vec<Value> = menu
        .iter()
        .filter(|item| item.kind == "RESISTANCE_BAND")
        .filter_map(|item| item.band)
        .map(|(lo, hi)| json!({"lo": lo, "hi": hi}))
        .collect();
    let swing_high = menu
        .iter()
        .find(|item| item.kind == "SWING_HIGH")
        .map(|item| item.price);
    let before = &check.before;
    let after = &check.after;
    CounterfactualRow {
        review_id: review_id.to_owned(),
        market: cand.market.code().to_owned(),
        session: cand.session.to_string(),
        symbol: cand.symbol.clone(),
        setup: cand.setup.clone(),
        scenario_id: scenario_id.to_owned(),
        scenario_rev,
        candidate_id: cand.scenario["candidate_id"].as_str().map(str::to_owned),
        decided_at_us,
        checker_valid: check.valid,
        changed: json!(check.changed),
        original_plan: json!({
            "entry": before.entry,
            "x": before.invalidation,
            "stop": before.stop,
            "legs": legs(&cand.scenario),
            "targets": before.targets,
            "atr": atr,
            "tp1": Value::Null,
            "tp1_source": TP1_AT_FIRST_FILL,
            "chart_resistances": resistances,
            "chart_swing_high": swing_high,
        }),
        ai_plan: json!({
            "entry": after.entry,
            "x": after.invalidation,
            "stop": after.stop,
            "targets": after.targets,
        }),
    }
}

/// The runner's `ENTRY` notes of `candidates` (`lot_note`, read-only): each candidate's first
/// noted fill.
///
/// # Errors
///
/// The runtime store does not open or the read fails.
pub fn entry_fills(
    runtime: &RuntimeConfig,
    candidates: &[String],
) -> Result<Vec<EntryFill>, String> {
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let dir = runtime
        .state_dirs
        .first()
        .ok_or_else(|| "러너 배포(--runtime-state) 미지정".to_owned())?;
    let (file, conn) = read::open_checked(dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
    let conn = conn.ok_or_else(|| {
        file.reason
            .unwrap_or_else(|| format!("{} 을 열 수 없음", read::RUNTIME_DB))
    })?;
    let mut stmt = conn
        .prepare(
            "SELECT lot_id, json_extract(values_json, '$.avg'), at_ns FROM lot_note \
             WHERE kind = 'ENTRY' AND json_extract(values_json, '$.candidate') = ?1 \
             ORDER BY at_ns LIMIT 1",
        )
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for candidate in candidates {
        let found = stmt
            .query_row([candidate], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other),
            })
            .map_err(|e| e.to_string())?;
        if let Some((lot_id, Some(avg), at_ns)) = found {
            out.push(EntryFill {
                candidate_id: candidate.clone(),
                lot_id,
                fill_price: avg,
                fill_at_us: at_ns / 1_000,
            });
        }
    }
    Ok(out)
}

/// Links the unlinked rows of `conn` decided in the reach before `now_us`
/// (`store::LINK_REACH_US`) to the lots their candidates filled (module doc): the rows linked.
///
/// # Errors
///
/// A read or the write fails.
pub fn link_fills(
    conn: &rusqlite::Connection,
    runtime: &RuntimeConfig,
    now_us: i64,
) -> Result<usize, String> {
    let wanted = store::unlinked_candidates(conn, now_us)?;
    let fills = entry_fills(runtime, &wanted)?;
    store::link_fills(conn, &fills)
}
