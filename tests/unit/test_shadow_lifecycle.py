"""flow/10 D0-S1 — faithful-shadow 반사실 진입 (ShadowBook.consider_entry).

observe_loop(주문 0)가 would_trigger 한 후보를 실관측가로 반사실 진입하고 ENTRY_SNAPSHOT/FILL 을
counterfactual 파티션 trade_events.jsonl 로 흘리는지 검증. 관리·청산(S2)·observe 배선(S3)은 별 슬라이스.
"""
from __future__ import annotations

import json
import pathlib
from dataclasses import replace
from datetime import UTC, datetime, timedelta

import pytest

from stockbot.app.runtime.shadow_lifecycle import (
    DEFAULT_SHADOW_RISK_BUDGET_KRW,
    ShadowBook,
)
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.markets.kr.kr_tick import is_kr_tick_aligned
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.shared.contracts.instrument_evidence import CandidateEvidence
from stockbot.shared.contracts.scenario_match import (
    PredicateRef,
    ScenarioHypothesis,
    ScenarioLeg,
    ScenarioMatchSet,
    ScenarioMatchStatus,
)
from stockbot.shared.quant.limit_reaper import ReapParams
from stockbot.shared.utils.policy_lineage import PolicyLineage

from ._shadow_keys import _has_pend, _has_pos, _jk, _pend, _pos

_TS = "2026-06-26T01:00:00+00:00"
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-ab12"


def _cand(
    symbol: str = "005930",
    *,
    allowed_playbooks: tuple[str, ...] = ("INTRADAY_ORB",),
    scenario_stop: float | None = 70000.0,
    scenario_entry: float | None = 72000.0,
    scenario_target: float | None = 80000.0,
    market_cap_krw: float | None = 5.0e11,
) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=allowed_playbooks,
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=market_cap_krw,
        scenario_entry=scenario_entry, scenario_stop=scenario_stop, scenario_target=scenario_target,
    )


def _cand_with_lineage() -> CandidateItem:
    lineage_pit = "2026-06-26T00:00:00+00:00"
    evidence = CandidateEvidence(
        candidate_id="scan-1:005930", scan_run_id="scan-1", symbol="005930", market="KR",
        selection_rank=1, display_rank=1, origin="UNIVERSE_SCAN",
        pit_cutoff=lineage_pit, feature_revision="feature.rev1",
        bar_revision="bars_aaaaaaaaaaaaaaaaaaaaaaaa",
    )
    predicate = PredicateRef(predicate_id="price_fresh", evaluator="mark_age_lte_60s")
    hypothesis = ScenarioHypothesis(
        scenario_id="scenario-1", revision="scenario.rev1",
        candidate_id=evidence.candidate_id, scan_run_id=evidence.scan_run_id,
        symbol="005930", playbook="INTRADAY_ORB", strategy_id="S01_orb",
        strategy_revision="strategy.rev1", template_id="T01",
        status=ScenarioMatchStatus.SUPPORTED,
        confirmation=(PredicateRef("orb_hold", "activation_policy"),),
        invalidation=(PredicateRef("orb_lost", "price_lte_orb_low"),),
        timeout=PredicateRef("timeout", "valid_until"), freshness=(predicate,),
        entry=72000.0, stop=70000.0, target=80000.0, rr=4.0, basis="orb",
        legs=(ScenarioLeg(1, 72000.0, "scenario"),), evidence_keys=(evidence.bar_revision,),
        pit_cutoff=lineage_pit, valid_until="2026-06-26T06:00:00+00:00",
    )
    match_set = ScenarioMatchSet(
        match_set_id="match-1", candidate_id=evidence.candidate_id,
        scan_run_id=evidence.scan_run_id, symbol="005930",
        evaluated_playbooks=("INTRADAY_ORB",), outcomes=(hypothesis,),
    )
    return replace(_cand(), candidate_evidence=evidence, scenario_match_set=match_set)


def _snap(
    symbol: str = "005930",
    *,
    price: float = 72000.0,
    session_upper_limit: float | None = None,
    session_lower_limit: float | None = None,
    session_reference_price: float | None = None,
    best_bid_qty: float | None = None,
    best_ask_qty: float | None = None,
) -> PriceSnapshot:
    return PriceSnapshot(
        symbol=symbol,
        ts_iso=_TS,
        price=price,
        session_upper_limit=session_upper_limit,
        session_lower_limit=session_lower_limit,
        session_reference_price=session_reference_price,
        best_bid_qty=best_bid_qty,
        best_ask_qty=best_ask_qty,
    )


def _book(tmp_path, *, risk_budget_krw: float = DEFAULT_SHADOW_RISK_BUDGET_KRW) -> ShadowBook:
    return ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=risk_budget_krw)


def _events(tmp_path) -> list[dict]:
    # D4: ShadowBook 가 now(KST)로 날짜파티션 회전하므로 span-glob 으로 전 파티션 읽기.
    out: list[dict] = []
    for path in trade_event_partition_paths(tmp_path):
        out += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    return out


# ----------------------------------------------------------------- 진입 양성
def test_would_trigger_opens_counterfactual_position(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert opened is True
    assert _has_pos(book, "005930")
    pos = _pos(book, "005930").position
    # 진입가 = 관측가, stop = scenario_stop, per_share_risk = 2000, 1R = entry-stop
    assert pos.entry_price == 72000.0


def test_shadow_position_pins_exact_originating_scenario_and_bar_revision(tmp_path):
    book = _book(tmp_path)
    assert book.consider_entry(
        _cand_with_lineage(), _snap(price=72000.0), would_trigger=True, now=_NOW
    )

    pos = _pos(book, "005930").position
    assert pos.originating_scenario_id == "scenario-1"
    assert pos.originating_scenario_revision == "scenario.rev1"
    assert pos.bar_revision == "bars_aaaaaaaaaaaaaaaaaaaaaaaa"
    persisted = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
    persisted_position = next(iter(persisted["positions"].values()))["position"]
    assert persisted_position["originating_scenario_id"] == "scenario-1"
    assert pos.initial_stop == 70000.0
    assert pos.per_share_risk == 2000.0
    # nominal fixed-R: floor(100_000 / 2000) = 50
    assert pos.qty_initial == 50 and pos.qty_open == 50
    assert pos.current_stop == 70000.0 and pos.high_water_price == 72000.0


def test_shadow_entry_stamps_policy_lineage(tmp_path):
    lineage = PolicyLineage(
        version="policy-v1-0123456789abcdef",
        config_hash="a" * 64,
        code_fingerprint="code-a",
        trial_id="trial-a",
        effective_at="2026-07-21T10:00:00+00:00",
    )
    book = ShadowBook(tmp_path, run_id=_RUN_ID, policy_lineage=lineage)

    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW)

    entries = [e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert len(entries) == 1
    assert entries[0]["payload"]["policy_version"] == lineage.version
    assert entries[0]["payload"]["policy_config_hash"] == lineage.config_hash
    assert entries[0]["payload"]["policy_trial_id"] == lineage.trial_id


def test_shadow_entry_stamps_exact_llm_selection_lineage(tmp_path):
    lineage = {
        "cohort": "LLM_SELECTED",
        "manifest_id": "shadow-approval-1",
        "model": "qwen-test",
        "prompt_revision": "desk-trader.v3",
        "fact_fingerprint": "facts-abc",
        "plan_fingerprint": "plan-abc",
        "snapshot_id": "surface-1",
        "selection_priority": 1,
        "selection_conviction": 4,
    }
    book = _book(tmp_path)

    assert book.consider_entry(
        _cand_with_lineage(), _snap(), would_trigger=True, now=_NOW,
        approval_lineage=lineage,
    )

    payload = _entry_snapshot_payload(tmp_path)
    assert payload["feature_snapshot"]["llm_selection"] == lineage
    persisted = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
    row = next(iter(persisted["positions"].values()))
    assert row["entry_arrival_price"] == 72000.0


def test_upper_limit_lock_arms_durable_entry_without_claiming_fill(tmp_path):
    book = _book(tmp_path)
    locked = _snap(
        price=92000.0,
        session_upper_limit=92000.0,
        session_lower_limit=50000.0,
        session_reference_price=71000.0,
        best_bid_qty=100.0,
        best_ask_qty=0.0,
    )

    armed = book.consider_entry(_cand(scenario_stop=70000.0, scenario_target=None), locked,
                                would_trigger=True, now=_NOW)

    assert armed is True
    assert not _has_pos(book, "005930")
    assert _has_pend(book, "005930")
    assert not any(e["event_type"] == "FILL" for e in _events(tmp_path))

    restored = _book(tmp_path)
    restored.consider_pending("005930", locked, now=_NOW + timedelta(seconds=1))
    assert not _has_pos(restored, "005930")
    assert _has_pend(restored, "005930")
    attempts = [e for e in _events(tmp_path) if e["event_type"] == "FILL_ATTEMPT"]
    assert attempts[-1]["payload"]["fill_outcome"] == "NO_FILL"
    assert attempts[-1]["payload"]["fill_fidelity"] == "LOCKED"

    restored.consider_pending(
        "005930",
        _snap(
            price=91000.0,
            session_upper_limit=92000.0,
            session_lower_limit=50000.0,
            session_reference_price=71000.0,
            best_bid_qty=100.0,
            best_ask_qty=100.0,
        ),
        now=_NOW + timedelta(seconds=2),
    )
    assert _has_pos(restored, "005930")
    assert not _has_pend(restored, "005930")
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert len(fills) == 1
    assert fills[0]["payload"]["price_krw"] == 92000.0


def test_loose_immediate_leg_fills_at_the_observed_price_not_the_tick_rounded_plan(tmp_path):
    """DK-18 S1② 재현(loose IMMEDIATE 1차): 계획가는 호가 정렬로 관측가 **위**로 반올림될 수 있다.

    ``build_loose_tranche_plan`` 은 leg1 을 ``round_to_kr_tick(관측가, "nearest")`` 로 놓는다 —
    72,651 관측가는 72,700 계획가가 된다. 구 코드는 그 72,700 으로 매수했다(시장에 프린트된 적 없는
    가격 · 주당 49원 가공 손실). 지금은 IMMEDIATE leg 이라 관측가로 체결한다.
    """
    from stockbot.shared.quant.risk_sizer import SizingParams

    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams())
    candidate = replace(
        _cand(),
        key_levels=KeyLevels(
            orb_high=73_000.0, support=71_800.0, prior_low=71_200.0,
            resistance=80_000.0,
        ),
    )
    assert book.consider_loose_plan_entry(
        candidate, _snap(price=72_651.0), now=_NOW, tranche_fraction=1.0 / 3.0,
        atr=1_000.0, setup_playbook="INTRADAY_ORB",
    )
    plan = next(iter(book.plans.values())).plan
    assert plan.legs[0].trigger_price == 72_700.0        # 계획 좌표는 정렬가 그대로
    pos = _pos(book, "005930").position
    assert pos.entry_price == 72_651.0                   # 체결은 관측가(구 거동은 72,700)
    fill = next(
        e for e in _events(tmp_path) if e["event_type"] == "FILL"
    )["payload"]
    assert fill["price_krw"] == 72_651.0
    assert fill["execution_condition"] == "MARKETABLE_LIMIT_AT_LAST"


def test_loose_shadow_uses_existing_plan_for_remaining_tranches_and_persists_meta(tmp_path):
    from stockbot.shared.quant.risk_sizer import SizingParams

    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams())
    candidate = replace(
        _cand(),
        key_levels=KeyLevels(
            orb_high=73_000.0, support=71_800.0, prior_low=71_200.0,
            resistance=80_000.0,
        ),
    )
    entry_meta = {
        "loose_entry": {
            "loose": True,
            "tranche_fraction": 1.0 / 3.0,
            "reason": "loose_immediate",
        }
    }
    opened = book.consider_loose_plan_entry(
        candidate,
        _snap(price=72_600.0),
        now=_NOW,
        tranche_fraction=1.0 / 3.0,
        atr=1_000.0,
        setup_playbook="INTRADAY_ORB",
        entry_meta=entry_meta,
    )
    assert opened is True
    pos = _pos(book, "005930").position
    assert pos.qty_initial == 14
    plan = next(iter(book.plans.values())).plan
    assert [leg.qty for leg in plan.legs] == [14, 14, 12]
    assert plan.total_risk_krw() <= 40 * (72_600.0 - 70_100.0)
    snapshots = [e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert snapshots[0]["payload"]["target_qty"] == 40
    _snapshot_meta = snapshots[0]["payload"]["feature_snapshot"]["entry_meta"]
    # caller 가 준 meta 는 그대로 보존되고, 사이징이 받은 유동성 상한 구획이 덧붙는다(L1-3).
    assert {k: v for k, v in _snapshot_meta.items() if k != "liquidity"} == entry_meta
    assert "participation_pct" in _snapshot_meta["liquidity"]


def test_entry_stamps_atr_at_entry_when_provided(tmp_path):
    """M-2: consider_entry(atr=...) 가 opened Position.atr_at_entry 로 진입 시점 ATR 동결(Chandelier 앵커)."""
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW, atr=1500.0
    )
    assert opened is True
    assert _pos(book, "005930").position.atr_at_entry == 1500.0


def test_entry_atr_absent_leaves_atr_at_entry_none(tmp_path):
    """M-2: atr 미주입(기본) → atr_at_entry None → chandelier 미평가(기본 거동 불변)."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert _pos(book, "005930").position.atr_at_entry is None


def test_entry_bad_atr_leaves_atr_at_entry_none(tmp_path):
    """M-2: 비유한/<=0 atr → atr_at_entry None(정직 no-op) — Position 계약 위반 없이 진입 성공."""
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW, atr=float("nan")
    )
    assert opened is True
    assert _pos(book, "005930").position.atr_at_entry is None


def test_entry_emits_entry_snapshot_and_fill(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    evs = _events(tmp_path)
    types = sorted(e["event_type"] for e in evs)
    assert types == ["ENTRY_SNAPSHOT", "FILL"]
    snap_ev = next(e for e in evs if e["event_type"] == "ENTRY_SNAPSHOT")
    p = snap_ev["payload"]
    # D1 native stamp: setup_archetype = allowed_playbooks[0]
    assert p["setup_archetype"] == "INTRADAY_ORB"
    assert p["entry_avg_fill_price_krw"] == 72000.0
    assert p["initial_stop_price_krw"] == 70000.0
    assert p["initial_risk_per_share_krw"] == 2000.0
    assert p["target_qty"] == 50
    fill_ev = next(e for e in evs if e["event_type"] == "FILL")
    assert fill_ev["payload"]["qty"] == 50
    assert fill_ev["payload"]["price_krw"] == 72000.0
    assert fill_ev["payload"]["side"] == "LONG"
    # 같은 trade_id 로 페어링
    assert snap_ev["trade_id"] == fill_ev["trade_id"] == "counterfactual-20260626010000-ab12:005930:1"


def test_entry_snapshot_stamps_orb_geometry(tmp_path):
    """S01-Q3: feature_snapshot 에 orb_range_pct/vs_orb15/gap 스탬프(측정 provenance·look-ahead-safe).

    orb_range_pct = (orb_high-orb_low)/orb_low*100 (5분 레인지 하단 정규화).
    vs_orb15 = (entry-orb_low_15m)/(orb_high_15m-orb_low_15m) (진입가 15m 레인지 위치)."""
    from dataclasses import replace

    cand = replace(
        _cand(),
        key_levels=KeyLevels(
            orb_high=72000.0, orb_low=70000.0, orb_high_15m=73000.0, orb_low_15m=69000.0,
            support=70000.0, resistance=80000.0,
        ),
    )
    book = _book(tmp_path)
    book.consider_entry(cand, _snap(price=72000.0), would_trigger=True, now=_NOW)
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["orb_range_pct"] == pytest.approx((72000.0 - 70000.0) / 70000.0 * 100.0)
    assert fs["vs_orb15"] == pytest.approx((72000.0 - 69000.0) / (73000.0 - 69000.0))
    assert fs["gap"] is False  # candidate_types = ("INTRADAY_MOMENTUM",) — GAP_FOLLOW 부재


def test_entry_snapshot_orb_geometry_degenerate_none(tmp_path):
    """S01-Q3: 레벨 부재/degenerate 시 orb_range_pct·vs_orb15 = None(honest·날조 금지)."""
    from dataclasses import replace

    # orb_low 부재 → orb_range_pct None. 15m high==low(degenerate·0분모) → vs_orb15 None.
    cand = replace(
        _cand(),
        key_levels=KeyLevels(orb_high=72000.0, orb_high_15m=71000.0, orb_low_15m=71000.0),
    )
    book = _book(tmp_path)
    book.consider_entry(cand, _snap(price=72000.0), would_trigger=True, now=_NOW)
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["orb_range_pct"] is None
    assert fs["vs_orb15"] is None


def test_entry_snapshot_stamps_stop_geometry(tmp_path):
    """W2-1: feature_snapshot 에 daily_atr·structure_lo·stop_basis 스탬프(측정 전용).

    9/4 실체결 감사에서 "집행 스톱이 계획 스톱과 왜 다른가"(사이저 min-floor = 진입가 - 1.0xATR)와
    "구조 트레일이 무엇을 향해 올라갔나"를 원장만으로 판정할 수 없었다 — 두 값 다 provenance 에는
    있었는데 스냅샷에 미투영이었다."""
    book = _book(tmp_path)
    book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW,
        atr=1500.0, structure_stop=70500.0,
    )
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["daily_atr"] == 1500.0
    assert fs["structure_lo"] == 70500.0  # 진입 동결 구조 좌표(사다리면 마지막 leg 매수가)
    assert fs["stop_basis"] is not None


def test_entry_snapshot_stop_geometry_honest_none(tmp_path):
    """ATR·구조 미주입이면 날조 없이 None(honest — 0 으로 강등 금지)."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["daily_atr"] is None
    assert fs["structure_lo"] is None


def test_entry_snapshot_gap_tag_reuse(tmp_path):
    """S01-Q3: gap = 기존 candidate_type 'GAP_FOLLOW' 재사용(신규 태그 발명 금지)."""
    from dataclasses import replace

    cand = replace(_cand(), candidate_types=("INTRADAY_MOMENTUM", "GAP_FOLLOW"))
    book = _book(tmp_path)
    book.consider_entry(cand, _snap(price=72000.0), would_trigger=True, now=_NOW)
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["gap"] is True


def test_entry_snapshot_stamps_strategy_id_first_class(tmp_path):
    """R1: shadow ENTRY_SNAPSHOT 에 strategy_id 1급 필드 존재(INTRADAY_ORB → S01_orb).
    _open 에서 None 진입은 이미 거부되므로 항상 non-None(날조 없이 있는 값 그대로 전달)."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    snap_ev = next(e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT")
    p = snap_ev["payload"]
    assert p["strategy_id"] == "S01_orb"  # 1급 필드
    assert p["feature_snapshot"]["strategy_id"] == "S01_orb"  # 기존 병존


def test_entry_snapshot_stamps_market_regime(tmp_path):
    """W5-L1b: consider_entry(regime_state=...) → feature_snapshot["market_regime"] 동결(cohort regime 축)."""
    book = _book(tmp_path)
    book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW, regime_state="bull"
    )
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["market_regime"] == "bull"


def test_entry_snapshot_market_regime_absent_key_omitted(tmp_path):
    """W5-L1b honest: regime_state 미주입(레짐 피드 부재) → 키 자체 생략(None 날조 금지·구 레코드 동형)."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert "market_regime" not in fs


def test_regime_round_trips_into_cohort_regime_side_axis(tmp_path):
    """W5-L1b 통합: 신규 journal 레코드(진입 regime 동결 → 청산)로 cohort regime_side 축이 실제로 채워진다
    (emit → trade_events.jsonl → build_closed_trades → build_cohort_report 리포트 라운드트립)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.learning.exit_attribution.cohort_report import build_cohort_report
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = _book(tmp_path)
    book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW, regime_state="bull"
    )
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop hit → full exit
    raw = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    assert trades[0].entry.feature_snapshot["market_regime"] == "bull"
    rep = build_cohort_report(
        raw, mode="shadow", asof_session="2026-06-26", created_at=_TS, shrinkage_k=0.0,
    )
    by = {c["setup_archetype"]: c for c in rep["regime_side_cohorts"]}
    assert list(by) == ["regime=bull|side=LONG"]
    assert by["regime=bull|side=LONG"]["n"] == 1


# ----------------------------------------------------------------- 진입 음성
def test_no_entry_when_not_would_trigger(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(_cand(), _snap(), would_trigger=False, now=_NOW)
    assert opened is False
    assert book.positions == {}
    assert _events(tmp_path) == []


def test_no_reentry_when_already_held(tmp_path):
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is True
    # 같은 종목 재시도 → 거부(종목당 1·order_loop already-managed 게이트 거울)
    assert book.consider_entry(_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW) is False
    assert len(book.positions) == 1
    assert sum(1 for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT") == 1


def test_no_entry_when_scenario_stop_missing(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(scenario_stop=None), _snap(), would_trigger=True, now=_NOW
    )
    assert opened is False
    assert book.positions == {}


def test_no_entry_when_stop_at_or_above_price(tmp_path):
    """stop >= price → long per_share_risk <= 0 → 진입 불가(Position 계약·날조 금지)."""
    book = _book(tmp_path)
    # stop 72000 == price 72000
    assert book.consider_entry(
        _cand(scenario_stop=72000.0), _snap(price=72000.0), would_trigger=True, now=_NOW
    ) is False
    # stop 73000 > price 72000
    assert book.consider_entry(
        _cand(scenario_stop=73000.0), _snap(price=72000.0), would_trigger=True, now=_NOW
    ) is False
    assert book.positions == {}


def test_no_entry_when_qty_below_one(tmp_path):
    """budget 이 per_share_risk 보다 작아 floor → 0 주 → 진입 거부."""
    book = _book(tmp_path, risk_budget_krw=1000.0)  # per_share_risk 2000 > budget → qty 0
    opened = book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert opened is False
    assert book.positions == {}


def test_no_entry_when_price_non_finite(tmp_path):
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(), PriceSnapshot(symbol="005930", ts_iso=_TS, price=float("nan")),
        would_trigger=True, now=_NOW,
    )
    assert opened is False


# ----------------------------------------------------------------- 사이징·결정론
@pytest.mark.parametrize(
    "budget,stop,price,expected_qty",
    [
        (100_000.0, 70000.0, 72000.0, 50),   # 100000 / 2000
        (100_000.0, 71500.0, 72000.0, 200),  # 100000 / 500
        (50_000.0, 70000.0, 72000.0, 25),    # 50000 / 2000
    ],
)
def test_sizing_floor_budget_over_risk(tmp_path, budget, stop, price, expected_qty):
    book = _book(tmp_path, risk_budget_krw=budget)
    book.consider_entry(_cand(scenario_stop=stop), _snap(price=price), would_trigger=True, now=_NOW)
    assert _pos(book, "005930").position.qty_initial == expected_qty


def test_event_id_deterministic_and_idempotent(tmp_path):
    """event_id = (source, trade_id, qty, price) stable(ts 제외) → writer 세션 멱등 dedup."""
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    evs = _events(tmp_path)
    ids = [e["event_id"] for e in evs]
    assert len(ids) == len(set(ids)) == 2  # 2 distinct stable ids


def test_no_lookahead_keys_in_feature_snapshot(tmp_path):
    """feature_snapshot 은 scan-time provenance 만 — look-ahead(exit_/realized_/mfe...) 키 0
    (EntrySnapshot.__post_init__ 가드를 통과해 진입 성공하면 증명)."""
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW) is True
    snap_ev = next(e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT")
    fs = snap_ev["payload"]["feature_snapshot"]
    assert fs["run_id"] == _RUN_ID
    assert fs["scenario_stop"] == 70000.0
    assert not any(
        str(k).startswith(("exit_", "realized_", "mfe", "mae", "giveback", "pnl")) for k in fs
    )


# ----------------------------------------------------------------- fail-soft
def test_emit_failure_does_not_kill_entry(tmp_path):
    """writer.emit 예외 → 관찰 보호(consider_entry 생존·포지션은 생성). per-event try 격리."""
    book = _book(tmp_path)

    def _boom(event):
        raise OSError("disk full")

    book._writer.emit = _boom  # type: ignore[method-assign]
    # 예외 전파 없이 진입 처리(포지션 등록은 emit 성공과 무관·관찰 보호 우선)
    opened = book.consider_entry(_cand(), _snap(), would_trigger=True, now=_NOW)
    assert opened is True
    assert _has_pos(book, "005930")


# ----------------------------------------------------------------- 생성자 가드
def test_invalid_risk_budget_rejected(tmp_path):
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=0.0)
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, risk_budget_krw=float("nan"))


# ================================================================= D0-S2 관리·청산
# entry=72000 stop=70000 R=2000 qty=50 (budget 100k). tp1=74000 tp2=76000 breakeven=72000.
def _entered(tmp_path) -> ShadowBook:
    book = _book(tmp_path)
    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is True
    return book


def test_manage_noop_when_symbol_not_held(tmp_path):
    book = _book(tmp_path)
    book.consider_manage("999999", _snap(price=72000.0), now=_NOW)  # 보유 0 → no-op
    assert _events(tmp_path) == []


def test_hold_updates_high_water_and_emits_manage_decision(tmp_path):
    book = _entered(tmp_path)
    before = len(_events(tmp_path))
    # +0.25R (72500) < arm_r 0.35 M-U9 → pure HOLD (73000=+0.5R 는 arm 발화)
    book.consider_manage("005930", _snap(price=72500.0), now=_NOW)
    new_events = _events(tmp_path)[before:]
    assert [e["event_type"] for e in new_events] == ["MANAGE_DECISION"]
    assert new_events[0]["payload"]["decision"]["selected_action"] == "hold"
    assert new_events[0]["payload"]["decision"]["reviewed_alternatives"]
    pos = _pos(book, "005930").position
    assert pos.high_water_price == 72500.0  # high_water 만 상향
    assert pos.current_stop == 70000.0 and pos.qty_open == 50


def test_stop_hit_full_exit_closes_trade(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # price<=stop → FULL_EXIT
    assert not _has_pos(book, "005930")  # book 에서 제거
    evs = _events(tmp_path)
    closed = next(e for e in evs if e["event_type"] == "TRADE_CLOSED")
    p = closed["payload"]
    assert p["exit_reason"] == "PROTECTIVE_STOP_HIT"
    assert p["exit_tier"] == "FINAL"
    assert p["closed_qty"] == 50
    assert p["exit_decision_ts"] == _NOW.isoformat()
    assert p["exit_avg_fill_price_krw"] == 69000.0  # 반사실 체결가 = 관측가(DD-3, stop 아님)
    # realized_gross = (69000-72000)*50 = -150000
    assert p["pnl"]["realized_gross_pnl_krw"] == pytest.approx(-150000.0)
    # net/R = D2 비용(commission+증권거래세) 차감 후 산출(상세 검증 = test_d2_*)
    assert p["pnl"]["realized_net_pnl_krw"] == pytest.approx(-157957.5)
    assert p["pnl"]["realized_r_multiple"] == pytest.approx(-1.579575)
    assert p["pnl"]["paper_gross_pnl_krw"] == pytest.approx(-150000.0)
    assert p["pnl"]["implementation_shortfall_krw"] == pytest.approx(7957.5)
    assert p["pnl"]["entry_slippage_krw"] == pytest.approx(0.0)
    assert p["pnl"]["exit_slippage_krw"] == pytest.approx(0.0)


def test_lower_limit_lock_defers_exit_without_claiming_fill_and_survives_restart(tmp_path):
    book = _entered(tmp_path)
    locked = _snap(
        price=50000.0,
        session_upper_limit=92000.0,
        session_lower_limit=50000.0,
        session_reference_price=71000.0,
        best_bid_qty=0.0,
        best_ask_qty=100.0,
    )

    book.consider_manage("005930", locked, now=_NOW)

    assert _has_pos(book, "005930")
    assert _pos(book, "005930").pending_exit is not None
    assert not any(e["event_type"] == "EXIT_SIGNAL" for e in _events(tmp_path))
    assert len([e for e in _events(tmp_path) if e["event_type"] == "FILL"]) == 1
    attempt = next(e for e in _events(tmp_path) if e["event_type"] == "FILL_ATTEMPT")
    assert attempt["payload"]["fill_outcome"] == "NO_FILL"
    assert attempt["payload"]["execution_condition"] == "LOWER_LIMIT_LOCK_NO_FILL"

    restored = _book(tmp_path)
    pending = _pos(restored, "005930").pending_exit
    assert pending is not None
    assert pending.exit_qty == 50
    assert pending.first_blocked_price == 50000.0

    restored.consider_manage(
        "005930",
        _snap(
            price=51000.0,
            session_upper_limit=92000.0,
            session_lower_limit=50000.0,
            session_reference_price=71000.0,
            best_bid_qty=100.0,
            best_ask_qty=100.0,
        ),
        now=_NOW + timedelta(seconds=1),
    )

    assert not _has_pos(restored, "005930")
    evs = _events(tmp_path)
    assert len([e for e in evs if e["event_type"] == "EXIT_SIGNAL"]) == 1
    exit_fill = [e for e in evs if e["event_type"] == "FILL"][-1]
    assert exit_fill["payload"]["price_krw"] <= 50000.0


def test_giveback_r_computed_on_close_from_leg1_r(tmp_path):
    """① giveback_r = mfe_r - realized_r 가 실경로(_build_closed_outcome)로 산출돼 TRADE_CLOSED payload 에
    실린다. R 단위 = leg1 동결 1R(= total_1r_krw/qty_initial = 대시보드 gross_r 분모). high_water 를
    breakeven arm 미만(mfe 0.7R < arm_r 0.75)으로 올려 arm 간섭 없이 giveback 만 검증."""
    book = _entered(tmp_path)  # entry 72000, initial_stop 70000, leg1 1R=2000, qty 50, high_water 72000
    book.consider_manage("005930", _snap(price=73400.0), now=_NOW)  # HOLD: high_water→73400 (mfe 0.7R, <tp1 74000)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # price<=stop(70000) → FULL_EXIT @관측 69000
    assert not _has_pos(book, "005930")
    p = next(e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED")["payload"]
    # mfe_r=(73400-72000)/2000=0.7 · realized_gross=(69000-72000)*50=-150000 · realized_r=-150000/(2000*50)=-1.5
    # giveback_r = 0.7 - (-1.5) = 2.2 (수익권 0.7R 갔다가 -1.5R 로 되돌린 총 2.2R 스윙)
    assert p["giveback_r"] == pytest.approx(2.2)


def test_exit_fill_price_is_observed_not_target(tmp_path):
    """DD-3: TP 체결가 = 관측가(74500), tp_target(74000) 아님 — 시뮬 broker 없음."""
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # price>=tp1 → PARTIAL
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    exit_fill = fills[-1]  # 진입 FILL 후 청산 FILL
    assert exit_fill["payload"]["price_krw"] == 74500.0  # 관측가(74000 tp_target 아님)


def test_tp1_partial_raises_stop_and_keeps_managing(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1
    sp = _pos(book, "005930")  # 아직 보유(부분청산)
    pos = sp.position
    assert pos.qty_open == 30  # 50 - floor(50*0.4)=20
    assert pos.current_stop == 72000.0  # breakeven raise
    assert pos.state.value == "tp1_locked"
    evs = _events(tmp_path)
    assert any(e["event_type"] == "STOP_MOVED" for e in evs)  # breakeven 상향
    sig = next(e for e in evs if e["event_type"] == "EXIT_SIGNAL")
    assert sig["payload"]["exit_reason"] == "TAKE_PROFIT"
    assert sig["payload"]["exit_tier"] == "TP1"
    assert sig["payload"]["exit_qty"] == 20


def test_trail_raise_emits_stop_moved_only(tmp_path):
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1 → TP1_LOCKED
    book.consider_manage("005930", _snap(price=76500.0), now=_NOW)  # tp2 → RUNNER, stop trail
    assert _has_pos(book, "005930")
    n_before = len(_events(tmp_path))
    book.consider_manage("005930", _snap(price=78000.0), now=_NOW)  # RUNNER trail raise
    new_evs = _events(tmp_path)[n_before:]
    assert [e["event_type"] for e in new_evs] == ["MANAGE_DECISION", "STOP_MOVED"]
    assert _pos(book, "005930").position.state.value == "runner"


def test_multi_leg_full_close_accumulates_all_legs(tmp_path):
    """TP1(20)→TP2(15)→trailing stop(15) = closed_qty 50·exit VWAP 전 leg 누적(winner ~0R 왜곡 차단)."""
    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1: 20 @ 74500
    book.consider_manage("005930", _snap(price=76500.0), now=_NOW)  # tp2: 15 @ 76500, RUNNER, stop→74500
    book.consider_manage("005930", _snap(price=74000.0), now=_NOW)  # 74000<74500 trailing stop → FULL_EXIT 15 @ 74000
    assert not _has_pos(book, "005930")
    closed = next(e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED")
    p = closed["payload"]
    assert p["closed_qty"] == 50  # 20+15+15
    # exit VWAP = (20*74500 + 15*76500 + 15*74000)/50
    expected_vwap = (20 * 74500 + 15 * 76500 + 15 * 74000) / 50
    assert p["exit_avg_fill_price_krw"] == pytest.approx(expected_vwap)
    assert p["exit_reason"] == "TRAILING_STOP_HIT"  # current_stop(74500) > initial(70000)
    # realized_gross = (vwap - 72000)*50
    assert p["pnl"]["realized_gross_pnl_krw"] == pytest.approx((expected_vwap - 72000.0) * 50)


def test_non_finite_price_holds_with_decision_event_and_no_position_change(tmp_path):
    book = _entered(tmp_path)
    before = len(_events(tmp_path))
    nan_snap = PriceSnapshot(symbol="005930", ts_iso=_TS, price=float("nan"))
    book.consider_manage("005930", nan_snap, now=_NOW)  # data_ok False → HOLD
    new_events = _events(tmp_path)[before:]
    assert [e["event_type"] for e in new_events] == ["MANAGE_DECISION"]
    assert new_events[0]["payload"]["decision"]["selected_reason"] == "data_unreliable_hold"
    pos = _pos(book, "005930").position
    assert pos.qty_open == 50 and pos.current_stop == 70000.0  # 불변


def test_max_data_age_seconds_wired_from_observed_age(tmp_path):
    """SH-2.4: ClosedOutcome.max_data_age_seconds = trade 생애 최대 관측 스냅샷 나이(구 하드코딩 None 배선).

    age_now_fn 으로 결정론적 나이 주입(snapshot ts 보다 45s 후) → manage 가 age 45s 관측 → 청산 시 영속.
    구 하드코딩 None 이라 stale 분포 측정 불가였다(SH-7.4 measure6 stale-block율 원천)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = ShadowBook(tmp_path, run_id=_RUN_ID, age_now_fn=lambda: _NOW + timedelta(seconds=45))
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop-out 전량 청산
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    assert len(trades) == 1
    assert trades[0].outcome.max_data_age_seconds == 45   # 관측된 나이 영속(구=None)


def test_max_data_age_none_when_age_unknown(tmp_path):
    """ts_iso 파싱 불가(나이 미상) → max_data_age_seconds None(honest·날조 0)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    bad = PriceSnapshot(symbol="005930", ts_iso="not-a-timestamp", price=72000.0)
    book.consider_entry(_cand(), bad, would_trigger=True, now=_NOW)
    book.consider_manage("005930", PriceSnapshot(symbol="005930", ts_iso="also-bad", price=69000.0), now=_NOW)
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    assert len(trades) == 1
    assert trades[0].outcome.max_data_age_seconds is None


def test_round_trip_events_to_closed_trade(tmp_path):
    """학습루프 물리 경로: shadow emit → trade_events.jsonl → build_closed_trades → ClosedTrade."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit full exit
    raw = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    ct = trades[0]
    assert ct.entry.symbol == "005930"
    assert ct.entry.setup_archetype == "INTRADAY_ORB"  # D1 native stamp 보존
    assert ct.outcome is not None
    assert ct.outcome.exit_reason.value == "PROTECTIVE_STOP_HIT"
    assert ct.outcome.closed_qty == 50


def test_manage_emit_fail_soft(tmp_path):
    book = _entered(tmp_path)

    def _boom(event):
        raise OSError("disk full")

    book._writer.emit = _boom  # type: ignore[method-assign]
    # 청산 처리 중 emit 예외 → 관찰 보호(crash 없음·포지션은 book 에서 제거됨)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    assert not _has_pos(book, "005930")


# ============================ D2 KR 비용모델 — realized_net/R 배선 ============================
def test_d2_realized_net_and_r_on_full_exit(tmp_path):
    """KR 비용(commission 양측+증권거래세 매도) 차감 → realized_net/R 산출. slippage 미차감(관측가 체결)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)  # 진입 72000·stop 70000·qty=floor(100000/2000)=50
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit full exit @69000(관측가)
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    assert len(trades) == 1
    pnl = trades[0].outcome.pnl
    assert pnl is not None
    # gross = (69000-72000)*50 = -150000
    assert pnl.realized_gross_pnl_krw == pytest.approx(-150000.0)
    # commission = 0.015% * (72000*50 + 69000*50) = 0.00015 * 7_050_000 = 1057.5
    assert pnl.commission_krw == pytest.approx(1057.5)
    # 증권거래세 = 0.20% * (69000*50) = 0.002 * 3_450_000 = 6900
    assert pnl.securities_transaction_tax_krw == pytest.approx(6900.0)
    assert pnl.agriculture_surtax_krw == pytest.approx(0.0)  # 농특세 번들(이중계상 금지)
    # net = -150000 - 1057.5 - 6900 = -157957.5 · R = net/(2000*50)
    assert pnl.realized_net_pnl_krw == pytest.approx(-157957.5)
    assert pnl.realized_r_multiple == pytest.approx(-1.579575)
    # 비용 차감 → net < gross(부호 무관 비용은 항상 손익 악화)
    assert pnl.realized_net_pnl_krw < pnl.realized_gross_pnl_krw


def test_d2_costs_reduce_net_on_winning_trade(tmp_path):
    """승리 trade도 비용만큼 net < gross(비용 항상 차감·realized_r net 기반)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = _entered(tmp_path)
    book.consider_manage("005930", _snap(price=74500.0), now=_NOW)  # tp1 partial(stop→breakeven)
    book.consider_manage("005930", _snap(price=71900.0), now=_NOW)  # breakeven stop → 잔량 청산(전체 win)
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])
    pnl = trades[0].outcome.pnl
    assert pnl is not None and pnl.realized_gross_pnl_krw > 0  # 전체 gross 양(+)
    assert pnl.commission_krw > 0 and pnl.securities_transaction_tax_krw > 0
    assert pnl.realized_net_pnl_krw < pnl.realized_gross_pnl_krw  # 비용만큼 감소
    assert pnl.realized_r_multiple is not None


def test_net_and_gross_r_use_realized_position_denominator_after_pyramid(tmp_path):
    """추가매수 후 net/gross R은 관리가 실제 쓴 Position R을 공유하고 계획 R도 별도 보존한다."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.learning.measurement.shadow_trade_summary import gross_r
    from stockbot.shared.contracts.trade_journal import ExitReason, RMultipleBasis, TradeEvent

    book = _entered(tmp_path)  # 최초 1R/주 = 2,000원
    key = next(iter(book.positions))
    book._apply_pyramid_add(
        key, 10, price=74000.0, now=_NOW,
        snapshot=_snap(price=74000.0, best_ask_qty=100.0),
    )
    realized_psr = _pos(book, "005930").position.per_share_risk
    assert realized_psr != 2000.0
    book._force_full_exit(
        key, _pos(book, "005930"), exit_price=69000.0,
        reason=ExitReason.PROTECTIVE_STOP_HIT, now=_NOW,
        snapshot=_snap(price=69000.0, best_bid_qty=100.0),
    )

    trade = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])[0]
    assert trade.outcome is not None and trade.outcome.pnl is not None
    denominator = realized_psr * trade.outcome.closed_qty
    assert trade.outcome.risk_per_share == pytest.approx(realized_psr)
    assert trade.outcome.planned_risk_per_share == pytest.approx(2000.0)
    assert trade.outcome.r_multiple_basis is RMultipleBasis.REALIZED_ENTRY_MINUS_INITIAL_STOP
    assert trade.outcome.pnl.realized_r_multiple == pytest.approx(
        trade.outcome.pnl.realized_net_pnl_krw / denominator
    )
    assert gross_r(trade) == pytest.approx(
        trade.outcome.pnl.realized_gross_pnl_krw / denominator
    )
    assert trade.outcome.pnl.realized_r_multiple < gross_r(trade)


def test_d2_custom_cost_model_injected(tmp_path):
    """cost_model 주입 가능(0 요율 → net == gross·비용 0)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.markets.kr.cost_model import KrCostModel
    from stockbot.shared.contracts.trade_journal import TradeEvent

    book = ShadowBook(tmp_path, run_id=_RUN_ID,
                      cost_model=KrCostModel(commission_rate_pct=0.0, tax_rate_pct=0.0, slippage_bps=0.0))
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    pnl = build_closed_trades([TradeEvent.from_dict(e) for e in _events(tmp_path)])[0].outcome.pnl
    assert pnl.commission_krw == pytest.approx(0.0) and pnl.securities_transaction_tax_krw == pytest.approx(0.0)
    assert pnl.realized_net_pnl_krw == pytest.approx(pnl.realized_gross_pnl_krw)  # 비용 0 → net == gross


# ============================ D7 durable 페어링 (재시작/overnight·swing cohort 선결) ============================
_BOOK_FILE = "shadow_book.json"
_RUN_ID_2 = "counterfactual-20260628010000-cd34"  # 재시작 = 새 run_id namespace


def test_d7_persist_after_entry(tmp_path):
    book = _entered(tmp_path)
    path = tmp_path / _BOOK_FILE
    assert path.exists()
    data = json.loads(path.read_text(encoding="utf-8"))
    rec = data["positions"][_jk("005930")]
    assert rec["trade_id"] == _pos(book, "005930").trade_id
    assert rec["position"]["entry_price"] == 72000.0
    assert rec["position"]["qty_open"] == 50


def test_d7_restore_open_position_across_restart(tmp_path):
    book1 = _entered(tmp_path)
    tid = _pos(book1, "005930").trade_id
    # 새 프로세스 시뮬: 다른 run_id 로 같은 파티션에서 부팅 → 복원
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _has_pos(book2, "005930")
    sp = _pos(book2, "005930")
    assert sp.trade_id == tid  # 이전 run 의 trade_id 보존(새 run_id 아님)
    assert sp.position.entry_price == 72000.0 and sp.position.qty_open == 50


def test_d7_restored_position_closes_with_original_trade_id(tmp_path):
    """핵심 swing cross-restart 증명: run A 진입 → run B 재시작 복원 → run B 청산 → CLOSED 페어링(orphan 차단)."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent, TradeStatus

    book1 = _entered(tmp_path)  # run A 진입(ENTRY_SNAPSHOT/FILL durable)
    entry_tid = _pos(book1, "005930").trade_id
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # run B 재시작 복원
    book2.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # run B 청산(stop_hit)
    raw = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    trades = build_closed_trades(raw)
    assert len(trades) == 1
    ct = trades[0]
    assert ct.status == TradeStatus.CLOSED            # orphan 아님 = 페어링 성공
    assert ct.entry.trade_id == entry_tid             # ENTRY(run A) ↔ CLOSE(run B) 동일 trade_id
    assert ct.outcome is not None and ct.outcome.closed_qty == 50
    # 청산 후 book 비고, 영속 파일도 비어야(재시작 시 좀비 재생성 금지)
    assert not _has_pos(book2, "005930")
    assert json.loads((tmp_path / _BOOK_FILE).read_text(encoding="utf-8"))["positions"] == {}


def test_d7_restore_preserves_high_water(tmp_path):
    """복원이 trade_id 뿐 아니라 full Position(high_water 등)을 보존 — trail/breakeven 충실도."""
    book1 = _entered(tmp_path)
    book1.consider_manage("005930", _snap(price=78000.0), now=_NOW)  # HOLD·high_water 상승
    hw = _pos(book1, "005930").position.high_water_price
    assert hw > 72000.0  # 상승 확인
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _pos(book2, "005930").position.high_water_price == hw  # entry 로 리셋 아님


def test_d7_persist_includes_low_water(tmp_path):
    """W6-S1b: 직렬화에 low_water_price 포함(진입 직후 = 진입가 초기 극값)."""
    _entered(tmp_path)
    rec = json.loads((tmp_path / _BOOK_FILE).read_text(encoding="utf-8"))["positions"][_jk("005930")]
    assert "low_water_price" in rec["position"]
    assert rec["position"]["low_water_price"] == 72000.0  # M-excursions init = entry_price


def test_d7_restore_preserves_low_water(tmp_path):
    """W6-S1b: 복원이 low_water_price(MAE 축)도 보존 — MAE 소싱 충실도(entry 리셋 아님)."""
    book1 = _entered(tmp_path)
    book1.consider_manage("005930", _snap(price=70500.0), now=_NOW)  # 하락(스톱 70000 미도달)·low_water↓
    lw = _pos(book1, "005930").position.low_water_price
    assert lw == 70500.0  # 진입가 아래 running low 추적
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _pos(book2, "005930").position.low_water_price == lw  # 복원 보존


def test_d7_restore_low_water_absent_is_none(tmp_path):
    """W6-S1b 하위호환: 구 레코드(low_water_price 키 부재) 복원 → None(미추적·crash 금지)."""
    _entered(tmp_path)
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    del data["positions"][_jk("005930")]["position"]["low_water_price"]  # 구 파일 시뮬
    path.write_text(json.dumps(data), encoding="utf-8")
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _has_pos(book2, "005930")
    assert _pos(book2, "005930").position.low_water_price is None


def test_d7_no_reentry_for_restored_symbol(tmp_path):
    _entered(tmp_path)  # run A 진입(영속)
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # 복원
    # 같은 종목 would_trigger 후보 재등장 → 종목당 1 거울(복원된 포지션과 중복 진입 금지)
    assert book2.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is False


def test_d7_corrupt_book_is_fail_soft(tmp_path):
    (tmp_path / _BOOK_FILE).write_text("{ not valid json", encoding="utf-8")
    book = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # crash 금지
    assert book.positions == {}  # 손상 → 빈 book(honest·fail-soft)


# ==================== 0순위(2026-07-03): strategy_id=None 좀비 차단 (진입 불변식 + 복원 evict) ====================
# shadow book 불변식 = "관리 가능한(strategy_id 있는) 포지션만 보유". strategy_id 부재 포지션은
# eod_flatten·anticipatory·전략별 manage 어느 관리 정책도 못 받아 좀비화(스톱 미도달 시 무한 보유·
# gross/heat 노출 영구 점유)한다 → 진입 시 거부·복원 시 evict.


def test_entry_rejected_when_strategy_unresolvable(tmp_path):
    """등록 playbook 없어 strategy_id 도출 불가한 후보는 반사실 진입 거부(관리불가 좀비 생성 차단)."""
    book = _book(tmp_path)
    # 미등록 playbook → resolve_strategy None → strategy_id None
    rejected = book.consider_entry(
        _cand(allowed_playbooks=("UNKNOWN_PB",)), _snap(price=72000.0), would_trigger=True, now=_NOW
    )
    assert rejected is False
    assert book.positions == {}


def test_entry_rejected_when_playbooks_empty(tmp_path):
    """allowed_playbooks 비어 있는 후보도 진입 거부(strategy_id None 경로)."""
    book = _book(tmp_path)
    rejected = book.consider_entry(
        _cand(allowed_playbooks=()), _snap(price=72000.0), would_trigger=True, now=_NOW
    )
    assert rejected is False
    assert book.positions == {}


def test_arm_rejected_when_strategy_unresolvable(tmp_path):
    """R2 이월(R1 S3-1): PULLBACK_LIMIT ARM 도 strategy None 후보를 *약정 시점*에 거부한다(live parity).
    이전엔 pending ARM 으로 gross/dedup 커밋을 점유한 뒤 체결(_open)에서야 거부돼 거부 시점이 비대칭이었다."""
    book = _book(tmp_path)
    armed = book.consider_entry(
        _cand(allowed_playbooks=("UNKNOWN_PB",), scenario_stop=70000.0),
        _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    assert armed is False
    assert book.pending_limits == {}   # 슬롯 헛점유 없음(gross/dedup 커밋 보존)
    assert book.positions == {}


def test_restore_evicts_legacy_position_without_strategy_id(tmp_path):
    """0순위: 진입 불변식 이전 stamp 된 strategy_id=None 레거시 포지션은 복원 시 evict(좀비 슬롯 점유 차단).
    strategy_id 있는 포지션은 정상 복원(회귀 방지)."""
    # run A: 정상 진입 2건(strategy_id 스탬프됨) → 영속
    book1 = _book(tmp_path)
    assert book1.consider_entry(_cand("005930"), _snap("005930", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    assert book1.consider_entry(_cand("000660"), _snap("000660", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    # 레거시 시뮬: 000660 의 strategy_id 를 None 으로(P1 스탬프 이전 상태 재현)
    assert data["positions"][_jk("000660")]["position"]["strategy_id"] is not None  # 스탬프 확인
    data["positions"][_jk("000660")]["position"]["strategy_id"] = None
    path.write_text(json.dumps(data), encoding="utf-8")
    # run B 재시작 복원
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _has_pos(book2, "005930")      # strategy_id 있음 → 복원(회귀 방지)
    assert not _has_pos(book2, "000660")   # strategy_id None → evict(좀비 차단)


# ─────────────── R4-a-2 (R4-orphan): evict = 강제 청산 이벤트화(orphan 차단·alpha-excluded) ───────────────
# 과거 evict 는 book 에서만 빼(TRADE_CLOSED 미emit) 이전 run ENTRY 만 남은 orphan(build_closed_trades
# 영구 OPEN·대시보드 빈칸)이 됐다. 이제 evict 도 강제 청산 한 종류(EXIT_SIGNAL+exit FILL+TRADE_CLOSED,
# EVICTED_NO_STRATEGY·alpha-excluded)로 emit → orphan 이 CLOSED 로 페어링(오픈 목록 제외).


def test_restore_evict_emits_trade_closed_no_orphan(tmp_path):
    """evict n건 → TRADE_CLOSED n건(1:1)·build_closed_trades 에서 OPEN 아님·alpha_eligible=False."""
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent, TradeStatus

    # run A: 정상 진입(strategy_id 스탬프) → 영속(ENTRY_SNAPSHOT/FILL durable)
    book1 = _book(tmp_path)
    assert book1.consider_entry(_cand("005930"), _snap("005930", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    entry_tid = _pos(book1, "005930").trade_id
    # 레거시 시뮬: strategy_id 를 None 으로(P1 스탬프 이전 좀비 재현) + last_seen_price 주입
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    data["positions"][_jk("005930")]["position"]["strategy_id"] = None
    data["positions"][_jk("005930")]["last_seen_price"] = 71000.0  # evict 체결가 소스(관측가)
    path.write_text(json.dumps(data), encoding="utf-8")
    # run B 재시작: 좀비 evict → 강제 청산 emit
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert not _has_pos(book2, "005930")            # book 잔존 0(좀비 슬롯 해방)
    evs = _events(tmp_path)
    types = [e["event_type"] for e in evs]
    assert types.count("TRADE_CLOSED") == 1           # evict 1건 → TRADE_CLOSED 1건(1:1)
    assert "EXIT_SIGNAL" in types
    closed_ev = next(e for e in evs if e["event_type"] == "TRADE_CLOSED")
    assert closed_ev["payload"]["exit_reason"] == "EVICTED_NO_STRATEGY"
    assert closed_ev["trade_id"] == entry_tid         # 이전 run ENTRY 와 동일 trade_id(페어링)
    # build_closed_trades: orphan(OPEN) 아님 = CLOSED 로 페어링
    trades = build_closed_trades([TradeEvent.from_dict(e) for e in evs])
    assert len(trades) == 1
    ct = trades[0]
    assert ct.status is TradeStatus.CLOSED            # 영구 OPEN 아님(orphan 해소)
    assert ct.alpha_eligible is False                 # EVICTED_NO_STRATEGY ∈ ALPHA_EXCLUDED


def test_restore_evict_accrues_after_equity_restore_and_persists_full_book(tmp_path):
    """R4-a 검수 S2 회귀 핀: evict 는 전체 복원 완료 후 일괄 실행.

    구 결함: positions 루프 도중 _force_full_exit → ①accrue 가 이후 equity 복원의 무조건 대입에
    덮여 게이트 회계 = 복원 base 그대로(evict 손실 소실) ②내부 _persist 가 아직 복원 안 된 뒤쪽
    섹션(잔여 포지션·equity)이 빠진 부분 book 을 디스크에 씀. 신 코드: base + evict net(손실이면
    base 미만) + 완전-복원 book persist.
    """
    # run A: 좀비가 될 포지션을 먼저 진입(positions dict 순서 = 삽입 순서 → evict 가 뒤 심볼보다
    # 먼저 처리되는 구-결함 최악 순서를 고정), 정상 포지션을 나중에.
    book1 = _book(tmp_path)
    assert book1.consider_entry(_cand("000660"), _snap("000660", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    assert book1.consider_entry(_cand("005930"), _snap("005930", price=72000.0),
                                would_trigger=True, now=_NOW) is True
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    data["positions"][_jk("000660")]["position"]["strategy_id"] = None   # 좀비화
    data["positions"][_jk("000660")]["last_seen_price"] = 71000.0        # 손실 evict(체결가 관측가)
    data["equity"]["realized_net_total_krw"] = 5000.0               # 복원될 게이트 회계 base
    path.write_text(json.dumps(data), encoding="utf-8")
    # run B 재시작
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    # ① accrue 가 복원 base 위에 가산(손실 evict → base 미만). 구 결함이면 정확히 base(5000.0).
    assert book2._realized_net_total_krw < 5000.0
    # ② evict 가 유발한 persist 가 완전-복원 book 을 씀: 정상 포지션·최종 equity 포함.
    data2 = json.loads(path.read_text(encoding="utf-8"))
    assert _jk("005930") in data2["positions"]        # 구 결함이면 mid-loop persist 로 누락
    assert _jk("000660") not in data2["positions"]    # evict 잔존 0(bare 000660 도 부재)
    assert "000660" not in data2["positions"]         # evict 임시 bare 키도 persist 잔존 0
    assert abs(data2["equity"]["realized_net_total_krw"] - book2._realized_net_total_krw) < 1e-6


def test_restore_evict_uses_entry_price_when_no_last_seen(tmp_path):
    """체결가 소스: last_seen_price 부재 시 entry 가로 청산(날조 금지). exit FILL 가격 = entry_price."""
    book1 = _book(tmp_path)
    book1.consider_entry(_cand("005930"), _snap("005930", price=72000.0), would_trigger=True, now=_NOW)
    path = tmp_path / _BOOK_FILE
    data = json.loads(path.read_text(encoding="utf-8"))
    data["positions"][_jk("005930")]["position"]["strategy_id"] = None
    data["positions"][_jk("005930")]["last_seen_price"] = None  # 관측가 부재
    path.write_text(json.dumps(data), encoding="utf-8")
    ShadowBook(tmp_path, run_id=_RUN_ID_2)  # 복원 → evict → entry 가 청산
    fills = [e for e in _events(tmp_path)
             if e["event_type"] == "FILL" and e["payload"].get("side") == "LONG"]
    # 진입 FILL(72000) + 청산 FILL(entry 가 72000·slippage flat) — 둘 다 72000
    exit_fill = fills[-1]
    assert exit_fill["payload"]["price_krw"] == 72000.0  # entry_price fallback(날조 아님)


def test_d7_persist_failure_does_not_kill_entry(tmp_path, monkeypatch):
    book = _book(tmp_path)
    import stockbot.app.runtime.shadow_lifecycle as mod

    def _boom(*a, **k):
        raise OSError("disk full")

    monkeypatch.setattr(mod, "write_json", _boom)
    # 영속 실패해도 진입 자체는 성공(반사실 흐름 보호·fail-soft)
    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW) is True
    assert _has_pos(book, "005930")


# ============================================================ 슬라이스 2.5: PULLBACK_LIMIT resting limit
# order_loop 충실 미러(order_loop.py:1899-1992): PULLBACK_LIMIT 은 관측가 즉시 진입이 아니라 앵커(limit_price)에
# buy LIMIT 을 rest 하고 limit_price 로 사이징한다. 체결은 가격이 앵커로 풀백(price<=limit)할 때 앵커에서 일어난다.
# 미체결은 stale/계획무효로 reap. deep-review MAJOR-2(shadow 가 앵커 위 관측가에 즉시 진입+오사이징) 해소.

def _pullback_cand(symbol: str = "005930", *, scenario_stop: float = 70000.0):
    # 풀백 플레이북(IMMEDIATE 없음). limit_price 는 호출부가 명시.
    return _cand(symbol, allowed_playbooks=("SWING_PULLBACK_BUY",), scenario_stop=scenario_stop)


def test_pullback_limit_arms_pending_not_immediate_position(tmp_path):
    book = _book(tmp_path)
    # 관측가(73000)는 앵커(72000) 위 = 풀백 대기. order_loop 은 resting limit 만 걸고 진입 0.
    armed = book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    assert armed is True
    assert _has_pend(book, "005930")     # 무장됨
    assert book.positions == {}                # 즉시 포지션 0(팬텀 진입 차단)
    assert _events(tmp_path) == []             # 체결 전 = trade_events 0


def test_pullback_limit_sized_on_limit_not_observed_price(tmp_path):
    # MAJOR-2 핵심: per_share_risk = limit_price - stop (관측가 아님). limit=72000 stop=70000 → R=2000.
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    pl = _pend(book, "005930")
    assert pl.per_share_risk == 2000.0         # limit(72000) - stop(70000), NOT 73000 - 70000
    assert pl.limit_price == 72000.0


def test_pullback_fills_at_anchor_on_pullback(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    # 가격이 앵커로 풀백(정확히 72000) → 체결.
    book.consider_pending("005930", _snap(price=72000.0), now=_NOW)
    assert not _has_pend(book, "005930")
    assert _has_pos(book, "005930")
    pos = _pos(book, "005930").position
    assert pos.entry_price == 72000.0          # 앵커 체결
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert len(fills) == 1 and fills[0]["payload"]["price_krw"] == 72000.0


def test_pullback_arm_freezes_market_regime_into_fill_snapshot(tmp_path):
    """W5-L1b: PULLBACK_LIMIT ARM 시점 regime_state 가 prov 로 동결(D7 왕복 대상)돼 나중 체결 tick 의
    ENTRY_SNAPSHOT feature_snapshot["market_regime"] 가 된다(결정 tick 값·look-ahead-safe)."""
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, regime_state="bear",
    )
    book.consider_pending("005930", _snap(price=72000.0), now=_NOW)  # 앵커 풀백 체결
    fs = next(
        e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT"
    )["payload"]["feature_snapshot"]
    assert fs["market_regime"] == "bear"


def test_pullback_fills_at_anchor_not_lower_observed_tick(tmp_path):
    # look-back 낙관 회피: 관측가가 앵커보다 더 낮아도(71500) 체결가는 앵커(72000) — resting limit 의 canonical 체결.
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=71500.0), now=_NOW)  # 앵커 아래·stop(70000) 위
    pos = _pos(book, "005930").position
    assert pos.entry_price == 72000.0          # 71500 이 아니라 앵커 72000


def test_pullback_holds_while_price_above_anchor(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=72500.0), now=_NOW)  # 아직 앵커 위 = 풀백 안 옴
    assert _has_pend(book, "005930")     # 보류
    assert book.positions == {}


def test_pullback_gap_down_fills_at_anchor_then_stops_out(tmp_path):
    # deep-review MAJOR: gap-through to <= stop is NOT a cancel. A buy LIMIT must cross limit_price first →
    # it FILLED@anchor; the loss is then recorded by manage's stop-out (dropping it = upward cohort bias).
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    # price gaps to 69000 (below stop 70000) → fills at anchor 72000 (not reaped, not at 69000).
    book.consider_pending("005930", _snap(price=69000.0), now=_NOW)
    assert not _has_pend(book, "005930")
    assert _has_pos(book, "005930")
    assert _pos(book, "005930").position.entry_price == 72000.0   # 앵커 체결(취소 X)
    # next tick: manage stops it out at the observed price → the LOSS is recorded (not deleted).
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)
    assert not _has_pos(book, "005930")                              # stopped out
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1                                            # 손실 trade 가 cohort 에 기록됨


def test_pullback_reaped_on_stale_timeout(tmp_path):
    book = ShadowBook(tmp_path, run_id=_RUN_ID, limit_timeout_sec=60.0)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    later = _NOW + timedelta(seconds=120)       # > timeout 60s, 가격은 여전히 앵커 위(미체결)
    book.consider_pending("005930", _snap(price=72500.0), now=later)
    assert not _has_pend(book, "005930")  # stale reap
    assert book.positions == {}


def test_pending_stale_reaped_even_without_price(tmp_path):
    # 영구 가격결손(상폐 등) pending: stale-reap 은 가격 무관 → 슬롯 누수 차단(snapshot=None 으로도 reap).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, limit_timeout_sec=60.0)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    later = _NOW + timedelta(seconds=120)  # > timeout
    book.consider_pending("005930", None, now=later)  # 가격 없음(poll gap)이지만 stale → reap
    assert not _has_pend(book, "005930")


def test_pending_no_price_holds_when_not_stale(tmp_path):
    # 가격결손이지만 아직 stale 아님 → 보류(reap 도 fill 도 안 함·날조 0).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, limit_timeout_sec=600.0)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", None, now=_NOW + timedelta(seconds=30))  # < timeout
    assert _has_pend(book, "005930")  # 보류


def test_pending_volume_gone_reaps_before_fill(tmp_path):
    # M-U7: forecast_gated=False 구거동 — rvol 건조 단독 → pending 취소.
    book = ShadowBook(
        tmp_path, run_id=_RUN_ID,
        reap_params=ReapParams(rvol_floor=1.0, forecast_gated=False),
    )
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    assert _has_pend(book, "005930")
    book.consider_pending("005930", _snap(price=72500.0), 0.5, now=_NOW)
    assert not _has_pend(book, "005930")
    assert book.positions == {}  # 취소만·진입 0(fill-before-stop 편향 없음)


def test_pending_volume_present_no_reap(tmp_path):
    # rvol >= floor → reap 안 함(보류·다음 풀백 대기).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, reap_params=ReapParams(rvol_floor=1.0))
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=72500.0), 2.5, now=_NOW)  # 앵커 위·rvol 정상
    assert _has_pend(book, "005930")  # 보류


def test_pending_volume_none_fail_open_no_reap(tmp_path):
    # rvol None(생산자 없음) → VOLUME_GONE 미평가(fail-open) → reap 안 함(보류).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, reap_params=ReapParams(rvol_floor=1.0))
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=72500.0), None, now=_NOW)
    assert _has_pend(book, "005930")  # 보류(None ≠ 건조)


def test_pullback_limit_tick_rounded_down_like_order_loop(tmp_path):
    # order_loop.py:2004: 매수 LIMIT 을 KR 호가단위로 내림. shadow 도 동일(72050 → 72000·tick 100). 사이징도 정렬가.
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72050.0,
    )
    pl = _pend(book, "005930")
    assert pl.limit_price == 72000.0           # 72050 내림 → 72000
    assert pl.per_share_risk == 2000.0         # 72000 - 70000 (raw 72050 아님)


def test_pending_corrupt_submitted_at_self_heals(tmp_path):
    # deep-review MAJOR/⑫: future-dated submitted_at(clock-skew) → decide_stale_timeout raises. consider_pending
    # 은 이를 corrupt 로 reap(self-heal) — raise 를 흘려 매 패스 shadow step 을 죽이지 않게.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, limit_timeout_sec=60.0)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    # poison: submitted_at 을 미래로(now 보다 +2h) — clock-skew 시뮬
    _pend(book, "005930").submitted_at = (_NOW + timedelta(hours=2)).isoformat()
    book.consider_pending("005930", _snap(price=73000.0), now=_NOW)  # raise 안 함
    assert not _has_pend(book, "005930")   # corrupt reap(self-heal)


def test_corrupt_pending_limit_skipped_on_restore(tmp_path):
    # PendingLimit.__post_init__ 가 손상(limit<=stop) 복원을 거부 → _restore 가 그 항목만 skip(슬롯 점유 차단).
    import json as _json
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand("000001"), _snap("000001", price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    raw = _json.loads((tmp_path / _BOOK_FILE).read_text(encoding="utf-8"))
    # F2: pending 복합키 = SWING_PULLBACK_BUY → S03s_pullback_swing.
    raw["pending_limits"][_jk("000001", "S03s_pullback_swing")]["limit_price"] = 65000.0  # < stop → 손상
    (tmp_path / _BOOK_FILE).write_text(_json.dumps(raw))
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert book2.pending_limits == {}            # 손상 pending skip(honest·fail-soft)


def test_invalid_limit_timeout_rejected(tmp_path):
    with pytest.raises(ValueError):
        ShadowBook(tmp_path, run_id=_RUN_ID, limit_timeout_sec=float("nan"))


def test_pullback_no_arm_when_limit_at_or_below_stop(tmp_path):
    book = _book(tmp_path)
    # limit(70000) <= stop(70000) → per_share_risk<=0 → 무장 거부(honest)
    armed = book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=70000.0,
    )
    assert armed is False and book.pending_limits == {}


def test_pullback_no_double_arm_same_symbol(tmp_path):
    book = _book(tmp_path)
    a1 = book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    a2 = book.consider_entry(
        _pullback_cand(), _snap(price=73500.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    assert a1 is True and a2 is False and len(book.pending_limits) == 1


def test_immediate_intent_still_enters_at_observed_price(tmp_path):
    # 하위호환 + 명시 IMMEDIATE: 관측가 즉시 진입(앵커 모델 우회).
    book = _book(tmp_path)
    opened = book.consider_entry(
        _cand(), _snap(price=72000.0), would_trigger=True, now=_NOW, intent=TriggerIntent.IMMEDIATE,
    )
    assert opened is True
    assert _pos(book, "005930").position.entry_price == 72000.0


def test_pending_limit_survives_restart_then_fills(tmp_path):
    # D7: 무장된 resting limit 영속 → 재시작 복원 → 풀백 시 체결(cross-run resting).
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)          # 재시작 복원
    assert _has_pend(book2, "005930")
    book2.consider_pending("005930", _snap(price=72000.0), now=_NOW)  # 새 run 에서 풀백 체결
    assert _has_pos(book2, "005930")
    assert _pos(book2, "005930").position.entry_price == 72000.0


def test_pending_limit_l1_partial_fill_is_durable_and_accumulates(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )

    book.consider_pending(
        "005930", _snap(price=72000.0, best_ask_qty=10.0), now=_NOW,
    )

    assert _pos(book, "005930").position.qty_open == 10
    pending = next(iter(book.pending_limits.values()))
    assert pending.qty == 40
    assert pending.target_qty == 50
    assert pending.filled_qty == 10
    entry = next(e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT")
    assert entry["payload"]["target_qty"] == 50
    first_fill = next(e for e in _events(tmp_path) if e["event_type"] == "FILL")
    assert first_fill["payload"]["qty"] == 10
    assert first_fill["payload"]["fill_fidelity"] == "L1_CAPPED"
    assert first_fill["payload"]["fill_model_revision"] == "kr_l1_counterfactual.v3"
    assert first_fill["payload"]["quote_as_of"] == _TS
    assert first_fill["payload"]["requested_qty"] == 50
    assert first_fill["payload"]["filled_qty"] == 10
    assert first_fill["payload"]["unfilled_qty"] == 40
    assert first_fill["payload"]["fill_outcome"] == "PARTIAL"
    assert first_fill["payload"]["execution_condition"] == "LIMIT_TOUCH"
    assert first_fill["payload"]["latency_assumption_ms"] is None

    restored = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _pos(restored, "005930").position.qty_open == 10
    assert next(iter(restored.pending_limits.values())).qty == 40
    restored.consider_pending(
        "005930", _snap(price=71900.0, best_ask_qty=15.0), now=_NOW + timedelta(seconds=1),
    )
    assert _pos(restored, "005930").position.qty_open == 25
    assert next(iter(restored.pending_limits.values())).qty == 25

    restored.consider_pending(
        "005930", _snap(price=71800.0, best_ask_qty=25.0), now=_NOW + timedelta(seconds=2),
    )
    assert not _has_pend(restored, "005930")
    assert _pos(restored, "005930").position.qty_open == 50
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert [e["payload"]["qty"] for e in fills] == [10, 15, 25]
    assert len({e["event_id"] for e in fills}) == 3


def test_sell_l1_partial_fill_keeps_exit_intent_until_quantity_conserved(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    book.consider_manage(
        "005930", _snap(price=69000.0, best_bid_qty=10.0), now=_NOW + timedelta(seconds=1),
    )

    pos = _pos(book, "005930")
    assert pos.position.qty_open == 40
    assert pos.pending_exit is not None
    assert pos.pending_exit.exit_qty == 40
    assert not [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]

    restored = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    restored.consider_manage(
        "005930", _snap(price=69100.0, best_bid_qty=15.0), now=_NOW + timedelta(seconds=2),
    )
    assert _pos(restored, "005930").position.qty_open == 25
    assert _pos(restored, "005930").pending_exit.exit_qty == 25

    restored.consider_manage(
        "005930", _snap(price=69200.0, best_bid_qty=25.0), now=_NOW + timedelta(seconds=3),
    )
    assert not _has_pos(restored, "005930")
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    exit_fills = fills[1:]
    assert [e["payload"]["qty"] for e in exit_fills] == [10, 15, 25]
    assert all(e["payload"]["fill_fidelity"] == "L1_CAPPED" for e in exit_fills)
    closed = next(e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED")
    assert closed["payload"]["closed_qty"] == 50


# ============================================================ 슬라이스 2.6-③: 실거래 충실 slippage
# MARKET 체결(IMMEDIATE 진입·청산 SELL)은 관측가보다 불리하게(매수↑·매도↓). LIMIT 체결(PULLBACK 앵커)은 0.
# net-R 이 실거래를 예측해야 소액 실계좌 전환이 건전(원칙 G). apply_slippage=False(기본)=관측가 그대로.

def _snap_book(symbol="005930", *, price=72000.0, bid=None, ask=None):
    return PriceSnapshot(symbol=symbol, ts_iso=_TS, price=price, bid=bid, ask=ask)


def test_immediate_entry_slipped_up_flat_fallback(tmp_path):
    # 호가 결손 → flat fallback(cost_model.slippage_bps=5). 72000*(1+0.0005)=72036 → F1② KR 호가 정렬(매수 올림·
    # tick 100) = 72100(비정렬가 72036 = 시장에 없는 가격 제거). qty=arrival 기준 50(사이징은 arrival 불변).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    pos = _pos(book, "005930").position
    assert pos.entry_price == pytest.approx(72100.0)           # 관측가↑(불리)+호가 올림 정렬(F1②)
    assert pos.per_share_risk == pytest.approx(2100.0)         # fill(72100) - stop(70000)(Position 계약·재계산)
    assert pos.qty_initial == 50                               # arrival psr(2000) 기준 사이징


def test_immediate_entry_no_slippage_when_disabled(tmp_path):
    # apply_slippage=False(기본) → 관측가 그대로(byte-identical).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=False)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert _pos(book, "005930").position.entry_price == 72000.0


def test_immediate_entry_slipped_by_live_half_spread(tmp_path):
    # 라이브 bid/ask 있으면 half-spread + taker(1bp). spread=200/72000*1e4=27.78bps → frac=(13.89+1)/1e4 →
    # 72000*1.0014889=72107.2 → F1② 호가 올림 정렬(tick 100) = 72200.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(
        _cand(scenario_stop=70000.0), _snap_book(price=72000.0, bid=71900.0, ask=72100.0),
        would_trigger=True, now=_NOW,
    )
    raw = 72000.0 * (1.0 + (200.0 / 72000.0 * 10000.0 / 2.0 + 1.0) / 10000.0)  # 72107.2(정렬 전)
    assert raw == pytest.approx(72107.2)
    assert _pos(book, "005930").position.entry_price == pytest.approx(72200.0)  # ceil to KR tick(F1②)
    assert _pos(book, "005930").position.entry_price > 72000.0


def test_exit_slipped_down(tmp_path):
    # 청산 MARKET SELL: 관측가↓. stop_hit at 69000 → 69000*(1-0.0005)=68965.5 → F1② 호가 내림 정렬(매도 불리·
    # tick 100) = 68900(flat fallback + 정렬).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit 완전청산
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    exit_fill = next(e for e in fills if e["payload"]["price_krw"] < 70000.0)
    assert exit_fill["payload"]["price_krw"] == pytest.approx(68900.0)  # floor(68965.5) to KR tick(F1②)


def test_pullback_fill_no_slippage_even_when_enabled(tmp_path):
    # LIMIT 체결은 slippage 0(내가 가격을 정함) — apply_slippage=True 여도 앵커 그대로.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap_book(price=73000.0, bid=72900.0, ask=73100.0),
        would_trigger=True, now=_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap_book(price=72000.0, bid=71900.0, ask=72100.0), now=_NOW)
    assert _pos(book, "005930").position.entry_price == 72000.0   # 앵커(slippage 0)


def test_pullback_roundtrip_to_closed_trade_at_anchor(tmp_path):
    from stockbot.learning.exit_attribution import build_closed_trades
    from stockbot.shared.contracts.trade_journal import TradeEvent
    book = _book(tmp_path)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=72000.0), now=_NOW)   # 앵커 체결
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)    # stop_hit 완전청산
    events = [TradeEvent.from_dict(e) for e in _events(tmp_path)]
    closed = build_closed_trades(events)
    assert len(closed) == 1
    assert closed[0].status.value == "CLOSED"
    assert closed[0].entry.entry_avg_fill_price_krw == 72000.0       # 앵커 진입 보존
    assert closed[0].entry.setup_archetype == "SWING_PULLBACK_BUY"   # D1 archetype: pullback 체결 경로 보존


# ============================================================ 슬라이스 2.6-④: 실거래 충실 stop-source(ATR sizer)
# sizer 주입 시 shadow 는 scenario_stop 이 아니라 order_loop 과 동일한 ATR sizer stop(atr_mult x ATR·support_floor
# lowering·RiskSizer.size_long)을 쓴다 → cohort R 분모(per_share_risk)가 실거래와 일치. 미주입(기본)=scenario_stop.

def test_immediate_entry_uses_atr_sizer_stop_not_scenario(tmp_path):
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=sp)
    book.consider_entry(
        _cand(scenario_stop=70000.0, market_cap_krw=5.0e11), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0,
    )
    pos = _pos(book, "005930").position
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11),
    )
    assert pos.initial_stop == expect.stop_loss        # order_loop 과 동일 ATR sizer stop
    assert pos.initial_stop != 70000.0                 # scenario_stop 아님
    assert pos.qty_initial == expect.qty               # sizer qty(notional cap 포함)
    assert pos.per_share_risk == pytest.approx(72000.0 - expect.stop_loss)


def test_no_entry_without_atr_when_sizer_injected(tmp_path):
    from stockbot.shared.quant.risk_sizer import SizingParams
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams())
    # ATR 부재 → size_long invalid_inputs → no entry(order_loop 동형: get_atr None → _finite_or_zero 0 → 무진입).
    opened = book.consider_entry(
        _cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW, atr=None,
    )
    assert opened is False and book.positions == {}


def test_sizer_not_injected_uses_scenario_stop(tmp_path):
    # 기본(sizing_params=None) → scenario_stop(byte-identical 기존 경로·atr 무시).
    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    book.consider_entry(
        _cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW, atr=500.0,
    )
    assert _pos(book, "005930").position.initial_stop == 70000.0   # scenario_stop


# ---- W2-S5b: min-floor style wiring (eod_flatten → size_long) ----
# 단타(eod_flatten) 구조 스톱 min-floor 하한 0.5ATR(DAY) vs 1.0ATR(SWING) 이 consider_entry →
# _resolve_stop_qty → size_long 으로 흘러 실제 stop 을 바꾸는지(order_loop parity 배선).

def _eod_flatten_stop(tmp_path, *, eod_flatten: bool) -> float:
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    sub = tmp_path / ("day" if eod_flatten else "swing")
    book = ShadowBook(sub, run_id=_RUN_ID, sizing_params=sp)
    book.consider_entry(
        _cand(scenario_stop=70000.0, market_cap_krw=5.0e11), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0,
        structure_stop=71990.0,  # 진입가 초근접 → min-floor 발동
        eod_flatten=eod_flatten,
    )
    stop = _pos(book, "005930").position.initial_stop
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11), structure_stop=71990.0, eod_flatten=eod_flatten,
    )
    assert stop == expect.stop_loss  # size_long(eod_flatten) 과 동일 stop(배선 확인)
    return stop


def test_immediate_eod_flatten_tightens_min_floor_stop(tmp_path):
    """DAY(eod_flatten=True) 0.5ATR 하한 → SWING(1.0ATR)보다 타이트한 stop(진입가에 근접)."""
    day_stop = _eod_flatten_stop(tmp_path, eod_flatten=True)
    swing_stop = _eod_flatten_stop(tmp_path, eod_flatten=False)
    assert day_stop == 71750.0   # 72000 - 0.5*500 (DAY min-floor)
    assert swing_stop == 71500.0  # 72000 - 1.0*500 (SWING min-floor)
    assert day_stop > swing_stop  # eod_flatten 이 실제 거동을 바꿈(파리티 no-op 아님)


def test_immediate_eod_flatten_default_false_is_swing(tmp_path):
    """eod_flatten 미지정(default False) = SWING 하한 = byte-identical(하위호환)."""
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=sp)
    book.consider_entry(
        _cand(scenario_stop=70000.0, market_cap_krw=5.0e11), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0, structure_stop=71990.0,
    )
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11), structure_stop=71990.0,
    )
    assert _pos(book, "005930").position.initial_stop == expect.stop_loss


def test_pullback_arm_eod_flatten_flows_to_sizer(tmp_path):
    """PULLBACK_LIMIT(consider_arm_limit) 경로도 eod_flatten → size_long 배선(DAY 하한 타이트)."""
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=sp)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=500.0,
        structure_stop=71990.0, eod_flatten=True,
    )
    pl = _pend(book, "005930")
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11), structure_stop=71990.0, eod_flatten=True,
    )
    assert pl.stop == expect.stop_loss  # DAY 0.5ATR 하한이 ARM stop 에 반영


def test_pullback_arm_uses_atr_sizer_stop(tmp_path):
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=sp)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0, atr=500.0, support_floor=71000.0,
    )
    pl = _pend(book, "005930")
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11), support_floor=71000.0,
    )
    assert pl.stop == expect.stop_loss                 # ATR sizer stop(support_floor lowering)
    assert pl.qty == expect.qty


def test_immediate_entry_sizer_and_slippage_combined(tmp_path):
    # 프로덕션 구성(observe main): apply_slippage=True AND sizer 주입. entry=arrival*(1+slip), stop=ATR sizer,
    # per_share_risk = slipped_fill - sizer_stop(Position 계약). 둘 다 동시 동작 검증.
    from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams, classify_market_cap_tier
    sp = SizingParams()
    book = ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=sp, apply_slippage=True)
    book.consider_entry(
        _cand(scenario_stop=70000.0, market_cap_krw=5.0e11), _snap(price=72000.0),
        would_trigger=True, now=_NOW, atr=500.0,  # 호가 결손 → flat 5bp slippage
    )
    pos = _pos(book, "005930").position
    expect = RiskSizer(sp).size_long(
        entry_price=72000.0, atr=500.0, account_equity=book._nominal_equity,
        tier=classify_market_cap_tier(5.0e11),
    )
    assert pos.initial_stop == expect.stop_loss            # ATR sizer stop(arrival 기준)
    assert pos.entry_price == pytest.approx(72100.0)       # 72036 → F1② 호가 올림 정렬(tick 100)
    assert pos.per_share_risk == pytest.approx(72100.0 - expect.stop_loss)  # fill(72100) - stop
    assert pos.qty_initial == expect.qty                   # sizer qty(arrival 기준·불변)


# ============================================================ 슬라이스 2.6-②: stale-protection(가격결손 포지션)
# order_loop _stale_protection 미러: 연속 blind ∧ 마지막 관측가가 danger zone(stop<last<=stop+proximity_r*R)면
# 선제 flatten(DATA_STALE_FORCED_EXIT) — 가격결손 중 stop 근처 손실이 cohort 에서 누락되지 않게. 멀면 held.

def test_stale_protection_flattens_near_stop_after_blind(tmp_path):
    # F-7(F-6 미러): 판정 축 = 경과 초(grace 60s 기본). blind_since = 첫 blind 관측 시각.
    book = _book(tmp_path)  # grace=60s, proximity_r=0.5; entry 72000 stop 70000 R=2000 → danger (70000,71000]
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW)  # danger-zone last_seen, HOLD(>stop)
    assert _has_pos(book, "005930")
    book.consider_stale("005930", now=_NOW + timedelta(seconds=10))  # 에피소드 시작(elapsed 0)
    book.consider_stale("005930", now=_NOW + timedelta(seconds=40))  # elapsed 30s < 60
    assert _has_pos(book, "005930")          # 아직 grace 미달
    book.consider_stale("005930", now=_NOW + timedelta(seconds=75))  # elapsed 65s >= 60 → danger → flatten
    assert not _has_pos(book, "005930")
    sigs = [e for e in _events(tmp_path) if e["event_type"] == "EXIT_SIGNAL"]
    assert sigs[-1]["payload"]["exit_reason"] == "DATA_STALE_FORCED_EXIT"
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1                     # 손실 trade 가 cohort 에 기록됨(누락 X)
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert any(f["payload"]["price_krw"] == 70500.0 for f in fills)  # 마지막 관측가에 청산


def test_stale_protection_holds_far_from_stop(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=72000.0), now=_NOW)  # far above stop (>71000) = not danger
    for i in range(6):
        book.consider_stale("005930", now=_NOW + timedelta(seconds=30 * i))  # 150s+ 지속
    assert _has_pos(book, "005930")          # held(order_loop alert-only 동형·강제청산 X)


def test_stale_holds_when_never_priced(tmp_path):
    # last_seen_price 부재(진입 후 한 번도 managed 안 됨) → danger 평가 불가 → held(order_loop "no last price").
    book = _book(tmp_path)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    for i in range(6):
        book.consider_stale("005930", now=_NOW + timedelta(seconds=30 * i))
    assert _has_pos(book, "005930")


def test_stale_counter_resets_on_priced_tick(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW)
    book.consider_stale("005930", now=_NOW + timedelta(seconds=10))   # 에피소드 시작
    book.consider_stale("005930", now=_NOW + timedelta(seconds=50))   # elapsed 40s < 60
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW + timedelta(seconds=55))  # priced → 에피소드 종료
    book.consider_stale("005930", now=_NOW + timedelta(seconds=80))   # 새 에피소드(elapsed 0 — 이어붙지 않음)
    assert _has_pos(book, "005930")           # 리셋 → flatten 안 됨


def test_stale_staleness_persists_across_restart(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW)
    book.consider_stale("005930", now=_NOW + timedelta(seconds=10))  # 에피소드 시작(영속)
    book.consider_stale("005930", now=_NOW + timedelta(seconds=40))  # elapsed 30s (영속)
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)  # 복원
    sp = _pos(book2, "005930")
    assert sp.staleness == 2 and sp.last_seen_price == 70500.0
    assert sp.blind_since is not None  # F-7: 에피소드 시각이 재시작을 생존(경과가 이어짐)
    book2.consider_stale("005930", now=_NOW + timedelta(seconds=75))  # elapsed 65s >= 60 → flatten
    assert not _has_pos(book2, "005930")


# ============================================================ 슬라이스 2.6-⑤: exit event_id 결정성(가격-독립 leg)
# exit event_id 가 관측가를 키에 포함하면 ①동일 (qty,price) 두 leg 충돌(둘째 dedup 손실) ②emit-before-persist
# 크래시 후 replay 가 다른 관측가→다른 id→dedup 실패→이중계상. (trade_id, leg)로 keying(가격-독립)해 둘 다 해소.

def test_exit_fill_event_id_price_independent_same_leg(tmp_path):
    book = _book(tmp_path)
    # 같은 leg(1)·다른 관측가 → 같은 event_id(replay 결정성). writer 세션 dedup 으로 둘째는 no-op.
    book._emit_fill("shadow_exit_fill", "T:005930:1", 40, 74000.0, "t1", leg=1)
    book._emit_fill("shadow_exit_fill", "T:005930:1", 40, 73000.0, "t2", leg=1)  # diff price, same leg
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert len(fills) == 1                              # 같은 id → dedup(가격 무관)
    assert fills[0]["payload"]["price_krw"] == 74000.0  # payload 는 실 체결가 보존(첫 emit)


def test_exit_fill_distinct_legs_distinct_ids(tmp_path):
    book = _book(tmp_path)
    # 동일 (qty, price) 라도 leg 가 다르면 다른 event_id(충돌 해소·둘 다 기록).
    book._emit_fill("shadow_exit_fill", "T:005930:1", 40, 74000.0, "t1", leg=1)
    book._emit_fill("shadow_exit_fill", "T:005930:1", 40, 74000.0, "t2", leg=2)
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    ids = {e["event_id"] for e in fills}
    assert len(fills) == 2 and len(ids) == 2           # 같은 qty·price 인데도 둘 다 살아남음


def test_multileg_real_exit_fills_have_distinct_ids(tmp_path):
    # 실 multi-leg 청산(TP1 partial → 최종)에서 exit FILL event_id 가 leg 별로 distinct(충돌 0).
    book = _book(tmp_path)  # entry 72000 stop 70000 R=2000, tp1=74000(40%) tp2=76000
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=74000.0), now=_NOW)  # TP1 partial
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit 잔량 청산
    # 진입 FILL 1 + 청산 FILL 2(leg1·leg2) — event_id 전부 distinct(충돌 0·둘째 leg 안 사라짐)
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert len(fills) >= 3
    assert len({e["event_id"] for e in fills}) == len(fills)


def test_stale_forced_exit_applies_slippage(tmp_path):
    # 2.6-③ 일관성(deep-review): 강제청산도 MARKET SELL → slippage 차감(flat fallback·blind 라 호가 없음).
    # manage 청산만 비용 차감하고 강제청산은 무비용이면 net-R 비일관(낙관).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=70500.0), now=_NOW)  # danger-zone last_seen
    for sec in (10, 40, 75):  # 에피소드 65s 지속 >= grace 60s
        book.consider_stale("005930", now=_NOW + timedelta(seconds=sec))
    assert not _has_pos(book, "005930")
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    exit_fill = next(e for e in fills if e["payload"]["price_krw"] < 71000.0)
    # 70500*(1-0.0005)=70464.75 → F1② 호가 내림 정렬(매도 불리·tick 100) = 70400.
    assert exit_fill["payload"]["price_krw"] == pytest.approx(70400.0)


# ============================================================ S5-1+2: 체결 plant 센서 (F1 arrival·tick·LIMIT / F2 size)
# CROSS_REVIEW F1(arrival:=fill 로 IS 잔차 구조적 0·비정렬 fill·LIMIT slip 0 무측정) + F2(fill 이 size-aware 아님 =
# allocator 사이징 cap 과 계약 불일치) 수리를 실증. 잔차 센서를 켜 fill 품질을 측정 가능케 함(랭킹/PnL 무영향·측정축).

def _entry_snapshot_payload(tmp_path) -> dict:
    return next(e for e in _events(tmp_path) if e["event_type"] == "ENTRY_SNAPSHOT")["payload"]


def test_entry_arrival_separated_from_fill_market(tmp_path):
    # F1①: entry_arrival(결정시점 관측가) ≠ entry_avg_fill(slipped+tick 정렬). arrival:=fill 구조적 잔차 0 해소.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    p = _entry_snapshot_payload(tmp_path)
    assert p["entry_arrival_price_krw"] == 72000.0           # 결정시점 관측가(arrival)
    assert p["entry_avg_fill_price_krw"] == 72100.0          # slipped(72036)+tick 올림(F1②)
    assert p["entry_avg_fill_price_krw"] != p["entry_arrival_price_krw"]  # 잔차 !=0(센서 켜짐)
    assert p["feature_snapshot"]["entry_fill_slippage_krw"] == pytest.approx(100.0)  # fill - arrival
    assert p["feature_snapshot"]["limit_fill"] is False      # MARKET 진입
    assert is_kr_tick_aligned(p["entry_avg_fill_price_krw"])  # F1②: 시장에 존재하는 유효 호가


def test_entry_arrival_recorded_even_without_slippage(tmp_path):
    # F1①: apply_slippage=False 여도 arrival 은 실제 관측가로 스레딩(fill 로 위장/ None-fallback 아님).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=False)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    p = _entry_snapshot_payload(tmp_path)
    assert p["entry_arrival_price_krw"] == 72000.0
    assert p["entry_avg_fill_price_krw"] == 72000.0          # slip 0 → 같으나 arrival 은 독립 스레딩값
    assert p["feature_snapshot"]["entry_fill_slippage_krw"] == pytest.approx(0.0)


def test_limit_fill_flag_and_favorable_arrival(tmp_path):
    # F1①③: LIMIT(PULLBACK) 체결 = anchor(72000)·slip 0. arrival = ARM 관측가(73000) → 잔차 -1000(유리 = adverse
    # selection 부호). limit_fill=True 로 slip 0 가정을 명시(측정 축).
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(
        _pullback_cand(scenario_stop=70000.0), _snap(price=73000.0),
        would_trigger=True, now=_NOW, intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    book.consider_pending("005930", _snap(price=72000.0), now=_NOW)  # 앵커 체결
    p = _entry_snapshot_payload(tmp_path)
    assert p["entry_avg_fill_price_krw"] == 72000.0          # anchor(slip 0)
    assert p["entry_arrival_price_krw"] == 73000.0           # ARM 결정시점 관측가
    assert p["feature_snapshot"]["limit_fill"] is True
    assert p["feature_snapshot"]["entry_fill_slippage_krw"] == pytest.approx(-1000.0)  # 유리 체결


def test_market_slippage_frac_size_term_present_and_absent(tmp_path):
    # F2: adv/sigma 유효 + 호가 → Bouchaud √(Q/ADV) 가산(size↑ → frac↑, allocator cap 과 동일 primitive).
    # adv 결손 → size 항 미가산 폴백(half-spread+taker·size-독립). fill geometry 는 이제 PaperBroker(SSOT)가
    # 산출 — book 은 snapshot 에서 spread 만 뽑아 broker 에 스칼라로 위임한다.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    snap = _snap_book(price=72000.0, bid=71900.0, ask=72100.0)  # spread 200 → half 13.889bps + taker 1bp
    spread_bps = book._spread_bps(snap)
    small = book._broker._slippage_frac(spread_bps, notional=1.0e6, adv=1.0e9, sigma_daily_bps=200.0)
    large = book._broker._slippage_frac(spread_bps, notional=1.0e8, adv=1.0e9, sigma_daily_bps=200.0)
    assert large > small                                     # 참여율↑ → √ 임팩트↑(monotone)
    no_adv = book._broker._slippage_frac(spread_bps, notional=1.0e8, adv=None, sigma_daily_bps=200.0)
    assert no_adv < large                                    # ADV 부재 → sqrt 항 미가산(정직 폴백)
    expect_fallback = (200.0 / 72000.0 * 10000.0 / 2.0 + 1.0) / 10000.0
    assert no_adv == pytest.approx(expect_fallback)          # 폴백 = half-spread+taker(size-독립)
    assert small == pytest.approx(expect_fallback + 0.5 * 200.0 * (1.0e6 / 1.0e9) ** 0.5 / 10000.0)


def test_exit_arrival_separated_from_fill(tmp_path):
    # F1① exit 측 대칭: exit_arrival(결정 관측가) ≠ exit_avg_fill(slipped+tick). stop-out 관측가 69000 → fill 68900.
    book = ShadowBook(tmp_path, run_id=_RUN_ID, apply_slippage=True)
    book.consider_entry(_cand(scenario_stop=70000.0), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=69000.0), now=_NOW)  # stop_hit 완전청산
    closed = next(e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED")["payload"]
    assert closed["exit_arrival_price_krw"] == 69000.0       # 결정 관측가(exit arrival)
    assert closed["exit_avg_fill_price_krw"] == 68900.0      # slipped(68965.5)+tick 내림
    assert closed["exit_arrival_price_krw"] != closed["exit_avg_fill_price_krw"]


# ── 슬라이스 D: last_forecast 스탬프 + D7 영속 라운드트립(표시 전용) ─────────────────────
def test_manage_stamps_last_forecast_and_persists(tmp_path):
    book = _entered(tmp_path)
    # HOLD 틱(+0.25R < arm) — manage 가 돌았으므로 실소비 trace 가 스탬프돼야 한다.
    book.consider_manage("005930", _snap(price=72500.0), now=_NOW)
    sp = _pos(book, "005930")
    tr = sp.last_forecast
    assert isinstance(tr, dict) and tr["lean"] in ("add", "exit", "hold") and "at" in tr
    # D7 재시작 복원(다른 run_id 부팅) = 마지막 사고과정 생존.
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    sp2 = _pos(book2, "005930")
    assert sp2.last_forecast == tr

def test_last_forecast_absent_on_old_book_is_none(tmp_path):
    # 구 book(필드 부재) 복원 = None(honest 미표시) — 진입만 하고 manage 틱 전.
    _entered(tmp_path)
    book2 = ShadowBook(tmp_path, run_id=_RUN_ID_2)
    assert _pos(book2, "005930").last_forecast is None


# ── R1: 자본-보존 한도(daily/DD) record 모드 — would-have-halted 측정(owner 2026-07-19) ─────
class TestCapitalHaltRecordMode:
    def _book(self, tmp_path, **kw):
        from stockbot.shared.quant.risk_sizer import SizingParams
        return ShadowBook(tmp_path, run_id=_RUN_ID, sizing_params=SizingParams(), **kw)

    def _breach_daily(self, book):
        # nominal 20M(기본 budget 100k / rpt 0.5%) 기준 -5% 실현손실 = 일손실 한도(-2%) 관통.
        book._realized_net_today_krw = -1_000_000.0

    def test_record_mode_passes_and_records_once(self, tmp_path):
        book = self._book(tmp_path)  # 기본 = record
        self._breach_daily(book)
        assert book._entry_risk_gate_blocked(1_000.0) is None  # 차단 없음(관측 계속)
        assert len(book.capital_halt_episodes) == 1
        ep = book.capital_halt_episodes[0]
        assert ep["kind"] == "daily_loss" and ep["value_pct"] < -2.0 and "at" in ep
        # 같은 breach 연속 평가 = dedup(에피소드 1개 유지)
        assert book._entry_risk_gate_blocked(1_000.0) is None
        assert len(book.capital_halt_episodes) == 1
        # 해소 → 재발 = 새 에피소드
        book._realized_net_today_krw = 0.0
        assert book._entry_risk_gate_blocked(1_000.0) is None
        self._breach_daily(book)
        book._entry_risk_gate_blocked(1_000.0)
        assert len(book.capital_halt_episodes) == 2

    def test_enforce_mode_blocks(self, tmp_path):
        book = self._book(tmp_path, capital_halt_mode="enforce")
        self._breach_daily(book)
        blocked = book._entry_risk_gate_blocked(1_000.0)
        assert blocked is not None and "daily_loss" in blocked
        assert book.capital_halt_episodes == []  # enforce 는 측정 아님(구 거동)

    def test_record_mode_still_enforces_gross(self, tmp_path):
        # 구조 제약(gross)은 모드 무관 차단 — nominal 20M 의 200% notional 진입 시도.
        book = self._book(tmp_path)
        blocked = book._entry_risk_gate_blocked(40_000_000.0)
        assert blocked is not None and "gross" in blocked

    def test_episodes_persist_roundtrip(self, tmp_path):
        book = self._book(tmp_path)
        self._breach_daily(book)
        book._entry_risk_gate_blocked(1_000.0)
        book._persist()
        book2 = self._book(tmp_path)
        assert len(book2.capital_halt_episodes) == 1
        assert book2.capital_halt_episodes[0]["kind"] == "daily_loss"

    def test_invalid_mode_fail_loud(self, tmp_path):
        import pytest
        with pytest.raises(ValueError, match="capital_halt_mode"):
            self._book(tmp_path, capital_halt_mode="off")


# --------------------------------------- SH-7.3 안정성: 원장 기록 실패는 세어서 영속(누락 event 축)
class TestJournalEmitFailureAccounting:
    """emit 실패 = 그 이벤트가 원장에 영영 없음 → 그 trade 가 코호트에서 조용히 증발.

    로그 1줄로 끝내면 "표본이 비었는데 아무도 모르는" 상태가 된다. 세고·영속하고·표면에 띄운다.
    """

    def test_emit_failure_is_counted_not_just_logged(self, tmp_path, monkeypatch):
        """실 진입 경로에서 sink 가 죽어도 관찰은 계속되되, 잃은 이벤트는 세어진다.

        인스턴스의 ``_writer`` 만 갈아끼우면 ``_rotate_partition`` 이 세션 날짜 전환에서 새 writer 로
        되돌려 놓아 실패가 발생하지 않는다(이 테스트가 실제로 밟은 함정) → 클래스 레벨로 패치한다.
        """
        from stockbot.app.runtime import shadow_lifecycle as sl

        def _boom(self, event):
            raise OSError("disk full")

        monkeypatch.setattr(sl.TradeJournalWriter, "emit", _boom)

        book = _book(tmp_path)
        book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

        assert book.positions, "진입이 안 됐으면 emit 경로를 안 밟은 것 — 테스트가 무의미"
        assert book.journal_emit_failure_total > 0, "emit 실패가 세어지지 않았다"
        assert book.journal_emit_failures, "진단 표본이 비었다"
        rec = book.journal_emit_failures[-1]
        assert "disk full" in rec["error"] and rec["at"]

    def test_failure_count_survives_restart(self, tmp_path):
        book = _book(tmp_path)
        book.journal_emit_failure_total = 5
        book.journal_emit_failures.append(
            {"event_type": "FILL", "trade_id": "T9", "error": "x", "at": "2026-07-20T01:00:00+00:00"}
        )
        book._persist()
        assert _book(tmp_path).journal_emit_failure_total == 5

    def test_missing_total_falls_back_to_sample_length_not_zero(self, tmp_path):
        """구 book(총계 필드 부재) 복원 시 0 으로 강등하면 '실패 없었음'을 날조하는 것(원칙 D)."""
        book = _book(tmp_path)
        book.journal_emit_failures.extend(
            {"event_type": "FILL", "trade_id": f"T{i}", "error": "x", "at": f"2026-07-20T0{i}:00:00+00:00"}
            for i in range(1, 3)
        )
        book._persist()
        raw = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
        del raw["equity"]["journal_emit_failure_total"]   # 구 스키마 재현
        (tmp_path / "shadow_book.json").write_text(json.dumps(raw), encoding="utf-8")
        assert _book(tmp_path).journal_emit_failure_total == 2

    def test_non_dict_book_restore_is_logged_not_silent(self, tmp_path, caplog):
        """book 이 dict 가 아니면 포지션 전체가 빈 상태로 부팅된다 — 무로그 return 금지."""
        (tmp_path / "shadow_book.json").write_text("[1, 2, 3]", encoding="utf-8")
        with caplog.at_level("WARNING"):
            restored = _book(tmp_path)
        assert restored.positions == {}
        assert any("shadow_book_restore_not_a_dict" in r.message for r in caplog.records)

    def test_json_null_book_is_warned_not_treated_as_cold_start(self, tmp_path, caplog):
        """적대검수 T4 repro 박제: 디스크에 `null` 이면 read_json_or_none 이 **파일 부재와 같은 None**
        을 준다 → 콜드스타트로 오인해 경고 없이 포지션이 증발했다. 파일 존재로 갈라야 한다.
        """
        (tmp_path / "shadow_book.json").write_text("null", encoding="utf-8")
        with caplog.at_level("WARNING"):
            restored = _book(tmp_path)
        assert restored.positions == {}
        assert any("shadow_book_restore_not_a_dict" in r.message for r in caplog.records), \
            "json null 이 무경고 콜드스타트로 새어나갔다"

    def test_absent_book_stays_silent(self, tmp_path, caplog):
        """반대 방향: 진짜 부재(콜드스타트)는 경고하지 않는다 — 매 기동 거짓 경보 금지."""
        with caplog.at_level("WARNING"):
            _book(tmp_path)
        assert not any("shadow_book_restore_not_a_dict" in r.message for r in caplog.records)

    def test_corrupt_small_total_is_floored_to_sample_count(self, tmp_path):
        """적대검수 T3: 타입은 유효하나 표본 수보다 작은 total 은 손상 — restore 도 표면과 같은
        하한을 적용해야 runtime(5)↔surface(200) 비대칭이 안 생긴다.
        """
        book = _book(tmp_path)
        book.journal_emit_failures.extend(
            {"event_type": "FILL", "trade_id": f"T{i}", "error": "x", "at": f"2026-07-20T{i:02d}:00:00+00:00"}
            for i in range(1, 5)
        )
        book.journal_emit_failure_total = 4
        book._persist()
        raw = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
        raw["equity"]["journal_emit_failure_total"] = 1   # 손상(생산 불변식 total>=len 위반)
        (tmp_path / "shadow_book.json").write_text(json.dumps(raw), encoding="utf-8")

        restored = _book(tmp_path)
        assert restored.journal_emit_failure_total == 4, "손상 total 을 그대로 믿어 과소계상"
        from stockbot.surface.surface_export import journal_health_summary
        raw2 = json.loads((tmp_path / "shadow_book.json").read_text(encoding="utf-8"))
        assert journal_health_summary(raw2)["emit_failure_total"] == 4  # 표면과 동일치


class TestShadowBookPersistenceSafety:
    def test_persist_failures_count_and_degrade_new_entries(self, tmp_path, monkeypatch):
        from stockbot.app.runtime import shadow_lifecycle as sl

        book = _book(tmp_path)

        def _disk_full(path, payload):
            raise OSError("disk full")

        monkeypatch.setattr(sl, "write_json", _disk_full)
        for _ in range(3):
            book._persist()

        assert book.book_persist_failure_total == 3
        assert book.book_persist_consecutive_failures == 3
        assert "disk full" in book.book_persist_failures[-1]["error"]
        assert book.book_persist_failures[-1]["at"]
        blocked = book._entry_risk_gate_blocked(1_000.0)
        assert blocked is not None and "shadow_book_persist_degraded" in blocked

    def test_degraded_stops_new_entry_but_existing_position_is_still_managed(
        self, tmp_path, monkeypatch
    ):
        from stockbot.app.runtime import shadow_lifecycle as sl

        book = _book(tmp_path)
        assert book.consider_entry(
            _cand("005930"), _snap("005930", price=72_000.0), would_trigger=True, now=_NOW
        )

        monkeypatch.setattr(sl, "write_json", lambda path, payload: (_ for _ in ()).throw(OSError("full")))
        for _ in range(3):
            book._persist()

        opened = book.consider_entry(
            _cand("000660"), _snap("000660", price=72_000.0), would_trigger=True, now=_NOW
        )
        assert opened is False
        assert not _has_pos(book, "000660")

        book.consider_manage("005930", _snap("005930", price=69_000.0), now=_NOW)
        assert not _has_pos(book, "005930"), "degraded가 기존 포지션 청산까지 막으면 안 된다"

    def test_degraded_holds_already_armed_pending_limit(self, tmp_path, monkeypatch):
        from stockbot.app.runtime import shadow_lifecycle as sl

        book = _book(tmp_path)
        assert book.consider_arm_limit(
            _cand(), _snap(price=72_000.0), limit_price=71_000.0, now=_NOW
        )

        def _disk_full(path, payload):
            raise OSError("full")

        monkeypatch.setattr(sl, "write_json", _disk_full)
        for _ in range(3):
            book._persist()
        book.consider_pending("005930", _snap(price=71_000.0), now=_NOW)

        assert _has_pend(book, "005930")
        assert not _has_pos(book, "005930")

    def test_successful_persist_clears_consecutive_gate_but_keeps_history(self, tmp_path, monkeypatch):
        from stockbot.app.runtime import shadow_lifecycle as sl

        real_write = sl.write_json
        attempts = 0

        def _fail_three_then_write(path, payload):
            nonlocal attempts
            # book 저장만 실패시킨다 — degraded sidecar(별도 파일)까지 세면 book 실패 횟수가 줄어
            # 테스트 의도(book write 3회 실패)가 깨진다(2026-07-20 sidecar 도입 후 정정).
            if path.name != "shadow_book.json":
                real_write(path, payload)
                return
            attempts += 1
            if attempts <= 3:
                raise OSError("disk full")
            real_write(path, payload)

        monkeypatch.setattr(sl, "write_json", _fail_three_then_write)
        book = _book(tmp_path)
        for _ in range(4):
            book._persist()

        assert book.book_persist_failure_total == 3
        assert book.book_persist_consecutive_failures == 0
        assert book._entry_risk_gate_blocked(1_000.0) is None
        restored = _book(tmp_path)
        assert restored.book_persist_failure_total == 3
        assert restored.book_persist_consecutive_failures == 0
        assert "disk full" in restored.book_persist_failures[-1]["error"]

    @pytest.mark.parametrize("content", ["{broken", "null", "[1, 2]"])
    def test_corrupt_restore_is_backed_up_and_marked_broken(self, tmp_path, caplog, content):
        path = tmp_path / "shadow_book.json"
        path.write_text(content, encoding="utf-8")

        with caplog.at_level("CRITICAL"):
            restored = _book(tmp_path)

        backups = list(tmp_path.glob("shadow_book.corrupt-*.json"))
        assert len(backups) == 1
        assert backups[0].read_text(encoding="utf-8") == content
        assert restored.measurement_tracking_status == "BROKEN"
        assert restored.restore_corruption_total == 1
        current = json.loads(path.read_text(encoding="utf-8"))
        assert current["equity"]["measurement_tracking_status"] == "BROKEN"
        assert any("shadow_book_restore_corrupt" in r.message for r in caplog.records)

    def test_unknown_book_version_is_quarantined_and_blocks_new_entry(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        original = {
            "version": 999,
            "positions": {},
            "pending_limits": {},
            "plans": {},
            "equity": {
                "journal_emit_failures": [],
                "journal_emit_failure_total": 0,
                "measurement_tracking_status": "TRACKED",
            },
        }
        path.write_text(json.dumps(original), encoding="utf-8")

        restored = _book(tmp_path)

        backups = list(tmp_path.glob("shadow_book.corrupt-*.json"))
        assert len(backups) == 1
        assert json.loads(backups[0].read_text(encoding="utf-8")) == original
        assert restored.measurement_tracking_status == "BROKEN"
        assert restored._entry_risk_gate_blocked(1_000.0) == "shadow_book_restore_broken"

    def test_corrupt_position_row_quarantines_whole_book_instead_of_skipping(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        original = {
            "version": 2,
            "positions": {"005930": "not-an-object"},
            "pending_limits": {},
            "plans": {},
            "equity": {
                "journal_emit_failures": [],
                "journal_emit_failure_total": 0,
                "measurement_tracking_status": "TRACKED",
            },
        }
        path.write_text(json.dumps(original), encoding="utf-8")

        restored = _book(tmp_path)

        backups = list(tmp_path.glob("shadow_book.corrupt-*.json"))
        assert len(backups) == 1
        assert json.loads(backups[0].read_text(encoding="utf-8")) == original
        assert restored.positions == {}
        assert restored.measurement_tracking_status == "BROKEN"
        assert restored.restore_corruption_total == 1
        assert restored._entry_risk_gate_blocked(1_000.0) == "shadow_book_restore_broken"

    def test_legacy_book_without_measurement_fields_is_unknown_not_zero(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        path.write_text(
            json.dumps({"version": 2, "positions": {}, "pending_limits": {}, "plans": {}, "equity": {}}),
            encoding="utf-8",
        )

        restored = _book(tmp_path)
        assert restored.measurement_tracking_status == "UNKNOWN"
        assert restored.journal_emit_failure_total is None

    def test_legacy_book_without_equity_block_is_unknown_not_zero(self, tmp_path):
        path = tmp_path / "shadow_book.json"
        path.write_text(
            json.dumps({"version": 2, "positions": {}, "pending_limits": {}, "plans": {}}),
            encoding="utf-8",
        )

        restored = _book(tmp_path)
        assert restored.measurement_tracking_status == "UNKNOWN"
        assert restored.journal_emit_failure_total is None

    def test_valid_measurement_fields_upgrade_stale_unknown_status_to_tracked(self, tmp_path):
        """UNKNOWN은 추적 필드가 부재한 구 book의 상태다. 신규 필드와 단조 총계가
        유효한 다음 boot까지 UNKNOWN을 고정하면 승격 무결성이 영구히 열리지 않는다."""
        path = tmp_path / "shadow_book.json"
        path.write_text(
            json.dumps({
                "version": 2,
                "positions": {},
                "pending_limits": {},
                "plans": {},
                "equity": {
                    "journal_emit_failures": [],
                    "journal_emit_failure_total": 0,
                    "measurement_tracking_status": "UNKNOWN",
                },
            }),
            encoding="utf-8",
        )

        restored = _book(tmp_path)

        assert restored.measurement_tracking_status == "TRACKED"
        assert restored.journal_emit_failure_total == 0


# ----------------------------------------------- 조작 레이어 B-4: 운영자 수동 청산(MANUAL_OVERRIDE)
def test_operator_exit_closes_position_with_manual_override(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    book.consider_manage("005930", _snap(price=73000.0), now=_NOW)  # last_seen 갱신
    assert _has_pos(book, "005930")
    n = book.consider_operator_exit("005930", now=_NOW + timedelta(minutes=1),
                                    reason_note="operator:dashboard — 검증")
    assert n == 1
    assert not _has_pos(book, "005930")
    sigs = [e for e in _events(tmp_path) if e["event_type"] == "EXIT_SIGNAL"]
    assert sigs[-1]["payload"]["exit_reason"] == "MANUAL_OVERRIDE"
    assert sigs[-1]["payload"]["operator_reason"] == "operator:dashboard — 검증"
    closed = [e for e in _events(tmp_path) if e["event_type"] == "TRADE_CLOSED"]
    assert len(closed) == 1                      # trade 기록됨(측정에서는 알파 제외 reason)
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert any(f["payload"]["price_krw"] <= 73000.0 for f in fills)  # last_seen 기반 매도(슬리피지 하향)


def test_operator_exit_snapshot_price_takes_priority(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    n = book.consider_operator_exit("005930", now=_NOW + timedelta(minutes=1),
                                    snapshot=_snap(price=74000.0))
    assert n == 1
    fills = [e for e in _events(tmp_path) if e["event_type"] == "FILL"]
    assert any(73000.0 < f["payload"]["price_krw"] <= 74000.0 for f in fills)  # snapshot 우선


def test_operator_exit_lower_lock_reports_zero_executed_and_keeps_pending(tmp_path):
    book = _book(tmp_path)
    book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    n = book.consider_operator_exit(
        "005930",
        now=_NOW + timedelta(minutes=1),
        snapshot=_snap(
            price=50000.0,
            session_lower_limit=50000.0,
            session_reference_price=70000.0,
            best_bid_qty=0.0,
        ),
    )

    assert n == 0
    assert _has_pos(book, "005930")
    assert _pos(book, "005930").pending_exit is not None
    assert not [e for e in _events(tmp_path) if e["event_type"] == "EXIT_SIGNAL"]


def test_operator_exit_no_position_is_noop(tmp_path):
    book = _book(tmp_path)
    assert book.consider_operator_exit("999999", now=_NOW) == 0
    assert _events(tmp_path) == []               # 이벤트 날조 없음


# --------------------------------------- Codex 재검수 BLOCKER 1·2·3: 복구 fail-safe 방향 회귀 락
class TestPersistRecoveryFailSafe:
    """저장/복구 실패에서 **안전한 방향**으로 넘어지는지 — 세 결함의 회귀 락."""

    @staticmethod
    def _sl():
        from stockbot.app.runtime import shadow_lifecycle as sl
        return sl

    def test_persist_degraded_survives_restart(self, tmp_path, monkeypatch):
        """BLOCKER-1: 연속 저장 실패로 걸린 신규진입 차단이 **재시작으로 풀리면 안 된다**.

        실패 시에는 book 자체를 못 쓰므로(그 write 가 실패한 것) 재시작은 마지막 정상 book 의
        streak=0 을 복원했고, 차단이 프로세스 생존 중에만 유효했다. sidecar 로 승계한다.
        """
        sl = self._sl()
        book = _book(tmp_path)
        boom = {"n": 0}
        real_write = sl.write_json

        def _fail_book_write(path, data):
            if path.name == "shadow_book.json":
                boom["n"] += 1
                raise OSError("disk full")
            return real_write(path, data)

        monkeypatch.setattr(sl, "write_json", _fail_book_write)
        for _ in range(3):
            book._persist()
        assert book.book_persist_consecutive_failures >= 3 and boom["n"] >= 3

        # **장애가 지속되는 중** 재시작 — sidecar 승계 + 부팅 probe 양쪽으로 degraded 가 유지돼야
        # 한다(저장이 *복구*된 뒤라면 해소되는 것이 맞고, 그건 sidecar-clear 테스트가 검증한다).
        restored = _book(tmp_path)
        assert restored.book_persist_consecutive_failures >= 3, "재시작이 degraded 를 잃었다"

    def test_total_write_outage_keeps_gate_across_restart(self, tmp_path, monkeypatch):
        """3차 검수 B1: **디렉터리 전체 쓰기 불가**(디스크 full·권한)면 book 도 sidecar 도 못 쓴다 →
        streak 승계가 불가능하다. 그때도 재시작 후 신규진입이 열리면 안 된다 — 저장이 안 되는 상태의
        진입은 영속되지 않아 **유령 포지션**이 된다. 부팅 저장가능성 probe 가 이를 즉시 degraded 로
        판정해야 한다(기존 테스트는 book 만 실패시켜 이 경로를 못 잡았다).
        """
        sl = self._sl()
        book = _book(tmp_path)

        def _fail_all(path, payload):
            raise OSError("no space left on device")

        monkeypatch.setattr(sl, "write_json", _fail_all)
        for _ in range(3):
            book._persist()
        assert book.book_persist_consecutive_failures >= sl._PERSIST_DEGRADED_THRESHOLD

        # 재시작: book·sidecar 모두 여전히 쓰기 불가 → 부팅 probe 가 즉시 degraded 로 잡아야 한다.
        restarted = _book(tmp_path)
        assert restarted.book_persist_consecutive_failures >= sl._PERSIST_DEGRADED_THRESHOLD, (
            "전면 쓰기 장애에서 재시작하자 신규진입 차단이 풀렸다(유령 포지션 위험)"
        )

    def test_transient_boot_write_failure_self_recovers(self, tmp_path, monkeypatch):
        """4차 검수 BLOCKER: 부팅 probe 의 **일시적 1회 실패**가 무기한 차단으로 고착되면 안 된다.

        빈 장부에는 관리·청산발 자연 `_persist()` 가 없어, 구현 초판은 저장이 곧바로 복구돼도
        재시작 전까지 정상 봇을 오차단했다(Codex 인메모리 재현). 차단 판정 시점에 저장을 재시도해
        복구를 감지해야 한다.
        """
        sl = self._sl()
        real_write = sl.write_json
        boot_done = {"v": False}

        def _fail_first_book_write(path, payload):
            if path.name == "shadow_book.json" and not boot_done["v"]:
                boot_done["v"] = True          # 부팅 probe 1회만 실패
                raise OSError("transient fs blip")
            return real_write(path, payload)

        monkeypatch.setattr(sl, "write_json", _fail_first_book_write)
        book = _book(tmp_path)
        assert book.book_persist_consecutive_failures >= sl._PERSIST_DEGRADED_THRESHOLD

        # 저장은 이미 정상 — 차단 판정이 이를 재확인해 스스로 풀려야 한다.
        assert book._entry_risk_gate_blocked(1_000.0) is None, "일시 실패가 무기한 차단으로 고착됐다"
        assert book.book_persist_consecutive_failures == 0

    def test_recheck_is_throttled_under_persistent_outage(self, tmp_path, monkeypatch):
        """5차 검수 BLOCKER-2: degraded 지속 시 게이트마다 _persist() 하면 **write 폭주**한다
        (관찰 tick 2s x eligible setup 마다 평가). 재확인에 최소 간격을 둬야 한다."""
        sl = self._sl()
        writes = {"n": 0}

        def _always_fail(path, payload):
            writes["n"] += 1
            raise OSError("no space left on device")

        monkeypatch.setattr(sl, "write_json", _always_fail)
        book = _book(tmp_path)
        after_boot = writes["n"]

        for _ in range(5):                       # 게이트 5회 평가
            assert book._entry_risk_gate_blocked(1_000.0) is not None
        # 첫 평가에서 1회만 재확인(복구 감지에 필요) → book+sidecar 2회. 이후는 throttle(30s) 로 억제.
        # 핵심은 **게이트 호출 수에 비례하지 않는 것**(구 구현은 5회 평가 = 10회 write).
        delta = writes["n"] - after_boot
        assert delta <= 2, f"게이트 5회에 write {delta}회 — throttle 미작동(호출 수에 비례 증가)"

    def test_pending_limit_gate_also_self_recovers(self, tmp_path, monkeypatch):
        """5차 검수 BLOCKER-1: pending-limit 체결 경로(매 패스 호출)가 helper 를 안 거치고 리터럴
        `< 3` 을 직접 봐서, 저장이 복구돼도 pending 이 영원히 체결되지 않았다."""
        sl = self._sl()
        src = pathlib.Path(sl.__file__).read_text(encoding="utf-8")
        assert "book_persist_consecutive_failures < 3" not in src, (
            "degraded 판정이 helper 를 우회하는 리터럴 비교가 남아 있다(자기복구 미적용 경로)"
        )
        assert src.count("_still_persist_degraded()") >= 3, "게이트 3곳이 helper 를 경유해야 한다"

    def test_persistent_write_outage_stays_blocked_on_recheck(self, tmp_path, monkeypatch):
        """반대 방향: 저장 장애가 **지속**되면 재확인해도 계속 차단돼야 한다(자기복구가 게이트를
        무력화하면 안 된다)."""
        sl = self._sl()

        def _always_fail(path, payload):
            raise OSError("no space left on device")

        monkeypatch.setattr(sl, "write_json", _always_fail)
        book = _book(tmp_path)
        blocked = book._entry_risk_gate_blocked(1_000.0)
        assert blocked is not None and "persist_degraded" in blocked

    def test_sidecar_clear_failure_does_not_falsely_block_next_boot(self, tmp_path, monkeypatch):
        """3차 검수 HIGH: 정상 복구 후 sidecar 정리가 실패해도 **다음 부팅이 오차단되면 안 된다**.
        unlink 기반이던 구현은 삭제 실패 시 낡은 streak 가 남아 정상 상태를 차단했다."""
        sl = self._sl()
        book = _book(tmp_path)
        real_write = sl.write_json

        def _fail_book_only(path, payload):
            if path.name == "shadow_book.json":
                raise OSError("transient")
            return real_write(path, payload)

        monkeypatch.setattr(sl, "write_json", _fail_book_only)
        for _ in range(3):
            book._persist()
        assert book.book_persist_consecutive_failures >= sl._PERSIST_DEGRADED_THRESHOLD

        monkeypatch.undo()          # 저장 정상 복구
        book._persist()             # 성공 → sidecar 가 streak=0 으로 갱신돼야
        assert book.book_persist_consecutive_failures == 0

        restarted = _book(tmp_path)
        assert restarted.book_persist_consecutive_failures == 0, "해소된 degraded 가 다음 부팅을 오차단"

    def test_deeply_nested_json_is_corrupt_not_boot_crash(self, tmp_path):
        """BLOCKER-2: 깊게 중첩된 유효 JSON 은 RecursionError 를 던진다 — 구 코드는 (ValueError,
        OSError) 만 잡아 **ShadowBook 생성 자체가 실패**(observe 부팅 붕괴)했다. 손상으로 처리해야."""
        (tmp_path / "shadow_book.json").write_text("[" * 4000 + "]" * 4000, encoding="utf-8")
        book = _book(tmp_path)  # 여기서 raise 되면 실패
        assert book.positions == {}
        assert book.measurement_tracking_status == "BROKEN"

    def test_backup_failure_still_marks_broken(self, tmp_path, monkeypatch):
        """BLOCKER-3: 손상 원본 백업까지 실패해도 **BROKEN 은 확정**돼야 한다. 구 코드는 조기 return
        해 기본값 TRACKED 가 남았다 — 빈 장부가 '정상 추적 중'으로 보이는 반대 방향 실패."""
        (tmp_path / "shadow_book.json").write_text("{not json", encoding="utf-8")
        sl = self._sl()
        monkeypatch.setattr(sl.shutil, "copy2", lambda *a, **k: (_ for _ in ()).throw(OSError("ro")))
        book = _book(tmp_path)
        assert book.measurement_tracking_status == "BROKEN", "백업 실패가 손상 사실을 지웠다"


# ── KP-3d: 단타 gross 노출 캡에 core(장기 적립) 보유 합산 ────────────────────────────────
class TestCoreExposureInGrossGate:
    """core 는 별도 원장이지만 **같은 자본**을 점유한다 — gross 캡이 그것을 빼고 세면 합산 노출이 샌다.

    이 변경은 **보수화 전용**이다: committed 가 커지므로 새로 차단되는 경우는 core 보유가 실제로
    있을 때뿐이고, core 원장이 없으면 값이 0 이라 기존 거동과 같다(아래 두 테스트가 그 쌍이다).
    """

    def _book(self, partition, **kw):
        from stockbot.shared.quant.risk_sizer import SizingParams
        return ShadowBook(partition, run_id=_RUN_ID, sizing_params=SizingParams(), **kw)

    def _partition(self, tmp_path):
        part = tmp_path / "counterfactual"
        part.mkdir(parents=True, exist_ok=True)
        return part

    def _seed_core(self, tmp_path, *, qty: int, price: float):
        from stockbot.shared.contracts.core_book import (
            SIDE_BUY,
            CoreFill,
            append_core_fill,
            leg_cost_krw,
            load_core_fills,
            rebuild_core_book_from_fills,
            save_core_book,
        )

        fill = CoreFill(
            symbol="005930", side=SIDE_BUY, qty=qty, price_krw=price,
            cost_krw=leg_cost_krw(SIDE_BUY, qty * price),
            asof_utc="2026-08-04T02:00:00+00:00", trade_date="2026-08-04",
            reason="underweight_accumulate_to_target", mode="counterfactual",
        )
        append_core_fill(fill, ledger_dir=tmp_path)
        save_core_book(
            rebuild_core_book_from_fills(
                load_core_fills(mode="counterfactual", ledger_dir=tmp_path).fills,
                mode="counterfactual",
            ),
            ledger_dir=tmp_path,
        )

    def test_without_a_core_ledger_the_gate_is_byte_identical(self, tmp_path):
        """core 원장이 없으면 committed 가늘어나지 않는다 — 기존에 통과하던 진입은 그대로 통과."""
        book = self._book(self._partition(tmp_path))
        # nominal 20M · gross 캡 기본 아래에서 통과하던 크기.
        assert book._entry_risk_gate_blocked(1_000_000.0) is None

    def test_core_holdings_count_toward_the_gross_cap(self, tmp_path):
        """core 50% + 단타 진입이 합산 캡을 넘으면 차단된다(적대검수 150% 재현)."""
        partition = self._partition(tmp_path)
        book_before = self._book(partition)
        # core 없을 때는 통과하는 크기를 먼저 확인(= 이 차단이 core 때문임을 증명).
        entry = 10_000_000.0
        assert book_before._entry_risk_gate_blocked(entry) is None

        self._seed_core(tmp_path, qty=200, price=70_000.0)      # 1,400만 = 명목 20M 의 70%
        book_after = self._book(partition)
        blocked = book_after._entry_risk_gate_blocked(entry)

        assert blocked is not None and "gross" in blocked

    def test_nested_comparison_book_uses_same_core_exposure(self, tmp_path):
        partition = self._partition(tmp_path)
        self._seed_core(tmp_path, qty=200, price=70_000.0)
        comparison = self._book(
            partition / "comparison_arms" / "deterministic_baseline",
        )

        assert comparison._mode_value() == "counterfactual"
        blocked = comparison._entry_risk_gate_blocked(10_000_000.0)
        assert blocked is not None and "gross" in blocked

    def test_unreadable_core_ledger_holds_new_entries(self, tmp_path):
        """core 노출을 **모르면** 합산 캡을 판정할 수 없다 → 그 틱 신규 진입 보류(fail-closed)."""
        partition = self._partition(tmp_path)
        (partition / "core_book.json").write_text("{corrupt", encoding="utf-8")
        book = self._book(partition)

        blocked = book._entry_risk_gate_blocked(1_000_000.0)

        assert blocked is not None and "core exposure unknown" in blocked
