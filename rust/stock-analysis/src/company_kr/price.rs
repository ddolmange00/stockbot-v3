//! `market_snapshot`, `technicals` (section `price_bars`) and `derived_metrics` — the KR lake's bars
//! through the US price kernels with a KR venue and calendar (KR map §2.2; lead 6e decisions 1–3 of
//! 2026-10-15 applied to KR) instead of the KIS current-price, daily-chart and minute calls of
//! every analysis (`_daily_stage`, `_load_kis_market_once`, `derived_metrics_loader`,
//! KRP:1125-1876).
//!
//! * **Basis**: the lake D1 view — exchange prices (KIS `MODP=0`) adjusted back by the
//!   corporate-action ledger's splits, consolidations, bonus issues and rights-offering ex-rights
//!   factors (stage-1 `price_basis`), cut at an unexplained break — at most [`MAX_BARS`] sessions as
//!   known at the cutoff ([`BASIS_NOTE`] on the evidence). The Python read KIS 수정주가, which (by
//!   KRX practice) does not fold cash dividends either; the two differ where the ledger has no
//!   factor (the window is cut there).
//! * **Completed bars** / **price** / **technicals** = [`crate::company_us::price`]'s kernels at
//!   [`KR_VENUE`] over [`super::calendar::KrCalendar`]: never LIVE; in a session the latest
//!   completed regular minute of the lake (`bars` · `bars_rest`, never `bars_nxt`) as a REFERENCE,
//!   else the last session's close; between sessions the close (CLOSE). No intraday chart pins (the
//!   minute 1·5·15 m pins and the NXT display file of the Python are retired).
//! * The beta's benchmark is the board's (Python `_benchmark_for_symbol`): the lake's D1 `KOSPI`
//!   lane, or its `KOSDAQ` lane (`python/stockbot_io/universe/benchmarks.v1.json`
//!   `board_benchmarks`, KIS 업종 1001), both read as known at the cutoff like the names' own bars
//!   (G2-T4 LOW 7: not the desk's `state/kosdaq_index_history.json`, which states no receipt); no
//!   board, no beta (a KOSDAQ name is never regressed on KOSPI). A beta left null says why in the
//!   price evidence ([`beta_blank`]: no board, no benchmark bar by the cutoff, too few shared
//!   sessions).
//! * The share block (`listed_shares` + `shares_basis=COMMON_LISTED`, `paid_in_capital_raw`,
//!   `face_value`, `reference_pbr`) = the newest `kr_status` snapshot (`lstn_stcn` · `cpfn` ·
//!   `stck_fcam` · `pbr` of the same KIS `FHKST01010100` answer the Python read, 15ed2af8d)
//!   received by the cutoff, at most [`STATUS_FRESH_DAYS`] old; positive values only.
//! * **Derived metrics**: the drawdown at the price; the preferred spread against the
//!   representative class share's own lake price (the KRX listing history's issuer links — the
//!   share named `<issuer name>우` first, else the lowest code; no KIS call); the market cap
//!   (identity's) and its rank among the same KIS sector code's caps of the value master's
//!   snapshot ([`Peers`], `build_sector_peer_standing`'s order: cap descending, then code).

use std::collections::BTreeMap;

use chrono_tz::Asia::Seoul;
use stock_data::calendar::session::{kr_session_phase, local_minute};

use crate::company_us::price::{
    Completed, DayBar, Quote, SessionCalendar, Venue, complete_in, drawdown, integrity,
    last_minute_in, quote_in, series_in, technicals_in,
};
use crate::py_compat::{PyDict, PyValue, isoformat_utc};
use crate::staging::ReferenceRow;
use crate::time::date_label;

use super::identity::Identified;
use super::{Batch, Evidence, Fail, Request, revision};

/// The KR venue.
pub const KR_VENUE: Venue = Venue {
    market: "KR",
    tz: Seoul,
    timezone: "Asia/Seoul",
    session_raw: "KRX_AS_OF",
    session_completed: "KR_COMPLETED_REGULAR",
    daily_source: crate::company_us::price::DAILY_SOURCE,
};
/// The KOSPI lane of the KR D1 (stage-1 `lake_benchmark`).
pub const KOSPI: &str = "KOSPI";
/// The KOSDAQ composite lane of the KR D1 (`benchmarks.v1.json` `board_benchmarks`).
pub const KOSDAQ: &str = "KOSDAQ";
/// Sessions kept at most (the Python's `_DAILY_TARGET_BARS`).
pub const MAX_BARS: usize = 750;
/// The `price_bars` evidence source.
pub const SOURCE: &str = "lake_bars(d1_capital_adjusted+m1_regular)";
/// The basis note on the evidence.
pub const BASIS_NOTE: &str = "가격 기준: lake 일봉 자본조정(분할·병합·무상·유상 권리락) — 배당 미조정, 원장에 계수 없는 사건에서 창이 잘림(옛 KIS 수정주가 문서와 그 구간 값 다름)";
/// A `kr_status` snapshot older than this many days before the cutoff's day is not used.
pub const STATUS_FRESH_DAYS: i32 = 14;

const NO_DERIVED: &str = "파생 지표 계산에 필요한 완료 일봉 시계열이 없음";

/// The share block of a `kr_status` snapshot.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShareBlock {
    /// `lstn_stcn`.
    pub listed_shares: Option<f64>,
    /// `cpfn` (unit not settled — never shown as an amount).
    pub paid_in_capital_raw: Option<f64>,
    /// `stck_fcam`, KRW.
    pub face_value: Option<f64>,
    /// `pbr`.
    pub reference_pbr: Option<f64>,
    /// The snapshot's receipt day (`Date32`).
    pub day: Option<i32>,
}

/// The newest `kr_status` share block of `request` (module doc); `Err` = why there is none.
pub fn share_block(
    lakes: super::Lakes<'_>,
    request: &Request,
) -> std::result::Result<ShareBlock, String> {
    let day = super::kst_day(request);
    let id = super::lake::instrument_id(lakes.canonical, &request.symbol, request.cutoff_ns)
        .map_err(|_| "KR 심볼 마스터를 읽지 못함".to_string())?
        .ok_or_else(|| {
            format!(
                "KR 심볼 마스터에 {} 시점의 {} 없음",
                request.pit_cutoff, request.symbol
            )
        })?;
    let facts = super::lake::facts(
        lakes.features,
        "kr_status",
        &id,
        request.cutoff_ns,
        day - STATUS_FRESH_DAYS,
        day,
    )
    .map_err(|_| "features kr_status 를 읽지 못함".to_string())?;
    // The newest receipt that states any of the four cells.
    let mut snapshots: BTreeMap<i64, (i32, BTreeMap<String, Option<f64>>)> = BTreeMap::new();
    for fact in facts {
        if matches!(
            fact.field.as_str(),
            "lstn_stcn" | "cpfn" | "stck_fcam" | "pbr"
        ) {
            snapshots
                .entry(fact.ts_ns)
                .or_insert_with(|| (fact.day, BTreeMap::new()))
                .1
                .insert(fact.field, fact.value);
        }
    }
    let Some((_, (snap_day, cells))) = snapshots.into_iter().next_back() else {
        return Err(format!(
            "features kr_status 에 컷오프 전 {STATUS_FRESH_DAYS}일 안 시세 네 칸(lstn_stcn·cpfn·stck_fcam·pbr) 없음"
        ));
    };
    let positive = |name: &str| cells.get(name).copied().flatten().filter(|v| *v > 0.0);
    Ok(ShareBlock {
        listed_shares: positive("lstn_stcn"),
        paid_in_capital_raw: positive("cpfn"),
        face_value: positive("stck_fcam"),
        reference_pbr: positive("pbr"),
        day: Some(snap_day),
    })
}

/// The value master's caps by KIS sector code: the population of the derived rank.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Peers {
    /// The value master snapshot's day (`Date32`).
    pub as_of: Option<i32>,
    /// Code → (sector code, cap KRW) of the snapshot.
    pub members: BTreeMap<String, (Option<String>, Option<f64>)>,
}

/// The rank population of `references` as known at `cutoff_ns` (the value master's newest snapshot
/// on or before the cutoff's Seoul day, each code's newest sector row).
pub fn peers<'a>(references: impl Iterator<Item = &'a ReferenceRow>, cutoff_ns: i64) -> Peers {
    let day = crate::time::session_date(Seoul, cutoff_ns).map_or(i32::MIN, crate::time::date32);
    let known = |r: &ReferenceRow| {
        r.as_of_date <= day && r.available_at_ns.unwrap_or(r.ingested_at_ns) <= cutoff_ns
    };
    let mut value: BTreeMap<String, (i32, u32, Option<f64>)> = BTreeMap::new();
    let mut sector: BTreeMap<String, (i32, u32, Option<String>)> = BTreeMap::new();
    let mut snapshot: Option<i32> = None;
    for row in references {
        if !known(row) {
            continue;
        }
        let code = row.instrument_id.clone();
        match row.source_id.as_str() {
            "kis_value_master" => {
                snapshot = snapshot.max(Some(row.as_of_date));
                let held = value.get(&code);
                if held.is_none_or(|h| (row.as_of_date, row.revision) > (h.0, h.1)) {
                    value.insert(
                        code,
                        (row.as_of_date, row.revision, row.number("market_cap")),
                    );
                }
            }
            "kis_sector_master" => {
                let held = sector.get(&code);
                if held.is_none_or(|h| (row.as_of_date, row.revision) > (h.0, h.1)) {
                    let text = row.text("sector_code").map(str::to_string);
                    sector.insert(code, (row.as_of_date, row.revision, text));
                }
            }
            _ => {}
        }
    }
    let mut out = Peers {
        as_of: snapshot,
        members: BTreeMap::new(),
    };
    for (code, (as_of, _, cap)) in value {
        if Some(as_of) != snapshot {
            continue;
        }
        let sector_code = sector.get(&code).and_then(|s| s.2.clone());
        out.members.insert(
            code,
            (sector_code, cap.filter(|c| c.is_finite() && *c > 0.0)),
        );
    }
    out
}

/// `build_sector_peer_standing`'s rank of `symbol` in its sector code: `Ok((rank, peers, as-of
/// YYYYMMDD))`, `Err` = why there is none.
pub fn rank(
    peers: &Peers,
    symbol: &str,
    sector_code: Option<&str>,
) -> std::result::Result<(i64, i64, String), String> {
    let Some(as_of) = peers.as_of else {
        return Err(
            "밸류 마스터(instrument_reference kis_value_master) 행 없음 — 동종 순위 미산출"
                .to_string(),
        );
    };
    let Some(sector_code) = sector_code.filter(|c| !c.is_empty()) else {
        return Err("업종 마스터에 이 종목이 없어 동종 그룹을 만들 수 없습니다.".to_string());
    };
    if sector_code == "0000" {
        return Err(
            "업종 미부여 종목(마스터 업종코드 없음) — 산업내 순위를 만들지 않습니다.".to_string(),
        );
    }
    let mut members: Vec<(&str, f64)> = peers
        .members
        .iter()
        .filter(|(_, (code, cap))| code.as_deref() == Some(sector_code) && cap.is_some())
        .map(|(c, (_, cap))| (c.as_str(), cap.unwrap_or_default()))
        .collect();
    if !members.iter().any(|(c, _)| *c == symbol) {
        return Err(format!(
            "밸류 마스터에 이 종목의 시가총액이 없습니다(동종 {}종목은 있음) — 순위를 근사하지 않습니다.",
            members.len()
        ));
    }
    // 시총 내림차순, 동률은 코드 오름차순 (the Python's integer 억원 key: the same order on KRW).
    members.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let position = members.iter().position(|(c, _)| *c == symbol).unwrap_or(0);
    Ok((
        position as i64 + 1,
        members.len() as i64,
        date_label(as_of).replace('-', ""),
    ))
}

/// The three sections' outcome and what later sections read.
#[derive(Clone, Debug)]
pub struct PriceSections {
    /// `price_bars` evidence.
    pub price_evidence: Evidence,
    /// `market_snapshot`.
    pub market_snapshot: Option<PyValue>,
    /// `technicals`.
    pub technicals: Option<PyValue>,
    /// `derived_metrics` evidence.
    pub derived_evidence: Evidence,
    /// `derived_metrics`.
    pub derived_metrics: Option<PyValue>,
    /// The `chart_series.v1` texts to store: the completed set, then the raw one.
    pub series: Vec<String>,
    /// The raw set the latest pointer names.
    pub latest: Option<String>,
    /// The completed sessions (`Date32`, ascending) — the investor-flow window and the credit
    /// balance's settlement reference.
    pub sessions: Vec<i32>,
}

fn opt(v: Option<f64>) -> PyValue {
    v.map_or(PyValue::Null, PyValue::Float)
}

fn failed(fail: &Fail) -> PriceSections {
    PriceSections {
        price_evidence: fail.evidence("price_bars", SOURCE),
        market_snapshot: None,
        technicals: None,
        derived_evidence: Evidence::unsupported("derived_metrics", NO_DERIVED),
        derived_metrics: None,
        series: Vec::new(),
        latest: None,
        sessions: Vec::new(),
    }
}

/// The lake's regular-minute reader the sections ask: `minute(lane, day, bounds)` → the latest
/// completed print of the lane's regular session `bounds` of `day` and its instant
/// ([`last_minute_in`] in [`load`]; a test gives its own).
pub type MinuteRead<'a> =
    dyn FnMut(&Request, i32, (i64, i64)) -> crate::error::Result<Option<(f64, i64)>> + 'a;

/// The completed bars and price of one lane at the cutoff.
struct Lane {
    raw_id: String,
    raw_text: String,
    coverage: Option<f64>,
    completed: Completed,
    quote: Option<Quote>,
    minute_failed: bool,
}

fn lane(
    request: &Request,
    calendar: &mut super::calendar::KrCalendar,
    raw: &[DayBar],
    minute: &mut MinuteRead<'_>,
) -> Lane {
    let (gap_count, coverage) = integrity(calendar, raw);
    let (raw_id, raw_text) = series_in(&KR_VENUE, request, KR_VENUE.session_raw, gap_count, raw);
    let completed = complete_in(&KR_VENUE, request, calendar, raw, &raw_id, gap_count);
    let mut minute_failed = false;
    let mut read = |day: i32, bounds: (i64, i64)| match minute(request, day, bounds) {
        Ok(found) => found,
        Err(_) => {
            minute_failed = true;
            None
        }
    };
    let quote = quote_in(
        &KR_VENUE,
        request,
        calendar,
        &completed.bars,
        completed.completed_at_ns,
        &mut read,
    );
    Lane {
        raw_id,
        raw_text,
        coverage,
        completed,
        quote,
        minute_failed,
    }
}

/// The representative class share of a common share (`_preferred_rows`): the share named
/// `<common name>우` first, else the lowest code; its name, the count of the common's class shares
/// and its bars.
#[derive(Clone, Debug)]
pub struct PreferredLane<'a> {
    /// The class share's code.
    pub code: String,
    /// Its name (the code when the reference has none).
    pub name: String,
    /// The common share's class shares.
    pub count: usize,
    /// Its D1 view bars.
    pub bars: &'a [DayBar],
}

/// The representative class share of `request`'s common share in the batch (module doc); `Err` =
/// why there is none.
pub fn preferred_lane<'a>(
    batch: &'a Batch,
    request: &Request,
    common_name: Option<&str>,
) -> std::result::Result<PreferredLane<'a>, String> {
    let links = batch
        .links
        .as_ref()
        .map_err(|why| format!("우선주 괴리: KRX 상장 이력 없음 — {why}"))?;
    let mut codes = links.preferreds_of(&request.symbol);
    if codes.is_empty() {
        return Err("우선주 괴리: 이 종목의 우선주가 KRX 상장 이력에 없음".to_string());
    }
    let name_of = |code: &str| {
        super::identity::resolve(batch.reference_rows(code), code, request.cutoff_ns).name
    };
    let plain = common_name.map(|n| format!("{n}우"));
    codes.sort_by_key(|code| (name_of(code) != plain, code.clone()));
    let target = codes[0].clone();
    let book = batch
        .book
        .as_ref()
        .map_err(|_| "우선주 괴리: lake D1 보기 없음".to_string())?;
    let bars = match book.lanes.get(&target) {
        Some(Ok(bars)) if !bars.is_empty() => bars.as_slice(),
        _ => return Err(format!("우선주 괴리: lake D1 에 {target} 일봉 없음")),
    };
    Ok(PreferredLane {
        name: name_of(&target).unwrap_or_else(|| target.clone()),
        code: target,
        count: codes.len(),
        bars,
    })
}

/// What the three sections read besides the document's own bars ([`sections`]).
#[derive(Clone, Debug)]
pub struct Inputs<'a> {
    /// Bars the chart contract would refuse, left out of the lane.
    pub dropped: Option<usize>,
    /// The batch's calendar (the lane's own days are added here).
    pub calendar: &'a super::calendar::KrCalendar,
    /// The `kr_status` share block, or why there is none.
    pub shares: std::result::Result<ShareBlock, String>,
    /// The board's benchmark closes by session (empty = no board, no beta).
    pub bench: BTreeMap<i32, f64>,
    /// Its label (`KOSPI` · `KOSDAQ`).
    pub bench_label: &'a str,
    /// The identity section (cap, sector code).
    pub identity: &'a Identified,
    /// The rank population.
    pub peers: &'a Peers,
    /// The representative class share, or why there is none.
    pub preferred: std::result::Result<PreferredLane<'a>, String>,
}

/// The price sections of `request` (module doc) from the batch.
pub fn load(
    lakes: super::Lakes<'_>,
    request: &Request,
    batch: &Batch,
    identity: &Identified,
) -> PriceSections {
    let book = match &batch.book {
        Ok(book) if book.cutoff_ns == request.cutoff_ns => book,
        Ok(_) => return failed(&Fail::Broken("DailyBookCutoffMismatch".to_string())),
        Err(fail) => return failed(fail),
    };
    let raw = match book.lanes.get(&request.symbol) {
        Some(Ok(bars)) if !bars.is_empty() => bars,
        Some(Err(why)) => {
            return failed(&Fail::Unavailable(format!(
                "lake D1 보기가 이 종목을 거부함 — {why}"
            )));
        }
        _ => {
            return failed(&Fail::Unavailable(format!(
                "lake D1 에 {} 의 컷오프 이전 일봉이 없음(bars market=KR tf=D1).",
                request.symbol
            )));
        }
    };
    // The board's benchmark (module doc).
    let (bench, bench_label) = match identity.resolved.board.as_deref() {
        Some("KOSPI") => (book.closes(KOSPI), "KOSPI"),
        Some("KOSDAQ") => (book.closes(KOSDAQ), "KOSDAQ"),
        _ => (BTreeMap::new(), ""),
    };
    let inputs = Inputs {
        dropped: book.dropped.get(&request.symbol).copied(),
        calendar: &batch.calendar,
        shares: share_block(lakes, request),
        bench,
        bench_label,
        identity,
        peers: &batch.peers,
        preferred: preferred_lane(batch, request, identity.resolved.name.as_deref()),
    };
    let mut minute = |lane: &Request, day: i32, bounds: (i64, i64)| {
        last_minute_in(lakes.canonical, super::MARKET, lane, day, bounds)
    };
    sections(request, raw, inputs, &mut minute)
}

/// The price sections of `request` from its view bars `raw` (oldest first, not empty), the
/// `inputs` and the lake's minute reader `minute` (module doc) — no I/O of its own.
pub fn sections(
    request: &Request,
    raw: &[DayBar],
    inputs: Inputs<'_>,
    minute: &mut MinuteRead<'_>,
) -> PriceSections {
    let mut calendar = inputs.calendar.with_own(raw.iter().map(|b| b.day));
    let main = lane(request, &mut calendar, raw, minute);
    let Some(quote) = main.quote.clone() else {
        return failed(&Fail::Unavailable(format!(
            "기준 시각의 가격 없음 — 완료 일봉도 lake 분봉도 없음({})",
            main.completed.blank_reason.clone().unwrap_or_default()
        )));
    };
    let completed = &main.completed;
    let local = local_minute(request.cutoff_ns, Seoul);
    let today = super::kst_day(request);
    let trading_today = crate::time::date_of(today).is_some_and(|d| calendar.trading(d));
    let expected = kr_session_phase(local, trading_today).code().to_uppercase();
    let price_text = PyValue::Float(quote.price).py_str();
    let quote_revision = revision(
        "kr_quote_",
        &format!(
            "{}|lake|{}|{price_text}|{}",
            request.symbol, request.pit_cutoff, quote.session
        ),
    );
    let pinned = completed
        .series
        .as_ref()
        .map_or_else(|| main.raw_id.clone(), |(id, _)| id.clone());
    let mut members = vec![main.raw_id.clone()];
    if let Some((id, _)) = &completed.series {
        members.push(id.clone());
    }
    members.push(completed.calendar_revision.clone());
    members.push(completed.basis_revision.clone());
    members.push(quote_revision);
    let mut notes: Vec<String> = vec![BASIS_NOTE.to_string()];
    match &inputs.shares {
        Ok(block) => {
            members.push(revision(
                "kr_status_",
                &format!(
                    "{}|{}|{}|{}|{}|{}",
                    request.symbol,
                    block.day.map(date_label).unwrap_or_default(),
                    opt(block.listed_shares).py_str(),
                    opt(block.paid_in_capital_raw).py_str(),
                    opt(block.face_value).py_str(),
                    opt(block.reference_pbr).py_str()
                ),
            ));
            if let Some(day) = block.day {
                notes.push(format!(
                    "상장주식수·자본금·액면가·PBR = features kr_status {} 수신분",
                    date_label(day)
                ));
            }
        }
        Err(why) => notes.push(format!("상장주식수·자본금·액면가·PBR 없음 — {why}")),
    }
    let manifest = revision("kr_market_", &members.join("|"));
    notes.extend(completed.blank_reason.clone());
    notes.extend(quote.stale.clone());
    if let Some(n) = inputs.dropped {
        notes.push(format!(
            "계약에 맞지 않는 일봉 {n}개 제외(비유한·불가능한 고저)"
        ));
    }
    if main.minute_failed {
        notes.push("lake 분봉을 읽지 못해 일봉 종가로 대체".to_string());
    }
    notes.extend(beta_blank(&inputs, completed));
    let price_evidence = Evidence::usable(
        "price_bars",
        SOURCE,
        manifest,
        members,
        &request.pit_cutoff,
        quote.stale.is_some(),
        main.coverage,
        Some(notes.join(" · ")),
    );
    let block = inputs.shares.clone().unwrap_or_default();
    let mut snap = PyDict::new();
    snap.set("price", quote.price);
    snap.set("price_as_of", request.pit_cutoff.as_str());
    snap.set("bar_revision", pinned.as_str());
    snap.set("foreign_net_buy_krw", PyValue::Null);
    snap.set("institution_net_buy_krw", PyValue::Null);
    snap.set("intraday_bar_revision", PyValue::Null);
    snap.set("intraday_interval", PyValue::Null);
    snap.set("intraday_bar_revisions", PyValue::Dict(PyDict::new()));
    snap.set("listed_shares", opt(block.listed_shares));
    snap.set(
        "shares_basis",
        block
            .listed_shares
            .map_or(PyValue::Null, |_| PyValue::from("COMMON_LISTED")),
    );
    snap.set("paid_in_capital_raw", opt(block.paid_in_capital_raw));
    snap.set("face_value", opt(block.face_value));
    snap.set("reference_pbr", opt(block.reference_pbr));
    snap.set("price_currency", "KRW");
    snap.set("price_session", quote.session);
    snap.set("expected_session", expected);
    snap.set("price_status", quote.status);
    snap.set("price_source", quote.source);
    snap.set(
        "provider_asof",
        isoformat_utc(quote.at_ns.min(request.cutoff_ns)),
    );
    snap.set("regular_close", opt(quote.regular_close));
    snap.set("daily_basis", completed.basis.clone());
    if let Some(bar) = completed.bars.last() {
        snap.set("completed_close", bar.ohlcv.close);
    }
    let technicals = technicals_in(
        &KR_VENUE,
        completed,
        &inputs.bench,
        inputs.bench_label,
        quote.price,
        request,
    );
    let (derived_evidence, derived_metrics) =
        derived(request, &inputs, completed, quote.price, minute);
    let mut stored = Vec::new();
    if let Some((_, text)) = &completed.series {
        stored.push(text.clone());
    }
    stored.push(main.raw_text.clone());
    PriceSections {
        price_evidence,
        market_snapshot: Some(PyValue::Dict(snap)),
        technicals,
        derived_evidence,
        derived_metrics,
        series: stored,
        latest: Some(main.raw_id.clone()),
        sessions: completed.bars.iter().map(|b| b.day).collect(),
    }
}

/// Why the technicals' beta and realized volatility are null, when the benchmark decides it
/// (module doc): no board, no bar of the board's benchmark by the cutoff, or fewer shared completed
/// sessions than the regression needs. `None` = the benchmark is not why.
pub fn beta_blank(inputs: &Inputs<'_>, completed: &Completed) -> Option<String> {
    use stock_data::factor::MARKET_RISK_MIN_OBS;
    if completed.bars.is_empty() {
        return None;
    }
    if inputs.bench_label.is_empty() {
        return Some(
            "베타·실현 변동성 없음 — identity 에 시장 구분(KOSPI·KOSDAQ)이 없어 기준 지수를 정하지 않음"
                .to_string(),
        );
    }
    if inputs.bench.is_empty() {
        return Some(format!(
            "베타·실현 변동성 없음 — 기준 지수 {label} 의 컷오프 이전 일봉이 lake 에 없음(bars \
             market=KR tf=D1 {label})",
            label = inputs.bench_label
        ));
    }
    let shared = completed
        .bars
        .iter()
        .filter(|b| inputs.bench.contains_key(&b.day))
        .count();
    (shared < MARKET_RISK_MIN_OBS + 1).then(|| {
        format!(
            "베타·실현 변동성 없음 — {} 와 겹치는 완료 일봉 {shared}일 < 필요 {}일",
            inputs.bench_label,
            MARKET_RISK_MIN_OBS + 1
        )
    })
}

/// `_preferred_block`: the spread against the representative class share's own lake price.
fn preferred(
    request: &Request,
    inputs: &Inputs<'_>,
    price: f64,
    minute: &mut MinuteRead<'_>,
) -> std::result::Result<PyValue, String> {
    let lane_of = inputs.preferred.as_ref().map_err(String::clone)?;
    let preferred_request = Request::new(&lane_of.code, request.cutoff_ns);
    let mut own = inputs.calendar.with_own(lane_of.bars.iter().map(|b| b.day));
    let other = lane(&preferred_request, &mut own, lane_of.bars, minute);
    let Some(quote) = other.quote else {
        return Err(format!(
            "우선주 괴리: {} 의 기준 시각 가격 없음",
            lane_of.code
        ));
    };
    let mut d = PyDict::new();
    d.set("common_symbol", request.symbol.as_str());
    d.set("common_price", price);
    d.set("preferred_symbol", lane_of.code.as_str());
    d.set("preferred_name", lane_of.name.as_str());
    d.set("preferred_price", quote.price);
    d.set(
        "preferred_price_as_of",
        isoformat_utc(quote.at_ns.min(request.cutoff_ns)),
    );
    d.set("discount_pct", (price - quote.price) / price * 100.0);
    d.set("candidate_count", lane_of.count as i64);
    d.set("source", "lake_bars(d1+m1_regular)+krx_listing_history");
    Ok(PyValue::Dict(d))
}

/// `derived_metrics_loader` (KRP:1810-1876) over the lake (module doc).
fn derived(
    request: &Request,
    inputs: &Inputs<'_>,
    completed: &Completed,
    price: f64,
    minute: &mut MinuteRead<'_>,
) -> (Evidence, Option<PyValue>) {
    let (Some((id, _)), false) = (completed.series.as_ref(), completed.bars.is_empty()) else {
        return (Evidence::unsupported("derived_metrics", NO_DERIVED), None);
    };
    let identity = inputs.identity;
    let mut reasons: Vec<(&str, String)> = Vec::new();
    let preferred = match preferred(request, inputs, price, minute) {
        Ok(block) => Some(block),
        Err(why) => {
            reasons.push(("preferred_spread", why));
            None
        }
    };
    let market_cap = match (&identity.resolved.market_cap, &identity.cap_revision) {
        (Some((cap, _, _)), Some(cap_revision)) => {
            let mut m = PyDict::new();
            m.set("market_cap_krw", *cap);
            m.set("market_cap_revision", cap_revision.as_str());
            m.set(
                "sector",
                identity
                    .resolved
                    .sector
                    .as_deref()
                    .map_or(PyValue::Null, PyValue::from),
            );
            match rank(
                inputs.peers,
                &request.symbol,
                identity.resolved.sector_code.as_deref(),
            ) {
                Ok((rank, count, as_of)) => {
                    m.set("sector_rank", rank);
                    m.set("sector_peer_count", count);
                    m.set("rank_blank_reason", PyValue::Null);
                    m.set("rank_asof", as_of);
                }
                Err(why) => {
                    m.set("sector_rank", PyValue::Null);
                    m.set("sector_peer_count", PyValue::Null);
                    m.set("rank_blank_reason", why);
                    m.set("rank_asof", PyValue::Null);
                }
            }
            Some(PyValue::Dict(m))
        }
        _ => {
            reasons.push((
                "market_cap",
                "시총: instrument_reference 시가총액(krx_openapi_daily·kis_value_master) 없음"
                    .to_string(),
            ));
            None
        }
    };
    let field = |block: &Option<PyValue>, key: &str| {
        block
            .as_ref()
            .and_then(PyValue::as_dict)
            .and_then(|d| d.get(key))
            .map(PyValue::py_str)
            .unwrap_or_default()
    };
    let rev = revision(
        "derived_",
        &format!(
            "{}|{id}|{}|{}|{}|{}|{}",
            request.symbol,
            completed.basis_revision,
            PyValue::Float(price).py_str(),
            field(&preferred, "preferred_symbol"),
            field(&preferred, "preferred_price"),
            field(&market_cap, "market_cap_krw"),
        ),
    );
    let mut d = PyDict::new();
    d.set("as_of", request.pit_cutoff.as_str());
    d.set("source_revision", rev.as_str());
    d.set("bar_revision", id.as_str());
    d.set("drawdown", drawdown(&completed.bars, price));
    d.set(
        "preferred_spread",
        preferred.clone().unwrap_or(PyValue::Null),
    );
    d.set("market_cap", market_cap.clone().unwrap_or(PyValue::Null));
    d.set(
        "blank_reasons",
        PyValue::List(
            reasons
                .iter()
                .map(|(block, why)| {
                    PyValue::List(vec![PyValue::from(*block), PyValue::from(why.as_str())])
                })
                .collect(),
        ),
    );
    let note = reasons
        .iter()
        .map(|(block, why)| format!("{block}: {why}"))
        .collect::<Vec<_>>()
        .join("; ");
    (
        Evidence::usable(
            "derived_metrics",
            "derived_from_pinned_bars",
            rev.clone(),
            vec![rev, id.clone()],
            &request.pit_cutoff,
            false,
            Some(1.0),
            (!note.is_empty()).then_some(note),
        ),
        Some(PyValue::Dict(d)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(
        code: &str,
        source: &str,
        day: i32,
        cap: Option<f64>,
        sector: Option<&str>,
    ) -> ReferenceRow {
        let mut texts = vec![None; stock_lake::analysis_schema::REFERENCE_TEXT_COLUMNS.len()];
        let mut numbers = vec![None; stock_lake::analysis_schema::REFERENCE_NUMBER_COLUMNS.len()];
        if let Some(i) = stock_lake::analysis_schema::REFERENCE_TEXT_COLUMNS
            .iter()
            .position(|c| *c == "sector_code")
        {
            texts[i] = sector.map(str::to_string);
        }
        if let Some(i) = stock_lake::analysis_schema::REFERENCE_NUMBER_COLUMNS
            .iter()
            .position(|c| *c == "market_cap")
        {
            numbers[i] = cap;
        }
        ReferenceRow {
            instrument_id: code.to_string(),
            market: "KR".to_string(),
            as_of_date: day,
            source_id: source.to_string(),
            source_revision: "r".to_string(),
            texts,
            numbers,
            shares_basis: None,
            shares_as_of: None,
            equity_as_of: None,
            fiscal_month: None,
            available_at_ns: Some(0),
            ingested_at_ns: 0,
            quality: "HEALTHY".to_string(),
            revision: 0,
        }
    }

    #[test]
    fn the_rank_is_the_snapshot_cap_order_within_the_sector_code() {
        let day = crate::time::parse_date("2026-10-15").expect("day");
        let rows = [
            reference("000001", "kis_value_master", day, Some(5.0e12), None),
            reference("000002", "kis_value_master", day, Some(9.0e12), None),
            reference("000003", "kis_value_master", day, Some(5.0e12), None),
            reference("000004", "kis_value_master", day - 3, Some(1.0e13), None),
            reference("000001", "kis_sector_master", day, None, Some("0013")),
            reference("000002", "kis_sector_master", day, None, Some("0013")),
            reference("000003", "kis_sector_master", day, None, Some("0013")),
            reference("000004", "kis_sector_master", day, None, Some("0013")),
        ];
        let cutoff = 1_792_200_000_000_000_000; // 2026-10-17 10:20 KST
        let p = peers(rows.iter(), cutoff);
        assert_eq!(p.as_of, Some(day));
        // 000004's cap is of an older snapshot: not in the population.
        assert_eq!(
            rank(&p, "000003", Some("0013")),
            Ok((3, 3, "20261015".to_string()))
        );
        assert_eq!(rank(&p, "000002", Some("0013")).map(|r| r.0), Ok(1));
        assert!(rank(&p, "000004", Some("0013")).is_err());
        assert!(rank(&p, "000001", Some("0000")).is_err());
    }
}
