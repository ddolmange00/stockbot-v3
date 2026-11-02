//! A candidate's playbook score supply assembled in the layer (FEAT-SCORE-READINGS, lead
//! 2026-10-15): every reading the host's runner (`facts_with`: `score_readings`, `view_readings`,
//! `no_news_window`, `book_and_flow`) and planner (`plan::score_supply`) produced, in their order,
//! each a value or the cause it has none, from what the supply's [`Sources`] hold and the subject's
//! anchors (`E` = `anchors.entry_e`, `H` = `anchors.h`, `E` without one) — with the regime bucket,
//! the known states, the record rows and the evidence the card's link records.
//!
//! The score family reads `Subject::score` as before; at the switch the host fills it from
//! [`score_supply`] (its `card_of`) and records the evidence from the same supply, and its own
//! producers go (de's unit). What stays the host's: the card's `NOT_PB_BRK` stand-in for
//! `book_pivot_sell_depth` on another playbook's card (`PlaybookCard::of` — the card's playbook,
//! which the supply does not know).
//!
//! # Order (the host's)
//!
//! D1 volume (3) → geometry (5) → breadth → sector heat (3) → RS (2) → the sector index's record
//! rows (5) → KR flows (9) → the index overrides (in place: `rs_3m_vs_sector_pp`,
//! `sector_rs_strength`, `sector_return_today_pct` when today's is read) → intraday (3) or
//! `NO_SESSION_TODAY` → `rvol_tod` → `sector_leader_rank` → trend D1/W1, tiers, SMA50 slope, 52-week
//! nearness, catalyst → `no_news_window` → book and flow (11) → the draft's: entry pivot distance,
//! pullback holds, breakout volume, pivot sell depth, the room, the zone at `E`.
//!
//! # Inputs not handed
//!
//! What the host always had and the supply lacks reads as the layer's cause, never a value: no
//! calendar is `CALENDAR_NOT_SUPPLIED` on the sector context (and the calendar-placed readings
//! their own `NO_SESSION_TODAY` / `CALENDAR_UNKNOWN`), no ranking lists the lists' `NO_SOURCE`, no
//! book and flow `BOOK_UNREADABLE` / `FLOW_UNREADABLE` (not supplied), no KR flows their
//! not-read states, no `E` `NO_ENTRY` on the draft's rows.

use chrono::NaiveDate;
use stock_data::bar::{Bar, to_f64};
use stock_data::calendar::{local_datetime, market_tz};
use stock_data::indicators::wilder_atr;
use stock_data::resample::session_interval;
use stock_domain::arrow_schema::Timeframe;
use stock_strategy::playbook::score::{
    BREADTH_ABOVE_SMA50_PCT, BREAKOUT_VOLUME_MULTIPLE, CATALYST_TODAY, ENTRY_PIVOT_DISTANCE_PCT,
    HIGH52W_NEARNESS, INTRADAY_CHANGE_PCT, INTRADAY_RANK, NO_NEWS_WINDOW,
    PULLBACK_HOLDS_BREAKOUT_LOW, RECORD_ROWS, RS_3M_VS_SECTOR_PP, RVOL_TOD, RegimeBucket,
    SECTOR_LEADER_RANK, SECTOR_RETURN_TODAY_PCT, SECTOR_RS_STRENGTH, SMA200_EXTENSION_PCT,
    TREND_SMA50_SLOPE_PCT, VWAP_POSITION_SIGMA,
};

use stock_strategy::playbook::story::{self, StoryReadings};

use crate::anchors::{ScoreInputs, Subject};
use crate::disclosure_readings::{
    catalyst, catalyst_reading, decision_day, no_news_window_reading,
};
use crate::kr_flow;
use crate::score_geometry::{
    BREAKOUT_CONTEXT, breakout_volume_multiple, entry_pivot_distance_pct, geometry_readings,
    high52w_nearness, pullback_holds_breakout_low, sma50_slope, sma200_extension,
};
use crate::score_inputs::{
    BREADTH_FACT, Missing, REGIME_FACT, Reading, SESSION_ACTIVITY_FACT, TIERS_FACT,
    book_flow_readings, breadth_reading, confluence_zones, d1_volume_readings, draft_bands,
    intraday_readings, pivot_sell_depth, regime_bucket, resistance_above, rs_readings, rvol_tod,
    sector_heat_readings, sector_leader_rank, sector_return, structure_readings,
};
use crate::sector_context::{
    SectorContext, SectorInputs, intraday_readings as index_readings, last_return_pct,
    sector_context, sector_pick, sector_stamps, sector_today_reading, today_bounds, today_phase,
};
use crate::sources::{
    BookFlow, InvestorFlow, KrFlows, MarginBalances, RankState, RankUnknown, RankView, RsInputs,
    SectorIndexBook, SectorIndexState, Sources,
};

/// PB-BRK's sell depth over its pivot: a record row the draft states (the host's
/// `plan::PIVOT_SELL_DEPTH`).
pub const PIVOT_SELL_DEPTH: &str = "book_pivot_sell_depth";

/// `STRUCTURE.CONFLUENCE` (the host's runner reads it for the structure rows and the bands).
const CONFLUENCE_FACT: &str = "STRUCTURE.CONFLUENCE";

/// A candidate's playbook score supply (module doc): the host's `plan::ScoreSupply`, each cause
/// kept whole.
#[derive(Clone, Debug, PartialEq)]
pub struct ScoreSupply {
    /// What the card is scored on: the regime bucket, the readings' values, the known states.
    pub inputs: ScoreInputs,
    /// Every stated reading, value or cause, in the host's order.
    pub stated: Vec<(&'static str, Reading)>,
    /// The regime bucket as the view read it, or why there is none (the link's
    /// `score_regime_*` evidence).
    pub regime: Result<&'static str, (&'static str, i64)>,
    /// The closed-session span `no_news_window` read.
    pub news_window: Option<(NaiveDate, NaiveDate)>,
    /// The index the market RS was read against.
    pub rs_benchmark: Option<String>,
    /// Which band `zone_hold_at_e` read (`in_band` · `side_band`).
    pub hold_basis: Option<&'static str>,
    /// The sector context's recorded-only stamps.
    pub sector_stamps: Vec<(String, i128, u8)>,
    /// Every record row (`RECORD_ROWS`, in order) with its scale: its stated reading, or
    /// `NO_PRODUCER`.
    pub records: Vec<(&'static str, u8, Reading)>,
}

impl ScoreSupply {
    /// `(id, cause)` of every reading stated as missing.
    pub fn causes(&self) -> impl Iterator<Item = (&'static str, &Missing)> {
        self.stated
            .iter()
            .filter_map(|(id, reading)| reading.as_ref().err().map(|why| (*id, why)))
    }
}

fn not_supplied(code: &'static str, what: &str) -> Missing {
    Missing {
        code,
        value: 1,
        detail: format!("{what} not supplied to the layer"),
    }
}

/// The instrument's completed `timeframe` bars the supply holds, ending at or before `now_ns`.
fn lane(sources: &Sources, subject: &Subject, timeframe: Timeframe, now_ns: i64) -> Vec<Bar> {
    sources
        .bars(subject.market, &subject.instrument, timeframe)
        .map(|lane| {
            lane.iter()
                .filter(|(_, end)| *end <= now_ns)
                .map(|(bar, _)| *bar)
                .collect()
        })
        .unwrap_or_default()
}

/// The sector index context of `instrument` on `today` — only where the deployment has a basis
/// table (`None` = none): its pick, its own adjusted series (`rs`), the market's indexes and
/// basis, the market's calendar ([`score_supply`]'s index overrides, [`rs_3m_vs_sector_of`]).
fn sector_context_of(
    sources: &Sources,
    market: stock_domain::market::MarketId,
    instrument: &str,
    rs: Option<&RsInputs>,
    today: NaiveDate,
) -> Option<SectorContext> {
    let indexes = sources.sector_indexes(market)?;
    Some(match sources.calendar(market) {
        Some(calendar) => sector_context(&SectorInputs {
            market,
            pick: sources.sector_pick(market, instrument).flatten(),
            own: rs
                .map(|rs| rs.own_adjusted_d1.as_slice())
                .unwrap_or_default(),
            indexes: &indexes.indexes,
            basis: (&indexes.basis.0, &indexes.basis.1),
            today,
            calendar,
        }),
        None => {
            let why = not_supplied("CALENDAR_NOT_SUPPLIED", "the market's calendar");
            SectorContext {
                index: None,
                rs_3m_vs_sector_pp: Err(why.clone()),
                sector_rs_strength: Err(why),
                stamps: Vec::new(),
            }
        }
    })
}

/// FLOW-1018 §1-3 (T1.3): the story items of `instrument` at `now_ns` — its handed `scrin_story`
/// run read by `stock_strategy::playbook::story::readings` — every item unknown, with why, when no
/// run was handed (`STORY_NOT_SUPPLIED`), the reader found none (its cause), the market's calendar
/// is not supplied, or the run judged a session older than the last completed one
/// (`STORY_RUN_STALE`: a stale run is no reading).
fn story_readings(
    sources: &Sources,
    market: stock_domain::market::MarketId,
    instrument: &str,
    now_ns: i64,
) -> StoryReadings {
    story_readings_on(
        sources,
        sources.calendar(market),
        market,
        instrument,
        now_ns,
    )
    .0
}

/// How many sessions before the last completed one a story run may have judged and still be read
/// (2026-10-28, `story_readings_on`): one — the run of the session before, read while today's
/// run is not readable yet, its as-of stated ([`StoryReadings::session`]).
pub const STORY_RUN_MAX_LAG_SESSIONS: usize = 1;

/// [`story_readings`] on `calendar` (`None` = `CALENDAR_NOT_SUPPLIED`), with the session of the
/// run read (`None` when no run was read).
fn story_readings_on(
    sources: &Sources,
    calendar: Option<&dyn stock_data::calendar::MarketCalendar>,
    market: stock_domain::market::MarketId,
    instrument: &str,
    now_ns: i64,
) -> (StoryReadings, Option<NaiveDate>) {
    let run = match sources.story(market, instrument) {
        None => return (StoryReadings::unknown("STORY_NOT_SUPPLIED"), None),
        Some(Err(why)) => return (StoryReadings::unknown(why.code), None),
        Some(Ok(run)) => run,
    };
    let Some(calendar) = calendar else {
        return (StoryReadings::unknown("CALENDAR_NOT_SUPPLIED"), None);
    };
    let Some(day) = decision_day(calendar, market, now_ns) else {
        return (StoryReadings::unknown("CALENDAR_NOT_SUPPLIED"), None);
    };
    // 2026-10-28 (the data agent's measurement: KR 146 of 265 and US 273 of 447 day rows were
    // written before their session's story run was readable — KR's runs at 08:20, readable about
    // 08:35, after the 08:30 batch; the US run at 20:45 KST, after the 04:00 ET batch): the
    // newest readable run is read when it judged the last completed session or the one before it
    // ([`STORY_RUN_MAX_LAG_SESSIONS`]), its session stated as the items' as-of; older is stale.
    let Some(oldest) = (0..STORY_RUN_MAX_LAG_SESSIONS).try_fold(day.previous_session, |at, _| {
        crate::regular_sessions::previous_session(calendar, at)
    }) else {
        return (StoryReadings::unknown("CALENDAR_NOT_SUPPLIED"), None);
    };
    if run.session < oldest {
        return (StoryReadings::unknown("STORY_RUN_STALE"), None);
    }
    let mut readings = story::readings(market, |field| {
        run.columns
            .get(field)
            .cloned()
            .unwrap_or_else(|| Err("ROW_ABSENT".to_owned()))
    });
    readings.session = Some(run.session);
    (readings, Some(run.session))
}

/// A held lot's story (FLOW-1018 §1-7 '구현 10-18 — 프로필': its stock grade and the promotion
/// read it): the card of `playbook`'s context on `instrument`'s handed `scrin_story` run, read as
/// an entry's card reads it ([`story_readings`]) on the caller's `calendar` — the host's boot
/// calendar, the management sources holding none — with every unknown item's cause, and the
/// session of the run read (`None` when none was: not supplied, unreadable, stale).
pub fn held_story(
    sources: &Sources,
    calendar: &dyn stock_data::calendar::MarketCalendar,
    market: stock_domain::market::MarketId,
    instrument: &str,
    playbook: stock_strategy::playbook::Playbook,
    now_ns: i64,
) -> HeldStory {
    let (readings, session) =
        story_readings_on(sources, Some(calendar), market, instrument, now_ns);
    let card = story::story(
        story::StoryContext::of(playbook),
        &readings.inputs,
        &readings.states,
    );
    let grade_card = story::grade_story(market, &readings.inputs, &readings.states);
    HeldStory {
        card,
        grade_card,
        causes: readings.causes,
        session,
    }
}

/// 2026-10-28 (the S/A gate on every new entry): `instrument`'s stock grade read from `sources` alone,
/// for a draft whose playbook has no score card (PB-EVT) — the grade fill's record when it is no
/// older than the story run read (`StockGradeRecord::supersedes`), else the run's grade card
/// (`story::grade_story` → `profile::grade_of`, the run's as-of one session back at most), else
/// ungraded with the readings' cause. The one order every card follows.
pub fn stock_grade_of(
    sources: &Sources,
    market: stock_domain::market::MarketId,
    instrument: &str,
    now_ns: i64,
) -> stock_strategy::playbook::profile::Graded {
    stock_grade_on(
        sources,
        sources.calendar(market),
        market,
        instrument,
        now_ns,
    )
}

/// [`stock_grade_of`] on `calendar` (`None` = `CALENDAR_NOT_SUPPLIED`): a held lot's buy is graded
/// in the same order as an entry (정민님 2026-11-01, "S,A등급만 매수") on the caller's calendar — the
/// host's boot calendar, the management sources holding none ([`held_story`]'s).
pub fn stock_grade_on(
    sources: &Sources,
    calendar: Option<&dyn stock_data::calendar::MarketCalendar>,
    market: stock_domain::market::MarketId,
    instrument: &str,
    now_ns: i64,
) -> stock_strategy::playbook::profile::Graded {
    let (readings, _) = story_readings_on(sources, calendar, market, instrument, now_ns);
    if let Some(record) = sources
        .grade_record(market, instrument)
        .filter(|record| record.supersedes(readings.session))
    {
        return record.graded.clone();
    }
    let card = story::grade_story(market, &readings.inputs, &readings.states);
    stock_strategy::playbook::profile::grade_of(&card, &readings.causes)
}

/// [`held_story`]'s answer.
#[derive(Clone, Debug, PartialEq)]
pub struct HeldStory {
    /// The story card in the lot's context.
    pub card: story::StoryCard,
    /// The stock grade's own story card on the same readings (G2 strategy audit M5: what the
    /// lot's stock grade is cut from, whatever its context).
    pub grade_card: story::StoryCard,
    /// `(item, cause)` of every unknown item.
    pub causes: Vec<(&'static str, String)>,
    /// The session the run judged, when one was read.
    pub session: Option<NaiveDate>,
}

/// FLOW-1018 §1-4 (T1.4): `instrument`'s `rs_3m_vs_sector_pp` at `now_ns` exactly as
/// [`score_supply`] states it — its sector index's where the market's table names one, else
/// against its sector's members — so the planner's sector role reads every contender, an entry
/// or a held lot, as an entry's card does; a missing input is its cause, never `0`.
pub fn rs_3m_vs_sector_of(
    sources: &Sources,
    market: stock_domain::market::MarketId,
    instrument: &str,
    now_ns: i64,
) -> Reading {
    let rs = sources.rs(market, instrument);
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    if let Some(context) = sector_context_of(sources, market, instrument, rs, today)
        .filter(|context| context.index.is_some())
    {
        return context.rs_3m_vs_sector_pp;
    }
    rs_readings(rs)
        .into_iter()
        .find(|(id, _)| *id == RS_3M_VS_SECTOR_PP)
        .map_or_else(
            || Err(not_supplied("RS_NOT_SUPPLIED", "the RS inputs")),
            |(_, reading)| reading,
        )
}

/// The subject's score supply at `now_ns` (module doc).
#[allow(clippy::too_many_lines)]
pub fn score_supply(sources: &Sources, subject: &Subject, now_ns: i64) -> ScoreSupply {
    let market = subject.market;
    let instrument = subject.instrument.as_str();
    let fact = |capability: &str| sources.fact(market, instrument, capability);
    let d1 = lane(sources, subject, Timeframe::D1, now_ns);
    let m5 = lane(sources, subject, Timeframe::M5, now_ns);
    let m1 = lane(sources, subject, Timeframe::M1, now_ns);
    let calendar = sources.calendar(market);
    let bounds = calendar.and_then(|calendar| today_bounds(calendar, market, now_ns));
    let today = local_datetime(now_ns, market_tz(market)).date_naive();
    let no_ranks = RankView::empty(RankState::Unknown(RankUnknown::NoSource));
    let ranks = sources.ranks(market).unwrap_or(&no_ranks);
    let rs = sources.rs(market, instrument);

    // The sector index context: only where the deployment has a basis table.
    let indexes = sources.sector_indexes(market);
    let context = sector_context_of(sources, market, instrument, rs, today);

    let mut stated: Vec<(&'static str, Reading)> = d1_volume_readings(&d1);
    stated.extend(geometry_readings(&d1, &m5, &m1));
    stated.push((
        BREADTH_ABOVE_SMA50_PCT,
        breadth_reading(instrument, fact(BREADTH_FACT)),
    ));
    let members = sources.sector_members(market).unwrap_or(&[]);
    let in_session = bounds.is_some_and(|(open, close)| open <= now_ns && now_ns < close);
    stated.extend(sector_heat_readings(instrument, members, in_session, ranks));
    stated.extend(rs_readings(rs));
    // The sector index's record rows, through the context's pick.
    let no_book = SectorIndexBook {
        state: SectorIndexState::NoSource,
        rows: std::collections::BTreeMap::new(),
    };
    let book = indexes.map_or(&no_book, |indexes| &indexes.book);
    let picked = sector_pick(context.as_ref());
    stated.extend(index_readings(picked.clone(), book, now_ns));
    // The KR flows.
    let not_read = KrFlows {
        investor: InvestorFlow::NotRead,
        program_net: Err((
            "FEATURES_NOT_READ",
            "the feature rows were not handed".to_owned(),
        )),
        program_traded: Err((
            "FEATURES_NOT_READ",
            "the feature rows were not handed".to_owned(),
        )),
        short_qty: Err((
            "FEATURES_NOT_READ",
            "the feature rows were not handed".to_owned(),
        )),
        short_volume: Err((
            "FEATURES_NOT_READ",
            "the feature rows were not handed".to_owned(),
        )),
        margin: MarginBalances::NotRead,
    };
    let flows = sources.kr_flows(market, instrument).unwrap_or(&not_read);
    stated.extend(kr_flow::readings(market, instrument, flows, &d1, now_ns));
    // Where the table names the instrument's sector index, the sector rows read it — in place.
    if let Some(context) = context.as_ref().filter(|context| context.index.is_some()) {
        let sector_today = match (picked.as_ref().ok(), calendar, indexes) {
            (Some(index), Some(calendar), Some(indexes)) => Some(sector_today_reading(
                index,
                book,
                today_phase(calendar, market, now_ns),
                indexes
                    .indexes
                    .iter()
                    .find(|(id, _)| id == index)
                    .and_then(|(_, lane)| last_return_pct(lane)),
                now_ns,
            )),
            _ => None,
        };
        for (id, reading) in &mut stated {
            if *id == RS_3M_VS_SECTOR_PP {
                *reading = context.rs_3m_vs_sector_pp.clone();
            } else if *id == SECTOR_RS_STRENGTH {
                *reading = context.sector_rs_strength.clone();
            } else if *id == SECTOR_RETURN_TODAY_PCT
                && let Some(sector_today) = &sector_today
            {
                *reading = sector_today.clone();
            }
        }
    }
    // The session's intraday rows.
    match bounds {
        Some((open_ns, _)) => {
            let previous_close = d1
                .iter()
                .rev()
                .find(|bar| bar.ts_ns() < open_ns)
                .map(|bar| to_f64(bar.close()));
            stated.extend(intraday_readings(
                instrument,
                &m1,
                open_ns,
                now_ns,
                previous_close,
                ranks,
            ));
        }
        None => {
            for id in [INTRADAY_RANK, INTRADAY_CHANGE_PCT, VWAP_POSITION_SIGMA] {
                stated.push((
                    id,
                    Err(Missing {
                        code: "NO_SESSION_TODAY",
                        value: 1,
                        detail: String::new(),
                    }),
                ));
            }
        }
    }
    let session_open = |date: NaiveDate| {
        calendar.and_then(|calendar| {
            session_interval(Timeframe::D1, calendar, date)
                .ok()
                .flatten()
                .map(|interval| interval.start_ns)
        })
    };
    stated.push((
        RVOL_TOD,
        rvol_tod(
            market,
            instrument,
            fact(SESSION_ACTIVITY_FACT),
            session_open,
            sources.tod_baseline(market, instrument),
            now_ns,
        ),
    ));
    // The sector leader: the instrument's and its sector peers' 20-session returns, %.
    let sector = members
        .iter()
        .find(|member| member.instrument == instrument)
        .and_then(|member| member.sector.clone());
    let peers: Vec<Option<f64>> = match &sector {
        Some(sector) => members
            .iter()
            .filter(|member| member.instrument != instrument)
            .filter(|member| member.sector.as_deref() == Some(sector.as_str()))
            .map(|member| member.return_pct)
            .collect(),
        None => Vec::new(),
    };
    stated.push((
        SECTOR_LEADER_RANK,
        sector_leader_rank(
            sector.as_deref(),
            sector_return(&d1).map(|ret| ret * 100.0),
            &peers,
        ),
    ));
    // The view's rows.
    stated.extend(structure_readings(fact(CONFLUENCE_FACT), fact(TIERS_FACT)));
    stated.push((TREND_SMA50_SLOPE_PCT, sma50_slope(&d1)));
    stated.push((HIGH52W_NEARNESS, high52w_nearness(&d1)));
    stated.push((SMA200_EXTENSION_PCT, sma200_extension(&d1)));
    let disclosures = sources.disclosures(market, instrument);
    let day = calendar.and_then(|calendar| decision_day(calendar, market, now_ns));
    stated.push((
        CATALYST_TODAY,
        catalyst_reading(&catalyst(
            disclosures,
            sources.kr_list_receipts(),
            day,
            market,
            now_ns,
        )),
    ));
    let (news, news_window) = no_news_window_reading(disclosures, day, market, &d1, now_ns);
    stated.push((NO_NEWS_WINDOW, news));
    // The book and the session's flow.
    let unread = BookFlow {
        book: Err("the book was not supplied to the layer".to_owned()),
        flow: Err("the flow was not supplied to the layer".to_owned()),
    };
    let book_flow = sources.book_flow(market, instrument).unwrap_or(&unread);
    stated.extend(book_flow_readings(&book_flow.book, &book_flow.flow, now_ns));
    // The draft's own rows, at its `E` (and `H`).
    let d1_recent = &d1[d1.len().saturating_sub(BREAKOUT_CONTEXT)..];
    let mut states: Vec<(&'static str, &'static str, u32)> = Vec::new();
    let mut hold_basis = None;
    match subject.anchors.entry_e.map(to_f64) {
        Some(e) => {
            let h = subject.anchors.h.map_or(e, to_f64);
            stated.push((
                ENTRY_PIVOT_DISTANCE_PCT,
                entry_pivot_distance_pct(sources.quote_ask(market, instrument).map(to_f64), e),
            ));
            stated.push((
                PULLBACK_HOLDS_BREAKOUT_LOW,
                pullback_holds_breakout_low(d1_recent, e),
            ));
            stated.push((
                BREAKOUT_VOLUME_MULTIPLE,
                breakout_volume_multiple(d1_recent, e),
            ));
            stated.push((
                PIVOT_SELL_DEPTH,
                pivot_sell_depth(
                    book_flow.book.as_ref().ok().and_then(Option::as_ref),
                    e,
                    wilder_atr(d1_recent, 14)
                        .ok()
                        .flatten()
                        .map(|atr| atr.stat()),
                ),
            ));
            let confluence = fact(CONFLUENCE_FACT);
            let bands = draft_bands(
                e,
                h,
                resistance_above(confluence),
                &confluence_zones(confluence),
            );
            stated.extend(bands.readings);
            states = bands.states;
            hold_basis = bands.hold_basis;
        }
        None => {
            for id in [
                ENTRY_PIVOT_DISTANCE_PCT,
                PULLBACK_HOLDS_BREAKOUT_LOW,
                BREAKOUT_VOLUME_MULTIPLE,
                PIVOT_SELL_DEPTH,
            ] {
                stated.push((
                    id,
                    Err(Missing {
                        code: "NO_ENTRY",
                        value: 1,
                        detail: "the subject carries no E".to_owned(),
                    }),
                ));
            }
        }
    }

    // The record rows: each one's stated reading, or that nothing produces it.
    let records = RECORD_ROWS
        .iter()
        .map(|&(id, scale)| {
            let reading = stated.iter().find(|(stated, _)| *stated == id).map_or_else(
                || {
                    Err(Missing {
                        code: "NO_PRODUCER",
                        value: 1,
                        detail: String::new(),
                    })
                },
                |(_, reading)| reading.clone(),
            );
            (id, scale, reading)
        })
        .collect();
    // STR-32 §0-3 4: the table of the instrument's regime bucket; none = the base table.
    let regime = regime_bucket(instrument, fact(REGIME_FACT));
    let parsed = match regime {
        Ok(bucket) => RegimeBucket::parse(bucket).ok_or(("REGIME_BUCKET_UNKNOWN", 1)),
        Err((cause, number)) => Err((cause, u32::try_from(number).unwrap_or(u32::MAX))),
    };
    ScoreSupply {
        inputs: ScoreInputs {
            regime: parsed,
            readings: stated
                .iter()
                .map(|(id, reading)| ((*id).to_owned(), reading.as_ref().ok().copied()))
                .collect(),
            states: states
                .iter()
                .map(|(id, code, f_ppm)| ((*id).to_owned(), *code, *f_ppm))
                .collect(),
            story: story_readings(sources, market, instrument, now_ns),
        },
        stated,
        regime,
        news_window,
        rs_benchmark: rs.and_then(|rs| rs.index.as_ref().ok().map(|(id, _)| id.clone())),
        hold_basis,
        sector_stamps: sector_stamps(context.as_ref()),
        records,
    }
}
