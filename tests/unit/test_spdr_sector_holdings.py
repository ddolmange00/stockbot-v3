"""W4-P1-2 — SPDR Select Sector ETF 일간 보유종목 provider(관측 전용).

fixture 는 2026-09-05 실호출 원문 그대로다(수정 0):
  * ``spdr_holdings_xlk_2026_09_03.xlsx`` — ``GET https://www.ssga.com/us/en/intermediary/
    library-content/products/fund-data/etfs/us/holdings-daily-us-en-xlk.xlsx`` (301 →
    ``https://www.ssga.com/library-content/products/fund-data/etfs/us/
    holdings-daily-us-en-xlk.xlsx``) 200 · 22,902 B ·
    sha256 4c45202d1138e83f5f457edb164af56a6af02f4abff59b266532511f7ba5f314

분기 테이블(원칙 H): xlsx 파서(실 fixture·형상 드리프트·비종목 행) × 심볼 정규화 ×
불일치 계량(최빈/미라벨/복수펀드) × 약관 OFF 기본 × 캐시 cadence·부분 실패·전량 실패 ×
3상 판독 × 섹터 SSOT 무배선 락.
"""
from __future__ import annotations

import ast
import hashlib
import io
import zipfile
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.markets.us.sources import spdr_sector_holdings as spdr
from stockbot.shared.paths import us_sector_etf_holdings_path

_FIX = Path(__file__).resolve().parents[1] / "fixtures"
_XLK_FIXTURE = _FIX / "spdr_holdings_xlk_2026_09_03.xlsx"
_XLK_SHA256 = "4c45202d1138e83f5f457edb164af56a6af02f4abff59b266532511f7ba5f314"
_NOW = datetime(2026, 9, 5, 12, 0, tzinfo=UTC)

_NS = "http://schemas.openxmlformats.org/spreadsheetml/2006/main"


def _xlsx(rows: list[list[str]]) -> bytes:
    """합성 시트(inline string) — 발행처 형상 변화를 흉내내는 최소 xlsx."""
    cells = []
    for row_index, row in enumerate(rows, start=1):
        body = "".join(
            f'<c r="{chr(65 + col)}{row_index}" t="inlineStr"><is><t>{value}</t></is></c>'
            for col, value in enumerate(row)
        )
        cells.append(f'<row r="{row_index}">{body}</row>')
    sheet = (
        f'<?xml version="1.0"?><worksheet xmlns="{_NS}"><sheetData>'
        + "".join(cells)
        + "</sheetData></worksheet>"
    )
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        archive.writestr("xl/worksheets/sheet1.xml", sheet)
    return buffer.getvalue()


_HEADER = ["Name", "Ticker", "Identifier", "SEDOL", "Weight", "Sector", "Shares Held",
           "Local Currency"]


def _sheet(data_rows: list[list[str]], *, as_of: str = "As of 03-Sep-2026",
           ticker: str = "XLK") -> bytes:
    return _xlsx([
        ["Fund Name:", "Technology Select Sector SPDR Fund"],
        ["Ticker Symbol:", ticker],
        ["Holdings:", as_of],
        [],
        _HEADER,
        *data_rows,
    ])


def _fund(ticker: str, symbols: list[str]) -> spdr.SpdrFundHoldings:
    return spdr.SpdrFundHoldings(
        fund_ticker=ticker,
        fund_name=f"{ticker} fund",
        as_of="2026-09-03",
        holdings=tuple(
            spdr.SpdrHolding(symbol=s, name=s, weight_pct=1.0, shares_held=1.0,
                             identifier="", currency="USD")
            for s in symbols
        ),
    )


class TestFixtureIdentity:
    def test_fixture_bytes_are_the_probed_response(self) -> None:
        assert hashlib.sha256(_XLK_FIXTURE.read_bytes()).hexdigest() == _XLK_SHA256


class TestParseRealFixture:
    def test_header_block_gives_fund_identity_and_as_of(self) -> None:
        fund, _ = spdr.parse_holdings_xlsx(_XLK_FIXTURE.read_bytes())
        assert fund.fund_ticker == "XLK"
        assert "Technology Select Sector" in fund.fund_name
        assert fund.as_of == "2026-09-03"

    def test_holdings_carry_weight_and_shares(self) -> None:
        fund, stats = spdr.parse_holdings_xlsx(_XLK_FIXTURE.read_bytes())
        assert len(fund.holdings) == 74
        assert stats["holding_count"] == 74
        top = fund.holdings[0]
        assert top.symbol == "NVDA"
        assert top.name == "NVIDIA CORP"
        assert top.weight_pct == pytest.approx(14.904975)
        assert top.shares_held == pytest.approx(79_039_727.0)
        assert top.identifier == "67066G104"
        assert top.currency == "USD"

    def test_non_security_rows_are_dropped_with_a_reason(self) -> None:
        _, stats = spdr.parse_holdings_xlsx(_XLK_FIXTURE.read_bytes())
        assert stats["dropped_counts"]["NO_TICKER"] == 9
        assert stats["data_rows"] == 83


class TestParseDefects:
    def test_non_xlsx_bytes_fail_loud(self) -> None:
        with pytest.raises(spdr.SpdrHoldingsParseError):
            spdr.parse_holdings_xlsx(b"not a zip")

    def test_missing_column_header_fails_loud(self) -> None:
        content = _xlsx([["Fund Name:", "X"], ["Ticker Symbol:", "XLK"],
                         ["Holdings:", "As of 03-Sep-2026"], ["Name", "Symbol"]])
        with pytest.raises(spdr.SpdrHoldingsParseError, match="header row"):
            spdr.parse_holdings_xlsx(content)

    def test_missing_as_of_fails_loud(self) -> None:
        with pytest.raises(spdr.SpdrHoldingsParseError, match="As of"):
            spdr.parse_holdings_xlsx(_sheet([], as_of="unavailable"))

    def test_missing_fund_ticker_fails_loud(self) -> None:
        with pytest.raises(spdr.SpdrHoldingsParseError, match="fund ticker"):
            spdr.parse_holdings_xlsx(_sheet([], ticker=""))

    def test_workbook_without_a_sheet_fails_loud(self) -> None:
        buffer = io.BytesIO()
        with zipfile.ZipFile(buffer, "w") as archive:
            archive.writestr("docProps/core.xml", "<x/>")
        with pytest.raises(spdr.SpdrHoldingsParseError, match="worksheet"):
            spdr.parse_holdings_xlsx(buffer.getvalue())

    def test_duplicate_ticker_is_counted_once(self) -> None:
        rows = [
            ["A CORP", "AAA", "1", "s", "1.0", "-", "10", "USD"],
            ["A CORP", "AAA", "1", "s", "1.0", "-", "10", "USD"],
        ]
        fund, stats = spdr.parse_holdings_xlsx(_sheet(rows))
        assert len(fund.holdings) == 1
        assert stats["dropped_counts"]["DUPLICATE_TICKER"] == 1

    def test_unparsable_numbers_become_none_not_zero(self) -> None:
        rows = [["A CORP", "AAA", "1", "s", "-", "-", "", "USD"]]
        fund, _ = spdr.parse_holdings_xlsx(_sheet(rows))
        assert fund.holdings[0].weight_pct is None
        assert fund.holdings[0].shares_held is None


class TestSymbolNormalization:
    @pytest.mark.parametrize(
        ("raw", "expected"),
        [("brk/b", "BRK.B"), (" aapl ", "AAPL"), ("", ""), (None, "")],
    )
    def test_slash_class_shares_join_the_screener_dot_form(self, raw, expected) -> None:
        assert spdr.normalize_symbol(raw) == expected


class TestDisagreementMetric:
    def test_modal_label_comes_from_the_data_not_a_handmade_table(self) -> None:
        fund = _fund("XLK", ["AAA", "BBB", "CCC", "DDD"])
        result = spdr.compare_with_sector_map(fund and [fund], {
            "AAA": "Technology", "BBB": "Technology", "CCC": "Industrials", "DDD": "",
        })
        row = result["per_fund"][0]
        assert row["modal_sector"] == "Technology"
        assert row["modal_count"] == 2
        assert row["labeled"] == 3
        assert row["unlabeled"] == 1
        assert row["disagree"] == 1
        assert result["disagree_total"] == 1
        assert result["unlabeled_total"] == 1

    def test_real_fixture_disagreement_is_measured_not_assumed(self) -> None:
        fund, _ = spdr.parse_holdings_xlsx(_XLK_FIXTURE.read_bytes())
        labels = {h.symbol: "Technology" for h in fund.holdings}
        labels[fund.holdings[1].symbol] = "Consumer Discretionary"
        result = spdr.compare_with_sector_map([fund], labels)
        assert result["per_fund"][0]["modal_sector"] == "Technology"
        assert result["per_fund"][0]["disagree"] == 1

    def test_symbols_in_two_funds_are_surfaced(self) -> None:
        result = spdr.compare_with_sector_map(
            [_fund("XLK", ["AAA", "BBB"]), _fund("XLC", ["BBB"])],
            {"AAA": "Technology", "BBB": "Technology"},
        )
        assert result["multi_fund_symbols"] == ["BBB"]
        assert result["symbol_count"] == 2

    def test_empty_fund_list_is_not_an_error(self) -> None:
        result = spdr.compare_with_sector_map([], {})
        assert result["per_fund"] == []
        assert result["disagree_total"] == 0


class TestSectorProjection:
    def test_ambiguous_membership_is_omitted_never_guessed(self) -> None:
        mapping = spdr.sector_map_from_holdings(
            [_fund("XLK", ["AAA", "BBB"]), _fund("XLC", ["BBB", "CCC"])]
        )
        assert mapping == {"AAA": "XLK", "CCC": "XLC"}


class TestRefreshCycle:
    def _config(self, bodies: dict[str, bytes]) -> tuple[spdr.SpdrHoldingsConfig, list[str]]:
        seen: list[str] = []

        def fetch(url: str) -> bytes:
            seen.append(url)
            ticker = url.rsplit("-", 1)[-1].split(".")[0].upper()
            if ticker not in bodies:
                raise OSError(f"no fixture for {ticker}")
            return bodies[ticker]

        return spdr.SpdrHoldingsConfig(tickers=("XLK",), fetch_bytes=fetch), seen

    def test_default_is_off_and_makes_no_call_or_write(self, tmp_path: Path) -> None:
        result = spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW)
        assert result["status"] == "DISABLED_BY_LICENSE"
        assert result["reason"] == spdr.LICENSE_STATUS
        assert "OFF" in result["blank_reason"]
        assert not us_sector_etf_holdings_path(tmp_path).exists()

    def test_enabled_run_writes_observation_only_payload(self, tmp_path: Path) -> None:
        config, seen = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config,
        )
        assert result["status"] == "OK"
        assert result["fund_count"] == 1
        assert result["holding_count"] == 74
        assert len(seen) == 1
        payload = spdr.load_us_sector_etf_holdings(tmp_path)
        assert payload["decision_weight"] == 0.0
        assert payload["role"] == "OBSERVATION_ONLY_NOT_SECTOR_SSOT"
        assert payload["license"]["status"] == spdr.LICENSE_STATUS
        assert payload["attribution"] == spdr.SOURCE_ATTRIBUTION
        assert payload["comparison"]["status"] == "NOT_COMPUTED"

    def test_comparison_is_stamped_when_a_sector_map_is_given(self, tmp_path: Path) -> None:
        config, _ = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        fund, _ = spdr.parse_holdings_xlsx(_XLK_FIXTURE.read_bytes())
        labels = {h.symbol: "Technology" for h in fund.holdings}
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config, sector_by_symbol=labels,
        )
        assert result["disagree_total"] == 0
        payload = spdr.load_us_sector_etf_holdings(tmp_path)
        assert payload["comparison"]["per_fund"][0]["modal_sector"] == "Technology"

    def test_same_day_rerun_makes_no_call(self, tmp_path: Path) -> None:
        config, seen = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW, enabled=True, config=config)
        seen.clear()
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert seen == []
        assert result["cached"] is True

    def test_force_refetches_the_same_day(self, tmp_path: Path) -> None:
        config, seen = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW, enabled=True, config=config)
        seen.clear()
        spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config, force=True
        )
        assert len(seen) == 1

    def test_one_fund_failure_does_not_kill_the_rest(self, tmp_path: Path) -> None:
        def fetch(url: str) -> bytes:
            if "xlc" in url:
                raise TimeoutError("ssga down")
            return _XLK_FIXTURE.read_bytes()

        config = spdr.SpdrHoldingsConfig(tickers=("XLK", "XLC"), fetch_bytes=fetch)
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "PARTIAL"
        assert result["source_errors"] == ["XLC"]
        assert result["fund_count"] == 1

    def test_total_failure_without_cache_is_unavailable_not_empty_success(
        self, tmp_path: Path
    ) -> None:
        def fetch(url: str) -> bytes:
            raise OSError("down")

        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True,
            config=spdr.SpdrHoldingsConfig(tickers=("XLK",), fetch_bytes=fetch),
        )
        assert result["status"] == "UNAVAILABLE_NO_FUND"
        assert result["blank_reason"]
        assert not us_sector_etf_holdings_path(tmp_path).exists()

    def test_total_failure_keeps_the_previous_observation(self, tmp_path: Path) -> None:
        config, _ = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW, enabled=True, config=config)
        before = us_sector_etf_holdings_path(tmp_path).read_bytes()

        def fetch(url: str) -> bytes:
            raise OSError("down")

        later = _NOW.replace(day=6)
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=later, enabled=True,
            config=spdr.SpdrHoldingsConfig(tickers=("XLK",), fetch_bytes=fetch),
        )
        assert result["status"] == "PARTIAL"
        assert result["kept_cache"] is True
        assert us_sector_etf_holdings_path(tmp_path).read_bytes() == before

    def test_oversized_response_is_rejected(self, tmp_path: Path) -> None:
        config = spdr.SpdrHoldingsConfig(
            tickers=("XLK",),
            fetch_bytes=lambda url: b"x" * 100,
            max_response_bytes=10,
        )
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "UNAVAILABLE_NO_FUND"

    def test_corrupt_cache_is_not_read_as_a_valid_observation(self, tmp_path: Path) -> None:
        us_sector_etf_holdings_path(tmp_path).write_text("{oops", encoding="utf-8")
        assert spdr.load_us_sector_etf_holdings(tmp_path) is None
        config, seen = self._config({"XLK": _XLK_FIXTURE.read_bytes()})
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True, config=config
        )
        assert result["status"] == "OK"
        assert len(seen) == 1

    def test_unexpected_internal_error_is_fail_soft(
        self, tmp_path: Path, monkeypatch: pytest.MonkeyPatch
    ) -> None:
        def explode(path, data, **kwargs):
            raise OSError("disk full")

        monkeypatch.setattr(spdr, "write_json", explode)
        result = spdr.refresh_us_sector_etf_holdings(
            tmp_path, now=_NOW, enabled=True,
            config=spdr.SpdrHoldingsConfig(
                tickers=("XLK",), fetch_bytes=lambda url: _XLK_FIXTURE.read_bytes()
            ),
        )
        assert result["status"] == "ERROR"
        assert result["error_type"] == "OSError"
        assert result["blank_reason"]


class TestHostAllowlist:
    @pytest.mark.parametrize(
        "url",
        [
            "http://www.ssga.com/library-content/x.xlsx",
            "https://evil.example.com/library-content/x.xlsx",
            "https://www.ssga.com.evil.com/x.xlsx",
        ],
    )
    def test_other_hosts_are_refused(self, url: str) -> None:
        with pytest.raises(ValueError):
            spdr._check_url(url)

    def test_the_declared_url_template_stays_on_the_allowlisted_host(self) -> None:
        spdr._check_url(spdr.HOLDINGS_URL_TEMPLATE.format(ticker="xlk"))


class TestReadMembership:
    def test_absent_observation_states_the_reason(self, tmp_path: Path) -> None:
        result = spdr.read_sector_membership(tmp_path, "AAPL")
        assert result["status"] == "UNAVAILABLE"
        assert result["blank_reason"]
        assert result["decision_weight"] == 0.0

    def test_member_lookup_returns_fund_and_weight(self, tmp_path: Path) -> None:
        config = spdr.SpdrHoldingsConfig(
            tickers=("XLK",), fetch_bytes=lambda url: _XLK_FIXTURE.read_bytes()
        )
        spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW, enabled=True, config=config)
        result = spdr.read_sector_membership(tmp_path, "nvda")
        assert result["status"] == "OK"
        assert result["memberships"][0]["fund_ticker"] == "XLK"
        assert result["memberships"][0]["as_of"] == "2026-09-03"
        assert result["decision_weight"] == 0.0
        assert "SSOT" in result["note"]

    def test_non_member_is_a_fact_not_an_error(self, tmp_path: Path) -> None:
        config = spdr.SpdrHoldingsConfig(
            tickers=("XLK",), fetch_bytes=lambda url: _XLK_FIXTURE.read_bytes()
        )
        spdr.refresh_us_sector_etf_holdings(tmp_path, now=_NOW, enabled=True, config=config)
        result = spdr.read_sector_membership(tmp_path, "ZZZZ")
        assert result["status"] == "NOT_A_MEMBER"
        assert "ZZZZ" in result["blank_reason"]


def _code_without_prose(module_path: str) -> str:
    """모듈 소스에서 **도크스트링을 뺀 코드**(주석은 unparse 가 이미 버린다).

    배선 금지 가드는 "코드가 이 모듈을 부르는가"를 물어야 한다 — 원문 문자열 검사로는 잣대 결정을
    적어 둔 **서술**까지 배선으로 오판한다(2026-09-06 실제 발생: 섹터 SSOT 결정 각인이 걸렸다).
    """
    tree = ast.parse(Path(module_path).read_text(encoding="utf-8"))
    for node in ast.walk(tree):
        if isinstance(
            node, ast.Module | ast.ClassDef | ast.FunctionDef | ast.AsyncFunctionDef
        ) and ast.get_docstring(node) is not None:
            node.body = node.body[1:] or [ast.Pass()]
    return ast.unparse(ast.fix_missing_locations(tree))


class TestNoSectorSsotWiring:
    """섹터 소속 판정은 계속 us_sector_provider 가 소유한다(owner 잣대 결정 2026-09-06) —
    SPDR 은 교차검증 전용이라 소속·후보 경로가 이 모듈을 **부르지 않는다**."""

    @pytest.mark.parametrize(
        "module_path",
        [
            "stockbot/markets/us/sources/us_sector_provider.py",
            # the screener-cache collector (the retired US scan's side effect, STR-25 S4)
            "stockbot/markets/us/sources/us_market_daily.py",
        ],
    )
    def test_sector_and_candidate_path_do_not_import_the_provider(
        self, module_path: str
    ) -> None:
        # 서술(도크스트링)은 배선이 아니다 — 코드에서의 언급만 금지한다(import·문자열 인자 포함).
        assert "spdr_sector_holdings" not in _code_without_prose(module_path)

    def test_the_wiring_guard_still_catches_a_real_import(self, tmp_path: Path) -> None:
        """뮤테이션 — 도크스트링을 걷어낸 뒤에도 **진짜 배선**은 잡힌다(가드 약화 0)."""
        wired = tmp_path / "wired.py"
        wired.write_text(
            '"""spdr_sector_holdings 를 쓰지 않는다는 서술."""\n'
            "from stockbot.markets.us.sources import spdr_sector_holdings\n",
            encoding="utf-8",
        )
        assert "spdr_sector_holdings" in _code_without_prose(str(wired))
        prose_only = tmp_path / "prose.py"
        prose_only.write_text(
            '"""spdr_sector_holdings 는 교차검증 전용이다."""\nX = 1\n',
            encoding="utf-8",
        )
        assert "spdr_sector_holdings" not in _code_without_prose(str(prose_only))
