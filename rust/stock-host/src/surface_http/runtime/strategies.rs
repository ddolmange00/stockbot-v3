//! `ui.strategies.v1` — `GET /api/v1/runtime/strategies?market=KR|US` (`plan/DESK-1101.md` §5-7,
//! `plan/impl/DESK-1101-RUN.md` P2-6, owner 2026-11-01 mock B "목록 + 규칙 요약"): the desk's
//! 자동매매 › 전략 page — every package the runner runs, its rules said in words, and what each holds.
//! Read on request, every source read-only.
//!
//! | what | source |
//! |---|---|
//! | the packages | the runtime's active set read through a read-only connection and verified as the runner verifies it ([`load_active_held_rows`]: every stored artifact recompiled from the source it carries) — the members (the version of each strategy new work uses) and the versions held `NO_NEW` beside them (they manage the lots they own on their own rules) |
//! | name | [`NAMES`] (no other Korean name of a package exists on the server) |
//! | status | `NEW_ENTRY` = a member, `ACTIVE`, whose discovery rule and scenario factory this build runs (the runner's own condition, `scenario::scenario_packages`), and whose entry guard can arm; else `MANAGE_ONLY` with why (a held version, a person's-order package, a `NO_NEW` member) |
//! | the rules | the version's own normalized IR ([`rules`]) — never the toml text or its comments |
//! | the card grades | the deploy's `runner.entry_grades` as the runner reads it ([`bot::entry_grades`]) |
//! | the lots | the market's portfolio answer ([`portfolio::portfolio_reading`], the same call as `ui.runtime_portfolio.v1`) — its `holdings[]` grouped by `strategy` and `package_version`; a strategy's row holds every version's lots, a held version's row its own |
//! | 평가손익 | each lot's `pnl_row` (the account's P&L block row of its symbol — the broker's row at its mark), summed per row at the largest scale; blank with why when a symbol's row cannot be split between rows |
//!
//! Nothing here is a judgement: the sentences restate the IR's values in words, the figures are the
//! portfolio answer's. A rule this build cannot say from code (a guard, timing or policy it does not
//! know) is blank with why, never a guess (AGENTS §3).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Value, json};
use stock_domain::sqlite::RUNTIME_SCHEMA_VERSION;
use stock_domain::sqlite::registry;
use stock_strategy::ir::{NormalizedStrategyIr, RuntimeState};
use stock_strategy::registry::store::{ActiveMember, ActiveSet, load_active_held_rows};

use super::display::parse_decimal;
use super::portfolio::{self, decimal128};
use super::read;
use super::{Answer, NANOS_PER_MICRO, Refused, RuntimeConfig, check_market};
use crate::composition::plan::EntryGrades;
use crate::surface_http::analysis::{InstrumentReads, bot};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;

mod rules;

pub use rules::{RULE_IDS, rules};

/// `ui.strategies.v1`.
pub const STRATEGIES: &str = "ui.strategies.v1";

/// Where the lots are read from (the portfolio answer's).
const LOTS: &str = "ui.runtime_portfolio.v1 holdings";

/// The packages in Korean — the desk's one table of package names (the desk's term table spelled
/// the same words before this answer carried them).
pub const NAMES: [(&str, &str); 14] = [
    ("S03S_SWING_PULLBACK_BUY", "스윙 눌림 매수"),
    ("S04_SWING_BREAKOUT", "스윙 돌파"),
    ("S04_SWING_RETEST", "스윙 리테스트"),
    ("S06_SWING_TREND_FOLLOW", "스윙 추세 추종"),
    ("S07_EVENT_GAP_FILL", "이벤트 갭 메우기"),
    ("S08_EVENT_CONTINUATION", "이벤트 연속"),
    ("S09_VALUE_PULLBACK_BUY", "가치 눌림 매수"),
    ("S10_WYCKOFF_SPRING", "와이코프 스프링"),
    ("S11_INTRADAY_MOMENTUM", "장중 모멘텀"),
    ("S12_STRUCTURE_PULLBACK", "구조 눌림"),
    ("S13_EARLY_UPTREND", "상승 초입"),
    ("S14_ADVERSE_ABSORB", "악재 소화 반등"),
    ("HUMAN_MANUAL", "사람 주문"),
    ("ACC_HIDDEN_GEM", "꿀종목 적립"),
];

/// The Korean name of `strategy_id`, if [`NAMES`] has it.
pub fn name_of(strategy_id: &str) -> Option<&'static str> {
    NAMES
        .iter()
        .find(|(id, _)| *id == strategy_id)
        .map(|(_, name)| *name)
}

// ── the set ──────────────────────────────────────────────────────────────────

/// The active set last verified (members and held versions), by `(state dir, revision, rows)`:
/// a re-verification recompiles every stored package, which a request need not repeat while the
/// pointer and its rows have not moved.
static HELD_SET: Mutex<Option<(String, Arc<ActiveSet>)>> = Mutex::new(None);

/// The runtime's active set with its held versions, read through a read-only connection and
/// verified as `store::load_active` verifies it. `Err` = why there is none to read.
pub(crate) fn held_set(config: &RuntimeConfig, now_ns: i64) -> Result<Arc<ActiveSet>, String> {
    let Some(dir) = config.state_dirs.first() else {
        return Err("러너 배포(--runtime-state) 미지정 — 러너 패키지를 읽을 곳이 없음".into());
    };
    let (file, conn) = read::open_checked(dir, read::RUNTIME_DB, RUNTIME_SCHEMA_VERSION);
    let Some(conn) = conn else {
        return Err(file
            .reason
            .unwrap_or_else(|| format!("{} 을 열 수 없음", read::RUNTIME_DB)));
    };
    let revision = registry::active_revision(&conn).map_err(|error| error.to_string())?;
    let Some(revision) = revision else {
        return Err("러너에 활성화된 패키지 없음(활성 포인터 없음)".into());
    };
    let members = registry::members_of(&conn, revision).map_err(|error| error.to_string())?;
    let held = registry::held_of(&conn, revision).map_err(|error| error.to_string())?;
    let key = format!(
        "{}|{revision}|{}|{}",
        dir.display(),
        members
            .iter()
            .map(|row| format!(
                "{}={}:{}",
                row.strategy_id, row.package_id, row.runtime_state
            ))
            .collect::<Vec<_>>()
            .join(","),
        held.iter()
            .map(|row| format!("{}={}", row.strategy_id, row.package_id))
            .collect::<Vec<_>>()
            .join(",")
    );
    if let Some((kept, set)) = HELD_SET
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        && *kept == key
    {
        return Ok(Arc::clone(set));
    }
    let ctx = crate::packages::context(now_ns).map_err(|error| error.to_string())?;
    let set = load_active_held_rows(
        || Ok(Some(revision)),
        |_| Ok(members),
        |_| Ok(held),
        &|package_id| registry::package_record(&conn, package_id),
        &ctx,
    )
    .map_err(|error| format!("활성 패키지 검증 실패 — {error}"))?
    .ok_or_else(|| "러너에 활성화된 패키지 없음".to_string())?;
    let set = Arc::new(set);
    *HELD_SET.lock().unwrap_or_else(PoisonError::into_inner) = Some((key, Arc::clone(&set)));
    Ok(set)
}

// ── the answer ───────────────────────────────────────────────────────────────

/// The answer for `market` (`KR` · `US`).
pub fn read(
    config: &RuntimeConfig,
    names: &NameIndex,
    market: Option<&str>,
    now_us: i64,
    reads: Option<&InstrumentReads>,
) -> Answer {
    let market = check_market(market)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let set = held_set(config, now_ns);
    let (grades, grades_why) = bot::entry_grades(config);
    let (holdings, files) =
        match portfolio::portfolio_reading(config, names, Some(market), None, now_us, reads) {
            Ok((data, files)) => (
                match data["holdings"].as_array() {
                    Some(rows) => Ok(rows.clone()),
                    None => Err(data["blank_reason"].clone()),
                },
                files,
            ),
            // A portfolio that cannot be read now (the runner's store busy, not deployed) blanks
            // the lots only — the package set and its rules need no portfolio (DESK-1101 11-01).
            Err(Refused::Unavailable(why) | Refused::Invalid(_, why) | Refused::NotFound(why)) => (
                Err(blank::unjudgeable(
                    format!("포트폴리오 답을 읽지 못함 — {why}"),
                    LOTS,
                    "읽기 실패",
                )),
                Vec::new(),
            ),
        };
    let set = set.as_deref().map_err(String::clone);
    Ok((
        answer(
            market,
            set,
            (&grades, grades_why.as_deref()),
            holdings.as_deref().map_err(Value::clone),
        ),
        files,
    ))
}

/// The answer's data over what [`read`] read: the set (or why none), the card grades (and why they
/// are the runner's default), the market's portfolio lots (or why none) — pure, so the tests feed
/// it the deployed packages.
pub fn answer(
    market: &str,
    set: Result<&ActiveSet, String>,
    (grades, grades_why): (&EntryGrades, Option<&str>),
    holdings: Result<&[Value], Value>,
) -> Value {
    let card_grades: Vec<String> = grades.spelled().split('·').map(str::to_owned).collect();
    let set = match set {
        Ok(set) => set,
        Err(why) => {
            let why = blank::unjudgeable(why, read::RUNTIME_DB, "활성 세트 없음");
            return json!({
                "market": market,
                "revision": null,
                "revision_blank_reason": why,
                "set_blank_reason": why,
                "card_grades": card_grades,
                "card_grades_blank_reason": grades_why,
                "strategies": [],
                "held": [],
                "outside": [],
                "lots_blank_reason": null,
            });
        }
    };
    let lots: Vec<Lot> = match &holdings {
        Ok(rows) => rows.iter().filter_map(Lot::of).collect(),
        Err(_) => Vec::new(),
    };
    let lots_why = holdings.as_ref().err().cloned();
    let mut strategies: Vec<Value> = set
        .members
        .iter()
        .map(|(strategy_id, member)| {
            let mine: Vec<&Lot> = lots.iter().filter(|l| l.strategy == *strategy_id).collect();
            row(
                strategy_id,
                member,
                Role::Member,
                &mine,
                &lots,
                grades,
                lots_why.as_ref(),
            )
        })
        .collect();
    // New entry first, then what only manages; the strategy id's order within each.
    strategies.sort_by_key(|s| s["status"] != "NEW_ENTRY");
    let mut held: Vec<(&str, &ActiveMember)> = set
        .held
        .values()
        .map(|member| {
            (
                member
                    .verified
                    .compiled
                    .frozen
                    .ir
                    .identity
                    .strategy_id
                    .as_str(),
                member,
            )
        })
        .collect();
    held.sort_by(|a, b| {
        a.0.cmp(b.0)
            .then_with(|| semver(version_of(b.1)).cmp(&semver(version_of(a.1))))
    });
    let held: Vec<Value> = held
        .into_iter()
        .map(|(strategy_id, member)| {
            let version = version_of(member);
            let mine: Vec<&Lot> = lots
                .iter()
                .filter(|l| l.strategy == strategy_id && l.version == version)
                .collect();
            row(
                strategy_id,
                member,
                Role::Held,
                &mine,
                &lots,
                grades,
                lots_why.as_ref(),
            )
        })
        .collect();
    // A lot whose strategy the set has no member of is not dropped: the runner manages a lot only
    // through a loaded package, so one here is said, not folded into a row.
    let outside: Vec<Value> = lots
        .iter()
        .filter(|l| !set.members.contains_key(&l.strategy))
        .map(|l| {
            let mut json = l.json.clone();
            if let Value::Object(map) = &mut json {
                map.insert("strategy_id".into(), json!(l.strategy));
            }
            json
        })
        .collect();
    let mut data = json!({
        "market": market,
        "revision": set.revision,
        "set_blank_reason": null,
        "card_grades": card_grades,
        "card_grades_blank_reason": grades_why,
        "strategies": strategies,
        "held": held,
        "outside": outside,
        "lots_blank_reason": lots_why,
    });
    blank::intern_reasons(&mut data);
    data
}

fn version_of(member: &ActiveMember) -> &str {
    member.verified.compiled.frozen.ir.identity.version.as_str()
}

/// `MAJOR.MINOR.PATCH` as numbers (a part that is no number counts 0) — the held versions newest first.
fn semver(version: &str) -> (u64, u64, u64) {
    let mut parts = version.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

/// Whether a row is the version new work uses or one held beside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Member,
    Held,
}

impl Role {
    const fn code(self) -> &'static str {
        match self {
            Role::Member => "MEMBER",
            Role::Held => "HELD",
        }
    }
}

/// `(status, its word, why — none for a new-entry row)` of a package in `role`.
fn status(
    ir: &NormalizedStrategyIr,
    member: &ActiveMember,
    role: Role,
) -> (&'static str, &'static str, Option<&'static str>) {
    const MANAGE: &str = "관리만";
    if role == Role::Held {
        return (
            "MANAGE_ONLY",
            MANAGE,
            Some("이 판으로 산 로트만 관리한다 — 새 진입은 지금 판"),
        );
    }
    if rules::human(ir) {
        return (
            "MANAGE_ONLY",
            MANAGE,
            Some("사람이 낸 주문의 로트만 관리한다 — 자동 진입 없음"),
        );
    }
    match member.runtime_state {
        RuntimeState::Active if rules::discovers(ir) => ("NEW_ENTRY", "신규 진입", None),
        RuntimeState::Active => (
            "MANAGE_ONLY",
            MANAGE,
            Some("이 빌드가 이 판의 발견 규칙 · 시나리오 공장을 돌리지 않음"),
        ),
        RuntimeState::NoNew => ("MANAGE_ONLY", MANAGE, Some("배포가 새 진입을 멈춤(NO_NEW)")),
        RuntimeState::Retired => ("MANAGE_ONLY", "퇴역", Some("새 진입 · 관리 없음")),
    }
}

/// One row of the list.
fn row(
    strategy_id: &str,
    member: &ActiveMember,
    role: Role,
    mine: &[&Lot],
    all: &[Lot],
    grades: &EntryGrades,
    lots_why: Option<&Value>,
) -> Value {
    let ir = &member.verified.compiled.frozen.ir;
    let version = version_of(member);
    let (status, status_text, status_note) = status(ir, member, role);
    let name = name_of(strategy_id);
    // A held version enters nothing: its row says no entry way.
    let entry_word = if role == Role::Held {
        Err(blank::not_applicable(
            "새 진입 없음 — 이 판으로 산 로트만 관리",
        ))
    } else {
        rules::entry_word(ir)
    };
    let setups: Vec<Value> = rules::setups(ir)
        .into_iter()
        .map(|(code, timing)| json!({"code": code, "timing": timing}))
        .collect();
    let held_lots = mine.iter().filter(|l| l.held).count();
    let (unrealized, unrealized_why) = match lots_why {
        Some(why) => (Value::Null, Some(why.clone())),
        None => unrealized_of(mine, all),
    };
    let mut out = json!({
        "key": format!("{strategy_id}@{version}"),
        "strategy_id": strategy_id,
        "name": name,
        "version": version,
        "package_id": member.package_id,
        "role": role.code(),
        "status": status,
        "status_text": status_text,
        "entry_word": entry_word.as_ref().ok(),
        "setups": setups,
        "rules": rules(ir, grades, role == Role::Held),
        "lots": held_lots,
        "waiting": mine.len() - held_lots,
        "unrealized": unrealized,
        "holdings": mine.iter().map(|l| l.json.clone()).collect::<Vec<_>>(),
    });
    if let Value::Object(map) = &mut out {
        // Why a row only manages (absent on a new-entry row).
        if let Some(note) = status_note {
            map.insert("status_note".into(), json!(note));
        }
        if name.is_none() {
            map.insert(
                "name_blank_reason".into(),
                blank::not_applicable(format!(
                    "데스크 패키지 이름표에 {strategy_id} 없음 — 코드로 보임"
                )),
            );
        }
        if let Err(why) = entry_word {
            map.insert("entry_word_blank_reason".into(), why);
        }
        if let Some(why) = unrealized_why {
            map.insert("unrealized_blank_reason".into(), why);
        }
    }
    out
}

// ── the lots ─────────────────────────────────────────────────────────────────

/// One holding row of the portfolio answer, as this answer carries it.
#[derive(Clone, Debug)]
struct Lot {
    /// The portfolio row's `position_id`.
    id: String,
    strategy: String,
    version: String,
    symbol_key: String,
    held: bool,
    /// The lot's `pnl_row.unrealized` as `(raw, scale)`, when it carries the symbol's row.
    unrealized: Option<(i128, u8)>,
    /// Why the lot carries no `pnl_row` (the portfolio answer's reason).
    unrealized_why: Option<Value>,
    json: Value,
}

impl Lot {
    /// The row of `holding` (a `ui.runtime_portfolio.v1` `holdings[]` row): its strategy, version,
    /// and the cells the page shows — the quantity and average the portfolio's holdings table shows
    /// (the broker's row when it is this lot's alone — one lot of the symbol, no shares outside the
    /// bot — else the runner's lot), the P&L of its `pnl_row`.
    fn of(holding: &Value) -> Option<Lot> {
        let strategy = holding["strategy"].as_str()?.to_owned();
        let version = holding["package_version"].as_str()?.to_owned();
        let held = holding["held"].as_bool().unwrap_or(false);
        let broker = &holding["broker"];
        let broker_alone = held
            && broker.is_object()
            && broker["lots_of_symbol"].as_i64().unwrap_or(1) <= 1
            && broker["external_qty"].as_i64().unwrap_or(0) <= 0;
        let (qty, avg) = if broker_alone {
            (
                broker["qty"]
                    .as_i64()
                    .map(|q| Value::String(q.to_string()))
                    .unwrap_or_else(|| holding["qty"].clone()),
                if broker["avg_price"].is_string() {
                    broker["avg_price"].clone()
                } else {
                    holding["avg_price"].clone()
                },
            )
        } else {
            (holding["qty"].clone(), holding["avg_price"].clone())
        };
        let pnl = &holding["pnl_row"];
        let unrealized = pnl["unrealized"].as_str().and_then(parse_decimal);
        let unrealized_why = if !held {
            None
        } else if pnl.is_object() {
            pnl.get("unrealized_blank_reason").cloned()
        } else {
            holding.get("pnl_row_blank_reason").cloned()
        };
        let symbol = holding["symbol"].as_str().unwrap_or_default();
        let instrument = holding["instrument_id"].as_str().unwrap_or_default();
        let mut json = json!({
            "position_id": holding["position_id"],
            "instrument_id": instrument,
            "symbol": holding["symbol"],
            "name": holding["name"],
            "version": version,
            "held": held,
            "qty": qty,
            "avg_price": avg,
            "source": if broker_alone { "BROKER" } else { "RUNNER" },
            "unrealized": if held { pnl["unrealized"].clone() } else { Value::Null },
            "unrealized_pct": if held { pnl["unrealized_pct"].clone() } else { Value::Null },
        });
        blank::reason_nulls(&mut json, |key| match key {
            _ if !held => blank::not_applicable("체결 전 — 보유가 아님"),
            "unrealized" | "unrealized_pct" => unrealized_why
                .clone()
                .or_else(|| pnl.get(format!("{key}_blank_reason").as_str()).cloned())
                .unwrap_or_else(|| {
                    blank::unjudgeable(
                        "포트폴리오 답의 이 로트에 손익 행도 사유도 없음",
                        LOTS,
                        "값 없음",
                    )
                }),
            _ => blank::unjudgeable(
                format!("포트폴리오 답의 이 로트에 {key} 값 없음"),
                LOTS,
                "값 없음",
            ),
        });
        Some(Lot {
            id: holding["position_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            strategy,
            version,
            symbol_key: if instrument.is_empty() {
                symbol.to_owned()
            } else {
                instrument.to_owned()
            },
            held,
            unrealized,
            unrealized_why,
            json,
        })
    }
}

/// The P&L sum of `mine` (Σ of the held lots' `pnl_row.unrealized`, at the largest scale), or
/// `null` with why: a symbol of `mine` is also held by a lot outside it (the broker's row is one
/// per symbol, carried on the symbol's first held lot — it cannot be split between rows), or a
/// held lot carries no row while no other lot of its symbol here does. No held lot = `null`, not 0.
fn unrealized_of(mine: &[&Lot], all: &[Lot]) -> (Value, Option<Value>) {
    let held: Vec<&&Lot> = mine.iter().filter(|l| l.held).collect();
    if held.is_empty() {
        return (
            Value::Null,
            Some(blank::not_applicable("보유 로트 없음 — 평가손익 없음")),
        );
    }
    let symbols: BTreeSet<&str> = held.iter().map(|l| l.symbol_key.as_str()).collect();
    let ids: BTreeSet<&str> = mine.iter().map(|l| l.id.as_str()).collect();
    if let Some(shared) = symbols.iter().find(|symbol| {
        all.iter()
            .any(|l| l.held && l.symbol_key == **symbol && !ids.contains(l.id.as_str()))
    }) {
        return (
            Value::Null,
            Some(blank::not_applicable(format!(
                "{shared} 을 다른 전략 · 판의 로트도 들고 있음 — 증권사 잔고는 종목당 한 행이라 전략별로 나누지 않음"
            ))),
        );
    }
    let mut sum: (i128, u8) = (0, 0);
    for symbol in &symbols {
        let lots: Vec<&&&Lot> = held.iter().filter(|l| l.symbol_key == *symbol).collect();
        match lots.iter().find_map(|l| l.unrealized) {
            Some(value) => sum = add(sum, value),
            None => {
                let why = lots
                    .iter()
                    .find_map(|l| l.unrealized_why.clone())
                    .unwrap_or_else(|| {
                        blank::unjudgeable(
                            format!("{symbol} 로트에 손익 행도 사유도 없음"),
                            LOTS,
                            "값 없음",
                        )
                    });
                return (Value::Null, Some(why));
            }
        }
    }
    (Value::String(decimal128(sum.0, sum.1)), None)
}

/// `a + b`, both `(raw, scale)`, at the larger scale.
fn add(a: (i128, u8), b: (i128, u8)) -> (i128, u8) {
    let scale = a.1.max(b.1);
    let at = |(raw, s): (i128, u8)| raw * 10_i128.pow(u32::from(scale - s));
    (at(a) + at(b), scale)
}

#[cfg(test)]
mod tests;
