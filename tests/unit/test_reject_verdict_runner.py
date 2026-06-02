"""Track2 forward verdict 로더 + 실행기 테스트 (from_dict / 오염 가드 / EOD verdict).

검증:
- RejectRecord(+GateOutcome/UniverseBaseline) to_dict↔from_dict round-trip
- load_reject_records: clean cohort 채택 / 오염(git_sha·policy 불일치·unknown) fail-closed 제외
  / (scan_id, symbol) dedup / from_dict 실패 skip / expected_git_sha=unknown 거부
- run_eod_verdicts: forward provider → EOD verdict(MISSED/GOOD/UNKNOWN)
- KrxDailyForwardProvider: 정상 (high,low) / 빈·예외 fail-soft None
- _kst_trade_date: UTC reject_time → KST 거래일 경계
"""
from __future__ import annotations

import pandas as pd
import pytest

from common.utils.atomic_json import append_jsonl
from v3_discord.scanner.reject_tracker.loader import load_reject_records
from v3_discord.scanner.reject_tracker.models import (
    GATES_IN_ORDER,
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    UniverseBaseline,
    Verdict,
    VerdictParams,
)
from v3_discord.scanner.reject_tracker.verdict_runner import (
    KrxDailyForwardProvider,
    _kst_trade_date,
    run_eod_verdicts,
)

GOOD_SHA = "7d21a53cab12"
POLICY = "scout_score_v0"
# 08:30 KST = 전일 23:30 UTC → KST 거래일은 다음 UTC날짜. UTC→KST 변환 경계 검증용.
REF_T = "2026-06-01T23:30:00+00:00"  # = 2026-06-02 08:30 KST


def _chain(blocked: Gate) -> tuple[GateOutcome, ...]:
    outcomes = []
    for g in GATES_IN_ORDER:
        if g.order < blocked.order:
            outcomes.append(GateOutcome(g, GateResult.PASS))
        elif g is blocked:
            outcomes.append(GateOutcome(g, GateResult.BLOCK, "blocked"))
        else:
            outcomes.append(GateOutcome(g, GateResult.NOT_EVALUATED))
    return tuple(outcomes)


def _record(
    *,
    symbol: str = "005930",
    scan_id: str = "scan1",
    git_sha: str | None = GOOD_SHA,
    policy: str | None = POLICY,
    blocked: Gate = Gate.SCOUT_SCORE,
    ref: float = 1000.0,
    reject_time: str = REF_T,
) -> RejectRecord:
    ctx: dict[str, str] = {"scan_mode": "PREMARKET"}
    if git_sha is not None:
        ctx["git_sha"] = git_sha
    if policy is not None:
        ctx["selection_policy"] = policy
    return RejectRecord(
        symbol=symbol, market="KR", reject_time=reject_time, scan_id=scan_id,
        reference_price=ref, blocked_gate=blocked, gate_outcomes=_chain(blocked),
        reject_context=ctx,
    )


# ── from_dict round-trip ────────────────────────────────────────────────────

def test_reject_record_round_trip():
    rec = _record(
        ref=1234.5,
        blocked=Gate.RANK_QUOTA,
    )
    rec2 = RejectRecord.from_dict(rec.to_dict())
    assert rec2 == rec


def test_round_trip_with_baseline_and_snapshots():
    base = UniverseBaseline(universe_size=100, accepted_count=10, rejected_count=90)
    rec = RejectRecord(
        symbol="000660", market="KR", reject_time=REF_T, scan_id="s2",
        reference_price=500.0, blocked_gate=Gate.SCOUT_SCORE,
        gate_outcomes=_chain(Gate.SCOUT_SCORE),
        soft_score_snapshot={"scout_score": 0.4, "rvol": 1.2},
        reject_context={"git_sha": GOOD_SHA, "selection_policy": POLICY},
        archetype="VCP", tier_attempted="T1", universe_baseline=base,
    )
    rec2 = RejectRecord.from_dict(rec.to_dict())
    assert rec2 == rec
    assert rec2.universe_baseline == base


def test_gate_outcome_round_trip():
    o = GateOutcome(Gate.DATA_QUALITY, GateResult.BLOCK, "stale")
    assert GateOutcome.from_dict(o.to_dict()) == o


def test_universe_baseline_round_trip_with_forward_fields():
    b = UniverseBaseline(100, 10, 90, universe_hit_count=5, accepted_hit_count=3)
    assert UniverseBaseline.from_dict(b.to_dict()) == b


# ── loader: 오염 cohort fail-closed ──────────────────────────────────────────

def _write(path, records):
    for r in records:
        append_jsonl(path, r.to_dict())


def test_loader_accepts_clean_cohort(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930"), _record(symbol="000660")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 2
    assert res.excluded_contaminated == 0


def test_loader_excludes_wrong_git_sha(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha="OTHERSHA999")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_unknown_git_sha(tmp_path):
    """git_sha=='unknown'(provenance 불명)은 expected와 무관하게 제외."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha="unknown")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_wrong_selection_policy(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", policy="magic_weights_v0")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_excludes_missing_context(tmp_path):
    """reject_context에 git_sha/policy 키 자체가 없으면 제외(구버전 reject)."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", git_sha=None, policy=None)])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 0
    assert res.excluded_contaminated == 1


def test_loader_dedups_scan_id_symbol(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", scan_id="s1"), _record(symbol="005930", scan_id="s1")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 1
    assert res.excluded_duplicate == 1


def test_loader_keeps_same_symbol_different_scan(tmp_path):
    """다른 scan(다른 날)의 같은 종목은 보존."""
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930", scan_id="s1"), _record(symbol="005930", scan_id="s2")])
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 2


def test_loader_skips_unparseable_row(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record(symbol="005930")])
    append_jsonl(p, {"symbol": "BAD", "garbage": True})  # from_dict KeyError
    res = load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY)
    assert res.loaded_count == 1
    assert res.excluded_parse_error == 1


def test_loader_missing_file_empty(tmp_path):
    res = load_reject_records(
        tmp_path / "nope.jsonl", expected_git_sha=GOOD_SHA, expected_selection_policy=POLICY
    )
    assert res.loaded_count == 0


def test_loader_rejects_unknown_expected_sha(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record()])
    with pytest.raises(ValueError, match="expected_git_sha"):
        load_reject_records(p, expected_git_sha="unknown", expected_selection_policy=POLICY)


def test_loader_rejects_empty_expected_policy(tmp_path):
    p = tmp_path / "r.jsonl"
    _write(p, [_record()])
    with pytest.raises(ValueError, match="expected_selection_policy"):
        load_reject_records(p, expected_git_sha=GOOD_SHA, expected_selection_policy="")


# ── _kst_trade_date: UTC → KST 거래일 ────────────────────────────────────────

def test_kst_trade_date_crosses_utc_midnight():
    """23:30 UTC(06-01) → 08:30 KST(06-02). KST 거래일은 06-02."""
    assert _kst_trade_date("2026-06-01T23:30:00+00:00", "KR") == "20260602"


def test_kst_trade_date_naive_raises():
    with pytest.raises(ValueError, match="tz-aware"):
        _kst_trade_date("2026-06-02T08:30:00", "KR")


# ── run_eod_verdicts ─────────────────────────────────────────────────────────

class _FakeForward:
    def __init__(self, table: dict[str, tuple[float, float]]):
        self._t = table

    def get_daily_high_low(self, symbol, date_yyyymmdd):
        return self._t.get(symbol)


def test_run_eod_missed_when_upside_exceeds():
    rec = _record(symbol="005930", ref=1000.0)
    # high=1100 = +10% ≥ missed(5%) → MISSED
    fwd = _FakeForward({"005930": (1100.0, 990.0)})
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.MISSED_OPPORTUNITY


def test_run_eod_good_when_flat_and_drops():
    rec = _record(symbol="005930", ref=1000.0)
    # high=1010 = +1% ≤ good(2%), low=950 = -5% ≤ -3% → GOOD_REJECT
    fwd = _FakeForward({"005930": (1010.0, 950.0)})
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.GOOD_REJECT


def test_run_eod_unknown_without_forward():
    rec = _record(symbol="005930")
    fwd = _FakeForward({})  # 데이터 없음 → None → UNKNOWN
    pairs = run_eod_verdicts([rec], fwd, VerdictParams())
    assert pairs[0][1].verdict is Verdict.UNKNOWN


# ── KrxDailyForwardProvider fail-soft ────────────────────────────────────────

def _ohlcv_df(high: float, low: float):
    return pd.DataFrame(
        {"시가": [1000.0], "고가": [high], "저가": [low], "종가": [1050.0], "거래량": [10000.0]},
        index=pd.to_datetime(["2026-06-02"]),
    )


def test_krx_forward_returns_high_low():
    p = KrxDailyForwardProvider(fetch_fn=lambda s, e, t: _ohlcv_df(1100.0, 950.0))
    assert p.get_daily_high_low("005930", "20260602") == (1100.0, 950.0)


def test_krx_forward_empty_returns_none():
    p = KrxDailyForwardProvider(fetch_fn=lambda s, e, t: pd.DataFrame())
    assert p.get_daily_high_low("005930", "20260602") is None


def test_krx_forward_exception_returns_none():
    def boom(s, e, t):
        raise RuntimeError("krx down")

    p = KrxDailyForwardProvider(fetch_fn=boom)
    assert p.get_daily_high_low("005930", "20260602") is None
