//! Golden: KIS realtime frame decoding (S8 E-3 spec §1).
//!
//! Fixtures are copies of the GPT review pack
//! (`stockbot-v3-gpt/aibrain/intake/gpt auto check/samples/s8e/feed/`); the
//! originals are never modified. Their values are explicitly virtual — what is
//! being pinned is the delimiter layout and the column order.

use stock_domain::error::DomainError;
use stock_domain::market::MarketId;
use stock_domain::numeric::Fixed;
use stock_provider::error::ProviderError;
use stock_provider::kis::fields::{QUOTE_FIELDS, TRADE_FIELDS, index_of};
use stock_provider::kis::frame::{
    KisRecord, QUOTE_FIELD_COUNT, SessionClock, TRADE_FIELD_COUNT, TimeOfDay, TradeSide,
    parse_frame,
};

/// `2026-09-21 00:00:00 +09:00` — the session the fixtures carry in `BSOP_DATE`.
const SESSION_MIDNIGHT_NS: i64 = 1_789_916_400_000_000_000;
/// `09:30:20 KST`, after the last fixture event (`09:30:12`), so every frame
/// ingests after it occurred.
const INGEST_NS: i64 = SESSION_MIDNIGHT_NS + 34_220 * 1_000_000_000;

fn clock() -> SessionClock {
    SessionClock::new(SESSION_MIDNIGHT_NS, INGEST_NS).expect("ingest follows session midnight")
}

fn fixture(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feed")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"))
}

/// Fixture lines, with the provenance comment and blank lines dropped.
fn lines(name: &str) -> Vec<String> {
    fixture(name)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

fn won(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn trade(line: &str) -> stock_provider::kis::frame::KisTradeFrame {
    match parse_frame(line, clock())
        .expect("trade frame parses")
        .pop()
    {
        Some(KisRecord::Trade(frame)) => *frame,
        other => panic!("expected one trade record, got {other:?}"),
    }
}

fn book(line: &str) -> stock_provider::kis::frame::KisQuoteFrame {
    match parse_frame(line, clock())
        .expect("quote frame parses")
        .pop()
    {
        Some(KisRecord::Quote(frame)) => *frame,
        other => panic!("expected one quote record, got {other:?}"),
    }
}

#[test]
fn trade_fixture_has_five_records_of_forty_six_columns() {
    let lines = lines("kis_h0stcnt0_5.txt");
    assert_eq!(lines.len(), 5, "fixture must hold five trade frames");
    for line in &lines {
        let frame = trade(line);
        assert_eq!(frame.raw().len(), TRADE_FIELD_COUNT);
        assert_eq!(frame.market(), MarketId::Kr);
    }
}

#[test]
fn trade_fields_match_the_official_column_order() {
    let lines = lines("kis_h0stcnt0_5.txt");

    let first = trade(&lines[0]);
    assert_eq!(first.instrument_id().as_str(), "005930");
    assert_eq!(
        first.time_of_day(),
        TimeOfDay::parse("T", "t", "093000").expect("clock")
    );
    assert_eq!(
        (
            first.time_of_day().hour(),
            first.time_of_day().minute(),
            first.time_of_day().second()
        ),
        (9, 30, 0)
    );
    assert_eq!(first.price(), won(70_000));
    assert_eq!(first.trade_volume(), won(12));
    assert_eq!(first.accumulated_volume(), won(150_012));
    assert_eq!(first.side(), TradeSide::Buy);

    // The 000660 rows sit at a different price decade, which is what makes an
    // off-by-one column shift visible rather than plausible.
    let fourth = trade(&lines[3]);
    assert_eq!(fourth.instrument_id().as_str(), "000660");
    assert_eq!(fourth.price(), won(210_500));
    assert_eq!(fourth.trade_volume(), won(5));
    assert_eq!(fourth.accumulated_volume(), won(62_005));

    // Evidence the column list is the official one: the six ratio columns are
    // the only decimals **and nothing else is**, `TRHT_YN` is the only
    // alphabetic column, `BSOP_DATE` the only YYYYMMDD one.
    let raw = first.raw();
    let ratio_columns: Vec<usize> = [
        "PRDY_CTRT",
        "CTTR",
        "SHNU_RATE",
        "PRDY_VOL_VRSS_ACML_VOL_RATE",
        "VOL_TNRT",
        "PRDY_SMNS_HOUR_ACML_VOL_RATE",
    ]
    .iter()
    .map(|name| index_of(&TRADE_FIELDS, name))
    .collect();
    let decimal_columns: Vec<usize> = raw
        .iter()
        .enumerate()
        .filter(|(_, value)| value.contains('.'))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(
        decimal_columns, ratio_columns,
        "exactly the ratio columns carry a decimal point"
    );
    assert_eq!(raw[index_of(&TRADE_FIELDS, "BSOP_DATE")], "20260921");
    assert_eq!(raw[index_of(&TRADE_FIELDS, "TRHT_YN")], "N");
}

#[test]
fn the_column_lists_have_the_documented_length_and_no_repeats() {
    assert_eq!(TRADE_FIELDS.len(), TRADE_FIELD_COUNT);
    assert_eq!(QUOTE_FIELDS.len(), QUOTE_FIELD_COUNT);
    assert_eq!(TRADE_FIELD_COUNT, 46);
    assert_eq!(QUOTE_FIELD_COUNT, 59);
    for (label, names) in [
        ("H0STCNT0", TRADE_FIELDS.as_slice()),
        ("H0STASP0", QUOTE_FIELDS.as_slice()),
    ] {
        let unique: std::collections::BTreeSet<&&str> = names.iter().collect();
        assert_eq!(
            unique.len(),
            names.len(),
            "{label} column names must be unique, otherwise index_of is ambiguous"
        );
    }
}

/// The fixture happens to quote 005930 with `STCK_PRPR == BIDP1 == 70000`, so
/// it alone cannot tell column 2 from column 11. This line makes them differ.
#[test]
fn the_price_column_is_pinned_by_a_line_whose_price_and_best_bid_differ() {
    let mut payload = vec!["0".to_string(); TRADE_FIELD_COUNT];
    payload[index_of(&TRADE_FIELDS, "MKSC_SHRN_ISCD")] = "005930".to_string();
    payload[index_of(&TRADE_FIELDS, "STCK_CNTG_HOUR")] = "093000".to_string();
    payload[index_of(&TRADE_FIELDS, "STCK_PRPR")] = "12345".to_string();
    payload[index_of(&TRADE_FIELDS, "ASKP1")] = "99999".to_string();
    payload[index_of(&TRADE_FIELDS, "BIDP1")] = "54321".to_string();
    payload[index_of(&TRADE_FIELDS, "CNTG_VOL")] = "7".to_string();
    payload[index_of(&TRADE_FIELDS, "ACML_VOL")] = "111".to_string();
    payload[index_of(&TRADE_FIELDS, "CCLD_DVSN")] = "5".to_string();
    let line = format!("0|H0STCNT0|1|{}", payload.join("^"));

    let frame = trade(&line);
    assert_eq!(
        frame.price(),
        won(12_345),
        "price must not read ASKP1/BIDP1"
    );
    assert_eq!(frame.trade_volume(), won(7));
    assert_eq!(frame.accumulated_volume(), won(111));
    assert_eq!(frame.side(), TradeSide::Sell);
}

/// Fixture book lines, comment stripped.
fn book_lines() -> Vec<String> {
    lines("kis_h0stasp0_3.txt")
}

#[test]
fn a_negative_price_or_size_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let negative_price = lines[0].replacen("^70000^", "^-70000^", 1);
    match parse_frame(&negative_price, clock()) {
        Err(ProviderError::Malformed { field, reason, .. }) => {
            assert_eq!(field, "STCK_PRPR");
            assert!(reason.contains("negative"), "{reason}");
        }
        other => panic!("a negative price must be refused, got {other:?}"),
    }

    // ASKP1 of the locked book.
    let books = book_lines();
    let mut payload: Vec<String> = books[0]
        .splitn(4, '|')
        .nth(3)
        .expect("payload")
        .split('^')
        .map(str::to_string)
        .collect();
    payload[index_of(&QUOTE_FIELDS, "ASKP1")] = "-70000".to_string();
    let corrupted = format!("0|H0STASP0|1|{}", payload.join("^"));
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { field, reason, .. }) => {
            assert_eq!(field, "ASKP1");
            assert!(reason.contains("negative"), "{reason}");
        }
        other => panic!("a negative ask price must be refused, got {other:?}"),
    }

    payload[index_of(&QUOTE_FIELDS, "ASKP1")] = "70000".to_string();
    payload[index_of(&QUOTE_FIELDS, "BIDP_RSQN3")] = "-5".to_string();
    let corrupted = format!("0|H0STASP0|1|{}", payload.join("^"));
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { field, .. }) => assert_eq!(field, "BIDP_RSQN3"),
        other => panic!("a negative resting size must be refused, got {other:?}"),
    }
}

#[test]
fn trade_occurred_at_is_composed_from_the_session_date() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let first = trade(&lines[0]);
    let expected = SESSION_MIDNIGHT_NS + 34_200 * 1_000_000_000; // 09:30:00 KST
    assert_eq!(first.pit().occurred_at_ns(), expected);
    // A stream datum becomes knowable when it arrives.
    assert_eq!(first.pit().available_at_ns(), INGEST_NS);
    assert_eq!(first.pit().ingested_at_ns(), INGEST_NS);
}

#[test]
fn pit4_is_minted_at_decision_time_and_refuses_look_ahead() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let first = trade(&lines[0]);
    let pit = first
        .pit()
        .at_decision(INGEST_NS + 5)
        .expect("decision after ingest");
    assert_eq!(pit.decision_at_ns(), INGEST_NS + 5);
    assert_eq!(pit.occurred_at_ns(), first.pit().occurred_at_ns());

    assert!(
        matches!(
            first.pit().at_decision(INGEST_NS - 1),
            Err(ProviderError::Domain(DomainError::PitOrderViolation))
        ),
        "a decision before ingest is look-ahead"
    );
}

#[test]
fn quote_fixture_has_three_books_of_fifty_nine_columns() {
    let lines = lines("kis_h0stasp0_3.txt");
    assert_eq!(lines.len(), 3);
    for line in &lines {
        let frame = book(line);
        assert_eq!(frame.raw().len(), QUOTE_FIELD_COUNT);
        assert_eq!(frame.market(), MarketId::Kr);
    }
}

#[test]
fn quote_depth_maps_ten_levels_per_side_plus_totals() {
    let lines = lines("kis_h0stasp0_3.txt");
    let locked = book(&lines[0]);
    assert_eq!(locked.instrument_id().as_str(), "005930");
    assert_eq!(locked.asks()[0].price, won(70_000));
    assert_eq!(locked.asks()[0].size, won(120));
    assert_eq!(locked.asks()[9].price, won(70_090));
    assert_eq!(locked.asks()[9].size, won(30));
    assert_eq!(locked.bids()[0].price, won(70_000));
    assert_eq!(locked.bids()[0].size, won(125));
    assert_eq!(locked.bids()[9].price, won(69_910));
    assert_eq!(locked.bids()[9].size, won(35));
    assert_eq!(locked.total_ask_size(), won(750));
    assert_eq!(locked.total_bid_size(), won(800));

    // Zero-padded ask side survives the parser verbatim; judging it is the
    // quote layer's job.
    let one_sided = book(&lines[2]);
    assert_eq!(one_sided.instrument_id().as_str(), "000660");
    assert!(one_sided.asks().iter().all(|level| level.price == won(0)));
    assert_eq!(one_sided.bids()[0].price, won(210_400));
    assert_eq!(one_sided.total_ask_size(), won(0));
    assert_eq!(one_sided.total_bid_size(), won(305));
}

#[test]
fn a_frame_carries_data_count_records() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let payload_of =
        |line: &str| -> String { line.splitn(4, '|').nth(3).expect("payload").to_string() };
    let two_records = format!(
        "0|H0STCNT0|2|{first}^{second}",
        first = payload_of(&lines[0]),
        second = payload_of(&lines[1])
    );
    let records = parse_frame(&two_records, clock()).expect("two records");
    assert_eq!(records.len(), 2);
    match (&records[0], &records[1]) {
        (KisRecord::Trade(a), KisRecord::Trade(b)) => {
            assert_eq!(a.price(), won(70_000));
            assert_eq!(b.price(), won(70_010));
        }
        other => panic!("expected two trades, got {other:?}"),
    }
}

#[test]
fn a_record_count_that_does_not_divide_the_payload_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let claims_two = lines[0].replacen("|1|", "|2|", 1);
    match parse_frame(&claims_two, clock()) {
        Err(ProviderError::Malformed { tr, field, reason }) => {
            assert_eq!(tr, "H0STCNT0");
            assert_eq!(field, "payload");
            assert!(reason.contains("expected 92 fields"), "{reason}");
        }
        other => panic!("a short payload must be refused, got {other:?}"),
    }
}

#[test]
fn a_truncated_record_is_refused_rather_than_zero_filled() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let truncated = lines[0].rsplit_once('^').expect("has fields").0.to_string();
    match parse_frame(&truncated, clock()) {
        Err(ProviderError::Malformed { field, reason, .. }) => {
            assert_eq!(field, "payload");
            assert!(reason.contains("found 45"), "{reason}");
        }
        other => panic!("45 columns must be refused, got {other:?}"),
    }
}

#[test]
fn a_non_numeric_price_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let corrupted = lines[0].replacen("^70000^", "^7O000^", 1);
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { tr, field, reason }) => {
            assert_eq!(tr, "H0STCNT0");
            assert_eq!(field, "STCK_PRPR");
            assert!(reason.contains("not an integer"), "{reason}");
        }
        other => panic!("a non-numeric price must be refused, got {other:?}"),
    }
}

#[test]
fn a_non_numeric_depth_size_names_its_level() {
    let lines = lines("kis_h0stasp0_3.txt");
    // `^120^110^` is ASKP_RSQN1/2 of the locked book.
    let corrupted = lines[0].replacen("^120^110^", "^120^x10^", 1);
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { field, .. }) => assert_eq!(field, "ASKP_RSQN2"),
        other => panic!("a non-numeric depth size must be refused, got {other:?}"),
    }
}

#[test]
fn an_illegal_wall_clock_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let corrupted = lines[0].replacen("^093000^", "^096100^", 1);
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { field, reason, .. }) => {
            assert_eq!(field, "STCK_CNTG_HOUR");
            assert!(reason.contains("legal wall clock"), "{reason}");
        }
        other => panic!("minute 61 must be refused, got {other:?}"),
    }
}

#[test]
fn an_unknown_trade_side_code_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    // Column 21 (`CCLD_DVSN`) of the first record.
    let mut fields: Vec<&str> = lines[0].splitn(4, '|').collect();
    let payload: Vec<String> = fields
        .pop()
        .expect("payload")
        .split('^')
        .map(str::to_string)
        .collect();
    let mut payload = payload;
    payload[21] = "9".to_string();
    let corrupted = format!("0|H0STCNT0|1|{}", payload.join("^"));
    match parse_frame(&corrupted, clock()) {
        Err(ProviderError::Malformed { field, .. }) => assert_eq!(field, "CCLD_DVSN"),
        other => panic!("an undocumented 체결구분 must be refused, got {other:?}"),
    }
}

#[test]
fn an_encrypted_frame_is_unsupported_not_decoded() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let encrypted = format!("1{}", &lines[0][1..]);
    match parse_frame(&encrypted, clock()) {
        Err(ProviderError::Unsupported { tr, reason }) => {
            assert_eq!(tr, "H0STCNT0");
            assert!(reason.contains("encrypted"), "{reason}");
        }
        other => panic!("flag 1 must be unsupported, got {other:?}"),
    }
}

#[test]
fn an_unknown_tr_id_is_unsupported() {
    match parse_frame("0|H0STANC0|1|005930^093000", clock()) {
        Err(ProviderError::Unsupported { tr, .. }) => assert_eq!(tr, "H0STANC0"),
        other => panic!("an unregistered TR must be unsupported, got {other:?}"),
    }
}

#[test]
fn a_frame_without_the_four_header_parts_is_refused() {
    for line in ["", "0", "0|H0STCNT0", "0|H0STCNT0|1"] {
        assert!(
            matches!(
                parse_frame(line, clock()),
                Err(ProviderError::FrameShape(_))
            ),
            "{line:?} must be refused as a shape error"
        );
    }
    assert!(matches!(
        parse_frame("2|H0STCNT0|1|005930", clock()),
        Err(ProviderError::FrameShape(_))
    ));
}

#[test]
fn an_event_time_after_ingest_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    // Ingest one second *before* the event the frame claims.
    let early = SessionClock::new(
        SESSION_MIDNIGHT_NS,
        SESSION_MIDNIGHT_NS + 34_199 * 1_000_000_000,
    )
    .expect("ingest after midnight");
    match parse_frame(&lines[0], early) {
        Err(ProviderError::Malformed { field, .. }) => assert_eq!(field, "occurred_at_ns"),
        other => panic!("an event after ingest must be refused, got {other:?}"),
    }
}

#[test]
fn a_session_clock_that_ingests_before_midnight_is_refused() {
    assert!(matches!(
        SessionClock::new(SESSION_MIDNIGHT_NS, SESSION_MIDNIGHT_NS - 1),
        Err(ProviderError::ClockWentBackward { .. })
    ));
}

#[test]
fn a_zero_record_count_is_refused() {
    let lines = lines("kis_h0stcnt0_5.txt");
    let empty = lines[0].replacen("|1|", "|0|", 1);
    match parse_frame(&empty, clock()) {
        Err(ProviderError::Malformed { field, .. }) => assert_eq!(field, "data_count"),
        other => panic!("count 0 must be refused, got {other:?}"),
    }
}
