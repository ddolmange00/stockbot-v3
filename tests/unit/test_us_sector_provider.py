"""us_sector_provider (U3c) — NASDAQ screener → sector/market-cap map + sector-RS member builder.

Fully offline: http_get is injected (a JSON string), no network. Covers the load-bearing edges —
symbol normalization (slash→dot class-share join), market-cap parse (empty/zero/valid), blank-sector
handling (preserved as "" then dropped by the member builder, never a fabricated bucket), fail-loud
on schema drift (missing key), and the same-day cache (reuse vs corrupt-refetch).
"""
from __future__ import annotations

import json

import pytest

from stockbot.markets.us.sources.us_sector_provider import (
    UsSectorMap,
    UsSectorParseError,
    UsSectorScreenerError,
    build_us_sector_members,
    load_us_sectors,
    parse_screener_rows,
)


def _row(symbol, sector="Technology", market_cap="1000000000.00", industry="Software"):
    return {
        "symbol": symbol, "sector": sector, "industry": industry,
        "marketCap": market_cap, "name": symbol, "pctchange": "1.0%",
    }


def _screener_json(rows):
    return json.dumps({"data": {"rows": rows}})


class TestParse:
    def test_class_share_slash_normalized_to_dot(self):
        # screener uses BRK/A; nasdaq_universe keys UsSymbol.symbol as BRK.A — must join
        parsed = parse_screener_rows([_row("BRK/A"), _row("googl")])
        assert "BRK.A" in parsed and parsed["BRK.A"].symbol == "BRK.A"
        assert "GOOGL" in parsed  # upper-cased

    def test_market_cap_empty_and_zero_become_none(self):
        parsed = parse_screener_rows([
            _row("AAA", market_cap=""), _row("BBB", market_cap="0.00"),
            _row("CCC", market_cap="-5"), _row("DDD", market_cap="37807046104.00"),
        ])
        assert parsed["AAA"].market_cap_usd is None
        assert parsed["BBB"].market_cap_usd is None      # SPAC/blank-check 0.00
        assert parsed["CCC"].market_cap_usd is None      # non-positive
        assert parsed["DDD"].market_cap_usd == 37807046104.0

    def test_market_cap_strips_dollar_and_commas(self):
        parsed = parse_screener_rows([_row("AAA", market_cap="$1,234,567.00")])
        assert parsed["AAA"].market_cap_usd == 1234567.0

    def test_blank_sector_preserved_not_pseudo_bucket(self):
        parsed = parse_screener_rows([_row("SPAC", sector="")])
        assert parsed["SPAC"].sector == ""   # NOT "Unknown"/"nan" — a real absence

    def test_missing_key_raises_fail_loud(self):
        with pytest.raises(UsSectorParseError):
            parse_screener_rows([{"symbol": "X", "sector": "Tech", "industry": "S"}])  # no marketCap

    def test_duplicate_normalized_symbol_first_wins(self):
        parsed = parse_screener_rows([_row("AAA", sector="Energy"), _row("AAA", sector="Finance")])
        assert parsed["AAA"].sector == "Energy"


class TestLoadWithCache:
    def test_fetch_then_same_day_cache_reuse(self, tmp_path):
        calls = {"n": 0}

        def http_get(_url):
            calls["n"] += 1
            return _screener_json([_row("AAA"), _row("BBB", sector="")])

        first = load_us_sectors(cache_dir=tmp_path, http_get=http_get, today_yyyymmdd="20260713")
        assert calls["n"] == 1
        assert first.counts == {
            "fetched": 2, "parsed": 2, "with_sector": 1, "blank_sector": 1, "with_cap": 2,
        }
        # same-day second call reuses the cache — http_get NOT called again
        second = load_us_sectors(cache_dir=tmp_path, http_get=http_get, today_yyyymmdd="20260713")
        assert calls["n"] == 1
        assert set(second.rows) == {"AAA", "BBB"}

    def test_stale_cache_refetched(self, tmp_path):
        calls = {"n": 0}

        def http_get(_url):
            calls["n"] += 1
            return _screener_json([_row("AAA")])

        load_us_sectors(cache_dir=tmp_path, http_get=http_get, today_yyyymmdd="20260713")
        load_us_sectors(cache_dir=tmp_path, http_get=http_get, today_yyyymmdd="20260714")  # next day
        assert calls["n"] == 2

    def test_corrupt_cache_refetched_not_crash(self, tmp_path):
        (tmp_path / "nasdaq_screener.json").write_text("{not json", encoding="utf-8")
        out = load_us_sectors(
            cache_dir=tmp_path, http_get=lambda _u: _screener_json([_row("AAA")]),
            today_yyyymmdd="20260713",
        )
        assert "AAA" in out.rows

    def test_non_json_body_raises_screener_error(self, tmp_path):
        with pytest.raises(UsSectorScreenerError):
            load_us_sectors(
                cache_dir=tmp_path, http_get=lambda _u: "<html>Cloudflare</html>",
                today_yyyymmdd="20260713",
            )

    def test_missing_rows_key_raises_screener_error(self, tmp_path):
        with pytest.raises(UsSectorScreenerError):
            load_us_sectors(
                cache_dir=tmp_path, http_get=lambda _u: json.dumps({"data": {}}),
                today_yyyymmdd="20260713",
            )


class TestMemberBuilder:
    def test_drops_blank_sector_and_capless_keeps_valid(self):
        smap = UsSectorMap(rows=parse_screener_rows([
            _row("GOOD", sector="Energy", market_cap="1000000.00"),
            _row("NOSEC", sector="", market_cap="1000000.00"),
            _row("NOCAP", sector="Energy", market_cap="0.00"),
        ]))
        returns = {"GOOD": 3.0, "NOSEC": 5.0, "NOCAP": 1.0, "ABSENT": 9.0}
        members = build_us_sector_members(smap, returns)
        syms = {m.symbol for m in members}
        assert syms == {"GOOD"}          # blank sector, cap-less, and absent-from-map all dropped
        assert members[0].sector == "Energy"
        assert members[0].market_cap_krw == 1000000.0   # USD cap in the weight-only field
        assert members[0].return_pct == 3.0
