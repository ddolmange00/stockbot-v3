use serde_json::json;

use super::{drafts, fact_value, ixbrl_facts, member_name};

/// An inline-XBRL 10-K in Apple's shape (FY2025, 0000320193-25-000079): a business-segment
/// context with the consolidation-items member, a product context, a context with another axis,
/// a USD unit and a per-share unit, and facts of each — one in the lower-case tags a browser
/// serializes.
const DOCUMENT: &str = r#"<html><body><div style="display:none"><ix:header><ix:resources>
<xbrli:context id="c-30"><xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">0000320193</xbrli:identifier>
<xbrli:segment><xbrldi:explicitMember dimension="srt:ConsolidationItemsAxis">us-gaap:OperatingSegmentsMember</xbrldi:explicitMember>
<xbrldi:explicitMember dimension="us-gaap:StatementBusinessSegmentsAxis">aapl:AmericasSegmentMember</xbrldi:explicitMember></xbrli:segment></xbrli:entity>
<xbrli:period><xbrli:startDate>2024-09-29</xbrli:startDate><xbrli:endDate>2025-09-27</xbrli:endDate></xbrli:period></xbrli:context>
<xbrli:context id="c-40"><xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">0000320193</xbrli:identifier>
<xbrli:segment><xbrldi:explicitMember dimension="srt:ProductOrServiceAxis">aapl:IPhoneMember</xbrldi:explicitMember></xbrli:segment></xbrli:entity>
<xbrli:period><xbrli:startDate>2024-09-29</xbrli:startDate><xbrli:endDate>2025-09-27</xbrli:endDate></xbrli:period></xbrli:context>
<xbrli:context id="c-50"><xbrli:entity><xbrli:identifier scheme="http://www.sec.gov/CIK">0000320193</xbrli:identifier>
<xbrli:segment><xbrldi:explicitMember dimension="us-gaap:StatementEquityComponentsAxis">us-gaap:RetainedEarningsMember</xbrldi:explicitMember></xbrli:segment></xbrli:entity>
<xbrli:period><xbrli:instant>2025-09-27</xbrli:instant></xbrli:period></xbrli:context>
<xbrli:unit id="usd"><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unit>
<xbrli:unit id="usdPerShare"><xbrli:divide><xbrli:unitNumerator><xbrli:measure>iso4217:USD</xbrli:measure></xbrli:unitNumerator><xbrli:unitDenominator><xbrli:measure>xbrli:shares</xbrli:measure></xbrli:unitDenominator></xbrli:divide></xbrli:unit>
</ix:resources></ix:header></div>
<td><ix:nonFraction unitRef="usd" contextRef="c-30" decimals="-6" name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" format="ixt:num-dot-decimal" scale="6" id="f-1">178,353</ix:nonFraction></td>
<td><ix:nonfraction unitref="usd" contextref="c-30" decimals="-6" name="us-gaap:OperatingIncomeLoss" format="ixt:num-dot-decimal" scale="6" id="f-2">71,766</ix:nonfraction></td>
<td><ix:nonFraction unitRef="usd" contextRef="c-40" decimals="-6" name="us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax" scale="6" id="f-3"><span>209,586</span></ix:nonFraction></td>
<td><ix:nonFraction unitRef="usd" contextRef="c-50" decimals="-6" name="us-gaap:Revenues" scale="6" id="f-4">1</ix:nonFraction></td>
<td><ix:nonFraction unitRef="usd" contextRef="c-40" decimals="-6" name="us-gaap:IncomeTaxExpenseBenefit" scale="6" id="f-5">2</ix:nonFraction></td>
<td><ix:nonFraction unitRef="usd" contextRef="c-30" decimals="-6" name="us-gaap:OperatingIncomeLoss" scale="6" sign="-" id="f-6">1.5</ix:nonFraction></td>
</body></html>"#;

/// The kept facts: the segment and product facts of the tracked concepts (any tag case), not the
/// other axis's or the untracked concept's.
#[test]
fn the_segment_and_product_facts_are_kept() {
    let facts = ixbrl_facts(DOCUMENT);
    assert_eq!(facts.len(), 4, "{facts:#?}");
    assert_eq!(
        facts[0],
        json!({
            "concept": "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax",
            "context": "c-30",
            "axis": "us-gaap:StatementBusinessSegmentsAxis",
            "member": "aapl:AmericasSegmentMember",
            "consolidation": "us-gaap:OperatingSegmentsMember",
            "start": "2024-09-29",
            "end": "2025-09-27",
            "instant": null,
            "measure": "iso4217:USD",
            "text": "178,353",
            "scale": "6",
            "sign": null,
            "decimals": "-6",
            "format": "ixt:num-dot-decimal",
        })
    );
    assert_eq!(facts[1]["concept"], "us-gaap:OperatingIncomeLoss");
    assert_eq!(facts[2]["member"], "aapl:IPhoneMember");
    assert_eq!(facts[2]["text"], "209,586");
}

/// Values exact (scale, sign, a fraction, a dash), names readable.
#[test]
fn values_and_names() {
    let fact = |text: &str, scale: &str, sign: Option<&str>, format: &str| json!({"text": text, "scale": scale, "sign": sign, "format": format});
    assert_eq!(
        fact_value(&fact("178,353", "6", None, "ixt:num-dot-decimal")),
        Some((178_353_000_000, 0))
    );
    assert_eq!(
        fact_value(&fact("1.5", "6", Some("-"), "")),
        Some((-1_500_000, 0))
    );
    assert_eq!(fact_value(&fact("12.25", "0", None, "")), Some((1_225, 2)));
    assert_eq!(
        fact_value(&fact("—", "6", None, "ixt:fixed-zero")),
        Some((0, 0))
    );
    assert_eq!(fact_value(&fact("n/a", "6", None, "")), None);
    assert_eq!(
        member_name("aapl:RestOfAsiaPacificSegmentMember"),
        "Rest Of Asia Pacific"
    );
    assert_eq!(member_name("aapl:IPhoneMember"), "IPhone");
    assert_eq!(member_name("country:CN"), "CN");
}

/// A kept 10-K's figures: each instrument of the filer, the fact's own period, the acceptance
/// instant, USD.
#[test]
fn a_kept_10k_becomes_figures() {
    let record = json!({"accession": "0000320193-25-000079", "form": "10-K",
        "filed": "2025-10-31", "accepted": "2025-10-31T06:01:26.000Z",
        "segment_facts": ixbrl_facts(DOCUMENT)});
    let (figures, skipped) = drafts(&record, &["US-000000001".to_owned()], 7);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(figures.len(), 4);
    let first = &figures[0];
    assert_eq!(
        (
            first.metric_id.as_str(),
            first.segment_name.as_str(),
            first.value,
            first.currency.as_str(),
            first.fiscal_kind,
            first.available_at_ns,
            first.availability_policy,
        ),
        (
            "us-gaap:RevenueFromContractWithCustomerExcludingAssessedTax",
            "Americas",
            (178_353_000_000, 0),
            "USD",
            "FY",
            Some(1_761_890_486_000_000_000),
            "EXACT",
        )
    );
    assert_eq!(crate::time::date_label(first.fiscal_end), "2025-09-27");
}

/// A member whose local name is only the suffix has no display name: that fact is counted
/// (`SEGMENT_NAME_BLANK`) and left out, the others kept — the ledger refuses a blank
/// `segment_name` and one such fact failed the whole 2026-10-20 run (`rows[8950]`).
#[test]
fn a_member_without_a_name_is_counted_not_kept() {
    let fact = |member: &str| {
        json!({"concept": "us-gaap:Revenues", "axis": "us-gaap:StatementBusinessSegmentsAxis",
            "member": member, "start": "2024-10-01", "end": "2025-09-27",
            "measure": "iso4217:USD", "text": "1,000", "scale": "6", "format": "ixt:num-dot-decimal"})
    };
    let record = json!({"accession": "0000000001-25-000001", "form": "10-K",
        "filed": "2025-10-31", "accepted": "2025-10-31T06:01:26.000Z",
        "segment_facts": [fact("us-gaap:SegmentMember"), fact("x:Member"), fact("x:CloudSegmentMember")]});
    assert_eq!(member_name("us-gaap:SegmentMember"), "");
    let (figures, skipped) = drafts(&record, &["US-000000001".to_owned()], 7);
    assert_eq!(skipped.get("SEGMENT_NAME_BLANK"), Some(&2));
    assert_eq!(
        figures
            .iter()
            .map(|f| f.segment_name.as_str())
            .collect::<Vec<_>>(),
        ["Cloud"]
    );
}
