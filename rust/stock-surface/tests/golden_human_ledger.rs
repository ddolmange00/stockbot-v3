//! Human Decision Ledger goldens (`STRATEGY.md` §14, `plan/MEA.md` MEA-13,
//! `stock-domain/migrations/human.sql`).
//!
//! What is pinned here: that `divergence` follows from the two actions rather
//! than from what the row says, that a row claiming otherwise is refused, that
//! the wire shape is the SQL column set exactly, and that half a `raw`/`scale`
//! pair never becomes a quantity.

use stock_domain::numeric::Fixed;
use stock_surface::error::SurfaceError;
use stock_surface::ledger::{
    BrainIntent, HumanAction, HumanDecisionEvent, HumanDecisionRow, RiskDirection, divergence,
};

/// When the fixture decision happened.
const OCCURRED_AT: i64 = 1_700_000_000_000_000_000;

fn row(human_action: HumanAction, brain_intent: BrainIntent) -> HumanDecisionRow {
    HumanDecisionRow {
        event_id: "evt-1".to_string(),
        account_id: "acct-kr-1".to_string(),
        instrument_id: "KR-005930001".to_string(),
        human_action,
        brain_intent,
        divergence: u8::from(divergence(human_action, brain_intent)),
        qty_raw: Some(10),
        qty_scale: Some(0),
        price_raw: Some(71_500),
        price_scale: Some(0),
        scenario_id: Some("scn-1".to_string()),
        scenario_revision: Some(3),
        brain_context_json: "{\"candidate\":\"A\"}".to_string(),
        note: Some("toss manual sell".to_string()),
        occurred_at_ns: OCCURRED_AT,
        ingested_at_ns: OCCURRED_AT + 1_000,
    }
}

// ── derived divergence ───────────────────────────────────────────────────────

#[test]
fn brain_hold_against_human_sell_is_a_divergence() {
    // `STRATEGY.md` §14's own example.
    assert!(divergence(HumanAction::Sell, BrainIntent::Hold));
    let event =
        HumanDecisionEvent::from_row(row(HumanAction::Sell, BrainIntent::Hold)).expect("event");
    assert!(event.divergence());
    assert_eq!(event.human_action(), HumanAction::Sell);
    assert_eq!(event.brain_intent(), BrainIntent::Hold);
}

#[test]
fn agreement_on_direction_is_not_a_divergence() {
    for (human, brain) in [
        (HumanAction::Buy, BrainIntent::Buy),
        (HumanAction::Buy, BrainIntent::Add),
        (HumanAction::Add, BrainIntent::Buy),
        (HumanAction::Sell, BrainIntent::Sell),
        (HumanAction::Sell, BrainIntent::Reduce),
        (HumanAction::Reduce, BrainIntent::Sell),
    ] {
        assert!(!divergence(human, brain), "{human} vs {brain}");
    }
}

#[test]
fn opposite_directions_diverge() {
    for (human, brain) in [
        (HumanAction::Buy, BrainIntent::Sell),
        (HumanAction::Add, BrainIntent::Reduce),
        (HumanAction::Sell, BrainIntent::Buy),
        (HumanAction::Reduce, BrainIntent::Add),
        (HumanAction::Buy, BrainIntent::Hold),
        (HumanAction::Reduce, BrainIntent::Hold),
    ] {
        assert!(divergence(human, brain), "{human} vs {brain}");
    }
}

#[test]
fn an_override_always_diverges() {
    // OVERRIDE has no direction to compare, and the human went around the
    // brain by definition. Guessing "agreement" here would hide exactly the
    // cohort MEA-13 exists to measure.
    assert_eq!(HumanAction::Override.direction(), None);
    for brain in BrainIntent::ALL {
        assert!(divergence(HumanAction::Override, brain), "vs {brain}");
    }
}

#[test]
fn directions_are_the_three_the_book_has() {
    assert_eq!(HumanAction::Buy.direction(), Some(RiskDirection::Increase));
    assert_eq!(
        HumanAction::Reduce.direction(),
        Some(RiskDirection::Decrease)
    );
    assert_eq!(BrainIntent::Hold.direction(), RiskDirection::Flat);
}

#[test]
fn a_forged_divergence_flag_is_refused() {
    let mut forged = row(HumanAction::Sell, BrainIntent::Hold);
    assert_eq!(forged.divergence, 1);
    forged.divergence = 0;

    let error = HumanDecisionEvent::from_row(forged).expect_err("forged flag");
    assert_eq!(
        error,
        SurfaceError::DivergenceMismatch {
            stated: false,
            derived: true,
        }
    );
}

#[test]
fn an_invented_divergence_flag_is_refused_too() {
    let mut forged = row(HumanAction::Buy, BrainIntent::Buy);
    assert_eq!(forged.divergence, 0);
    forged.divergence = 1;

    assert_eq!(
        HumanDecisionEvent::from_row(forged).expect_err("forged flag"),
        SurfaceError::DivergenceMismatch {
            stated: true,
            derived: false,
        }
    );
}

#[test]
fn a_divergence_column_outside_zero_and_one_is_refused() {
    let mut forged = row(HumanAction::Buy, BrainIntent::Buy);
    forged.divergence = 2;
    assert!(matches!(
        HumanDecisionEvent::from_row(forged),
        Err(SurfaceError::InvalidField { .. })
    ));
}

// ── column shape ─────────────────────────────────────────────────────────────

#[test]
fn the_row_round_trips_through_the_sql_columns() {
    let event =
        HumanDecisionEvent::from_row(row(HumanAction::Sell, BrainIntent::Hold)).expect("event");
    let round_tripped = HumanDecisionEvent::from_row(event.to_row()).expect("round trip");
    assert_eq!(round_tripped, event);

    let json = serde_json::to_string(&event).expect("serialize");
    let back: HumanDecisionEvent = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(back, event);
    // The serialised shape is the table, not the in-memory struct: integer
    // pairs, not a `Fixed` object, and 0/1 rather than a boolean.
    assert!(json.contains("\"qty_raw\":10"));
    assert!(json.contains("\"qty_scale\":0"));
    assert!(json.contains("\"price_raw\":71500"));
    assert!(json.contains("\"divergence\":1"));
    assert!(!json.contains("\"divergence\":true"));
}

#[test]
fn quantities_and_prices_keep_their_scale() {
    let mut scaled = row(HumanAction::Buy, BrainIntent::Buy);
    scaled.qty_raw = Some(1_250);
    scaled.qty_scale = Some(3);
    let event = HumanDecisionEvent::from_row(scaled).expect("event");

    assert_eq!(event.qty(), Some(Fixed::new(1_250, 3).expect("qty")));
    assert_eq!(event.to_row().qty_scale, Some(3));
}

#[test]
fn a_quantity_without_its_scale_is_malformed() {
    let mut half = row(HumanAction::Buy, BrainIntent::Buy);
    half.qty_scale = None;
    assert!(matches!(
        HumanDecisionEvent::from_row(half),
        Err(SurfaceError::MissingField(_))
    ));

    let mut half = row(HumanAction::Buy, BrainIntent::Buy);
    half.price_raw = None;
    assert!(matches!(
        HumanDecisionEvent::from_row(half),
        Err(SurfaceError::MissingField(_))
    ));
}

#[test]
fn an_absent_quantity_is_absent_not_zero() {
    let mut without = row(HumanAction::Override, BrainIntent::Hold);
    without.qty_raw = None;
    without.qty_scale = None;
    without.price_raw = None;
    without.price_scale = None;

    let event = HumanDecisionEvent::from_row(without).expect("event");
    assert_eq!(event.qty(), None);
    assert_eq!(event.price(), None);
    assert_eq!(event.to_row().qty_raw, None);
}

#[test]
fn a_non_positive_quantity_is_refused() {
    let mut zero = row(HumanAction::Buy, BrainIntent::Buy);
    zero.qty_raw = Some(0);
    assert!(matches!(
        HumanDecisionEvent::from_row(zero),
        Err(SurfaceError::InvalidField { .. })
    ));

    let mut negative = row(HumanAction::Buy, BrainIntent::Buy);
    negative.price_raw = Some(-1);
    assert!(matches!(
        HumanDecisionEvent::from_row(negative),
        Err(SurfaceError::InvalidField { .. })
    ));
}

#[test]
fn a_scale_outside_the_contract_is_refused() {
    let mut wide = row(HumanAction::Buy, BrainIntent::Buy);
    wide.qty_scale = Some(19);
    assert!(HumanDecisionEvent::from_row(wide).is_err());

    let mut negative_scale = row(HumanAction::Buy, BrainIntent::Buy);
    negative_scale.qty_scale = Some(-1);
    assert!(HumanDecisionEvent::from_row(negative_scale).is_err());
}

#[test]
fn a_scenario_revision_without_its_scenario_is_refused() {
    let mut orphan = row(HumanAction::Buy, BrainIntent::Buy);
    orphan.scenario_id = None;
    assert!(matches!(
        HumanDecisionEvent::from_row(orphan),
        Err(SurfaceError::MissingField(_))
    ));
}

#[test]
fn the_brain_context_snapshot_is_required() {
    let mut blank = row(HumanAction::Buy, BrainIntent::Buy);
    blank.brain_context_json = "   ".to_string();
    assert!(matches!(
        HumanDecisionEvent::from_row(blank),
        Err(SurfaceError::InvalidField { .. })
    ));
}

#[test]
fn a_blank_note_is_refused_rather_than_stored_as_text() {
    let mut blank = row(HumanAction::Buy, BrainIntent::Buy);
    blank.note = Some(String::new());
    assert!(HumanDecisionEvent::from_row(blank).is_err());

    let mut absent = row(HumanAction::Buy, BrainIntent::Buy);
    absent.note = None;
    assert_eq!(
        HumanDecisionEvent::from_row(absent).expect("event").note(),
        None
    );
}

#[test]
fn a_row_cannot_be_ingested_before_it_happened() {
    let mut backwards = row(HumanAction::Buy, BrainIntent::Buy);
    backwards.ingested_at_ns = OCCURRED_AT - 1;
    assert!(matches!(
        HumanDecisionEvent::from_row(backwards),
        Err(SurfaceError::InvalidField { .. })
    ));
}

#[test]
fn blank_identities_are_refused() {
    let mutations: [fn(&mut HumanDecisionRow); 3] = [
        |target| target.event_id = " ".to_string(),
        |target| target.account_id = String::new(),
        |target| target.instrument_id = "\t".to_string(),
    ];
    for mutate in mutations {
        let mut blank = row(HumanAction::Buy, BrainIntent::Buy);
        mutate(&mut blank);
        assert!(HumanDecisionEvent::from_row(blank).is_err());
    }
}

#[test]
fn the_action_vocabulary_is_the_sql_check_constraint() {
    let codes: Vec<&str> = HumanAction::ALL.iter().map(|a| a.code()).collect();
    assert_eq!(codes, vec!["BUY", "SELL", "ADD", "REDUCE", "OVERRIDE"]);
    for action in HumanAction::ALL {
        assert_eq!(HumanAction::from_code(action.code()), Ok(action));
    }
    assert!(HumanAction::from_code("HOLD").is_err());

    let intents: Vec<&str> = BrainIntent::ALL.iter().map(|b| b.code()).collect();
    assert_eq!(intents, vec!["HOLD", "BUY", "SELL", "ADD", "REDUCE"]);
    assert!(BrainIntent::from_code("OVERRIDE").is_err());
}

#[test]
fn an_unknown_column_is_refused_at_the_wire() {
    let event =
        HumanDecisionEvent::from_row(row(HumanAction::Sell, BrainIntent::Hold)).expect("event");
    let json = serde_json::to_string(&event).expect("serialize");
    let extended = json.replace("{\"event_id\"", "{\"outcome_pnl\":1,\"event_id\"");
    // MEA-13 keeps outcome quality out of this row; an unknown column is a
    // schema drift, not something to ignore.
    assert!(serde_json::from_str::<HumanDecisionEvent>(&extended).is_err());
}
