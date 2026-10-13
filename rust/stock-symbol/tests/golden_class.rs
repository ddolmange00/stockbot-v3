//! Golden: the class record — what kind of security an id is.
//!
//! Products and shares share one ledger, so the class is a stated fact with a
//! window and a source, it survives the lake round trip, and it never answers a
//! ticker query.

mod common;

use common::{DAY, Draft, TempRoot, day, id};
use stock_domain::market::MarketId;
use stock_symbol::SymbolError;
use stock_symbol::arrow_io::{self, CommitLedger};
use stock_symbol::class::{CLASS_NAMESPACE, InstrumentClass};
use stock_symbol::event::{Alias, EventKind, RecordKind};
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{Resolution, ResolveQuery, Resolver};
use stock_symbol::venue::Venue;

/// A share and a fund, each listed and classified.
fn ledger() -> SymbolMaster {
    let samsung = id(MarketId::Kr, 0);
    let kodex = id(MarketId::Kr, 1);
    SymbolMaster::replay(vec![
        Draft::listed("krx-005930", &samsung, Venue::Krx, "005930", day(0)).build(),
        Draft::class("class-005930", &samsung, InstrumentClass::Stock, day(0)).build(),
        Draft::listed("krx-069500", &kodex, Venue::Krx, "069500", day(0)).build(),
        Draft::class("class-069500", &kodex, InstrumentClass::Etf, day(0)).build(),
    ])
    .expect("replays")
}

#[test]
fn a_class_is_stated_per_id_and_enumerable() {
    let master = ledger();
    let samsung = id(MarketId::Kr, 0);
    let kodex = id(MarketId::Kr, 1);
    assert_eq!(
        master.instrument_classes("kis", &kodex, day(1)),
        vec![InstrumentClass::Etf]
    );
    assert_eq!(
        master.instruments_of_class("kis", InstrumentClass::Stock, day(1)),
        vec![samsung.clone()]
    );
    assert!(InstrumentClass::Stock.is_stock());
    for class in InstrumentClass::ALL {
        if class != InstrumentClass::Stock {
            assert!(!class.is_stock(), "{class}");
        }
        assert_eq!(InstrumentClass::from_code(class.code()).ok(), Some(class));
    }
    // The KR listed vehicles from the KIS master groups RT/IF/DR/FS/MF.
    assert_eq!(
        [
            InstrumentClass::Reit,
            InstrumentClass::InfraFund,
            InstrumentClass::DepositaryReceipt,
            InstrumentClass::ForeignShare,
            InstrumentClass::InvestmentCompany,
        ]
        .map(InstrumentClass::code),
        [
            "REIT",
            "INFRA_FUND",
            "DR",
            "FOREIGN_SHARE",
            "INVESTMENT_COMPANY"
        ]
    );
    // Before the window, and under another provider, nothing is stated —
    // unstated is an empty answer, never a default class.
    assert!(master.instrument_classes("kis", &kodex, day(-1)).is_empty());
    assert!(
        master
            .instrument_classes("other", &kodex, day(1))
            .is_empty()
    );
}

#[test]
fn a_class_code_never_resolves_as_a_ticker() {
    let master = ledger();
    for query in [
        ResolveQuery::any_venue("kis", "ETF", day(1)),
        ResolveQuery::any_venue("kis", "STOCK", day(1)),
        ResolveQuery::at_venue("kis", Venue::Krx, "ETF", day(1)),
    ] {
        assert_eq!(master.resolve(&query), Resolution::Unknown);
    }
    // And the listing still resolves to exactly one id: the class record of the
    // same instrument is not a second window.
    assert_eq!(
        master
            .resolve(&ResolveQuery::any_venue("kis", "069500", day(1)))
            .instrument(),
        Some(&id(MarketId::Kr, 1))
    );
}

#[test]
fn two_classes_at_one_instant_are_reported_not_picked() {
    let kodex = id(MarketId::Kr, 1);
    let master = SymbolMaster::replay(vec![
        Draft::class("a", &kodex, InstrumentClass::Etf, day(0)).build(),
        Draft::class("b", &kodex, InstrumentClass::Etn, day(0)).build(),
    ])
    .expect("replays");
    assert_eq!(
        master.instrument_classes("kis", &kodex, day(1)),
        vec![InstrumentClass::Etf, InstrumentClass::Etn]
    );
}

#[test]
fn a_class_record_is_validated_like_any_alias() {
    let kodex = id(MarketId::Kr, 1);
    // Closing a class needs an end.
    let err = Draft::class("x", &kodex, InstrumentClass::Etf, day(0))
        .kind(EventKind::Declassified)
        .try_build()
        .expect_err("an open DECLASSIFIED is refused");
    assert!(
        matches!(&err, SymbolError::InvalidField { field, .. } if *field == "valid_to_ns"),
        "{err:?}"
    );
    // A listing kind cannot carry a class alias, nor a class kind a ticker.
    assert!(
        Draft::class("x", &kodex, InstrumentClass::Etf, day(0))
            .kind(EventKind::Listed)
            .try_build()
            .is_err()
    );
    assert!(
        Draft::listed("x", &kodex, Venue::Krx, "069500", day(0))
            .kind(EventKind::Classified)
            .try_build()
            .is_err()
    );
    // The wire form has one namespace and the class vocabulary.
    assert_eq!(
        Alias::from_wire(RecordKind::Class, CLASS_NAMESPACE, "ETN").expect("parses"),
        Alias::Class {
            class: InstrumentClass::Etn
        }
    );
    assert!(Alias::from_wire(RecordKind::Class, "KRX", "ETF").is_err());
    // REIT is a class since c8157ba84 (record marks RT/IF/DR/FS/MF); a word that is none is refused.
    assert!(
        Alias::from_wire(RecordKind::Class, CLASS_NAMESPACE, "REIT").expect("a class")
            == Alias::Class {
                class: InstrumentClass::Reit
            }
    );
    assert!(Alias::from_wire(RecordKind::Class, CLASS_NAMESPACE, "WARRANT").is_err());
    assert!(Alias::from_wire(RecordKind::Class, CLASS_NAMESPACE, " ETF").is_err());
}

#[test]
fn class_records_survive_the_lake_round_trip() {
    let root = TempRoot::new("class-arrow");
    let master = ledger();
    let mut events = master.events().to_vec();
    let kodex = id(MarketId::Kr, 1);
    events.push(
        Draft::class("class-069500-end", &kodex, InstrumentClass::Etf, day(0))
            .kind(EventKind::Declassified)
            .revision(1)
            .until(day(30))
            .ingested(day(30))
            .build(),
    );
    arrow_io::commit(&CommitLedger {
        root: root.path(),
        market: MarketId::Kr,
        period: "2026",
        events: &events,
        writer_id: "golden",
        source_revisions: &["universe@1".to_string()],
        expected_prev: 0,
    })
    .expect("commits");
    let read = arrow_io::read(root.path(), MarketId::Kr, "2026").expect("reads");
    assert_eq!(read.events.len(), events.len());
    let reloaded = SymbolMaster::replay(read.events).expect("replays");
    assert_eq!(
        reloaded.instrument_classes("kis", &kodex, day(29)),
        vec![InstrumentClass::Etf]
    );
    assert!(
        reloaded
            .instrument_classes("kis", &kodex, day(30) + DAY)
            .is_empty(),
        "the closed class window states nothing after its end"
    );
}
