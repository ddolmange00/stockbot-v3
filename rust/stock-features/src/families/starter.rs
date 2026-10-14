//! `in_starter_band` — the starter row's band (`stock_strategy::swing_ladder::decide_starter_band`,
//! de M17 / D9): the print (the decision event's price) against the candidate's `E`, approached
//! from the side the package's axis states, within its band (`|p − E|·10⁴ ≤ band·E`). The print and
//! `E` compare raw, as the runner's and the planner's starter checks do (no scale alignment — the
//! hot set's own check requires one scale; a V-item). The refusal reason
//! (`ALREADY_CROSSED_ANCHOR` …) is the record's, not the column's.

use stock_strategy::swing_ladder::{ApproachSide, decide_starter_band};

use super::{Cell, Ctx, Value, missing, undefined};
use crate::anchors::{Subject, params};

/// `in_starter_band` (module doc).
pub(super) fn in_starter_band(_: &Ctx<'_>, _: usize, subject: &Subject) -> Cell {
    const F: &str = "in_starter_band";
    let print = subject
        .anchors
        .decision_price
        .ok_or_else(|| missing("quote"))?;
    let entry = subject
        .anchors
        .entry_e
        .ok_or_else(|| undefined(F, "no_entry"))?;
    let param = |key: &str| {
        subject
            .params
            .get(key)
            .copied()
            .ok_or_else(|| missing("package"))
    };
    let band = u32::try_from(param(params::STARTER_BAND_BP)?)
        .map_err(|_| undefined(F, "band_out_of_range"))?;
    let approach = match param(params::STARTER_APPROACH)? {
        0 => ApproachSide::Below,
        1 => ApproachSide::Above,
        _ => return Err(undefined(F, "approach_out_of_range")),
    };
    let decision = decide_starter_band(
        i128::from(print.price.raw()),
        i128::from(entry.raw()),
        approach,
        band,
    );
    Ok(Value::Bool(decision.eligible))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use stock_domain::quality::Quality;
    use stock_strategy::eval::{Column, Kleene};

    use super::super::fixtures::{lot, p};
    use crate::anchors::{DecisionPrice, Subject, params};
    use crate::{AsOf, FeatureLayer, Sources};

    fn candidate(print: Option<i64>) -> Subject {
        let mut subject = lot(0);
        subject.anchors.entry_e = Some(p(10_000));
        subject.anchors.decision_price = print.map(|raw| DecisionPrice {
            price: p(raw),
            quality: Quality::Healthy,
            observed_ns: 1,
        });
        subject.params = BTreeMap::from([
            (params::STARTER_BAND_BP, 300),
            (params::STARTER_APPROACH, 0),
        ]);
        subject
    }

    /// From below with a 300 bp band at E 10,000: 9,800 is in it, 9,600 outside, 10,000 already
    /// crossed; no print says so.
    #[test]
    fn the_starter_band_reads_the_print_against_e() {
        let subjects = [
            candidate(Some(9_800)),
            candidate(Some(9_600)),
            candidate(Some(10_000)),
            candidate(None),
        ];
        let (columns, causes) = FeatureLayer::new(Sources::default())
            .subject_columns(&["in_starter_band"], &subjects, AsOf::at(1))
            .expect("supply");
        let Column::Bool(words) = &columns[0].1 else {
            panic!("a truth column");
        };
        let cells: Vec<Result<bool, String>> = (0..subjects.len())
            .map(|i| {
                Kleene::<u64>::lane(words, i)
                    .ok_or_else(|| causes[&("in_starter_band".to_owned(), i)].clone())
            })
            .collect();
        assert_eq!(
            cells,
            [
                Ok(true),
                Ok(false),
                Ok(false),
                Err("INPUT_MISSING{input=quote}".to_owned())
            ]
        );
    }
}
