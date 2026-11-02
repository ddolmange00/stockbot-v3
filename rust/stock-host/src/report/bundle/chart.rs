//! The bundle's chart facts (`plan/impl/COMPANY-REPORT.md` §1 `market`, decision a): the desk's
//! own pattern block (`surface_http::desk_pattern::desk_patterns`) computed on the lake's bars —
//! the setups judged on the last completed D1 bar, the CONFLUENCE bands, the scenarios each active
//! package's playbook would draw. It is called directly, never through the symbol plan's
//! runner-first switch, so whether the runner holds the instrument never reaches the bundle;
//! [`pattern_facts`] keeps only the pattern's own fields.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use serde_json::{Map, Value, json};
use stock_domain::market::MarketId;

use super::cause;
use crate::surface_http::analysis::{self, InstrumentReads};
use crate::surface_http::runtime::RuntimeConfig;
use crate::surface_http::runtime::read as runtime_db;
use crate::surface_http::{desk_pattern, outlook, scenario};
use stock_analysis::report::contract::Cause;
use stock_domain::sqlite::RUNTIME_SCHEMA_VERSION;

/// Scenario fields the bundle keeps (pattern facts only — no runner status); `cause` = why a pair
/// drew no scenario (`NO_V2_PACKAGE_FOR_PAIR`, the factory's refusal, …).
pub const SCENARIO_FIELDS: [&str; 9] = [
    "setup",
    "timing",
    "playbook",
    "entry",
    "hard_stop",
    "invalidation",
    "target",
    "variant",
    "cause",
];

/// The instrument reads a process holds, one per repository root ([`shared_reads`]).
type SharedReads = Vec<(PathBuf, Arc<InstrumentReads>)>;

/// The process's instrument reads of `root`: one month index a process, so the bundles of one AI
/// run and the report worker's requests decode a month once. 11-02: each bundle made its own index
/// — a cold one, which judged the newest month alone and started a warmer of every month per bundle.
fn shared_reads(root: &std::path::Path) -> Arc<InstrumentReads> {
    static SHARED: OnceLock<Mutex<SharedReads>> = OnceLock::new();
    let mut held = SHARED
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    if let Some((_, reads)) = held.iter().find(|(at, _)| at == root) {
        return Arc::clone(reads);
    }
    let reads = Arc::new(InstrumentReads::new(root));
    held.push((root.to_path_buf(), Arc::clone(&reads)));
    reads
}

/// The desk pattern of `market:symbol` as of `now_ns`, or why none.
pub fn desk_pattern(
    root: &std::path::Path,
    config: &RuntimeConfig,
    market: MarketId,
    symbol: &str,
    now_ns: i64,
) -> Result<Value, Cause> {
    let inst = analysis::instrument(Some(market.code()), Some(symbol))
        .map_err(|_| cause("DESK_PATTERN_SYMBOL", "종목 표기가 맞지 않음"))?;
    let (set, _) = scenario::active_set(config, now_ns)
        .map_err(|why| cause("DESK_PATTERN_PACKAGES_UNREADABLE", why))?;
    let packages = scenario::scenario_packages(&set);
    let (shadow, _) =
        outlook::shadow(config).map_err(|why| cause("DESK_PATTERN_CALENDAR_UNREADABLE", why))?;
    let calendar = shadow.market_calendar(market).ok_or_else(|| {
        cause(
            "DESK_PATTERN_CALENDAR_UNREADABLE",
            "배포 설정에 이 시장의 거래일 달력이 없음",
        )
    })?;
    let reads = shared_reads(root);
    let scan = analysis::chart::setups::last_bar_scan(&reads, &inst, now_ns);
    let levels: Result<Option<stock_strategy::runner_facts::RunnerConfluenceDoc>, String> =
        match config.state_dirs.first() {
            None => Err("러너 배포(--runtime-state) 미지정".to_owned()),
            Some(dir) => {
                let (file, conn) =
                    runtime_db::open_checked(dir, runtime_db::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
                match conn {
                    None => Err(file
                        .reason
                        .unwrap_or_else(|| format!("{} 을 열 수 없음", runtime_db::RUNTIME_DB))),
                    Some(conn) => runtime_db::runner_confluence(&conn, symbol)
                        .map_err(|error| error.to_string())
                        .and_then(|read| read),
                }
            }
        };
    // The weeks the V2 factory's weekly stop rule reads (FIX-1025 H1), as the plan reads them.
    let weeks = outlook::weeks_on_basis(&shadow, config, &set, market, symbol, now_ns);
    // The last completed D1 bar only (point in time): no live or minute price is newer here.
    let block = desk_pattern::desk_patterns(
        scan.as_ref(),
        |_| Vec::new(),
        market,
        symbol,
        &packages,
        levels.as_ref().map(Option::as_ref).map_err(String::as_str),
        calendar.as_ref(),
        &weeks,
        now_ns,
    );
    Ok(pattern_facts(&block))
}

/// The block's pattern facts: its rule, as-of, the judged close, the nearest setup, the absent
/// setups, the levels' summary and the scenarios' [`SCENARIO_FIELDS`].
pub fn pattern_facts(block: &Value) -> Value {
    let pick = |key: &str| block.get(key).cloned().unwrap_or(Value::Null);
    let scenarios: Vec<Value> = block
        .get("scenarios")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .map(|item| {
                    let kept: Map<String, Value> = SCENARIO_FIELDS
                        .iter()
                        .filter_map(|k| item.get(*k).map(|v| ((*k).to_owned(), v.clone())))
                        .collect();
                    Value::Object(kept)
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "rule": pick("rule"),
        "as_of": pick("as_of"),
        "last_price": pick("last_price"),
        "nearest_setup": pick("nearest_setup"),
        "absent_setups": pick("absent_setups"),
        "levels": pick("levels"),
        "causes": pick("causes"),
        "scenarios": scenarios,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_pattern_fields_are_kept() {
        let block = json!({
            "rule": "r", "status": "READY", "as_of": "2026-10-13",
            "scenarios": [{"setup": "A2", "timing": "T2", "entry": 100.0, "status": "FIRED",
                           "fired": true, "bucket": "ready", "package": "S04@1.5.1"}],
        });
        let kept = pattern_facts(&block);
        assert_eq!(kept["scenarios"][0]["setup"], "A2");
        assert!(kept["scenarios"][0].get("status").is_none());
        assert!(kept["scenarios"][0].get("package").is_none());
        assert!(kept.get("status").is_none());
    }
}
