"""R7-D5 — 일일 반사실(shadow) 다이제스트 (scripts/run_daily_digest.py).

build_digest(순수) + main() E2E(실 로직·mock 0): ShadowBook 이 counterfactual 파티션에 청산 trade 기록 →
main 이 당일 진입분 집계 → stdout 다이제스트. env-file 미지정 → stdout only(텔레그램 무접촉).
"""
from __future__ import annotations

from datetime import UTC, datetime

from scripts.run_daily_digest import build_digest, main
from trade.infra.runtime.shadow_lifecycle import ShadowBook
from trade.learn.measurement.shadow_trade_summary import (
    load_shadow_closed_trades,
    summarize_shadow_trades,
)
from trade.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from trade.shared.contracts.feed_models import PriceSnapshot

_NOW = datetime(2026, 6, 27, 1, 0, 0, tzinfo=UTC)


def _cand() -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
    )


def _snap(price: float) -> PriceSnapshot:
    return PriceSnapshot(symbol="005930", ts_iso="2026-06-27T01:00:00+00:00", price=price)


def _partition(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id="counterfactual-x")
    book.consider_entry(_cand(), _snap(72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(69000.0), now=_NOW)  # stop-out 전량 청산
    return log_dir


def test_build_digest_empty_is_honest():
    text = build_digest(summarize_shadow_trades([]), "2026-06-27", "거버너: 상태 파일 없음")
    assert "청산 0" in text
    # 빈 집합 = net 미완전 → gross fallback 라벨(구 "비용 미배선" 거짓 라벨 제거). net 을 사칭 안 함.
    assert "gross fallback(net 불완전)" in text
    assert "누적 net" not in text
    assert "거버너:" in text


def test_build_digest_net_present_shows_net_primary(tmp_path):
    """청산 1건(net 보유) → digest 가 net 주 기준·gross 병기, 거짓 "비용 미배선" 라벨 없음(F1)."""
    log_dir = _partition(tmp_path)
    summary = summarize_shadow_trades(load_shadow_closed_trades(log_dir))
    text = build_digest(summary, "2026-06-27", "거버너: kill=off")
    assert "평균 net R" in text
    assert "누적 net" in text and "gross" in text  # net 주 기준 + gross 병기
    assert "비용 미배선" not in text and "gross fallback" not in text
    text = build_digest(
        summarize_shadow_trades([]), "2026-06-27", "거버너: kill=off · auto-kill —"
    )
    assert "일일 요약 2026-06-27" in text


def test_main_stdout_only_no_env_file(tmp_path, capsys):
    _partition(tmp_path)
    rc = main([
        "--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-27",
    ])
    assert rc == 0
    out = capsys.readouterr().out
    assert "[SHADOW] 일일 요약 2026-06-27" in out
    assert "청산 1" in out
    assert "S01_orb" in out  # 전략별 라인(strategy_id)
    assert "거버너:" in out


def test_main_empty_partition_exit_zero(tmp_path, capsys):
    # trade_events 부재(휴장/무체결) → 빈 요약·exit 0
    rc = main(["--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "2026-06-27"])
    assert rc == 0
    assert "청산 0" in capsys.readouterr().out


def test_main_invalid_date_returns_2(tmp_path, capsys):
    rc = main(["--log-root", str(tmp_path), "--state-root", str(tmp_path), "--date", "nope"])
    assert rc == 2
