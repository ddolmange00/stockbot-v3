from trade.observe.providers.market_flow_analysis import build_market_flow_analysis


def test_price_and_duplicate_market_flows_are_joined_into_one_interpretation() -> None:
    result = build_market_flow_analysis(
        {
            "ref_date": "20260820",
            "sectors": [{
                "sector": "전기·전자", "rank": 1, "cap_weighted_return_pct": 9.18,
                "market_return_pct": 5.96, "rs_pct": 3.22,
                "is_leading": True, "is_lagging": False,
            }],
        },
        {
            "data_date": "2026-08-20", "source_unit": "KIS_TR_PBMN",
            "sectors": [
                {"sector": "전기전자", "foreign_net": 1_383_519,
                 "institution_net": -1_226, "total_net": 1_382_293,
                 "covered_count": 70, "symbol_count": 73},
                {"sector": "전기·전자", "foreign_net": -42_222,
                 "institution_net": 22_920, "total_net": -19_302,
                 "covered_count": 40, "symbol_count": 43},
            ],
        },
    )

    assert result["data_date"] == "2026-08-20"
    assert len(result["rows"]) == 1
    row = result["rows"][0]
    assert row["total_net"] == 1_362_991
    assert row["source_rows"] == 2
    assert row["signal"] == "PRICE_FLOW_CONFIRMATION"
    assert row["direction"] == "강세 확인"
    assert "1.36조원" in row["interpretation"]


def test_leading_price_with_outflow_is_not_called_confirmed_strength() -> None:
    result = build_market_flow_analysis(
        {"sectors": [{"sector": "제약", "rank": 1, "cap_weighted_return_pct": 3,
                       "is_leading": True}]},
        {"sectors": [{"sector": "제약", "total_net": -50_000}]},
    )

    assert result["rows"][0]["signal"] == "PRICE_UP_FLOW_DIVERGENCE"
    assert result["rows"][0]["direction"] == "가격 강세·수급 이탈"


def test_different_price_and_flow_dates_are_never_joined() -> None:
    result = build_market_flow_analysis(
        {
            "ref_date": "20260821",
            "sectors": [{"sector": "전기·전자", "cap_weighted_return_pct": 2.14}],
        },
        {
            "data_date": "2026-08-20",
            "sectors": [{"sector": "전기전자", "total_net": 1_362_991}],
        },
    )

    assert result["status"] == "SOURCE_DATE_MISMATCH"
    assert result["rows"] == [] and result["headline"] is None
    assert result["price_date"] == "2026-08-21"
    assert result["flow_date"] == "2026-08-20"
    assert "해석하지 않습니다" in result["blank_reason"]
