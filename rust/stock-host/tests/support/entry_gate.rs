//! The gate table's inputs of a planner test (`plan::GateInput`, S6 E4a): the tables the runtime
//! boots, and the feature layer's inputs of the drafts' instruments, read off the facts the test
//! states — each the same datum in the layer's shape: the quote, the last market event, the
//! account's broker truth (one `MATCHED` answer around the instant for each instrument the case
//! states fresh, [`Raw::fresh`]; none for any other), the quote age limit, the market's sessions,
//! and a disclosure feed that shows the A11 window clear (KR: an admissible snapshot's empty list;
//! the US: an SEC receipt over it).
//!
//! The held lots' gate reads the same columns: a manage test's instrument gates are its scenario,
//! and [`sync_manage_sources`] states them as the layer's inputs at each decision.
//!
//! A test of VI, A16 or A11 states the scenario at the input level too ([`Raw`]: [`vi_source`],
//! [`designation_source`], [`disclosure_source`] — the answers that verdict is read from), so the
//! gate's columns and the planner's wording read one scenario; a test that leaves them unstated
//! reads none (VI and A16 unknown, which pass) and the clear disclosure feed.
//!
//! # The score
//!
//! A draft's playbook card reads the layer's score supply over the same sources
//! (`stock_features::score_supply`, FEAT-SCORE-READINGS design §11 ④): every quote's ask
//! (`entry_pivot_distance_pct`, which the host read off the same quote before), and the readings a
//! case states ([`Raw::score`], [`ScoreRaw`]) — each the truth in its producer's input, never the
//! reading itself: the RS rows in the RS inputs, the zone, room and trend rows in one
//! `STRUCTURE.CONFLUENCE` fact, the tiers' rank in `STRUCTURE.TIERS`, the SMA50 slope and the
//! pullback volume in one D1 lane, the catalyst in a decision-day filing and the VWAP position in
//! the session's M1 (each with the market's calendar), the KR flows in their books' answers.
//! [`ScoreRaw::of`] checks itself: the layer reads each stated id exactly as given and knows no
//! other row of the case's table.

#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use chrono::{Datelike, Days, NaiveDate};
use stock_data::bar::Bar;
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_data::calendar::{MarketCalendar, TradingDaySet, UsRuleCalendar};
use stock_domain::arrow_schema::Timeframe;
use stock_domain::market::MarketId;
use stock_domain::numeric::{Fixed, Price};
use stock_domain::quality::Quality;
use stock_features::kr_flow::{FOREIGN_NET_RATIO, MARGIN_BALANCE_CHANGE_PCT};
use stock_features::score_geometry::{
    RS_SESSIONS, rs_window, tiers_alignment_code, window_return_pct,
};
use stock_features::score_inputs::{Missing, TIERS_ALIGNMENT, TIERS_FACT, TREND_D1, TREND_W1};
use stock_features::sector_context::today_bounds;
use stock_features::{
    DesignationSource, DisclosureFeed, DisclosureSource, FactSnapshot, HeldBar, InvestorFlow,
    KrFlows, MarginBalances, MarginPoint, QuoteObservation, RsInputs, SecReceipt, SectorPeers,
    Sources, Subject, SubjectAnchors, TruthStamp, ViObservation, ViObserved, ViSource,
    score_supply,
};
use stock_host::composition::disclosure::DisclosureGate;
use stock_host::composition::manage::{ManageGates, QuoteState};
use stock_host::composition::plan::{DesignationGate, Judgment, PlanAccount, PlanMarket};
use stock_host::composition::vi::{VI_RESUME_HOLD_NS, ViState, ViUnknown};
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{Feed, Input};
use stock_strategy::disclosure::PolledFiling;
use stock_strategy::playbook::Playbook;
use stock_strategy::playbook::score::{
    CATALYST_TODAY, HIGH52W_NEARNESS, NEXT_RESISTANCE_R, PULLBACK_VOLUME_RATIO, RS_3M_VS_MARKET_PP,
    RS_3M_VS_SECTOR_PP, TIERS_ALIGNMENT_RANK, TREND_D1_HH_HL, TREND_SMA50_SLOPE_PCT,
    TREND_W1_HH_HL, VWAP_POSITION_SIGMA, ZONE_EVIDENCE_COUNT, ZONE_HOLD_AT_E, ZONE_TIMEFRAME_COUNT,
    all_tables, table,
};

const S: i64 = 1_000_000_000;

/// The shipped tables, booted once.
pub fn judgment() -> &'static Judgment {
    static JUDGMENT: LazyLock<Judgment> =
        LazyLock::new(|| Judgment::boot().expect("the shipped tables boot"));
    &JUDGMENT
}

/// The raw inputs a test states beside the verdicts of its facts, by instrument.
#[derive(Clone, Debug, Default)]
pub struct Raw {
    /// KRX VI answers.
    pub vi: BTreeMap<String, ViSource>,
    /// KRX designation fields.
    pub designation: BTreeMap<String, DesignationSource>,
    /// Disclosure inputs (else the clear feed).
    pub disclosures: BTreeMap<String, DisclosureSource>,
    /// The instruments whose broker truth is `MATCHED` and valid at the instant; any other has
    /// no answer on record (`TRUTH_MISSING`).
    pub fresh: BTreeSet<String>,
    /// The playbook score's readings (module doc, "The score"); an instrument without one reads
    /// none but its ask's.
    pub score: BTreeMap<String, ScoreRaw>,
}

/// The runner's quote age limit the held lots' gates state ([`sync_manage_sources`]).
pub const QUOTE_MAX_AGE_NS: i64 = 5 * S;

/// The feature layer's inputs of the held lots' gates at `now` (`AccountGates::sources`), as the
/// runner fills them (`gate_sources`, `account_sources`) — read off the scenario a manage test
/// states in each account's instrument gates, so the gate table's columns and the effector read
/// one scenario (lead 6e 10-15: since S6 the gate decides truth, the market event, the quote,
/// VI, A11 and A16 on these columns): each instrument's broker truth (`MATCHED` and valid, or
/// `RECOVERING` when not fresh), its market event, its quote (`HEALTHY` a second old when
/// usable, `STALE`-quality when not; none when absent), its VI answers (KR, [`vi_source`]; where
/// that states none, no VI today: a run of clear answers every 10 s since before the resume
/// hold's span, so it reads `CLEAR`, not `RESUMING`), its designation fields clear (KR), and its
/// A11 input — the filings the test stated (`disclosures`, by instrument), else a window read
/// clear; the quote age limit and the market's sessions. Rebuilt whole at every decision: the
/// answers are as of `now`.
pub fn sync_manage_sources(
    gates: &mut ManageGates,
    market: MarketId,
    now: i64,
    disclosures: &BTreeMap<String, DisclosureSource>,
) {
    for account in gates.accounts.values_mut() {
        let mut sources = Sources::default();
        sources.set_quote_max_age_ns(QUOTE_MAX_AGE_NS);
        // The session before the decision's date, and the decision's own.
        sources.set_sessions(
            market,
            vec![
                (now - 3 * 86_400 * S, now - 3 * 86_400 * S + S),
                (now - S, now + S),
            ],
        );
        sources.set_broker_truth(account.instruments.iter().map(|(instrument, gates)| {
            (
                market,
                instrument.clone(),
                TruthStamp {
                    state: if gates.truth_fresh {
                        "MATCHED"
                    } else {
                        "RECOVERING"
                    }
                    .to_owned(),
                    observed_ns: now - S,
                    valid_until_ns: now + 60 * S,
                },
            )
        }));
        for (instrument, gates) in &account.instruments {
            if let Some(at) = gates.market_event_ns {
                sources.set_market_event(market, instrument, at);
            }
            let quality = match gates.quote {
                QuoteState::Absent => None,
                QuoteState::Usable => Some(Quality::Healthy),
                QuoteState::Unusable => Some(Quality::Stale),
            };
            if let Some(quality) = quality {
                sources.set_quote(
                    market,
                    instrument,
                    QuoteObservation {
                        quality,
                        as_of_ns: now - S,
                    },
                );
            }
            if market == MarketId::Kr {
                // No VI today (`vi.rs` `vi_state_at`, the layer's `vi_state`): a clear run's first
                // answer is the latest a VI may have ended, so one that began under
                // `VI_RESUME_HOLD_NS` ago is `RESUMING` — this run began 71 s ago, its newest a
                // second ago, 10 s apart.
                let clear = ViSource::Rows(
                    (0..=VI_RESUME_HOLD_NS / (10 * S) + 1)
                        .rev()
                        .map(|k| ViObservation {
                            ts_ns: now - S - k * 10 * S,
                            available_ns: now - S - k * 10 * S,
                            revision: 0,
                            observed: ViObserved::Clear,
                        })
                        .collect(),
                );
                sources.set_vi(
                    market,
                    instrument,
                    vi_source(gates.vi, now).unwrap_or(clear),
                );
                sources.set_designation(
                    market,
                    instrument,
                    DesignationSource::Fields([Some(0.0); 5]),
                );
            }
            sources.set_disclosures(
                market,
                instrument,
                disclosures
                    .get(instrument)
                    .cloned()
                    .unwrap_or_else(|| clear_disclosures(market, now)),
            );
        }
        account.sources = sources;
    }
}

/// The local date of `at` in `market`.
fn date_of(market: MarketId, at: i64) -> NaiveDate {
    local_datetime(at, market_tz(market)).date_naive()
}

/// The feature layer's inputs of every instrument of `market` for `account` at `at` (module doc).
pub fn sources(
    account: &PlanAccount,
    market: &PlanMarket,
    quote_max_age_ns: i64,
    at: i64,
    raw: &Raw,
) -> Sources {
    let of = account.account.market();
    let mut sources = Sources::default();
    sources.set_quote_max_age_ns(quote_max_age_ns);
    sources.set_broker_truth(raw.fresh.iter().map(|instrument| {
        (
            of,
            instrument.clone(),
            TruthStamp {
                state: "MATCHED".to_owned(),
                observed_ns: at - S,
                valid_until_ns: at + 60 * S,
            },
        )
    }));
    // The session before the decision's date, and the decision's own.
    sources.set_sessions(
        of,
        vec![
            (at - 3 * 86_400 * S, at - 3 * 86_400 * S + S),
            (at - S, at + S),
        ],
    );
    for (instrument, facts) in &market.instruments {
        if let Some(quote) = facts.quote {
            sources.set_quote(
                of,
                instrument,
                QuoteObservation {
                    quality: quote.quality(),
                    as_of_ns: quote.as_of_ns(),
                },
            );
            // `entry_pivot_distance_pct` reads its ask (module doc, "The score").
            sources.set_quote_ask(of, instrument, quote.ask());
        }
        if let Some(event) = facts.last_market_event_ns {
            sources.set_market_event(of, instrument, event);
        }
        if let Some(vi) = raw.vi.get(instrument) {
            sources.set_vi(of, instrument, vi.clone());
        }
        if let Some(designation) = raw.designation.get(instrument) {
            sources.set_designation(of, instrument, *designation);
        }
        let disclosures = raw
            .disclosures
            .get(instrument)
            .cloned()
            .unwrap_or_else(|| clear_disclosures(of, at));
        match raw.score.get(instrument) {
            Some(score) => {
                sources.set_disclosures(of, instrument, score.disclosures(disclosures));
                score.apply(&mut sources, of, instrument);
            }
            None => sources.set_disclosures(of, instrument, disclosures),
        }
    }
    sources
}

/// A disclosure input that shows `market`'s A11 window clear at `at`.
pub fn clear_disclosures(market: MarketId, at: i64) -> DisclosureSource {
    let date = date_of(market, at);
    let from = date.checked_sub_days(Days::new(400)).expect("a date");
    let feed = match market {
        MarketId::Us => DisclosureFeed::SecReceipts(vec![SecReceipt {
            since: from,
            truncated: false,
            recent_from_ns: None,
            fetched_at_ns: at - S,
            knowable_ns: at - S,
        }]),
        _ => DisclosureFeed::Snapshot {
            id: "KR/fixture".to_owned(),
            feed: Input::Present(Feed {
                complete_from: from,
                complete_through: date,
                records: Vec::new(),
                quality: Quality::Healthy,
            }),
        },
    };
    DisclosureSource {
        feed,
        polled: Vec::new(),
    }
}

/// The raw answers of every instrument of `market`: its broker truth fresh, its designation
/// fields clear ([`CLEAR_DESIGNATION`]), no VI answer, and the A11 window clear — a case states
/// another in [`Raw`] ([`vi_source`], [`designation_source`], [`disclosure_source`]).
pub fn raw_of(market: &PlanMarket, _at: i64) -> Raw {
    let mut raw = Raw::default();
    for instrument in market.instruments.keys() {
        raw.fresh.insert(instrument.clone());
        raw.designation
            .insert(instrument.clone(), CLEAR_DESIGNATION);
    }
    raw
}

/// The KRX designation fields of no designation (every field 0).
pub const CLEAR_DESIGNATION: DesignationSource = DesignationSource::Fields([Some(0.0); 5]);

/// The disclosure input a verdict on `market` is read from at `at` (module doc): a block's
/// filing in the list of the admissible snapshot it names (its `source`), an unknown's missing
/// snapshot, a clear window otherwise.
pub fn disclosure_source(gate: &DisclosureGate, market: MarketId, at: i64) -> DisclosureSource {
    match gate {
        DisclosureGate::Blocked { source: read, hit } => {
            let mut source = clear_disclosures(MarketId::Kr, at);
            if let DisclosureFeed::Snapshot {
                id,
                feed: Input::Present(feed),
            } = &mut source.feed
            {
                id.clone_from(read);
                feed.records.push(Disclosure {
                    date: hit.date,
                    title: hit.title.clone(),
                    filing: hit.filing.clone(),
                });
            }
            source
        }
        DisclosureGate::Unknown { reason } => DisclosureSource {
            feed: DisclosureFeed::NoSnapshot(reason.clone()),
            polled: Vec::new(),
        },
        DisclosureGate::NotApplicable | DisclosureGate::Clear { .. } => {
            clear_disclosures(market, at)
        }
    }
}

/// The `kr_status` fields a KR designation verdict is read from (`REQUIRED_FIELDS` order: the
/// status code, the market warning code, liquidation, halt, management); `None` = no answer to
/// state (a market without designations: the column reads none, which passes). A block's
/// fields state each of its blocks (`kr_status::Block::code`): 관리 `mang_issu_cls_code` Y,
/// 투자위험 `iscd` 52, 투자경고 `mrkt_warn` 02, 거래정지 `temp_stop_yn` Y, 정리매매 `sltr_yn` Y.
pub fn designation_source(gate: &DesignationGate) -> Option<DesignationSource> {
    match gate {
        DesignationGate::NotApplicable => None,
        DesignationGate::Clear { .. } => Some(CLEAR_DESIGNATION),
        DesignationGate::Blocked { blocks, .. } => {
            let mut fields = [Some(0.0); 5];
            for block in blocks {
                match *block {
                    "MANAGEMENT" => fields[4] = Some(1.0),
                    "INVEST_RISK" => fields[0] = Some(52.0),
                    "INVEST_WARNING" => fields[1] = Some(2.0),
                    "TRADING_HALT" => fields[3] = Some(1.0),
                    "LIQUIDATION" => fields[2] = Some(1.0),
                    other => panic!("no kr_status field states the block {other}"),
                }
            }
            Some(DesignationSource::Fields(fields))
        }
        DesignationGate::Unknown {
            observed: false, ..
        } => Some(DesignationSource::NoObservation),
        // An answer with the status code missing.
        DesignationGate::Unknown { observed: true, .. } => Some(DesignationSource::Fields([
            None,
            Some(0.0),
            Some(0.0),
            Some(0.0),
            Some(0.0),
        ])),
    }
}

/// The KRX VI answers a VI verdict at `at` is read from (`vi.rs` `vi_state_at`): a call in force
/// a second ago; a run of clear answers every 10 s since the instant a VI may have ended (the
/// active one 10 s before); the unknowns' own cases. `None` = no answer to state (none at all
/// known, or a market without VI).
pub fn vi_source(vi: ViState, at: i64) -> Option<ViSource> {
    let row = |ts_ns: i64, observed: ViObserved| ViObservation {
        ts_ns,
        available_ns: ts_ns,
        revision: 0,
        observed,
    };
    Some(match vi {
        ViState::NotApplicable
        | ViState::Clear {
            last_active_ns: None,
        } => return None,
        ViState::Active => ViSource::Rows(vec![row(at - S, ViObserved::Active)]),
        ViState::Clear {
            last_active_ns: Some(ended),
        } => {
            let mut rows = vec![row(ended - 10 * S, ViObserved::Active)];
            let mut ts = ended;
            while ts <= at {
                rows.push(row(ts, ViObserved::Clear));
                ts += 10 * S;
            }
            ViSource::Rows(rows)
        }
        ViState::Unknown { why } => match why {
            ViUnknown::NoSource => ViSource::NoSource,
            ViUnknown::NoObservation => ViSource::Rows(Vec::new()),
            ViUnknown::Stale => ViSource::Rows(vec![row(at - 31 * S, ViObserved::Clear)]),
            ViUnknown::Unreadable => ViSource::Rows(vec![row(at - S, ViObserved::Unreadable)]),
            ViUnknown::LakeUnreadable => ViSource::LakeUnreadable,
        },
    })
}

// ── the score (module doc, "The score") ────────────────────────────────────────────────────────

/// One day, ns.
const DAY: i64 = 86_400 * S;

/// The capability the zone, room and trend rows read.
const CONFLUENCE_FACT: &str = "STRUCTURE.CONFLUENCE";

/// The index a [`ScoreRaw`]'s market RS is read against (the card's `rs_benchmark_*` stamp).
pub const RS_INDEX: &str = "KRX:KOSPI";

/// The ids [`ScoreRaw::of`] states a value of.
const STATED: [&str; 14] = [
    RS_3M_VS_MARKET_PP,
    RS_3M_VS_SECTOR_PP,
    ZONE_EVIDENCE_COUNT,
    ZONE_TIMEFRAME_COUNT,
    ZONE_HOLD_AT_E,
    NEXT_RESISTANCE_R,
    TREND_D1_HH_HL,
    TREND_W1_HH_HL,
    TIERS_ALIGNMENT_RANK,
    TREND_SMA50_SLOPE_PCT,
    PULLBACK_VOLUME_RATIO,
    CATALYST_TODAY,
    VWAP_POSITION_SIGMA,
    MARGIN_BALANCE_CHANGE_PCT,
];

/// Where a case's score readings are read ([`ScoreRaw::of`]): the instrument, the decision
/// instant, the draft's `E` and `H` (the zone at `E` and the room in R read them), and the
/// playbook whose table the case's card reads — `None` checks every table's rows.
#[derive(Clone, Copy, Debug)]
pub struct ScoreAt<'a> {
    /// The instrument's market.
    pub market: MarketId,
    /// The instrument.
    pub instrument: &'a str,
    /// The decision instant, UTC ns.
    pub at: i64,
    /// The draft's `E`.
    pub entry: Option<Price>,
    /// The draft's `H` (its stop).
    pub stop: Option<Price>,
    /// The playbook whose table the case's card reads.
    pub playbook: Option<Playbook>,
}

/// One instrument's playbook score readings as a planner case states them (module doc, "The
/// score"): the producers' inputs [`ScoreRaw::of`] built, which [`sources`] states beside the
/// instrument's gate inputs.
#[derive(Clone, Debug, Default)]
pub struct ScoreRaw {
    /// The 3-month RS inputs.
    rs: Option<RsInputs>,
    /// The view's facts, by capability.
    facts: Vec<(&'static str, FactSnapshot)>,
    /// The D1 lane.
    d1: Vec<HeldBar>,
    /// The M1 lane.
    m1: Vec<HeldBar>,
    /// The decision day's filings the poll holds.
    polled: Vec<PolledFiling>,
    /// A row reads the market's calendar.
    calendar: bool,
    /// The KR flow books' answers.
    kr_flows: Option<KrFlows>,
    /// The instrument's story run (`scrin_story` columns), when the case states one.
    story: Option<stock_features::sources::StoryRun>,
    /// The instrument's grade-fill record, when the case states one.
    grade_record: Option<stock_strategy::playbook::profile::StockGradeRecord>,
    /// What the AI selection file of the session says of the instrument, when the case states one
    /// (DESK-1101 I-4).
    ai_reading: Option<stock_strategy::playbook::ai_selection::AiReading>,
    /// What the host read of the instrument's earnings events, when the case states it
    /// (OVERHAUL-1103 O-17).
    earnings: Option<stock_strategy::playbook::earnings::EarningsReading>,
    /// The selection run's reading of the instrument (its D3 filter), when the case states one
    /// (OVERHAUL-1103 O-18).
    select_reading: Option<stock_strategy::candidate_tags::SelectReading>,
}

impl ScoreRaw {
    /// The readings `values` (`(id, value)`) and `causes` (`(id, cause, its number)`) of `at`'s
    /// instrument, each stated in its producer's input (module doc, "The score"):
    ///
    /// * `rs_3m_vs_market_pp`, `rs_3m_vs_sector_pp` — the RS inputs ([`rs_inputs`]); one not
    ///   stated is its host cause (`INDEX_UNNAMED`, `SECTOR_UNMAPPED`);
    /// * the zone at `E`'s three rows, `next_resistance_r` and the two trend rows — one
    ///   `STRUCTURE.CONFLUENCE` fact ([`confluence`]); `tiers_alignment_rank` — a
    ///   `STRUCTURE.TIERS` code;
    /// * `trend_sma50_slope_pct` with `pullback_volume_ratio` — one D1 lane ([`trend_lane`]);
    ///   `high52w_nearness`'s `D1_HISTORY_SHORT` — a lane that short ([`flat_lane`]);
    /// * `catalyst_today` = 1 — a positive filing of the decision day the poll holds;
    ///   `vwap_position_sigma` = 1 — the session's first two minutes ([`vwap_lane`]); both with
    ///   the market's calendar;
    /// * `margin_balance_change_pct` and `foreign_net_ratio`'s `FLOW_NOT_PUBLISHED` — the KR
    ///   flow books' answers ([`kr_flows`]).
    ///
    /// # Panics
    ///
    /// An id or a cause no input here states, rows that read one input stated apart, a value no
    /// input here makes the layer read — and the self-check: the layer's supply over what was
    /// built (`stock_features::score_supply`) must read each stated id exactly as given, each
    /// stated cause with its number, and no row of the case's table the case did not state
    /// (neither a value nor a known state).
    pub fn of(at: &ScoreAt<'_>, values: &[(&str, f64)], causes: &[(&str, &str, i64)]) -> ScoreRaw {
        let value = |id: &str| {
            values
                .iter()
                .find(|(stated, _)| *stated == id)
                .map(|(_, value)| *value)
        };
        let cause = |id: &str| {
            causes
                .iter()
                .find(|(stated, ..)| *stated == id)
                .map(|(_, code, number)| (*code, *number))
        };
        for (id, _) in values {
            assert!(STATED.contains(id), "no input here states {id}");
        }
        for (id, code, _) in causes {
            assert!(
                matches!(
                    (*id, *code),
                    (HIGH52W_NEARNESS, "D1_HISTORY_SHORT")
                        | (FOREIGN_NET_RATIO, "FLOW_NOT_PUBLISHED")
                ),
                "no input here states {id}'s {code}"
            );
        }
        let mut raw = ScoreRaw::default();
        let (market_pp, sector_pp) = (value(RS_3M_VS_MARKET_PP), value(RS_3M_VS_SECTOR_PP));
        if market_pp.is_some() || sector_pp.is_some() {
            raw.rs = Some(rs_inputs(market_pp, sector_pp));
        }
        let zone = [ZONE_EVIDENCE_COUNT, ZONE_TIMEFRAME_COUNT, ZONE_HOLD_AT_E].map(value);
        let room = value(NEXT_RESISTANCE_R);
        let trends = [
            (TREND_D1, value(TREND_D1_HH_HL)),
            (TREND_W1, value(TREND_W1_HH_HL)),
        ];
        if zone.iter().any(Option::is_some)
            || room.is_some()
            || trends.iter().any(|(_, trend)| trend.is_some())
        {
            raw.facts
                .push((CONFLUENCE_FACT, confluence(at, zone, room, trends)));
        }
        if let Some(rank) = value(TIERS_ALIGNMENT_RANK) {
            let code =
                tiers_alignment_code(rank).unwrap_or_else(|| panic!("no tiers code ranks {rank}"));
            let mut tiers = view_fact(at.at);
            tiers
                .codes
                .insert(TIERS_ALIGNMENT.to_owned(), code.to_owned());
            raw.facts.push((TIERS_FACT, tiers));
        }
        match (
            value(TREND_SMA50_SLOPE_PCT),
            value(PULLBACK_VOLUME_RATIO),
            cause(HIGH52W_NEARNESS),
        ) {
            (None, None, None) => {}
            (Some(slope), Some(ratio), None) => raw.d1 = trend_lane(at.at, slope, ratio),
            (None, None, Some((_, bars))) => raw.d1 = flat_lane(at.at, bars),
            _ => panic!(
                "the SMA50 slope, the pullback volume and the 52-week row read one D1 lane: the \
                 slope and the volume together, or a short lane alone"
            ),
        }
        if let Some(catalyst) = value(CATALYST_TODAY) {
            assert_eq!(catalyst, 1.0, "a positive filing states catalyst_today = 1");
            raw.polled.push(PolledFiling {
                date: date_of(at.market, at.at),
                filing: format!("{}-catalyst", at.instrument),
                title: catalyst_title(at.market).to_owned(),
                available_at_ns: at.at - 60 * S,
            });
            raw.calendar = true;
        }
        if let Some(sigma) = value(VWAP_POSITION_SIGMA) {
            assert_eq!(sigma, 1.0, "two minutes state vwap_position_sigma = 1");
            let (open, _) = today_bounds(calendar(at.market).as_ref(), at.market, at.at)
                .expect("a session today");
            raw.m1 = vwap_lane(open);
            raw.calendar = true;
        }
        let (margin, unpublished) = (value(MARGIN_BALANCE_CHANGE_PCT), cause(FOREIGN_NET_RATIO));
        if margin.is_some() || unpublished.is_some() {
            raw.kr_flows = Some(kr_flows(
                at,
                margin,
                unpublished.map(|(_, sessions)| sessions),
            ));
        }
        raw.check(at, values, causes);
        raw
    }

    /// States the readings in `sources` for `instrument` of `market`: the RS inputs, the view's
    /// facts, the D1 and M1 lanes, the KR flows, and — where a row reads it — the market's
    /// calendar (the market's: every instrument of the supply reads it). The decision day's
    /// filings go with the instrument's disclosures ([`ScoreRaw::disclosures`]).
    pub fn apply(&self, sources: &mut Sources, market: MarketId, instrument: &str) {
        if let Some(rs) = &self.rs {
            sources.set_rs(market, instrument, rs.clone());
        }
        for (capability, fact) in &self.facts {
            sources.set_fact(market, instrument, capability, fact.clone());
        }
        if !self.d1.is_empty() {
            sources.set_bars(market, instrument, Timeframe::D1, self.d1.clone());
        }
        if !self.m1.is_empty() {
            sources.set_bars(market, instrument, Timeframe::M1, self.m1.clone());
        }
        if let Some(flows) = &self.kr_flows {
            sources.set_kr_flows(market, instrument, flows.clone());
        }
        if let Some(story) = &self.story {
            sources.set_story(market, instrument, Ok(story.clone()));
        }
        if let Some(record) = &self.grade_record {
            sources.set_grade_record(market, instrument, record.clone());
        }
        if let Some(reading) = &self.ai_reading {
            sources.set_ai_reading(market, instrument, reading.clone());
        }
        if let Some(reading) = &self.earnings {
            sources.set_earnings(market, instrument, reading.clone());
        }
        if let Some(reading) = &self.select_reading {
            sources.set_select_reading(market, instrument, reading.clone());
        }
        if self.calendar {
            sources.set_calendar(calendar(market));
        }
    }

    /// The same readings with the instrument's story run of `session` stated — `columns` its
    /// `scrin_story` fields by name, every other field absent (`ROW_ABSENT`) — and the market's
    /// calendar, which the story's freshness reads (2026-10-28: the stock grade).
    pub fn with_story(mut self, session: NaiveDate, columns: &[(&str, f64)]) -> ScoreRaw {
        self.story = Some(stock_features::sources::StoryRun {
            session,
            columns: columns
                .iter()
                .map(|(field, value)| ((*field).to_owned(), Ok(*value)))
                .collect(),
        });
        self.calendar = true;
        self
    }

    /// The same readings with the instrument's grade-fill record stated (2026-10-28).
    pub fn with_grade_record(
        mut self,
        record: stock_strategy::playbook::profile::StockGradeRecord,
    ) -> ScoreRaw {
        self.grade_record = Some(record);
        self
    }

    /// The same readings with the AI selection's reading of the instrument stated (DESK-1101 I-4;
    /// none stated = no file read for the session).
    pub fn with_ai_reading(
        mut self,
        reading: stock_strategy::playbook::ai_selection::AiReading,
    ) -> ScoreRaw {
        self.ai_reading = Some(reading);
        self
    }

    /// The same readings with the host's earnings reading of the instrument stated
    /// (OVERHAUL-1103 O-17; none stated = not read).
    pub fn with_earnings(
        mut self,
        reading: stock_strategy::playbook::earnings::EarningsReading,
    ) -> ScoreRaw {
        self.earnings = Some(reading);
        self
    }

    /// The same readings with the selection run's reading of the instrument stated (OVERHAUL-1103
    /// O-18; none stated = not read, the D3 filter refuses nothing).
    pub fn with_select_reading(
        mut self,
        reading: stock_strategy::candidate_tags::SelectReading,
    ) -> ScoreRaw {
        self.select_reading = Some(reading);
        self
    }

    /// `disclosures` with the decision day's filings the catalyst reads among its polled ones.
    pub fn disclosures(&self, mut disclosures: DisclosureSource) -> DisclosureSource {
        disclosures.polled.extend(self.polled.iter().cloned());
        disclosures
    }

    /// The self-check ([`ScoreRaw::of`], "Panics"): the layer's supply over what was built, at
    /// `at`'s instant and anchors, the instrument's disclosures the clear window's.
    fn check(&self, at: &ScoreAt<'_>, values: &[(&str, f64)], causes: &[(&str, &str, i64)]) {
        let mut sources = Sources::default();
        sources.set_disclosures(
            at.market,
            at.instrument,
            self.disclosures(clear_disclosures(at.market, at.at)),
        );
        self.apply(&mut sources, at.market, at.instrument);
        let subject = Subject {
            market: at.market,
            instrument: at.instrument.to_owned(),
            session: None,
            anchors: SubjectAnchors {
                entry_e: at.entry,
                h: at.stop,
                ..SubjectAnchors::default()
            },
            params: BTreeMap::new(),
            setup: None,
            score: None,
        };
        let supply = score_supply(&sources, &subject, at.at);
        let read = |id: &str| {
            supply
                .inputs
                .readings
                .iter()
                .find(|(stated, _)| stated.as_str() == id)
                .and_then(|(_, value)| *value)
        };
        let state = |id: &str| {
            supply
                .inputs
                .states
                .iter()
                .find(|(stated, ..)| stated.as_str() == id)
                .map(|(_, code, _)| *code)
        };
        let stated = |id: &str| {
            supply
                .stated
                .iter()
                .find(|(stated, _)| *stated == id)
                .map(|(_, reading)| reading.clone())
        };
        for &(id, value) in values {
            assert_eq!(
                (read(id), state(id)),
                (Some(value), None),
                "{} {id}: the layer reads {:?}",
                at.instrument,
                stated(id)
            );
        }
        for &(id, code, number) in causes {
            assert_eq!(
                stated(id)
                    .and_then(Result::err)
                    .map(|why| (why.code, why.value)),
                Some((code, number)),
                "{} {id}",
                at.instrument
            );
        }
        let rows: BTreeSet<&str> = match at.playbook {
            Some(playbook) => table(playbook)
                .into_iter()
                .flatten()
                .map(|row| row.id)
                .collect(),
            None => all_tables()
                .into_iter()
                .flat_map(|(_, _, rows)| rows)
                .map(|row| row.id)
                .collect(),
        };
        for id in rows {
            if !values.iter().any(|(stated, _)| *stated == id) {
                assert_eq!(
                    (read(id), state(id)),
                    (None, None),
                    "{} {id}: not stated, yet the layer reads {:?}",
                    at.instrument,
                    stated(id)
                );
            }
        }
    }
}

/// A daily or minute bar at `ts` opening and closing at `close`, its low the close, its high
/// `high`.
fn bar(ts: i64, close: i64, high: i64, volume: i64) -> Bar {
    let price = |raw: i64| Price::new(raw, 0).expect("a price");
    Bar::new(
        ts,
        price(close),
        price(high),
        price(close),
        price(close),
        volume,
    )
    .expect("a bar")
}

/// The daily bar whose end is `back` days before `at`, as held: the bar and its end.
fn daily(at: i64, back: i64, close: i64, high: i64, volume: i64) -> HeldBar {
    let end = at - back * DAY;
    (bar(end - DAY, close, high, volume), end)
}

/// An RS series of [`RS_SESSIONS`] + 1 daily bars from 1,000 to `end`, flat between: the RS
/// window's two ends.
fn rs_series(end: i64) -> Vec<Bar> {
    (0..=RS_SESSIONS)
        .map(|i| {
            let close = if i == RS_SESSIONS { end } else { 1_000 };
            bar(i64::try_from(i).expect("an index") * DAY, close, close, 1)
        })
        .collect()
}

/// The RS inputs whose rows read `market_pp` and `sector_pp` exactly (`None`: the row's host
/// cause, `INDEX_UNNAMED` / `SECTOR_UNMAPPED`): the instrument's series from 1,000 to the first
/// of a few ends `[U]` whose window return less an index's — 1,000 to where the plain ratio puts
/// it — the layer's own kernel (`stock_features::score_geometry::window_return_pct`) reads as
/// exactly `market_pp`; and three peers of one cap at the instrument's return less `sector_pp`,
/// over its own window.
fn rs_inputs(market_pp: Option<f64>, sector_pp: Option<f64>) -> RsInputs {
    let window = |bars: &[Bar]| {
        rs_window(bars, |_| true)
            .expect("a 64-bar series")
            .expect("an end")
    };
    let pct = |bars: &[Bar]| {
        let (start, end) = window(bars);
        window_return_pct(bars, start, end).expect("positive closes")
    };
    let (own, index) = match market_pp {
        None => (rs_series(3_000), None),
        Some(pp) => [3_000, 2_000, 4_000, 1_500, 5_000, 2_500, 1_250, 1_750]
            .into_iter()
            .find_map(|end| {
                let own = rs_series(end);
                let index_end = 1_000 + (10.0 * (pct(&own) - pp)).round() as i64;
                let index = (index_end > 0).then(|| rs_series(index_end))?;
                (pct(&own) - pct(&index) == pp).then_some((own, Some(index)))
            })
            .unwrap_or_else(|| panic!("no series here reads rs_3m_vs_market_pp = {pp} exactly")),
    };
    let own_pct = pct(&own);
    RsInputs {
        index: index
            .map(|index| (RS_INDEX.to_owned(), index))
            .ok_or_else(|| Missing {
                code: "INDEX_UNNAMED",
                value: 1,
                detail: "the case states no market RS".to_owned(),
            }),
        sector_peers: sector_pp
            .map(|pp| SectorPeers {
                window: window(&own),
                peers: vec![(1.0, own_pct - pp); 3],
            })
            .ok_or_else(|| Missing {
                code: "SECTOR_UNMAPPED",
                value: 1,
                detail: "the case states no sector RS".to_owned(),
            }),
        own_adjusted_d1: own,
    }
}

/// A healthy fact of the view a second before `at`, nothing stated yet.
fn view_fact(at: i64) -> FactSnapshot {
    FactSnapshot {
        capability_quality: Quality::Healthy,
        occurred_ns: at - S,
        available_ns: at - S,
        values: BTreeMap::new(),
        codes: BTreeMap::new(),
        flags: BTreeMap::new(),
    }
}

/// The `STRUCTURE.CONFLUENCE` fact of the zone, room and trend rows: a support band whose top
/// is `E` — the zone at `E` — of `zone`'s evidence, timeframes and hold; a resistance band whose
/// low is `room` R over `E` (`H` the risk's end), past the zone's reach; each trend's code
/// (`HH_HL` 1, `LH_LL` 0).
fn confluence(
    at: &ScoreAt<'_>,
    zone: [Option<f64>; 3],
    room: Option<f64>,
    trends: [(&str, Option<f64>); 2],
) -> FactSnapshot {
    let fixed = |raw: i64, scale: u8| Fixed::new(raw, scale).expect("a value");
    let mut fact = view_fact(at.at);
    if zone.iter().any(Option::is_some) {
        let [Some(evidence), Some(timeframes), Some(hold)] = zone else {
            panic!("the zone at E's three rows read one band: state them together");
        };
        let e = at.entry.expect("the zone at E reads the draft's E");
        fact.values
            .insert("sup1_lo".to_owned(), fixed(e.raw() - 100, e.scale()));
        fact.values.insert("sup1_hi".to_owned(), e);
        fact.values
            .insert("sup1_evidence_n".to_owned(), fixed(evidence as i64, 0));
        fact.values.insert(
            "sup1_hold".to_owned(),
            fixed((hold * 1_000.0).round() as i64, 3),
        );
        fact.codes.insert(
            "sup1_tfs".to_owned(),
            ["W1", "D1", "H1", "M15", "M5"][..timeframes as usize].join("+"),
        );
    }
    if let Some(room) = room {
        let e = at.entry.expect("the room reads the draft's E");
        let h = at.stop.expect("the room in R reads the draft's H");
        let low = e.raw() + ((e.raw() - h.raw()) as f64 * room).round() as i64;
        fact.values
            .insert("res1_lo".to_owned(), fixed(low, e.scale()));
        fact.values
            .insert("res1_hi".to_owned(), fixed(low + 100, e.scale()));
        fact.values
            .insert("res1_evidence_n".to_owned(), fixed(1, 0));
    }
    for (key, trend) in trends {
        if let Some(trend) = trend {
            let code = if trend == 1.0 {
                "HH_HL"
            } else if trend == 0.0 {
                "LH_LL"
            } else {
                panic!("a trend row reads 1 or 0, not {trend}")
            };
            fact.codes.insert(key.to_owned(), code.to_owned());
        }
    }
    fact
}

/// The D1 lane of `trend_sma50_slope_pct` = `slope` and `pullback_volume_ratio` = `ratio` at
/// `at` (`stock_features::score_geometry::sma50_slope`, `score_inputs::pullback_volume_ratio`):
/// 100 bars closing at 1,600, the last 20 at `1,600 + 40 × slope` — the SMA50 1,600 twenty
/// sessions ago, `1,600 + 16 × slope` now — whose one confirmed swing high is bar 60's 2,080
/// high (30 % over its close, past the 4 % reversal), its volume 100 through it and
/// `100 × ratio` after it. Short of the 253 bars the 52-week row reads, and every close far
/// under a case's `E` (no breakout day).
fn trend_lane(at: i64, slope: f64, ratio: f64) -> Vec<HeldBar> {
    const BARS: i64 = 100;
    const SPIKE: i64 = 60;
    let late = 1_600 + (40.0 * slope).round() as i64;
    let after = (100.0 * ratio).round() as i64;
    (0..BARS)
        .map(|i| {
            let close = if i >= BARS - 20 { late } else { 1_600 };
            let high = if i == SPIKE { 2_080 } else { close };
            let volume = if i > SPIKE { after } else { 100 };
            daily(at, BARS - i, close, high, volume)
        })
        .collect()
}

/// `bars` flat daily bars at 1,600: short of the 52-week row's 253 (`D1_HISTORY_SHORT`, its
/// number the bars held) and of the SMA50 slope's 70, without a swing high.
fn flat_lane(at: i64, bars: i64) -> Vec<HeldBar> {
    (0..bars)
        .map(|i| daily(at, bars - i, 1_600, 1_600, 100))
        .collect()
}

/// The session's first two minutes from `open_ns`, closing 100 then 102 on one share each —
/// VWAP 101, σ 1, the last close 102: `vwap_position_sigma` = 1.
fn vwap_lane(open_ns: i64) -> Vec<HeldBar> {
    [(0, 100), (1, 102)]
        .into_iter()
        .map(|(minute, close)| {
            let ts = open_ns + minute * 60 * S;
            (bar(ts, close, close, 1), ts + 60 * S)
        })
        .collect()
}

/// The KR flow books' answers of `margin_pct` (`margin_balance_change_pct`: the newest trade
/// date's 10,000 shares grown by it over the one before) and `unpublished` (the investor window's
/// sessions, none covered: `FLOW_NOT_PUBLISHED`); the rest not read, the layer's own default.
fn kr_flows(at: &ScoreAt<'_>, margin_pct: Option<f64>, unpublished: Option<i64>) -> KrFlows {
    let today = date_of(at.market, at.at);
    let day = |back: u64| today.checked_sub_days(Days::new(back)).expect("a date");
    let not_read = || {
        Err((
            "FEATURES_NOT_READ",
            "the case states no feature row".to_owned(),
        ))
    };
    KrFlows {
        investor: unpublished.map_or(InvestorFlow::NotRead, |sessions| {
            InvestorFlow::NotPublished {
                sessions: (1..=sessions.unsigned_abs()).rev().map(day).collect(),
            }
        }),
        program_net: not_read(),
        program_traded: not_read(),
        short_qty: not_read(),
        short_volume: not_read(),
        margin: margin_pct.map_or(MarginBalances::NotRead, |pct| {
            let point = |deal_date, balance_qty| MarginPoint {
                deal_date,
                revision: 0,
                available_ns: at.at - DAY,
                balance_qty: Some(balance_qty),
            };
            MarginBalances::Read {
                sessions: vec![day(3), day(2)],
                points: vec![
                    point(day(3), 10_000),
                    point(day(2), 10_000 + (100.0 * pct).round() as i64),
                ],
            }
        }),
    }
}

/// A positive filing of `market` (`stock_strategy::disclosure::classify`): a KR supply contract,
/// a US 8-K item 1.01.
fn catalyst_title(market: MarketId) -> &'static str {
    match market {
        MarketId::Kr => "단일판매ㆍ공급계약체결",
        MarketId::Us => "8-K:1.01,9.01",
    }
}

/// The market's calendar a score row reads: KR every weekday of 2026's second half open, the US
/// the NYSE rules.
fn calendar(market: MarketId) -> Arc<dyn MarketCalendar + Send + Sync> {
    match market {
        MarketId::Kr => {
            let first = NaiveDate::from_ymd_opt(2026, 6, 1).expect("a date");
            let last = NaiveDate::from_ymd_opt(2026, 12, 31).expect("a date");
            let open = first
                .iter_days()
                .take_while(|day| *day <= last)
                .filter(|day| day.weekday().num_days_from_monday() < 5)
                .collect();
            Arc::new(
                TradingDaySet::kr(open, (first, last), "entry-gate-score-v1").expect("a calendar"),
            )
        }
        MarketId::Us => Arc::new(UsRuleCalendar::nyse("entry-gate-score-v1").expect("the rules")),
    }
}
