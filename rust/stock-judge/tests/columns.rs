//! The host's column builder: every blank cell carries its cause, a column that does not fit
//! the subjects or a name given twice refuses, the feature layer's columns come in whole.

use std::collections::BTreeMap;

use stock_domain::numeric::Fixed;
use stock_judge::MatrixInputBuilder;
use stock_judge::columns::{input_missing, input_stale};
use stock_strategy::eval::{Column, Kleene};

#[test]
fn each_blank_cell_keeps_its_cause_and_the_values_land_by_subject() {
    let mut builder = MatrixInputBuilder::new(3);
    builder
        .truths(
            "lot_holds_shares",
            [Ok(true), Err(input_missing("broker_truth")), Ok(false)],
        )
        .expect("truths");
    builder
        .numbers(
            "stop",
            [
                Ok(Fixed::new(100, 0).expect("fixed")),
                Ok(Fixed::new(90, 0).expect("fixed")),
                Err(input_stale("quote", 7)),
            ],
        )
        .expect("numbers");
    builder
        .codes(
            "truth_state",
            [
                Ok("MATCHED".to_owned()),
                Ok("LAPSED".to_owned()),
                Ok("MATCHED".to_owned()),
            ],
        )
        .expect("codes");
    let input = builder.build().expect("input");
    let Some(Column::Bool(words)) = input.columns.get("lot_holds_shares") else {
        panic!("a truth column");
    };
    assert_eq!(Kleene::lane(words, 0), Some(true));
    assert_eq!(Kleene::lane(words, 1), None);
    assert_eq!(Kleene::lane(words, 2), Some(false));
    assert_eq!(
        input
            .causes
            .get(&("lot_holds_shares".to_owned(), 1))
            .map(String::as_str),
        Some("INPUT_MISSING{input=broker_truth}")
    );
    let Some(Column::Number(stops)) = input.columns.get("stop") else {
        panic!("a number column");
    };
    assert_eq!(stops[2], None);
    assert_eq!(
        input
            .causes
            .get(&("stop".to_owned(), 2))
            .map(String::as_str),
        Some("INPUT_STALE{input=quote,as_of=7}")
    );
}

#[test]
fn a_column_that_does_not_fit_or_a_name_given_twice_refuses() {
    let mut builder = MatrixInputBuilder::new(2);
    assert!(
        builder.truths("legs_open", [Ok(true)]).is_err(),
        "one cell for two subjects"
    );
    builder
        .truths("legs_open", [Ok(true), Ok(false)])
        .expect("fits");
    assert!(
        builder.truths("legs_open", [Ok(true), Ok(false)]).is_err(),
        "twice"
    );
    let mut causes = BTreeMap::new();
    causes.insert(
        ("mark".to_owned(), 0),
        "FEATURE_NOT_BUILT{feature=mark}".to_owned(),
    );
    builder
        .supplied(
            vec![("mark".to_owned(), Column::Number(vec![None, None]))],
            causes,
        )
        .expect("the feature layer's");
    assert!(
        builder
            .supplied(
                vec![("legs_open".to_owned(), Column::Number(vec![None, None]))],
                BTreeMap::new()
            )
            .is_err(),
        "a feature column under a name already given"
    );
    let input = builder.build().expect("input");
    assert_eq!(
        input
            .causes
            .get(&("mark".to_owned(), 0))
            .map(String::as_str),
        Some("FEATURE_NOT_BUILT{feature=mark}")
    );
}
