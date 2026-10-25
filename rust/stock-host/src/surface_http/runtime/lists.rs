//! `ui.lists.v1` — `GET /api/v1/lists?market=KR|US` (`plan/impl/DESK-1018.md` §3.7, contract C9;
//! f1 2026-10-18): the desk's three lists in one read — the owner's interest list on top, then the
//! runner's watch list and today's candidate list, and today's moves between them. Read on
//! request through the §16 read-only opener, one deferred read per database, every Shadow
//! deployment of the market.
//!
//! | block | source |
//! |---|---|
//! | `interest` | the owner's interest list — the desk's own ledger (`data/state/desk_interest.sqlite`, [`interest_list::read`], C10), in the owner's order; `ledger.status` `OK` · `MISSING` (nothing ever added) · `UNREADABLE` (its items `null` with why — never an empty list) |
//! | `watch` · `candidate` · `moves` | none since `runtime.sqlite` generation 29 — the runner keeps no watch or candidate list and no list moves (`runner_candidate_lists` · `runner_candidate_list_events` dropped, FIX-1025 B7): each block `null` with that cause ([`super::LISTS_RETIRED`]), or the opener's reason when the file does not open |
//! | `on` of an interest item | whether a lot holds shares of the symbol (`position_state` not `CLOSED` with a quantity — `position_row`'s held rule): `HELD` — the runner keeps no watch or candidate list to be on since generation 29 |
//! | `latest_alert` | the alert centre's own feed as it last served it ([`super::alert_feed::feed_as_served`] — the kept `ui.alert_feed.v1` answer, else built once): the symbol's group with the newest `last_at` — its kind, tier and instant |
//! | `flags` (KR) | the runner's designation reader ([`crate::composition::runner_inputs::LakeInputs::designation`] over the `LakeInputs` the 종합 tab already holds — `analysis::observed_tags::designations`), fresh from the latest completed KR session as the universe gate reads it ([`crate::composition::universe_gate::completed_session`]); US: not applicable by market |
//! | `quote` | the map sweep's KIS quote (`live_sweep.v1.sqlite`, [`intraday::read_for`]) — price and KIS's change rate against the previous close, judged for today's session and the sweep's staleness by the portfolio panel's own rule ([`portfolio_risk::Live::today`]); a symbol the sweep does not cover says why (the runner's display mark it fell back to is not kept since generation 29) |
//! | `latest_news` | the newest filing the alert centre's rules read for the symbol in its window (KR DART list `title_kept`, US SEC `sec_kept` or adverse — [`super::alert_feed::newest_filings`]); symbol news has no batch source (`gaps`) |
//! | `next_event` | the published `ui.calendar.v1` — the symbol's earliest `EARNINGS` row dated today or later (KR the periodic-report pattern, US the earnings calendar) |
//!
//! Order: interest in the owner's order.
//!
//! Nothing here is a judgement: no score, grade or rank of its own — the alerts are the feed's,
//! the flags the runner's reader's.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{Map, Value, json};
use stock_data::kr_status::{Block, Designation, Notice};
use stock_domain::market::MarketId;

use super::portfolio_risk::{self, Live};
use super::read::{self, Defect};
use super::{
    Answer, LISTS_RETIRED, NANOS_PER_MICRO, Opened, Refused, at_ns, check_market, local_date,
    named, open_all, sql_refused,
};
use crate::composition::runner_inputs::DesignationReading;
use crate::surface_http::atlas::intraday::{self, SweepSnapshot};
use crate::surface_http::blank;
use crate::surface_http::briefing::NameIndex;
use crate::surface_http::envelope::SourceFile;
use crate::surface_http::interest_list::{self, Ledger};
use crate::surface_http::materializer::{Model, Store};

/// `ui.lists.v1`.
pub const LISTS_MODEL: &str = "ui.lists.v1";
/// The lists an interest item can be on, in the order `on` states them.
pub const ON_ORDER: [&str; 3] = ["WATCH", "CANDIDATE", "HELD"];

// ── reasons ─────────────────────────────────────────────────────────────────

/// The registry's words of a junk-filter code a first-filter reason names (`why=JUNK_RUN_NOT_READ`,
/// `rule=JUNK_AUDIT` — owner `junk`); `ALL_RULES_UNJUDGED` is the filter's own (every rule
/// unjudged, no run cause).
pub(crate) fn junk_words(code: &str) -> String {
    if code == "ALL_RULES_UNJUDGED" {
        return "여덟 규칙 모두 판정하지 못함".to_string();
    }
    stock_reasons::Owner::from_id("junk")
        .and_then(|owner| stock_reasons::Reason::parse(owner, code))
        .map_or_else(
            || format!("잡주 거르개 사유 {code} — 사유 사전에 이 사유의 말이 없음"),
            |reason| {
                let ko = reason.ko();
                ko.strip_prefix("잡주 거르개 — ").unwrap_or(ko).to_string()
            },
        )
}

// ── the runner's lists ───────────────────────────────────────────────────────

/// What the deployments' runner stores gave for one market.
#[derive(Debug, Default)]
pub struct Runner {
    /// Venue symbols a lot holds shares of.
    pub held: BTreeSet<String>,
    /// Rows that did not read.
    pub defects: Vec<Defect>,
}

/// Which lists hold `symbol` (`ON_ORDER`): the runner's watch and candidate lists by their venue
/// symbols, `HELD` when a lot holds shares of it.
pub fn on_lists(
    symbol: &str,
    watch: &BTreeSet<String>,
    candidate: &BTreeSet<String>,
    held: &BTreeSet<String>,
) -> Vec<&'static str> {
    ON_ORDER
        .iter()
        .zip([watch, candidate, held])
        .filter(|(_, set)| set.contains(symbol))
        .map(|(code, _)| *code)
        .collect()
}

/// The held symbols of `market` in every deployment `opened` read — one deferred read
/// transaction per `runtime.sqlite`. A deployment whose database did not open is skipped (its
/// reason is the opener's file line).
///
/// # Errors
///
/// [`Refused::Unavailable`] for a read that failed now (a lock, a vanished file).
pub(crate) fn read_runner(opened: &Opened, market: &str) -> Result<Runner, Refused> {
    let mut out = Runner::default();
    for (_, runtime, _) in &opened.deployments {
        let Some(conn) = runtime else { continue };
        let tx = conn.unchecked_transaction().map_err(sql_refused)?;
        let positions = read::position_rows(
            &tx,
            &format!(
                "SELECT {} FROM position_state WHERE json_extract(state_json, '$.phase') IS NOT 'CLOSED' ORDER BY updated_at_ns DESC, position_id",
                read::POSITION_COLUMNS
            ),
            &[],
            &mut out.defects,
        )
        .map_err(sql_refused)?;
        tx.finish().map_err(sql_refused)?;
        for p in positions {
            // `position_row`'s held rule: shares held, not an entry still waiting.
            if p.state.qty().raw() > 0
                && opened.instruments.market(&p.instrument_id) == Some(market)
                && let Some(symbol) = opened.instruments.symbol(&p.instrument_id)
            {
                out.held.insert(symbol.to_string());
            }
        }
    }
    Ok(out)
}

// ── the per-symbol columns ─────────────────────────────────────────────────────

/// One per-symbol column of the rows: each symbol's cell or why it has none, and the reason of a
/// symbol the column holds no entry for.
#[derive(Clone, Debug)]
pub struct Column {
    /// Symbol → its cell, or why it has none.
    pub cells: BTreeMap<String, Result<Value, Value>>,
    /// Why a symbol not in `cells` has none.
    pub otherwise: Value,
}

impl Column {
    /// A column with no cell: every symbol's is blank for `why`.
    pub fn blank(why: Value) -> Column {
        Column {
            cells: BTreeMap::new(),
            otherwise: why,
        }
    }

    /// Puts `symbol`'s cell under `key` in `row` (or `null` and `<key>_blank_reason`).
    pub(crate) fn put(&self, row: &mut Map<String, Value>, key: &str, symbol: Option<&str>) {
        let cell = match symbol {
            None => Err(blank::unjudgeable(
                "종목 기호가 없어 이 칸을 찾지 못함",
                "shadow_config instruments",
                "기호 없음",
            )),
            Some(symbol) => match self.cells.get(symbol) {
                Some(cell) => cell.clone(),
                None => Err(self.otherwise.clone()),
            },
        };
        match cell {
            Ok(value) => {
                row.insert(key.to_string(), value);
            }
            Err(why) => {
                row.insert(key.to_string(), Value::Null);
                row.insert(format!("{key}_blank_reason"), why);
            }
        }
    }
}

/// The five per-symbol columns.
#[derive(Clone, Debug)]
pub struct Columns {
    /// `latest_alert`.
    pub alert: Column,
    /// `flags`.
    pub flags: Column,
    /// `quote`.
    pub quote: Column,
    /// `latest_news`.
    pub news: Column,
    /// `next_event`.
    pub event: Column,
}

impl Columns {
    /// Every column blank for `why` (a test, or a read that gave nothing).
    pub fn blank(why: &Value) -> Columns {
        Columns {
            alert: Column::blank(why.clone()),
            flags: Column::blank(why.clone()),
            quote: Column::blank(why.clone()),
            news: Column::blank(why.clone()),
            event: Column::blank(why.clone()),
        }
    }

    fn put(&self, row: &mut Map<String, Value>, symbol: Option<&str>) {
        self.alert.put(row, "latest_alert", symbol);
        self.flags.put(row, "flags", symbol);
        self.quote.put(row, "quote", symbol);
        self.news.put(row, "latest_news", symbol);
        self.event.put(row, "next_event", symbol);
    }
}

/// `latest_alert` from the alert centre's feed (`ui.alert_feed.v1` data): per symbol the group
/// with the newest `last_at` — `{kind, tier, tier_code, at}`, the feed's own values.
pub fn alert_column(feed: Result<&Value, Value>) -> Column {
    let feed = match feed {
        Ok(feed) => feed,
        Err(why) => return Column::blank(why),
    };
    let mut newest: BTreeMap<String, &Value> = BTreeMap::new();
    for group in feed["groups"].as_array().into_iter().flatten() {
        let (Some(symbol), Some(at)) = (group["symbol"].as_str(), group["last_at"].as_str()) else {
            continue;
        };
        let newer = newest
            .get(symbol)
            .is_none_or(|held| held["last_at"].as_str().is_some_and(|known| known < at));
        if newer {
            newest.insert(symbol.to_string(), group);
        }
    }
    Column {
        cells: newest
            .into_iter()
            .map(|(symbol, group)| {
                (
                    symbol,
                    Ok(json!({
                        "kind": group["kind"],
                        "tier": group["tier"],
                        "tier_code": group["tier_code"],
                        "at": group["last_at"],
                        "muted": group["muted"],
                    })),
                )
            })
            .collect(),
        otherwise: blank::not_applicable(format!(
            "최근 {}일 알림 센터에 이 종목의 알림 없음",
            super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000)
        )),
    }
}

/// A KRX designation category's words (`stock_data::kr_status`).
fn block_words(block: Block) -> &'static str {
    match block {
        Block::Management => "관리종목",
        Block::InvestRisk => "투자위험",
        Block::InvestWarning => "투자경고",
        Block::TradingHalt => "거래정지",
        Block::Liquidation => "정리매매",
    }
}

/// A non-blocking notice's code and words.
fn notice_of(notice: Notice) -> (&'static str, &'static str) {
    match notice {
        Notice::InvestCaution => ("INVEST_CAUTION", "투자주의"),
        Notice::Overheat => ("OVERHEAT", "단기과열"),
    }
}

/// `flags` of KR symbols from the runner's designation readings: a blocking category
/// (`blocks: true`) or a notice (`blocks: false`), each `{code, text, blocks, observed_at}`; an
/// undecidable observation or none is `null` with why — never an empty list that reads as clear.
/// `problem` = the reader's last refresh problem (what was read stays), said beside a missing one.
pub fn flag_column(readings: Vec<(String, DesignationReading)>, problem: Option<String>) -> Column {
    let suffix = problem
        .map(|p| format!(" · 지정 원천 새로 읽기 문제: {p}"))
        .unwrap_or_default();
    let cells = readings
        .into_iter()
        .map(|(symbol, reading)| {
            let cell = match reading {
                DesignationReading::Decided {
                    designation,
                    observed_ns,
                } => {
                    let at = at_ns(observed_ns);
                    let flag = |code: &str, text: &str, blocks: bool| {
                        let mut f = json!({"code": code, "text": text, "blocks": blocks, "observed_at": at});
                        blank::reason_nulls(&mut f, |_| {
                            blank::unjudgeable(
                                "관측 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "features kr_status",
                                "범위 밖",
                            )
                        });
                        f
                    };
                    match designation {
                        Designation::Blocked { blocks, notices } => Ok(Value::Array(
                            blocks
                                .iter()
                                .map(|b| flag(b.code(), block_words(*b), true))
                                .chain(notices.iter().map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                }))
                                .collect(),
                        )),
                        Designation::Clear { notices } => Ok(Value::Array(
                            notices
                                .iter()
                                .map(|n| {
                                    let (code, text) = notice_of(*n);
                                    flag(code, text, false)
                                })
                                .collect(),
                        )),
                        Designation::Unknown {
                            missing,
                            unknown_codes,
                        } => {
                            let mut why = blank::unjudgeable(
                                format!(
                                    "거래소 지정 관측({})에 빈 칸 {} · 표 밖 코드 {} — 지정 여부를 정하지 못함{suffix}",
                                    at.as_deref().unwrap_or("시각 범위 밖"),
                                    missing.join(","),
                                    unknown_codes.join(",")
                                ),
                                "features kr_status",
                                "칸 없음",
                            );
                            if let Value::Object(map) = &mut why {
                                map.insert("detail".into(), json!({"missing": missing, "unknown_codes": unknown_codes}));
                            }
                            Err(why)
                        }
                    }
                }
                DesignationReading::Unknown(detail) => {
                    let mut why = blank::unjudgeable(
                        format!("최근 완료 세션 뒤 이 종목의 거래소 지정 관측이 없음 — 지정 여부를 정하지 못함{suffix}"),
                        "features kr_status",
                        "관측 없음",
                    );
                    if let Value::Object(map) = &mut why {
                        map.insert("detail".into(), json!(detail));
                    }
                    Err(why)
                }
            };
            (symbol, cell)
        })
        .collect();
    Column {
        cells,
        otherwise: blank::unjudgeable(
            "이 종목의 거래소 지정을 읽지 않음",
            "features kr_status",
            "읽지 않음",
        ),
    }
}

/// `quote` of `symbol`: the sweep's KIS quote — `price`, `change_pct` (KIS's rate against the
/// previous close, judged for today's session and the sweep's staleness by [`Live::today`]),
/// `as_of`, `source` — else why not (the runner's display mark it fell back to is not kept since
/// runtime generation 29).
pub fn quote_cell(symbol: &str, market: &str, live: &Live<'_>) -> Result<Value, Value> {
    if let Some(stock) = live.rows.stocks.get(symbol)
        && live.store_blank.is_none()
    {
        let price = stock
            .quote
            .price
            .map(|p| read::decimal(p, i64::from(stock.quote.price_scale)));
        let mut cell = json!({
            "price": price,
            "change_pct": null,
            "as_of": at_ns(stock.received_ns),
            "source": {"code": "KIS_SWEEP", "text": "KIS 종목 시세 스윕(지도 시세 수집)"},
        });
        match live.today(intraday::stock_reading(live.rows, market, symbol), symbol) {
            Ok((pct, _)) => cell["change_pct"] = json!(pct),
            Err(why) => cell["change_pct_blank_reason"] = why,
        }
        blank::reason_nulls(&mut cell, |field| match field {
            "price" => blank::unjudgeable(
                format!("KIS 시세 응답에 {symbol} 의 현재가 칸이 없거나 숫자가 아님"),
                "종목 스윕",
                "칸 없음",
            ),
            _ => blank::unjudgeable(
                "수신 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                "live_sweep",
                "범위 밖",
            ),
        });
        return Ok(cell);
    }
    Err(live.store_blank.clone().unwrap_or_else(|| {
        blank::not_ready(
            format!(
                "시세 스윕에 {symbol} 행이 없음 — 스윕 대상(국장 지도 종목 · 미장 시총 상위 {}) 밖이거나 첫 주기 전",
                intraday::US_TOP_N
            ),
            None,
            None,
            "",
        )
    }))
}

/// `latest_news` from [`super::alert_feed::newest_filings`]: `{kind: DISCLOSURE, at, title, id}`;
/// none in the window, a symbol not read and a list not read each say why.
pub(crate) fn news_column(
    read: Result<BTreeMap<String, Result<Option<super::alert_feed::Filed>, String>>, Value>,
) -> Column {
    let window_days = super::alert_feed::WINDOW_NS / (86_400 * 1_000_000_000);
    let none = blank::not_applicable(format!(
        "최근 {window_days}일 안에 규칙이 읽는 이 종목의 공시 없음 — 종목 뉴스 줄은 이 표가 아직 읽지 않음(gaps)"
    ));
    match read {
        Err(why) => Column::blank(why),
        Ok(by) => Column {
            cells: by
                .into_iter()
                .map(|(symbol, found)| {
                    let cell = match found {
                        Ok(Some(filed)) => {
                            let mut cell = json!({
                                "kind": "DISCLOSURE",
                                "at": at_ns(filed.at_ns),
                                "title": filed.title,
                                "id": filed.id,
                            });
                            blank::reason_nulls(&mut cell, |_| {
                                blank::unjudgeable(
                                    "공시 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                    "공시 목록",
                                    "범위 밖",
                                )
                            });
                            Ok(cell)
                        }
                        Ok(None) => Err(none.clone()),
                        Err(why) => Err(blank::unjudgeable(why, "공시 목록", "읽지 못함")),
                    };
                    (symbol, cell)
                })
                .collect(),
            otherwise: none,
        },
    }
}

/// `next_event` from the published `ui.calendar.v1` data: per symbol of `market` the earliest
/// `EARNINGS` row dated `today` or later — `{date, kind, title, basis, estimated}`.
pub fn event_column(calendar: Result<&Value, Value>, market: &str, today: Option<&str>) -> Column {
    let data = match calendar {
        Ok(data) => data,
        Err(why) => return Column::blank(why),
    };
    let Some(today) = today else {
        return Column::blank(blank::unjudgeable(
            "오늘 날짜를 정하지 못해 다음 일정을 고르지 못함",
            "시장 시간대",
            "값 없음",
        ));
    };
    let mut first: BTreeMap<String, &Value> = BTreeMap::new();
    for row in data["rows"].as_array().into_iter().flatten() {
        let (Some("EARNINGS"), Some(m), Some(code), Some(date)) = (
            row["kind"].as_str(),
            row["market"].as_str(),
            row["code"].as_str(),
            row["date"].as_str(),
        ) else {
            continue;
        };
        if m != market || date < today {
            continue;
        }
        let sooner = first
            .get(code)
            .is_none_or(|held| held["date"].as_str().is_some_and(|known| date < known));
        if sooner {
            first.insert(code.to_string(), row);
        }
    }
    let title = if market == "KR" {
        "정기보고 · 실적 발표 예정일"
    } else {
        "실적 발표 예정일"
    };
    Column {
        cells: first
            .into_iter()
            .map(|(code, row)| {
                let mut cell = json!({
                    "date": row["date"],
                    "kind": "EARNINGS",
                    "title": title,
                    "basis": row["earnings"]["basis"],
                    "estimated": row["earnings"]["estimated"],
                });
                blank::reason_nulls(&mut cell, |field| {
                    blank::not_applicable(format!("달력 행에 실적 일정의 {field} 없음"))
                });
                (code, Ok(cell))
            })
            .collect(),
        otherwise: blank::not_applicable(
            "달력에 이 종목의 다가오는 실적 일정이 없음 — 배당락일은 보유 종목만(보유 일정, gaps)",
        ),
    }
}

// ── assembly ───────────────────────────────────────────────────────────────

/// What the lists do not carry yet, and who owes it.
fn gaps(market: &str) -> Vec<Value> {
    let gap = |field: &str, code: &str, reason: &str| json!({"field": field, "code": code, "reason": reason});
    let mut out = vec![
        gap(
            "latest_news",
            "SYMBOL_NEWS_BATCH",
            "종목 뉴스 줄 — 종목별 뉴스는 종목 분석 문서에만 있어 목록 전체를 한 번에 읽는 원천이 없음(최근 공시만 실음)",
        ),
        gap(
            "next_event",
            "EX_DIVIDEND_HELD_ONLY",
            "다음 일정의 배당락일 — 달력이 배당락을 싣지 않고 보유 종목만 보유 일정에서 읽음(실적 일정만 실음)",
        ),
    ];
    if market == "US" {
        out.push(gap(
            "flags",
            "US_DESIGNATION_SOURCE",
            "미장 거래 정지 · 지정 표지 — KRX 종목 지정은 국장 제도이고 미장의 거래 정지 원천은 아직 없음",
        ));
    }
    out
}

/// Which of the bot's lists (and held lots) hold a symbol (`on[]`).
type OnLists<'a> = &'a dyn Fn(&str) -> Vec<&'static str>;

/// The interest block over `ledger` (the owner's order), each item's `on` and columns.
fn interest_json(
    ledger: &Ledger,
    market: &str,
    names: &NameIndex,
    on: Option<OnLists<'_>>,
    on_why: &Value,
    columns: &Columns,
    defects: &mut Vec<Defect>,
) -> Value {
    let (status, reason) = match ledger {
        Ledger::Missing => (
            "MISSING",
            Some("아직 넣은 관심 종목 없음 — 기록 파일은 첫 넣기 때 생김".to_string()),
        ),
        Ledger::Read { .. } => ("OK", None),
        Ledger::Unreadable(why) => ("UNREADABLE", Some(why.clone())),
    };
    let items = match ledger {
        Ledger::Missing => json!([]),
        Ledger::Unreadable(_) => Value::Null,
        Ledger::Read {
            active,
            defects: skipped,
        } => {
            for d in skipped {
                defects.push(Defect {
                    table: "interest_rows",
                    key: d.seq.to_string(),
                    reason: format!("{} — 관심 목록은 읽은 줄로 정함", d.reason),
                });
            }
            Value::Array(
                active
                    .iter()
                    .filter(|e| e.market == market)
                    .map(|e| {
                        let (name, name_reason) =
                            named(names, Some(market), Some(e.symbol.as_str()));
                        let mut row = json!({
                            "symbol": e.symbol,
                            "name": name,
                            "rank": e.rank,
                            "note": e.note,
                            "added_at": e.added_at_ns.and_then(at_ns),
                            "changed_at": at_ns(e.changed_at_ns),
                            "on": on.map_or(Value::Null, |on| json!(on(&e.symbol))),
                            "row_defects": e.row_defects,
                        });
                        let added_unread = e.added_at_ns.is_none();
                        blank::reason_nulls(&mut row, |key| match key {
                            "name" => blank::unjudgeable(
                                name_reason.clone().unwrap_or_else(|| {
                                    "종목명 사전에서 이름을 찾지 못함".to_string()
                                }),
                                "종목명 사전",
                                "이름 없음",
                            ),
                            "note" => blank::not_applicable("메모 없음"),
                            "on" => on_why.clone(),
                            "added_at" if added_unread => blank::unjudgeable(
                                "넣은 줄(ADD)을 읽지 못함 — 읽은 고치기 줄로 목록에 둠",
                                "interest_rows",
                                "줄 결함",
                            ),
                            _ => blank::unjudgeable(
                                "기록 시각(ns)이 RFC 3339 로 쓸 수 있는 범위 밖",
                                "at_ns",
                                "범위 밖",
                            ),
                        });
                        if let Value::Object(map) = &mut row {
                            columns.put(map, Some(&e.symbol));
                        }
                        row
                    })
                    .collect(),
            )
        }
    };
    let mut block = json!({
        "ledger": {"status": status, "blank_reason": reason},
        "items": items,
    });
    if let (Some(why), Value::Object(map)) = (&reason, &mut block)
        && items_null(map)
    {
        map.insert(
            "items_blank_reason".into(),
            blank::error(
                format!("관심 목록 기록을 읽지 못함 — {why}"),
                interest_list::DB_FILE,
                why,
                None,
            ),
        );
    }
    block
}

fn items_null(map: &Map<String, Value>) -> bool {
    map.get("items").is_some_and(Value::is_null)
}

/// `ui.lists.v1`'s data from what was read (module doc): `runner_blank` = why the runner's
/// records are not read (`NOT_READY` — the held list unknown); the watch and candidate blocks and
/// the moves are `null` with [`LISTS_RETIRED`] (or `runner_blank`).
pub fn assemble(
    market: &str,
    runner: Runner,
    runner_blank: Option<String>,
    ledger: &Ledger,
    names: &NameIndex,
    columns: &Columns,
    sources: Vec<Value>,
) -> Value {
    let mut defects = runner.defects;
    let none = BTreeSet::new();
    let held = runner.held;
    let on = |symbol: &str| on_lists(symbol, &none, &none, &held);
    let on_ref: OnLists<'_> = &on;
    let not_ready = runner_blank
        .as_ref()
        .map(|why| blank::not_ready(why.clone(), None, None, ""));
    let on_why = not_ready
        .clone()
        .unwrap_or_else(|| blank::not_applicable("값 없음"));
    let interest = interest_json(
        ledger,
        market,
        names,
        if not_ready.is_some() {
            None
        } else {
            Some(on_ref)
        },
        &on_why,
        columns,
        &mut defects,
    );
    // No list the runner keeps since generation 29 (module doc): the blocks say why.
    let lists_why = runner_blank
        .clone()
        .unwrap_or_else(|| LISTS_RETIRED.to_string());
    let list_block = || json!({"items": null, "count": null, "blank_reason": lists_why});
    let mut data = Map::new();
    data.insert("market".into(), json!(market));
    data.insert("as_of".into(), Value::Null);
    data.insert("interest".into(), interest);
    data.insert("watch".into(), list_block());
    data.insert("candidate".into(), list_block());
    data.insert("moves".into(), Value::Null);
    data.insert(
        "moves_blank_reason".into(),
        blank::not_ready(lists_why.clone(), None, None, ""),
    );
    data.insert("order".into(), json!("관심 = 정민님 순서"));
    data.insert("sources".into(), Value::Array(sources));
    data.insert("gaps".into(), Value::Array(gaps(market)));
    data.insert(
        "row_defects".into(),
        Value::Array(
            defects
                .iter()
                .map(|d| json!({"table": d.table, "key": d.key, "reason": d.reason}))
                .collect(),
        ),
    );
    let mut data = Value::Object(data);
    blank::reason_nulls(&mut data, |key| match key {
        "as_of" => blank::not_ready(lists_why.clone(), None, None, ""),
        _ => blank::not_applicable("값 없음"),
    });
    data
}

/// One `sources` line.
pub(crate) fn source_line(name: &str, status: &str, reason: Option<String>) -> Value {
    json!({"name": name, "status": status, "blank_reason": reason})
}

/// The `text` of a `blank::*` reason (or the sentence itself).
fn text_of(why: &Value) -> Option<String> {
    why.as_str()
        .or_else(|| why["text"].as_str())
        .map(str::to_string)
}

/// The quote column of `symbols` (module doc): one sweep read and one session judgement per
/// request, the portfolio panel's own; a symbol the sweep does not cover says why. The setups
/// screen reads its rows' prices through this too (`setup_screen`, FIX-1021 B4).
pub(crate) fn quotes(
    store: &Store,
    market: &str,
    symbols: &BTreeSet<String>,
    now_ns: i64,
    files: &mut Vec<SourceFile>,
    sources: &mut Vec<Value>,
) -> Column {
    let config = store.runtime_config();
    let id = if market == "US" {
        MarketId::Us
    } else {
        MarketId::Kr
    };
    let sweep = match config.state_dirs.first() {
        Some(dir) => intraday::read_for(dir, id, now_ns),
        None => SweepSnapshot {
            blank: Some(
                "배포 설정에 러너 상태 폴더(state_dirs)가 없음 — 스윕 저장소를 찾지 못함".into(),
            ),
            ..SweepSnapshot::default()
        },
    };
    files.extend(sweep.file.clone());
    let day = crate::surface_http::outlook::shadow(config)
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(id)
                .ok_or_else(|| format!("배포 설정(--shadow-config)에 {market} 거래소 달력 없음"))
        })
        .and_then(|calendar| portfolio_risk::sessions_at(calendar.as_ref(), id, now_ns))
        .map(|(day, _)| day);
    let (session_doc, _) = crate::surface_http::market_session::read(config, now_ns);
    let session_state = session_doc["markets"]
        .as_array()
        .and_then(|markets| markets.iter().find(|m| m["market"] == market))
        .and_then(|m| m["state"].as_str())
        .map(str::to_string);
    let (status, why) = intraday::status(&sweep, market, session_state.as_deref(), now_ns);
    sources.push(source_line("live_sweep", status, why));
    let live = Live {
        rows: sweep.rows(market),
        store_blank: portfolio_risk::store_blank(&sweep),
        day,
        in_session: intraday::in_session(session_state.as_deref()),
        cycle_ns: intraday::cycle_ns(market),
        market: id,
        now_ns,
    };
    Column {
        cells: symbols
            .iter()
            .map(|symbol| (symbol.clone(), quote_cell(symbol, market, &live)))
            .collect(),
        otherwise: blank::unjudgeable("이 종목의 시세를 읽지 않음", "live_sweep", "읽지 않음"),
    }
}

/// The flags column of `symbols` in `market` (module doc).
fn flags(
    root: &Path,
    store: &Store,
    market: &str,
    symbols: &BTreeSet<String>,
    now_ns: i64,
    sources: &mut Vec<Value>,
) -> Column {
    if market == "US" {
        sources.push(source_line(
            "kr_status",
            "NOT_APPLICABLE",
            Some("미장 — KRX 종목 지정은 국장 제도".into()),
        ));
        return Column::blank(blank::not_applicable(
            "미장 종목 — KRX 종목 지정(관리종목 · 투자경고 · 투자위험 · 거래정지 · 정리매매)은 국장 제도이고 미장의 거래 정지 원천은 아직 없음(gaps)",
        ));
    }
    let session = crate::surface_http::outlook::shadow(store.runtime_config())
        .and_then(|(shadow, _)| {
            shadow
                .market_calendar(MarketId::Kr)
                .ok_or_else(|| "배포 설정(--shadow-config)에 KR 거래소 달력 없음".to_string())
        })
        .and_then(|calendar| {
            crate::composition::universe_gate::completed_session(calendar.as_ref(), now_ns)
                .ok_or_else(|| "거래소 달력에 완료된 KR 세션 없음".to_string())
        });
    let fresh_from = match session {
        Ok(day) => day,
        Err(why) => {
            sources.push(source_line("kr_status", "NOT_READY", Some(why.clone())));
            return Column::blank(blank::unjudgeable(
                format!("지정 관측의 기준 세션을 정하지 못함 — {why}"),
                "거래소 달력",
                "값 없음",
            ));
        }
    };
    let tickers: Vec<String> = symbols.iter().cloned().collect();
    let (readings, problem) = crate::surface_http::analysis::observed_tags::designations(
        root, &tickers, now_ns, fresh_from,
    );
    sources.push(match &problem {
        None => source_line("kr_status", "OK", None),
        Some(p) => source_line("kr_status", "PARTIAL", Some(p.clone())),
    });
    flag_column(readings, problem)
}

/// The published calendar's data, or why it does not read.
fn calendar_data(store: &Store) -> Result<Value, Value> {
    let published = store.model(Model::Calendar);
    let envelope: Value = serde_json::from_slice(&published.body).map_err(|e| {
        blank::error(
            format!("게시된 달력을 다시 읽지 못함 — {e}"),
            "ui.calendar.v1",
            &e.to_string(),
            None,
        )
    })?;
    match envelope.get("data") {
        Some(data) if data.is_object() => Ok(data.clone()),
        _ => Err(blank::not_ready(
            "달력이 아직 게시되지 않음 — 첫 달력 빌드 뒤",
            None,
            None,
            "",
        )),
    }
}

/// `ui.lists.v1` of `market` at `now_us` (module doc).
pub fn read(store: &Store, market: Option<&str>, now_us: i64) -> Answer {
    let market = check_market(market)?;
    let names = store.names();
    let config = store.runtime_config();
    let root = store.instrument().root();
    let now_ns = now_us.saturating_mul(NANOS_PER_MICRO);
    let opened = open_all(config);
    let mut files = opened.files.clone();
    let mut sources = Vec::new();
    let runner = read_runner(&opened, market)?;
    let runner_blank = if !config.configured() {
        Some("러너 상태 폴더가 지정되지 않음 — stock-surface serve --runtime-state".to_string())
    } else {
        super::not_ready(&opened.files)
    };
    sources.push(match (&runner_blank, opened.instruments.configured()) {
        (Some(why), _) => source_line("runtime_records", "NOT_READY", Some(why.clone())),
        (None, false) => source_line(
            "runtime_records",
            "PARTIAL",
            Some("배포 설정(--shadow-config)이 없어 목록 행의 종목 기호를 정할 수 없음".into()),
        ),
        (None, true) => source_line("runtime_records", "OK", None),
    });
    let ledger = interest_list::read(root);
    files.push(SourceFile {
        name: "desk_interest",
        path: interest_list::DB_FILE.to_string(),
        mtime: None,
        status: match &ledger {
            Ledger::Read { .. } => crate::legacy_import::SourceStatus::Ok,
            Ledger::Missing => crate::legacy_import::SourceStatus::Missing,
            Ledger::Unreadable(_) => crate::legacy_import::SourceStatus::Unreadable,
        },
        blank_reason: match &ledger {
            Ledger::Unreadable(why) => Some(why.clone()),
            _ => None,
        },
    });
    let symbols: BTreeSet<String> = ledger.symbols(market).into_iter().collect();

    // The alert centre's feed as it last served it (`alert_feed::feed_as_served`), else built once.
    let feed = super::alert_feed::feed_as_served(store, market, now_us);
    let alert = match &feed {
        Ok((data, _)) => {
            sources.push(source_line("alert_feed", "OK", None));
            alert_column(Ok(data))
        }
        Err(refused) => {
            let why = match refused {
                Refused::Invalid(_, m) | Refused::NotFound(m) | Refused::Unavailable(m) => {
                    m.clone()
                }
            };
            sources.push(source_line("alert_feed", "UNREADABLE", Some(why.clone())));
            alert_column(Err(blank::error(
                format!("알림 센터를 읽지 못함 — {why}"),
                super::alert_feed::ALERT_FEED,
                &why,
                None,
            )))
        }
    };
    let flags = flags(root, store, market, &symbols, now_ns, &mut sources);
    let quote = quotes(store, market, &symbols, now_ns, &mut files, &mut sources);
    let news = news_column(super::alert_feed::newest_filings(
        root,
        market,
        &symbols,
        now_ns.saturating_sub(super::alert_feed::WINDOW_NS),
        now_ns,
    ));
    sources.push(match &news.otherwise {
        why if why["code"] == "NOT_APPLICABLE" => source_line("filings", "OK", None),
        why => source_line("filings", "NOT_READY", text_of(why)),
    });
    let today = local_date(market, now_ns);
    let calendar = calendar_data(store);
    sources.push(match &calendar {
        Ok(_) => source_line("calendar", "OK", None),
        Err(why) => source_line("calendar", "NOT_READY", text_of(why)),
    });
    let event = event_column(
        calendar.as_ref().map_err(Clone::clone),
        market,
        today.as_deref(),
    );
    let columns = Columns {
        alert,
        flags,
        quote,
        news,
        event,
    };
    let data = assemble(
        market,
        runner,
        runner_blank,
        &ledger,
        &names,
        &columns,
        sources,
    );
    Ok((data, files))
}

#[cfg(test)]
mod tests {
    use super::*;
    use stock_domain::sqlite::{self, LeasePolicy, WriterId};

    /// 2026-10-16T01:00:00Z — 10:00 KST on a Friday.
    const NOW_NS: i64 = 1_792_112_400_000_000_000;
    const HOUR_NS: i64 = 3_600_000_000_000;

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "host-lists-{tag}-{}-{}",
            std::process::id(),
            NOW_NS
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn shadow_config(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("shadow_config.json");
        let doc = json!({
            "schema": "shadow_config.v1",
            "instruments": [
                {"instrument_id": "KR:005930", "venue_symbol": {"market": "KR", "symbol": "005930"}},
                {"instrument_id": "KR:000660", "venue_symbol": {"market": "KR", "symbol": "000660"}},
                {"instrument_id": "US:MSFT", "venue_symbol": {"market": "US", "symbol": "MSFT"}},
            ],
        });
        std::fs::write(&path, serde_json::to_vec(&doc).unwrap()).unwrap();
        path
    }

    /// A current-generation `runtime.sqlite` in `dir` (the runtime's own bootstrap), empty.
    fn runtime_db(dir: &Path) {
        let path = dir.join(read::RUNTIME_DB);
        sqlite::open_with_wal_at(
            &path,
            WriterId::StockRuntime,
            sqlite::RUNTIME_DDL,
            sqlite::RUNTIME_SCHEMA_VERSION,
            sqlite::durability_for(WriterId::StockRuntime),
            NOW_NS - HOUR_NS,
            LeasePolicy::DEFAULT,
        )
        .and_then(|mut db| db.release_lease())
        .unwrap();
    }

    fn config(dir: &Path) -> super::super::RuntimeConfig {
        super::super::RuntimeConfig {
            state_dirs: vec![dir.to_path_buf()],
            shadow_configs: vec![shadow_config(dir)],
        }
    }

    fn assembled(dir: &Path, ledger: &Ledger) -> Value {
        let opened = open_all(&config(dir));
        let names = NameIndex::default();
        let runner = read_runner(&opened, "KR").unwrap();
        let blank_why = super::super::not_ready(&opened.files);
        let columns = Columns::blank(&blank::not_ready("시험 — 칸 원천 없음", None, None, ""));
        assemble(
            "KR",
            runner,
            blank_why,
            ledger,
            &names,
            &columns,
            Vec::new(),
        )
    }

    /// Runtime generation 29 keeps no watch or candidate list and no moves: each block `null`
    /// with that cause, never an empty list; no `null` without its reason.
    #[test]
    fn the_runner_keeps_no_lists_since_generation_29() {
        let dir = scratch("lists");
        runtime_db(&dir);
        let data = assembled(&dir, &Ledger::Missing);
        assert_eq!(data["market"], "KR");
        for block in ["watch", "candidate"] {
            assert!(data[block]["items"].is_null(), "{block}");
            assert_eq!(data[block]["blank_reason"], LISTS_RETIRED, "{block}");
        }
        assert!(data["moves"].is_null());
        assert_eq!(data["moves_blank_reason"]["text"], LISTS_RETIRED);
        assert!(data["row_defects"].as_array().unwrap().is_empty());
        assert!(
            blank::reasonless_nulls(&data).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&data)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An older `runtime.sqlite` (generation 27, no list tables) is no list — `NOT_READY` with the
    /// opener's reason, never an empty list.
    #[test]
    fn an_old_runtime_db_is_not_ready_not_empty() {
        let dir = scratch("old");
        let conn = rusqlite::Connection::open(dir.join(read::RUNTIME_DB)).unwrap();
        conn.pragma_update(None, "user_version", 27).unwrap();
        drop(conn);
        let data = assembled(&dir, &Ledger::Missing);
        assert!(data["watch"]["items"].is_null());
        assert!(data["candidate"]["items"].is_null());
        assert!(
            data["watch"]["blank_reason"]
                .as_str()
                .unwrap()
                .contains("세대 27")
        );
        assert!(data["moves"].is_null());
        assert_eq!(data["moves_blank_reason"]["code"], "NOT_READY");
        assert!(blank::reasonless_nulls(&data).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The interest ledger's three states: none (nothing ever added — an empty list), read (the
    /// owner's order, each item's `on`), unreadable (`null` with why — never an empty list).
    #[test]
    fn the_interest_ledger_states_are_said() {
        let dir = scratch("interest");
        runtime_db(&dir);
        let missing = assembled(&dir, &Ledger::Missing);
        assert_eq!(missing["interest"]["ledger"]["status"], "MISSING");
        assert_eq!(missing["interest"]["items"], json!([]));
        for (symbol, at) in [("035720", 1), ("005930", 2)] {
            interest_list::record(
                &dir,
                &interest_list::Command::Add {
                    market: "KR".into(),
                    symbol: symbol.into(),
                    note: None,
                },
                "operator",
                NOW_NS - 10 * HOUR_NS + at,
            )
            .unwrap();
        }
        let read = assembled(&dir, &interest_list::read(&dir));
        assert_eq!(read["interest"]["ledger"]["status"], "OK");
        let items = read["interest"]["items"].as_array().unwrap();
        assert_eq!(items[0]["symbol"], "035720");
        assert_eq!(items[0]["on"], json!([]));
        assert_eq!(items[1]["symbol"], "005930");
        // No list to be on since generation 29, and no lot holds it.
        assert_eq!(items[1]["on"], json!([]));
        assert!(
            blank::reasonless_nulls(&read).is_empty(),
            "{:?}",
            blank::reasonless_nulls(&read)
        );
        let broken = assembled(
            &dir,
            &Ledger::Unreadable("시험 — 데이터베이스가 아님".into()),
        );
        assert_eq!(broken["interest"]["ledger"]["status"], "UNREADABLE");
        assert!(broken["interest"]["items"].is_null());
        assert_eq!(broken["interest"]["items_blank_reason"]["code"], "ERROR");
        assert!(blank::reasonless_nulls(&broken).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `on`: the runner's lists by venue symbol, then a held lot, in that order.
    #[test]
    fn on_states_the_lists_and_a_held_lot_in_order() {
        let set = |s: &[&str]| {
            s.iter()
                .map(|x| (*x).to_string())
                .collect::<BTreeSet<String>>()
        };
        let (watch, candidate, held) = (
            set(&["005930"]),
            set(&["000660"]),
            set(&["005930", "035720"]),
        );
        assert_eq!(
            on_lists("005930", &watch, &candidate, &held),
            ["WATCH", "HELD"]
        );
        assert_eq!(on_lists("000660", &watch, &candidate, &held), ["CANDIDATE"]);
        assert_eq!(on_lists("035720", &watch, &candidate, &held), ["HELD"]);
        assert!(on_lists("373220", &watch, &candidate, &held).is_empty());
    }

    /// The alert column keeps each symbol's newest group, the feed's own values.
    #[test]
    fn the_latest_alert_is_the_newest_group_of_the_symbol() {
        let feed = json!({"groups": [
            {"symbol": "005930", "kind": "FILING", "tier": 4, "tier_code": "INTEREST", "last_at": "2026-10-16T00:10:00.000000Z", "muted": false},
            {"symbol": "005930", "kind": "CANDIDATE_ARMED", "tier": 3, "tier_code": "CANDIDATE", "last_at": "2026-10-16T00:40:00.000000Z", "muted": false},
        ]});
        let column = alert_column(Ok(&feed));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["kind"], "CANDIDATE_ARMED");
        assert_eq!(cell["tier"], 3);
        assert_eq!(column.otherwise["code"], "NOT_APPLICABLE");
    }

    /// The next event is the symbol's earliest earnings row dated today or later.
    #[test]
    fn the_next_event_is_the_earliest_earnings_row_from_today() {
        let calendar = json!({"rows": [
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-10", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-30", "earnings": {"basis": "pattern", "estimated": true}},
            {"kind": "EARNINGS", "market": "KR", "code": "005930", "date": "2026-10-20", "earnings": {"basis": "deadline", "estimated": false}},
            {"kind": "MACRO", "market": "KR", "code": "BOK", "date": "2026-10-17"},
        ]});
        let column = event_column(Ok(&calendar), "KR", Some("2026-10-16"));
        let cell = column.cells["005930"].as_ref().unwrap();
        assert_eq!(cell["date"], "2026-10-20");
        assert_eq!(cell["basis"], "deadline");
        assert!(!column.cells.contains_key("BOK"));
    }
}
