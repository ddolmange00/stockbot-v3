//! `ui.runtime_holding_events.v1` — the events scheduled for what the Rust Shadow runner holds
//! (`GET /api/v1/runtime/holding-events?market=KR|US`, read on request, `source.kind = RUNTIME`).
//!
//! The holdings are the market's Shadow account's `open_positions` rows, read through the same
//! read-only adapter as `ui.runtime_account.v1` ([`super::open_all`]: `SQLITE_OPEN_READ_ONLY`,
//! `query_only`, the generation checked, one deferred read transaction — no write lock, no
//! checkpoint, WAL readers do not block the writer). They count only while the runner serves:
//! its `runtime_heartbeat` must be fresh ([`super::display::HEARTBEAT_STALE_AFTER_NS`]) and its
//! phase not `STOPPED`. Otherwise the holdings are `null` with the reason
//! (`RUNTIME_NOT_SERVING`, `RUNTIME_UNREADABLE`, `NO_ACCOUNT`, `NOT_CONFIGURED`) — a stopped
//! runner's last book is not presented as today's, and an unread book is never "nothing held".
//!
//! The join with the collected event sources is
//! [`crate::legacy_import::desk_projection::holdings`]. Each market reads its own account only.

use std::path::Path;

use rusqlite::{Connection, ErrorCode};
use serde_json::{Map, Value, json};

use super::display::HEARTBEAT_STALE_AFTER_NS;
use super::read::{self, InstrumentMap};
use super::review::{Home, home};
use super::{
    Answer, NANOS_PER_MICRO, Refused, at_ns, check_market, local_date, named, open_all, sql_refused,
};
use crate::legacy_import::SourceStatus;
use crate::legacy_import::desk_projection::files::{FileCache, JsonRead};
use crate::legacy_import::desk_projection::holdings::{
    self, Book, Holding, KR_EARNINGS_FILENAME, KR_HOLDING_STATUS_FILENAME, Sources,
};
use crate::legacy_import::py::rfc3339_micros;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;

/// `ui.runtime_holding_events.v1`.
pub const RUNTIME_HOLDING_EVENTS: &str = "ui.runtime_holding_events.v1";
/// Repository-relative directory of the event caches.
pub const STATE_REL: &str = "data/state";

/// `holdings_source.status` vocabulary.
pub const SERVING: &str = "SERVING";
/// The runner's heartbeat is missing, stale or `STOPPED`.
pub const RUNTIME_NOT_SERVING: &str = "RUNTIME_NOT_SERVING";
/// `runtime.sqlite` is missing, damaged or another generation.
pub const RUNTIME_UNREADABLE: &str = "RUNTIME_UNREADABLE";
/// No deployment has an account of this market.
pub const NO_ACCOUNT: &str = "NO_ACCOUNT";
/// `stock-surface serve` was given no `--runtime-state`.
pub const NOT_CONFIGURED: &str = "NOT_CONFIGURED";

/// What the read of the runner established.
struct BookRead {
    book: Book,
    account_id: Option<String>,
    heartbeat: Value,
    defects: Vec<read::Defect>,
}

impl BookRead {
    fn unread(code: &'static str, reason: String) -> BookRead {
        BookRead {
            book: Book::Unread(code, reason),
            account_id: None,
            heartbeat: Value::Null,
            defects: Vec::new(),
        }
    }
}

/// A store that cannot be read at all (not a transient lock).
fn unreadable(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
    )
}

/// The open lots of `account_id`, grouped by instrument in book order (the oldest lot first).
fn holdings_of(
    conn: &Connection,
    account_id: &str,
    market: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
    defects: &mut Vec<read::Defect>,
) -> rusqlite::Result<Vec<Holding>> {
    let mut stmt = conn.prepare(
        "SELECT position_id, market, instrument_id, management_owner_strategy, opened_at_ns \
         FROM open_positions WHERE account_id = ?1 ORDER BY opened_at_ns, position_id",
    )?;
    let rows = stmt.query_map([account_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let mut out: Vec<Holding> = Vec::new();
    for row in rows {
        let (position_id, lot_market, instrument_id, strategy, opened_at_ns) = row?;
        if lot_market != market {
            // The account is the market's; a lot that says otherwise is not attributed here.
            defects.push(read::Defect {
                table: "open_positions",
                key: position_id,
                reason: format!(
                    "계좌 시장 {market} 과 다른 시장 {lot_market} 의 보유 — 귀속하지 않음"
                ),
            });
            continue;
        }
        if let Some(known) = out.iter_mut().find(|h| h.instrument_id == instrument_id) {
            known.position_ids.push(position_id);
            if !known.strategies.contains(&strategy) {
                known.strategies.push(strategy);
            }
            continue;
        }
        let mapped = instruments.symbol(&instrument_id).filter(|_| {
            // The deployment must name the same market for the instrument.
            instruments.market(&instrument_id) == Some(market)
        });
        let (name, reason) = named(names, Some(market), mapped);
        out.push(Holding {
            instrument_id,
            symbol: mapped.map(str::to_string),
            name,
            blank_reason: reason,
            position_ids: vec![position_id],
            opened_at: at_ns(opened_at_ns),
            strategies: vec![strategy],
        });
    }
    Ok(out)
}

/// The runner's book of `home`, when its runtime serves at `now_ns`.
fn read_home(
    home: &Home<'_>,
    market: &str,
    instruments: &InstrumentMap,
    names: &NameIndex,
    now_ns: i64,
) -> Result<BookRead, Refused> {
    let account_id = home.account.account_id.clone();
    let attempt =
        || -> rusqlite::Result<(Option<read::Heartbeat>, Vec<Holding>, Vec<read::Defect>)> {
            let tx = home.runtime.unchecked_transaction()?;
            let heartbeat = read::heartbeat(&tx)?;
            let mut defects = Vec::new();
            let holdings = holdings_of(&tx, &account_id, market, instruments, names, &mut defects)?;
            tx.finish()?;
            Ok((heartbeat, holdings, defects))
        };
    let (heartbeat, holdings, defects) = match attempt() {
        Ok(read) => read,
        Err(error) if unreadable(&error) => {
            return Ok(BookRead::unread(
                RUNTIME_UNREADABLE,
                format!("{} 를 읽을 수 없음 — {error}", read::RUNTIME_DB),
            ));
        }
        Err(error) => return Err(sql_refused(error)),
    };
    let beat = heartbeat.as_ref().map_or(Value::Null, |h| {
        json!({
            "phase": h.phase,
            "execution_mode": h.execution_mode,
            "sent_at": at_ns(h.sent_at_ns),
            "age_sec": now_ns.saturating_sub(h.sent_at_ns).div_euclid(1_000_000_000),
        })
    });
    let not_serving = match &heartbeat {
        None => {
            Some("runtime_heartbeat 행 없음 — Shadow 러너가 이 폴더에서 기동된 적 없음".to_string())
        }
        Some(h) if now_ns.saturating_sub(h.sent_at_ns) > HEARTBEAT_STALE_AFTER_NS => Some(format!(
            "러너 heartbeat 가 {} 이후 멈춤(기준 {}초) — 러너 미가동, 마지막 장부를 오늘의 보유로 쓰지 않음",
            at_ns(h.sent_at_ns).unwrap_or_else(|| "시각 미상".into()),
            HEARTBEAT_STALE_AFTER_NS / 1_000_000_000
        )),
        Some(h) if h.phase == "STOPPED" => {
            Some("러너가 STOPPED 단계를 게시함 — 러너 미가동".to_string())
        }
        Some(_) => None,
    };
    let book = match not_serving {
        Some(reason) => Book::Unread(RUNTIME_NOT_SERVING, reason),
        None => Book::Held(holdings),
    };
    Ok(BookRead {
        book,
        account_id: Some(account_id),
        heartbeat: beat,
        defects,
    })
}

/// One event cache under `<root>/data/state` and its `source.files` entry.
fn cache(
    cache: &mut FileCache,
    root: &Path,
    name: &'static str,
    file: &str,
) -> (JsonRead, SourceFile) {
    let (meta, read) = cache.read(&root.join(STATE_REL).join(file));
    let (status, reason) = match read.as_ref() {
        JsonRead::Missing => (
            SourceStatus::Missing,
            Some("파일 없음 — 수집 전".to_string()),
        ),
        JsonRead::Broken(reason) => (SourceStatus::Unreadable, Some(reason.clone())),
        JsonRead::Loaded(_) => (SourceStatus::Ok, None),
    };
    let entry = SourceFile {
        name,
        path: format!("{STATE_REL}/{file}"),
        mtime: meta.and_then(|m| m.modified_us).and_then(rfc3339_micros),
        status,
        blank_reason: reason,
    };
    (read.as_ref().clone(), entry)
}

/// `ui.runtime_holding_events.v1` for `market`; `root` is the repository the collector writes
/// `data/state` under.
pub fn holding_events(
    config: &super::RuntimeConfig,
    names: &NameIndex,
    root: &Path,
    market: Option<&str>,
    now_us: i64,
) -> Answer {
    let market = check_market(market)?;
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let mut files: Vec<SourceFile> = Vec::new();
    let found = if config.configured() {
        let opened = open_all(config);
        files.extend(opened.files.iter().cloned());
        match home(&opened, market)? {
            Ok(found) => read_home(&found, market, &opened.instruments, names, now_ns)?,
            Err(reason) => {
                let damaged = opened
                    .files
                    .iter()
                    .any(|f| f.name == "runtime_db" && f.status != SourceStatus::Ok);
                BookRead::unread(
                    if damaged {
                        RUNTIME_UNREADABLE
                    } else {
                        NO_ACCOUNT
                    },
                    reason,
                )
            }
        }
    } else {
        BookRead::unread(
            NOT_CONFIGURED,
            "러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string(),
        )
    };
    let mut caches = FileCache::default();
    let (earnings, earnings_file) = cache(
        &mut caches,
        root,
        "kr_earnings_calendar",
        KR_EARNINGS_FILENAME,
    );
    let (status, status_file) = cache(
        &mut caches,
        root,
        "kr_holding_status",
        KR_HOLDING_STATUS_FILENAME,
    );
    if market == "KR" {
        files.push(earnings_file);
        files.push(status_file);
    }
    let today = local_date(market, now_ns).unwrap_or_default();
    let projected = holdings::project(
        market,
        &found.book,
        &Sources {
            earnings: &earnings,
            status: &status,
        },
        &today,
    );
    let (code, reason) = match &found.book {
        Book::Held(_) => (SERVING, None),
        Book::Unread(code, reason) => (*code, Some(reason.clone())),
    };
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert(
        "holdings_source".into(),
        json!({
            "kind": "RUST_RUNTIME",
            "table": "runtime.sqlite open_positions",
            "status": code,
            "blank_reason": reason,
            "account_id": found.account_id,
            "heartbeat": found.heartbeat,
        }),
    );
    if let Value::Object(projected) = projected {
        data.extend(projected);
    }
    data.insert(
        "row_defects".into(),
        super::review::defects_json(&found.defects),
    );
    Ok((Value::Object(data), files))
}
