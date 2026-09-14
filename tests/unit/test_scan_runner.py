"""scan_runner(장전 스캔 진입점) 테스트.

provider 주입형 run_scan_once는 네트워크 0으로 펀넬 + reject jsonl 영속을 검증.
라이브 provider(build_live_provider)는 월요일 배선이라 fail-loud 확인만.
"""
from __future__ import annotations

from pathlib import Path

import httpx
import pytest

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.app.scan.scan_runner import build_live_provider, run_scan_once
from stockbot.shared.contracts.scanner_models import BarData
from stockbot.shared.paths import candidates_dir, measurement_candidates_dir
from stockbot.shared.utils.atomic_json import read_json, read_jsonl
from stockbot.shared.utils.env_loader import Settings
from stockbot.strategies.signals.flow_signals.supply_flow import InvestorFlowDay

TDATE = "2026-06-01"
NOW_ISO = "2026-06-01T08:30:00+09:00"


def _bar(symbol: str, **over) -> BarData:
    d = {
        "symbol": symbol, "trading_date": TDATE,
        "open": 9900.0, "high": 10100.0, "low": 9800.0, "close": 10000.0,
        "volume": 1_000_000, "market_cap_krw": 200_000_000_000,
        "avg_volume_20": 125_000.0, "atr_14": 200.0, "rvol": 8.0,
        "prior_high": 10050.0, "prior_low": 9700.0, "vwap": 9990.0,
    }
    d.update(over)
    return BarData(**d)


class _FakeProvider:
    name = "fake"

    def __init__(self, bars: dict[str, BarData]) -> None:
        self._bars = bars

    def get_universe_bars(self, market: str, trading_date: str) -> dict[str, BarData]:
        return self._bars


def _isolated_settings(tmp_path: Path, **overrides: str) -> Settings:
    """data 4계층 루트를 tmp 에 고정한 Settings — 실 저장소 ``data/`` 접촉 0(테스트 격리 SSOT).

    ``Settings({}, "test")`` 처럼 루트를 비우면 ``trade.shared.paths`` 리졸버가 **상대** 기본값
    (``data/state``·``data/observe``·``data/learning``)을 CWD 기준으로 해석해 실 저장소 원장을
    가리킨다. 2026-08-17 실사고: ``execute_live_scan`` 의 직렬화 락
    (``scan_orchestration._serialized_live_scan`` → ``resolve_state_dir(settings)/.scan_execution.lock``)이
    실 ``data/state/.scan_execution.lock`` 으로 떨어져, 데스크 워커가 스폰한 **진짜 스캔**이 락을
    쥔 동안 전수 pytest 5건이 ``RuntimeError: another KR scan is already running`` 으로 실패했다
    (테스트가 실 저장소 상태에 결합된 것이지 코드 결함이 아니었다).

    라이브 스캔·측정 스캔·경로 소비 provider 를 태우는 테스트는 이 헬퍼로 Settings 를 만든다.
    개별 키가 더 필요하면 ``**overrides`` 로 얹는다(같은 키를 주면 그 값이 이긴다).
    """
    values: dict[str, str] = {
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        "DATA_LEARNING_DIR": str(tmp_path / "learning"),
    }
    values.update(overrides)
    return Settings(values, "test")


def test_measurement_scan_leak_guard_rejects_prod_candidates_dir(tmp_path: Path):
    # M-INTAKE 누수 방지(fail-closed): 측정 스캔이 트레이더-소비 candidates dir로 쓰는 것을 차단.
    from stockbot.app.scan.scan_runner import run_measurement_scan_once

    prov = _FakeProvider({"SMALL": _bar("SMALL", market_cap_krw=50_000_000_000)})
    with pytest.raises(ValueError, match="leak guard"):
        run_measurement_scan_once(
            prov, market="KR", trading_date=TDATE, now_iso=NOW_ISO,
            output_dir=tmp_path / "candidates", reject_dir=tmp_path / "rej",
        )


def test_measurement_scan_surfaces_small_cap_and_no_leak(tmp_path: Path):
    # WATCH_UNIVERSE(300억)로 500억 소형주가 펀넬에 영입(거래 하한 1000억이면 탈락) + 트레이더
    # candidates dir엔 안 씀(구조적 누수 0).
    from stockbot.app.scan.scan_runner import run_measurement_scan_once

    small = _bar("SMALL", market_cap_krw=50_000_000_000)   # 500억 (거래 하한엔 탈락할 시총)
    rep = run_measurement_scan_once(
        _FakeProvider({"SMALL": small}),
        market="KR", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "measure", reject_dir=tmp_path / "rej",
    )
    assert rep.filtered_count == 1                          # 측정 universe 통과
    assert not (tmp_path / "candidates").exists()           # 트레이더 candidates dir엔 미생성


def test_watch_universe_below_trade_floor_but_positive():
    # 측정 하한 < 거래 하한(절대 안 낮춤) ∧ 양수(생존 상장 경계).
    from stockbot.app.scan.scan_runner import WATCH_UNIVERSE
    from stockbot.markets.kr.sources.krx_universe import (
        KR_MIN_MARKET_CAP_KRW,
        KR_MIN_TURNOVER_KRW,
    )

    assert 0 < WATCH_UNIVERSE.min_market_cap < KR_MIN_MARKET_CAP_KRW
    assert 0 < WATCH_UNIVERSE.min_turnover < KR_MIN_TURNOVER_KRW


def test_build_live_provider_requires_kis_client_and_never_logs_into_krx():
    """DK-18 S8-a: 라이브 provider 의 전제는 **KIS quote client** 다(KRX 로그인 아님).

    구 계약은 KRX MDC 로그인 실패 예외였다. owner 결정(2026-09-03)으로 KRX 를 라이브 경로에서
    빼면서 전제가 뒤집혔다 — 자격증명 부재는 KisConfigError 로 fail-loud 하고, KRX 로그인 배선은
    모듈에 남아 있지 않다. S8 최종 purge 로 로그인 모듈 자체가 삭제됐으므로 monkeypatch 대상이
    없다(호출 0 의 전수 증명 = ``tests/unit/test_pykrx_containment.py``).
    """
    import stockbot.app.scan.live_providers as lp
    from stockbot.shared.kis.config import KisConfigError

    with pytest.raises(KisConfigError):
        build_live_provider(Settings({}, "test"))

    assert not hasattr(lp, "authenticate_krx")  # 모듈에 KRX 로그인 배선 자체가 없다


def test_execute_live_scan_nxt_fails_fast_before_provider_build(tmp_path: Path):
    """SCAN-2 slice A: 비-runnable NXT profile은 **어떤 라이브 provider 조립보다 먼저**
    ScanProfileUnavailable로 fail-fast한다(not_runnable_reason 표면화).

    빈 Settings면 build_live_provider가 KisConfigError를 낸다(위 테스트 — 구 계약은 KRX MDC
    로그인 예외였고 DK-18 S8 에서 그 경로가 삭제됐다). NXT가 이제 minute_bars를 요구(데이터는
    있음)하므로, runnable 체크가 provider 조립보다 앞서지 않으면 KIS 인프라 오류가 정직한
    'slice B 미배선' 사유를 가린다(Codex MAJOR-1). 따라서 여기선 자격증명 예외가 아니라
    ScanProfileUnavailable이 나야 한다.
    """
    from stockbot.app.scan.scan_runner import execute_live_scan
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import ScanProfileUnavailable

    settings = _isolated_settings(tmp_path)
    with pytest.raises(ScanProfileUnavailable) as exc:
        execute_live_scan(settings, profile=ScanProfile.NXT_AFTER)
    assert "slice B" in str(exc.value)


def test_run_scan_once_writes_candidate_and_reject_jsonl(tmp_path: Path):
    out = tmp_path / "candidates"
    rej = tmp_path / "rejects"
    provider = _FakeProvider({
        "BIG": _bar("BIG"),
        "SMALL": _bar("SMALL", market_cap_krw=1_000_000_000),  # 시총 미달 → reject
    })
    rep = run_scan_once(
        provider, market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej, top_n=10,
    )
    assert rep.candidate_count == 1
    assert rep.reject_count == 1

    cand_file = out / f"KR_PREMARKET_{TDATE}.json"
    assert cand_file.exists()
    data = read_json(cand_file)
    assert {c["symbol"] for c in data["candidates"]} == {"BIG"}

    rej_file = rej / f"KR_{TDATE}.jsonl"
    assert rej_file.exists()
    records = read_jsonl(rej_file)
    assert len(records) == 1
    assert records[0]["symbol"] == "SMALL"
    assert records[0]["blocked_gate"] == "universe_filter"
    assert records[0]["reject_time"] == NOW_ISO
    assert records[0]["universe_baseline"]["universe_size"] == 2
    assert records[0]["universe_baseline"]["universe_hit_count"] is None  # forward 미경과


def test_run_scan_once_no_rejects_skips_jsonl(tmp_path: Path):
    """reject 0건 → jsonl 미생성(빈 파일 안 만듦, sink 미호출)."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    provider = _FakeProvider({"BIG": _bar("BIG")})
    rep = run_scan_once(
        provider, market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej, top_n=10,
    )
    assert rep.reject_count == 0
    assert not (rej / f"KR_{TDATE}.jsonl").exists()


def test_run_scan_once_threads_foreign_member_provider_to_enrichment(tmp_path: Path):
    """foreign_member provider가 run_scan_once를 관통해 후보 soft 태그를 만든다."""
    from stockbot.strategies.signals.flow_signals.foreign_member_trend import ForeignMemberSample

    class _FakeForeignMemberProvider:
        name = "fake_foreign_member"
        capabilities = frozenset({"foreign_member"})

        def get_foreign_member_samples(self, symbol: str):
            return tuple(
                ForeignMemberSample(
                    time=f"09{i:02d}00",
                    foreign_net_icdc=100.0,
                    cumulative_net_qty=500.0,
                )
                for i in range(5)
            )

    rep = run_scan_once(
        _FakeProvider({"BIG": _bar("BIG")}),
        market="KR",
        scan_mode="INTRADAY",
        trading_date=TDATE,
        now_iso=NOW_ISO,
        output_dir=tmp_path / "c",
        reject_dir=tmp_path / "r",
        foreign_member_provider=_FakeForeignMemberProvider(),
    )

    data = read_json(rep.path)
    assert "FOREIGN_MEMBER_ACCUMULATION" in data["candidates"][0]["engine_votes"]


def test_run_scan_once_reject_jsonl_preserves_gate_chain(tmp_path: Path):
    """reject jsonl이 gate chain 전체 보존(scout 미달 → 상류 PASS·미분리 NOT_EVALUATED)."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    # A-scout: 비구조(레벨 원거리) 저RVOL 이라야 rescue 없이 scout 미달 차단.
    provider = _FakeProvider({"WEAK": _bar("WEAK", rvol=1.0, prior_high=11000.0,
                                           prior_low=9000.0, vwap=11000.0)})
    run_scan_once(
        provider, market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej, top_n=10,
    )
    records = read_jsonl(rej / f"KR_{TDATE}.jsonl")
    assert len(records) == 1
    rec = records[0]
    assert rec["blocked_gate"] == "scout_score"
    gate_results = {o["gate"]: o["result"] for o in rec["gate_outcomes"]}
    assert gate_results["universe_filter"] == "pass"
    assert gate_results["data_quality"] == "pass"
    assert gate_results["scout_score"] == "block"
    assert gate_results["liquidity_filter"] == "not_evaluated"


def test_run_scan_once_factor_snapshot_dir_writes_jsonl(tmp_path: Path):
    """factor_snapshot_dir 주입 → full-ranked per-factor 측정 스냅샷 jsonl 영속(flow/04 S4 forward-IC
    substrate). now_iso 게이트 통과(asof=now_iso) + fail-soft 안에서 orchestrator가 흘려보낸다."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    fac = tmp_path / "factors"
    provider = _FakeProvider({"BIG": _bar("BIG")})
    rep = run_scan_once(
        provider, market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej,
        factor_snapshot_dir=fac, top_n=10,
    )
    assert rep.candidate_count == 1  # 후보 생산은 그대로(가산·trade-inert)
    snap_file = fac / f"KR_{TDATE}.jsonl"
    assert snap_file.exists()
    snaps = read_jsonl(snap_file)
    assert any(s["symbol"] == "BIG" for s in snaps)
    rec = next(s for s in snaps if s["symbol"] == "BIG")
    assert rec["asof"] == NOW_ISO  # hidden-clock 금지: now_iso 스탬프
    assert "rank" in rec


def test_run_scan_once_no_factor_snapshot_dir_is_noop(tmp_path: Path):
    """factor_snapshot_dir 미주입 → sink None=orchestrator no-op=배선 전 byte-identical(디스크 0)."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    fac = tmp_path / "factors"
    provider = _FakeProvider({"BIG": _bar("BIG")})
    rep = run_scan_once(
        provider, market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej, top_n=10,
    )
    assert rep.candidate_count == 1   # 정상 생산(배선 전과 동일)
    assert not fac.exists()           # 스냅샷 dir 미생성 = no-op


class _FakeIntradayBarsProvider:
    """intraday seam(테스트용) — 모든 심볼에 첫5분 5봉 x 2e6 = 1e7 형상 반환."""

    name = "fake_intraday"
    capabilities = frozenset({"minute_bars"})

    def get_intraday_bars(self, symbol: str):
        from datetime import datetime
        from zoneinfo import ZoneInfo

        from stockbot.markets.kr.feed.kis_minute_records import MinuteBar
        kst = ZoneInfo("Asia/Seoul")
        return [
            MinuteBar(timestamp=datetime(2026, 6, 4, 9, i, tzinfo=kst),
                      open=10_000.0, high=10_000.0, low=10_000.0, close=10_000.0, volume=2_000_000.0)
            for i in range(15)
        ]


def test_run_scan_once_first5m_volume_dir_writes_dated_jsonl(tmp_path: Path):
    """S01-Q3: first5m_volume_dir 주입 → first5m_volume-<date>.jsonl 에 심볼당 첫5분 거래량 1줄."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    f5 = tmp_path / "first5m"
    provider = _FakeProvider({"BIG": _bar("BIG")})
    run_scan_once(
        provider, market="KR", scan_mode="INTRADAY", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej,
        first5m_volume_dir=f5, top_n=10,
        intraday_provider=_FakeIntradayBarsProvider(),
    )
    log_file = f5 / f"first5m_volume-{TDATE}.jsonl"
    assert log_file.exists()
    rows = read_jsonl(log_file)
    rec = next(r for r in rows if r["symbol"] == "BIG")
    assert rec["vol_5m"] == 5 * 2_000_000.0
    assert rec["auction_in_first_bar"] is True  # 2026-07-06 장중 probe 실측(첫봉=동시호가 포함)
    assert "run_id" in rec                       # traceability 각인


def test_run_scan_once_no_first5m_volume_dir_is_noop(tmp_path: Path):
    """S01-Q3: first5m_volume_dir 미주입 → sink None=orchestrator no-op(디스크 0·배선 전 byte-identical)."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    f5 = tmp_path / "first5m"
    run_scan_once(
        _FakeProvider({"BIG": _bar("BIG")}), market="KR", scan_mode="INTRADAY",
        trading_date=TDATE, now_iso=NOW_ISO, output_dir=out, reject_dir=rej, top_n=10,
        intraday_provider=_FakeIntradayBarsProvider(),
    )
    assert not f5.exists()


class _FakeSupplyProvider:
    def get_investor_flows(self, symbol: str, trading_date: str):
        return [
            InvestorFlowDay(date="20260529", foreign_net=100.0, inst_net=100.0),
            InvestorFlowDay(date="20260530", foreign_net=100.0, inst_net=100.0),
            InvestorFlowDay(date="20260601", foreign_net=100.0, inst_net=100.0),
        ]


def test_run_scan_once_passes_supply_provider_through(tmp_path: Path):
    """supply_provider 패스스루 → candidate engine_votes에 수급 태그."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    run_scan_once(
        _FakeProvider({"BIG": _bar("BIG")}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE,
        now_iso=NOW_ISO, output_dir=out, reject_dir=rej,
        supply_provider=_FakeSupplyProvider(),
    )
    data = read_json(out / f"KR_PREMARKET_{TDATE}.json")
    assert "SUPPLY_FOREIGN_INST_STREAK" in data["candidates"][0]["engine_votes"]


# -- A-1 커밋1: daily_history_provider + expected_bar_date passthrough --------

from stockbot.shared.contracts.daily_bar import DailyBar  # noqa: E402


class _FakeDailyHistoryProvider:
    def __init__(self, histories: dict[str, tuple[DailyBar, ...]]) -> None:
        self._h = histories

    def get_daily_history(self, symbol: str, trading_date: str):
        return self._h.get(symbol)


def test_run_scan_once_threads_daily_history_provider(tmp_path: Path):
    """run_scan_once가 daily_history_provider를 run_scan에 전달 → daily 엔진 작동
    (짧은 history → NOT_EVALUATED vote로 배선 확인)."""
    short_hist = tuple(DailyBar(f"d{i}", 100.0, 101.0, 99.0, 100.0, 1000.0) for i in range(5))
    rep = run_scan_once(
        _FakeProvider({"005930": _bar("005930")}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "cand", reject_dir=tmp_path / "rej",
        daily_history_provider=_FakeDailyHistoryProvider({"005930": short_hist}),
    )
    data = read_json(rep.path)
    votes = data["candidates"][0]["engine_votes"]
    assert "VCP_NOT_EVALUATED:UNUSABLE_DAILY_HISTORY" in votes


def test_run_scan_once_threads_chart_store_for_exact_daily_history_identity(tmp_path: Path):
    history = (
        DailyBar("20260528", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260529", 9900, 10100, 9800, 10000, 1_000_000),
    )
    store = ChartSeriesStore(tmp_path / "observe")
    rep = run_scan_once(
        _FakeProvider({"005930": _bar("005930")}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "candidates", reject_dir=tmp_path / "rejects",
        daily_history_provider=_FakeDailyHistoryProvider({"005930": history}),
        chart_series_store=store,
    )

    series = store.load("KR", "005930", "1d")
    assert series is not None
    candidate = read_json(rep.path)["candidates"][0]["candidate_evidence"]
    assert candidate["bar_revision"] == series.bar_set_id


def test_run_scan_once_expected_bar_date_prevents_weekend_stale(tmp_path: Path):
    """premarket(scan=06-01) + 금요일 완료봉(05-29)에 expected_bar_date 주입 → STALE 회피."""
    friday = _bar("005930", trading_date="2026-05-29")
    rep = run_scan_once(
        _FakeProvider({"005930": friday}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "cand", reject_dir=tmp_path / "rej",
        expected_bar_date="2026-05-29",
    )
    assert rep.data_quality == "OK"
    assert rep.candidate_count == 1


def test_run_scan_once_without_expected_bar_date_legacy_stale(tmp_path: Path):
    """대조군: expected_bar_date 미주입 시 금요일봉이 레거시 규칙으로 STALE."""
    friday = _bar("005930", trading_date="2026-05-29")
    rep = run_scan_once(
        _FakeProvider({"005930": friday}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "cand", reject_dir=tmp_path / "rej",
    )
    assert rep.data_quality == "STALE"


# -- A-2-7: 뉴스 velocity provider 배선 ---------------------------------------

from datetime import datetime, timedelta  # noqa: E402

from stockbot.app.scan.scan_runner import build_news_provider  # noqa: E402
from stockbot.strategies.signals.event.news_velocity import NewsArticleRow  # noqa: E402


class _FakeNewsProvider:
    """NOW_ISO 기준 최근 20건(1분 간격) → 3h 윈도우 default(threshold 5/h)서 surge."""

    def get_articles(self, symbol: str):
        base = datetime.fromisoformat(NOW_ISO)
        return [NewsArticleRow(pub_date=base - timedelta(minutes=m)) for m in range(20)]


def test_build_news_provider_returns_none_without_keys():
    assert build_news_provider(Settings({}, "test")) is None


def test_build_news_provider_with_keys():
    from stockbot.markets.kr.sources.naver_news import NaverNewsProvider

    p = build_news_provider(
        Settings({"NAVER_CLIENT_ID": "x", "NAVER_CLIENT_SECRET": "y"}, "test")
    )
    assert isinstance(p, NaverNewsProvider)


def test_run_scan_once_passes_news_provider_through(tmp_path: Path):
    """news_provider/news_now 패스스루 → candidate engine_votes에 뉴스 태그."""
    rep = run_scan_once(
        _FakeProvider({"BIG": _bar("BIG")}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "c", reject_dir=tmp_path / "r",
        news_provider=_FakeNewsProvider(),
        news_now=datetime.fromisoformat(NOW_ISO),
    )
    data = read_json(rep.path)
    assert "NEWS_VELOCITY_SURGE" in data["candidates"][0]["engine_votes"]


def test_run_scan_once_no_news_now_skips_news(tmp_path: Path):
    """news_provider 있어도 news_now 없으면 뉴스 omit(hidden-clock 금지)."""
    rep = run_scan_once(
        _FakeProvider({"BIG": _bar("BIG")}),
        market="KR", scan_mode="PREMARKET", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "c", reject_dir=tmp_path / "r",
        news_provider=_FakeNewsProvider(),
        news_now=None,
    )
    data = read_json(rep.path)
    assert "NEWS_VELOCITY_SURGE" not in data["candidates"][0]["engine_votes"]


# -- build_live_intraday_provider auth probe (SCAN-6 honesty gate) -----------------

PAPER_URL = "https://openapivts.koreainvestment.com:29443"


def _quote_settings(state_dir=None) -> Settings:
    base = {
        "KIS_ENV": "paper",
        "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36,
        "KIS_APP_SECRET": "s" * 180,
    }
    if state_dir is not None:
        # P2-3: isolate the on-disk token cache to tmp (away from real shared/state).
        base["DATA_STATE_DIR"] = str(state_dir)
    return Settings(base, "test")


def _intraday_http(*, token_status: int, minute_rt_cd: str = "0") -> httpx.Client:
    """MockTransport: token endpoint status + minute-chart rt_cd, no real network."""

    def handler(req: httpx.Request) -> httpx.Response:
        if req.url.path.endswith("/oauth2/tokenP"):
            if token_status != 200:
                return httpx.Response(token_status, json={"msg_cd": "EGW00133"})
            return httpx.Response(200, json={"access_token": "tok", "expires_in": 86400})
        # minute-chart (or anything else): controllable KIS envelope
        if minute_rt_cd == "0":
            return httpx.Response(200, json={"rt_cd": "0", "output2": []})
        return httpx.Response(
            200, json={"rt_cd": minute_rt_cd, "msg_cd": "40580000", "output2": []}
        )

    return httpx.Client(transport=httpx.MockTransport(handler))


def test_build_live_intraday_provider_total_auth_outage_fails_loud(tmp_path):
    """전면 인증 실패(토큰 발급 불가) → KisAuthError로 시끄럽게 실패(조립 시점, 파일 쓰기 전).

    이것이 정직성 게이트: 키는 있으나 토큰이 전혀 안 나오면 "intraday 스캔했으나 신호 없음"
    오인 파일(scan_profile=intraday_hot) 대신 시끄러운 실패가 나야 한다. (빈 tmp 캐시로 격리해
    디스크 캐시 hit가 발급 실패를 가리지 않게 한다.)
    """
    from stockbot.app.scan.scan_runner import build_live_intraday_provider
    from stockbot.shared.kis.auth import KisAuthError

    with pytest.raises(KisAuthError):
        build_live_intraday_provider(
            _quote_settings(tmp_path), http=_intraday_http(token_status=500)
        )


def test_build_live_intraday_provider_probe_ok_then_per_symbol_transient_soft(tmp_path):
    """probe 성공 후의 종목별 일시 실패는 per-symbol fail-soft(slice4 불변식 유지).

    토큰은 정상 발급(probe 통과) → provider 조립 성공. 이후 한 종목 분봉 fetch가
    KIS rt_cd!=0(비-rate-limit)로 실패해도 get_intraday_bars는 None을 반환(스캔 진행),
    예외를 전파하지 않는다 — 전면 실패만 시끄럽고 single-symbol transient는 조용하다.
    """
    from stockbot.app.scan.scan_runner import build_live_intraday_provider

    prov = build_live_intraday_provider(
        _quote_settings(tmp_path), http=_intraday_http(token_status=200, minute_rt_cd="1")
    )
    assert prov.get_intraday_bars("005930") is None  # soft, scan proceeds


def test_build_order_book_provider_reuses_intraday_client_no_second_probe(tmp_path):
    """OBI provider는 분봉 provider의 auth-probed client를 재사용한다(Codex MAJOR fix).

    분봉 조립이 토큰을 1회 발급(probe) → 같은 client를 OBI에 넘기면 2차 토큰 발급/2차 auth
    probe가 없다(2차 실패점 제거). build_order_book_provider(client=...)가 그 client를 그대로
    들고 KisOrderBookProvider를 반환하는지 확인."""
    from stockbot.app.scan.scan_runner import (
        build_live_intraday_provider,
        build_order_book_provider,
    )

    intraday = build_live_intraday_provider(
        _quote_settings(tmp_path), http=_intraday_http(token_status=200)
    )
    # client= 재사용 경로: settings 자격증명을 다시 안 보고 같은 client를 탄다(2차 probe 없음).
    ob = build_order_book_provider(
        _quote_settings(tmp_path), client=intraday.client
    )
    assert ob.name == "kis_order_book"
    assert "order_book" in ob.capabilities


def test_execute_live_scan_intraday_total_auth_outage_writes_no_file(
    tmp_path: Path, monkeypatch
):
    """최상위 회귀(Codex MINOR): INTRADAY_HOT에서 KIS 인증 전면 실패 시 candidate 파일이
    쓰이지 않는다 — '신호 없음' 오인 파일 대신 KisAuthError가 파일 쓰기 전에 전파된다."""
    import stockbot.app.scan.scan_orchestration as sr  # W5-I2: execute_live_scan + build_* now here
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.shared.kis.auth import KisAuthError

    out = candidates_dir(tmp_path / "observe")
    settings = _isolated_settings(tmp_path)

    class _FakeKrx:
        capabilities = frozenset()
        latest_completed_date = "2026-06-04"

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _FakeKrx())

    def _boom(s, m="KR", *, http=None):
        raise KisAuthError("token http 500")

    monkeypatch.setattr(sr, "build_live_intraday_provider", _boom)

    with pytest.raises(KisAuthError):
        sr.execute_live_scan(settings, profile=ScanProfile.INTRADAY_HOT)
    assert not any(out.glob("*.json"))  # no misleading intraday_hot file


def test_execute_live_scan_intraday_all_errored_logs_systemic_failure(
    tmp_path: Path, monkeypatch, caplog
):
    """probe 통과(토큰 발급 OK) 후 분봉 endpoint가 전 종목에서 실패 → 파일은 쓰이지만
    'intraday_systemic_failure'가 log.error로 시끄럽게 표면화된다(probe가 못 잡는 잔여 gap).

    파일은 일봉 candidate라 쓰인다(intraday는 soft enrich) — 하지만 전 종목 intraday error는
    '신호 없음'이 아니라 시스템 실패이므로 운영자에게 보이게 한다(Codex MAJOR back-stop)."""
    import logging
    from types import SimpleNamespace

    import stockbot.app.scan.scan_orchestration as sr  # W5-I2: execute_live_scan + build_* now here
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import CAP_DAILY_BARS
    from stockbot.markets.kr.sources.kis_intraday_provider import KisIntradayBarsProvider
    from stockbot.shared.kis.client import KisApiError

    out = tmp_path / "c"
    settings = Settings(
        {"DATA_OBSERVE_DIR": str(out), "DATA_STATE_DIR": str(tmp_path)}, "test"
    )

    class _FakeKrx:
        name = "fake_krx"
        capabilities = frozenset({CAP_DAILY_BARS})
        latest_completed_date = TDATE  # match the bar's trading_date so it isn't STALE

        def get_universe_bars(self, market: str, trading_date: str):
            return {"BIG": _bar("BIG")}

        def get_daily_history(self, symbol: str, trading_date: str):
            return None

    class _AlwaysErrClient:
        config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart="FAKE_TR"))

        def query(self, *, tr_id, path, params):
            raise KisApiError("endpoint denied")  # every symbol errors post-probe

    class _OkBookClient:
        config = SimpleNamespace(tr_ids=SimpleNamespace(orderbook="FAKE_BOOK_TR"))

        def query(self, *, tr_id, path, params):
            return {"output1": []}  # empty book → None (success, not an error)

    from stockbot.markets.kr.sources.kis_order_book_provider import KisOrderBookProvider

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _FakeKrx())
    monkeypatch.setattr(
        sr, "build_live_intraday_provider",
        lambda s, m="KR", *, http=None: KisIntradayBarsProvider(_AlwaysErrClient(), market=m),
    )
    # OBI provider is now also built in the intraday branch — stub it so this test isolates the
    # INTRADAY (minute-bar) systemic-failure path. A benign (empty-book) order-book provider does
    # not trip its own systemic detector.
    monkeypatch.setattr(
        sr, "build_order_book_provider",
        lambda s, m="KR", *, client=None: KisOrderBookProvider(_OkBookClient()),
    )
    monkeypatch.setattr(sr, "build_sector_rs_provider", lambda d, m="KR", **_kw: None)
    monkeypatch.setattr(sr, "build_news_provider", lambda s: None)

    caplog.set_level(logging.ERROR, logger="stockbot.app.scan.scan_orchestration")
    report = sr.execute_live_scan(
        settings, profile=ScanProfile.INTRADAY_HOT, capture_rejects=False
    )
    assert report.path is not None and Path(report.path).exists()  # daily file written
    assert any(r.getMessage() == "intraday_systemic_failure" for r in caplog.records)


def test_execute_live_scan_intraday_truncation_logged_separately_from_failure(
    tmp_path: Path, monkeypatch, caplog
):
    """W3-T4a: fetch 는 **성공**했는데 요청 floor 에 못 닿은 절단은 systemic 게이트에 안 걸린다 —
    그 심볼은 ORB/VWAP 태그 없이 파일에 실려 '봤는데 없었다'로 읽히므로, 별도 집계 로그
    ``intraday_truncated_series``(warning)로 '판정할 구간을 못 받았다'를 남긴다.

    실패(error)와 절단(coverage)은 다른 사건이라 systemic error 로그는 **뜨지 않아야** 한다."""
    import logging
    from datetime import UTC, datetime
    from types import SimpleNamespace

    import stockbot.app.scan.scan_orchestration as sr
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import CAP_DAILY_BARS
    from stockbot.markets.kr.sources.kis_intraday_provider import KisIntradayBarsProvider
    from stockbot.markets.kr.sources.kis_order_book_provider import KisOrderBookProvider

    out = tmp_path / "c"
    settings = Settings(
        {"DATA_OBSERVE_DIR": str(out), "DATA_STATE_DIR": str(tmp_path)}, "test"
    )

    class _FakeKrx:
        name = "fake_krx"
        capabilities = frozenset({CAP_DAILY_BARS})
        latest_completed_date = TDATE

        def get_universe_bars(self, market: str, trading_date: str):
            return {"BIG": _bar("BIG")}

        def get_daily_history(self, symbol: str, trading_date: str):
            return None

    class _FloorMissClient:
        """09:40~09:59 만 서빙하고 그 아래는 빈 페이지 — floor(090000) 미도달 = EMPTY_PAGE 절단."""

        config = SimpleNamespace(tr_ids=SimpleNamespace(minute_chart="FAKE_TR"))

        def query(self, *, tr_id, path, params):
            anchor = params.get("FID_INPUT_HOUR_1")
            if anchor is None:  # 이 client 는 다른 provider(상태·랭킹)도 공유한다 — 무해한 빈 응답.
                return {}
            times = sorted(
                (t for t in (f"09{m:02d}00" for m in range(40, 60)) if t <= anchor),
                reverse=True,
            )[:30]
            return {
                "output2": [
                    {
                        "stck_bsop_date": "20260604", "stck_cntg_hour": t,
                        "stck_oprc": "100", "stck_hgpr": "101", "stck_lwpr": "99",
                        "stck_prpr": "100", "cntg_vol": "1000",
                    }
                    for t in times
                ]
            }

    class _OkBookClient:
        config = SimpleNamespace(tr_ids=SimpleNamespace(orderbook="FAKE_BOOK_TR"))

        def query(self, *, tr_id, path, params):
            return {"output1": []}

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _FakeKrx())
    monkeypatch.setattr(
        sr, "build_live_intraday_provider",
        lambda s, m="KR", *, http=None: KisIntradayBarsProvider(
            _FloorMissClient(), market=m,
            now_fn=lambda: datetime(2026, 6, 4, 1, 30, tzinfo=UTC),  # 10:30 KST 결정론 anchor
        ),
    )
    monkeypatch.setattr(
        sr, "build_order_book_provider",
        lambda s, m="KR", *, client=None: KisOrderBookProvider(_OkBookClient()),
    )
    monkeypatch.setattr(sr, "build_sector_rs_provider", lambda d, m="KR", **_kw: None)
    monkeypatch.setattr(sr, "build_news_provider", lambda s: None)

    caplog.set_level(logging.WARNING, logger="stockbot.app.scan.scan_orchestration")
    report = sr.execute_live_scan(
        settings, profile=ScanProfile.INTRADAY_HOT, capture_rejects=False
    )
    assert report.path is not None and Path(report.path).exists()
    rec = next(
        r for r in caplog.records if r.getMessage() == "intraday_truncated_series"
    )
    assert rec.intraday_truncations.endswith("/1")   # 시도 1건 중 절단 n건
    assert not rec.intraday_truncations.startswith("0/")
    # 절단은 능력 死가 아니다 — systemic 실패 로그는 뜨지 않는다(사건 클래스 분리).
    assert not any(
        r.getMessage() == "intraday_systemic_failure" for r in caplog.records
    )


# --- DART disclosure provider (T6d) ---------------------------------------
from stockbot.app.scan.scan_runner import build_disclosure_provider  # noqa: E402
from stockbot.markets.kr.signals.dart_disclosure import (  # noqa: E402
    DisclosureRecord,
    assess_recent_disclosures,
)


def test_build_disclosure_provider_none_without_key():
    assert build_disclosure_provider(Settings({}, "test"), as_of_yyyymmdd="20260605") is None


def test_build_disclosure_provider_scan_time_anchor(tmp_path: Path, monkeypatch):
    # F 등록부 항목 'F' (DART risk as-of scan-time): scan_yyyymmdd가 주입되면 검색 윈도우 end가 완료봉이
    # 아니라 scan-time으로 앵커링(주말/장전 접수 공시 fail-open 폐쇄). 미주입 시 as_of로 폴백(레거시).
    # DART 키가 있으면 provider 가 observe 루트 아래 dart_analysis_cache 를 들고 다니므로 tmp 격리.
    p = build_disclosure_provider(
        _isolated_settings(tmp_path, DART_API_KEY="k"),
        as_of_yyyymmdd="20260605",       # 금요일 완료봉
        scan_yyyymmdd="20260608",        # 월요일 스캔 시각
        lookback_days=90,
    )
    assert p is not None
    assert p.end_de == "20260608"        # scan-time 앵커(완료봉 20260605 아님)
    assert p.bgn_de == "20260310"        # 20260608 - 90d

    legacy = build_disclosure_provider(
        _isolated_settings(tmp_path, DART_API_KEY="k"),
        as_of_yyyymmdd="20260605", lookback_days=90,
    )
    assert legacy is not None and legacy.end_de == "20260605"  # 폴백=기존 동작


# --- F 등록부 항목 'F13-f' 공휴일 스캔 라우팅 (holiday downgrade) --------------------
from stockbot.app.scan.scan_runner import _holiday_downgraded_profile  # noqa: E402
from stockbot.markets.kr.calendar.market_session import ScanProfile  # noqa: E402


def test_holiday_downgrades_intraday_to_close():
    # 확정 휴장일(is_open_day→False) → INTRADAY_HOT은 CLOSE_REVIEW로 강등
    got = _holiday_downgraded_profile(ScanProfile.INTRADAY_HOT, "2026-06-06", lambda d: False)
    assert got is ScanProfile.CLOSE_REVIEW


def test_holiday_unknown_keeps_intraday():
    # 캘린더 모름(None, e.g. paper 키) → 요청 profile 유지(honest fallback)
    assert _holiday_downgraded_profile(
        ScanProfile.INTRADAY_HOT, "2026-06-06", lambda d: None
    ) is ScanProfile.INTRADAY_HOT
    # 캘린더 미가용(is_open_day 자체가 None) → 유지
    assert _holiday_downgraded_profile(
        ScanProfile.INTRADAY_HOT, "2026-06-06", None
    ) is ScanProfile.INTRADAY_HOT


def test_open_day_keeps_intraday():
    assert _holiday_downgraded_profile(
        ScanProfile.INTRADAY_HOT, "2026-06-08", lambda d: True
    ) is ScanProfile.INTRADAY_HOT


def test_daily_profile_never_downgraded_even_on_holiday():
    # 일봉 profile은 이미 최신 완료세션 앵커라 휴장일에도 강등 안 함
    assert _holiday_downgraded_profile(
        ScanProfile.PREMARKET_DAILY, "2026-06-06", lambda d: False
    ) is ScanProfile.PREMARKET_DAILY


def test_build_disclosure_provider_window_and_delegation(tmp_path: Path, monkeypatch):
    # 90일 윈도우 baked-in + get_disclosure_risk → get_assessment 위임 검증(무네트워크)
    p = build_disclosure_provider(
        _isolated_settings(tmp_path, DART_API_KEY="k"),
        as_of_yyyymmdd="20260605",
        lookback_days=90,
    )
    assert p is not None
    assert p.bgn_de == "20260307" and p.end_de == "20260605"   # 20260605 - 90d

    captured = {}

    def fake_assessment(symbol, *, bgn_de, end_de):
        captured["symbol"], captured["bgn"], captured["end"] = symbol, bgn_de, end_de
        return assess_recent_disclosures(
            [DisclosureRecord("상장폐지 사유 발생", rcept_dt=end_de)], as_of=end_de
        )

    monkeypatch.setattr(p.inner, "get_assessment", fake_assessment)
    a = p.get_disclosure_risk("005930")
    assert captured == {"symbol": "005930", "bgn": "20260307", "end": "20260605"}
    assert a is not None and a.block_entry is True


# --- IBD RS Rating provider (T4/AB-0002) -----------------------------------
from stockbot.app.scan.scan_runner import build_rs_rating_provider  # noqa: E402


def test_build_rs_rating_provider_default_top_n():
    p = build_rs_rating_provider(
        Settings({}, "test"), latest_completed_date="20260605", market="KR"
    )
    assert p is not None and p._top_n == 500            # default when env unset


def test_build_rs_rating_provider_env_top_n():
    p = build_rs_rating_provider(
        Settings({"RS_RATING_TOP_N": "200"}, "test"),
        latest_completed_date="20260605", market="KR",
    )
    assert p._top_n == 200                              # env-tunable


def test_build_rs_rating_provider_invalid_env_top_n_defaults():
    p = build_rs_rating_provider(
        Settings({"RS_RATING_TOP_N": "notanint"}, "test"),
        latest_completed_date="20260605", market="KR",
    )
    assert p._top_n == 500                              # bad env → default, no crash


def test_build_factor_momentum_provider_shares_top_n_env():
    from stockbot.app.scan.scan_runner import build_factor_momentum_provider
    p = build_factor_momentum_provider(
        Settings({"RS_RATING_TOP_N": "200"}, "test"),
        latest_completed_date="20260605", market="KR",
    )
    assert p is not None and p._top_n == 200            # shares the RS liquid-pool env
    d = build_factor_momentum_provider(
        Settings({}, "test"), latest_completed_date="20260605", market="KR",
    )
    assert d._top_n == 500                              # default when unset


def test_build_market_breadth_provider_anchor():
    from stockbot.app.scan.scan_runner import build_market_breadth_provider
    p = build_market_breadth_provider(latest_completed_date="20260605", market="KR")
    assert p is not None and p._latest == "20260605"


def test_execute_live_scan_none_latest_completed_omits_daily_anchor_providers(
    tmp_path: Path, monkeypatch
):
    """완료 세션 0(latest_completed_date=None) → sector_rs/rs_rating/disclosure를 omit하고
    크래시하지 않는다(Codex MAJOR: 과거 무가드 .replace()가 AttributeError 유발). 근본수정 검증."""
    import stockbot.app.scan.scan_orchestration as sr  # W5-I2: execute_live_scan + build_* now here
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import CAP_DAILY_BARS

    out = tmp_path / "c"
    settings = Settings(
        {"DATA_OBSERVE_DIR": str(out), "DATA_STATE_DIR": str(tmp_path)}, "test"
    )

    class _NoSessionKrx:
        name = "fake_krx"
        capabilities = frozenset({CAP_DAILY_BARS})
        latest_completed_date = None  # no completed session

        def get_universe_bars(self, market: str, trading_date: str):
            return {}

        def get_daily_history(self, symbol: str, trading_date: str):
            return None

    # any builder being reached with a None anchor would crash on .replace() — assert NOT called.
    def _boom_sector(d, m="KR"):
        raise AssertionError("build_sector_rs_provider must not be called when anchor is None")

    def _boom_rs(s, *, latest_completed_date, market="KR"):
        raise AssertionError("build_rs_rating_provider must not be called when anchor is None")

    def _boom_factor(s, *, latest_completed_date, market="KR"):
        raise AssertionError("build_factor_momentum_provider must not be called when anchor is None")

    def _boom_breadth(*, latest_completed_date, market="KR"):
        raise AssertionError("build_market_breadth_provider must not be called when anchor is None")

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _NoSessionKrx())
    monkeypatch.setattr(sr, "build_sector_rs_provider", _boom_sector)
    monkeypatch.setattr(sr, "build_rs_rating_provider", _boom_rs)
    monkeypatch.setattr(sr, "build_factor_momentum_provider", _boom_factor)
    monkeypatch.setattr(sr, "build_market_breadth_provider", _boom_breadth)
    monkeypatch.setattr(sr, "build_news_provider", lambda s: None)

    # must not raise (previously AttributeError on None.replace())
    report = sr.execute_live_scan(
        settings, profile=ScanProfile.PREMARKET_DAILY, capture_rejects=False
    )
    assert report is not None


def test_daily_provider_probe_returns_anchor_and_validates_bulk_once():
    """DK-18 S8-a: KRX-first probe/failover 소멸 — anchor 조회 + bulk 검증 1회만 남는다."""
    import stockbot.app.scan.scan_orchestration as sr

    probes: list[int] = []

    class _Kis:
        name = "kis_daily@membership=20260903"
        capabilities = frozenset({"daily_bars"})
        latest_completed_date = "2026-09-02"

        def probe_latest_snapshot(self):
            probes.append(1)

    assert sr._probe_daily_provider(_Kis()) == "2026-09-02"
    assert probes == [1]


def test_daily_provider_probe_fails_loud_instead_of_swapping_source():
    """갈아탈 두 번째 소스가 없으므로 degenerate universe 를 조용히 통과시키지 않는다.

    구 구현은 어떤 예외든 삼키고 KIS 폴백으로 교체했다. 이제 KIS 가 유일 소스라 예외를 삼키면
    "잘못된 거래일/대량 fetch 실패"가 그대로 후보 파일이 된다 — fail-loud 가 맞다(원칙 D).
    """
    import stockbot.app.scan.scan_orchestration as sr

    class _Broken:
        name = "kis_daily"
        capabilities = frozenset({"daily_bars"})
        latest_completed_date = "2026-09-02"

        def probe_latest_snapshot(self):
            raise RuntimeError("최신 완료세션 유효종목 12 < 500")

    sr._probe_failures.pop(_Broken.name, None)
    try:
        with pytest.raises(RuntimeError, match="유효종목"):
            sr._probe_daily_provider(_Broken())
    finally:
        sr._probe_failures.pop(_Broken.name, None)  # 프로세스 쿨다운 마커 누수 방지


def test_daily_provider_probe_failure_is_not_re_swept_within_the_cooldown():
    """전면 장애 때 스윕(~2,700콜)이 러너 재시도마다 다시 돌지 않는다(quant S2 · 최대 9회 증폭).

    억제는 **조용한 성공이 아니라** 같은 사유의 재-raise 다 — 스캔은 계속 실패로 보인다.
    """
    import stockbot.app.scan.scan_orchestration as sr

    probes: list[int] = []
    clock = {"t": 1000.0}

    class _Broken:
        name = "kis_daily@cooldown-test"
        capabilities = frozenset({"daily_bars"})
        latest_completed_date = "2026-09-02"

        def probe_latest_snapshot(self):
            probes.append(1)
            raise RuntimeError("KIS daily sweep systemic failure: symbol queries failed")

    sr._probe_failures.pop(_Broken.name, None)
    try:
        for _ in range(3):  # 러너 슬롯 재시도 3회(매번 provider 재조립)
            with pytest.raises(RuntimeError, match="systemic failure"):
                sr._probe_daily_provider(_Broken(), now_fn=lambda: clock["t"])
        assert probes == [1]  # 스윕은 첫 회만

        clock["t"] += sr._PROBE_FAILURE_COOLDOWN_S + 1.0  # 다음 슬롯 = 재시도 허용
        with pytest.raises(RuntimeError, match="systemic failure"):
            sr._probe_daily_provider(_Broken(), now_fn=lambda: clock["t"])
        assert probes == [1, 1]
    finally:
        sr._probe_failures.pop(_Broken.name, None)


def test_daily_provider_probe_success_clears_the_cooldown():
    import stockbot.app.scan.scan_orchestration as sr

    class _Flaky:
        name = "kis_daily@flaky-test"
        capabilities = frozenset({"daily_bars"})
        latest_completed_date = "2026-09-02"

        def __init__(self, boom: bool) -> None:
            self._boom = boom

        def probe_latest_snapshot(self):
            if self._boom:
                raise RuntimeError("transient")

    sr._probe_failures.pop(_Flaky.name, None)
    clock = {"t": 10.0}
    try:
        with pytest.raises(RuntimeError, match="transient"):
            sr._probe_daily_provider(_Flaky(True), now_fn=lambda: clock["t"])
        clock["t"] += sr._PROBE_FAILURE_COOLDOWN_S + 1.0
        assert sr._probe_daily_provider(_Flaky(False), now_fn=lambda: clock["t"]) == "2026-09-02"
        assert _Flaky.name not in sr._probe_failures  # 성공하면 마커가 사라진다
    finally:
        sr._probe_failures.pop(_Flaky.name, None)


def test_daily_provider_probe_tolerates_providers_without_probe_seam():
    import stockbot.app.scan.scan_orchestration as sr

    class _NoProbe:
        name = "stub"
        capabilities = frozenset()
        latest_completed_date = None

    assert sr._probe_daily_provider(_NoProbe()) is None


def test_sector_rs_assembly_is_fail_soft_for_unexpected_provider_exception():
    import stockbot.app.scan.scan_orchestration as sr

    def _boom(*_args, **_kwargs):
        raise KeyError("지수명")

    assert sr._build_sector_rs_failsoft(
        _boom, "20260717", "KR", listed_names_out=set()
    ) is None


def test_execute_live_scan_stamps_kis_membership_asof_in_candidate_file(
    tmp_path: Path, monkeypatch
):
    """DK-18 S8-a: 후보 파일의 ``data_quality.provider`` 가 **멤버십 as-of 를 들고 있어야** 한다.

    구 구현은 membership_as_of 가 로그 1줄뿐이라, 멤버십이 20260828 에 동결된 채로도 파일에는
    coverage 1.0·``data_quality=OK``·``provider=krx_kis_fallback`` 만 남았다(신규상장 누락·폐지
    잔존이 위장됨). 이제 파일만 봐도 as-of 가 보인다.
    """
    import stockbot.app.scan.scan_orchestration as sr

    settings = _isolated_settings(tmp_path)

    class _Kis:
        name = "kis_daily@membership=20260903"
        capabilities = frozenset({"daily_bars", "daily_history"})
        latest_completed_date = "2026-07-17"

        def probe_latest_snapshot(self):
            return None

        def get_universe_bars(self, market, trading_date):
            return {"005930": _bar("005930", trading_date="2026-07-17")}

        def get_daily_history(self, symbol, trading_date):
            return None

    seen: dict[str, object] = {}

    def _capture_builder(_settings, market, *, client=None, today_yyyymmdd=None):
        seen["client"] = client
        seen["today"] = today_yyyymmdd
        return _Kis()

    fake_client = object()
    monkeypatch.setattr(sr, "_shared_quote_client_or_none", lambda _s: fake_client)
    monkeypatch.setattr(sr, "_build_live_bar_provider", _capture_builder)
    monkeypatch.setattr(
        sr, "build_sector_rs_provider", lambda *_a, **_kw: (_ for _ in ()).throw(KeyError("지수명"))
    )
    monkeypatch.setattr(sr, "build_news_provider", lambda _s: None)
    monkeypatch.setattr(sr, "build_status_provider", lambda *_a, **_kw: None)

    report = sr.execute_live_scan(
        settings, capture_rejects=False, now_iso="2026-07-20T01:00:00+00:00"
    )

    assert report.path is not None
    payload = read_json(report.path)
    assert payload["data_quality"]["provider"] == "kis_daily@membership=20260903"
    # 공유 quote client 가 provider 조립보다 먼저 만들어져 그대로 주입된다(새 client 생성 0).
    assert seen["client"] is fake_client
    assert seen["today"] is not None and len(str(seen["today"])) == 8



def test_execute_live_scan_wires_chart_store_under_observe_root(tmp_path: Path, monkeypatch):
    import stockbot.app.scan.scan_orchestration as sr

    observe_root = tmp_path / "observe"
    settings = Settings(
        {"DATA_OBSERVE_DIR": str(observe_root), "DATA_STATE_DIR": str(tmp_path / "state")},
        "test",
    )
    history = (
        DailyBar("20260717", 9800, 10000, 9700, 9900, 800_000),
        DailyBar("20260718", 9900, 10100, 9800, 10000, 1_000_000),
    )

    class _Provider:
        name = "verified_daily"
        capabilities = frozenset({"daily_bars", "daily_history"})
        latest_completed_date = "2026-07-18"

        def probe_latest_snapshot(self):
            return None

        def get_universe_bars(self, market, trading_date):
            return {"005930": _bar("005930", trading_date="2026-07-18")}

        def get_daily_history(self, symbol, trading_date):
            return history

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _Provider())
    monkeypatch.setattr(sr, "_shared_quote_client_or_none", lambda _s: None)
    monkeypatch.setattr(sr, "build_sector_rs_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_news_provider", lambda _s: None)
    monkeypatch.setattr(sr, "build_status_provider", lambda *_a, **_kw: None)

    report = sr.execute_live_scan(
        settings, capture_rejects=False, now_iso="2026-07-20T01:00:00+00:00"
    )

    series = ChartSeriesStore(observe_root).load("KR", "005930", "1d")
    assert series is not None
    candidate = read_json(report.path)["candidates"][0]["candidate_evidence"]
    assert candidate["bar_revision"] == series.bar_set_id


def test_execute_live_scan_premarket_builds_rs_rating_provider(tmp_path: Path, monkeypatch):
    """PREMARKET_DAILY + 완료 세션 존재 → build_rs_rating_provider가 anchor와 함께 호출된다."""
    import stockbot.app.scan.scan_orchestration as sr  # W5-I2: execute_live_scan + build_* now here
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import CAP_DAILY_BARS

    out = tmp_path / "c"
    settings = Settings(
        {"DATA_OBSERVE_DIR": str(out), "DATA_STATE_DIR": str(tmp_path)}, "test"
    )

    class _Krx:
        name = "fake_krx"
        capabilities = frozenset({CAP_DAILY_BARS})
        latest_completed_date = "2026-06-05"

        def get_universe_bars(self, market: str, trading_date: str):
            return {"005930": _bar("005930")}

        def get_daily_history(self, symbol: str, trading_date: str):
            return None

    seen = {}

    def _capture_rs(s, *, latest_completed_date, market="KR", ohlcv_cache=None,
                    universe_fetch=None):
        seen["universe_fetch"] = universe_fetch
        seen["anchor"] = latest_completed_date
        return None  # provider None → enrich omits; we only assert the anchor passed

    factor_seen = {}

    def _capture_factor(s, *, latest_completed_date, market="KR", ohlcv_cache=None,
                        universe_fetch=None):
        factor_seen["universe_fetch"] = universe_fetch
        factor_seen["anchor"] = latest_completed_date
        return None  # provider None → enrich omits; only assert the anchor passed

    breadth_seen = {}

    def _capture_breadth(*, latest_completed_date, market="KR"):
        breadth_seen["anchor"] = latest_completed_date
        return None

    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _Krx())
    monkeypatch.setattr(sr, "build_sector_rs_provider", lambda d, m="KR", **_kw: None)
    monkeypatch.setattr(
        sr, "build_market_ohlcv_cache", lambda s, *, latest_completed_date, market="KR": None
    )
    monkeypatch.setattr(sr, "build_rs_rating_provider", _capture_rs)
    monkeypatch.setattr(sr, "build_factor_momentum_provider", _capture_factor)
    monkeypatch.setattr(sr, "build_market_breadth_provider", _capture_breadth)
    monkeypatch.setattr(sr, "build_news_provider", lambda s: None)

    sr.execute_live_scan(settings, profile=ScanProfile.PREMARKET_DAILY, capture_rejects=False)
    assert seen["anchor"] == "20260605"          # dash-stripped completed-session anchor
    assert factor_seen["anchor"] == "20260605"   # factor momentum gated to PREMARKET_DAILY + anchor
    assert breadth_seen["anchor"] == "20260605"  # breadth gated to daily profile + anchor
    # DK-18 S8-a: RS·factor 가 **같은 유니버스 콜러블 인스턴스**를 받는다(중복 조달 0). 구 구조는
    # 두 provider 가 각자 유니버스를 조달했고, 그 두 번째 경로가 조용히 깨지면 RS 맵이
    # 통째로 비었다(2026-09-02 프리마켓 실측: 컬럼 부재 ValueError → RS map empty).
    assert seen["universe_fetch"] is not None
    assert seen["universe_fetch"] is factor_seen["universe_fetch"]


def test_execute_measurement_scan_glue_routes_to_measurement_dirs(tmp_path: Path, monkeypatch):
    """라이브 --measurement glue: 측정 dir로만 출력(거래 candidates 미접촉), seam의 신호 provider
    4종(daily_history/status/fundamentals/disclosure) 조립, scan_profile=measurement_close 스탬프."""
    import stockbot.app.scan.scan_orchestration as sr  # W5-I2: execute_measurement_scan + build_* now here

    class _MeasKrx:
        name = "fake_krx"
        latest_completed_date = "2026-06-01"

        def get_universe_bars(self, market: str, trading_date: str):
            return {"SMALL": _bar("SMALL", market_cap_krw=50_000_000_000)}

        def get_daily_history(self, symbol: str, trading_date: str):
            return None

    built: dict[str, bool] = {}
    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _MeasKrx())
    monkeypatch.setattr(
        sr, "build_status_provider", lambda s, **kw: built.setdefault("status", True) and None
    )
    monkeypatch.setattr(
        sr, "build_fundamentals_provider", lambda s, **kw: built.setdefault("fund", True) and None
    )
    monkeypatch.setattr(
        sr,
        "build_disclosure_provider",
        lambda s, *, as_of_yyyymmdd, scan_yyyymmdd=None: built.setdefault("disc", True) and None,
    )

    settings = Settings(
        {
            "DATA_LEARNING_DIR": str(tmp_path / "learning"),
            "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
        },
        "test",
    )
    rep = sr.execute_measurement_scan(settings)
    assert rep is not None
    assert built == {"status": True, "fund": True, "disc": True}  # seam 신호 provider 전부 조립
    written = list(measurement_candidates_dir(tmp_path / "learning").glob("*.json"))
    assert len(written) == 1                                  # 측정 dir로 출력
    assert not candidates_dir(tmp_path / "observe").exists()  # 거래 dir 미접촉(누수 0)
    import json as _json

    payload = _json.loads(written[0].read_text(encoding="utf-8"))
    assert payload["scan_profile"] == "measurement_close"     # 측정 코호트 식별자


def test_execute_measurement_scan_uses_kis_daily_provider_without_krx_login(
    tmp_path: Path, monkeypatch
):
    """16:10 measurement 도 거래 스캔과 같은 KIS 일봉 경로다 — KRX 로그인 호출 0(DK-18 S8-a).

    구 계약은 "KRX 캘린더 스키마 드리프트를 KIS 폴백으로 회복"이었다. KRX 를 라이브 경로에서
    빼면서 폴백이 아니라 **1차 경로**가 됐고, S8 최종 purge 로 인증 모듈 자체가 삭제됐다.
    """
    import types

    import stockbot.app.scan.scan_orchestration as sr

    class _Kis:
        name = "kis_daily@membership=20260722"
        capabilities = frozenset({"daily_bars", "daily_history"})
        latest_completed_date = "2026-07-22"

        def probe_latest_snapshot(self):
            return None

    provider = _Kis()
    captured: dict[str, object] = {}
    monkeypatch.setattr(sr, "market_trading_date", lambda _m: "2026-07-22")
    monkeypatch.setattr(sr, "_shared_quote_client_or_none", lambda _s: object())
    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: provider)
    monkeypatch.setattr(sr, "build_status_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_fundamentals_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_disclosure_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "_build_watchlist", lambda _s: (object(), None))

    def _capture(prov, **_kwargs):
        captured["provider"] = prov
        return types.SimpleNamespace(
            run_id="measurement-kis",
            candidate_count=0,
            reject_count=0,
            data_quality="OK",
        )

    monkeypatch.setattr(sr, "run_measurement_scan_once", _capture)
    settings = Settings(
        {
            "DATA_LEARNING_DIR": str(tmp_path / "learning"),
            "DATA_STATE_DIR": str(tmp_path / "state"),
        },
        "test",
    )

    sr.execute_measurement_scan(settings)

    assert getattr(captured["provider"], "name", "").startswith("kis_daily@membership=")



def test_cli_measurement_flag_routes(monkeypatch, tmp_path: Path):
    """--measurement는 execute_measurement_scan으로만 라우팅(거래 스캔 미호출), top_n 기본 30."""
    import stockbot.app.scan.scan_runner as sr

    calls: dict[str, object] = {}
    monkeypatch.setattr(sr, "load_env", lambda p: _isolated_settings(tmp_path))
    monkeypatch.setattr(sr.TraderEnvGuard, "check", staticmethod(lambda s: None))
    monkeypatch.setattr(sr, "_runner_is_live", lambda s: None)  # 러너 미가동(테스트 결정성)
    monkeypatch.setattr(
        sr, "execute_measurement_scan",
        lambda settings, *, market, top_n: calls.update(market=market, top_n=top_n),
    )
    def _boom(*a, **k):
        raise AssertionError("execute_live_scan must not run under --measurement")
    monkeypatch.setattr(sr, "execute_live_scan", _boom)

    rc = sr.main(["--env-file", str(tmp_path / "x.env"), "--measurement"])
    assert rc == 0
    assert calls == {"market": "KR", "top_n": 30}


def _write_heartbeat(state_dir: Path, loop: str, *, status: str, age_sec: float) -> None:
    """러너 heartbeat 파일을 실제 스키마로 기록(테스트 유틸). age_sec 만큼 과거의 at_utc 를 찍는다."""
    from datetime import timedelta

    from stockbot.app.runtime.heartbeat import heartbeat_path
    from stockbot.shared.utils.atomic_json import write_json
    from stockbot.shared.utils.time_utils import utc_now

    at = (utc_now() - timedelta(seconds=age_sec)).isoformat()
    write_json(
        heartbeat_path(state_dir, loop),
        {"loop": loop, "status": status, "tick": 1, "pid": 999, "env": "paper", "at_utc": at},
    )


def _run_cli_with_runner(monkeypatch, tmp_path: Path, argv_extra: list[str]) -> tuple[int, dict]:
    """--measurement 경로로 CLI 를 돌리되, DATA_STATE_DIR=tmp_path 로 heartbeat 게이트를 실측한다."""
    import stockbot.app.scan.scan_runner as sr

    calls: dict[str, object] = {}
    state_dir = tmp_path / "state"
    state_dir.mkdir(exist_ok=True)
    monkeypatch.setattr(sr, "load_env", lambda p: Settings({"DATA_STATE_DIR": str(state_dir)}, "test"))
    monkeypatch.setattr(sr.TraderEnvGuard, "check", staticmethod(lambda s: None))
    monkeypatch.setattr(
        sr, "execute_measurement_scan",
        lambda settings, *, market, top_n: calls.update(ran=True, market=market, top_n=top_n),
    )
    rc = sr.main(["--env-file", str(tmp_path / "x.env"), "--measurement", *argv_extra])
    return rc, calls


def test_cli_blocked_when_runner_heartbeat_fresh(monkeypatch, tmp_path: Path):
    """러너 heartbeat 가 신선(running·최근)하면 CLI 는 exit 2 로 거부하고 스캔을 돌리지 않는다."""
    _write_heartbeat(tmp_path / "state", "observe", status="running", age_sec=5.0)
    rc, calls = _run_cli_with_runner(monkeypatch, tmp_path, [])
    assert rc == 2
    assert calls == {}  # execute_measurement_scan 미호출


def test_cli_passes_when_runner_heartbeat_stale(monkeypatch, tmp_path: Path):
    """stale heartbeat(크래시로 running 인 채 나이 초과)는 '가동 중' 이 아니다 → 통과."""
    _write_heartbeat(tmp_path / "state", "observe", status="running", age_sec=3600.0)
    rc, calls = _run_cli_with_runner(monkeypatch, tmp_path, [])
    assert rc == 0
    assert calls.get("ran") is True


def test_cli_passes_when_no_heartbeat(monkeypatch, tmp_path: Path):
    """heartbeat 부재(러너 미기동)면 통과."""
    rc, calls = _run_cli_with_runner(monkeypatch, tmp_path, [])
    assert rc == 0
    assert calls.get("ran") is True


def test_cli_force_overrides_fresh_heartbeat(monkeypatch, tmp_path: Path):
    """--force 는 신선한 heartbeat 에도 강행한다(owner 수동 판단)."""
    _write_heartbeat(tmp_path / "state", "order", status="running", age_sec=5.0)
    rc, calls = _run_cli_with_runner(monkeypatch, tmp_path, ["--force"])
    assert rc == 0
    assert calls.get("ran") is True


def test_soft_providers_share_injected_quote_client(tmp_path: Path):
    """P2-5: fundamentals/credit/status 빌더가 주입된 client를 그대로 재사용한다.

    (이전엔 빌더마다 build_quote_client를 호출해 client별 KisRateLimiter가 생겨
    P2-4 '프로세스당 하나의 스로틀'이 스캐너 안에서 단편화됐다 — Codex 적발.)
    """
    import stockbot.app.scan.scan_runner as sr


    class _StubClient:
        class _Cfg:
            class _Tr:
                price = "FHKST01010100"

            tr_ids = _Tr()

        config = _Cfg()

        def query(self, **kw):  # pragma: no cover - shape only
            return {}

    stub = _StubClient()
    empty = Settings({}, "test")  # KIS 키 없음 — 주입 없으면 전부 None이 되는 환경
    fund = sr.build_fundamentals_provider(empty, client=stub)
    credit = sr.build_credit_provider(empty, client=stub)
    status = sr.build_status_provider(empty, client=stub)
    assert fund is not None and credit is not None and status is not None
    # 키 없는 standalone 경로는 여전히 soft-None(기존 동작 보존)
    assert sr.build_status_provider(empty) is None


def test_fundamentals_builder_wraps_kis_with_pit_dart_bundle(tmp_path: Path):
    import stockbot.app.scan.scan_runner as sr
    from stockbot.markets.kr.sources.dart_piotroski_provider import DartPiotroskiProvider

    class _StubClient:
        def query(self, **kw):
            return {}

    settings = Settings({
        "DART_API_KEY": "secret",
        "DATA_OBSERVE_DIR": str(tmp_path / "observe"),
    }, "test")

    provider = sr.build_fundamentals_provider(
        settings, client=_StubClient(), as_of_yyyymmdd="20260730"
    )

    assert isinstance(provider, DartPiotroskiProvider)


# --------------------------------------------------------------------------
# S2-c: 워치리스트 스토어/정책 러너 배선 (production 활성)
# --------------------------------------------------------------------------


def test_run_scan_once_threads_watchlist_store_seed_and_curation(tmp_path: Path):
    """run_scan_once 가 watchlist_store/policy 를 run_scan 에 전달 → seed 합류 + 큐레이션 갱신."""
    import inspect

    from stockbot.scenario.watchlist import (
        WATCHLIST_SEED_TAG,
        WatchlistCurationStore,
        add_registration,
    )
    from stockbot.shared.paths import watchlist_path

    store = WatchlistCurationStore(watchlist_path(tmp_path))
    store.save(add_registration({}, "SEED", "manual", "t", on_date=TDATE))
    provider = _FakeProvider({
        "005930": _bar("005930"),
        "SEED": _bar("SEED", market_cap_krw=1_000_000_000),  # 필터 탈락 → seed
    })
    rep = run_scan_once(
        provider, market="KR", scan_mode="CLOSE", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "cand", reject_dir=tmp_path / "rej",
        watchlist_store=store,
    )
    by_sym = {c["symbol"]: c for c in read_json(rep.path)["candidates"]}
    assert WATCHLIST_SEED_TAG in by_sym["SEED"]["engine_votes"]   # seed 배선 관통
    assert store.path.exists()                                    # 큐레이션 훅 실행
    # 구조 방어(Q6): 측정 스캔 진입점은 watchlist_store 파라미터 자체가 없어 seed/curate 불가.
    from stockbot.app.scan.scan_runner import run_measurement_scan_once
    assert "watchlist_store" not in inspect.signature(run_measurement_scan_once).parameters


# ── 섹터 RS 스냅샷 영속(_export_sector_rs_snapshot — 대시보드 섹터 우세 보드 소스) ─────────


def test_export_sector_rs_snapshot_writes_v1_payload(tmp_path):
    import json as _json

    from stockbot.app.scan.scan_runner import _export_sector_rs_snapshot
    from stockbot.market_data.sector_rs import SectorMemberReturn, SectorRsLookup
    from stockbot.shared.paths import sector_rs_snapshot_path

    members = [
        SectorMemberReturn(symbol=f"S{i}{j}", sector=f"섹터{i}", market_cap_krw=1e9,
                           return_pct=float(i))
        for i in range(1, 5) for j in range(3)
    ]
    lookup = SectorRsLookup(members)
    _export_sector_rs_snapshot(
        lookup, market="KR", ref_yyyymmdd="20260710",
        asof_iso="2026-07-12T00:00:00+00:00", observe_root=str(tmp_path),
    )
    doc = _json.loads(
        sector_rs_snapshot_path(tmp_path, market="KR").read_text(encoding="utf-8")
    )
    assert doc["schema_version"] == "sector_rs.v1"
    assert doc["market"] == "KR" and doc["ref_date"] == "20260710"
    sectors = doc["sectors"]
    assert len(sectors) == 4
    assert sectors[0]["rank"] == 1  # rank 오름차순(1 = 최강 RS)
    assert {"sector", "rs_pct", "rank", "member_count", "is_leading", "is_lagging"} <= set(sectors[0])


def test_export_sector_rs_snapshot_noop_without_accessor(tmp_path):
    from stockbot.app.scan.scan_runner import _export_sector_rs_snapshot
    from stockbot.shared.paths import sector_rs_snapshot_path

    class _BareProvider:  # provider seam 최소형(get_sector_rs 만) — duck-check no-op 경로
        def get_sector_rs(self, symbol):
            return None

    _export_sector_rs_snapshot(
        _BareProvider(), market="KR", ref_yyyymmdd="20260710",
        asof_iso="2026-07-12T00:00:00+00:00", observe_root=str(tmp_path),
    )
    assert not sector_rs_snapshot_path(tmp_path, market="KR").exists()


# --------------------------------------------------------------------------- #
# KRX MDC 이탈 회귀 락 (DK-18 S8-a · 2026-09-03 · owner 결정)
#
# 이 절의 의미는 **반전됐다**. 2026-07-21 실사고 이후 여기 있던 락은 "스캔 경로가 KRX MDC
# 로그인을 반드시 시도해야 한다"였다. KRX 계정이 CD007 로 잠기고 owner 가 "krx 완전히 빼고
# kis 로 대체"를 지시하면서, 이제 락은 **"스캔이 KRX 로그인 없이 KIS 로 완결되고 로그인 호출이
# 0 이어야 한다"** 이다. 방향만 뒤집혔을 뿐 잠그는 대상(스캔 경로의 데이터 소스 배선)은 같다.
# --------------------------------------------------------------------------- #

def test_krx_login_module_is_gone_from_the_scan_path(tmp_path: Path, monkeypatch):
    """스캔 조립 경로에 KRX MDC 로그인 배선이 **존재하지 않는다**(S8 최종 purge).

    구 버전은 ``krx_session.authenticate_krx`` 를 monkeypatch 해 "호출 0" 을 셌다. 모듈 자체를
    삭제했으므로 이제 잠글 사실은 두 가지다: ①스캔 조립 두 진입점이 로그인 심볼을 들고 있지
    않다 ②로그인 모듈은 import 조차 되지 않는다(ModuleNotFoundError).
    """
    import importlib

    from stockbot.app.scan import scan_orchestration

    for entry in (scan_orchestration.execute_live_scan,
                  scan_orchestration.execute_measurement_scan):
        monkeypatch.setattr(
            scan_orchestration, "market_trading_date",
            lambda *a, **k: (_ for _ in ()).throw(RuntimeError("stop-early")),
        )
        with pytest.raises(RuntimeError, match="stop-early"):
            entry(_isolated_settings(tmp_path))

    assert not hasattr(scan_orchestration, "authenticate_krx")
    with pytest.raises(ModuleNotFoundError):
        importlib.import_module("stockbot.markets.kr.sources.krx_session")


def test_short_interest_is_omitted_with_an_explicit_reason(caplog, tmp_path):
    """공매도 **잔고** 축이 빠질 때는 **사유가 반드시 로그로 남는다**(조용한 None 금지).

    W11-C 로 소스는 되살아났지만(사람이 KRX MDC 세션으로 받아 인박스에 넣는 CSV) 원장이 아직
    없거나 수집이 정체되면 여전히 omit 이고, 그 사실이 ``SHORT_INTEREST_<state>`` 로 남아야 한다.
    조립 경계도 분리돼 있다 — 잔고는 KIS 소스가 아니므로 수급 빌더의 소관이 아니다.
    """
    import logging

    from stockbot.app.scan import scan_orchestration

    with caplog.at_level(logging.WARNING):
        supply = scan_orchestration._build_supply_flow_provider_or_none(
            Settings({}, "test"), client=None
        )
    assert supply is None
    # 수급 빌더는 더 이상 잔고 사유를 말하지 않는다(소관 분리 — 사유의 소유자가 둘이면 어긋난다).
    assert not any(
        str(getattr(rec, "reason", "")).startswith("SHORT_INTEREST_") for rec in caplog.records
    )

    caplog.clear()
    with caplog.at_level(logging.WARNING):
        short = scan_orchestration._build_short_balance_provider_or_none(
            Settings({"DATA_STATE_DIR": str(tmp_path / "state")}, "test"),
            market="KR",
            trading_date="2026-09-04",
        )
    assert short is None
    assert any(
        getattr(rec, "reason", None) == "SHORT_INTEREST_UNSUPPORTED" for rec in caplog.records
    )
    # KIS 공매도 *거래량*을 잔고 자리에 끼워 넣는 구 seam 은 여전히 부재여야 한다(등가 아님).
    assert not hasattr(scan_orchestration, "_build_krx_flow_providers")


def test_live_bar_provider_delegates_to_kis_builder_with_shared_client(monkeypatch):
    """조립 경계는 공유 quote client 를 그대로 물려 KIS 일봉 빌더에 위임한다(2차 client 생성 0)."""
    from stockbot.app.scan import scan_orchestration

    sentinel = object()
    client = object()
    seen: dict[str, object] = {}

    def _fake_builder(_settings, market="KR", *, client=None, today_yyyymmdd=None):
        seen.update(market=market, client=client, today=today_yyyymmdd)
        return sentinel

    monkeypatch.setattr(scan_orchestration, "build_live_provider", _fake_builder)
    assert scan_orchestration._build_live_bar_provider(
        Settings({}, "test"), "KR", client=client, today_yyyymmdd="20260903"
    ) is sentinel
    assert seen == {"market": "KR", "client": client, "today": "20260903"}


# --------------------------------------------------------------------------
# SH-8.12 배선 통합: KIS provider 3종이 **실제 소비 경로에 연결됐는지** 고정한다.
#
# 이 저장소의 반복 실사고 = "생산자를 만들어 놓고 소비자를 재배선하지 않아 봇이 죽은 소스를 계속
# 읽었다". 그래서 아래 테스트의 판정 기준은 "provider 가 존재하는가"가 아니라 **"프로덕션 조립
# 경로가 그것을 실제로 호출하는가"** 다. 테스트에서만 손으로 조립한 가짜 배선은 이 갭을 못 잡는다.
# --------------------------------------------------------------------------


class _StubQuoteClient:
    """KisReadOnlyClient.query 만 흉내내는 stub(네트워크 0). tr_id 별 payload 를 돌려준다."""

    def __init__(self, payloads: dict[str, object] | None = None) -> None:
        self._payloads = payloads or {}
        self.calls: list[tuple[str, dict]] = []

    def query(self, *, tr_id: str, path: str, params: dict) -> object:
        del path
        self.calls.append((tr_id, dict(params)))
        return self._payloads.get(tr_id, {})


def test_build_supply_flow_provider_is_kis_only(tmp_path: Path):
    """프로덕션 빌더가 KIS 단일 provider 를 조립하고, 그 provider 가 KIS TR 을 실제로 호출한다.

    RD-8.9: KRX MDC 폴백을 제거했으므로 조립 결과에 KRX 경로가 남아 있으면 안 된다.
    """
    from stockbot.app.scan.live_providers import build_supply_flow_provider
    from stockbot.markets.kr.sources.kis_supply_short_providers import (
        INVESTOR_TR_ID,
        KisSupplyFlowProvider,
    )

    client = _StubQuoteClient({
        INVESTOR_TR_ID: {"output": [
            {"stck_bsop_date": "20260601", "frgn_ntby_tr_pbmn": "1000",
             "orgn_ntby_tr_pbmn": "-500"},
        ]},
    })
    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    provider = build_supply_flow_provider(settings, client=client)

    assert isinstance(provider, KisSupplyFlowProvider)
    rows = provider.get_investor_flows("005930", TDATE)
    assert [tr for tr, _ in client.calls] == [INVESTOR_TR_ID]   # 유일 소스 = KIS
    assert [r.foreign_net for r in rows] == [1000.0]
    peeked = provider.peek_investor_flows("005930", TDATE)
    assert peeked is not None and peeked[1] == "kis"            # 계보가 KIS 로 남는다


def test_build_supply_flow_provider_omits_without_kis_credentials(tmp_path: Path):
    """KIS 자격증명 부재 = provider None(정직 실패) — KRX 폴백으로 몰래 강등하지 않는다."""
    from stockbot.app.scan.live_providers import build_supply_flow_provider

    provider = build_supply_flow_provider(
        Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), client=None
    )
    assert provider is None


def test_flow_provider_assembly_keeps_supply_on_kis_and_omits_short_balance(tmp_path: Path):
    """조립 경계가 client 를 수급에 흘리고, 공매도 **잔고**는 provider 자체를 만들지 않는다.

    DK-18 S8: 잔고의 유일 소스였던 KRX MDC 를 폐기했다. KIS ``daily-short-sale`` 은 공매도
    *거래량*이라 잔고의 대체재가 아니다 — 끼워 넣으면 'compute_short_signal 의 급감=커버=
    스퀴즈' 해석이 조용히 거짓이 된다. 그래서 대체하지 않고 사유와 함께 omit 한다.
    """
    from stockbot.app.scan import scan_orchestration
    from stockbot.markets.kr.sources.kis_supply_short_providers import KisSupplyFlowProvider

    settings = Settings({"DATA_STATE_DIR": str(tmp_path)}, "test")

    supply = scan_orchestration._build_supply_flow_provider_or_none(
        settings, client=_StubQuoteClient()
    )
    assert isinstance(supply, KisSupplyFlowProvider)

    # KIS client 가 없으면 수급도 omit(KRX 폴백 부활 금지 · RD-8.9).
    assert scan_orchestration._build_supply_flow_provider_or_none(settings, client=None) is None
    # 잔고 provider 빌더는 존재하지 않는다(소스 부재를 seam 으로 위장하지 않는다).
    from stockbot.app.scan import live_providers as lp

    assert not hasattr(lp, "build_short_interest_provider")


def test_realtime_rank_seed_is_intraday_only_and_uses_shared_client():
    """실시간 순위 seed 는 INTRADAY_HOT·KR 에서만 2콜을 쓴다(완료봉 프로파일과 시간 기준이 다름)."""
    from stockbot.app.scan import scan_orchestration
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.sources.kis_ranking import (
        FLUCTUATION_RANK_TR_ID,
        VOLUME_RANK_TR_ID,
    )

    client = _StubQuoteClient({
        VOLUME_RANK_TR_ID: {"output": [{"mksc_shrn_iscd": "252670"}]},
        FLUCTUATION_RANK_TR_ID: {"output": [{"stck_shrn_iscd": "303030"}]},
    })
    seeds = scan_orchestration._build_realtime_seed_symbols(
        client, profile=ScanProfile.INTRADAY_HOT, market="KR"
    )
    assert seeds == frozenset({"252670", "303030"})
    assert sorted(tr for tr, _ in client.calls) == sorted(
        [VOLUME_RANK_TR_ID, FLUCTUATION_RANK_TR_ID]
    )

    # daily profile·비KR·client 부재에서는 1콜도 쓰지 않는다.
    for profile, market, cli in (
        (ScanProfile.PREMARKET_DAILY, "KR", _StubQuoteClient()),
        (ScanProfile.CLOSE_REVIEW, "KR", _StubQuoteClient()),
        (ScanProfile.INTRADAY_HOT, "US", _StubQuoteClient()),
        (ScanProfile.INTRADAY_HOT, "KR", None),
    ):
        assert scan_orchestration._build_realtime_seed_symbols(
            cli, profile=profile, market=market
        ) == frozenset()
        if cli is not None:
            assert cli.calls == []


def test_run_scan_once_threads_realtime_seed_without_polluting_measurement(tmp_path: Path):
    """run_scan_once 가 realtime seed 를 run_scan 에 전달 → REALTIME_SEED 태그로 후보 파일 합류.

    동시에 **계보 정직성**을 고정한다: 실시간 순위 seed 는 워치리스트 태그를 참칭하지 않는다
    (참칭하면 scenario_intake 의 lane 축이 "워치리스트에 등록된 적 없는 종목"을 watchlist 로 보고한다).
    """
    from stockbot.scenario.watchlist import REALTIME_SEED_TAG, WATCHLIST_SEED_TAG

    provider = _FakeProvider({
        "005930": _bar("005930"),
        "HOT": _bar("HOT", market_cap_krw=1_000_000_000),  # universe 필터 탈락 → seed 로만 합류
    })
    rep = run_scan_once(
        provider, market="KR", scan_mode="CLOSE", trading_date=TDATE, now_iso=NOW_ISO,
        output_dir=tmp_path / "cand", reject_dir=tmp_path / "rej",
        realtime_seed_symbols=frozenset({"HOT"}),
    )
    by_sym = {c["symbol"]: c for c in read_json(rep.path)["candidates"]}
    assert REALTIME_SEED_TAG in by_sym["HOT"]["engine_votes"]        # seed 배선 관통
    assert WATCHLIST_SEED_TAG not in by_sym["HOT"]["engine_votes"]   # 워치리스트 계보 참칭 금지
    assert REALTIME_SEED_TAG not in by_sym["005930"]["engine_votes"]  # universe 경로엔 미부착


def test_realtime_seed_leaves_universe_measurement_population_untouched(tmp_path: Path):
    """**측정 무결 불변식**: seed 를 켜도 universe-origin 모집단이 한 글자도 바뀌지 않는다.

    이것이 순위 TR 을 universe/breadth 대체가 아니라 seed 로만 쓰는 이유의 실행가능한 증거다 —
    등락률 상위 30 표본이 모집단에 섞이면 시장 통계(breadth·태그 edge)가 조용히 거짓이 된다
    (수치 근거 = tests/unit/test_kis_ranking.py::TestBreadthReplacementIsUnsafe).
    seed 유무로 두 번 스캔해 universe 후보·reject 기록을 직접 대조한다(소스 문자열 검사 아님).
    """
    from stockbot.scenario.watchlist import REALTIME_SEED_TAG

    def _scan(tag: str, seeds: frozenset[str]):
        provider = _FakeProvider({
            "005930": _bar("005930"),
            "HOT": _bar("HOT", market_cap_krw=1_000_000_000),
        })
        rep = run_scan_once(
            provider, market="KR", scan_mode="CLOSE", trading_date=TDATE, now_iso=NOW_ISO,
            output_dir=tmp_path / f"cand_{tag}", reject_dir=tmp_path / f"rej_{tag}",
            realtime_seed_symbols=seeds,
        )
        cands = read_json(rep.path)["candidates"]
        universe_rows = [c for c in cands if REALTIME_SEED_TAG not in c["engine_votes"]]
        reject_path = tmp_path / f"rej_{tag}" / f"KR_{TDATE}.jsonl"
        rejects = read_jsonl(reject_path) if reject_path.exists() else []
        return universe_rows, sorted(r.get("symbol", "") for r in rejects)

    base_rows, base_rejects = _scan("off", frozenset())
    seeded_rows, seeded_rejects = _scan("on", frozenset({"HOT"}))

    assert [r["symbol"] for r in seeded_rows] == [r["symbol"] for r in base_rows]
    assert [r["rank"] for r in seeded_rows] == [r["rank"] for r in base_rows]
    assert [r["engine_votes"] for r in seeded_rows] == [r["engine_votes"] for r in base_rows]
    # reject 모집단(universe 필터 판정)도 불변 — seed 는 universe 평가에 관여하지 않는다.
    assert seeded_rejects == base_rejects


def test_every_observability_capable_provider_has_a_systemic_failure_backstop():
    """**결함 클래스 가드**: ``had_systemic_failure`` 를 계산하는 provider 는 전부 소비자가 있어야 한다.

    이 저장소의 반복 실사고 = provider 가 전멸 신호를 계산하는데 **읽는 쪽이 없어** candidate 파일이
    "태그 없이 정상 스캔"처럼 남는 것(foreign_member 2026-07-20 · supply/short 2026-07-22).
    개별 축을 하나씩 고치면 다음 축에서 또 터지므로 클래스로 잠근다 — 새 축을 추가하면서 back-stop 을
    빠뜨리면 이 테스트가 실패한다.

    ⚠️ 이 테스트가 증명하는 것은 "back-stop 배선의 존재"지 로그 문구가 아니다(로그 발화 자체는
    provider 쪽 ``had_systemic_failure`` 단위 테스트가 각 파일에서 이미 고정한다).
    """
    import inspect
    import re

    from stockbot.app.scan import scan_orchestration

    src = inspect.getsource(scan_orchestration.execute_live_scan)
    backstopped = set(re.findall(r"(\w+),\s*\"had_systemic_failure\"", src))

    # 스캔에 조립되며 전멸 flag 를 노출하는 축 전부(providers 중 had_systemic_failure 보유 모듈 기준).
    # DK-18 S8: ``short_provider`` 는 목록에서 빠졌다 — back-stop 이 사라진 게 아니라 **provider
    # 자체가 없어졌다**(공매도 잔고 소스 부재 · 조립 지점이 매 스캔 사유를 로그로 남긴다).
    # 소스가 생겨 provider 가 부활하면 여기 다시 넣어야 back-stop 없이 통과하지 못한다.
    expected = {
        "status_provider", "intraday_provider", "order_book_provider", "broker_provider",
        "foreign_member_provider", "credit_provider", "supply_provider",
    }
    missing = expected - backstopped
    assert not missing, f"전멸 신호를 계산하는데 소비자가 없는 축: {sorted(missing)}"


def test_rs_universe_failure_reaches_the_candidate_file_evidence(tmp_path: Path, monkeypatch):
    """RS 유니버스 결손 사유가 **후보 파일** ``scan_run_evidence.providers`` 까지 간다.

    실사고(2026-09-02): RS 맵이 통째로 비어 RS_LEADER 발화가 0 이었는데 후보 파일에는 아무
    흔적이 없어(로그 1줄뿐) 검색식 5종이 조용히 전멸한 원인을 파일에서 볼 수 없었다.
    """
    import stockbot.app.scan.scan_orchestration as sr
    from stockbot.markets.kr.calendar.market_session import ScanProfile
    from stockbot.markets.kr.scan_profile import CAP_DAILY_BARS
    from stockbot.markets.kr.sources.krx_rs_provider import KrxRsRatingProvider

    settings = _isolated_settings(tmp_path)

    class _Daily:
        name = "kis_daily@membership=20260903"
        capabilities = frozenset({CAP_DAILY_BARS})
        latest_completed_date = "2026-06-05"

        def probe_latest_snapshot(self):
            return None

        def get_universe_bars(self, market, trading_date):
            return {"005930": _bar("005930", trading_date="2026-06-05")}

        def get_daily_history(self, symbol, trading_date):
            return None

    def _broken_universe(_date, _mkt):
        raise ValueError("None of [Index(['종가','시가총액','거래량','거래대금'])] are in the [columns]")

    monkeypatch.setattr(sr, "_shared_quote_client_or_none", lambda _s: object())
    monkeypatch.setattr(sr, "_build_live_bar_provider", lambda *_a, **_kw: _Daily())
    monkeypatch.setattr(sr, "build_sector_rs_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_market_ohlcv_cache", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_factor_momentum_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_market_breadth_provider", lambda **_kw: None)
    monkeypatch.setattr(sr, "build_news_provider", lambda _s: None)
    monkeypatch.setattr(sr, "build_status_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_fundamentals_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_disclosure_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(sr, "build_credit_provider", lambda *_a, **_kw: None)
    monkeypatch.setattr(
        sr, "build_rs_rating_provider",
        lambda _s, *, latest_completed_date, market="KR", ohlcv_cache=None, universe_fetch=None:
            KrxRsRatingProvider(
                latest_completed_date, top_n=10, market=market,
                universe_fetch=_broken_universe,
                history_fetch=lambda a, b, c: (),
            ),
    )

    report = sr.execute_live_scan(
        settings, profile=ScanProfile.PREMARKET_DAILY, capture_rejects=False,
        now_iso="2026-06-08T00:00:00+00:00",
    )

    payload = read_json(report.path)
    sources = {p["source"]: p for p in payload["scan_run_evidence"]["providers"]}
    assert "rs_rating" in sources, "RS 결손 사유가 후보 파일에 없다(조용한 폴백 회귀)"
    assert sources["rs_rating"]["error_code"] == "RS_UNIVERSE_UNAVAILABLE"
    assert sources["rs_rating"]["health"] == "BROKEN"
