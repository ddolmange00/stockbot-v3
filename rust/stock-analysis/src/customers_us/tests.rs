use serde_json::{Value, json};

use super::{
    Filer, NAMED_BY, Naming, Party, Registry, Resolved, concentration_facts, decimal, drafts,
    group_names, kind_of, member_words, name_key, name_one, party, percent, sentence, single_names,
    statements,
};

/// `tests/fixtures/customers_us`: cuts of nine real 10-Ks (2025–26: Qorvo, Lumentum, Super
/// Micro, P&G, Mattel, Apple, Skyworks, Hasbro, Plug Power) — every context a concentration fact
/// names, each fact's enclosing block or table row, and (Mattel, Plug) the paragraphs of the
/// sentences that name a tagged share — with the Python oracle's output on them
/// (`<ticker>.facts.json`, `<ticker>.statements.json`; the oracle gives the same facts and names
/// on the whole document).
fn fixture(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/customers_us/{name}",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{path}: {e}"))
        .replace("\r\n", "\n")
}

const TICKERS: [&str; 9] = [
    "QRVO", "LITE", "SMCI", "PG", "MAT", "AAPL", "SWKS", "HAS", "PLUG",
];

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
        Resolved::Filer(320_193, vec!["US-000000010".to_owned()], "EXACT")
    );
    assert_eq!(
        registry.resolve("Alphabet Inc"),
        Resolved::Filer(
            1_652_044,
            vec!["US-000000020".to_owned(), "US-000000021".to_owned()],
            "EXACT"
        )
    );
    assert_eq!(registry.resolve("Twin"), Resolved::Ambiguous(2));
    assert_eq!(registry.resolve("Samsung"), Resolved::Unknown(0));
}

/// The record a fixture's facts make (Qorvo's 10-K for FY2026).
fn record(ticker: &str) -> Value {
    json!({"accession": "0001604778-26-000020", "form": "10-K", "filed": "2026-05-20",
        "accepted": "2026-05-20T20:31:05.000Z",
        "customer_facts": concentration_facts(&fixture(&format!("{ticker}.htm")))})
}

/// The edge of `kind` to `dst` for `period`, as (weight, resolution status).
fn edge(
    edges: &[crate::relations_lake::RelationDraft],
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

/// The sentences the naming reads are the oracle's.
#[test]
fn the_statements_are_the_oracles() {
    for ticker in ["MAT", "PLUG"] {
        let want: Value =
            serde_json::from_str(&fixture(&format!("{ticker}.statements.json"))).expect("json");
        assert_eq!(
            json!(statements(&fixture(&format!("{ticker}.htm")))),
            want,
            "{ticker}"
        );
    }
}

/// A defined term or a subject right before the verb, with the same share; never a
/// `respectively` sentence, two subjects, a generic one or another share; a group's list of
/// exactly its count.
#[test]
fn naming_sentences() {
    assert_eq!(
        single_names(
            "For 2025, Walmart, Inc. (\u{201c}Walmart\u{201d}), accounted for 24.2% of revenue.",
            "24.2"
        ),
        [("Walmart, Inc.".to_owned(), true)]
    );
    let apple = "In 2025, Apple accounted for approximately 22% of net revenue.";
    assert_eq!(single_names(apple, "22"), [("Apple".to_owned(), false)]);
    assert!(single_names(apple, "2").is_empty());
    assert!(
        single_names(
            "Amazon.com, Inc. and Wal-Mart, Inc. accounted for approximately 11% and 9%, respectively.",
            "11"
        )
        .is_empty()
    );
    assert!(single_names("Ford and GM accounted for 30% of sales.", "30").is_empty());
    assert!(single_names("One customer accounted for 24.2% of revenue.", "24.2").is_empty());
    let mat = "In 2025, Mattel's three largest customers, Walmart, Target, and Amazon, in the \
               aggregate, accounted for approximately 42% of net sales.";
    assert_eq!(group_names(mat, "42", 3), [["Walmart", "Target", "Amazon"]]);
    assert!(group_names(mat, "42", 2).is_empty());
    assert!(group_names(mat, "44", 3).is_empty());
}

/// A fixture's record with its statements.
fn named_record(ticker: &str) -> Value {
    let document = fixture(&format!("{ticker}.htm"));
    json!({"accession": "0000000000-26-000001", "form": "10-K", "filed": "2026-02-27",
        "accepted": "2026-02-27T21:05:00.000Z",
        "customer_facts": concentration_facts(&document),
        "customer_statements": statements(&document)})
}

/// Plug: the tagged anonymous 24.2% of 2025 is Walmart — the filing's defined term with the same
/// share names it, both sentences quoted; 2024's 16.6% names no one and stays anonymous.
#[test]
fn an_anonymous_share_is_named_by_the_same_filing() {
    let registry = Registry::with_tickers([(
        "Walmart Inc.".to_owned(),
        104_169,
        Some("US-000000030".to_owned()),
        Some("WMT".to_owned()),
    )]);
    let filer = Filer {
        cik: 1_093_691,
        instruments: vec!["US-000000005".to_owned()],
    };
    let (edges, skipped) = drafts(&named_record("PLUG"), &filer, &registry, 7);
    assert!(!skipped.contains_key("NAMING_AMBIGUOUS"), "{skipped:?}");
    let walmart = edges
        .iter()
        .find(|e| e.period == "2025-12-31" && e.dst_node == "sec:104169")
        .expect("walmart");
    assert_eq!(walmart.relation_kind, "CUSTOMER");
    assert_eq!(walmart.weight, Some((242, 1)));
    assert_eq!(walmart.dst_instrument_id.as_deref(), Some("US-000000030"));
    let attrs: Value = serde_json::from_str(&walmart.attrs_json).expect("attrs");
    assert_eq!(attrs["named_by"], NAMED_BY);
    assert_eq!(attrs["evidence"], "NAMING_SENTENCE");
    assert_eq!(attrs["counterparty_as_written"], "Walmart, Inc.");
    assert_eq!(attrs["resolution"]["tickers"], json!(["WMT"]));
    assert!(
        attrs["naming_quote"]
            .as_str()
            .is_some_and(|q| q.contains("(\u{201c}Walmart\u{201d})") && q.contains("24.2%"))
    );
    assert!(attrs["locators"].as_array().into_iter().flatten().any(|l| {
        l["quote"]
            .as_str()
            .is_some_and(|q| q.contains("\u{27e6}24.2\u{27e7}"))
    }));
    assert!(
        edges.iter().any(
            |e| e.period == "2024-12-31" && e.dst_node == "anonymous:1093691/OneCustomerMember"
        )
    );
}

/// Mattel: its three largest customers' 42% (2025) and 44% (2024) are Walmart, Target and Amazon
/// by the filing's own sentences — an edge to each without a weight, the group's share whole in
/// `attrs.group`; 2023's 44% is no edge (no sentence of that year names them).
#[test]
fn a_group_is_named_without_splitting_its_share() {
    let filer = Filer {
        cik: 63_276,
        instruments: vec!["US-000000006".to_owned()],
    };
    // SEC's titles as company_tickers spells them.
    let registry = Registry::with_tickers([
        (
            "WALMART INC.".to_owned(),
            104_169,
            Some("US-000000030".to_owned()),
            Some("WMT".to_owned()),
        ),
        (
            "TARGET CORP".to_owned(),
            27_419,
            Some("US-000000031".to_owned()),
            Some("TGT".to_owned()),
        ),
        (
            "AMAZON COM INC".to_owned(),
            1_018_724,
            Some("US-000000032".to_owned()),
            Some("AMZN".to_owned()),
        ),
    ]);
    let (edges, skipped) = drafts(&named_record("MAT"), &filer, &registry, 7);
    assert_eq!(skipped.get("GROUP"), Some(&3));
    let of = |period: &str| {
        edges
            .iter()
            .filter(|e| e.period == period)
            .map(|e| e.dst_node.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(of("2025-12-31"), ["sec:104169", "sec:27419", "sec:1018724"]);
    assert_eq!(of("2024-12-31").len(), 3);
    assert!(of("2023-12-31").is_empty());
    let walmart = edges
        .iter()
        .find(|e| e.period == "2025-12-31" && e.dst_node == "sec:104169")
        .expect("walmart");
    assert_eq!(walmart.weight, None);
    let attrs: Value = serde_json::from_str(&walmart.attrs_json).expect("attrs");
    assert_eq!(attrs["named_by"], NAMED_BY);
    assert_eq!(attrs["evidence"], "GROUP_NAMING_SENTENCE");
    assert_eq!(attrs["group"]["share"], "42");
    assert_eq!(attrs["group"]["count"], 3);
    assert_eq!(attrs["group"]["share_basis"], "REVENUE");
    assert!(
        attrs["naming_quote"]
            .as_str()
            .is_some_and(|q| q.contains("Walmart") && q.contains("42%"))
    );
}

/// A subject is a party only when its sentence speaks of a customer or supplier or it is an SEC
/// filer: a region's share equal to an anonymous customer's names no one.
#[test]
fn a_subject_needs_a_party_word_or_a_filer() {
    let europe = ["In 2025, Europe accounted for 22% of net revenue."];
    assert!(matches!(
        name_one(&europe, "22", "2025-12-31", &Registry::default()),
        Naming::None
    ));
    let registry = Registry::new([("Europe Corp".to_owned(), 7, Some("US-000000040".to_owned()))]);
    assert!(matches!(
        name_one(&europe, "22", "2025-12-31", &registry),
        Naming::One(ref name, _) if name == "Europe"
    ));
    let customer = ["In 2025, sales to our customer Acme accounted for 22% of net revenue."];
    assert!(matches!(
        name_one(&customer, "22", "2025-12-31", &Registry::default()),
        Naming::One(ref name, _) if name == "Acme"
    ));
    // Another year's sentence is not this year's.
    assert!(matches!(
        name_one(&customer, "22", "2024-12-31", &Registry::default()),
        Naming::None
    ));
}

/// Mattel's "Amazon" is no SEC title's key (`AMAZON COM INC` keys to `AMAZONCOM`), but its
/// normalized key is exactly one filer's: AMZN, resolved by `NORMALIZED_UNIQUE`; Walmart's key is
/// SEC's own (`EXACT`).
#[test]
fn a_normalized_name_resolves_when_unique() {
    let filer = Filer {
        cik: 63_276,
        instruments: vec!["US-000000006".to_owned()],
    };
    let registry = Registry::with_tickers([
        (
            "WALMART INC.".to_owned(),
            104_169,
            Some("US-000000030".to_owned()),
            Some("WMT".to_owned()),
        ),
        (
            "AMAZON COM INC".to_owned(),
            1_018_724,
            Some("US-000000032".to_owned()),
            Some("AMZN".to_owned()),
        ),
    ]);
    let (edges, _) = drafts(&named_record("MAT"), &filer, &registry, 7);
    let resolution = |dst: &str| {
        let edge = edges
            .iter()
            .find(|e| e.period == "2025-12-31" && e.dst_node == dst)
            .unwrap_or_else(|| panic!("{dst}"));
        let attrs: Value = serde_json::from_str(&edge.attrs_json).expect("attrs");
        attrs["resolution"].clone()
    };
    let amazon = resolution("sec:1018724");
    assert_eq!(amazon["resolved_by"], "NORMALIZED_UNIQUE");
    assert_eq!(amazon["tickers"], json!(["AMZN"]));
    assert_eq!(amazon["status"], "LISTED");
    assert_eq!(resolution("sec:104169")["resolved_by"], "EXACT");
    // Target is no filer here: its name only, none sharing the normalized key.
    let target = resolution("name:Target");
    assert_eq!(
        (target["status"].as_str(), target["candidates"].as_u64()),
        (Some("NOT_IN_REGISTRY"), Some(0))
    );
}

/// Two filers whose names differ but whose normalized keys meet leave the name unresolved, with
/// the count.
#[test]
fn a_normalized_collision_stays_unresolved() {
    let registry = Registry::new([
        (
            "ACME HOLDINGS INC".to_owned(),
            1,
            Some("US-000000041".to_owned()),
        ),
        (
            "Acme Group Corp".to_owned(),
            2,
            Some("US-000000042".to_owned()),
        ),
        (
            "Acme Holdings, Inc.".to_owned(),
            1,
            Some("US-000000041".to_owned()),
        ),
    ]);
    assert_eq!(registry.resolve("Acme"), Resolved::Unknown(2));
    assert_eq!(
        registry.resolve("Acme Holdings"),
        Resolved::Filer(1, vec!["US-000000041".to_owned()], "EXACT")
    );
    assert_eq!(super::loose_key("AMAZON COM INC"), "AMAZON");
    assert_eq!(super::loose_key("Amazon.com, Inc."), "AMAZON");
    assert_eq!(name_key("AMAZON COM INC"), "AMAZONCOM");
}

/// The filers map to their instruments by the reference's CIKs alone — the `sec_company_tickers`
/// rows hold no name (2026-10-21: every one of 102,601, so every 10-K was `unmapped`) — and are
/// named by SEC's own name when it is held; a filer without one still maps, but no counterparty
/// resolves to it.
#[test]
fn filers_map_by_cik_and_are_named_by_sec() {
    let ciks: std::collections::BTreeMap<String, i64> = [
        ("WMT".to_owned(), 104_169),
        ("GOOG".to_owned(), 1_652_044),
        ("GOOGL".to_owned(), 1_652_044),
        ("NOPE".to_owned(), 7),
    ]
    .into_iter()
    .collect();
    let names: std::collections::HashMap<i64, String> =
        [(104_169, "Walmart Inc.".to_owned())].into_iter().collect();
    let (of_cik, rows) = super::filer_rows(&ciks, &names, |ticker| {
        (ticker != "NOPE").then(|| format!("US:{ticker}"))
    });
    assert_eq!(of_cik[&104_169], ["US:WMT"]);
    assert_eq!(of_cik[&1_652_044], ["US:GOOG", "US:GOOGL"]);
    assert!(!of_cik.contains_key(&7));
    let registry = Registry::with_tickers(rows);
    assert_eq!(
        registry.resolve("Walmart, Inc."),
        Resolved::Filer(104_169, vec!["US:WMT".to_owned()], super::RESOLVED_EXACT)
    );
    assert_eq!(registry.resolve("Alphabet Inc."), Resolved::Unknown(0));
    assert_eq!(registry.tickers(1_652_044), ["GOOG", "GOOGL"]);
}
