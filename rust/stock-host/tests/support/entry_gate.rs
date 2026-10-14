//! The gate table's inputs of a planner test (`plan::GateInput`, S6 E4a): the tables the runtime
//! boots, and the feature layer's inputs of the drafts' instruments, read off the facts the test
//! states — each the same datum in the layer's shape: the quote, the last market event, the
//! account's broker truth (its rows, else one `MATCHED` answer around the instant for each fresh
//! instrument), the quote age limit, the market's sessions, and a disclosure feed that shows the
//! A11 window clear (KR: an admissible snapshot's empty list; the US: an SEC receipt over it).
//!
//! A test of VI, A16 or A11 states the scenario at the input level too ([`Raw`]: [`vi_source`],
//! [`designation_source`], [`disclosure_source`] — the answers that verdict is read from), so the
//! gate's columns and the planner's wording read one scenario; a test that leaves them unstated
//! reads none (VI and A16 unknown, which pass) and the clear disclosure feed.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::{Days, NaiveDate};
use stock_data::calendar::session::{local_datetime, market_tz};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;
use stock_features::{
    DesignationSource, DisclosureFeed, DisclosureSource, QuoteObservation, SecReceipt, Sources,
    TruthStamp, ViObservation, ViObserved, ViSource,
};
use stock_host::composition::disclosure::DisclosureGate;
use stock_host::composition::plan::{DesignationGate, Judgment, PlanAccount, PlanMarket};
use stock_host::composition::vi::{ViState, ViUnknown};
use stock_strategy::accumulate::thesis::Disclosure;
use stock_strategy::accumulate::{Feed, Input};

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
    match &account.broker_truth {
        Some(rows) => sources.set_broker_truth(rows.iter().map(|(instrument, stamp)| {
            (
                of,
                instrument.clone(),
                TruthStamp {
                    state: stamp.state.clone(),
                    observed_ns: stamp.observed_at_ns,
                    valid_until_ns: stamp.valid_until_ns,
                },
            )
        })),
        None => sources.set_broker_truth(account.fresh_instruments.iter().map(|instrument| {
            (
                of,
                instrument.clone(),
                TruthStamp {
                    state: "MATCHED".to_owned(),
                    observed_ns: at - S,
                    valid_until_ns: at + 60 * S,
                },
            )
        })),
    }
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
        sources.set_disclosures(of, instrument, disclosures);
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

/// The raw answers each instrument's stated verdicts are read from ([`vi_source`],
/// [`designation_source`], [`disclosure_source`]) — for a case that states its scenario as the
/// verdicts of its facts.
pub fn raw_of(market: &PlanMarket, at: i64) -> Raw {
    let mut raw = Raw::default();
    for (instrument, facts) in &market.instruments {
        if let Some(vi) = vi_source(facts.vi, at) {
            raw.vi.insert(instrument.clone(), vi);
        }
        if let Some(designation) = designation_source(&facts.designation) {
            raw.designation.insert(instrument.clone(), designation);
        }
        raw.disclosures.insert(
            instrument.clone(),
            disclosure_source(&facts.disclosure, facts.market, at),
        );
    }
    raw
}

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
        DesignationGate::Clear { .. } => Some(DesignationSource::Fields([Some(0.0); 5])),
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
