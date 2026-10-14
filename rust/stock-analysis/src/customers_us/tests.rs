use serde_json::{Value, json};

use super::{
    Filer, Party, Registry, Resolved, concentration_facts, decimal, drafts, kind_of, member_words,
    name_key, party, percent, sentence,
};

/// `tests/fixtures/customers_us`: cuts of eight real 10-Ks (2025–26: Qorvo, Lumentum, Super
/// Micro, P&G, Mattel, Apple, Skyworks, Hasbro) — every context a concentration fact names, and
/// each fact's enclosing block or table row — with the Python oracle's output on them
/// (`<ticker>.facts.json`; the oracle gives the same on the whole document).
fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/customers_us/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .replace("\r\n", "\n")
}

const TICKERS: [&str; 8] = ["QRVO", "LITE", "SMCI", "PG", "MAT", "AAPL", "SWKS", "HAS"];

/// The kept facts — counterparty, type, benchmark, period, printed value and the disclosure's own
/// words — are the oracle's.
#[test]
fn the_facts_are_the_oracles() {
    for ticker in TICKERS {
        let got = concentration_facts(&fixture(&format!("{ticker}.htm")));
        let want: Value =
            serde_json::from_str(&fixture(&format!("{ticker}.facts.json"))).expect("json");
        assert_eq!(Value::Array(got), want, "{ticker}");
    }
}

/// A sentence is cut at a full stop, semicolon or colon before an upper-case word, not after an
/// abbreviation or an initial.
#[test]
fn the_sentence_holding_the_fact() {
    assert_eq!(
        sentence(
            "Net sales rose. Samsung Electronics Co., Ltd., accounted for approximately",
            "10",
            "% of revenue in fiscal 2026. No other customer did."
        ),
        "Samsung Electronics Co., Ltd., accounted for approximately \u{27e6}10\u{27e7} % of revenue in fiscal 2026."
    );
    assert_eq!(
        sentence(
            "Sales to U.S. Government agencies were",
            "21",
            "% of sales."
        ),
        "Sales to U.S. Government agencies were \u{27e6}21\u{27e7} % of sales."
    );
}

/// Members and row labels: named, anonymous, a group.
#[test]
fn the_parties() {
    assert_eq!(
        member_words("has:Amazon.comInc.Member"),
        ["Amazon.com", "Inc."]
    );
    assert_eq!(
        member_words("pg:WalmartInc.AndAffiliatesMember"),
        ["Walmart", "Inc.", "And", "Affiliates"]
    );
    assert_eq!(member_words("x:Customer1Member"), ["Customer", "1"]);
    let cases = [
        (
            "crus:AppleIncMember",
            None,
            Party::Named("Apple Inc".into()),
        ),
        (
            "pg:WalmartInc.AndAffiliatesMember",
            None,
            Party::Named("Walmart Inc. And Affiliates".into()),
        ),
        ("rfmd:SamsungMember", None, Party::Named("Samsung".into())),
        (
            "nvda:CustomerOneMember",
            None,
            Party::Anonymous("Customer One".into()),
        ),
        (
            "mu:UndisclosedCustomerMember",
            None,
            Party::Anonymous("Undisclosed Customer".into()),
        ),
        (
            "swks:CompanyMember",
            None,
            Party::Anonymous("Company".into()),
        ),
        (
            "aapl:VendorTwoMember",
            None,
            Party::Anonymous("Vendor Two".into()),
        ),
        ("crus:TenLargestCustomersMember", None, Party::Group),
        ("aapl:CellularNetworkCarriersMember", None, Party::Group),
        ("smci:AblecomAndCompuwareMember", None, Party::Group),
        ("wdc:TopTenCustomersMember", None, Party::Group),
        (
            "lite:VendorMember",
            Some("Contract Manufacturer A"),
            Party::Anonymous("Contract Manufacturer A".into()),
        ),
        (
            "x:CustomerAMember",
            Some("Apple Inc."),
            Party::Named("Apple Inc.".into()),
        ),
        // A measure's label is not a party's.
        (
            "x:AppleIncMember",
            Some("Net revenue"),
            Party::Named("Apple Inc".into()),
        ),
    ];
    for (member, label, want) in cases {
        assert_eq!(party(member, label), want, "{member} {label:?}");
    }
}

/// The relation: the benchmark first, then a vendor's words, then the type.
#[test]
fn the_kinds() {
    let fact = |benchmark: Option<&str>, kind: Option<&str>| json!({"benchmark": benchmark, "type": kind, "axis": "srt:MajorCustomersAxis"});
    let revenue = Some("us-gaap:SalesRevenueNetMember");
    let receivable = Some("us-gaap:AccountsReceivableMember");
    let customer = Some("us-gaap:CustomerConcentrationRiskMember");
    let credit = Some("us-gaap:CreditConcentrationRiskMember");
    assert_eq!(
        kind_of(&fact(revenue, customer), "Contract Manufacturer A"),
        Some("CUSTOMER")
    );
    assert_eq!(
        kind_of(
            &fact(Some("smci:PowerSuppliesPurchasedBenchmarkMember"), customer),
            "Compuware"
        ),
        Some("SUPPLIER")
    );
    assert_eq!(
        kind_of(&fact(receivable, credit), "Vendor One"),
        Some("SUPPLIER")
    );
    assert_eq!(
        kind_of(&fact(receivable, credit), "Customer One"),
        Some("CUSTOMER")
    );
    assert_eq!(
        kind_of(
            &fact(Some("lite:ManufacturerConcentrationMember"), customer),
            "Vendor Contract Manufacturer A"
        ),
        Some("SUPPLIER")
    );
    assert_eq!(
        kind_of(
            &fact(revenue, Some("us-gaap:ProductConcentrationRiskMember")),
            "Apple"
        ),
        Some("CUSTOMER")
    );
    assert_eq!(
        kind_of(
            &fact(None, Some("us-gaap:GeographicConcentrationRiskMember")),
            "Apple"
        ),
        None
    );
}

/// Shares exactly as printed; names compared without case, punctuation and corporate suffixes.
#[test]
fn shares_and_names() {
    let share = |text: &str, scale: Option<&str>| percent(&json!({"text": text, "scale": scale}));
    assert_eq!(share("91", Some("-2")), Some((91, 0)));
    assert_eq!(share("63.1", Some("-2")), Some((631, 1)));
    assert_eq!(share("0.91", None), Some((91, 0)));
    assert_eq!(share("ten", Some("-2")), None);
    assert_eq!(decimal(631, 1), "63.1");
    assert_eq!(decimal(5, 2), "0.05");
    assert_eq!(decimal(91, 0), "91");
    assert_eq!(name_key("Walmart Inc. And Affiliates"), "WALMART");
    assert_eq!(name_key("AMAZON COM INC"), "AMAZONCOM");
    assert_eq!(name_key("Amazon.com Inc."), "AMAZONCOM");
    assert_eq!(name_key("The Procter & Gamble Company"), "PROCTERANDGAMBLE");
    let registry = Registry::new([
        (
            "Apple Inc.".to_owned(),
            320_193,
            Some("US-000000010".to_owned()),
        ),
        (
            "ALPHABET INC.".to_owned(),
            1_652_044,
            Some("US-000000020".to_owned()),
        ),
        (
            "ALPHABET INC.".to_owned(),
            1_652_044,
            Some("US-000000021".to_owned()),
        ),
        ("Twin Corp".to_owned(), 1, None),
        ("TWIN CORPORATION".to_owned(), 2, None),
    ]);
    assert_eq!(
        registry.resolve("Apple"),
        Resolved::Filer(320_193, vec!["US-000000010".to_owned()])
    );
    assert_eq!(
        registry.resolve("Alphabet Inc"),
        Resolved::Filer(
            1_652_044,
            vec!["US-000000020".to_owned(), "US-000000021".to_owned()]
        )
    );
    assert_eq!(registry.resolve("Twin"), Resolved::Ambiguous);
    assert_eq!(registry.resolve("Samsung"), Resolved::Unknown);
}

/// The record a fixture's facts make (Qorvo's 10-K for FY2026).
fn record(ticker: &str) -> Value {
    json!({"accession": "0001604778-26-000020", "form": "10-K", "filed": "2026-05-20",
        "accepted": "2026-05-20T20:31:05.000Z",
        "customer_facts": concentration_facts(&fixture(&format!("{ticker}.htm")))})
}

/// The edge of `kind` to `dst` for `period`, as (weight, resolution status).
fn edge<'a>(
    edges: &'a [crate::relations_lake::RelationDraft],
    kind: &str,
    dst: &str,
    period: &str,
) -> (Option<(i64, u8)>, String) {
    let e = edges
        .iter()
        .find(|e| e.relation_kind == kind && e.dst_node == dst && e.period == period)
        .unwrap_or_else(|| panic!("{kind} {dst} {period}"));
    let attrs: Value = serde_json::from_str(&e.attrs_json).expect("attrs");
    (
        e.weight,
        attrs["resolution"]["status"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    )
}

/// Qorvo: Apple resolves to its filer (a listed instrument), Samsung to its name; three years
/// each, the share of revenue as printed, available at the acceptance.
#[test]
fn a_named_customer_resolves_to_its_filer() {
    let registry = Registry::new([(
        "Apple Inc.".to_owned(),
        320_193,
        Some("US-000000010".to_owned()),
    )]);
    let filer = Filer {
        cik: 1_604_778,
        instruments: vec!["US-000000001".to_owned()],
    };
    let (edges, skipped) = drafts(&record("QRVO"), &filer, &registry, 7);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(edges.len(), 6);
    assert_eq!(
        edge(&edges, "CUSTOMER", "sec:320193", "2026-03-28"),
        (Some((50, 0)), "LISTED".to_owned())
    );
    assert_eq!(
        edge(&edges, "CUSTOMER", "name:Samsung", "2024-03-30"),
        (Some((12, 0)), "NOT_IN_REGISTRY".to_owned())
    );
    let apple = edges
        .iter()
        .find(|e| e.dst_node == "sec:320193")
        .expect("apple");
    assert_eq!(apple.dst_instrument_id.as_deref(), Some("US-000000010"));
    assert_eq!(apple.src_node, "sec:1604778");
    assert_eq!(apple.available_at_ns, Some(1_779_309_065_000_000_000));
    assert_eq!(apple.availability_policy, "EXACT");
    let attrs: Value = serde_json::from_str(&apple.attrs_json).expect("attrs");
    assert!(
        attrs["locators"][0]["quote"]
            .as_str()
            .is_some_and(|q| q.contains("Apple Inc.") && q.contains("\u{27e6}50\u{27e7}")),
        "{attrs}"
    );
}

/// Lumentum: a table row names an anonymous customer (`Customer A`); a share of receivables is
/// no weight; one member stated in a sentence and in a row of the same period is one edge; a
/// contract manufacturer is a supplier.
#[test]
fn rows_receivables_and_a_manufacturer() {
    let filer = Filer {
        cik: 1_633_978,
        instruments: vec!["US-000000002".to_owned()],
    };
    let (edges, _) = drafts(&record("LITE"), &filer, &Registry::default(), 7);
    let anonymous = |member: &str| format!("anonymous:1633978/{member}");
    assert_eq!(
        edge(
            &edges,
            "CUSTOMER",
            &anonymous("CustomerAMember"),
            "2026-06-27"
        ),
        (Some((266, 1)), "ANONYMOUS".to_owned())
    );
    assert_eq!(
        edge(
            &edges,
            "CUSTOMER",
            &anonymous("CustomerOneMember"),
            "2026-06-27"
        )
        .0,
        None
    );
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.dst_node == anonymous("CustomerOneMember") && e.period == "2026-06-27")
            .count(),
        1
    );
    let one: Value = serde_json::from_str(
        &edges
            .iter()
            .find(|e| e.dst_node == anonymous("CustomerOneMember") && e.period == "2026-06-27")
            .expect("one")
            .attrs_json,
    )
    .expect("attrs");
    assert_eq!(one["counterparty_as_written"], "Customer 1");
    assert_eq!(one["locators"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        edge(&edges, "SUPPLIER", &anonymous("VendorMember"), "2026-06-27").0,
        None
    );
}

/// Super Micro: the supplier axis, a purchases benchmark, a named supplier; two related parties
/// together are a group, not an edge.
#[test]
fn suppliers_and_a_group() {
    let filer = Filer {
        cik: 1_375_365,
        instruments: vec!["US-000000003".to_owned(), "US-000000004".to_owned()],
    };
    let (edges, skipped) = drafts(&record("SMCI"), &filer, &Registry::default(), 7);
    assert_eq!(skipped.get("GROUP"), Some(&3));
    assert_eq!(
        edge(
            &edges,
            "SUPPLIER",
            "anonymous:1375365/SupplierOneMember",
            "2026-06-30"
        )
        .0,
        Some((631, 1))
    );
    assert_eq!(
        edge(&edges, "SUPPLIER", "name:Compuware", "2026-06-30").0,
        Some((944, 1))
    );
    assert_eq!(
        edge(
            &edges,
            "CUSTOMER",
            "anonymous:1375365/CustomerOneMember",
            "2026-06-30"
        )
        .0,
        Some((281, 1))
    );
    // Each instrument of the filer carries the edge.
    assert_eq!(
        edges
            .iter()
            .filter(|e| e.dst_node == "name:Compuware" && e.period == "2026-06-30")
            .count(),
        2
    );
}
