//! Golden: quote normalization (S8 E-3 spec §2, IN-0056, GPT-PROPOSAL-0001 §5).
//!
//! The expectation table being pinned:
//!
//! | raw condition | quality |
//! |---|---|
//! | `best ask == best bid` | `LOCKED`, prices and sizes kept |
//! | `best bid > best ask` | `CROSSED` |
//! | all ask levels zero, bid present | `ONE_SIDED { missing: ASK }` |
//! | both sides zero | `EMPTY` — a real state, folded into capability `MISSING` |
//! | otherwise valid, `ingested - occurred > SLA` | `STALE`, raw values untouched |

use stock_domain::numeric::Fixed;
use stock_provider::error::ProviderError;
use stock_provider::kis::fields::{QUOTE_FIELDS, index_of};
use stock_provider::kis::frame::{KisQuoteFrame, KisRecord, SessionClock, parse_frame};
use stock_provider::quote::{
    CanonicalQuote, Level, QuoteCheckpoint, QuoteQuality, QuoteQualityKind, SPREAD_BASIS,
    SPREAD_BPS_SCALE, Side, Venue, normalize, normalize_trade_top,
};

const SESSION_MIDNIGHT_NS: i64 = 1_789_916_400_000_000_000;
const NS: i64 = 1_000_000_000;
/// `09:30:20 KST`.
const INGEST_NS: i64 = SESSION_MIDNIGHT_NS + 34_220 * NS;
/// 5s — generous enough that no fixture is stale by accident.
const SLA_NS: i64 = 5 * NS;

/// Raw `^`-split payload of fixture book `index`.
fn fixture_payload(index: usize) -> Vec<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feed/kis_h0stasp0_3.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .nth(index)
        .expect("fixture line")
        .splitn(4, '|')
        .nth(3)
        .expect("payload")
        .split('^')
        .map(str::to_string)
        .collect()
}

fn krx() -> Venue {
    Venue::new("KRX").expect("non-blank venue")
}

#[test]
fn quote_checkpoint_preserves_actual_unusable_conditions_and_receipt_clocks() {
    let mut quotes: Vec<_> = books()
        .iter()
        .map(|frame| normalize(frame, &krx(), Some(7), 0, INGEST_NS, SLA_NS).unwrap())
        .collect();
    quotes.push(normal_quote(INGEST_NS, INGEST_NS));
    quotes.push(normal_quote(INGEST_NS - 6 * NS, INGEST_NS));
    for original in quotes {
        let saved = original.checkpoint(INGEST_NS + NS, SLA_NS).unwrap();
        let saved: QuoteCheckpoint =
            serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        let restored =
            CanonicalQuote::restore_checkpoint(&saved, SLA_NS, INGEST_NS + 30 * NS).unwrap();
        assert_eq!(
            restored, original,
            "restoration does not become a new receipt"
        );
        assert_eq!(restored.spread_bps(), original.spread_bps());
        assert!(
            CanonicalQuote::restore_checkpoint(&saved, SLA_NS + 1, INGEST_NS + 30 * NS).is_err()
        );
    }
}

#[test]
fn quote_checkpoint_rejects_fabricated_quality_ladder_or_receipt() {
    let original = normal_quote(INGEST_NS - 6 * NS, INGEST_NS);
    let saved = original.checkpoint(INGEST_NS, SLA_NS).unwrap();
    let value = serde_json::to_value(&saved).unwrap();
    let mut cases = Vec::new();
    let mut bad = value.clone();
    bad["quality"] = serde_json::json!("NORMAL");
    cases.push(bad);
    let mut bad = value.clone();
    bad["available_at_ns"] = serde_json::json!(INGEST_NS - 1);
    cases.push(bad);
    let mut bad = value.clone();
    bad["ingested_at_ns"] = serde_json::json!(INGEST_NS + 1);
    cases.push(bad);
    let mut bad = value.clone();
    bad["depth"][0][0]["price"]["raw"] = serde_json::json!(1);
    cases.push(bad);
    let mut bad = value;
    bad["revision"] = serde_json::json!(1);
    bad["source_seq"] = serde_json::Value::Null;
    cases.push(bad);
    for value in cases {
        let bad: QuoteCheckpoint = serde_json::from_value(value).unwrap();
        assert!(CanonicalQuote::restore_checkpoint(&bad, SLA_NS, INGEST_NS).is_err());
    }
    assert_eq!(original.checkpoint(INGEST_NS, SLA_NS).unwrap(), saved);
}

fn won(raw: i64) -> Fixed {
    Fixed::new(raw, 0).expect("scale 0")
}

fn books() -> Vec<KisQuoteFrame> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/feed/kis_h0stasp0_3.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {path:?}: {err}"));
    let clock = SessionClock::new(SESSION_MIDNIGHT_NS, INGEST_NS).expect("ordered clock");
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(
            |line| match parse_frame(line, clock).expect("parses").pop() {
                Some(KisRecord::Quote(frame)) => *frame,
                other => panic!("expected a quote record, got {other:?}"),
            },
        )
        .collect()
}

/// A synthetic two-sided book, so `NORMAL` and `STALE` have a subject.
fn normal_quote(occurred_at_ns: i64, ingested_at_ns: i64) -> CanonicalQuote {
    let frame = parse_frame(
        &synthetic_line(occurred_at_ns),
        SessionClock::new(SESSION_MIDNIGHT_NS, ingested_at_ns).expect("ordered clock"),
    )
    .expect("parses");
    match frame.into_iter().next() {
        Some(KisRecord::Quote(frame)) => {
            normalize(&frame, &krx(), Some(7), 0, ingested_at_ns, SLA_NS).expect("normalizes")
        }
        other => panic!("expected a quote record, got {other:?}"),
    }
}

/// Builds an `H0STASP0` line with `bid1 = 69990`, `ask1 = 70010` at the given
/// instant, and one padded (`0`) depth slot per side.
fn synthetic_line(occurred_at_ns: i64) -> String {
    let seconds = (occurred_at_ns - SESSION_MIDNIGHT_NS) / NS;
    let hhmmss = format!(
        "{:02}{:02}{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    );
    let asks: Vec<String> = (0..10)
        .map(|i| if i == 9 { 0 } else { 70_010 + i * 10 }.to_string())
        .collect();
    let bids: Vec<String> = (0..10)
        .map(|i| if i == 9 { 0 } else { 69_990 - i * 10 }.to_string())
        .collect();
    let ask_sizes: Vec<String> = (0..10)
        .map(|i| if i == 9 { 0 } else { 100 - i }.to_string())
        .collect();
    let bid_sizes: Vec<String> = (0..10)
        .map(|i| if i == 9 { 0 } else { 200 - i }.to_string())
        .collect();
    let tail = [
        "855", "1791", "0", "0", "0", "0", "0", "0", "0", "0", "150500", "0", "0", "0", "0", "0",
    ];
    let mut fields = vec!["005930".to_string(), hhmmss, "0".to_string()];
    fields.extend(asks);
    fields.extend(bids);
    fields.extend(ask_sizes);
    fields.extend(bid_sizes);
    fields.extend(tail.iter().map(|value| (*value).to_string()));
    format!("0|H0STASP0|1|{}", fields.join("^"))
}

#[test]
fn locked_book_keeps_its_prices_and_sizes() {
    let quote = normalize(&books()[0], &krx(), Some(1), 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(quote.quality(), QuoteQuality::Locked);
    let bid = quote.bid().expect("bid present");
    let ask = quote.ask().expect("ask present");
    assert_eq!(bid.price(), won(70_000));
    assert_eq!(bid.size(), won(125));
    assert_eq!(ask.price(), won(70_000));
    assert_eq!(ask.size(), won(120));
    // A locked book has a real, zero spread. It is not fabricated and not None.
    assert_eq!(
        quote.spread_bps().expect("computable"),
        Some(Fixed::new(0, SPREAD_BPS_SCALE).expect("scale"))
    );
    assert_eq!(quote.venue().as_str(), "KRX");
    assert_eq!(quote.source_seq(), Some(1));
    assert_eq!(quote.revision(), 0);
    assert_eq!(quote.quality().kind().code(), "LOCKED");
    assert_eq!(quote.quality().kind(), QuoteQualityKind::Locked);
}

#[test]
fn crossed_book_is_labelled_not_repaired() {
    let quote = normalize(&books()[1], &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(quote.quality(), QuoteQuality::Crossed);
    assert_eq!(quote.bid().expect("bid").price(), won(70_010));
    assert_eq!(quote.ask().expect("ask").price(), won(70_000));
    // The inversion is visible as a negative spread rather than an absolute
    // value that would look like a tight, tradeable book.
    let spread = quote
        .spread_bps()
        .expect("computable")
        .expect("both sides present");
    assert!(
        spread.raw() < 0,
        "crossed spread must stay negative: {spread:?}"
    );
}

#[test]
fn one_sided_book_keeps_the_missing_side_missing() {
    let quote = normalize(&books()[2], &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(
        quote.quality(),
        QuoteQuality::OneSided { missing: Side::Ask }
    );
    assert_eq!(
        quote.ask(),
        None,
        "an empty side must not become a zero-price level"
    );
    assert_eq!(quote.bid().expect("bid").price(), won(210_400));
    assert_eq!(
        quote.spread_bps().expect("computable"),
        None,
        "no ask means no spread"
    );
    assert_eq!(
        quote.quality().kind(),
        QuoteQualityKind::OneSided,
        "the contract string loses the side, the value keeps it"
    );
    assert!(
        quote.depth().iter().all(|(_, ask)| ask.is_none()),
        "every padded ask slot must be absent"
    );
    assert_eq!(quote.depth().len(), 10);
    assert_eq!(quote.depth()[0].0.expect("bid level").size(), won(42));
}

#[test]
fn a_zero_size_level_is_not_liquidity() {
    // `Level` refuses a zero size directly, so a padded slot can never be
    // lifted into a level by any path.
    assert!(matches!(
        Level::new(won(70_000), won(0)),
        Err(ProviderError::NonPositive { .. })
    ));
    assert!(matches!(
        Level::new(won(0), won(10)),
        Err(ProviderError::NonPositive { .. })
    ));
    // The one-sided fixture's padded ask slots are exactly that case.
    let quote = normalize(&books()[2], &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert!(quote.depth().iter().all(|(_, ask)| ask.is_none()));
}

#[test]
fn spread_is_measured_against_the_mid_with_no_zero_denominator() {
    assert_eq!(SPREAD_BASIS, "MID");
    let occurred = SESSION_MIDNIGHT_NS + 34_200 * NS;
    let quote = normal_quote(occurred, occurred);
    assert_eq!(quote.quality(), QuoteQuality::Normal);
    // bid 69_990, ask 70_010 -> 2 * 20 * 10_000 / 140_000 = 2.857... bps
    assert_eq!(
        quote.spread_bps().expect("computable"),
        Some(Fixed::new(286, SPREAD_BPS_SCALE).expect("scale"))
    );

    // One side absent -> no spread at all, rather than a value over a zero or
    // half-known mid.
    let one_sided = normalize(&books()[2], &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(one_sided.spread_bps().expect("computable"), None);
}

#[test]
fn stale_comes_only_from_the_sla_and_never_edits_the_values() {
    let occurred = SESSION_MIDNIGHT_NS + 34_200 * NS;
    let fresh = normal_quote(occurred, occurred + SLA_NS);
    assert_eq!(
        fresh.quality(),
        QuoteQuality::Normal,
        "exactly at the SLA is not stale"
    );

    let stale = normal_quote(occurred, occurred + SLA_NS + 1);
    assert_eq!(stale.quality(), QuoteQuality::Stale);
    assert_eq!(
        stale.bid(),
        fresh.bid(),
        "staleness must not touch the book"
    );
    assert_eq!(stale.ask(), fresh.ask());
    assert_eq!(stale.depth(), fresh.depth());
    assert_eq!(stale.spread_bps(), fresh.spread_bps());
}

#[test]
fn a_data_condition_outranks_staleness() {
    // The crossed fixture ingested far later than it occurred: it stays
    // CROSSED, because losing that fact behind STALE would let it be retried
    // as merely late.
    let late = INGEST_NS + 3_600 * NS;
    let quote = normalize(&books()[1], &krx(), None, 0, late, 1).expect("normalizes");
    assert_eq!(quote.quality(), QuoteQuality::Crossed);

    let locked = normalize(&books()[0], &krx(), None, 0, late, 1).expect("normalizes");
    assert_eq!(locked.quality(), QuoteQuality::Locked);

    let one_sided = normalize(&books()[2], &krx(), None, 0, late, 1).expect("normalizes");
    assert_eq!(
        one_sided.quality(),
        QuoteQuality::OneSided { missing: Side::Ask }
    );
}

#[test]
fn a_negative_sla_is_refused() {
    assert!(matches!(
        normalize(&books()[0], &krx(), None, 0, INGEST_NS, -1),
        Err(ProviderError::NegativeWindow {
            what: "quote sla_ns",
            ..
        })
    ));
}

#[test]
fn a_quote_ingested_after_now_is_refused() {
    assert!(matches!(
        normalize(&books()[0], &krx(), None, 0, INGEST_NS - 1, SLA_NS),
        Err(ProviderError::TimestampFromFuture { .. })
    ));
}

#[test]
fn two_sides_at_different_scales_cannot_be_compared() {
    let frame = &books()[0];
    let bid = Level::new(won(70_000), won(10)).expect("level");
    let ask = Level::new(
        Fixed::new(7_000_000, 2).expect("scale 2"),
        Fixed::new(10, 2).expect("scale 2"),
    )
    .expect("level");
    assert!(matches!(
        CanonicalQuote::new(
            frame.instrument_id().clone(),
            krx(),
            Some(bid),
            Some(ask),
            vec![(Some(bid), Some(ask))],
            frame.pit(),
            None,
            0,
            INGEST_NS,
            SLA_NS,
        ),
        Err(ProviderError::InconsistentScale { .. })
    ));
}

#[test]
fn an_empty_book_is_a_quality_not_an_error() {
    let frame = &books()[0];
    let quote = CanonicalQuote::new(
        frame.instrument_id().clone(),
        krx(),
        None,
        None,
        vec![(None, None)],
        frame.pit(),
        None,
        0,
        INGEST_NS,
        SLA_NS,
    )
    .expect("an empty book really was published");
    assert_eq!(quote.quality(), QuoteQuality::Empty);
    assert_eq!(quote.quality().kind().code(), "EMPTY");
    assert_eq!(quote.bid(), None);
    assert_eq!(quote.ask(), None);
    assert_eq!(quote.spread_bps().expect("computable"), None);
    // An empty frame that is also old stays EMPTY: the consumer folds EMPTY
    // into capability MISSING, which is stricter than STALE either way.
    let stale_clock = CanonicalQuote::new(
        frame.instrument_id().clone(),
        krx(),
        None,
        None,
        vec![(None, None)],
        frame.pit(),
        None,
        0,
        INGEST_NS + 3_600 * NS,
        1,
    )
    .expect("still a quote");
    assert_eq!(stale_clock.quality(), QuoteQuality::Empty);
}

/// A whole pre-open `H0STASP0` frame, zero on both sides, normalizes rather
/// than erroring.
#[test]
fn a_pre_open_frame_with_no_liquidity_normalizes_to_empty() {
    let mut payload = vec!["0".to_string(); QUOTE_FIELDS.len()];
    payload[index_of(&QUOTE_FIELDS, "MKSC_SHRN_ISCD")] = "005930".to_string();
    payload[index_of(&QUOTE_FIELDS, "BSOP_HOUR")] = "083000".to_string();
    let line = format!("0|H0STASP0|1|{}", payload.join("^"));
    let clock = SessionClock::new(SESSION_MIDNIGHT_NS, INGEST_NS).expect("ordered clock");
    let frame = match parse_frame(&line, clock).expect("parses").pop() {
        Some(KisRecord::Quote(frame)) => *frame,
        other => panic!("expected a quote record, got {other:?}"),
    };
    let quote = normalize(&frame, &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(quote.quality(), QuoteQuality::Empty);
    assert!(
        quote
            .depth()
            .iter()
            .all(|(bid, ask)| bid.is_none() && ask.is_none())
    );
}

#[test]
fn a_priced_zero_size_slot_is_padding_but_a_sized_zero_price_is_not() {
    let frame = &books()[0];
    // Size 0 at any price is padding: the level is simply absent.
    let quote = normalize(frame, &krx(), None, 0, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(quote.depth().len(), 10);

    // Size at price 0 is neither padding nor liquidity, so it is refused.
    let mut payload: Vec<String> = fixture_payload(2);
    payload[index_of(&QUOTE_FIELDS, "ASKP_RSQN1")] = "11".to_string();
    let line = format!("0|H0STASP0|1|{}", payload.join("^"));
    let clock = SessionClock::new(SESSION_MIDNIGHT_NS, INGEST_NS).expect("ordered clock");
    let frame = match parse_frame(&line, clock).expect("parses").pop() {
        Some(KisRecord::Quote(frame)) => *frame,
        other => panic!("expected a quote record, got {other:?}"),
    };
    assert!(matches!(
        normalize(&frame, &krx(), None, 0, INGEST_NS, SLA_NS),
        Err(ProviderError::NonPositive {
            what: "quote level has size at price 0",
            ..
        })
    ));
}

#[test]
fn the_top_of_book_must_be_the_best_level_of_the_ladder() {
    let frame = &books()[0];
    let best = Level::new(won(70_000), won(10)).expect("level");
    let worse = Level::new(won(69_900), won(10)).expect("level");
    let ask = Level::new(won(70_100), won(10)).expect("level");
    assert!(matches!(
        CanonicalQuote::new(
            frame.instrument_id().clone(),
            krx(),
            Some(worse),
            Some(ask),
            vec![(Some(best), Some(ask))],
            frame.pit(),
            None,
            0,
            INGEST_NS,
            SLA_NS,
        ),
        Err(ProviderError::InconsistentQuote { .. })
    ));
}

#[test]
fn a_ladder_that_steps_the_wrong_way_or_has_a_hole_is_refused() {
    let frame = &books()[0];
    let level = |price: i64| Level::new(won(price), won(10)).expect("level");
    let ask = level(70_100);

    // Bids must descend.
    assert!(matches!(
        CanonicalQuote::new(
            frame.instrument_id().clone(),
            krx(),
            Some(level(70_000)),
            Some(ask),
            vec![
                (Some(level(70_000)), Some(ask)),
                (Some(level(70_010)), None),
            ],
            frame.pit(),
            None,
            0,
            INGEST_NS,
            SLA_NS,
        ),
        Err(ProviderError::InconsistentQuote { .. })
    ));

    // A present level below an empty slot is a hole.
    assert!(matches!(
        CanonicalQuote::new(
            frame.instrument_id().clone(),
            krx(),
            Some(level(70_000)),
            Some(ask),
            vec![
                (Some(level(70_000)), Some(ask)),
                (None, None),
                (Some(level(69_900)), None),
            ],
            frame.pit(),
            None,
            0,
            INGEST_NS,
            SLA_NS,
        ),
        Err(ProviderError::InconsistentQuote { .. })
    ));
}

#[test]
fn a_correction_must_say_what_it_corrects() {
    let frame = &books()[0];
    // revision > 0 with no source_seq has no correction chain to hang on.
    assert!(matches!(
        normalize(frame, &krx(), None, 1, INGEST_NS, SLA_NS),
        Err(ProviderError::InconsistentQuote { .. })
    ));
    let corrected = normalize(frame, &krx(), Some(42), 1, INGEST_NS, SLA_NS).expect("normalizes");
    assert_eq!(corrected.revision(), 1);
    assert_eq!(corrected.source_seq(), Some(42));

    // An empty depth ladder is not a quote either.
    assert!(matches!(
        CanonicalQuote::new(
            frame.instrument_id().clone(),
            krx(),
            None,
            None,
            Vec::new(),
            frame.pit(),
            None,
            0,
            INGEST_NS,
            SLA_NS,
        ),
        Err(ProviderError::InconsistentQuote { .. })
    ));
}

#[test]
fn a_blank_venue_is_refused() {
    assert!(matches!(
        Venue::new("  "),
        Err(ProviderError::BlankRegistryField { field: "venue", .. })
    ));
}

/// The KR book's stated totals ride on the quote (a zero is a stated empty side), survive a
/// checkpoint, and a checkpoint saved before they were kept still loads — with no totals,
/// never zeros.
#[test]
fn the_stated_totals_ride_on_the_quote_and_old_checkpoints_still_load() {
    for frame in books() {
        let quote = normalize(&frame, &krx(), Some(7), 0, INGEST_NS, SLA_NS).unwrap();
        assert_eq!(quote.total_bid_size(), Some(frame.total_bid_size()));
        assert_eq!(quote.total_ask_size(), Some(frame.total_ask_size()));
        let saved = quote.checkpoint(INGEST_NS + NS, SLA_NS).unwrap();
        let mut json = serde_json::to_value(&saved).unwrap();
        assert!(json.get("total_bid_size").is_some());
        let map = json.as_object_mut().unwrap();
        map.remove("total_bid_size");
        map.remove("total_ask_size");
        let old: QuoteCheckpoint = serde_json::from_value(json).unwrap();
        let restored =
            CanonicalQuote::restore_checkpoint(&old, SLA_NS, INGEST_NS + 30 * NS).unwrap();
        assert_eq!(
            (restored.total_bid_size(), restored.total_ask_size()),
            (None, None)
        );
        assert_eq!(restored.depth(), quote.depth());
    }
    let negative = Fixed::new(-1, 0).unwrap();
    assert!(
        normal_quote(INGEST_NS, INGEST_NS)
            .with_totals(Some(negative), None)
            .is_err()
    );
}

/// FIX-1021 §2-5: a name the collector carries on the trade feed alone takes its top of book
/// from the print — `BIDP1`/`BIDP_RSQN1`, `ASKP1`/`ASKP_RSQN1` — as a one-level quote under the
/// book's own rules; a zero size is an absent side, and a malformed book column refuses the top
/// of book, never the print.
#[test]
fn a_trade_print_carries_its_top_of_book() {
    let line = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/feed/kis_h0stcnt0_5.txt"),
    )
    .expect("fixture")
    .lines()
    .map(str::trim)
    .find(|line| !line.is_empty() && !line.starts_with('#'))
    .expect("a trade line")
    .to_string();
    // 09:30:00 print received at 09:30:01.
    let clock = SessionClock::new(SESSION_MIDNIGHT_NS, SESSION_MIDNIGHT_NS + 34_201 * NS)
        .expect("clock");
    let trade = |line: &str| match parse_frame(line, clock).expect("parses").pop() {
        Some(KisRecord::Trade(frame)) => *frame,
        other => panic!("expected a trade, got {other:?}"),
    };
    let frame = trade(&line);
    let quote = normalize_trade_top(&frame, &krx(), SESSION_MIDNIGHT_NS + 34_202 * NS, SLA_NS)
        .expect("a top of book");
    assert_eq!(
        quote.bid(),
        Some(Level::new(won(70_000), won(980)).expect("bid"))
    );
    assert_eq!(
        quote.ask(),
        Some(Level::new(won(70_010), won(1_200)).expect("ask"))
    );
    assert_eq!(quote.depth().len(), 1);
    assert_eq!(quote.quality().kind(), QuoteQualityKind::Normal);
    assert_eq!(quote.pit(), frame.pit());

    let mut fields: Vec<String> = line
        .splitn(4, '|')
        .nth(3)
        .expect("payload")
        .split('^')
        .map(str::to_string)
        .collect();
    let ask_size = index_of(&stock_provider::kis::fields::TRADE_FIELDS, "ASKP_RSQN1");
    fields[ask_size] = "0".to_string();
    let one_sided = trade(&format!("0|H0STCNT0|1|{}", fields.join("^")));
    let quote = normalize_trade_top(
        &one_sided,
        &krx(),
        SESSION_MIDNIGHT_NS + 34_202 * NS,
        SLA_NS,
    )
    .expect("a top of book");
    assert_eq!(quote.ask(), None, "a zero size is no liquidity");
    assert_eq!(quote.quality().kind(), QuoteQualityKind::OneSided);
    fields[ask_size] = "x".to_string();
    let malformed = trade(&format!("0|H0STCNT0|1|{}", fields.join("^")));
    assert!(
        malformed.top_of_book().is_err(),
        "the book column refuses the top of book"
    );
    assert_eq!(malformed.price(), frame.price(), "never the print");
}
