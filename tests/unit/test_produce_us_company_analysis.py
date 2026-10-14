"""SU-1 미장 CompanyAnalysis producer — 시세/차트/기술지표 채움 + 미배선 축의 정직한 영수증.

fake KIS 는 실측 거동을 재현한다(us_flow/observe/research.md §C):
  · 일봉 HHDFS76240000 = 1콜 100행 · BYMD 가 커서이고 **경계 1행이 중복**된다.
  · 분봉 HHDFS76950200 = 1콜 120행 · NEXT="1" + KEYB(이전 페이지 最古 - nmin분) → 중복 0,
    NEXT="" 면 커서를 무시하고 최신 페이지를 재반환한다.
그래서 페이징·중복제거·리샘플이 실제 응답 형상 위에서 검증된다.
"""
from __future__ import annotations

from datetime import UTC, datetime, timedelta
from types import SimpleNamespace
from urllib.error import HTTPError
from zoneinfo import ZoneInfo

import pytest

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
from stockbot.analysis.produce_company_analysis import CompanyAnalysisRequest
from stockbot.markets.us.analysis.produce_us_company_analysis import produce_us_company_analysis
from stockbot.markets.us.sources.finnhub_client import (
    UsAnnualFinancial,
    UsBasicFinancials,
    UsCompanyProfile,
    UsNewsItem,
    UsRecommendation,
)
from stockbot.markets.us.sources.finra_short import (
    FinraRegShoRow,
    FinraShortInterestRow,
)
from stockbot.markets.us.sources.sec_edgar_client import SecEdgarClient
from stockbot.shared.calendar_sessions import is_trading_session
from stockbot.shared.contracts.company_analysis import (
    AnalysisFact,
    DisclosureFact,
    InsiderTrade,
    InstitutionalManagerHolding,
    InstitutionalOwnershipSnapshot,
    MajorHolderChange,
)
from stockbot.shared.contracts.instrument_evidence import EvidenceHealth
from stockbot.shared.contracts.us_research import (
    UsResearchComponent,
    UsResearchMetric,
    UsResearchRecord,
)

_ET = ZoneInfo("America/New_York")
_NOW = datetime(2026, 7, 30, 20, 30, tzinfo=UTC)  # 16:30 ET — 정규장 종료 직후


def _request(symbol: str = "AAPL") -> CompanyAnalysisRequest:
    return CompanyAnalysisRequest(
        symbol=symbol,
        market="US",
        fallback_name=symbol,
        pit_cutoff=_NOW.isoformat(),
        generator_revision="test.v1",
    )


class _FakeUsQuoteClient:
    """KIS 해외 시세 stub — 현재가/일봉/분봉 3 TR 의 실측 형상."""

    DAILY_PAGE_ROWS = 100
    MINUTE_PAGE_ROWS = 120
    LISTED_FROM = datetime(2019, 1, 2)

    def __init__(self, *, minute_error: bool = False, venue: str = "NAS") -> None:
        self.config = SimpleNamespace(tr_ids=SimpleNamespace(price="US_PRICE"))
        self.calls: list[str] = []
        self.daily_cursors: list[str] = []
        self.minute_cursors: list[tuple[str, str]] = []
        self.minute_intervals: list[str] = []
        self.exchanges: list[str] = []
        self.minute_error = minute_error
        self.venue = venue

    # 일봉: 종료일(BYMD) 이하 100 거래일을 NEWEST-FIRST 로. BYMD 공백 = 최신부터.
    def _daily_rows(self, bymd: str) -> list[dict[str, str]]:
        end = datetime.strptime(bymd, "%Y%m%d") if bymd else datetime(2026, 7, 30)
        rows: list[dict[str, str]] = []
        day = end
        while len(rows) < self.DAILY_PAGE_ROWS and day >= self.LISTED_FROM:
            if is_trading_session("US", day.date().isoformat()):
                close = 210.0 - (datetime(2026, 7, 30) - day).days * 0.05
                rows.append({
                    "xymd": day.strftime("%Y%m%d"),
                    "open": f"{close - 0.8:.2f}",
                    "high": f"{close + 1.2:.2f}",
                    "low": f"{close - 1.5:.2f}",
                    "clos": f"{close:.2f}",
                    "tvol": "50000000",
                })
            day -= timedelta(days=1)
        return rows

    # 분봉: ET 04:00~20:00 NMIN 격자. KEYB(=YYYYMMDDHHMMSS) 이하 120행 NEWEST-FIRST.
    def _minute_grid(self, nmin: int) -> list[datetime]:
        grid: list[datetime] = []
        day = datetime(2026, 7, 30)
        while len(grid) < 1200:
            if day.weekday() < 5:
                stamps = [
                    day.replace(hour=4) + timedelta(minutes=nmin * step)
                    for step in range(((20 - 4) * 60) // nmin)
                ]
                grid = stamps + grid
            day -= timedelta(days=1)
        return grid

    def _minute_rows(self, keyb: str, next_flag: str, nmin: int) -> list[dict[str, str]]:
        grid = self._minute_grid(nmin)
        # NEXT 가 비어 있으면 커서를 무시하고 최신 페이지를 준다(실측 반례).
        if keyb and next_flag == "1":
            cutoff = datetime.strptime(keyb, "%Y%m%d%H%M%S")
            grid = [stamp for stamp in grid if stamp <= cutoff]
        page = grid[-self.MINUTE_PAGE_ROWS:]
        rows: list[dict[str, str]] = []
        for stamp in reversed(page):  # NEWEST-FIRST
            close = 210.0 + stamp.hour * 0.1 + stamp.minute * 0.01
            rows.append({
                "xymd": stamp.strftime("%Y%m%d"),
                "xhms": stamp.strftime("%H%M%S"),
                "open": f"{close - 0.2:.2f}",
                "high": f"{close + 0.3:.2f}",
                "low": f"{close - 0.4:.2f}",
                "last": f"{close:.2f}",
                "evol": "12000",
            })
        return rows

    def query(self, *, tr_id: str, path: str, params: dict[str, str]):
        self.calls.append(path)
        self.exchanges.append(params.get("EXCD", ""))
        if params.get("EXCD") != self.venue:
            return {"rt_cd": "0", "output": {}, "output2": []}  # 다른 거래소 = 빈 응답
        if path.endswith("quotations/price"):
            return {"rt_cd": "0", "output": {
                "rsym": f"DNAS{params['SYMB']}", "last": "213.55", "base": "211.00",
                "diff": "2.55", "rate": "1.21", "tvol": "50000000", "tamt": "1000000000",
                "zdiv": "4", "ordy": "매수불가",
            }}
        if path.endswith("quotations/dailyprice"):
            bymd = params.get("BYMD", "")
            self.daily_cursors.append(bymd)
            return {"rt_cd": "0", "output1": {}, "output2": self._daily_rows(bymd)}
        if path.endswith("inquire-time-itemchartprice"):
            if self.minute_error:
                raise RuntimeError("overseas minute TR unavailable")
            keyb, next_flag = params.get("KEYB", ""), params.get("NEXT", "")
            self.minute_cursors.append((keyb, next_flag))
            self.minute_intervals.append(params.get("NMIN", ""))
            return {"rt_cd": "0", "output1": {}, "output2": self._minute_rows(
                keyb, next_flag, int(params.get("NMIN", "1"))
            )}
        raise AssertionError(f"unexpected path {path}")


def _produce(tmp_path, client, **kwargs):
    kwargs.setdefault("intraday_target_bars", 240)
    return produce_us_company_analysis(
        _request(),
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=client,
        now=_NOW,
        **kwargs,
    )


def _section(analysis, name):
    return next(item for item in analysis.evidence.sections if item.section == name)


class _FakeOfficialSectorClient:
    def __init__(self) -> None:
        self.calls = 0

    def fetch_component(self, **_kwargs) -> UsResearchComponent:
        self.calls += 1
        return UsResearchComponent(
            key="sector_official", label="섹터 공식 데이터", source="official",
            cadence="daily", health="LIVE", as_of=_NOW.isoformat(), revision="sector-rev",
            records=(UsResearchRecord(
                record_id="official:1", kind="CLINICAL_TRIAL", title="Trial",
                period="2026-07-30", source_url="https://clinicaltrials.gov/study/NCT00000001",
                metrics=(UsResearchMetric("status", "상태", "RECRUITING"),),
            ),), coverage=1.0,
        )


def test_us_research_bundle_pins_sector_component_and_all_axis_receipts(tmp_path) -> None:
    official = _FakeOfficialSectorClient()
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), official_sector_client=official,
        company_name="Acme", sector="Healthcare", industry="Biotechnology",
    )

    assert official.calls == 1
    assert analysis.us_research is not None
    assert len(analysis.us_research.components) == 7
    sector = next(row for row in analysis.us_research.components if row.key == "sector_official")
    assert sector.revision == "sector-rev" and len(sector.records) == 1
    evidence = _section(analysis, "us_research")
    assert "sector-rev" in evidence.member_revisions


def test_current_sector_api_is_not_backdated_into_historical_pit(tmp_path) -> None:
    official = _FakeOfficialSectorClient()
    request = CompanyAnalysisRequest(
        symbol="AAPL", market="US", fallback_name="AAPL",
        pit_cutoff=(_NOW - timedelta(minutes=10)).isoformat(), generator_revision="test.v1",
    )
    analysis = produce_us_company_analysis(
        request, company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path), quote_client=_FakeUsQuoteClient(),
        now=_NOW, official_sector_client=official, company_name="Acme",
        sector="Healthcare", industry="Biotechnology", intraday_target_bars=240,
    )

    assert official.calls == 0
    assert analysis.us_research is None
    assert _section(analysis, "us_research").health == EvidenceHealth.UNSUPPORTED


def test_us_producer_pages_daily_history_into_one_us_chart_identity(tmp_path) -> None:
    client = _FakeUsQuoteClient()
    analysis = _produce(tmp_path, client)

    series = ChartSeriesStore(tmp_path).load("US", "AAPL", "1d")
    assert series is not None
    assert series.market == "US" and series.timezone == "America/New_York"
    assert series.adjusted is True and series.interval == "1d"
    assert len(series.bars) == 1_000, "일봉 목표 깊이(1,000)까지 BYMD 커서로 페이징해야 한다"
    dates = [bar.date for bar in series.bars]
    assert dates == sorted(dates) and len(set(dates)) == len(dates), (
        "경계 중복행(커서 일자 재반환)이 시계열에 남으면 안 된다"
    )
    assert analysis.market_snapshot.daily_basis.source_bar_revision == series.bar_set_id
    completed = ChartSeriesStore(tmp_path).load_by_id(analysis.market_snapshot.bar_revision)
    assert completed.bars == series.bars
    assert analysis.technicals.daily_basis == analysis.market_snapshot.daily_basis
    assert analysis.market_snapshot.price == pytest.approx(213.55)
    assert analysis.market_snapshot.price_status == "REFERENCE"
    assert analysis.market_snapshot.price_session == "CLOSED_REFERENCE"
    assert analysis.market_snapshot.expected_session == "AFTER"


def test_us_in_session_analysis_separates_current_quote_from_the_last_completed_daily_set(tmp_path, monkeypatch):
    monkeypatch.setitem(globals(), "_NOW", datetime(2026, 7, 30, 15, 0, tzinfo=UTC))
    analysis = _produce(tmp_path, _FakeUsQuoteClient())
    basis = analysis.market_snapshot.daily_basis
    assert basis.completed_through == "2026-07-29"
    assert basis.exclusions == (("2026-07-30", "FORMING"),)
    assert analysis.technicals.daily_basis == basis and analysis.technicals.bar_count == 999
    assert analysis.derived_metrics.drawdown.window_end_date == "2026-07-29"
    raw = ChartSeriesStore(tmp_path).load_by_id(basis.source_bar_revision)
    assert len(raw.bars) == 1000 and raw.bars[-1].date == "2026-07-30"


def test_second_us_analysis_pages_only_the_newest_daily_page_when_history_agrees(tmp_path) -> None:
    first = _FakeUsQuoteClient()
    _produce(tmp_path, first)
    stored = ChartSeriesStore(tmp_path).load("US", "AAPL", "1d")
    second = _FakeUsQuoteClient()
    _produce(tmp_path, second)

    assert len(first.daily_cursors) >= 10
    assert second.daily_cursors == [""]          # 최신 1페이지만(BYMD 공백 = 최신부터)
    again = ChartSeriesStore(tmp_path).load("US", "AAPL", "1d")
    assert again.bars == stored.bars and len(again.bars) == 1_000

    class Rebased(_FakeUsQuoteClient):           # 배당락·분할로 수정주가가 재산출된 날
        def _daily_rows(self, bymd: str) -> list[dict[str, str]]:
            rows = super()._daily_rows(bymd)
            for row in rows:
                for key in ("open", "high", "low", "clos"):
                    row[key] = f"{float(row[key]) * 0.99:.2f}"
            return rows

    rebased = Rebased()
    _produce(tmp_path, rebased)
    assert len(rebased.daily_cursors) == 1 + len(first.daily_cursors)
    reference = tmp_path / "fresh"
    _produce(reference, Rebased())
    assert (
        ChartSeriesStore(tmp_path).load("US", "AAPL", "1d").bars
        == ChartSeriesStore(reference).load("US", "AAPL", "1d").bars
    )


def _produce_after_hours(tmp_path, client, *, target: int = 480):
    """A cut-off after the fake's whole 04:00~20:00 grid, so every fetched minute is complete."""
    later = datetime(2026, 7, 31, 1, 30, tzinfo=UTC)  # 21:30 ET
    return produce_us_company_analysis(
        CompanyAnalysisRequest(
            symbol="AAPL", market="US", fallback_name="AAPL", pit_cutoff=later.isoformat(),
            generator_revision="test.v1",
        ),
        company_store=CompanyAnalysisStore(tmp_path), chart_store=ChartSeriesStore(tmp_path),
        quote_client=client, now=later, intraday_target_bars=target,
    )


def test_second_us_analysis_pages_minutes_only_back_to_the_stored_end(tmp_path) -> None:
    first = _FakeUsQuoteClient()
    _produce_after_hours(tmp_path, first)
    stored = {i: ChartSeriesStore(tmp_path).load("US", "AAPL", i) for i in ("1m", "5m", "15m")}
    second = _FakeUsQuoteClient()
    _produce_after_hours(tmp_path, second)

    assert len(first.minute_cursors) == 4          # 480봉 = 120 × 4
    assert len(second.minute_cursors) == 1         # 저장본 끝과 겹칠 때까지 1쪽 + 저장본의 이전 봉
    for interval, before in stored.items():
        after = ChartSeriesStore(tmp_path).load("US", "AAPL", interval)
        assert after.bars == before.bars and after.gap_count == before.gap_count

    class Revised(_FakeUsQuoteClient):             # 저장 뒤 원천이 과거 분봉을 고쳤다
        def _minute_rows(self, keyb: str, next_flag: str, nmin: int) -> list[dict[str, str]]:
            rows = super()._minute_rows(keyb, next_flag, nmin)
            for row in rows:
                row["evol"] = "12001"
            return rows

    revised = Revised()
    _produce_after_hours(tmp_path, revised)
    assert len(revised.minute_cursors) == 1 + 4    # 겹치는 봉이 달라 전부 다시
    fresh = tmp_path / "fresh"
    _produce_after_hours(fresh, Revised())
    assert (
        ChartSeriesStore(tmp_path).load("US", "AAPL", "1m").bars
        == ChartSeriesStore(fresh).load("US", "AAPL", "1m").bars
    )


def test_us_producer_uses_the_verified_active_session_trade(tmp_path) -> None:
    class SessionClient(_FakeUsQuoteClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]):
            if path.endswith("quotations/inquire-ccnl"):
                return {"rt_cd": "0", "output2": [{
                    "mtyp": "3", "last": "214.33", "diff": "0.78", "rate": "0.37",
                    "evol": "25", "tvol": "50000025", "khms": "163000",
                }]}
            return super().query(tr_id=tr_id, path=path, params=params)

    client = SessionClient()
    analysis = _produce(tmp_path, client, intraday_target_bars=1_200)
    snapshot = analysis.market_snapshot

    assert snapshot.price == pytest.approx(214.33)
    assert snapshot.price_session == "AFTER"
    assert snapshot.expected_session == "AFTER"
    assert snapshot.price_status == "LIVE"
    assert snapshot.price_source == "kis_overseas_session_trade"
    assert snapshot.regular_close is not None
    # 페이징: 경계 중복(커서 일자 1행 재반환)으로 페이지당 순증 ~99행 → 1,000봉 = 11콜.
    # 거래소는 현재가가 정한 하나로 고정된다.
    assert len(client.daily_cursors) == 11
    assert set(client.exchanges) == {"NAS"}


def test_us_minor_symbol_analysis_survives_when_price_endpoint_is_empty_but_session_trades(tmp_path) -> None:
    class SessionOnlyClient(_FakeUsQuoteClient):
        def query(self, *, tr_id: str, path: str, params: dict[str, str]):
            if path.endswith("quotations/inquire-ccnl"):
                return {"rt_cd": "0", "output2": [{
                    "mtyp": "3", "last": "6.18", "diff": "-0.45", "rate": "-6.79",
                    "evol": "126", "tvol": "126", "khms": "195800",
                }]}
            if path.endswith("quotations/price"):
                return {"rt_cd": "0", "output": {}}
            return super().query(tr_id=tr_id, path=path, params=params)

    analysis = _produce(tmp_path, SessionOnlyClient(), intraday_target_bars=1_200)

    assert analysis.market_snapshot.price == pytest.approx(6.18)
    assert analysis.market_snapshot.price_session == "AFTER"
    assert analysis.market_snapshot.price_status == "LIVE"


def test_us_producer_derives_technicals_and_levels_from_pinned_bars(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeUsQuoteClient())

    technicals = analysis.technicals
    assert technicals is not None
    assert technicals.atr14 is not None and technicals.rsi14 is not None
    assert technicals.sma20 is not None and technicals.sma240 is not None
    assert technicals.high_252 is not None and technicals.low_252 is not None
    # 레벨 블록(매물대·전일 고저)도 같은 봉에서 붙는다 — 시장 중립 producer 재사용.
    assert technicals.prior_high is not None
    assert technicals.supply_bucket in {"HEAVY", "LIGHT", "CLEAR"}
    drawdown = analysis.derived_metrics.drawdown
    assert drawdown is not None and drawdown.lookback_bars == 1_000


def test_us_market_risk_stays_none_without_benchmark_history(tmp_path) -> None:
    """US 지수 일봉이 없으면 베타 6필드는 정직하게 빈다(국장 지수로 대체하지 않는다)."""
    technicals = _produce(tmp_path, _FakeUsQuoteClient()).technicals

    assert technicals is not None
    assert technicals.beta is None and technicals.beta_benchmark is None
    assert technicals.beta_window_days is None and technicals.beta_sample is None
    assert technicals.realized_vol_annual_pct is None
    assert technicals.residual_vol_annual_pct is None


def test_us_market_risk_fills_all_six_fields_from_injected_benchmark(tmp_path) -> None:
    """주입된 US 벤치마크 종가로 베타·실현/잔차변동성 6필드가 전부 채워진다."""
    baseline = _produce(tmp_path, _FakeUsQuoteClient())
    series = ChartSeriesStore(tmp_path).load("US", "AAPL", "1d")
    assert series is not None and baseline.technicals.beta is None
    # 종목 봉과 **같은 거래일**의 지수 종가(교집합 정렬 대상). 계단형 변동을 섞어 시장 수익률의
    # 분산이 0 이 아니게 한다(분산 0이면 회귀가 정의되지 않아 None 이 정상이다).
    closes = {
        bar.date.replace("-", ""): 500.0 + index * 0.4 + (index % 3) * 0.9
        for index, bar in enumerate(series.bars)
    }

    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(),
        benchmark_label="S&P500(SPY)", benchmark_closes=closes,
    )

    technicals = analysis.technicals
    assert technicals.beta is not None
    assert technicals.beta_benchmark == "S&P500(SPY)"
    assert technicals.beta_window_days == 60 and technicals.beta_sample >= 30
    assert technicals.realized_vol_annual_pct is not None
    assert technicals.residual_vol_annual_pct is not None
    assert technicals.realized_vol_annual_pct >= 0.0


def test_us_benchmark_dates_that_never_intersect_leave_beta_none(tmp_path) -> None:
    """날짜가 하나도 안 겹치는 지수 이력은 길이만 맞아도 베타를 만들지 않는다."""
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), benchmark_label="S&P500(SPY)",
        benchmark_closes={f"1990{index:04d}": 100.0 + index for index in range(1, 300)},
    )

    assert analysis.technicals.beta is None


def test_us_producer_builds_one_five_fifteen_minute_series_from_one_minute_pages(tmp_path) -> None:
    client = _FakeUsQuoteClient()
    analysis = _produce(tmp_path, client)

    store = ChartSeriesStore(tmp_path)
    intraday = store.load("US", "AAPL", "15m")
    assert intraday is not None
    assert intraday.market == "US" and intraday.timezone == "America/New_York"
    assert analysis.market_snapshot.intraday_bar_revision == intraday.bar_set_id
    assert analysis.market_snapshot.intraday_interval == "15m"
    pins = dict(analysis.market_snapshot.intraday_bar_revisions)
    assert tuple(pins) == ("1m", "5m", "15m")
    assert pins["15m"] == intraday.bar_set_id
    assert all(store.load("US", "AAPL", interval).bar_set_id == revision
               for interval, revision in pins.items())
    labels = [bar.date for bar in intraday.bars]
    assert labels == sorted(labels) and len(set(labels)) == len(labels)
    assert all(int(label[-2:]) % 15 == 0 for label in labels), "15분 격자 라벨이어야 한다"
    # 커서 계약: 첫 페이지는 무커서, 이후는 NEXT="1" + 直前 最古 - 1분.
    assert client.minute_cursors[0] == ("", "")
    assert all(flag == "1" for _cursor, flag in client.minute_cursors[1:])
    assert set(client.minute_intervals) == {"1"}, "TF별 재호출 없이 1분 원천 한 번만 페이징한다"
    assert len(client.minute_cursors) <= 2, "테스트의 240봉 예산은 2콜을 넘지 않아야 한다"
    # 완료 구간만 방출한다 — PIT(16:30 ET) 이후 라벨이 있으면 진행봉을 완성봉으로 위장한 것이다.
    newest = datetime.strptime(labels[-1], "%Y-%m-%d %H:%M").replace(tzinfo=_ET)
    assert newest + timedelta(minutes=15) <= _NOW.astimezone(_ET)
    one = store.load("US", "AAPL", "1m")
    five = store.load("US", "AAPL", "5m")
    assert one is not None and five is not None
    newest_one = datetime.strptime(one.bars[-1].date, "%Y-%m-%d %H:%M").replace(tzinfo=_ET)
    newest_five = datetime.strptime(five.bars[-1].date, "%Y-%m-%d %H:%M").replace(tzinfo=_ET)
    assert newest_one + timedelta(minutes=1) <= _NOW.astimezone(_ET)
    assert newest_five + timedelta(minutes=5) <= _NOW.astimezone(_ET)


def test_us_producer_keeps_daily_when_intraday_fails(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeUsQuoteClient(minute_error=True))

    price_bars = _section(analysis, "price_bars")
    assert price_bars.health is EvidenceHealth.LIVE
    assert "분봉" in (price_bars.blank_reason or ""), "분봉 실패는 사유로 드러나야 한다"
    assert analysis.market_snapshot.intraday_bar_revision is None
    assert analysis.market_snapshot.intraday_bar_revisions == ()
    assert ChartSeriesStore(tmp_path).load("US", "AAPL", "1d") is not None


def test_us_producer_stamps_usd_market_cap_in_its_own_slot(tmp_path) -> None:
    analysis = _produce(
        tmp_path,
        _FakeUsQuoteClient(),
        company_name="Apple Inc.",
        exchange="NASDAQ",
        sector="Technology",
        industry="Computer Manufacturing",
        market_cap_usd=3.4e12,
        profile_asof="20260730",
    )

    identity = analysis.identity
    assert identity.market == "US" and identity.name == "Apple Inc."
    assert identity.market_cap_usd == pytest.approx(3.4e12)
    assert identity.market_cap_krw is None, "달러 시총을 원화 슬롯에 넣으면 표기가 통째로 틀린다"
    assert identity.sector == "Technology"
    assert "market_cap_krw" not in analysis.missing_capabilities
    assert "market_cap_usd" not in analysis.missing_capabilities
    assert _section(analysis, "identity").health is EvidenceHealth.LIVE


def test_us_producer_marks_stale_profile_cache_instead_of_hiding_it(tmp_path) -> None:
    analysis = _produce(
        tmp_path,
        _FakeUsQuoteClient(),
        company_name="Apple Inc.",
        sector="Technology",
        market_cap_usd=3.4e12,
        profile_asof="20260701",
    )

    identity = _section(analysis, "identity")
    assert identity.health is EvidenceHealth.STALE
    assert "20260701" in (identity.blank_reason or "")


def test_us_producer_falls_back_to_request_name_when_profile_cache_is_absent(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeUsQuoteClient())

    assert analysis.identity.name == "AAPL"
    assert analysis.identity.market_cap_usd is None
    identity = _section(analysis, "identity")
    assert identity.health is EvidenceHealth.UNSUPPORTED
    assert "NASDAQ" in (identity.blank_reason or "")


def test_us_producer_reports_each_unavailable_axis_without_inventing_values(tmp_path) -> None:
    # sec_client 미주입 경로 — 재무는 SEC 로 배선됐으나 이 실행에 클라이언트가 없어 사유 있는 공백.
    analysis = _produce(tmp_path, _FakeUsQuoteClient())

    expected_reason = {
        "fundamentals": "SEC EDGAR", "business": "Finnhub", "disclosures": "SEC submissions",
        "news": "Finnhub", "consensus": "Finnhub",
        "ownership": "13F", "short": "client가 미주입", "short_flow": "client가 미주입",
        "investor_flow": "일별 투자자 분해", "governance": "client가 미주입",
        "credit_balance": "등가 원장이 없어",
    }
    for section, reason_fragment in expected_reason.items():
        evidence = _section(analysis, section)
        assert evidence.health is EvidenceHealth.UNSUPPORTED, section
        assert reason_fragment in (evidence.blank_reason or ""), section
    # 미배선 축은 **비어 있어야** 한다 — 그럴듯한 값을 만들어 채우지 않는다.
    assert analysis.financial_periods == ()
    assert analysis.valuation is None and analysis.piotroski is None
    assert analysis.consensus is None and analysis.investor_flow is None
    assert analysis.short_interest is None and analysis.governance is None
    assert analysis.news == () and analysis.disclosures == ()


def test_us_producer_saves_under_us_market_key(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeUsQuoteClient())

    stored = CompanyAnalysisStore(tmp_path).load("US", "AAPL")
    assert stored is not None and stored.analysis_id == analysis.analysis_id
    assert not (tmp_path / "company_analysis").exists()  # the analysis lake, no JSON file
    # KR 분석과 같은 저장소를 쓰지만 키가 시장별이라 서로를 덮지 않는다.
    assert CompanyAnalysisStore(tmp_path).load("KR", "AAPL") is None


def test_us_producer_refuses_account_bearing_quote_client_before_fetch(tmp_path) -> None:
    client = _FakeUsQuoteClient()
    client.config = SimpleNamespace(account_no="12345678-01")

    with pytest.raises(RuntimeError, match="account-less"):
        _produce(tmp_path, client)
    assert client.calls == []


_AAPL_CIK = 320193


def _sec_facts_payload() -> dict:
    """SU-3 최소 companyfacts — 2 연간 + 2 분기(밸류 PER 파생에 연간 EPS>0 필요)."""
    usd, eps_unit = "USD", "USD/shares"

    def dur(start, end, val, filed):
        return {"start": start, "end": end, "val": val, "filed": filed, "form": "10-Q"}

    def cap(start, end, val, filed):
        return {**dur(start, end, val, filed), "accn": "0000320193-26-000050"}

    def inst(end, val, filed):
        return {"start": None, "end": end, "val": val, "filed": filed, "form": "10-Q"}

    return {
        "cik": _AAPL_CIK,
        "entityName": "Apple Inc.",
        "facts": {"us-gaap": {
            "RevenueFromContractWithCustomerExcludingAssessedTax": {"units": {usd: [
                dur("2024-01-01", "2024-12-31", 383e9, "2025-02-15"),
                dur("2025-01-01", "2025-12-31", 416e9, "2026-02-15"),
                dur("2025-01-01", "2025-03-31", 124e9, "2025-04-30"),
                dur("2025-04-01", "2025-06-30", 94e9, "2025-07-30"),
            ]}},
            "NetIncomeLoss": {"units": {usd: [
                dur("2024-01-01", "2024-12-31", 97e9, "2025-02-15"),
                dur("2025-01-01", "2025-12-31", 112e9, "2026-02-15"),
                dur("2025-01-01", "2025-03-31", 36e9, "2025-04-30"),
                dur("2025-04-01", "2025-06-30", 24e9, "2025-07-30"),
            ]}},
            "EarningsPerShareDiluted": {"units": {eps_unit: [
                dur("2024-01-01", "2024-12-31", 6.13, "2025-02-15"),
                dur("2025-01-01", "2025-12-31", 7.46, "2026-02-15"),
            ]}},
            "Assets": {"units": {usd: [
                inst("2024-12-31", 352e9, "2025-02-15"),
                inst("2025-12-31", 359e9, "2026-02-15"),
            ]}},
            "StockholdersEquity": {"units": {usd: [
                inst("2024-12-31", 62e9, "2025-02-15"),
                inst("2025-12-31", 73e9, "2026-02-15"),
            ]}},
            # 주식수(BPS 분모 · SU-4) — 최신 연간 15.0B 주. BPS = 73e9/15e9 = $4.8667.
            "WeightedAverageNumberOfDilutedSharesOutstanding": {"units": {"shares": [
                dur("2024-01-01", "2024-12-31", 15.4e9, "2025-02-15"),
                cap("2025-01-01", "2025-12-31", 15.0e9, "2026-02-15"),
            ]}},
            "WeightedAverageNumberOfSharesOutstandingBasic": {"units": {"shares": [
                cap("2025-01-01", "2025-12-31", 14.9e9, "2026-02-15"),
            ]}},
            "PaymentsForRepurchaseOfCommonStock": {"units": {usd: [
                cap("2025-01-01", "2025-12-31", 90e9, "2026-02-15"),
            ]}},
            "StockRepurchasedAndRetiredDuringPeriodShares": {"units": {"shares": [
                cap("2025-01-01", "2025-12-31", 400e6, "2026-02-15"),
            ]}},
        }, "dei": {}},
    }


def _sec_client(tmp_path) -> SecEdgarClient:
    def fetch(url: str):
        if url.endswith("company_tickers.json"):
            return {"0": {"cik_str": _AAPL_CIK, "ticker": "AAPL", "title": "Apple Inc."}}
        if "companyfacts" in url:
            return _sec_facts_payload()
        raise AssertionError(f"unexpected url {url}")

    return SecEdgarClient(
        cik_map_path=tmp_path / "us_cik_map.json", fetch_fn=fetch, now=_NOW,
    )


def test_us_producer_wires_sec_fundamentals_and_derives_valuation(tmp_path) -> None:
    analysis = _produce(tmp_path, _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path))

    fundamentals = _section(analysis, "fundamentals")
    assert fundamentals.health is EvidenceHealth.LIVE
    assert fundamentals.source == "sec_edgar_companyfacts"
    # 재무 탭이 SectionUnavailable 에서 실값으로: 연간 2 + 분기 2.
    periods = analysis.financial_periods
    assert len(periods) == 4
    latest_annual = max(
        (p for p in periods if p.period_type == "ANNUAL"), key=lambda p: p.fiscal_year
    )
    assert latest_annual.fiscal_year == 2025
    assert latest_annual.revenue == pytest.approx(416e9)
    assert latest_annual.currency == "USD"
    # 각 period 의 source_revision 이 evidence 로 pin 돼야 계약이 통과한다.
    pinned = {fundamentals.revision, *fundamentals.member_revisions}
    assert all(p.source_revision in pinned for p in periods)
    # G4: 가격 = 완료 일봉의 마지막 종가(16:30 ET 기준 07-30 = $210.00 — 시세 213.55 가 아님),
    # PER = 그것 ÷ 연간 EPS 7.46, BPS = 최신 재무상태표 자기자본 73e9 ÷ SEC 주식수 15e9.
    valuation = analysis.valuation
    assert valuation is not None
    assert valuation.price == pytest.approx(210.0)
    assert valuation.eps == pytest.approx(7.46)
    assert valuation.per == pytest.approx(210.0 / 7.46, rel=1e-3)
    assert valuation.bps == pytest.approx(73e9 / 15e9)
    assert valuation.pbr == pytest.approx(210.0 / (73e9 / 15e9), rel=1e-3)
    assert valuation.shares_outstanding == pytest.approx(15e9)
    assert valuation.shares_basis == "SEC_DILUTED_WAVG"
    assert valuation.bps_source == "self" and valuation.pbr_source == "self"


def test_us_producer_fundamentals_unsupported_when_cik_absent(tmp_path) -> None:
    def fetch(url: str):
        if url.endswith("company_tickers.json"):
            return {"0": {"cik_str": 111, "ticker": "OTHER", "title": "Other"}}
        raise AssertionError("companyfacts must not be fetched for an unmapped ticker")

    client = SecEdgarClient(
        cik_map_path=tmp_path / "us_cik_map.json", fetch_fn=fetch, now=_NOW,
    )
    analysis = _produce(tmp_path, _FakeUsQuoteClient(), sec_client=client)

    fundamentals = _section(analysis, "fundamentals")
    assert fundamentals.health is EvidenceHealth.UNSUPPORTED
    assert "CIK" in (fundamentals.blank_reason or "")
    assert analysis.financial_periods == () and analysis.valuation is None


def test_us_producer_rejects_a_non_us_request(tmp_path) -> None:
    request = CompanyAnalysisRequest(
        symbol="005930", market="KR", fallback_name="삼성전자",
        pit_cutoff=_NOW.isoformat(), generator_revision="test.v1",
    )
    with pytest.raises(ValueError, match="US only"):
        produce_us_company_analysis(
            request,
            company_store=CompanyAnalysisStore(tmp_path),
            chart_store=ChartSeriesStore(tmp_path),
            quote_client=_FakeUsQuoteClient(),
            now=_NOW,
        )


# ── SU-2: Finnhub 무료 티어(뉴스·사업·컨센서스 + SEC 부재 시 재무/PBR 폴백) ──────────────────

_NEWS_TS = int(datetime(2026, 7, 29, 12, 0, tzinfo=UTC).timestamp())  # PIT(7/30) 이전
_FUTURE_TS = int(datetime(2026, 7, 31, 12, 0, tzinfo=UTC).timestamp())  # PIT 이후 → 버려야 함


class _FakeFinnhubClient:
    """finnhub_client 스텁 — producer가 소비하는 무료 축을 고정한다."""

    def __init__(self, *, financials="default", profile="default",
                 news="default", recommendations="default", earnings="default") -> None:
        self._financials = (
            UsBasicFinancials(
                symbol="AAPL", pe_ttm=35.0, pe_annual=28.0, pb_annual=12.5,
                eps_ttm=5.0, eps_annual=4.8, market_cap_musd=1000.0,
                week52_high=100.0, week52_low=50.0,
                annual=(UsAnnualFinancial(
                    fiscal_year=2025, period_end="2025-12-31",
                    eps=4.8, roa=0.15, gross_margin=0.40),),
            ) if financials == "default" else financials
        )
        self._profile = (
            UsCompanyProfile(
                symbol="AAPL", name="Apple Inc", exchange="NASDAQ",
                industry="Technology", market_cap_musd=1000.0,
                weburl="https://www.apple.com/", ipo="1980-12-12",
                country="US", currency="USD", share_outstanding=14687.36,
            ) if profile == "default" else profile
        )
        self._news = (
            [UsNewsItem(headline="Apple beats", source="Reuters", ts_epoch=_NEWS_TS,
                        url="https://x/1", summary="s"),
             UsNewsItem(headline="Future leak", source="X", ts_epoch=_FUTURE_TS,
                        url="https://x/2", summary="")] if news == "default" else news
        )
        self._recommendations = (
            [UsRecommendation(period="2026-07-01", strong_buy=13, buy=24,
                              hold=14, sell=3, strong_sell=0),
             UsRecommendation(period="2026-06-01", strong_buy=14, buy=23,
                              hold=15, sell=2, strong_sell=0)]
            if recommendations == "default" else recommendations
        )
        self._earnings = (
            [{
                "date": "2026-08-06", "symbol": "AAPL", "hour": "amc",
                "eps_estimate": 1.42, "revenue_estimate": 89_000_000_000,
            }, {
                "date": "2026-08-05", "symbol": "MSFT", "hour": "amc",
                "eps_estimate": 3.1, "revenue_estimate": None,
            }]
            if earnings == "default" else earnings
        )

    def fetch_basic_financials(self, symbol):
        return self._financials

    def fetch_company_profile(self, symbol):
        return self._profile

    def fetch_company_news(self, symbol, *, from_date, to_date, limit=20):
        return self._news

    def fetch_recommendation_trends(self, symbol):
        return self._recommendations

    def fetch_earnings_calendar(
        self, *, from_date, to_date, symbol=None, limit=40, raise_on_error=False,
    ):
        assert from_date == "2026-07-30" and to_date == "2026-11-27"
        assert symbol == "AAPL"
        assert raise_on_error is True
        return self._earnings[:limit]


def test_us_producer_does_not_backdate_current_earnings_calendar(tmp_path) -> None:
    historical = CompanyAnalysisRequest(
        symbol="AAPL", market="US", fallback_name="AAPL",
        pit_cutoff=(_NOW - timedelta(days=30)).isoformat(),
        generator_revision="test.historical.v1",
    )

    analysis = produce_us_company_analysis(
        historical,
        company_store=CompanyAnalysisStore(tmp_path),
        chart_store=ChartSeriesStore(tmp_path),
        quote_client=_FakeUsQuoteClient(),
        finnhub_client=_FakeFinnhubClient(),
        now=_NOW,
        intraday_target_bars=240,
    )

    assert analysis.upcoming_earnings is None
    evidence = _section(analysis, "earnings_event")
    assert evidence.health is EvidenceHealth.UNSUPPORTED
    assert "historical/future PIT" in (evidence.blank_reason or "")


class _FailingEarningsFinnhubClient(_FakeFinnhubClient):
    def fetch_earnings_calendar(self, **kwargs):
        raise RuntimeError("calendar transport failed")


def test_us_producer_distinguishes_earnings_failure_empty_and_missing_key(tmp_path) -> None:
    broken = _produce(
        tmp_path / "broken", _FakeUsQuoteClient(),
        finnhub_client=_FailingEarningsFinnhubClient(),
    )
    empty = _produce(
        tmp_path / "empty", _FakeUsQuoteClient(),
        finnhub_client=_FakeFinnhubClient(earnings=[]),
    )
    no_key = _produce(tmp_path / "no-key", _FakeUsQuoteClient())

    assert _section(broken, "earnings_event").health is EvidenceHealth.BROKEN
    assert _section(empty, "earnings_event").health is EvidenceHealth.UNSUPPORTED
    no_key_evidence = _section(no_key, "earnings_event")
    assert no_key_evidence.health is EvidenceHealth.UNSUPPORTED
    assert "키가 미주입" in (no_key_evidence.blank_reason or "")
    assert "earnings_event" in no_key.missing_capabilities


def test_us_producer_skips_a_same_day_bmo_that_already_ended(tmp_path) -> None:
    earnings = [
        {"date": "2026-07-30", "symbol": "AAPL", "hour": "bmo",
         "eps_estimate": 9.99, "revenue_estimate": None},
        {"date": "2026-08-06", "symbol": "AAPL", "hour": "amc",
         "eps_estimate": 1.42, "revenue_estimate": 89_000_000_000},
    ]

    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(),
        finnhub_client=_FakeFinnhubClient(earnings=earnings),
    )

    assert analysis.upcoming_earnings is not None
    assert analysis.upcoming_earnings.event_date == "2026-08-06"


def test_us_producer_keeps_sec_priority_and_no_finnhub_pbr(tmp_path) -> None:
    """SEC 가 재무를 덮으면 밸류·PBR 전부 SEC 정본(Finnhub 12.5 를 보태지 않는다)."""
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(),
        sec_client=_sec_client(tmp_path), finnhub_client=_FakeFinnhubClient(),
    )
    assert _section(analysis, "fundamentals").source == "sec_edgar_companyfacts"
    valuation = analysis.valuation
    assert valuation is not None
    assert valuation.eps == pytest.approx(7.46)               # SEC EPS
    assert valuation.per == pytest.approx(210.0 / 7.46, rel=1e-3)
    # PBR 은 기준(SEC 자기자본 ÷ 주식수)이고 Finnhub 연간 PBR(12.5)이 아니다 — provenance 통일.
    assert valuation.pbr == pytest.approx(210.0 / (73e9 / 15e9), rel=1e-3)
    assert valuation.pbr_source == "self" and valuation.pbr != pytest.approx(12.5)


def test_us_producer_falls_back_to_finnhub_fundamentals_and_pbr_when_cik_absent(tmp_path) -> None:
    """SEC 가 이 종목을 못 덮으면(CIK 부재) Finnhub 스냅샷이 재무를 채우고 그때만 PBR 을 보탠다."""
    def fetch(url: str):
        if url.endswith("company_tickers.json"):
            return {"0": {"cik_str": 111, "ticker": "OTHER", "title": "Other"}}
        raise AssertionError("companyfacts must not be fetched for an unmapped ticker")

    sec = SecEdgarClient(cik_map_path=tmp_path / "us_cik_map.json", fetch_fn=fetch, now=_NOW)
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), sec_client=sec, finnhub_client=_FakeFinnhubClient(),
    )
    fundamentals = _section(analysis, "fundamentals")
    assert fundamentals.health is EvidenceHealth.LIVE
    assert fundamentals.source == "finnhub_basic_financials"
    # 통화 중립 비율만(절대 금액 없음 → 재무 탭 원화 포맷 무해).
    period = analysis.financial_periods[0]
    assert period.currency == "USD" and period.eps == pytest.approx(4.8)
    assert period.roa_pct == pytest.approx(15.0) and period.revenue is None
    # 밸류: PER = 완료 종가/eps(Finnhub 연간) · PBR = Finnhub 연간 pb(재무상태표 없는 폴백에서만).
    valuation = analysis.valuation
    assert valuation is not None
    assert valuation.per == pytest.approx(210.0 / 4.8, rel=1e-3)
    assert valuation.pbr == pytest.approx(12.5) and valuation.bps is None
    assert valuation.pbr_source == "finnhub" and valuation.bps_source is None


class _FakeFinraClient:
    def fetch_short_interest(self, symbol: str):
        assert symbol == "AAPL"
        return (
            FinraShortInterestRow(
                settlement_date="2026-07-15", symbol=symbol,
                current_short_qty=120_000_000, previous_short_qty=118_000_000,
                change_pct=1.6949,
            ),
            FinraShortInterestRow(
                settlement_date="2026-07-30", symbol=symbol,
                current_short_qty=121_500_000, previous_short_qty=120_000_000,
                change_pct=1.25,
            ),
        )

    def fetch_regsho(self, symbol: str, trading_date: str):
        assert symbol == "AAPL" and trading_date == "2026-07-30"
        return (FinraRegShoRow(
            trade_date=trading_date, symbol=symbol,
            short_volume=14_123_367, short_exempt_volume=81_740,
            total_volume=29_842_368, market="B,Q,N",
        ),)


class _FakeForm4Client:
    def fetch_transactions(
        self, cik: int, *, cutoff_date: str, pit_cutoff: str | None = None,
        max_filings: int = 20,
    ):
        assert cik == _AAPL_CIK and cutoff_date == "2026-07-30" and max_filings > 0
        assert pit_cutoff == _request().pit_cutoff
        return (InsiderTrade(
            filed_date="2026-07-30", receipt_no="0000320193-26-000010",
            reporter="DOE JOHN", officer_role="Chief Executive Officer",
            shares_after=5_000, shares_change=-1_000,
            transaction_date="2026-07-29", transaction_code="S",
            transaction_price=237.50, security_title="Common Stock",
            ownership_nature="DIRECT", derivative=False,
        ),)


class _FakeSchedule13Client:
    def fetch_major_holders(self, cik: int, *, pit_cutoff: str, max_filings: int = 40):
        assert cik == _AAPL_CIK and pit_cutoff == _request().pit_cutoff and max_filings > 0
        return (MajorHolderChange(
            filed_date="2026-04-29", receipt_no="0002100119-26-000139",
            reporter="Vanguard Capital Management", report_type="SCHEDULE 13G",
            shares=1_099_168_953, holding_pct=7.48, event_date="2026-03-31",
            issuer_cik=_AAPL_CIK, cusip="037833100", security_title="Common Stock",
        ),)


class _Fake13FClient:
    def fetch(self, cusip: str, *, pit_cutoff: str | None = None):
        assert cusip == "037833100"
        assert pit_cutoff == _request().pit_cutoff
        return InstitutionalOwnershipSnapshot(
            report_period="2026-03-31", published_through=_request().pit_cutoff,
            cusip=cusip, source_revision="sec13f_aapl_fixture", manager_count=1,
            reported_shares=1_099_168_953, reported_value_usd=200e9,
            top_managers=(InstitutionalManagerHolding(
                manager_cik=2100119, manager_name="Vanguard Capital Management",
                reported_shares=1_099_168_953, reported_value_usd=200e9,
            ),),
        )


class _FakeSecFilingClient:
    def fetch_business_facts(self, cik: int, *, pit_cutoff: str):
        assert cik == _AAPL_CIK and pit_cutoff == _request().pit_cutoff
        return (AnalysisFact(
            text="SEC 10-K Item 1 원문 발췌 1: The Company designs consumer products.",
            source_revision="sec_business_member_1",
            accession_number="0000320193-25-000079", form_type="10-K",
            filed_at="2025-10-31T10:01:26+00:00",
            source_url="https://www.sec.gov/Archives/aapl-20250927.htm",
        ),)

    def fetch_disclosures(self, cik: int, *, pit_cutoff: str, limit: int = 20, **kwargs):
        assert {"sector", "industry", "market_cap_usd"} <= set(kwargs)
        assert cik == _AAPL_CIK and pit_cutoff == _request().pit_cutoff and limit > 0
        return (DisclosureFact(
            receipt_no="0000320193-26-000018",
            title="8-K · 2.02 영업실적 및 재무상태",
            filed_at="2026-07-30T20:30:28+00:00", risk_level="INFO",
            source_revision="sec:filing:0000320193-26-000018",
            form_type="8-K", filing_items=("2.02",),
            source_url="https://www.sec.gov/Archives/aapl-20260730.htm",
        ),)


def test_us_producer_uses_sec_business_and_disclosures_as_primary_sources(tmp_path) -> None:
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        sec_filing_client=_FakeSecFilingClient(), finnhub_client=_FakeFinnhubClient(),
    )

    assert analysis.business_facts[0].form_type == "10-K"
    assert analysis.disclosures[0].form_type == "8-K"
    assert _section(analysis, "business").source == "sec_10k_item1"
    assert _section(analysis, "disclosures").source == "sec_submissions+filing_documents"
    assert _section(analysis, "business").health is EvidenceHealth.LIVE
    assert _section(analysis, "disclosures").health is EvidenceHealth.LIVE


class _LaggingFinraClient(_FakeFinraClient):
    def __init__(self) -> None:
        self.regsho_dates: list[str] = []

    def fetch_regsho(self, symbol: str, trading_date: str):
        assert symbol == "AAPL"
        self.regsho_dates.append(trading_date)
        if trading_date == "2026-07-30":
            raise HTTPError(
                f"https://cdn.finra.org/{trading_date}", 403,
                "not published", hdrs=None, fp=None,
            )
        return (FinraRegShoRow(
            trade_date=trading_date, symbol=symbol,
            short_volume=100, short_exempt_volume=0,
            total_volume=500, market="B,Q,N",
        ),)


def test_us_producer_wires_finra_short_axes_and_sec_form4_without_inventing_13f(
    tmp_path,
) -> None:
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        finra_client=_FakeFinraClient(), form4_client=_FakeForm4Client(),
        schedule13_client=_FakeSchedule13Client(),
        sec13f_client=_Fake13FClient(),
    )

    short = analysis.short_interest
    assert short is not None
    assert short.data_date == "2026-07-30"
    assert short.balance_qty == 121_500_000
    assert short.short_ratio_pct == pytest.approx(121_500_000 / 15_000_000_000 * 100)
    assert short.rel_change_pct == pytest.approx(1.25)
    assert short.ratio_denominator_qty == 15_000_000_000
    assert short.ratio_denominator_basis == "SEC_DILUTED_WAVG"
    assert short.change_basis == "PREVIOUS_SEMIMONTHLY_SETTLEMENT"
    assert _section(analysis, "short").source == "finra_consolidated_short_interest+sec_shares"

    flow = analysis.short_flow
    assert flow is not None and flow.loan_rows == ()
    assert flow.sources == ("finra_regsho_consolidated_nms",)
    assert flow.sale_rows[0].short_qty == 14_123_367
    assert flow.sale_rows[0].volume == 29_842_368
    assert flow.sale_rows[0].short_volume_ratio_pct == pytest.approx(
        14_123_367 / 29_842_368 * 100
    )

    governance = analysis.governance
    assert governance is not None and len(governance.insider_trades) == 1
    assert governance.insider_trades[0].transaction_code == "S"
    assert governance.major_holders[0].cusip == "037833100"
    assert governance.repurchase_periods[0].amount == 90e9
    assert governance.repurchase_periods[0].currency == "USD"
    assert governance.dilution_proxies[0].incremental_dilutive_shares == pytest.approx(0.1e9)
    assert governance.sources == (
        "sec_form4", "sec_schedule13", "sec_companyfacts_capital",
    )
    assert analysis.institutional_ownership is not None
    assert analysis.institutional_ownership.reported_shares == 1_099_168_953
    assert _section(analysis, "institutional_ownership").source == "sec_form13f_bulk"

    # 13F 분기 보유를 KR식 일별 순매수로 가장하지 않는다.
    assert analysis.supply_snapshot is None and analysis.investor_flow is None
    assert "13F" in (_section(analysis, "ownership").blank_reason or "")
    assert "13F" in (_section(analysis, "investor_flow").blank_reason or "")


class _NoHoldersSchedule13Client:
    """A company no structured 13D/G names as subject in the window (KO, XOM, ARM in the 10-04 audit)."""

    def __init__(self, holders=()) -> None:
        self.holders = holders

    def fetch_major_holders(self, cik: int, *, pit_cutoff: str, max_filings: int = 40):
        return self.holders


def _ftd_index(tmp_path, rows: str):
    import zipfile

    from stockbot.markets.us.sources.sec_ftd import SecFtdCacheClient, build_sec_ftd_index

    source = tmp_path / "cnsfails202607a.zip"
    with zipfile.ZipFile(source, "w") as archive:  # the official pipe-delimited member
        archive.writestr(
            "cnsfails202607a.txt", "SETTLEMENT DATE|CUSIP|SYMBOL|QUANTITY (FAILS)|DESCRIPTION|PRICE\n" + rows,
        )
    build_sec_ftd_index((source,), tmp_path / "sec_ftd", downloaded_at="2026-07-20T00:00:00+00:00")
    return SecFtdCacheClient(tmp_path / "sec_ftd")


def test_13f_links_through_the_ftd_ticker_cusip_when_no_13dg_names_the_company(tmp_path) -> None:
    ftd = _ftd_index(tmp_path, (
        "20260601|037999999|AAPL|10|APPLE INC OLD CLASS|190.00\n"  # an earlier CUSIP of the ticker
        "20260701|037833100|AAPL|1200|APPLE INC|210.50\n"
    ))
    analysis = _produce(
        tmp_path / "store", _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        schedule13_client=_NoHoldersSchedule13Client(), sec13f_client=_Fake13FClient(),
        sec_ftd_client=ftd,
    )
    assert analysis.institutional_ownership is not None
    section = _section(analysis, "institutional_ownership")
    assert section.source == "sec_form13f_bulk"
    assert any(member.startswith("sec_ftd:ftd_") for member in section.member_revisions)
    assert "SEC FTD 티커 표기(2026-07-01" in (section.blank_reason or "")
    assert "037999999" in (section.blank_reason or "")  # the superseded CUSIP is named, not used


def test_13f_refuses_two_issuer_cusips_without_a_ticker_cusip(tmp_path) -> None:
    def holder(receipt, cusip, title):
        return MajorHolderChange(
            filed_date="2026-04-29", receipt_no=receipt, reporter="Holder", report_type="SCHEDULE 13G",
            shares=1.0, holding_pct=6.0, issuer_cik=_AAPL_CIK, cusip=cusip, security_title=title,
        )

    ftd = _ftd_index(tmp_path, "20260701|594918104|MSFT|5|MICROSOFT|400.00\n")  # no AAPL row
    analysis = _produce(
        tmp_path / "store", _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        schedule13_client=_NoHoldersSchedule13Client((
            holder("0001", "037833100", "Class A"), holder("0002", "037833209", "Class B"),
        )),
        sec13f_client=_Fake13FClient(), sec_ftd_client=ftd,
    )
    assert analysis.institutional_ownership is None
    section = _section(analysis, "institutional_ownership")
    assert section.health is EvidenceHealth.UNSUPPORTED
    assert "SEC FTD 최근 1년에 이 티커 행 없음" in section.blank_reason
    assert "CUSIP 2개" in section.blank_reason


def test_us_producer_uses_latest_available_regsho_file_when_publication_lags(tmp_path) -> None:
    finra = _LaggingFinraClient()

    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        finra_client=finra,
    )

    assert finra.regsho_dates[:2] == ["2026-07-30", "2026-07-29"]
    assert analysis.short_flow is not None
    assert analysis.short_flow.sale_rows[0].date == "2026-07-29"


class _DeniedFinraClient(_FakeFinraClient):
    def fetch_regsho(self, symbol: str, trading_date: str):
        raise HTTPError(
            f"https://cdn.finra.org/{trading_date}", 403,
            "forbidden", hdrs=None, fp=None,
        )


def test_us_producer_does_not_hide_persistent_finra_access_denial(tmp_path) -> None:
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(), sec_client=_sec_client(tmp_path),
        finra_client=_DeniedFinraClient(),
    )

    assert _section(analysis, "short_flow").health is EvidenceHealth.BROKEN
    assert analysis.short_flow is None


def test_us_producer_finnhub_axes_fail_soft_when_fetch_returns_empty(tmp_path) -> None:
    """Finnhub 축별 조회 실패(None/[]) = 사유 있는 UNSUPPORTED — 분석 자체는 통과."""
    client = _FakeFinnhubClient(profile=None, news=[], recommendations=[])
    analysis = _produce(
        tmp_path, _FakeUsQuoteClient(),
        sec_client=_sec_client(tmp_path), finnhub_client=client,
    )
    assert _section(analysis, "business").health is EvidenceHealth.UNSUPPORTED
    assert analysis.business_facts == ()
    assert _section(analysis, "consensus").health is EvidenceHealth.UNSUPPORTED
    assert analysis.consensus is None
    # 뉴스는 빈 결과도 LIVE(조회했으나 없음)이되 사유를 남긴다 — "미배선"과 구분.
    news_ev = _section(analysis, "news")
    assert news_ev.health is EvidenceHealth.LIVE and analysis.news == ()
    assert "없음" in (news_ev.blank_reason or "")
