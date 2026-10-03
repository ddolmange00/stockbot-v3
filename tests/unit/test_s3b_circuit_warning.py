"""S3-b 서킷·안전 — `STRATEGY.md` §8 "차단 vs 경고" 계약 테스트.

STR-5  누적 DD = 차단이 아니라 **경고 + 사이징 0.5× + 회고 의제 원장**
STR-5  일손실 = 당일 신규 진입 정지(유지) + kill auto-trip 의 **다음 거래일 개장 자동 해제**
STR-15 kill/일손실 발동 시 미체결 BUY 전량 취소 + 취소 확인 전 상태 전이 금지
STR-15 시세 stale 5/15/30분 단계 보호
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path

import pytest

from stockbot.risk.kill_switch import KillSwitch, read_active, release_at_market_open
from stockbot.risk.models import HardBlockCode, PortfolioState, RiskContext
from stockbot.risk.review_agenda import (
    REVIEW_AGENDA_KINDS,
    ReviewAgendaLedger,
    ReviewAgendaRecord,
)
from stockbot.risk.risk_engine import RiskEngine, RiskParams
from stockbot.risk.stale_guard import (
    STALE_ALERT_MINUTES,
    STALE_ENTRY_FREEZE_MINUTES,
    STALE_WARN_MINUTES,
    StaleStage,
    stale_stage,
)
from stockbot.shared.contracts.operator_control import kill_active_from_state
from stockbot.shared.quant.risk_sizer import SizeMultInputs, final_size_multiplier

ENGINE = RiskEngine()


def _portfolio(**kw) -> PortfolioState:
    base = {
        "kill_switch_active": False,
        "daily_pnl_pct": 0.0,
        "open_symbols": frozenset(),
        "account_equity": 10_000_000.0,
        "data_quality_status": "OK",
    }
    base.update(kw)
    return PortfolioState(**base)


def _ctx(**kw) -> RiskContext:
    base = {
        "symbol": "005930",
        "proposed_price": 70_000.0,
        "proposed_stop_loss": 68_000.0,
        "proposed_qty": 10,
        "current_spread_pct": 0.1,
        "volume_ratio": 1.5,
        "candidate_risk_flags": (),
        "rsi_14": None,
        "is_mtf_aligned": True,
        "sector_score": 70.0,
    }
    base.update(kw)
    return RiskContext(**base)


# ── STR-5 ① 누적 DD 경고화 ────────────────────────────────────────────────────────


def test_cumulative_drawdown_is_not_an_entry_block_axis_at_all():
    """DD 는 RiskEngine 의 **입력에서 사라졌다** — "12% 를 넣었는데 통과"가 아니라 넣을 자리가 없다.

    구 도크스트링은 "DD 12%" 라고 썼지만 ``_portfolio()`` 에는 DD 필드가 존재하지 않아 표현
    불가능한 시나리오를 주장했다(거짓위안). 실제 검증 대상은 **축의 부재** 셋이다."""
    result = ENGINE.evaluate(_ctx(), _portfolio())
    assert result.allowed is True
    assert result.hard_block is None
    # 어휘 자체가 사라졌다 — 차단 코드로 되살아나면 이 단언이 깨진다.
    assert not hasattr(HardBlockCode, "CUMULATIVE_DRAWDOWN_LIMIT_REACHED")
    assert "cumulative_drawdown_pct" not in PortfolioState.__dataclass_fields__


def test_cumulative_drawdown_downsizes_instead_of_blocking():
    """차단 대신 사이징 0.5×(`final_size_multiplier` dd 축) — STRATEGY §8."""
    _mult, breakdown = final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=12.0))
    assert breakdown["drawdown_mult"] == 0.5


def test_portfolio_state_has_no_drawdown_axis():
    """DD 는 더 이상 RiskEngine 입력이 아니다(사이징·경고 축으로 이동)."""
    with pytest.raises(TypeError):
        PortfolioState(
            kill_switch_active=False,
            daily_pnl_pct=0.0,
            open_symbols=frozenset(),
            account_equity=1.0,
            data_quality_status="OK",
            cumulative_drawdown_pct=12.0,
        )


def test_review_agenda_ledger_records_one_episode_per_breach(tmp_path: Path):
    """경고는 회고 의제 원장에 **에피소드 1회**만 쌓인다(연속 틱 dedup)."""
    ledger = ReviewAgendaLedger(tmp_path)
    rec = ReviewAgendaRecord(
        kind="cumulative_drawdown", source="order", value_pct=12.0, limit_pct=8.0,
        trading_date="2026-09-15", detail="drawdown 12.00% >= 8.00%",
    )
    assert ledger.record_once(rec) is True
    assert ledger.record_once(rec) is False          # 같은 에피소드 = 중복 기록 없음
    ledger.clear("cumulative_drawdown")              # 해소
    assert ledger.record_once(rec) is True           # 재발 = 새 에피소드

    rows = [
        json.loads(line)
        for p in sorted(tmp_path.glob("review_agenda-*.jsonl"))
        for line in p.read_text(encoding="utf-8").splitlines()
        if line.strip()
    ]
    assert len(rows) == 2
    assert rows[0]["kind"] == "cumulative_drawdown"
    assert rows[0]["schema_version"] == "review_agenda.v1"
    assert rows[0]["source"] == "order"
    # §8 자본보존 2종 + §7-2 실적 당일 재평가(STR-10, 캘린더 사건). 이 밖은 fail-loud.
    assert set(REVIEW_AGENDA_KINDS) == {
        "cumulative_drawdown", "daily_loss", "earnings_review",
    }


def test_review_agenda_rejects_unknown_kind():
    with pytest.raises(ValueError, match="kind"):
        ReviewAgendaRecord(
            kind="whatever", source="order", value_pct=1.0, limit_pct=2.0,
            trading_date="2026-09-15",
        )


# ── STR-5 ② 일손실 = 당일 차단 + 다음 거래일 자동 해제 ────────────────────────────


def test_daily_loss_still_hard_blocks():
    result = ENGINE.evaluate(_ctx(), _portfolio(daily_pnl_pct=-2.5))
    assert result.hard_block == HardBlockCode.DAILY_LOSS_LIMIT_REACHED


def test_release_stamp_is_the_next_session_open_not_midnight(tmp_path: Path):
    """자동 해제 스탬프 = 다음 거래일 **개장 시각**(UTC). KR 09:00 KST · US 09:30 ET.

    구 계약(KR 달력일)은 00:00 KST = 전날 11:00 ET 라, 같은 kill 파일을 교차 판독하는 US 레인이
    **미국 정규장 한가운데**에서 진입 동결이 풀렸다(safety-audit S3-6)."""
    assert release_at_market_open("KR", "2026-09-16") == "2026-09-16T00:00:00+00:00"
    assert release_at_market_open("US", "2026-09-16") == "2026-09-16T13:30:00+00:00"
    assert release_at_market_open("KR", "not-a-date") is None   # 날짜 미상 = 스탬프 없음(무기한)


def test_auto_tripped_kill_releases_at_the_next_session_open(tmp_path: Path):
    """``auto_release_at`` 시각이 지나면 kill 은 inactive — 그 전 창은 ACTIVE 유지."""
    path = tmp_path / "kill_switch.json"
    release_at = release_at_market_open("KR", "2026-09-16")
    KillSwitch(path).activate("auto:daily_loss_breach(-2.5%)", auto_release_at=release_at)

    payload = json.loads(path.read_text(encoding="utf-8"))
    assert payload["active"] is True and payload["auto_release_at"] == release_at

    # 월요일 트립 → 화요일 00:00 KST(= 월요일 15:00 UTC)는 **아직** 정지: US 정규장 도중 해제 금지.
    mon_us_session = datetime(2026, 9, 15, 15, 0, tzinfo=UTC)
    assert KillSwitch(path, now=mon_us_session).is_active() is True
    assert KillSwitch(path, now=datetime(2026, 9, 15, 23, 59, tzinfo=UTC)).is_active() is True
    assert KillSwitch(path, now=datetime(2026, 9, 16, 0, 0, tzinfo=UTC)).is_active() is False
    assert read_active(path, now=datetime(2026, 9, 16, 0, 0, tzinfo=UTC)) is False


def test_manual_kill_never_auto_releases(tmp_path: Path):
    path = tmp_path / "kill_switch.json"
    KillSwitch(path).activate("manual: owner")
    assert "auto_release_at" not in json.loads(path.read_text(encoding="utf-8"))
    assert KillSwitch(path, now=datetime(2031, 1, 1, tzinfo=UTC)).is_active() is True


def test_malformed_auto_release_fails_safe_active(tmp_path: Path):
    path = tmp_path / "kill_switch.json"
    path.write_text(
        json.dumps({"active": True, "auto_release_at": "not-a-date"}), encoding="utf-8"
    )
    assert KillSwitch(path, now=datetime(2031, 1, 1, tzinfo=UTC)).is_active() is True


def test_dashboard_badge_follows_the_same_auto_release_verdict(tmp_path: Path):
    """표면(데스크 kill 배지)이 자동 해제를 **모르면** 이미 풀린 kill 을 영구히 ACTIVE 로 말한다
    (safety-audit S2-1). 판정식 SSOT = ``shared.contracts.operator_control``."""
    payload = {"active": True, "auto_release_at": release_at_market_open("KR", "2026-09-16")}
    before = datetime(2026, 9, 15, 15, 0, tzinfo=UTC)
    after = datetime(2026, 9, 16, 0, 0, tzinfo=UTC)
    assert kill_active_from_state(payload, file_exists=True, now=before) is True
    assert kill_active_from_state(payload, file_exists=True, now=after) is False
    # fail-safe 방향은 코어와 동일 — 손상 상태는 '동결'.
    assert kill_active_from_state({"active": "true"}, file_exists=True, now=after) is True
    assert kill_active_from_state(None, file_exists=False, now=after) is False


# ── STR-15 시세 stale 단계 보호 ───────────────────────────────────────────────────


def test_stale_stage_thresholds_match_strategy():
    assert (STALE_WARN_MINUTES, STALE_ENTRY_FREEZE_MINUTES, STALE_ALERT_MINUTES) == (5, 15, 30)
    assert stale_stage(0.0) is StaleStage.FRESH
    assert stale_stage(4.9) is StaleStage.FRESH
    assert stale_stage(5.0) is StaleStage.WARN
    assert stale_stage(14.9) is StaleStage.WARN
    assert stale_stage(15.0) is StaleStage.ENTRY_FROZEN
    assert stale_stage(20.0) is StaleStage.ENTRY_FROZEN
    assert stale_stage(30.0) is StaleStage.OPERATOR_ALERT


def test_stale_stage_blocks_entry_and_add_but_never_exit():
    frozen = stale_stage(20.0)
    assert frozen.blocks_entry is True      # 신규 진입 정지
    assert frozen.blocks_pyramiding is True  # 피라미딩 정지
    assert frozen.blocks_exit is False       # 보호 청산은 절대 막지 않는다
    assert stale_stage(35.0).needs_operator is True
    assert stale_stage(5.0).blocks_entry is False   # 경고 단계는 차단이 아니다
    assert stale_stage(5.0).warns is True


def test_stale_stage_unknown_age_fails_safe_entry_frozen():
    """관측 나이 미상(None/비유한) = 진입 동결(부재를 '신선'으로 강등 금지)."""
    assert stale_stage(None) is StaleStage.ENTRY_FROZEN
    assert stale_stage(float("nan")) is StaleStage.ENTRY_FROZEN


# ── STR-5 DD = 단일 규칙(차단 0 · 경계 하나) ────────────────────────────────────────


def test_drawdown_sizing_cut_uses_the_same_boundary_as_the_warning():
    """safety-audit S3-2: 경고·회고 의제는 ``dd >= 8.0``, 사이징 감쇠는 ``dd > 8.0`` 이었다 —
    정확히 8.00% 에서 텔레그램 경고와 원장 기록은 나는데 크기는 1.0× 였다. §8 은 한 숫자다."""
    from stockbot.risk.portfolio_gates import cumulative_drawdown_breached

    p = RiskParams()
    at_limit = p.cumulative_drawdown_limit_pct                      # 정확히 8.00%
    assert cumulative_drawdown_breached(at_limit, p.cumulative_drawdown_limit_pct) is True
    neutral_mult, _ = final_size_multiplier(SizeMultInputs(cumulative_drawdown_pct=0.0))
    at_mult, at_breakdown = final_size_multiplier(
        SizeMultInputs(cumulative_drawdown_pct=at_limit)
    )
    assert at_mult < neutral_mult                                    # 경계에서 이미 감쇠
    assert at_breakdown["drawdown_mult"] < 1.0
