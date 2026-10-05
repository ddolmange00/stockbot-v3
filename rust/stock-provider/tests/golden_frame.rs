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
use stock_provider::kis::fields::{
    NXT_TRADE_FIELDS, OVERSEAS_QUOTE_DEPTH_FIELD_COUNT, OVERSEAS_QUOTE_DEPTH_SCHEMA,
    OVERSEAS_QUOTE_FIELDS, OVERSEAS_QUOTE_LEGACY_FIELD_COUNT, OVERSEAS_QUOTE_LEGACY_SCHEMA,
    OVERSEAS_TRADE_FIELDS, OVERSEAS_TRADE_LEGACY_FIELD_COUNT, OVERSEAS_TRADE_LEGACY_SCHEMA,
    QUOTE_FIELDS, TRADE_FIELDS, index_of,
};
use stock_provider::kis::frame::{
    KisRecord, NXT_TRADE_FIELD_COUNT, OVERSEAS_QUOTE_FIELD_COUNT, OVERSEAS_TRADE_FIELD_COUNT,
    QUOTE_FIELD_COUNT, SessionClock, TRADE_FIELD_COUNT, TimeOfDay, TradeSide, VENUE_KRX, VENUE_NXT,
    VENUE_OVERSEAS, parse_frame,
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
            assert!(
                reason.contains("UNSUPPORTED_ENCRYPTED_MARKET_DATA"),
                "the refusal must name the policy code: {reason}"
            );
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

// --- the other three schemas ----------------------------------------------

/// Builds an `H0NXCNT0` line from the KRX fixture payload, with the venue's
/// own value in the column KRX calls `CCLD_DVSN`.
fn nxt_line(trade_class: &str) -> String {
    let mut payload: Vec<String> = lines("kis_h0stcnt0_5.txt")[0]
        .splitn(4, '|')
        .nth(3)
        .expect("payload")
        .split('^')
        .map(str::to_string)
        .collect();
    payload[index_of(&NXT_TRADE_FIELDS, "CNTG_CLS_CODE")] = trade_class.to_string();
    format!("0|H0NXCNT0|1|{}", payload.join("^"))
}

#[test]
fn the_nxt_layout_matches_krx_everywhere_except_column_21() {
    assert_eq!(NXT_TRADE_FIELD_COUNT, TRADE_FIELD_COUNT);
    for (index, (krx, nxt)) in TRADE_FIELDS.iter().zip(NXT_TRADE_FIELDS.iter()).enumerate() {
        if index == 21 {
            assert_eq!(*krx, "CCLD_DVSN");
            assert_eq!(*nxt, "CNTG_CLS_CODE");
        } else {
            assert_eq!(krx, nxt, "column {index} must be positionally identical");
        }
    }
}

#[test]
fn an_nxt_frame_keeps_its_own_trade_class_code_unparsed() {
    // A value the KRX enum would reject outright; NXT publishes no value table,
    // so the parser must neither map it nor refuse it.
    let record = parse_frame(&nxt_line("7"), clock())
        .expect("NXT frame parses")
        .pop();
    let frame = match record {
        Some(KisRecord::NxtTrade(frame)) => *frame,
        other => panic!("expected an NXT record, got {other:?}"),
    };
    assert_eq!(frame.instrument_id().as_str(), "005930");
    assert_eq!(frame.price(), won(70_000));
    assert_eq!(frame.trade_volume(), won(12));
    assert_eq!(frame.accumulated_volume(), won(150_012));
    assert_eq!(
        frame.trade_class_code(),
        "7",
        "CNTG_CLS_CODE is preserved verbatim, never mapped onto CCLD_DVSN"
    );
    assert_eq!(frame.venue(), VENUE_NXT);
    assert_eq!(frame.raw().len(), NXT_TRADE_FIELD_COUNT);

    // The KRX value `1` is equally uninterpreted here.
    let record = parse_frame(&nxt_line("1"), clock()).expect("parses").pop();
    match record {
        Some(KisRecord::NxtTrade(frame)) => assert_eq!(frame.trade_class_code(), "1"),
        other => panic!("expected an NXT record, got {other:?}"),
    }

    // A blank one is refused: an empty code is not a value.
    assert!(matches!(
        parse_frame(&nxt_line(" "), clock()),
        Err(ProviderError::Malformed { .. })
    ));
}

#[test]
fn the_same_payload_decodes_to_different_types_per_tr_id() {
    let krx = parse_frame(&lines("kis_h0stcnt0_5.txt")[0], clock()).expect("parses");
    let nxt = parse_frame(&nxt_line("1"), clock()).expect("parses");
    assert!(matches!(krx[0], KisRecord::Trade(_)));
    assert!(matches!(nxt[0], KisRecord::NxtTrade(_)));
    match (&krx[0], &nxt[0]) {
        (KisRecord::Trade(krx), KisRecord::NxtTrade(nxt)) => {
            assert_eq!(krx.venue(), VENUE_KRX);
            assert_eq!(nxt.venue(), VENUE_NXT);
            assert_eq!(krx.price(), nxt.price(), "the wire shape really is shared");
        }
        other => panic!("unexpected pair {other:?}"),
    }
}

/// Builds a current-schema `HDFSCNT0` line.
fn overseas_line(zdiv: &str, last: &str, evol: &str, tvol: &str, xhms: &str) -> String {
    let mut payload = vec!["0".to_string(); OVERSEAS_TRADE_FIELD_COUNT];
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "SYMB")] = "DNASAAPL".to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "ZDIV")] = zdiv.to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "TYMD")] = "20260921".to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "XYMD")] = "20260921".to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "XHMS")] = xhms.to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "LAST")] = last.to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "EVOL")] = evol.to_string();
    payload[index_of(&OVERSEAS_TRADE_FIELDS, "TVOL")] = tvol.to_string();
    format!("0|HDFSCNT0|1|{}", payload.join("^"))
}

#[test]
fn an_overseas_frame_is_priced_at_the_scale_the_frame_declares() {
    let line = overseas_line("2", "193.45", "100", "5000", "093000");
    let frame = match parse_frame(&line, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasTrade(frame)) => *frame,
        other => panic!("expected an overseas record, got {other:?}"),
    };
    assert_eq!(frame.instrument_id().as_str(), "DNASAAPL");
    assert_eq!(frame.venue(), VENUE_OVERSEAS);
    assert_eq!(frame.market(), stock_domain::market::MarketId::Us);
    assert_eq!(frame.price_scale(), 2);
    assert_eq!(
        frame.price(),
        Fixed::new(19_345, 2).expect("scale 2"),
        "193.45 at ZDIV 2, never 193 at the KRX whole-won scale"
    );
    assert_eq!(frame.trade_volume(), won(100));
    assert_eq!(frame.accumulated_volume(), won(5_000));
    assert_eq!(frame.business_date(), "20260921");
    assert_eq!(frame.local_date(), "20260921");
    assert_eq!(frame.raw().len(), OVERSEAS_TRADE_FIELD_COUNT);

    // A different ZDIV really changes the value, so the header is being read.
    let four = overseas_line("4", "1.2345", "1", "1", "093000");
    match parse_frame(&four, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasTrade(frame)) => {
            assert_eq!(frame.price_scale(), 4);
            assert_eq!(frame.price(), Fixed::new(12_345, 4).expect("scale 4"));
        }
        other => panic!("expected an overseas record, got {other:?}"),
    }
}

#[test]
fn an_overseas_price_that_disagrees_with_its_own_zdiv_is_refused() {
    // Three fraction digits where the frame declared two.
    let line = overseas_line("2", "193.456", "1", "1", "093000");
    match parse_frame(&line, clock()) {
        Err(ProviderError::Malformed { field, reason, .. }) => {
            assert_eq!(field, "LAST");
            assert!(reason.contains("fraction digits"), "{reason}");
        }
        other => panic!("a header/body mismatch must be refused, got {other:?}"),
    }
    // A negative price is malformed here too.
    assert!(matches!(
        parse_frame(&overseas_line("2", "-1.00", "1", "1", "093000"), clock()),
        Err(ProviderError::Malformed { .. })
    ));
    // An absurd ZDIV is a corrupt header, not a currency.
    assert!(matches!(
        parse_frame(&overseas_line("30", "1", "1", "1", "093000"), clock()),
        Err(ProviderError::Malformed { .. })
    ));
}

/// The wire form of `HDFSCNT0`: the realtime key it was subscribed under
/// (`DNASAAPL`, or `RBAQAAPL` for the day market), then the 25 current
/// columns. The Python client decoded this form from the live wire
/// (2026-08-06) and served US bars from it; it is read by that one named
/// leading column, never by shifting indices on a guess.
fn keyed_overseas_line(key: &str, symbol: &str, records: usize) -> String {
    let mut all = Vec::new();
    for second in 0..records {
        let mut payload = vec!["0".to_string(); OVERSEAS_TRADE_FIELD_COUNT];
        let mut set = |name: &str, value: &str| {
            payload[index_of(&OVERSEAS_TRADE_FIELDS, name)] = value.to_string();
        };
        set("SYMB", symbol);
        set("ZDIV", "4");
        set("TYMD", "20260921");
        set("XYMD", "20260921");
        set("XHMS", &format!("09300{second}"));
        set("LAST", "193.4500");
        set("EVOL", "10");
        set("TVOL", "5000");
        let mut record = vec![key.to_string()];
        record.extend(payload);
        all.push(record.join("^"));
    }
    format!("0|HDFSCNT0|{records}|{}", all.join("^"))
}

#[test]
fn the_key_prefixed_overseas_trade_decodes_by_its_named_leading_column() {
    let records = parse_frame(&keyed_overseas_line("DNASAAPL", "AAPL", 2), clock())
        .expect("the live wire form parses");
    assert_eq!(records.len(), 2);
    for (second, record) in records.into_iter().enumerate() {
        let KisRecord::OverseasTrade(frame) = record else {
            panic!("expected an overseas trade, got {record:?}");
        };
        assert_eq!(frame.instrument_id().as_str(), "AAPL", "SYMB, not the key");
        assert_eq!(frame.price(), Fixed::new(1_934_500, 4).expect("scale 4"));
        assert_eq!(frame.trade_volume(), won(10));
        assert_eq!(frame.local_date(), "20260921");
        assert_eq!(
            frame.pit().occurred_at_ns(),
            SESSION_MIDNIGHT_NS + (34_200 + second as i64) * 1_000_000_000
        );
        assert_eq!(frame.raw().len(), OVERSEAS_TRADE_FIELD_COUNT);
    }
    // The day-market key is the same form.
    assert!(parse_frame(&keyed_overseas_line("RBAQAAPL", "AAPL", 1), clock()).is_ok());
}

/// KIS spells a class share `BRK/B` on the wire (its realtime key
/// `DNYSBRK/B` and its `SYMB`); the record is the master's `BRK.B`, and `raw`
/// keeps what was received.
#[test]
fn a_class_share_on_the_wire_is_the_master_ticker_in_the_record() {
    let records = parse_frame(&keyed_overseas_line("DNYSBRK/B", "BRK/B", 1), clock())
        .expect("the KIS spelling parses");
    let KisRecord::OverseasTrade(frame) = &records[0] else {
        panic!("expected an overseas trade, got {:?}", records[0]);
    };
    assert_eq!(frame.instrument_id().as_str(), "BRK.B");
    assert!(frame.raw().iter().any(|column| column == "BRK/B"));
    // The key still has to be the record's own.
    assert!(parse_frame(&keyed_overseas_line("DNYSBRK.B", "BRK/B", 1), clock()).is_err());
}

#[test]
fn a_leading_column_that_is_not_the_records_own_key_is_refused_by_schema() {
    for key in ["DNASMSFT", "RTSYMB", "XNASAAPL", "DNAAPL", ""] {
        match parse_frame(&keyed_overseas_line(key, "AAPL", 1), clock()) {
            Err(ProviderError::UnsupportedSchema { tr, schema, reason }) => {
                assert_eq!(tr, "HDFSCNT0");
                assert_eq!(schema, OVERSEAS_TRADE_LEGACY_SCHEMA);
                assert!(reason.contains("realtime key"), "{reason}");
            }
            other => panic!("{key:?} must be refused by schema, got {other:?}"),
        }
    }
}

/// Builds a current-schema `HDFSASP0` line: the 16 official columns
/// (`OVERSEAS_QUOTE_FIELDS`, `examples_user/overseas_stock/overseas_stock_functions_ws.py`).
fn overseas_book_line(zdiv: &str, bid: (&str, &str), ask: (&str, &str)) -> String {
    let mut payload = vec!["0".to_string(); OVERSEAS_QUOTE_FIELD_COUNT];
    let mut set = |name: &str, value: &str| {
        payload[index_of(&OVERSEAS_QUOTE_FIELDS, name)] = value.to_string();
    };
    set("symb", "AAPL");
    set("zdiv", zdiv);
    set("xymd", "20260921");
    set("xhms", "093000");
    set("kymd", "20260921");
    set("khms", "223000");
    set("bvol", "1200");
    set("avol", "900");
    set("pbid1", bid.0);
    set("vbid1", bid.1);
    set("pask1", ask.0);
    set("vask1", ask.1);
    format!("0|HDFSASP0|1|{}", payload.join("^"))
}

/// The US level-1 book: one level a side, priced at the frame's own `zdiv`,
/// sizes as counts, the time the local `xhms` on the venue's session clock.
#[test]
fn an_overseas_book_is_one_level_at_its_own_scale() {
    let line = overseas_book_line("4", ("193.4500", "300"), ("193.4700", "200"));
    let frame = match parse_frame(&line, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasQuote(frame)) => *frame,
        other => panic!("expected an overseas book, got {other:?}"),
    };
    assert_eq!(frame.instrument_id().as_str(), "AAPL");
    assert_eq!(frame.market(), MarketId::Us);
    assert_eq!(frame.venue(), VENUE_OVERSEAS);
    assert_eq!(frame.price_scale(), 4);
    assert_eq!(
        frame.bid().price,
        Fixed::new(1_934_500, 4).expect("scale 4")
    );
    assert_eq!(frame.bid().size, won(300));
    assert_eq!(
        frame.ask().price,
        Fixed::new(1_934_700, 4).expect("scale 4")
    );
    assert_eq!(frame.ask().size, won(200));
    assert_eq!(frame.total_bid_size(), won(1_200));
    assert_eq!(frame.total_ask_size(), won(900));
    assert_eq!(frame.local_date(), "20260921");
    assert_eq!(
        frame.pit().occurred_at_ns(),
        SESSION_MIDNIGHT_NS + 34_200 * 1_000_000_000,
        "09:30:00 on the supplied session clock"
    );
    assert_eq!(frame.raw().len(), OVERSEAS_QUOTE_FIELD_COUNT);

    // A price finer than the declared scale is a header/body disagreement.
    assert!(matches!(
        parse_frame(
            &overseas_book_line("2", ("193.455", "1"), ("193.46", "1")),
            clock()
        ),
        Err(ProviderError::Malformed { .. })
    ));
}

/// The key-prefixed book (the official legacy dispatcher's 17 columns): the
/// `D` realtime key, then the 16 current columns. Decoded by that named
/// column when it names the book's own symbol; otherwise refused by schema.
#[test]
fn the_key_prefixed_overseas_book_decodes_by_its_named_leading_column() {
    let current = overseas_book_line("4", ("193.4500", "300"), ("193.4700", "200"));
    let payload = current
        .strip_prefix("0|HDFSASP0|1|")
        .expect("built by overseas_book_line");
    let keyed = format!("0|HDFSASP0|1|DNASAAPL^{payload}");
    let frame = match parse_frame(&keyed, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasQuote(frame)) => *frame,
        other => panic!("expected an overseas book, got {other:?}"),
    };
    assert_eq!(frame.instrument_id().as_str(), "AAPL");
    assert_eq!(
        frame.bid().price,
        Fixed::new(1_934_500, 4).expect("scale 4")
    );
    assert_eq!(frame.ask().size, won(200));
    assert_eq!(frame.raw().len(), OVERSEAS_QUOTE_FIELD_COUNT);

    // A class share's book: KIS's `BRK/B` on the wire, the master's `BRK.B`
    // in the record.
    let class_share = payload.replacen("AAPL", "BRK/B", 1);
    let line = format!("0|HDFSASP0|1|DNYSBRK/B^{class_share}");
    match parse_frame(&line, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasQuote(frame)) => {
            assert_eq!(frame.instrument_id().as_str(), "BRK.B");
        }
        other => panic!("expected an overseas book, got {other:?}"),
    }

    // A day-market key has no book, and a key naming another symbol is not
    // this record's.
    for key in ["RBAQAAPL", "DNASMSFT"] {
        let line = format!("0|HDFSASP0|1|{key}^{payload}");
        match parse_frame(&line, clock()) {
            Err(ProviderError::UnsupportedSchema { tr, schema, .. }) => {
                assert_eq!(tr, "HDFSASP0");
                assert_eq!(schema, OVERSEAS_QUOTE_LEGACY_SCHEMA);
            }
            other => panic!("{key:?} must be refused by schema, got {other:?}"),
        }
    }
}

/// Live wire, 2026-09-28 US session: every `HDFSASP0` record carried 71
/// columns — the documented keyed 17, then 54 no official source names. Level
/// 1 decodes from the leading 17 under the anchors; a key of another symbol, a
/// total size below its level-1 size, or a crossed level 1 is refused by
/// schema, and the appended columns change nothing.
#[test]
fn the_keyed_overseas_book_with_appended_columns_decodes_its_leading_columns() {
    let current = overseas_book_line("4", ("193.4500", "300"), ("193.4700", "200"));
    let payload = current
        .strip_prefix("0|HDFSASP0|1|")
        .expect("built by overseas_book_line");
    // Whatever the appended columns hold, the leading ones decide.
    let deeper = (0..54).map(|i| i.to_string()).collect::<Vec<_>>().join("^");
    let line = format!("0|HDFSASP0|1|DNASAAPL^{payload}^{deeper}");
    assert_eq!(
        line.split('|').nth(3).expect("payload").split('^').count(),
        OVERSEAS_QUOTE_DEPTH_FIELD_COUNT
    );
    let frame = match parse_frame(&line, clock()).expect("parses").pop() {
        Some(KisRecord::OverseasQuote(frame)) => *frame,
        other => panic!("expected an overseas book, got {other:?}"),
    };
    assert_eq!(frame.instrument_id().as_str(), "AAPL");
    assert_eq!(
        frame.bid().price,
        Fixed::new(1_934_500, 4).expect("scale 4")
    );
    assert_eq!(
        frame.ask().price,
        Fixed::new(1_934_700, 4).expect("scale 4")
    );
    assert_eq!(frame.bid().size, won(300));
    assert_eq!(frame.total_ask_size(), won(900));

    let other = format!("0|HDFSASP0|1|DNASMSFT^{payload}^{deeper}");
    let crossed_payload = overseas_book_line("4", ("193.4700", "300"), ("193.4500", "200"));
    let crossed = format!(
        "0|HDFSASP0|1|DNASAAPL^{}^{deeper}",
        crossed_payload
            .strip_prefix("0|HDFSASP0|1|")
            .expect("built by overseas_book_line")
    );
    let short_total = format!(
        "0|HDFSASP0|1|DNASAAPL^{}^{deeper}",
        payload.replacen("^1200^900^", "^100^900^", 1)
    );
    assert_ne!(short_total, line, "the fixture's bvol is 1200");
    for refused in [other, crossed, short_total] {
        match parse_frame(&refused, clock()) {
            Err(ProviderError::UnsupportedSchema { tr, schema, .. }) => {
                assert_eq!(tr, "HDFSASP0");
                assert_eq!(schema, OVERSEAS_QUOTE_DEPTH_SCHEMA);
            }
            other => panic!("must be refused by schema, got {other:?}"),
        }
    }
}

#[test]
fn every_schema_has_its_own_column_count() {
    assert_eq!(OVERSEAS_QUOTE_FIELD_COUNT, 16);
    assert_eq!(OVERSEAS_QUOTE_LEGACY_FIELD_COUNT, 17);
    assert_eq!(TRADE_FIELD_COUNT, 46);
    assert_eq!(NXT_TRADE_FIELD_COUNT, 46);
    assert_eq!(QUOTE_FIELD_COUNT, 59);
    assert_eq!(OVERSEAS_TRADE_FIELD_COUNT, 25);
    assert_eq!(OVERSEAS_TRADE_LEGACY_FIELD_COUNT, 26);
    for names in [
        OVERSEAS_TRADE_FIELDS.as_slice(),
        NXT_TRADE_FIELDS.as_slice(),
    ] {
        let unique: std::collections::BTreeSet<&&str> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "column names must be unique");
    }
}

/// Live wire, 2026-09-28 KR session: `H0STCNT0` records carried 47 columns and
/// `H0STASP0` 63, the documented 46 and 59 plus appended ones. The leading
/// columns decode when the anchors prove they did not move.
#[test]
fn appended_columns_decode_by_the_documented_leading_columns() {
    let trade_line = &lines("kis_h0stcnt0_5.txt")[0];
    let wider = format!("{trade_line}^APPENDED");
    assert_eq!(trade(&wider).price(), trade(trade_line).price());
    let book_line = &book_lines()[0];
    let wider_book = format!("{book_line}^1^2^3^4");
    assert_eq!(
        book(&wider_book).total_ask_size(),
        book(book_line).total_ask_size()
    );
}

#[test]
fn a_column_inserted_in_front_is_refused_by_the_anchors() {
    let trade_line = &lines("kis_h0stcnt0_5.txt")[0];
    let (head, payload) = trade_line.rsplit_once('|').expect("payload");
    let shifted = format!("{head}|123^{payload}");
    match parse_frame(&shifted, clock()) {
        Err(ProviderError::Malformed { tr, reason, .. }) => {
            assert_eq!(tr, "H0STCNT0");
            assert!(
                reason.contains("moved") || reason.contains("47-column"),
                "{reason}"
            );
        }
        other => panic!("a shifted record must be refused, got {other:?}"),
    }
    let book_line = &book_lines()[0];
    let (head, payload) = book_line.rsplit_once('|').expect("payload");
    let shifted = format!("{head}|7^8^9^10^{payload}");
    assert!(
        parse_frame(&shifted, clock()).is_err(),
        "a shifted book must be refused"
    );
}
