//! `symbols us-link` (DAT-30 ⓓ) on fixtures: a same-issuer hand-over folds the
//! history-minted id into the bootstrap id; a cross-issuer row, a live old id
//! and a non-acted verdict do not.

use chrono::NaiveDate;
use stock_migrate::us_link::{LinkRow, derive, parse_links};
use stock_symbol::class::InstrumentClass;
use stock_symbol::event::{Alias, EventKind, ListingEvent, NewListingEvent};
use stock_symbol::id::CanonicalId;
use stock_symbol::master::SymbolMaster;
use stock_symbol::resolver::{ResolveQuery, Resolver};
use stock_symbol::venue::{IssuerScheme, SecurityScheme, Venue};

fn d(s: &str) -> NaiveDate {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
}

fn ns(s: &str) -> i64 {
    d(s).and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_nanos_opt()
        .unwrap()
}

fn id(n: u32) -> CanonicalId {
    CanonicalId::parse(format!("US-{n:09}")).unwrap()
}

#[allow(clippy::too_many_arguments)]
fn ev(
    event_id: &str,
    kind: EventKind,
    n: u32,
    provider: &str,
    alias: Alias,
    from: &str,
    to: Option<&str>,
) -> ListingEvent {
    let at = ns(from);
    ListingEvent::new(NewListingEvent {
        event_id: event_id.into(),
        revision: 0,
        kind,
        instrument: id(n),
        provider_id: provider.into(),
        alias,
        valid_from_ns: at,
        valid_to_ns: to.map(ns),
        source_id: "fixture".into(),
        source_revision: "fixture".into(),
        occurred_at_ns: at,
        available_at_ns: at,
        ingested_at_ns: ns("2026-10-07"),
        supersedes: None,
    })
    .unwrap()
}

fn venue(t: &str) -> Alias {
    Alias::Venue {
        venue: Venue::Nys,
        provider_symbol: t.into(),
    }
}

fn cik(c: &str) -> Alias {
    Alias::Issuer {
        scheme: IssuerScheme::SecCik,
        issuer_code: c.into(),
    }
}

fn figi(f: &str) -> Alias {
    Alias::Security {
        scheme: SecurityScheme::FigiShareClass,
        security_code: f.into(),
    }
}

fn stock() -> Alias {
    Alias::Class {
        class: InstrumentClass::Stock,
    }
}

/// OKE: history id 12077 (2016 .. 2026-09-02, old FIGI, CIK 1039684, class open) and the bootstrap
/// id 4088 (new FIGI and CIK from 2026-10-01, listing from 10-01, bootstrap listing and class 10-02).
/// `other_cik` gives the bootstrap id another issuer; `old_lives` keeps 12077 listed as OKEW after.
fn master(other_cik: bool, old_lives: bool) -> SymbolMaster {
    let mut events = vec![
        ev(
            "h:oke",
            EventKind::Listed,
            12077,
            "kis",
            venue("OKE"),
            "2016-01-01",
            Some("2026-09-02"),
        ),
        ev(
            "h:oke:cik",
            EventKind::IssuerMapped,
            12077,
            "sec",
            cik("0001039684"),
            "2016-01-01",
            Some("2026-09-02"),
        ),
        ev(
            "h:oke:figi",
            EventKind::SecurityMapped,
            12077,
            "openfigi",
            figi("BBG001S5TWK1"),
            "2016-01-01",
            Some("2026-09-02"),
        ),
        ev(
            "h:oke:class",
            EventKind::Classified,
            12077,
            "kis",
            stock(),
            "2016-01-01",
            None,
        ),
        ev(
            "h:new",
            EventKind::Listed,
            4088,
            "kis",
            venue("OKE"),
            "2026-10-01",
            Some("2026-10-02"),
        ),
        ev(
            "h:new:cik",
            EventKind::IssuerMapped,
            4088,
            "sec",
            cik(if other_cik {
                "0002115436"
            } else {
                "0001039684"
            }),
            "2026-10-01",
            None,
        ),
        ev(
            "h:new:figi",
            EventKind::SecurityMapped,
            4088,
            "openfigi",
            figi("BBG024TZWVS6"),
            "2026-10-01",
            None,
        ),
        ev(
            "bootstrap:OKE",
            EventKind::Listed,
            4088,
            "kis",
            venue("OKE"),
            "2026-10-02",
            None,
        ),
        ev(
            "bootstrap:OKE:class",
            EventKind::Classified,
            4088,
            "kis",
            stock(),
            "2026-10-02",
            None,
        ),
    ];
    if old_lives {
        events.push(ev(
            "h:okew",
            EventKind::Listed,
            12077,
            "kis",
            venue("OKEW"),
            "2026-09-02",
            None,
        ));
    }
    SymbolMaster::replay(events).unwrap()
}

fn row(verdict: &str) -> LinkRow {
    LinkRow {
        ticker: "OKE".into(),
        old_id: "US-000012077".into(),
        new_id: "US-000004088".into(),
        old_end: d("2026-09-02"),
        new_start: d("2026-10-01"),
        verdict: verdict.into(),
        evidence_at_ns: ns("2026-10-08"),
        ..LinkRow::default()
    }
}

fn who(m: &SymbolMaster, t: &str, at: &str) -> Option<String> {
    m.resolve(&ResolveQuery::any_venue("kis", t, ns(at)))
        .instrument()
        .map(|i| i.as_str().to_string())
}

fn rebuilt(master: &SymbolMaster, events: &[ListingEvent]) -> SymbolMaster {
    let mut all = master.events().to_vec();
    all.extend(events.iter().cloned());
    SymbolMaster::replay(all).unwrap()
}

#[test]
fn a_same_issuer_hand_over_folds_into_the_bootstrap_id() {
    let master = master(false, false);
    assert_eq!(
        who(&master, "OKE", "2026-09-15"),
        None,
        "the month between the sightings"
    );
    let (events, report) = derive(&[row("LINK")], &master).unwrap();
    assert!(
        report.check_failures.is_empty(),
        "{:?}",
        report.check_failures
    );
    assert_eq!(events.len(), 4);
    assert!(
        events
            .iter()
            .all(|e| e.kind() == EventKind::MappingCorrected && e.instrument() == &id(4088))
    );
    let m = rebuilt(&master, &events);
    for at in [
        "2016-01-04",
        "2020-06-01",
        "2026-09-15",
        "2026-10-01",
        "2026-10-05",
    ] {
        assert_eq!(who(&m, "OKE", at), Some("US-000004088".into()), "{at}");
    }
    assert!(
        m.listings_of(&id(12077)).is_empty(),
        "the dead id keeps no window"
    );
    // The CIK covers the old years and the former gap, the old FIGI keeps its end.
    assert_eq!(
        m.issuer_instruments("sec", IssuerScheme::SecCik, "0001039684", ns("2026-09-15")),
        vec![id(4088)]
    );
    assert_eq!(
        m.security_instruments(
            "openfigi",
            SecurityScheme::FigiShareClass,
            "BBG001S5TWK1",
            ns("2020-06-01")
        ),
        vec![id(4088)]
    );
    assert!(
        m.security_instruments(
            "openfigi",
            SecurityScheme::FigiShareClass,
            "BBG001S5TWK1",
            ns("2026-09-15")
        )
        .is_empty()
    );
    // The open class statement is trimmed where the bootstrap's starts: one class at any instant.
    assert_eq!(
        m.instrument_classes("kis", &id(4088), ns("2026-10-05"))
            .len(),
        1
    );
    assert_eq!(
        m.instrument_classes("kis", &id(4088), ns("2020-06-01"))
            .len(),
        1
    );
    assert!(
        report
            .moved
            .iter()
            .any(|l| l.contains("SEC_CIK") && l.ends_with("(filled)"))
    );
    assert!(
        report
            .moved
            .iter()
            .any(|l| l.contains("INSTRUMENT_CLASS") && l.ends_with("(trimmed)"))
    );
    assert!(
        report
            .moved
            .iter()
            .any(|l| l.contains("FIGI_SHARE_CLASS") && l.ends_with("(kept)"))
    );
    // Deterministic.
    assert_eq!(
        derive(&[row("LINK")], &master).unwrap().1.events_sha256,
        report.events_sha256
    );
}

#[test]
fn across_issuers_only_a_decided_row_links() {
    let master = master(true, false);
    assert!(
        derive(&[row("LINK")], &master).is_err(),
        "LINK needs a shared CIK"
    );
    let (events, report) = derive(&[row("LINK_DECIDED")], &master).unwrap();
    assert!(!events.is_empty() && report.check_failures.is_empty());
}

#[test]
fn a_live_old_id_is_never_folded() {
    let err = derive(&[row("LINK")], &master(false, true)).unwrap_err();
    assert!(err.to_string().contains("still listed"), "{err}");
}

#[test]
fn a_survivor_listed_beside_the_old_id_is_a_merger() {
    // CVCY (the survivor) traded beside the old CWBC, then took its ticker.
    let mut events = master(false, false).events().to_vec();
    events.push(ev(
        "h:cvcy",
        EventKind::Listed,
        4088,
        "kis",
        venue("OKEX"),
        "2016-01-01",
        Some("2026-09-02"),
    ));
    let master = SymbolMaster::replay(events).unwrap();
    let err = derive(&[row("LINK")], &master).unwrap_err();
    assert!(err.to_string().contains("a merger"), "{err}");
    // A decision about issuers does not lift it; only the explicit override does.
    assert!(derive(&[row("LINK_DECIDED")], &master).is_err());
    let mut decided = row("LINK_DECIDED");
    decided.override_reason = "side_by_side:lead 2026-10-08 fixture".into();
    let (events, report) = derive(&[decided], &master).unwrap();
    assert!(!events.is_empty(), "{:?}", report.check_failures);
}

#[test]
fn other_verdicts_are_reported_and_write_nothing() {
    let master = master(true, false);
    let mut cut = row("CUT");
    cut.cut_date = "2026-09-29".into();
    let (events, report) = derive(&[row("CANDIDATE_LINK"), cut], &master).unwrap();
    assert!(events.is_empty());
    assert_eq!(report.not_linked["CANDIDATE_LINK"].len(), 1);
    assert!(report.not_linked["CUT"][0].contains("cut=2026-09-29"));
}

#[test]
fn the_evidence_file_parses_quoted_fields() {
    let text = "ticker,old_id,new_id,shared_cik,old_end,new_start,verdict,cut_date,reason,evidence_at_ns\n\
        FWONK,US-000013889,US-000002252,0000869614;0001560385,2023-08-02,2023-09-01,LINK,,\"same CIK a,b; \"\"x\"\"\",1791400000000000000\n";
    let with_override = format!(
        "{}\n{}",
        text.lines().next().unwrap().to_string() + ",override",
        text.lines().nth(1).unwrap().to_string() + ",side_by_side:why"
    );
    assert_eq!(
        parse_links(&with_override).unwrap()[0].override_reason,
        "side_by_side:why"
    );
    let rows = parse_links(text).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].reason, "same CIK a,b; \"x\"");
    assert_eq!(rows[0].new_start, d("2023-09-01"));
    assert_eq!(rows[0].evidence_at_ns, 1_791_400_000_000_000_000);
}
