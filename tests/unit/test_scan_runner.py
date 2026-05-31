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


def test_build_live_provider_fails_loud():
    """라이브 provider 미배선 → NotImplementedError(빈 스캔 자동화 dangling 금지)."""
    with pytest.raises(NotImplementedError):
        build_live_provider(Settings({}, "test"))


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
