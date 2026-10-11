//! C0 (owner decision 2026-10-11): a raw source's value of a bar whose latest committed revision
//! is migrated provider history corrects it as revision + 1 — the committed row kept byte for
//! byte, a receipt not later than it refused; two raw sources, and a migrated value over a raw
//! print, stay conflicts (`stock_data::bars_ingest::merge`, rule 4).

use stock_data::bars_ingest::IngestError;
use stock_data::bars_ingest::merge::{BarRecord, MergedRow, RowSlot, merge_with_committed};

const TS: i64 = 1_473_168_600_000_000_000;
const YF_AT: i64 = 1_788_566_400_000_000_000;
const TIINGO_AT: i64 = 1_791_000_000_000_000_000;

fn bar(close: i64, volume: i64, source: &str, revision: i64, at: i64) -> BarRecord {
    BarRecord {
        instrument_id: "NUWE".into(),
        market: "US".into(),
        ts_ns: TS,
        open: close,
        high: close,
        low: close,
        close,
        price_scale: 4,
        volume,
        turnover: None,
        pit_available_at_ns: at,
        quality: "DEGRADED".into(),
        source_id: source.into(),
        revision,
    }
}

fn merge(committed: Vec<BarRecord>, fetched: Vec<BarRecord>) -> Result<Vec<String>, IngestError> {
    let committed: Vec<RowSlot> = committed.into_iter().map(RowSlot::Row).collect();
    let fetched: Vec<RowSlot> = fetched.into_iter().map(RowSlot::Row).collect();
    let merged = merge_with_committed(&committed, &fetched)?;
    let mut out: Vec<String> = merged
        .rows
        .iter()
        .map(|row| match row {
            MergedRow::Committed(index) => format!("committed[{index}]"),
            MergedRow::Fetched(index) => format!("fetched[{index}]"),
            MergedRow::Corrected { fetched, revision } => {
                format!("corrected[{fetched}] r{revision}")
            }
        })
        .collect();
    out.extend(merged.revised);
    Ok(out)
}

/// The yfinance row (a compounded reverse-split price, volume rounded to 0) and the
/// exchange's print of the same session: the print is r1, the yfinance row stays r0.
#[test]
fn a_raw_print_corrects_a_migrated_row_as_its_next_revision() {
    let yf = bar(10_501_970_000_000, 0, "yfinance_adjusted_history", 0, YF_AT);
    let print = bar(71_400, 52_300, "tiingo_eod", 0, TIINGO_AT);
    let out = merge(vec![yf], vec![print]).expect("a correction");
    assert_eq!(out[0], "committed[0]");
    assert_eq!(out[1], "corrected[0] r1");
    assert!(
        out[2].contains("tiingo_eod over migrated yfinance_adjusted_history"),
        "{out:?}"
    );
}

/// A print received no later than the migrated row is no correction (nothing is known
/// before it is received).
#[test]
fn a_raw_print_received_before_the_migrated_row_is_refused() {
    let yf = bar(10_501_970_000_000, 0, "yfinance_adjusted_history", 0, YF_AT);
    let early = bar(71_400, 52_300, "tiingo_eod", 0, YF_AT);
    assert!(matches!(
        merge(vec![yf], vec![early]),
        Err(IngestError::Conflict(_))
    ));
}

/// Two raw sources that disagree stay a conflict; so does a migrated value over the print
/// that corrected it (a migrated row never covers a raw one again).
#[test]
fn raw_against_raw_and_migrated_over_raw_stay_conflicts() {
    let kis = bar(71_400, 52_300, "kis_overseas_dailyprice", 0, YF_AT);
    let tiingo = bar(71_500, 52_300, "tiingo_eod", 0, TIINGO_AT);
    assert!(matches!(
        merge(vec![kis], vec![tiingo]),
        Err(IngestError::Conflict(_))
    ));

    let yf = bar(10_501_970_000_000, 0, "yfinance_adjusted_history", 0, YF_AT);
    let print = bar(71_400, 52_300, "tiingo_eod", 1, TIINGO_AT);
    let again = bar(
        10_501_970_000_000,
        0,
        "yfinance_adjusted_history",
        0,
        TIINGO_AT + 1,
    );
    assert!(matches!(
        merge(vec![yf, print], vec![again]),
        Err(IngestError::Conflict(_))
    ));
}
