"""SC-3 ``scripts/run_core_screen_deep.py`` — 1층 판독 → DART 수집 → 2층 스냅샷 → 트리거 관통.

잠그는 계약:
  · 1층 스냅샷이 없으면 **만들지 않고 사유와 함께 exit 1**(빈 2층을 만들지 않는다).
  · 대상 = 1층 상위 N 와 **현 포폴 목표 심볼**(목표는 항상 다시 본다).
  · DART corp 매핑이 비면 **부분 산출 없이 중단**(일부 종목만 정본화된 순위는 오해를 만든다).
  · 콜 예산 소진은 ``partial=True`` + 사유로 남고 수집된 만큼은 저장된다(다음 실행이 이어받는다).
  · 트리거는 durable ``ANALYZE_SYMBOL`` job 을 만들고 그 영수증이 스냅샷에 실린다.
  · forward 리포트는 같은 실행에서 재생돼 2층 컬럼이 갱신된다.
"""
from __future__ import annotations

import io
import json
import zipfile

import pytest
from scripts.run_core_screen_deep import main

from stockbot.analysis.analyze_symbol_jobs import AnalyzeSymbolJobStore
from stockbot.markets.kr.sources.dart_deep_financials import (
    ACCOUNT_ASSETS,
    ACCOUNT_EQUITY,
    ACCOUNT_EQUITY_CONTROLLING,
    ACCOUNT_GROSS_PROFIT,
    ACCOUNT_NET_INCOME,
    ACCOUNT_NET_INCOME_CONTROLLING,
    ACCOUNT_OPERATING_CASH_FLOW,
    ACCOUNT_REVENUE,
)
from stockbot.shared.contracts.core_screen import save_core_screen_snapshot
from stockbot.shared.contracts.core_screen_deep import (
    TRIGGER_CREATED,
    load_core_screen_deep,
)
from stockbot.shared.utils.env_loader import Settings
from stockbot.strategies.ranking.core_screen import (
    CoreScreenParams,
    ScreenInput,
    build_core_screen,
)

_COUNT = 40
_SYMBOLS = [f"{i:06d}" for i in range(_COUNT)]


def _write_layer1(observe_dir, *, trading_date="2026-08-03"):
    inputs = [
        ScreenInput(
            symbol=symbol, name=f"종목{index}", board="KOSPI", sector="유통", sector_code="1011",
            market_cap_100m=1_000,
            earnings_yield=0.01 * (_COUNT - index), sales_yield=0.10 * (_COUNT - index),
            book_to_price=0.05 * (_COUNT - index), roe_pct=1.0 * (_COUNT - index),
            operating_yield=0.01 * (_COUNT - index), momentum_12_7=0.01 * (_COUNT - index),
            median_turnover_krw=5e8, close=10_000.0, close_date="20260803",
            fiscal_period_end="20260331", months_accumulated=3,
        )
        for index, symbol in enumerate(_SYMBOLS)
    ]
    snapshot = build_core_screen(
        inputs, market="KR", trading_date=trading_date,
        generated_at_utc="2026-08-04T05:00:00+00:00", price_asof="20260803",
        momentum_window=("20250721", "20251223"),
        value_asof="20260803", sector_asof="20260803",
        params=CoreScreenParams(top_n=10),
    )
    save_core_screen_snapshot(snapshot, observe_dir=observe_dir)
    return snapshot


def _corp_zip(symbols) -> bytes:
    entries = "".join(
        f"<list><corp_code>{int(s):08d}</corp_code><corp_name>회사{s}</corp_name>"
        f"<stock_code>{s}</stock_code></list>"
        for s in symbols
    )
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as zf:
        zf.writestr("CORPCODE.xml", f"<result>{entries}</result>")
    return buffer.getvalue()


def _row(sj_div, account_id, *, receipt, report_code, year, corp, **amounts):
    def text(value):
        return None if value is None else f"{value:.0f}"

    return {
        "rcept_no": receipt, "reprt_code": report_code, "bsns_year": str(year),
        "corp_code": corp, "currency": "KRW", "sj_div": sj_div, "sj_nm": sj_div,
        "account_id": account_id, "account_nm": account_id, "account_detail": "-",
        "thstrm_nm": "제 1 기 1분기말",
        "thstrm_amount": text(amounts.get("current")),
        "thstrm_add_amount": text(amounts.get("current_add")),
        "frmtrm_nm": "전기", "frmtrm_amount": text(amounts.get("prior")),
        "frmtrm_q_nm": "전년동기", "frmtrm_q_amount": text(amounts.get("prior_quarter")),
        "frmtrm_add_amount": text(amounts.get("prior_add")),
        "ord": "1",
    }


def _financials(corp: str, scale: float, params: dict[str, str]) -> dict:
    """요청 (연도, 보고서코드)에 맞는 합성 재무. 분기(2026 1Q)와 연간(FY2025)만 존재한다."""
    year, code = params["bsns_year"], params["reprt_code"]
    if (year, code) == ("2026", "11013"):
        common = {"receipt": "20260515000001", "report_code": "11013", "year": 2026, "corp": corp}
        rows = [
            _row("IS", ACCOUNT_REVENUE, current_add=300 * scale, prior_add=200 * scale, **common),
            _row("IS", ACCOUNT_GROSS_PROFIT, current_add=120 * scale, prior_add=80 * scale, **common),
            _row("IS", ACCOUNT_NET_INCOME, current_add=60 * scale, prior_add=40 * scale, **common),
            _row("CIS", ACCOUNT_NET_INCOME_CONTROLLING, current_add=50 * scale,
                 prior_add=30 * scale, **common),
            _row("CF", ACCOUNT_OPERATING_CASH_FLOW, current=70 * scale,
                 prior_quarter=45 * scale, **common),
            _row("BS", ACCOUNT_ASSETS, current=4_000 * scale, prior=3_800 * scale, **common),
            _row("BS", ACCOUNT_EQUITY, current=2_000 * scale, **common),
            _row("BS", ACCOUNT_EQUITY_CONTROLLING, current=1_900 * scale, **common),
        ]
        return {"status": "000", "list": rows}
    if (year, code) == ("2025", "11011"):
        common = {"receipt": "20260320000001", "report_code": "11011", "year": 2025, "corp": corp}
        rows = [
            _row("IS", ACCOUNT_REVENUE, current=1_000 * scale, prior=900 * scale, **common),
            _row("IS", ACCOUNT_GROSS_PROFIT, current=400 * scale, prior=350 * scale, **common),
            _row("IS", ACCOUNT_NET_INCOME, current=200 * scale, prior=180 * scale, **common),
            _row("CIS", ACCOUNT_NET_INCOME_CONTROLLING, current=160 * scale,
                 prior=140 * scale, **common),
            _row("CF", ACCOUNT_OPERATING_CASH_FLOW, current=250 * scale, **common),
            _row("BS", ACCOUNT_ASSETS, current=3_900 * scale, prior=3_500 * scale, **common),
            _row("BS", ACCOUNT_EQUITY, current=1_800 * scale, **common),
            _row("BS", ACCOUNT_EQUITY_CONTROLLING, current=1_700 * scale, **common),
        ]
        return {"status": "000", "list": rows}
    return {"status": "013", "message": "조회된 데이타가 없습니다."}


class _FakeResponse:
    def __init__(self, *, content: bytes = b"", payload: dict | None = None) -> None:
        self.content = content
        self._payload = payload

    def raise_for_status(self) -> None:
        return None

    def json(self) -> dict:
        assert self._payload is not None
        return self._payload


class _FakeHttp:
    """OpenDART 두 엔드포인트만 흉내낸다(corpCode.xml · fnlttSinglAcntAll.json)."""

    def __init__(self, symbols) -> None:
        self._corp_to_symbol = {f"{int(s):08d}": s for s in symbols}
        self.zip_bytes = _corp_zip(symbols)
        self.calls: list[str] = []

    def __enter__(self):
        return self

    def __exit__(self, *_exc):
        return False

    def get(self, url: str, params: dict[str, str]):
        self.calls.append(url)
        if url.endswith("corpCode.xml"):
            return _FakeResponse(content=self.zip_bytes)
        corp = params["corp_code"]
        symbol = self._corp_to_symbol[corp]
        # 상위일수록 큰 실적을 줘 2층 순위가 결정적이 되게 한다.
        scale = float(_COUNT - _SYMBOLS.index(symbol))
        return _FakeResponse(payload=_financials(corp, scale, params))


@pytest.fixture()
def wired(tmp_path, monkeypatch):
    settings = Settings({"DART_API_KEY": "secret"}, "test")
    monkeypatch.setattr("scripts.run_core_screen_deep.load_env", lambda _path: settings)
    monkeypatch.setattr(
        "scripts.run_core_screen_deep.TraderEnvGuard.check", lambda _settings: None
    )
    http = _FakeHttp(_SYMBOLS)
    monkeypatch.setattr(
        "scripts.run_core_screen_deep.httpx.Client", lambda **_kwargs: http
    )
    return http


def _argv(tmp_path, *extra: str) -> list[str]:
    return [
        "--env-file", "ignored",
        "--state-dir", str(tmp_path / "state"),
        "--observe-dir", str(tmp_path / "observe"),
        "--learning-dir", str(tmp_path / "learning"),
        "--ledger-dir", str(tmp_path / "ledger"),
        "--print-top", "0",
        *extra,
    ]


def test_missing_layer1_snapshot_exits_without_creating_an_empty_deep_file(tmp_path, wired):
    code = main(_argv(tmp_path, "--top-n", "5"))

    assert code == 1
    assert not (tmp_path / "observe" / "core_screen_deep").exists()


def test_deep_snapshot_is_written_with_provenance_and_layer1_identity(tmp_path, wired):
    layer1 = _write_layer1(tmp_path / "observe")

    assert main(_argv(tmp_path, "--top-n", "12", "--no-trigger", "--skip-forward")) == 0

    read = load_core_screen_deep(tmp_path / "observe", market="KR")
    assert read.present
    snapshot = read.snapshot
    assert snapshot.trading_date == layer1.trading_date
    assert len(snapshot.requested_symbols) == 12
    assert snapshot.ranked_count == 12
    assert snapshot.design_weight_covered == pytest.approx(1.0)
    first = snapshot.rows[0]
    assert first.provenance.ttm_method.startswith("YTD(2026 11013, 3M)")
    assert first.provenance.annual_fiscal_year == 2025
    assert first.layer1_rank is not None and first.layer1_score is not None
    # TTM = 당기 누적 + 직전 연간 - 전년 동기 누적(스케일 배수는 종목마다 다르다).
    scale = float(_COUNT - _SYMBOLS.index(first.symbol))
    assert first.fundamentals["ttm_revenue"] == pytest.approx((300 + 1_000 - 200) * scale)
    assert snapshot.budget_calls_used > 0


def test_portfolio_targets_are_always_included_in_the_deep_set(tmp_path, wired):
    import stockbot.shared.contracts.portfolio_ledger as pl

    layer1 = _write_layer1(tmp_path / "observe")
    outsider = layer1.rows[-1].symbol   # 1층 최하위 = 상위 N 밖
    target_set = pl.PortfolioTargetSet(
        revision=1, asof_utc="2026-08-04T00:00:00+00:00", mode="counterfactual",
        targets=(
            pl.PortfolioTarget(
                symbol=outsider, sleeve="CORE", target_weight_frac=0.05,
                admission=pl.PortfolioAdmission(
                    source="COMPANY_ANALYSIS", asof_utc="2026-08-01T00:00:00+00:00",
                    analysis_revision="rev-1",
                ),
                added_date="2026-08-01", reason_codes=("core_accumulation",),
            ),
        ),
    )
    pl.save_target_set(target_set, ledger_dir=tmp_path / "ledger")

    assert main(_argv(tmp_path, "--top-n", "5", "--no-trigger", "--skip-forward")) == 0

    snapshot = load_core_screen_deep(tmp_path / "observe", market="KR").snapshot
    assert outsider in snapshot.requested_symbols
    assert snapshot.row_for(outsider) is not None


def test_call_budget_exhaustion_saves_a_partial_snapshot_with_a_reason(tmp_path, wired):
    _write_layer1(tmp_path / "observe")

    assert main(
        _argv(tmp_path, "--top-n", "12", "--call-cap", "3", "--no-trigger", "--skip-forward")
    ) == 0

    snapshot = load_core_screen_deep(tmp_path / "observe", market="KR").snapshot
    assert snapshot.partial is True
    assert "이어받" in snapshot.partial_reason
    assert snapshot.ranked_count < 12
    # 수집하지 못한 종목은 사라지지 않고 실패로 세어진다(커버리지 과대표시 금지).
    assert len(snapshot.requested_symbols) == 12


def test_empty_corp_map_refuses_to_produce_a_partial_ranking(tmp_path, monkeypatch):
    settings = Settings({"DART_API_KEY": "secret"}, "test")
    monkeypatch.setattr("scripts.run_core_screen_deep.load_env", lambda _path: settings)
    monkeypatch.setattr(
        "scripts.run_core_screen_deep.TraderEnvGuard.check", lambda _settings: None
    )
    http = _FakeHttp(_SYMBOLS)
    http.zip_bytes = b"not-a-zip"
    monkeypatch.setattr("scripts.run_core_screen_deep.httpx.Client", lambda **_kwargs: http)
    _write_layer1(tmp_path / "observe")

    assert main(_argv(tmp_path, "--top-n", "5", "--skip-forward")) == 1
    assert not (tmp_path / "observe" / "core_screen_deep").exists()


def test_analysis_triggers_are_created_and_recorded_in_the_snapshot(tmp_path, wired):
    _write_layer1(tmp_path / "observe")

    assert main(
        _argv(
            tmp_path, "--top-n", "12", "--trigger-top-n", "5", "--trigger-daily-cap", "3",
            "--skip-forward",
        )
    ) == 0

    snapshot = load_core_screen_deep(tmp_path / "observe", market="KR").snapshot
    created = [t for t in snapshot.triggers if t.state == TRIGGER_CREATED]
    assert len(created) == 3                      # 하루 상한이 예산 게이트다
    assert len(snapshot.triggers) == 5            # 나머지는 건너뛴 사유로 남는다
    jobs = AnalyzeSymbolJobStore(tmp_path / "state").load_all().jobs
    assert {job.symbol for job in jobs} == {t.symbol for t in created}
    assert all(job.actor == "core_screen_auto" for job in jobs)
    # 자동 트리거 대상 = **2층 상위**(1층 상위가 아니다).
    assert [t.symbol for t in snapshot.triggers[:3]] == [
        row.symbol for row in snapshot.rows[:3]
    ]


def test_rerun_does_not_duplicate_open_jobs(tmp_path, wired):
    _write_layer1(tmp_path / "observe")
    argv = _argv(tmp_path, "--top-n", "12", "--trigger-top-n", "3", "--skip-forward")

    assert main(argv) == 0
    first = len(AnalyzeSymbolJobStore(tmp_path / "state").load_all().jobs)
    assert main(argv) == 0
    second = len(AnalyzeSymbolJobStore(tmp_path / "state").load_all().jobs)

    assert first == 3 and second == 3
    snapshot = load_core_screen_deep(tmp_path / "observe", market="KR").snapshot
    assert all(t.state != TRIGGER_CREATED for t in snapshot.triggers)
    assert all("job_already_open" in t.reason for t in snapshot.triggers)


def test_forward_report_is_rebuilt_with_the_second_layer_column(tmp_path, wired, monkeypatch):
    from stockbot.shared.contracts.daily_bar import DailyBar

    layer1 = _write_layer1(tmp_path / "observe")
    calendar = [f"202608{day:02d}" for day in range(3, 25)]

    class _Cache:
        def __init__(self, *_args, **_kwargs) -> None:
            pass

        def load_cached_trading_days(self, **_kwargs):
            return calendar

        def history_fetch(self, start, end, ticker):
            move = 1.0 + 0.001 * _SYMBOLS.index(ticker)
            return tuple(
                DailyBar(date=d, open=100.0 * move, high=101.0 * move, low=99.0 * move,
                         close=100.0 * move, volume=1_000.0)
                for d in calendar
                if start <= d <= end
            )

    monkeypatch.setattr("scripts.run_core_screen_deep.MarketOhlcvCache", _Cache)

    assert main(_argv(tmp_path, "--top-n", "12", "--no-trigger")) == 0

    payload = json.loads(
        (tmp_path / "learning" / "core_screen_forward.json").read_text(encoding="utf-8")
    )
    evaluation = payload["evaluations"][0]
    assert evaluation["screen_date"] == layer1.trading_date
    assert evaluation["deep_cross_section_size"] == 12
    layers = {
        section["score_layer"]
        for horizon in evaluation["horizons"]
        for section in horizon["cross_sections"]
    }
    assert layers == {"L1", "L2"}
