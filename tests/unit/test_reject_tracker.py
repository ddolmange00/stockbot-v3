"""reject_tracker P0 측정 좌표계 테스트 (Phase 1-B).

검증 대상(합의 좌표계):
- gate chain 분리(단일 reject_reason 금지) + hard/soft + downstream 불명 표면화
- look-ahead 차단(reject_time 이후 봉만)
- window max(점-수익률 아님) / degraded(분봉 부재) / config 임계값
"""
from __future__ import annotations

import json
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.learning.measurement.reject_tracker import forward as fwd
from stockbot.learning.measurement.reject_tracker import verdict as vj
from stockbot.learning.measurement.reject_tracker.models import (
    Gate,
    GateOutcome,
    GateResult,
    RejectRecord,
    UniverseBaseline,
    Verdict,
    VerdictParams,
    VerdictSource,
)

REF_T = "2026-06-02T00:30:00+00:00"
BASE = datetime(2026, 6, 2, 0, 30, tzinfo=UTC)


class _Bar:
    def __init__(self, ts: datetime, high: float, low: float) -> None:
        self.timestamp = ts
        self.high = high
        self.low = low


def _chain(blocked: Gate, *, downstream_eval: bool = False) -> tuple[GateOutcome, ...]:
    """blocked 게이트까지 PASS, blocked=BLOCK, 이후는 NOT_EVALUATED(또는 PASS)."""
    from stockbot.learning.measurement.reject_tracker.models import GATES_IN_ORDER

    outcomes = []
    for g in GATES_IN_ORDER:
        if g.order < blocked.order:
            outcomes.append(GateOutcome(g, GateResult.PASS))
        elif g is blocked:
            outcomes.append(GateOutcome(g, GateResult.BLOCK, "blocked"))
        else:
            outcomes.append(
                GateOutcome(g, GateResult.PASS if downstream_eval else GateResult.NOT_EVALUATED)
            )
    return tuple(outcomes)


def _record(blocked: Gate, **kw) -> RejectRecord:
    defaults = {
        "symbol": "005930",
        "market": "KR",
        "reject_time": REF_T,
        "scan_id": "scan1",
        "reference_price": 1000.0,
        "blocked_gate": blocked,
        "gate_outcomes": _chain(blocked),
    }
    defaults.update(kw)
    return RejectRecord(**defaults)


# ── 게이트 체인 분리 (단일 reject_reason 금지) ──────────────────────────


def test_passed_and_blocked_gates_separated():
    r = _record(Gate.SCOUT_SCORE)
    assert Gate.SCOUT_SCORE not in r.passed_gates
    assert r.blocked_gate is Gate.SCOUT_SCORE
    assert set(r.passed_gates) == {
        Gate.UNIVERSE_FILTER,
        Gate.DATA_QUALITY,
        Gate.LIQUIDITY_FILTER,
        Gate.SPREAD_FILTER,
    }


def test_soft_block_has_no_hard_filter_bits():
    """soft 게이트(scout)에서 죽으면 hard_filter_bits=0 — 거래불가가 아님."""
    r = _record(Gate.SCOUT_SCORE)
    assert r.hard_filter_bits() == 0
    assert r.gate_chain_bits() != 0  # 평가는 됐음


def test_hard_block_sets_hard_filter_bit():
    r = _record(Gate.LIQUIDITY_FILTER)
    assert r.hard_filter_bits() == (1 << Gate.LIQUIDITY_FILTER.order)
    assert r.blocked_gate.is_hard


def test_downstream_not_evaluated_flags_recoverable_uncertainty():
    """차단 이후 게이트 미평가 → downstream 불명(recoverable 상한일 뿐)."""
    r = _record(Gate.SCOUT_SCORE, gate_outcomes=_chain(Gate.SCOUT_SCORE, downstream_eval=False))
    assert r.downstream_evaluated() is False


def test_downstream_evaluated_when_funnel_runs_all_gates():
    r = _record(Gate.SCOUT_SCORE, gate_outcomes=_chain(Gate.SCOUT_SCORE, downstream_eval=True))
    assert r.downstream_evaluated() is True


def test_blocked_gate_must_appear_in_outcomes():
    with pytest.raises(ValueError):
        RejectRecord(
            symbol="X", market="KR", reject_time=REF_T, scan_id="s",
            reference_price=1000.0, blocked_gate=Gate.SPECIALIST,
            gate_outcomes=(GateOutcome(Gate.UNIVERSE_FILTER, GateResult.PASS),),
        )


def test_exactly_one_block_outcome():
    bad = (
        GateOutcome(Gate.UNIVERSE_FILTER, GateResult.BLOCK),
        GateOutcome(Gate.DATA_QUALITY, GateResult.BLOCK),
    )
    with pytest.raises(ValueError):
        RejectRecord(
            symbol="X", market="KR", reject_time=REF_T, scan_id="s",
            reference_price=1000.0, blocked_gate=Gate.UNIVERSE_FILTER, gate_outcomes=bad,
        )


def test_archetype_none_for_early_reject():
    """분류 이전 게이트에서 죽으면 archetype/tier None(날조 금지)."""
    r = _record(Gate.UNIVERSE_FILTER)
    assert r.archetype is None
    assert r.tier_attempted is None


def test_reference_price_must_be_positive():
    with pytest.raises(ValueError):
        _record(Gate.SCOUT_SCORE, reference_price=0.0)


def test_universe_baseline_rejects_negative():
    with pytest.raises(ValueError):
        UniverseBaseline(universe_size=-1, accepted_count=0, rejected_count=0)


def test_universe_baseline_hits_none_at_capture():
    b = UniverseBaseline(universe_size=300, accepted_count=12, rejected_count=288)
    assert b.universe_hit_count is None
    assert b.accepted_hit_count is None


# ── forward look-ahead 차단 ────────────────────────────────────────────


def test_pre_reject_bar_ignored():
    """reject_time 이전 봉의 폭등 high는 절대 집계 안 됨(look-ahead 차단)."""
    bars = [
        _Bar(BASE - timedelta(minutes=2), 2000.0, 1000.0),  # 이전 +100% — 무시
        _Bar(BASE + timedelta(minutes=3), 1060.0, 990.0),   # 이후 +6%
    ]
    w = fwd.compute_forward_windows(1000.0, REF_T, bars, (5,))
    assert w[0].max_upside_pct == pytest.approx(6.0)
    assert w[0].bar_count == 1


def test_bar_at_exact_reject_time_excluded():
    bars = [_Bar(BASE, 5000.0, 5000.0), _Bar(BASE + timedelta(minutes=1), 1010.0, 1000.0)]
    w = fwd.compute_forward_windows(1000.0, REF_T, bars, (5,))
    assert w[0].max_upside_pct == pytest.approx(1.0)
    assert w[0].bar_count == 1


def test_window_slicing_by_minutes():
    bars = [
        _Bar(BASE + timedelta(minutes=3), 1010.0, 1000.0),
        _Bar(BASE + timedelta(minutes=12), 1050.0, 940.0),
        _Bar(BASE + timedelta(minutes=55), 1080.0, 1000.0),
    ]
    w = {x.minutes: x for x in fwd.compute_forward_windows(1000.0, REF_T, bars, (5, 15, 60))}
    assert w[5].bar_count == 1 and w[5].max_upside_pct == pytest.approx(1.0)
    assert w[15].bar_count == 2 and w[15].max_drawdown_pct == pytest.approx(-6.0)
    assert w[60].bar_count == 3 and w[60].max_upside_pct == pytest.approx(8.0)


def test_empty_window_bar_count_zero():
    w = fwd.compute_forward_windows(1000.0, REF_T, [], (5, 15))
    assert all(x.bar_count == 0 for x in w)


def test_broken_bars_skipped():
    bars = [
        _Bar(BASE + timedelta(minutes=1), float("nan"), 1000.0),
        _Bar(BASE + timedelta(minutes=2), 1020.0, -5.0),
        _Bar(BASE + timedelta(minutes=3), 1030.0, 1000.0),
    ]
    w = fwd.compute_forward_windows(1000.0, REF_T, bars, (5,))
    assert w[0].bar_count == 1  # 깨진 2봉 skip
    assert w[0].max_upside_pct == pytest.approx(3.0)


def test_naive_reject_time_raises():
    with pytest.raises(ValueError):
        fwd.compute_forward_windows(1000.0, "2026-06-02T00:30:00", [], (5,))


def test_naive_bar_timestamp_raises():
    bars = [_Bar(datetime(2026, 6, 2, 0, 35), 1010.0, 1000.0)]
    with pytest.raises(ValueError):
        fwd.compute_forward_windows(1000.0, REF_T, bars, (5,))


def test_compute_eod_basic():
    assert fwd.compute_eod(1000.0, 1080.0, 970.0) == (pytest.approx(8.0), pytest.approx(-3.0))


def test_compute_eod_broken_returns_none():
    assert fwd.compute_eod(1000.0, float("inf"), 970.0) is None


# ── verdict ────────────────────────────────────────────────────────────


def _windows(*specs):
    return fwd.compute_forward_windows(
        1000.0, REF_T,
        [_Bar(BASE + timedelta(minutes=m), 1000.0 * (1 + up / 100), 1000.0 * (1 + dd / 100))
         for (m, up, dd) in specs],
        (5, 15, 30, 60),
    )


def test_missed_when_any_window_hits_threshold():
    w = _windows((3, 6.0, -1.0))
    v = vj.judge("X", REF_T, w, VerdictParams())
    assert v.verdict is Verdict.MISSED_OPPORTUNITY
    assert v.verdict_source is VerdictSource.MINUTE


def test_good_reject_low_upside_deep_drawdown():
    w = _windows((3, 1.0, -5.0))
    v = vj.judge("X", REF_T, w, VerdictParams())
    assert v.verdict is Verdict.GOOD_REJECT


def test_neutral_between():
    w = _windows((3, 3.0, -1.0))
    v = vj.judge("X", REF_T, w, VerdictParams())
    assert v.verdict is Verdict.NEUTRAL


def test_config_thresholds_honored():
    """임계값은 주입 — 같은 데이터도 params 따라 판정 달라짐(매직넘버 금지 증명)."""
    w = _windows((3, 3.5, -1.0))
    assert vj.judge("X", REF_T, w, VerdictParams()).verdict is Verdict.NEUTRAL
    strict = VerdictParams(missed_upside_pct=3.0, good_upside_pct=1.0)
    assert vj.judge("X", REF_T, w, strict).verdict is Verdict.MISSED_OPPORTUNITY


def test_unknown_when_no_data():
    w = fwd.compute_forward_windows(1000.0, REF_T, [], (5, 15))
    v = vj.judge("X", REF_T, w, VerdictParams(), eod=None, minute_available=False)
    assert v.verdict is Verdict.UNKNOWN
    assert v.verdict_source is VerdictSource.DEGRADED


def test_degraded_falls_back_to_eod():
    w = fwd.compute_forward_windows(1000.0, REF_T, [], (5, 15))
    v = vj.judge("X", REF_T, w, VerdictParams(), eod=(8.0, -2.0), minute_available=False)
    assert v.verdict is Verdict.MISSED_OPPORTUNITY
    assert v.verdict_source is VerdictSource.DEGRADED


def test_minute_takes_precedence_over_eod():
    """분봉 있으면 eod 무시(시간버킷 우선). eod가 missed라도 분봉이 neutral이면 neutral."""
    w = _windows((3, 3.0, -1.0))
    v = vj.judge("X", REF_T, w, VerdictParams(), eod=(50.0, -1.0), minute_available=True)
    assert v.verdict is Verdict.NEUTRAL
    assert v.verdict_source is VerdictSource.MINUTE
    # eod는 참고용으로 보존
    assert v.eod_max_upside_pct == pytest.approx(50.0)


def test_minute_available_but_no_bars_uses_eod():
    """probe는 됐지만 이 종목에 reject 이후 봉이 없음 → eod 보조 verdict(source=eod)."""
    w = fwd.compute_forward_windows(1000.0, REF_T, [], (5, 15))
    v = vj.judge("X", REF_T, w, VerdictParams(), eod=(1.0, -5.0), minute_available=True)
    assert v.verdict is Verdict.GOOD_REJECT
    assert v.verdict_source is VerdictSource.EOD


def test_verdict_params_validation():
    with pytest.raises(ValueError):
        VerdictParams(missed_upside_pct=1.0, good_upside_pct=2.0)  # missed must > good
    with pytest.raises(ValueError):
        VerdictParams(good_drawdown_pct=3.0)  # must be <= 0


# ── baseline sampler ───────────────────────────────────────────────────

from stockbot.learning.measurement.reject_tracker import baseline as bl  # noqa: E402
from stockbot.learning.measurement.reject_tracker import report as rp  # noqa: E402


def _verdict_with_upside(symbol: str, up: float, dd: float = -1.0):
    return vj.judge(symbol, REF_T, _windows((3, up, dd)), VerdictParams())


def _verdict_unknown(symbol: str):
    return vj.judge(symbol, REF_T, fwd.compute_forward_windows(1000.0, REF_T, [], (5,)),
                    VerdictParams(), eod=None, minute_available=False)


def test_did_hit_true_false_unknown():
    p = VerdictParams()
    assert bl.did_hit(_verdict_with_upside("A", 7.0), p) is True
    assert bl.did_hit(_verdict_with_upside("A", 1.0), p) is False
    assert bl.did_hit(_verdict_unknown("A"), p) is None


def test_compute_baseline_counts():
    p = VerdictParams()
    forwards = [
        bl.SymbolForward("ACC_HIT", True, _verdict_with_upside("ACC_HIT", 8.0)),
        bl.SymbolForward("ACC_MISS", True, _verdict_with_upside("ACC_MISS", 1.0)),
        bl.SymbolForward("REJ_HIT", False, _verdict_with_upside("REJ_HIT", 9.0)),
        bl.SymbolForward("REJ_GOOD", False, _verdict_with_upside("REJ_GOOD", 1.0, -5.0)),
        bl.SymbolForward("REJ_UNK", False, _verdict_unknown("REJ_UNK")),
    ]
    b = bl.compute_baseline(forwards, p)
    assert b.universe_size == 5
    assert b.accepted_count == 2
    assert b.rejected_count == 3
    assert b.universe_hit_count == 2     # ACC_HIT + REJ_HIT (unknown 불포함)
    assert b.accepted_hit_count == 1     # ACC_HIT only


# ── P0 report ──────────────────────────────────────────────────────────


def _pair(symbol: str, gate: Gate, up: float, dd: float = -1.0, *, downstream=False):
    rec = _record(gate, symbol=symbol, gate_outcomes=_chain(gate, downstream_eval=downstream))
    v = _verdict_with_upside(symbol, up, dd)
    return (rec, v)


def test_report_verdict_counts_and_missed_rate():
    p = VerdictParams()
    pairs = [
        _pair("A", Gate.SCOUT_SCORE, 8.0),    # missed
        _pair("B", Gate.SCOUT_SCORE, 1.0, -5.0),  # good
        _pair("C", Gate.SPECIALIST, 3.0),     # neutral
    ]
    # add one unknown
    unk_rec = _record(Gate.SCOUT_SCORE, symbol="D")
    pairs.append((unk_rec, _verdict_unknown("D")))
    r = rp.build_report("2026-06-02", pairs, p)
    assert r.total_rejects == 4
    assert r.unknown_rejects == 1
    assert r.known_rejects == 3
    assert r.missed_rejects == 1
    # missed rate over KNOWN only (unknown 제외)
    assert r.rejected_missed_rate == pytest.approx(1 / 3)


def test_report_per_gate_breakdown_and_recoverable():
    p = VerdictParams()
    pairs = [
        _pair("A", Gate.SCOUT_SCORE, 8.0),    # missed
        _pair("B", Gate.SCOUT_SCORE, 9.0),    # missed
        _pair("C", Gate.SCOUT_SCORE, 1.0, -5.0),  # good
        _pair("D", Gate.LIQUIDITY_FILTER, 7.0),   # missed (hard gate)
    ]
    r = rp.build_report("x", pairs, p)
    gates = {g.gate: g for g in r.per_gate}
    scout = gates[Gate.SCOUT_SCORE]
    assert scout.blocked_count == 3
    assert scout.missed_count == 2
    assert scout.is_hard is False
    # 완화 시 3개 admit, 2개 회수 → 100*2/3
    assert scout.recoverable_missed_per_100_admitted == pytest.approx(200 / 3)
    liq = gates[Gate.LIQUIDITY_FILTER]
    assert liq.is_hard is True
    assert liq.missed_count == 1


def test_report_downstream_known_count():
    p = VerdictParams()
    pairs = [
        _pair("A", Gate.SCOUT_SCORE, 8.0, downstream=True),
        _pair("B", Gate.SCOUT_SCORE, 8.0, downstream=False),
    ]
    r = rp.build_report("x", pairs, p)
    scout = next(g for g in r.per_gate if g.gate is Gate.SCOUT_SCORE)
    assert scout.downstream_known_count == 1  # 귀속 깨끗한 건 1건뿐


def test_report_baseline_rates():
    p = VerdictParams()
    b = UniverseBaseline(
        universe_size=300, accepted_count=10, rejected_count=290,
        universe_hit_count=30, accepted_hit_count=6,
    )
    r = rp.build_report("x", [_pair("A", Gate.SCOUT_SCORE, 8.0)], p, baseline=b)
    assert r.universe_opportunity_rate == pytest.approx(0.1)   # 30/300
    assert r.accepted_hit_rate == pytest.approx(0.6)           # 6/10


def test_report_rejects_record_verdict_mismatch():
    p = VerdictParams()
    rec = _record(Gate.SCOUT_SCORE, symbol="A")
    v = _verdict_with_upside("B", 8.0)  # 다른 symbol
    with pytest.raises(ValueError):
        rp.build_report("x", [(rec, v)], p)


def test_report_to_dict_serializable():
    import json
    p = VerdictParams()
    r = rp.build_report("x", [_pair("A", Gate.SCOUT_SCORE, 8.0)], p)
    json.dumps(r.to_dict())  # must not raise


# ── gate chain recorder (step 4) ───────────────────────────────────────

from stockbot.learning.measurement.reject_tracker.recorder import GateChainRecorder  # noqa: E402


def test_recorder_builds_record_with_not_evaluated_downstream():
    rec = (
        GateChainRecorder("005930", "KR", "scan1", 1000.0)
        .passed(Gate.UNIVERSE_FILTER)
        .passed(Gate.DATA_QUALITY)
        .passed(Gate.LIQUIDITY_FILTER)
        .passed(Gate.SPREAD_FILTER)
        .blocked(Gate.SCOUT_SCORE, "scout=40<55")
        .build(REF_T)
    )
    assert rec.blocked_gate is Gate.SCOUT_SCORE
    assert rec.downstream_evaluated() is False  # 이후 게이트 NOT_EVALUATED
    assert set(rec.passed_gates) == {
        Gate.UNIVERSE_FILTER, Gate.DATA_QUALITY,
        Gate.LIQUIDITY_FILTER, Gate.SPREAD_FILTER,
    }
    # 모든 게이트가 outcomes에 존재(canonical 순서)
    assert len(rec.gate_outcomes) == len(list(Gate))
    assert [o.gate.order for o in rec.gate_outcomes] == sorted(o.gate.order for o in rec.gate_outcomes)


def test_recorder_blocks_further_adds_after_block():
    r = GateChainRecorder("X", "KR", "s", 1000.0).passed(Gate.UNIVERSE_FILTER).blocked(Gate.DATA_QUALITY)
    assert r.is_blocked
    with pytest.raises(ValueError):
        r.passed(Gate.LIQUIDITY_FILTER)


def test_recorder_rejects_out_of_order():
    r = GateChainRecorder("X", "KR", "s", 1000.0).passed(Gate.DATA_QUALITY)
    with pytest.raises(ValueError):
        r.passed(Gate.UNIVERSE_FILTER)  # order 0 < 1 already recorded


def test_recorder_rejects_duplicate_gate():
    r = GateChainRecorder("X", "KR", "s", 1000.0).passed(Gate.UNIVERSE_FILTER)
    with pytest.raises(ValueError):
        r.passed(Gate.UNIVERSE_FILTER)


def test_recorder_build_without_block_raises():
    r = GateChainRecorder("X", "KR", "s", 1000.0).passed(Gate.UNIVERSE_FILTER)
    with pytest.raises(ValueError):
        r.build(REF_T)


def test_recorder_archetype_filled_after_classification():
    r = GateChainRecorder("X", "KR", "s", 1000.0)
    r.passed(Gate.UNIVERSE_FILTER).passed(Gate.DATA_QUALITY).passed(Gate.LIQUIDITY_FILTER)
    r.passed(Gate.SPREAD_FILTER).passed(Gate.SCOUT_SCORE)
    r.update_archetype("breakout", "WATCH")
    rec = r.blocked(Gate.SPECIALIST, "regime").build(REF_T)
    assert rec.archetype == "breakout"
    assert rec.tier_attempted == "WATCH"


def test_recorder_early_block_leaves_archetype_none():
    rec = GateChainRecorder("X", "KR", "s", 1000.0).blocked(Gate.UNIVERSE_FILTER, "mktcap").build(REF_T)
    assert rec.archetype is None  # 분류 전 차단 → 날조 안 함


def test_reject_record_to_dict_is_json_serializable():
    """RejectRecord.to_dict = jsonl 영속 직렬화(enum→value·중첩 baseline·outcomes·None)."""
    rec = (
        GateChainRecorder("005930", "KR", "scan-1", 10000.0)
        .passed(Gate.UNIVERSE_FILTER)
        .blocked(Gate.DATA_QUALITY, "STALE")
        .build(REF_T, universe_baseline=UniverseBaseline(100, 10, 90))
    )
    d = rec.to_dict()
    assert d["symbol"] == "005930"
    assert d["blocked_gate"] == "data_quality"
    assert d["reference_price"] == 10000.0
    outcomes = {o["gate"]: o["result"] for o in d["gate_outcomes"]}
    assert outcomes["universe_filter"] == "pass"
    assert outcomes["data_quality"] == "block"
    assert outcomes["liquidity_filter"] == "not_evaluated"  # build가 미평가 채움
    assert d["universe_baseline"]["universe_size"] == 100
    assert d["universe_baseline"]["universe_hit_count"] is None  # forward 미경과
    json.dumps(d)  # StrEnum value·None 직렬화 가능(raise 안 함)


# ── A2: size-aware(유동성 인지) 측정비용 — round_trip_for / is_missed(cost_pct) ──


def test_round_trip_for_none_returns_conservative_floor_not_optimistic_flat():
    # A6a: turnover 미상(비-KRX intraday/test bar 등)을 flat보다 낮게(낙관적으로) 측정하지 않는다 —
    # '거래 하한 + 최대 tier 스프레드' 얇은 종목 size-aware 비용과 flat 중 큰 값(기존 비보수 fallback 해소).
    p = VerdictParams(round_trip_cost_pct=0.0)            # flat 0 → 보수 floor가 지배
    floor = p.round_trip_for(None)
    assert floor > 0.0                                    # 미상을 0(공짜)으로 측정 금지
    assert p.round_trip_for(0.0) == pytest.approx(floor)  # 0/음수도 동일 보수 fallback
    assert p.round_trip_for(-100.0) == pytest.approx(floor)
    # flat이 floor보다 크면 flat이 지배(max)
    assert VerdictParams(round_trip_cost_pct=99.0).round_trip_for(None) == pytest.approx(99.0)


def test_round_trip_for_tiered_spread_charges_thin_names_more():
    # A6a: 같은 participation이라도 얇은 tier일수록 넓은 대표 스프레드 → 비용↑(LIMIT leg에선 스프레드가
    # size 신호의 유일 축이라 핵심). tier 없는(=항상 base 10bps) 대조군 대비 얇은 종목이 더 비싸야.
    # 빈 tier는 이제 fail-loud(A6a 보호 silent off 금지) — '항상 base'는 하한 0인 tier 1개로 표현
    base = VerdictParams(spread_tiers_bps=((1.0, 10.0),))  # upper 1원 미만만 tier → 사실상 항상 base
    tiered = VerdictParams()                              # 기본 tiers (얇으면 40bps)
    thin_turnover = 1_000_000_000                         # 10억 (<50억 tier → 40bps)
    assert tiered.round_trip_for(thin_turnover) > base.round_trip_for(thin_turnover)
    # 유동(≥500억)은 base와 동일(tier 미적용)
    assert tiered.round_trip_for(1_000_000_000_000) == pytest.approx(base.round_trip_for(1_000_000_000_000))


@pytest.mark.parametrize("bad_tiers", [
    ((10_000_000_000.0, 30.0), (5_000_000_000.0, 40.0)),   # 내림차순 (ascending 위반)
    ((5_000_000_000.0, 40.0), (5_000_000_000.0, 30.0)),    # 동률 threshold (strict 위반)
    ((-1.0, 40.0),),                                       # 음수 threshold
    ((5_000_000_000.0, -1.0),),                            # 음수 spread
    ((5_000_000_000.0,),),                                 # 길이 != 2
])
def test_spread_tiers_validation_rejects_malformed(bad_tiers):
    with pytest.raises(ValueError):
        VerdictParams(spread_tiers_bps=bad_tiers)


def test_round_trip_for_thin_name_costs_more_than_liquid_and_more_than_flat():
    p = VerdictParams(round_trip_cost_pct=0.33)
    thin = p.round_trip_for(turnover_krw=1_000_000_000)        # 10억 거래대금(얇음)
    liquid = p.round_trip_for(turnover_krw=1_000_000_000_000)  # 1조 거래대금(두꺼움)
    assert thin > liquid          # participation↑ → Bouchaud 충격↑ (낙관 제거의 핵심)
    assert thin > 0.33            # 얇은 종목은 flat보다 비싸야


def test_round_trip_for_monotone_decreasing_in_turnover():
    p = VerdictParams()
    costs = [p.round_trip_for(t) for t in (1e8, 1e9, 1e10, 1e11, 1e12)]
    assert costs == sorted(costs, reverse=True)   # turnover↑ → cost↓ (단조)


def test_is_missed_cost_pct_override_and_backward_compat():
    p = VerdictParams(missed_upside_pct=5.0, round_trip_cost_pct=0.33)
    assert p.is_missed(6.0) is True                       # flat: 6 - 0.33 = 5.67 >= 5
    assert p.is_missed(6.0, cost_pct=1.2) is False        # size-aware 1.2%: 6 - 1.2 = 4.8 < 5
    assert p.is_missed(6.0, cost_pct=None) is True        # None = 기존 flat 동작(하위호환)


@pytest.mark.parametrize("fieldname,bad", [
    ("assumed_notional_krw", 0.0),
    ("assumed_notional_krw", -1.0),
    ("measurement_sigma_daily_bps", -1.0),
    ("measurement_spread_bps", -1.0),
    ("fallback_thin_turnover_krw", 0.0),
    ("fallback_thin_turnover_krw", -1.0),
])
def test_verdict_params_size_aware_validation(fieldname, bad):
    with pytest.raises(ValueError):
        VerdictParams(**{fieldname: bad})


@pytest.mark.parametrize("bad", [float("nan"), float("inf"), -0.5])
def test_is_missed_cost_pct_rejects_invalid(bad):
    # 외부 호출자가 NaN/inf/음수 cost를 넣으면 조용히 verdict 왜곡 금지 (Codex /codex-quant MINOR)
    with pytest.raises(ValueError):
        VerdictParams().is_missed(6.0, cost_pct=bad)


# ── A2 배선: turnover → judge(cost_pct) → verdict.cost_pct → did_hit (단일 소스 연결) ──


def test_size_aware_cost_flips_verdict_thin_vs_liquid():
    """배선 통합: 같은 gross upside(+6%)라도 thin name은 size-aware 비용으로 MISSED가 뒤집히고,
    liquid name은 MISSED 유지. did_hit도 verdict에 각인된 cost_pct로 동일 판정(단일 소스)."""
    p = VerdictParams(missed_upside_pct=5.0)
    gross = (6.0, -1.0)  # +6% gross upside, -1% drawdown
    thin_cost = p.round_trip_for(50_000_000)            # 5천만 거래대금(극도로 얇음) → 비용 큼
    liquid_cost = p.round_trip_for(1_000_000_000_000)   # 1조(두꺼움) → 비용 작음
    # 전제: thin은 net<5(놓침 아님), liquid는 net>=5(놓침). coeff 독립적으로 관계 명시.
    assert gross[0] - thin_cost < p.missed_upside_pct
    assert gross[0] - liquid_cost >= p.missed_upside_pct

    v_thin = vj.judge("THIN", REF_T, (), p, eod=gross, minute_available=False, cost_pct=thin_cost)
    v_liquid = vj.judge("LIQ", REF_T, (), p, eod=gross, minute_available=False, cost_pct=liquid_cost)
    assert v_thin.verdict is not Verdict.MISSED_OPPORTUNITY  # 얇아서 net 미달 → 놓침 아님
    assert v_liquid.verdict is Verdict.MISSED_OPPORTUNITY    # 두꺼워서 net 충분 → 놓침
    assert v_thin.cost_pct == thin_cost                      # judge가 cost_pct 각인
    assert v_liquid.cost_pct == liquid_cost
    # did_hit이 verdict.cost_pct를 사용 → _classify와 정확히 동일 판정(단일 소스)
    assert bl.did_hit(v_thin, p) is False
    assert bl.did_hit(v_liquid, p) is True


def test_reject_record_turnover_krw_roundtrip_and_backward_compat():
    """scan-time turnover 영속(to_dict/from_dict) + 구record(부재)→None 하위호환 + 무효→거부."""
    rec = (
        GateChainRecorder("005930", "KR", "s", 10000.0, turnover_krw=5.0e11)
        .blocked(Gate.UNIVERSE_FILTER, "mktcap")
        .build(REF_T)
    )
    assert rec.turnover_krw == 5.0e11
    d = rec.to_dict()
    assert d["turnover_krw"] == 5.0e11
    assert RejectRecord.from_dict(d).turnover_krw == 5.0e11
    # 구스키마(turnover_krw 부재) → None (하위호환: 구record는 flat fallback)
    old = {k: v for k, v in d.items() if k != "turnover_krw"}
    assert RejectRecord.from_dict(old).turnover_krw is None
    # 무효 turnover(음수/0/NaN) → 생성 거부(날조 방지, build 시 __post_init__ raise)
    with pytest.raises(ValueError):
        GateChainRecorder("X", "KR", "s", 100.0, turnover_krw=-1.0).blocked(
            Gate.UNIVERSE_FILTER, "x"
        ).build(REF_T)


def test_report_surfaces_cost_flat_fallback_count():
    """turnover 미상(구record/무효)으로 flat fallback한 reject 수를 리포트가 표면화(Codex #3)."""
    with_turnover = _record(Gate.SCOUT_SCORE, turnover_krw=1.0e11)
    without = _record(Gate.SCOUT_SCORE, turnover_krw=None)
    v = vj.judge("005930", REF_T, (), VerdictParams(), eod=(1.0, -1.0), minute_available=False)
    report = rp.build_report("t", [(with_turnover, v), (without, v)], VerdictParams())
    assert report.cost_flat_fallback_count == 1
    assert report.to_dict()["cost_flat_fallback_count"] == 1


def test_resolve_turnover_krw_prefers_official_then_proxy_then_none():
    """3 verdict 경로(reject/universe/tag)가 동일 basis로 유동성을 산출 — 공식 거래대금 우선,
    무효면 close*volume proxy, 둘 다 무효면 None(Codex MAJOR: basis 불일치 제거)."""
    from stockbot.learning.measurement.reject_tracker.models import resolve_turnover_krw
    # 공식 거래대금 유효 → close*volume보다 우선
    assert resolve_turnover_krw(5.0e11, close=100.0, volume=1.0e8) == 5.0e11
    # 공식 무효(None/NaN/≤0) → close*volume proxy
    assert resolve_turnover_krw(None, 100.0, 1.0e8) == pytest.approx(1.0e10)
    assert resolve_turnover_krw(float("nan"), 100.0, 1.0e8) == pytest.approx(1.0e10)
    assert resolve_turnover_krw(0.0, 100.0, 1.0e8) == pytest.approx(1.0e10)
    # 둘 다 무효 → None(flat fallback)
    assert resolve_turnover_krw(None, 100.0, 0.0) is None
    assert resolve_turnover_krw(float("nan"), float("nan"), 1.0e8) is None
