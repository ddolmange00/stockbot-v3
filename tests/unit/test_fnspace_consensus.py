from stockbot.markets.kr.sources.fnspace_consensus import (
    fetch_fnspace_consensus,
    parse_fnspace_consensus,
)


def _payload():
    return {
        "success": "true",
        "dataset": [{"CODE": "A005930", "DATA": [
            {"DT": "2026-08-17", "E610100": 4.1, "E612500": 98000,
             "E610500": 21, "E610560": 19},
            {"DT": "20260818", "E610100": "4.2", "E612500": "99000",
             "E610500": "22", "E610560": "20"},
        ]}],
    }


def test_parse_fnspace_consensus_keeps_aggregate_rows_newest_first() -> None:
    rows = parse_fnspace_consensus(_payload())
    assert rows[0].date == "2026-08-18"
    assert rows[0].target_price_krw == 99_000
    assert rows[0].opinion_firm_count == 22
    assert rows[0].target_firm_count == 20


def test_fetch_fnspace_uses_official_item_codes_and_a_prefixed_symbol() -> None:
    seen = {}

    def fetch(url, params):
        seen.update(params)
        return _payload()

    rows = fetch_fnspace_consensus(
        "005930", "20250818", "20260818", api_key="secret", fetch_fn=fetch,
    )
    assert rows
    assert seen["code"] == "A005930"
    assert seen["item"] == "E610100,E612500,E610500,E610560"

