//! Cash-dividend events (`stock_data::adjust::dividends`, `plan/DAT.md` DAT-13): the KR ex-date on
//! the exchange calendar (T+2, the year-end holiday), the latest row of a source, agreement and
//! conflict across sources, and what a reader cannot know yet.

use chrono::{Datelike, NaiveDate, Weekday};
use stock_data::adjust::{
    Agreement, AsOf, Cash, ExDateBasis, Knowable, RawAction, ReplayMode, dividend_events,
    kr_ex_date,
};
use stock_domain::canonical::{CorporateActionKind, date32_from_iso};
use stock_domain::market::MarketId;
use stock_domain::quality::Quality;

fn d(iso: &str) -> i32 {
    date32_from_iso(iso).expect("date")
}

/// Weekdays open except the listed holidays, known 2024-11-01 ..= 2027-01-31.
fn calendar(holidays: &'static [&'static str]) -> impl Fn(NaiveDate) -> Option<bool> {
    move |date: NaiveDate| {
        let first = NaiveDate::from_ymd_opt(2024, 11, 1).unwrap();
        let last = NaiveDate::from_ymd_opt(2027, 1, 31).unwrap();
        if date < first || date > last {
            return None;
        }
        let iso = date.format("%Y-%m-%d").to_string();
        Some(
            !matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
                && !holidays.contains(&iso.as_str()),
        )
    }
}

const KR_HOLIDAYS: &[&str] = &[
    "2024-12-25",
    "2024-12-31",
    "2025-01-01",
    "2026-12-25",
    "2026-12-31",
];

struct Row {
    id: &'static str,
    instrument: &'static str,
    source: &'static str,
    ex: Option<&'static str>,
    record: Option<&'static str>,
    cash: Option<(i64, u8, &'static str)>,
    knowable: Knowable,
    ingested: i64,
}

fn row(id: &'static str, source: &'static str) -> Row {
    Row {
        id,
        instrument: "KR-000000001",
        source,
        ex: None,
        record: None,
        cash: None,
        knowable: Knowable::At(1),
        ingested: 1,
    }
}

impl Row {
    fn build(self) -> RawAction {
        RawAction {
            action_row_id: format!("{}:DIVIDEND:r0", self.id),
            action_id: self.id.to_string(),
            instrument_id: self.instrument.to_string(),
            kind: CorporateActionKind::Dividend,
            ex_date: self.ex.map(d),
            record_date: self.record.map(d),
            ratio: None,
            cash: self.cash.map(|(raw, scale, currency)| Cash {
                raw,
                scale,
                currency: currency.to_string(),
            }),
            knowable: self.knowable,
            ingested_at_ns: self.ingested,
            source_id: self.source.to_string(),
            source_revision: format!("{}:rev", self.source),
            revision: 0,
            supersedes: None,
            quality: Quality::Healthy,
        }
    }
}

fn now(market_date: &str) -> AsOf {
    AsOf {
        at_ns: i64::MAX - 1,
        market_date: d(market_date),
        mode: ReplayMode::Delivery,
    }
}

#[test]
fn the_kr_ex_date_is_the_session_before_the_settlement_session() {
    let open = calendar(KR_HOLIDAYS);
    // A record date on a session: the session before it.
    assert_eq!(kr_ex_date(&open, d("2026-09-30")), Ok(d("2026-09-29")));
    // Monday record date: the Friday before.
    assert_eq!(kr_ex_date(&open, d("2026-11-02")), Ok(d("2026-10-30")));
    // Year-end: 12-31 is closed, so settlement is 12-30 (Mon) and the ex-date 12-27 (Fri) —
    // KRX 2024 배당락일. Taking the session before the record date alone would give 12-30.
    assert_eq!(kr_ex_date(&open, d("2024-12-31")), Ok(d("2024-12-27")));
    // A record date on a weekend.
    assert_eq!(kr_ex_date(&open, d("2026-10-31")), Ok(d("2026-10-29")));
    // Beyond the calendar: unknown, not guessed.
    let err = kr_ex_date(&open, d("2027-06-30")).unwrap_err();
    assert!(err.contains("does not reach"), "{err}");
}

#[test]
fn a_source_keeps_its_latest_row_and_sources_must_agree() {
    let open = calendar(KR_HOLIDAYS);
    let rows = vec![
        // The depository first lists the record date with no amount, then fills it in.
        Row {
            record: Some("2026-09-30"),
            ingested: 10,
            ..row("ksd:a", "kis_ksd")
        }
        .build(),
        Row {
            record: Some("2026-09-30"),
            cash: Some((361, 0, "KRW")),
            ingested: 20,
            ..row("ksd:b", "kis_ksd")
        }
        .build(),
        // DART states the same amount.
        Row {
            record: Some("2026-09-30"),
            cash: Some((361, 0, "KRW")),
            knowable: Knowable::NextSessionAfter(d("2026-07-30")),
            ingested: 5,
            ..row("dart:x", "dart_ds005")
        }
        .build(),
    ];
    let read = dividend_events(&rows, MarketId::Kr, &now("2026-10-07"), &open);
    assert_eq!(read.superseded, 1);
    let [event] = read.events.as_slice() else {
        panic!("{:?}", read.events)
    };
    assert_eq!(event.agreement, Agreement::Agreed);
    assert_eq!(
        (event.ex_date, event.ex_date_basis),
        (
            Some(d("2026-09-29")),
            Some(ExDateBasis::RecordDateSettlement)
        )
    );
    assert_eq!(
        event.cash.as_ref().map(|c| (c.raw, c.currency.as_str())),
        Some((361, "KRW"))
    );
    assert_eq!(event.sources, ["dart_ds005", "kis_ksd"]);
    assert_eq!(event.rows, ["dart:x:DIVIDEND:r0", "ksd:b:DIVIDEND:r0"]);
    assert_eq!(event.blank_reason, None);

    // DART says 360: conflicted, no amount chosen — the ex-date (from the agreed record date) stays.
    let mut rows = rows;
    rows[2].cash = Some(Cash {
        raw: 3600,
        scale: 1,
        currency: "KRW".into(),
    });
    let read = dividend_events(&rows, MarketId::Kr, &now("2026-10-07"), &open);
    let event = &read.events[0];
    assert_eq!(
        event.agreement,
        Agreement::Conflicted {
            fields: vec!["cash".into()]
        }
    );
    assert_eq!(
        (event.cash.clone(), event.ex_date),
        (None, Some(d("2026-09-29")))
    );
    // The same value at another scale is the same amount.
    rows[2].cash = Some(Cash {
        raw: 3610,
        scale: 1,
        currency: "KRW".into(),
    });
    let read = dividend_events(&rows, MarketId::Kr, &now("2026-10-07"), &open);
    assert_eq!(read.events[0].agreement, Agreement::Agreed);
}

#[test]
fn what_is_not_knowable_yet_is_not_read_and_unknowns_say_why() {
    let open = calendar(KR_HOLIDAYS);
    let rows = vec![
        // Filed today (date-only): readable from the next session.
        Row {
            record: Some("2026-12-31"),
            cash: Some((1444, 0, "KRW")),
            knowable: Knowable::NextSessionAfter(d("2026-10-07")),
            ..row("dart:today", "dart_ds005")
        }
        .build(),
        // No amount yet.
        Row {
            record: Some("2026-11-16"),
            ..row("ksd:c", "kis_ksd")
        }
        .build(),
        // Beyond the calendar.
        Row {
            record: Some("2027-03-31"),
            cash: Some((100, 0, "KRW")),
            ..row("ksd:d", "kis_ksd")
        }
        .build(),
        // No record date: no key.
        Row {
            cash: Some((100, 0, "KRW")),
            ..row("ksd:e", "kis_ksd")
        }
        .build(),
    ];
    let read = dividend_events(&rows, MarketId::Kr, &now("2026-10-07"), &open);
    assert_eq!(read.without_key_date, 1);
    let by_record: Vec<(Option<i32>, Option<i32>, Option<String>)> = read
        .events
        .iter()
        .map(|e| (e.record_date, e.ex_date, e.blank_reason.clone()))
        .collect();
    assert_eq!(
        by_record,
        vec![
            (
                Some(d("2026-11-16")),
                Some(d("2026-11-13")),
                Some("the per-share amount is not stated yet".into())
            ),
            (
                Some(d("2027-03-31")),
                None,
                Some("ex-date not placed: the exchange calendar does not reach 2027-03-31".into())
            ),
        ]
    );
    // The next session reads the DART filing.
    let read = dividend_events(&rows, MarketId::Kr, &now("2026-10-08"), &open);
    assert!(
        read.events
            .iter()
            .any(|e| e.ex_date == Some(d("2026-12-29")))
    );
}

#[test]
fn us_events_key_on_the_stated_ex_date() {
    let open = |_: NaiveDate| None;
    let us = |r: Row| {
        Row {
            instrument: "US-000000001",
            ..r
        }
        .build()
    };
    let rows = vec![
        us(Row {
            ex: Some("2026-11-06"),
            record: Some("2026-11-09"),
            cash: Some((26, 2, "USD")),
            ..row("massive:1", "massive_ca")
        }),
        us(Row {
            ex: Some("2026-11-06"),
            ..row("tiingo:1", "tiingo_actions")
        }),
        us(Row {
            ex: Some("2026-11-06"),
            record: Some("2026-11-10"),
            ..row("kis:1", "kis_us_rights")
        }),
        us(Row {
            ex: Some("2027-02-05"),
            ..row("tiingo:2", "tiingo_actions")
        }),
    ];
    let read = dividend_events(&rows, MarketId::Us, &now("2026-10-07"), &open);
    let [nov, feb] = read.events.as_slice() else {
        panic!("{:?}", read.events)
    };
    assert_eq!(
        nov.agreement,
        Agreement::Conflicted {
            fields: vec!["record_date".into()]
        }
    );
    assert_eq!(
        (nov.ex_date, nov.ex_date_basis),
        (Some(d("2026-11-06")), Some(ExDateBasis::Stated))
    );
    assert_eq!(nov.cash.as_ref().map(|c| (c.raw, c.scale)), Some((26, 2)));
    assert_eq!(feb.agreement, Agreement::SingleSource);
    assert_eq!(
        feb.blank_reason.as_deref(),
        Some("the per-share amount is not stated yet")
    );
}

/// VISN 2026-08 (fact-check 2026-10-10): Massive stated the $5 special
/// dividend with its record date as the ex-date (08-17); the fact-check is
/// revision 1 of that row, ex-date 08-28. Read apart, the corrected row and its
/// correction were two dividends. Massive re-issuing the same $5 under a new id
/// is held by the fact-check; a dividend of another amount in the window is
/// another dividend.
#[test]
fn a_fact_check_correction_is_one_dividend_and_holds_a_reissue() {
    let open = |_: NaiveDate| None;
    let visn = |r: Row| {
        Row {
            instrument: "US-000005791",
            ..r
        }
        .build()
    };
    let massive = visn(Row {
        ex: Some("2026-08-17"),
        cash: Some((5, 0, "USD")),
        ..row("massive:E4e6", "massive_ca")
    });
    let mut checked = visn(Row {
        ex: Some("2026-08-28"),
        record: Some("2026-08-17"),
        cash: Some((500, 2, "USD")),
        ..row("massive:E4e6", "fact_check")
    });
    checked.action_row_id = "massive:E4e6:DIVIDEND:r1".to_string();
    checked.revision = 1;
    checked.supersedes = Some(massive.action_row_id.clone());
    let reissue = visn(Row {
        ex: Some("2026-08-17"),
        cash: Some((5, 0, "USD")),
        ..row("massive:E4e6:e1", "massive_ca")
    });
    let regular = visn(Row {
        ex: Some("2026-08-20"),
        cash: Some((10, 2, "USD")),
        ..row("massive:Ereg", "massive_ca")
    });
    let events = |read: &stock_data::adjust::DividendRead| -> Vec<(Option<i32>, Vec<String>)> {
        read.events
            .iter()
            .map(|e| (e.ex_date, e.sources.clone()))
            .collect()
    };
    let expected = vec![
        (Some(d("2026-08-20")), vec!["massive_ca".to_string()]),
        (Some(d("2026-08-28")), vec!["fact_check".to_string()]),
    ];

    let read = dividend_events(
        &[massive.clone(), checked.clone(), regular.clone()],
        MarketId::Us,
        &now("2026-10-11"),
        &open,
    );
    assert_eq!(events(&read), expected);
    assert_eq!(read.superseded, 1, "the corrected row");
    assert!(read.held_by_fact_check.is_empty());

    let read = dividend_events(
        &[massive, checked, reissue, regular],
        MarketId::Us,
        &now("2026-10-11"),
        &open,
    );
    assert_eq!(events(&read), expected);
    assert_eq!(
        read.held_by_fact_check,
        vec![(
            "massive:E4e6:e1:DIVIDEND:r0".to_string(),
            "massive:E4e6:DIVIDEND:r1".to_string()
        )]
    );
}
