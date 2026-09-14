"""SH-7.4 Tier-1 승격 리포트 verdict 검증.

base ClosedTrade 하나를 E2E 로 생성한 뒤 dataclasses.replace 로 코호트를 합성해 각 verdict 경로를
정확히 친다(30+ 를 E2E 로 굴리지 않고 net_r/gross/date 를 결정론 제어). None ≠ PASS·표본부족=
INSUFFICIENT·정렬 소유가 핵심 락.
"""
from __future__ import annotations

import dataclasses as dc
from datetime import UTC, datetime

from stockbot.app.runtime.availability import AvailabilityRollup
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.learning.exit_attribution.closed_trade_builder import (
    ClosedTradeBuildResult,
    ClosedTradeDiagnostic,
    ClosedTradeDiagnosticCode,
)
from stockbot.learning.measurement.promotion_report import (
    DEFAULT_TIER1,
    build_promotion_report,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.utils.policy_lineage import PolicyLineage

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_NOTIONAL = 72000.0 * 50  # base entry_avg_fill x closed_qty (gross% 역산용)
_PASSING_AVAILABILITY = AvailabilityRollup(100.0, 100.0, 1.0, "PASS", 5)


def _base_trade(tmp_path):
    log_dir = tmp_path / "counterfactual"
    log_dir.mkdir()
    book = ShadowBook(
        log_dir,
        run_id="counterfactual-20260626010000-ab12",
        policy_lineage=PolicyLineage(
            version="policy-v1-0123456789abcdef",
            config_hash="a" * 64,
            code_fingerprint="source-v1-test",
            trial_id="baseline-test",
            effective_at=_TS,
        ),
    )
    cand = CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB",),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=(), risk_flags=(), engine_votes=(), scenario_stop=70000.0,
    )
    book.consider_entry(cand, PriceSnapshot(symbol="005930", ts_iso=_TS, price=72000.0),
                        would_trigger=True, now=_NOW)
    book.consider_manage("005930", PriceSnapshot(symbol="005930", ts_iso=_TS, price=69000.0), now=_NOW)
    from stockbot.learning.measurement.shadow_trade_summary import load_shadow_closed_trades
    return load_shadow_closed_trades(log_dir)[0]


def _mk(base, *, r, gross_pct, tid, date, strip_net=False, strip_gross=False):
    """base 를 net_r=r·gross%=gross_pct 로 변형(gross_pnl = gross_pct% x notional). strip=필드 제거."""
    gross_pnl = None if strip_gross else gross_pct / 100.0 * _NOTIONAL
    net = None if strip_net else r
    p = dc.replace(base.outcome.pnl, realized_r_multiple=net, realized_gross_pnl_krw=gross_pnl)
    e = dc.replace(base.entry, trade_id=tid, entry_decision_ts=f"{date}T01:00:00+00:00")
    return dc.replace(base, entry=e, outcome=dc.replace(base.outcome, pnl=p))


def _cohort(base, specs):
    """specs = [(r, gross_pct), ...] → 각기 다른 trade_id·날짜(15+ 분산)로 코호트."""
    out = []
    for i, (r, g) in enumerate(specs):
        day = 1 + (i % 20)  # 20 distinct dates → 진입일 게이트 통과
        out.append(_mk(base, r=r, gross_pct=g, tid=f"T{i:03d}", date=f"2026-06-{day:02d}"))
    return out


def test_below_sample_floor_is_insufficient_not_fail(tmp_path):
    """표본 < 30 → 종합 INSUFFICIENT(FAIL 아님). 작은 표본의 다른 verdict 로 승격/탈락 안 시킴."""
    base = _base_trade(tmp_path)
    rep = build_promotion_report(_cohort(base, [(0.5, 1.0), (-0.5, -0.8), (0.8, 1.2)]))
    assert rep.n_closed == 3
    assert rep.overall == "INSUFFICIENT"
    sample = next(c for c in rep.criteria if c.name.startswith("표본"))
    assert sample.verdict == "INSUFFICIENT"   # FAIL 아님


def test_healthy_cohort_passes(tmp_path):
    """건강한 코호트(양의 기대값·분산·낮은 편중) → 전 기준 PASS → 종합 PASS."""
    base = _base_trade(tmp_path)
    # 20승(r=+0.8·gross +1.2%) + 10패(r=-0.5·gross -0.8%) 교차 배치(연속손실 억제)
    specs = []
    for i in range(30):
        specs.append((0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8))  # 2/3 승
    rep = build_promotion_report(_cohort(base, specs), availability=_PASSING_AVAILABILITY)
    assert rep.n_closed == 30
    fails = [c.name for c in rep.criteria if c.verdict == "FAIL"]
    insuff = [c.name for c in rep.criteria if c.verdict == "INSUFFICIENT"]
    assert not fails, f"unexpected FAIL: {fails}"
    assert not insuff, f"unexpected INSUFFICIENT: {insuff}"
    assert rep.overall == "PASS"


def test_mixed_or_unstamped_policy_cohort_cannot_promote(tmp_path):
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)
    mixed = dc.replace(
        trades[0],
        entry=dc.replace(trades[0].entry, policy_version="policy-v1-fedcba9876543210"),
    )
    unstamped = dc.replace(trades[1], entry=dc.replace(
        trades[1].entry,
        policy_version=None,
        policy_config_hash=None,
        policy_code_fingerprint=None,
        policy_trial_id=None,
        policy_effective_at=None,
    ))

    rep = build_promotion_report(
        [mixed, unstamped, *trades[2:]], availability=_PASSING_AVAILABILITY
    )

    criterion = next(c for c in rep.criteria if c.name == "정책 계보")
    assert criterion.verdict == "INSUFFICIENT"
    assert "versions=2" in criterion.note
    assert "unstamped=1" in criterion.note
    assert rep.overall == "INSUFFICIENT"


def test_multiple_trial_ids_under_same_policy_version_cannot_promote(tmp_path):
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)
    trades[0] = dc.replace(
        trades[0], entry=dc.replace(trades[0].entry, policy_trial_id="trial-b")
    )

    rep = build_promotion_report(trades, availability=_PASSING_AVAILABILITY)

    criterion = next(c for c in rep.criteria if c.name == "정책 계보")
    assert criterion.verdict == "INSUFFICIENT"
    assert "trials=2" in criterion.note
    assert rep.overall == "INSUFFICIENT"


def test_missing_availability_can_never_promote_otherwise_healthy_cohort(tmp_path):
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    rep = build_promotion_report(_cohort(base, specs))
    criterion = next(c for c in rep.criteria if c.name == "안전 가용성")
    assert criterion.verdict == "INSUFFICIENT"
    assert rep.overall == "INSUFFICIENT"


def test_integrity_signals_downgrade_otherwise_passing_cohort(tmp_path):
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)

    for integrity, expected_reason in (
        ({"tracking_status": "UNKNOWN"}, "tracking_status=UNKNOWN"),
        ({"tracking_status": "BROKEN"}, "tracking_status=BROKEN"),
        ({"tracking_status": "TRACKED", "malformed": 2}, "malformed=2"),
        ({"tracking_status": "TRACKED", "emit_failure_total": 1}, "emit_failure_total=1"),
        ({"tracking_status": "TRACKED", "deny_write_failure_total": 1},
         "deny_write_failure_total=1"),
        ({"tracking_status": "TRACKED", "deny_tracking_status": "UNKNOWN"},
         "deny_tracking_status=UNKNOWN"),
        ({"tracking_status": "TRACKED", "missing_entry_snapshot_total": 1},
         "missing_entry_snapshot_total=1"),
        ({"tracking_status": "TRACKED", "malformed_entry_snapshot_total": 1},
         "malformed_entry_snapshot_total=1"),
        ({"tracking_status": "TRACKED", "malformed_closed_outcome_total": 1},
         "malformed_closed_outcome_total=1"),
        ({"tracking_status": "TRACKED", "conflicting_event_id_total": 1},
         "conflicting_event_id_total=1"),
        ({"tracking_status": "TRACKED", "missing_entry_snapshot_total": "one"},
         "missing_entry_snapshot_total=INVALID"),
    ):
        rep = build_promotion_report(trades, integrity=integrity)
        assert rep.overall == "INSUFFICIENT"
        criterion = next(c for c in rep.criteria if c.name == "측정 무결성")
        assert criterion.verdict == "INSUFFICIENT"
        assert expected_reason in criterion.note


def test_typed_assembly_result_automatically_blocks_promotion(tmp_path) -> None:
    """caller가 typed build result를 넘기면 ENTRY 유실을 별도 mapping 없이 무결성 판정에 연결한다."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)
    diag = ClosedTradeDiagnostic(
        code=ClosedTradeDiagnosticCode.MISSING_ENTRY_SNAPSHOT,
        trade_id="orphan",
        event_id=None,
        event_types=("TRADE_CLOSED",),
        detail="trade group has no ENTRY_SNAPSHOT",
    )
    source = ClosedTradeBuildResult(
        trades=tuple(trades), diagnostics=(diag,), group_total=31,
        assembled_trade_total=30, skipped_trade_total=1,
    )

    rep = build_promotion_report(source, availability=_PASSING_AVAILABILITY)
    criterion = next(c for c in rep.criteria if c.name == "측정 무결성")
    assert criterion.verdict == "INSUFFICIENT"
    assert "missing_entry_snapshot_total=1" in criterion.note
    assert rep.overall == "INSUFFICIENT"


def test_typed_assembly_merge_cannot_sanitize_invalid_integrity_counter(tmp_path) -> None:
    base = _base_trade(tmp_path)
    trades = _cohort(base, [(0.8, 1.2) for _ in range(30)])
    source = ClosedTradeBuildResult(
        trades=tuple(trades), diagnostics=(), group_total=30,
        assembled_trade_total=30, skipped_trade_total=0,
    )

    for bad in ("one", -1, True):
        rep = build_promotion_report(
            source,
            integrity={"missing_entry_snapshot_total": bad},
            availability=_PASSING_AVAILABILITY,
        )
        criterion = next(c for c in rep.criteria if c.name == "측정 무결성")
        assert "missing_entry_snapshot_total=INVALID" in criterion.note
        assert rep.overall == "INSUFFICIENT"


def test_conservation_skip_blocks_promotion_even_without_specific_diagnostic(tmp_path) -> None:
    base = _base_trade(tmp_path)
    trades = _cohort(base, [(0.8, 1.2) for _ in range(30)])
    source = ClosedTradeBuildResult(
        trades=tuple(trades), diagnostics=(), group_total=31,
        assembled_trade_total=30, skipped_trade_total=1,
    )

    rep = build_promotion_report(source, availability=_PASSING_AVAILABILITY)

    criterion = next(c for c in rep.criteria if c.name == "측정 무결성")
    assert "skipped_trade_group_total=1" in criterion.note
    assert rep.overall == "INSUFFICIENT"


def test_path_source_merge_cannot_sanitize_invalid_integrity_counter(tmp_path) -> None:
    rep = build_promotion_report(
        tmp_path,
        integrity={"tracking_status": "TRACKED", "missing_entry_snapshot_total": "bad"},
    )

    criterion = next(c for c in rep.criteria if c.name == "측정 무결성")
    assert "missing_entry_snapshot_total=INVALID" in criterion.note


def test_negative_expectancy_fails_on_sufficient_sample(tmp_path):
    """표본 충분 + net expectancy < 0 → net expectancy FAIL → 종합 FAIL."""
    base = _base_trade(tmp_path)
    specs = [(-0.5, -0.8) if i % 3 != 2 else (0.8, 1.2) for i in range(30)]  # 손실 우세
    rep = build_promotion_report(_cohort(base, specs))
    assert rep.n_closed == 30
    ne = next(c for c in rep.criteria if c.name.startswith("net expectancy"))
    assert ne.verdict == "FAIL"
    assert rep.overall == "FAIL"


def test_missing_gross_makes_cushion_insufficient_not_pass(tmp_path):
    """gross% 하나라도 미상 → cost_cushion INSUFFICIENT(절대 PASS 아님·None≠PASS)."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(30)]
    trades = _cohort(base, specs)
    trades[5] = _mk(base, r=0.8, gross_pct=0.0, tid="Tbad", date="2026-06-10", strip_gross=True)
    rep = build_promotion_report(trades)
    cushion = next(c for c in rep.criteria if c.name.startswith("회전"))
    assert cushion.verdict == "INSUFFICIENT"


def test_legacy_net_missing_is_excluded_and_counted(tmp_path):
    """net 없는(legacy) 청산은 판정에서 정직 제외 + excluded_incomplete 카운트."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) for _ in range(30)]
    trades = _cohort(base, specs)
    trades.append(_mk(base, r=0.0, gross_pct=0.0, tid="Tlegacy", date="2026-06-15", strip_net=True))
    rep = build_promotion_report(trades)
    assert rep.n_closed == 30            # net 있는 것만 판정
    assert rep.excluded_incomplete == 1  # legacy 1건 제외 카운트


def test_report_owns_chronological_ordering(tmp_path):
    """MDD/streak 는 순서 의존 — 셔플 입력이든 시간순 입력이든 리포트가 정렬을 소유해 동일 결과."""
    base = _base_trade(tmp_path)
    specs = [(0.8, 1.2) if i % 4 else (-0.6, -1.0) for i in range(30)]
    ordered = _cohort(base, specs)
    shuffled = list(reversed(ordered))
    r1 = build_promotion_report(ordered)
    r2 = build_promotion_report(shuffled)
    assert r1.measures["net_r_drawdown"] == r2.measures["net_r_drawdown"]
    assert r1.overall == r2.overall


def test_operational_closures_excluded_from_judgment(tmp_path):
    """quant-review F1: alpha-제외(운영) 청산은 판정 모집단서 제외 — 표본 패딩·PASS 뒤집기 차단.

    리뷰어 실측 누출: 건강한 alpha 27건(표본부족 INSUFFICIENT)에 UNKNOWN_RECONCILED_EXIT 류 승자
    3건을 더하면 n=30 이 되어 PASS 로 뒤집혔다. 운영 청산은 전략 신호가 아니므로 표본이 되면 안 된다.
    """
    from stockbot.shared.contracts.trade_journal import ExitReason

    base = _base_trade(tmp_path)
    healthy = _cohort(base, [(0.8, 1.2) if i % 3 != 2 else (-0.5, -0.8) for i in range(27)])
    r0 = build_promotion_report(healthy)
    assert r0.n_closed == 27 and r0.overall == "INSUFFICIENT"   # 표본부족

    ops = []
    for i in range(3):
        t = _mk(base, r=3.0, gross_pct=4.0, tid=f"OPS{i}", date="2026-06-21")
        ops.append(dc.replace(
            t, outcome=dc.replace(t.outcome, exit_reason=ExitReason.RISK_GOVERNOR_FLATTEN)))
    r1 = build_promotion_report(healthy + ops)
    assert r1.n_closed == 27               # 패딩 안 됨(운영 청산 제외)
    assert r1.excluded_operational == 3    # 정직 카운트
    assert r1.overall == "INSUFFICIENT"    # PASS 로 안 뒤집힘


def test_realized_exit_order_drives_drawdown(tmp_path):
    """quant-review F2: exit_decision_ts 있으면 실현(청산)순으로 MDD 산출 — 진입순 과소평가 차단.

    같은 multiset {+3,-1,+3,-1}: 진입순(교차)=MDD 1.0 · 실현순(손실 먼저 청산)=MDD 2.0.
    스윙(진입≠청산 순서)에서 진입순 정렬은 MDD 를 과소평가해 게이트를 느슨하게 만든다(누출 방향).
    """
    base = _base_trade(tmp_path)
    specs = [(3.0, 4.0, "W1", "2026-06-01", "2026-06-12"),
             (-1.0, -1.5, "L1", "2026-06-02", "2026-06-10"),
             (3.0, 4.0, "W2", "2026-06-03", "2026-06-13"),
             (-1.0, -1.5, "L2", "2026-06-04", "2026-06-11")]
    trades = []
    for r, g, tid, edate, xts in specs:
        t = _mk(base, r=r, gross_pct=g, tid=tid, date=edate)
        trades.append(dc.replace(
            t, outcome=dc.replace(t.outcome, exit_decision_ts=f"{xts}T01:00:00+00:00")))
    rep = build_promotion_report(trades)
    # 실현순 = L1,L2,W1,W2 → 누적 [-1,-2,1,4] → peak0 기준 MDD 2.0 (진입순이면 1.0)
    assert rep.measures["net_r_drawdown"]["observed_max_drawdown_r"] == 2.0


def test_entry_days_counts_only_the_judged_cohort(tmp_path):
    """Codex 검수 HIGH-4 불변식: **진입 발생일은 판정 모집단(net 있는 alpha 코호트)에서만** 센다.

    entry_days 는 표본 게이트의 두 축 중 하나다(n_closed 와 함께). 판정에서 제외된 거래(net 부재
    legacy·운영 청산)가 다른 날짜를 갖고 있다는 이유로 entry_days 를 부풀리면, **판정에 쓰이지도
    않는 거래가 표본 문턱을 대신 넘겨준다**. 현재 구현은 closed(=net 있는 alpha)에서만 세지만,
    향후 필터 순서가 바뀌면 조용히 깨지는 자리라 불변식을 못 박는다.
    """
    from stockbot.shared.contracts.trade_journal import ExitReason

    base = _base_trade(tmp_path)
    # 판정 대상 3건이 전부 같은 날 → entry_days = 1
    trades = [_mk(base, r=0.5, gross_pct=1.0, tid=f"T{i}", date="2026-06-01") for i in range(3)]
    r0 = build_promotion_report(trades)
    assert r0.n_closed == 3 and r0.n_entry_days == 1

    # 판정 밖 거래를 서로 다른 날짜로 추가: net 부재(legacy) + 운영 청산(거버너 flatten)
    trades.append(_mk(base, r=0.0, gross_pct=0.0, tid="Tlegacy", date="2026-06-05", strip_net=True))
    ops = _mk(base, r=1.0, gross_pct=2.0, tid="OPS", date="2026-06-09")
    trades.append(dc.replace(
        ops, outcome=dc.replace(ops.outcome, exit_reason=ExitReason.RISK_GOVERNOR_FLATTEN)))

    r1 = build_promotion_report(trades)
    assert r1.n_entry_days == 1, "판정 밖 거래가 진입 발생일을 부풀렸다(표본 게이트 누수)"
    assert r1.n_closed == 3
    assert r1.excluded_incomplete == 1 and r1.excluded_operational == 1


def test_default_config_is_owner_values():
    """config 기본값 = owner 2026-07-20 결정(회귀 락)."""
    c = DEFAULT_TIER1
    assert c.min_closed_n == 30 and c.min_entry_days == 15
    assert c.min_net_expectancy_r == 0.0 and c.max_mdd_ratio == 1.5
    assert c.max_positive_dominance == 0.50 and c.min_cost_cushion == 2.0
