"""scan_runner(장전 스캔 진입점) 테스트.

provider 주입형 run_scan_once는 네트워크 0으로 펀넬 + reject jsonl 영속을 검증.
라이브 provider(build_live_provider)는 월요일 배선이라 fail-loud 확인만.
"""
from __future__ import annotations

from pathlib import Path

import pytest

from common.utils.atomic_json import read_json, read_jsonl
from common.utils.env_loader import Settings
from v3_discord.scan_runner import build_live_provider, run_scan_once
from v3_discord.scanner.models import BarData
from v3_discord.scanner.supply_flow import InvestorFlowDay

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


def test_build_live_provider_requires_krx_auth():
    """라이브 provider는 KRX authed 세션 선행 — creds 없는 Settings면 KrxAuthError(fail-loud).

    A-1: build_live_provider가 NotImplementedError stub → KRX provider 배선으로 전환됨.
    빈 스캔 dangling 대신, 인증 실패를 명시적으로 표면화(자격증명 미누출).
    """
    from v3_discord.scanner.krx_session import KrxAuthError

    with pytest.raises(KrxAuthError):
        build_live_provider(Settings({}, "test"))


def test_execute_live_scan_nxt_fails_fast_before_provider_build(tmp_path: Path):
    """SCAN-2 slice A: 비-runnable NXT profile은 **어떤 라이브 provider 조립보다 먼저**
    ScanProfileUnavailable로 fail-fast한다(not_runnable_reason 표면화).

    빈 Settings면 build_live_provider가 KrxAuthError를 낸다(위 테스트). NXT가 이제 minute_bars를
    요구(데이터는 있음)하므로, runnable 체크가 provider 조립보다 앞서지 않으면 KRX/KIS 인프라
    오류가 정직한 'slice B 미배선' 사유를 가린다(Codex MAJOR-1). 따라서 여기선 KrxAuthError가
    아니라 ScanProfileUnavailable이 나야 한다.
    """
    from common.market_data.market_session import ScanProfile
    from v3_discord.scan_runner import execute_live_scan
    from v3_discord.scanner.scan_profile import ScanProfileUnavailable

    settings = Settings({"SHARED_CANDIDATES_DIR": str(tmp_path / "c")}, "test")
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


def test_run_scan_once_reject_jsonl_preserves_gate_chain(tmp_path: Path):
    """reject jsonl이 gate chain 전체 보존(scout 미달 → 상류 PASS·미분리 NOT_EVALUATED)."""
    out = tmp_path / "c"
    rej = tmp_path / "r"
    provider = _FakeProvider({"WEAK": _bar("WEAK", rvol=1.0)})  # scout 미달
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

from common.market_data.daily_bar import DailyBar  # noqa: E402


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

from v3_discord.scan_runner import build_news_provider  # noqa: E402
from v3_discord.scanner.news_velocity import NewsArticleRow  # noqa: E402


class _FakeNewsProvider:
    """NOW_ISO 기준 최근 20건(1분 간격) → 3h 윈도우 default(threshold 5/h)서 surge."""

    def get_articles(self, symbol: str):
        base = datetime.fromisoformat(NOW_ISO)
        return [NewsArticleRow(pub_date=base - timedelta(minutes=m)) for m in range(20)]


def test_build_news_provider_returns_none_without_keys():
    assert build_news_provider(Settings({}, "test")) is None


def test_build_news_provider_with_keys():
    from v3_discord.scanner.naver_news import NaverNewsProvider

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
