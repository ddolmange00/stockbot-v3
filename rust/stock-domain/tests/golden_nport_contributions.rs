//! Golden: `nport_contributions.v1` row rules — a filing's index row and its part for one ticker
//! accepted in their filing quarter; each refusal one way a part could be written as something
//! it is not (a FILING row with sums, an ISSUER row without a ticker, an id its fields do not
//! make, a raw ticker in the instrument column, half a scaled sum, more numbers than rows, two
//! rows for one id, another quarter's partition, a year partition).

use stock_domain::canonical::{
    NportContributionRow, date32_from_iso, nport_contribution_id, nport_contributions_batch,
    validate_nport_contribution_row, validate_partition,
};
use stock_domain::lake;

/// 2026-10-07T16:13:21Z (the 2026q3 data set's Last-Modified).
const AVAILABLE: i64 = 1_791_389_601_000_000_000;

fn day(iso: &str) -> i32 {
    date32_from_iso(iso).expect("date")
}

fn filing<'a>() -> NportContributionRow<'a> {
    NportContributionRow {
        contribution_id: "0000101507-26-000158",
        row_kind: "FILING",
        source_id: "sec_nport",
        accession: "0000101507-26-000158",
        holder_key: "S000004789",
        series_id: Some("S000004789"),
        holder_name: Some("USGI NEAR-TERM TAX FREE FUND"),
        fund_instrument_id: Some("US-000000099"),
        net_assets_raw: Some(12_345_678_912),
        net_assets_scale: Some(2),
        report_date: day("2026-06-30"),
        filing_date: Some(day("2026-08-20")),
        ticker: None,
        instrument_id: None,
        holdings_n: 120,
        shares_raw: None,
        shares_scale: None,
        shares_n: 0,
        value_raw: None,
        value_scale: None,
        value_n: 0,
        available_at_ns: AVAILABLE,
        ingested_at_ns: AVAILABLE + 1,
    }
}

fn issuer<'a>() -> NportContributionRow<'a> {
    NportContributionRow {
        contribution_id: "0000101507-26-000158:AAPL",
        row_kind: "ISSUER",
        holder_name: None,
        fund_instrument_id: None,
        net_assets_raw: None,
        net_assets_scale: None,
        ticker: Some("AAPL"),
        instrument_id: Some("US-000000015"),
        holdings_n: 2,
        shares_raw: Some(2_384),
        shares_scale: Some(0),
        shares_n: 2,
        value_raw: Some(228_813_529),
        value_scale: Some(2),
        value_n: 2,
        ..filing()
    }
}

#[test]
fn a_filing_and_its_part_are_accepted_in_their_filing_quarter() {
    assert_eq!(
        nport_contribution_id("0000101507-26-000158", Some("AAPL")),
        "0000101507-26-000158:AAPL"
    );
    assert_eq!(
        lake::nport_contributions_partition("sec_nport", 2026, 3).expect("path"),
        "lake/canonical/nport_contributions/source=sec_nport/period=2026q3"
    );
    let batch = nport_contributions_batch(&[filing(), issuer()]).expect("two rows");
    validate_partition(
        "nport_contributions",
        "source=sec_nport/period=2026q3",
        std::slice::from_ref(&batch),
    )
    .expect("2026q3");
    for wrong in [
        // Filed in 2026q3: not 2026q2, not 2026q4, not a year.
        "source=sec_nport/period=2026q2",
        "source=sec_nport/period=2026q4",
        "source=sec_nport/period=2026",
        "source=other/period=2026q3",
    ] {
        assert!(
            validate_partition("nport_contributions", wrong, std::slice::from_ref(&batch)).is_err(),
            "{wrong}"
        );
    }
    // A filing date that does not read: the report date bounds the quarter.
    let undated = NportContributionRow {
        filing_date: None,
        ..filing()
    };
    let batch = nport_contributions_batch(&[undated]).expect("undated");
    for (partition, accepted) in [
        ("source=sec_nport/period=2026q2", true),
        ("source=sec_nport/period=2026q3", true),
        ("source=sec_nport/period=2026q1", false),
    ] {
        assert_eq!(
            validate_partition(
                "nport_contributions",
                partition,
                std::slice::from_ref(&batch)
            )
            .is_ok(),
            accepted,
            "{partition}"
        );
    }
}

#[test]
fn a_part_that_is_not_what_it_says_is_refused() {
    let cases: Vec<(&str, NportContributionRow<'_>)> = vec![
        (
            "a FILING row with sums",
            NportContributionRow {
                shares_raw: Some(1),
                shares_scale: Some(0),
                shares_n: 1,
                ..filing()
            },
        ),
        (
            "a FILING row with a ticker",
            NportContributionRow {
                ticker: Some("AAPL"),
                ..filing()
            },
        ),
        (
            "an ISSUER row without a ticker",
            NportContributionRow {
                ticker: None,
                ..issuer()
            },
        ),
        (
            "an id its fields do not make",
            NportContributionRow {
                contribution_id: "0000101507-26-000158:MSFT",
                ..issuer()
            },
        ),
        (
            "a raw ticker as the instrument",
            NportContributionRow {
                instrument_id: Some("AAPL"),
                ..issuer()
            },
        ),
        (
            "half a scaled sum",
            NportContributionRow {
                value_scale: None,
                ..issuer()
            },
        ),
        (
            "more numbers than rows",
            NportContributionRow {
                shares_n: 3,
                ..issuer()
            },
        ),
        (
            "an ISSUER row of no holding",
            NportContributionRow {
                holdings_n: 0,
                shares_n: 0,
                value_n: 0,
                shares_raw: None,
                shares_scale: None,
                value_raw: None,
                value_scale: None,
                ..issuer()
            },
        ),
        (
            "an ISSUER row with the fund's name",
            NportContributionRow {
                holder_name: Some("A FUND"),
                ..issuer()
            },
        ),
        (
            "a raw ticker as the fund",
            NportContributionRow {
                fund_instrument_id: Some("SPY"),
                ..filing()
            },
        ),
        (
            "an unknown kind",
            NportContributionRow {
                row_kind: "FUND",
                ..filing()
            },
        ),
        (
            "ingested before knowable",
            NportContributionRow {
                ingested_at_ns: AVAILABLE - 1,
                ..filing()
            },
        ),
    ];
    for (why, row) in cases {
        assert!(validate_nport_contribution_row(&row).is_err(), "{why}");
    }
    // An unresolved ticker is a part all the same.
    validate_nport_contribution_row(&NportContributionRow {
        instrument_id: None,
        ..issuer()
    })
    .expect("unresolved");
    // One filing's part for one ticker is one row.
    assert!(nport_contributions_batch(&[issuer(), issuer()]).is_err());
}
