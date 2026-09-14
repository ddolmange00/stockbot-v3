"""flow/13 S00 P1 — StrategySpec 1급화: 레지스트리 계약·격리 스위치·전략 스탬프.

가드: ①9개 playbook 전부가 정확히 한 전략에 속함(카탈로그=스키마 드리프트 차단) ②archetype 이
watcher._PLAYBOOK_SPEC 과 일치(트리거 기하와 전략 선언의 발산 차단) ③STRATEGY_DISABLED 오타 =
boot fail-loud ④진입 veto conjunct 가 양 루프 소스에 존재(parity 핀) ⑤shadow 진입이 strategy_id
를 Position·D7·ENTRY_SNAPSHOT provenance 에 스탬프.
"""
from __future__ import annotations

import inspect
import json
from datetime import UTC, datetime

import pytest

from stockbot.app.runtime import observe_loop as observe_mod
from stockbot.app.runtime import order_loop as order_mod
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
from stockbot.learning.exit_attribution import trade_event_partition_paths
from stockbot.shared.contracts.candidate_schema import (
    PLAYBOOKS,
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot
from stockbot.strategies.strategy_spec import (
    STRATEGY_REGISTRY,
    StrategySpec,
    parse_disabled_strategies,
    resolve_strategy,
    select_primary_playbook,
    strategy_disabled,
)

# 로컬 _pos(strategy_id) 는 Position 팩토리 → 이름 충돌 회피로 shadow 헬퍼는 _shadow_pos 로 별칭 import.
from ._shadow_keys import _pos as _shadow_pos


# ----------------------------------------------------------------- 레지스트리 계약
def test_registry_covers_every_playbook_exactly_once():
    seen: list[str] = []
    for spec in STRATEGY_REGISTRY:
        seen.extend(spec.playbooks)
    assert sorted(seen) == sorted(PLAYBOOKS)  # 전부 + 중복 0


def test_registry_archetype_matches_watcher_spec():
    # 전략 선언의 archetype 은 watcher 트리거 기하(archetype)와 발산하면 안 된다(드리프트 가드).
    for spec in STRATEGY_REGISTRY:
        for pb in spec.playbooks:
            watcher_archetype = _PLAYBOOK_SPEC[pb][0]
            assert str(watcher_archetype.value).upper() == spec.archetype.lower().upper(), (
                f"{spec.strategy_id}:{pb} archetype {spec.archetype} != watcher {watcher_archetype}"
            )


def test_all_strategies_enabled_by_default():
    # 대표님 2026-07-02: enabled=true 기본(default-off 금지). false 는 격리·수리 중에만.
    assert all(spec.enabled for spec in STRATEGY_REGISTRY)


def test_spec_rejects_unknown_playbook_and_archetype():
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("NOT_A_PLAYBOOK",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest")
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("INTRADAY_ORB",), "SIDEWAYS", "breakout_momentum_long",
                     situation="breakout_retest")


def test_spec_rejects_unknown_situation():
    with pytest.raises(ValueError):
        StrategySpec("SX_bad", ("INTRADAY_ORB",), "BREAKOUT", "breakout_momentum_long",
                     situation="NOT_A_SITUATION")


def test_resolve_strategy():
    assert resolve_strategy("INTRADAY_ORB").strategy_id == "S01_orb"
    # S01-Q2: S03 분리 — 단타 눌림(S03d)·스윙 눌림(S03s)이 별개 전략(EOD 규칙 차등).
    assert resolve_strategy("INTRADAY_PULLBACK_RETEST").strategy_id == "S03d_pullback_day"
    assert resolve_strategy("SWING_PULLBACK_BUY").strategy_id == "S03s_pullback_swing"
    assert resolve_strategy("UNKNOWN_PB") is None


def test_eod_flatten_flags():
    # 단타 계열 = eod_flatten True, 스윙/이벤트 = False.
    from stockbot.strategies.strategy_spec import resolve_strategy_id
    day = {"S01_orb", "S02_vwap_reclaim", "S03d_pullback_day", "S05_momentum_chase"}
    swing_event = {"S03s_pullback_swing", "S04_swing_breakout", "S06_trend_follow",
                   "S07_gap_fill", "S08_event_continuation"}
    for sid in day:
        assert resolve_strategy_id(sid).eod_flatten is True, sid
    for sid in swing_event:
        assert resolve_strategy_id(sid).eod_flatten is False, sid


# ----------------------------------------------------------------- 격리 스위치
def test_parse_disabled_empty_and_valid():
    assert parse_disabled_strategies(None) == frozenset()
    assert parse_disabled_strategies("") == frozenset()
    assert parse_disabled_strategies(" S05_momentum_chase , S07_gap_fill ") == frozenset(
        {"S05_momentum_chase", "S07_gap_fill"}
    )


def test_parse_disabled_unknown_id_fails_loud():
    with pytest.raises(ValueError, match="unknown strategy ids"):
        parse_disabled_strategies("S99_typo")


def test_strategy_disabled_primary_only():
    disabled = frozenset({"S01_orb"})
    assert strategy_disabled(("INTRADAY_ORB",), disabled, style=None) == "S01_orb"
    # primary 가 아닌 뒤쪽 playbook 은 판정에 안 쓰임(watcher primary 규약과 동일)
    assert strategy_disabled(("SWING_BREAKOUT", "INTRADAY_ORB"), disabled, style=None) is None
    assert strategy_disabled(("INTRADAY_ORB",), frozenset(), style=None) is None
    assert strategy_disabled((), disabled, style=None) is None


def test_strategy_disabled_style_swing_selects_swing_primary():
    # F2(§9.2): style=SWING 후보는 sleeve-aware primary(첫 SWING_*)로 격리 판정.
    # 006040 실형상: [INTRADAY_ORB, SWING_BREAKOUT]·SWING → S04 로 판정(S01 아님).
    order = ("INTRADAY_ORB", "SWING_BREAKOUT")
    assert strategy_disabled(order, frozenset({"S04_swing_breakout"}), style="SWING") == "S04_swing_breakout"
    # style=SWING 이면 [0]의 전략(S01)은 격리 대상이 아니다(primary 가 SWING_BREAKOUT 이므로)
    assert strategy_disabled(order, frozenset({"S01_orb"}), style="SWING") is None
    # style=None 이면 기존 [0] 규약(byte-identical)
    assert strategy_disabled(order, frozenset({"S01_orb"}), style=None) == "S01_orb"


# ----------------------------------------------------------------- F2 sleeve-aware primary (§9.1/9.3)
def test_select_primary_playbook_branch_table():
    # §9.3 분기표 전 케이스
    assert select_primary_playbook([], style="SWING") is None
    assert select_primary_playbook([], style=None) is None
    # 단일 [X]·style 무관 → X (byte-identical 핀)
    assert select_primary_playbook(["INTRADAY_ORB"], style="SWING") == "INTRADAY_ORB"
    assert select_primary_playbook(["INTRADAY_ORB"], style=None) == "INTRADAY_ORB"
    assert select_primary_playbook(["SWING_BREAKOUT"], style="DAY") == "SWING_BREAKOUT"
    # style∈{None,DAY}·복수 → [0] (현행 동일 핀)
    assert select_primary_playbook(["INTRADAY_ORB", "SWING_BREAKOUT"], style=None) == "INTRADAY_ORB"
    assert select_primary_playbook(["INTRADAY_ORB", "SWING_BREAKOUT"], style="DAY") == "INTRADAY_ORB"
    # style=SWING·[INTRADAY_ORB, SWING_BREAKOUT] (006040 실형상) → SWING_BREAKOUT
    assert select_primary_playbook(["INTRADAY_ORB", "SWING_BREAKOUT"], style="SWING") == "SWING_BREAKOUT"
    # SWING 선택 primary 의 전략 = S04(스윙·eod_flatten 미발동)
    _sel = select_primary_playbook(["INTRADAY_ORB", "SWING_BREAKOUT"], style="SWING")
    assert resolve_strategy(_sel).strategy_id == "S04_swing_breakout"
    assert resolve_strategy(_sel).eod_flatten is False
    # style=SWING·SWING_* 부재 → [0] fallback (honest)
    assert select_primary_playbook(["INTRADAY_ORB"], style="SWING") == "INTRADAY_ORB"
    # style=SWING·[INTRADAY_VWAP_RECLAIM, SWING_PULLBACK_BUY] → SWING_PULLBACK_BUY (리스트 순서 유지)
    assert select_primary_playbook(
        ["INTRADAY_VWAP_RECLAIM", "SWING_PULLBACK_BUY"], style="SWING"
    ) == "SWING_PULLBACK_BUY"


# ----------------------------------------------------------------- 양 루프 veto 핀 (parity)
def test_entry_veto_conjunct_pinned_in_both_loops():
    order_src = inspect.getsource(order_mod._evaluate_and_submit_entry)
    observe_src = inspect.getsource(observe_mod._dry_run_entry)
    assert "strategy_disabled(candidate.allowed_playbooks" in order_src
    assert "strategy_disabled(candidate.allowed_playbooks" in observe_src
    assert "_disabled_id is None" in order_src
    assert "disabled_id is None" in observe_src
    # 관리/청산 경로는 격리 무게이트(진입만 veto — 강제 청산 아님)
    for fn_name in ("_manage_position", "_apply_exit_fills"):
        src = inspect.getsource(getattr(order_mod, fn_name))
        assert "strategy_disabled" not in src, f"{fn_name} must not gate on strategy isolation"


# ----------------------------------------------------------------- shadow 스탬프·영속
_NOW = datetime(2026, 6, 26, 1, 0, 0, tzinfo=UTC)
_RUN_ID = "counterfactual-20260626010000-strat"


def _cand(playbook: str = "INTRADAY_ORB") -> CandidateItem:
    return CandidateItem(
        symbol="005930", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("INTRADAY_MOMENTUM",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def test_shadow_entry_stamps_strategy_id_and_persists(tmp_path):
    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    snap = PriceSnapshot(symbol="005930", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)
    assert book.consider_entry(_cand("INTRADAY_ORB"), snap, would_trigger=True, now=_NOW)
    pos = _shadow_pos(book, "005930").position
    assert pos.strategy_id == "S01_orb"
    # ENTRY_SNAPSHOT provenance 에도 스탬프
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    snap_ev = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    assert snap_ev["payload"]["feature_snapshot"]["strategy_id"] == "S01_orb"
    # D7 왕복: 새 book 복원 후에도 strategy_id 보존
    restored = ShadowBook(tmp_path, run_id=_RUN_ID)
    assert _shadow_pos(restored, "005930").position.strategy_id == "S01_orb"


def _cand_multi(style: str | None) -> CandidateItem:
    # 006040 실형상: INTRADAY_ORB 가 [0]이나 SWING_BREAKOUT 를 함께 보유·style 로 sleeve 결정.
    return CandidateItem(
        symbol="006040", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("INTRADAY_ORB", "SWING_BREAKOUT"),
        key_levels=KeyLevels(orb_high=72000.0, support=70000.0, resistance=80000.0, prior_high=90000.0),
        activation_required=("rvol_confirm",), risk_flags=(), engine_votes=(),
        market_cap_krw=5.0e11, style=style,
        scenario_entry=72000.0, scenario_stop=70000.0, scenario_target=80000.0,
    )


def test_shadow_entry_swing_multi_playbook_stamps_swing_strategy(tmp_path):
    # F2(§9.2): style=SWING → 동결 primary=SWING_BREAKOUT → strategy_id=S04(스윙·eod_flatten 미발동).
    # [0]=INTRADAY_ORB(S01·eod_flatten) 오스탬프 및 좀비 강제청산 해소.
    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    snap = PriceSnapshot(symbol="006040", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)
    assert book.consider_entry(_cand_multi("SWING"), snap, would_trigger=True, now=_NOW)
    pos = _shadow_pos(book, "006040").position
    assert pos.strategy_id == "S04_swing_breakout"
    events = []
    for path in trade_event_partition_paths(tmp_path):
        events += [json.loads(line) for line in path.read_text(encoding="utf-8").splitlines() if line.strip()]
    snap_ev = next(e for e in events if e["event_type"] == "ENTRY_SNAPSHOT")
    # setup_archetype·feature_snapshot.strategy_id 둘 다 동결 primary 기준
    assert snap_ev["payload"]["setup_archetype"] == "SWING_BREAKOUT"
    assert snap_ev["payload"]["feature_snapshot"]["strategy_id"] == "S04_swing_breakout"


def test_shadow_entry_multi_playbook_day_keeps_zeroth(tmp_path):
    # style=DAY(SWING_* 부재 취급) → 현행 [0]=INTRADAY_ORB(S01) 불변(byte-identical 대조).
    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    snap = PriceSnapshot(symbol="006040", ts_iso="2026-06-26T01:00:00+00:00", price=72000.0)
    assert book.consider_entry(_cand_multi("DAY"), snap, would_trigger=True, now=_NOW)
    assert _shadow_pos(book, "006040").position.strategy_id == "S01_orb"


def test_entry_snapshot_provenance_falls_back_to_zeroth_when_primary_absent(tmp_path):
    # D7 하위호환(§9.2): 구 레코드(primary_playbook 키 부재)는 allowed_playbooks[0]로 fallback.
    from stockbot.position.models import Position, PositionState

    book = ShadowBook(tmp_path, run_id=_RUN_ID)
    pos = Position(
        run_id=_RUN_ID, symbol="006040", entry_price=72000.0, initial_stop=70000.0,
        per_share_risk=2000.0, qty_initial=10, qty_open=10, current_stop=70000.0,
        high_water_price=72000.0, state=PositionState.INITIAL_RISK, strategy_id="S01_orb",
    )
    old_prov = {"symbol": "006040", "allowed_playbooks": ["INTRADAY_ORB", "SWING_BREAKOUT"]}
    snap = book._build_entry_snapshot(old_prov, pos, trade_id="t1", ts="2026-06-26T01:00:00+00:00")
    assert snap.setup_archetype == "INTRADAY_ORB"  # 키 부재 → [0] fallback


# ----------------------------------------------------------------- P4 전략별 관리 차등 훅
def test_manage_params_resolve_per_strategy(monkeypatch):
    from stockbot.position.models import ManageContext, ManageParams, Position, PositionState
    from stockbot.position.position_manager import PositionManager
    from stockbot.strategies import strategy_spec as ss

    swing = ManageParams(tp1_r=1.5, tp1_fraction=0.4, tp2_r=3.5, tp2_fraction=0.5, trail_r=1.0)
    monkeypatch.setitem(
        ss._BY_ID, "S99_test",
        StrategySpec("S99_test", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", manage=swing),
    )

    def _pos(strategy_id):
        return Position(
            run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
            per_share_risk=1_000.0, qty_initial=10, qty_open=10, current_stop=9_000.0,
            high_water_price=10_000.0, state=PositionState.INITIAL_RISK,
            strategy_id=strategy_id,
        )

    ctx = ManageContext(last_price=11_200.0, data_ok=True)  # +1.2R
    pm = PositionManager()
    # 글로벌 기본(tp1_r=1.0): +1.2R(>=1.0R) 이면 TP1 파셜 발화
    base = pm.manage(_pos(None), ctx)
    assert base.action.value == "partial_exit"
    assert base.exit_qty > 0
    # S99 오버라이드(tp1_r=1.5): +1.2R 은 TP1 미발화(파셜 0) — 전략별 TP 사다리가 실제로 갈라짐.
    # (arm breakeven 은 +1.2R>=arm_r 0.75 라 스톱만 breakeven 상향 → TRAIL·TP1 파셜은 여전히 미발화)
    over = pm.manage(_pos("S99_test"), ctx)
    assert over.exit_qty == 0
    assert over.action.value != base.action.value
    # 미등록 id = 글로벌 기본(fail-open 아님·글로벌로 관리 지속) → base 와 동일 TP1 파셜
    unknown = pm.manage(_pos("S00_unknown"), ctx)
    assert unknown.action.value == base.action.value
    assert unknown.exit_qty == base.exit_qty


def test_live_store_roundtrips_strategy_id():
    # S2-1(안전검수): 라이브 재시작이 전략별 manage 라벨을 잃으면 무음으로 글로벌 전환 → 왕복 핀.
    from stockbot.position.models import Position, PositionState
    from stockbot.position.position_store import _position_from_dict, _position_to_dict

    pos = Position(
        run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
        per_share_risk=1_000.0, qty_initial=10, qty_open=10, current_stop=9_000.0,
        high_water_price=10_000.0, state=PositionState.INITIAL_RISK, strategy_id="S01_orb",
    )
    assert _position_from_dict(_position_to_dict(pos)).strategy_id == "S01_orb"
    # 구파일(키 부재) 하위호환 = None
    d = _position_to_dict(pos)
    d.pop("strategy_id")
    assert _position_from_dict(d).strategy_id is None


# ----------------------------------------------------------------- S0D-D0: 구조 스톱 훅
def test_stop_source_validation_and_registry():
    from stockbot.strategies.strategy_spec import resolve_strategy

    # S01_orb 는 orb_low 구조 스톱 소스를 선언
    assert resolve_strategy("INTRADAY_ORB").stop_source == "orb_low"
    # S0D Phase0 P0-1: 전 전략 stop_source 배선 — SWING_BREAKOUT 은 이제 resistance(돌파레벨 재이탈).
    assert resolve_strategy("SWING_BREAKOUT").stop_source == "resistance"
    # 전 9전략이 stop_source 를 선언(None 폴백 = tier-ATR 22~44% 과대 제거).
    from stockbot.strategies.strategy_spec import STRATEGY_REGISTRY
    assert all(s.stop_source is not None for s in STRATEGY_REGISTRY)
    # 미등록 필드명 = boot fail-loud
    with pytest.raises(ValueError, match="stop_source"):
        StrategySpec("SX", ("INTRADAY_ORB",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", stop_source="not_a_field")


def test_resolve_stop_source_level():
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level, resolve_strategy

    spec = resolve_strategy("INTRADAY_ORB")  # stop_source=orb_low
    kl = KeyLevels(orb_high=72000.0, orb_low=70000.0)
    assert resolve_stop_source_level(spec, kl) == 70000.0
    # 레벨 부재 → None
    assert resolve_stop_source_level(spec, KeyLevels(orb_high=72000.0)) is None
    # spec None / stop_source None → None
    assert resolve_stop_source_level(None, kl) is None
    assert resolve_stop_source_level(resolve_strategy("SWING_BREAKOUT"), kl) is None
    # 비유한/<=0 레벨 → None
    assert resolve_stop_source_level(spec, KeyLevels(orb_low=0.0)) is None
    assert resolve_stop_source_level(spec, KeyLevels(orb_low=float("nan"))) is None


def test_intraday_stop_override():
    """F2②: 단타xdaily-scale 후보만 intraday_swing_low 우선 판정(executor·표시 시나리오 SSOT 헬퍼)."""
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import intraday_stop_override, resolve_strategy

    day = resolve_strategy("INTRADAY_PULLBACK_RETEST")  # eod_flatten x support_zone_lo(daily-scale)
    swing = resolve_strategy("SWING_PULLBACK_BUY")       # eod_flatten=False x support_zone_lo
    orb = resolve_strategy("INTRADAY_ORB")               # eod_flatten x orb_low(∉ daily-scale)
    kl = KeyLevels(support_zone_lo=30000.0, intraday_swing_low=30600.0)

    assert intraday_stop_override(day, kl) == 30600.0        # 발동 → intraday 우선
    assert intraday_stop_override(swing, kl) is None         # 비-단타(진입 TF=일봉)
    assert intraday_stop_override(orb, kl) is None           # 비-daily-scale source(진입 TF-native)
    assert intraday_stop_override(None, kl) is None
    # intraday 부재/무효(finite>0 실패) → None(호출부 기존 소스 폴백)
    assert intraday_stop_override(day, KeyLevels(support_zone_lo=30000.0)) is None
    assert intraday_stop_override(
        day, KeyLevels(support_zone_lo=30000.0, intraday_swing_low=0.0)) is None
    assert intraday_stop_override(
        day, KeyLevels(support_zone_lo=30000.0, intraday_swing_low=float("nan"))) is None


# ------------------------------------------------------------- R2: 분산 테이블 흡수 — 동결 리터럴 pin
# R2 검수 S3-1: 치환 후 소비 모듈의 테이블은 파생 호출이라 "파생==모듈" 비교는 자기비교(tautology).
# 진짜 회귀 가드 = 치환 이전 HEAD 리터럴을 여기 **동결 복사**해 파생 결과를 pin(값이 바뀌면 여기서 실패).
_FROZEN_WATCHER_SPEC = {
    "INTRADAY_ORB": ("BREAKOUT", ("orb_high",)),
    "SWING_BREAKOUT": ("BREAKOUT", ("resistance", "prior_high")),
    "EVENT_CONTINUATION": ("BREAKOUT", ("resistance", "prior_high")),
    "INTRADAY_MOMENTUM_CHASE": ("BREAKOUT", ("prior_high",)),
    "INTRADAY_VWAP_RECLAIM": ("RECLAIM", ("snapshot.vwap", "key_levels.vwap")),
    "INTRADAY_PULLBACK_RETEST": ("PULLBACK", ("support",)),
    "SWING_PULLBACK_BUY": ("PULLBACK", ("support",)),
    "VALUE_PULLBACK_BUY": ("PULLBACK", ("support",)),  # S09 CRR 하락추세 저점매수
    "WYCKOFF_SPRING": ("PULLBACK", ("support",)),  # S10 배치2 레인지 거짓이탈+리클레임
    "SWING_TREND_FOLLOW": ("PULLBACK", ("support",)),
    # W3-1(2026-07-17): premarket_low de-declared → support-only(라이브 provider 09:00~ 페이지백이라
    # 프리마켓 봉 미fetch = premarket_low 구조적 None·이전 체인은 support 로 폴백해 이미 byte-identical).
    "EVENT_GAP_FILL": ("PULLBACK", ("support",)),
}
_FROZEN_SCENARIO_GEOMETRY = {
    "INTRADAY_ORB": ("breakout", ("orb_high",)),
    "SWING_BREAKOUT": ("breakout", ("resistance", "prior_high")),
    "EVENT_CONTINUATION": ("breakout", ("resistance", "prior_high")),
    "INTRADAY_MOMENTUM_CHASE": ("breakout", ("prior_high",)),
    "INTRADAY_VWAP_RECLAIM": ("reclaim", ("key_levels.vwap",)),
    "INTRADAY_PULLBACK_RETEST": ("pullback", ("support",)),
    "SWING_PULLBACK_BUY": ("pullback", ("support",)),
    "VALUE_PULLBACK_BUY": ("pullback", ("support",)),  # S09 CRR
    "WYCKOFF_SPRING": ("pullback", ("support",)),  # S10 배치2
    "SWING_TREND_FOLLOW": ("pullback", ("support",)),
    # W3-1(2026-07-17): premarket_low de-declared → support-only(위 _FROZEN_WATCHER_SPEC 사유 동일).
    "EVENT_GAP_FILL": ("pullback", ("support",)),
}
_FROZEN_ACTIVATION_BY_PLAYBOOK = {
    "INTRADAY_ORB": ("orb_hold", "rvol_confirm"),
    "INTRADAY_VWAP_RECLAIM": ("vwap_control",),
    "INTRADAY_PULLBACK_RETEST": ("level_respect",),
    "INTRADAY_MOMENTUM_CHASE": ("vwap_control", "rvol_confirm"),
    "SWING_BREAKOUT": ("level_respect", "rvol_confirm"),
    "SWING_PULLBACK_BUY": ("level_respect",),
    "VALUE_PULLBACK_BUY": ("level_respect",),  # S09 CRR
    "WYCKOFF_SPRING": ("level_respect",),  # S10 배치2
    "SWING_TREND_FOLLOW": (),
    "EVENT_GAP_FILL": ("vwap_control",),
    "EVENT_CONTINUATION": ("catalyst_confirm", "rvol_confirm"),
}


def test_derive_watcher_spec_equals_frozen_literal():
    from stockbot.entry.watch.watcher import _PLAYBOOK_SPEC
    from stockbot.strategies.strategy_spec import derive_watcher_spec

    assert derive_watcher_spec() == _FROZEN_WATCHER_SPEC
    # 소비 모듈(enum 변환 후)도 동결 리터럴과 정합 — 파생→소비 왕복 anchor
    assert {
        pb: (arch.name, chain) for pb, (arch, chain) in _PLAYBOOK_SPEC.items()
    } == _FROZEN_WATCHER_SPEC


def test_derive_scenario_geometry_equals_frozen_literal():
    from stockbot.scenario.thesis_classifier import _SCENARIO_GEOMETRY
    from stockbot.strategies.strategy_spec import derive_scenario_geometry

    assert derive_scenario_geometry() == _FROZEN_SCENARIO_GEOMETRY
    assert _SCENARIO_GEOMETRY == _FROZEN_SCENARIO_GEOMETRY


def test_derive_activation_by_playbook_equals_frozen_literal():
    from stockbot.entry.activation.activation_policy import DEFAULT_ACTIVATION_POLICY
    from stockbot.strategies.strategy_spec import derive_activation_by_playbook

    assert derive_activation_by_playbook() == _FROZEN_ACTIVATION_BY_PLAYBOOK
    assert DEFAULT_ACTIVATION_POLICY.by_playbook == _FROZEN_ACTIVATION_BY_PLAYBOOK


# ------------------------------------------------------------- R1-③ F9: thesis 매핑 파생 흡수 (동결 pin)
# 치환 이전 HEAD `_PLAYBOOK_THESIS`(thesis_classifier.py:34-44) 리터럴 동결 복사 — 파생 결과를 pin
# (값이 바뀌면 여기서 실패). 소비 모듈 dict 는 치환 후 파생 호출이라 FROZEN 과 왕복 anchor 비교.
_FROZEN_PLAYBOOK_THESIS = {
    "SWING_PULLBACK_BUY": "pullback_to_support_long",
    "VALUE_PULLBACK_BUY": "oversold_reversion_long",  # S09 CRR (반전 논지 — reversion.py:22 정합)
    "WYCKOFF_SPRING": "oversold_reversion_long",  # S10 배치2 (레인지 저점 반전 — S09 동일 계열)
    "INTRADAY_PULLBACK_RETEST": "pullback_to_support_long",
    "SWING_BREAKOUT": "breakout_momentum_long",
    "INTRADAY_ORB": "breakout_momentum_long",
    "INTRADAY_MOMENTUM_CHASE": "breakout_momentum_long",
    "INTRADAY_VWAP_RECLAIM": "oversold_reversion_long",
    "SWING_TREND_FOLLOW": "trend_follow_long",
    "EVENT_GAP_FILL": "gap_continuation_long",
    "EVENT_CONTINUATION": "event_catalyst_long",
}


def test_derive_playbook_thesis_equals_frozen_literal():
    from stockbot.scenario.thesis_classifier import _PLAYBOOK_THESIS
    from stockbot.strategies.strategy_spec import derive_playbook_thesis

    assert derive_playbook_thesis() == _FROZEN_PLAYBOOK_THESIS
    # 소비 모듈(파생 치환 후) 왕복 anchor — 자기비교(tautology) 아닌 동결 리터럴 대조
    assert _PLAYBOOK_THESIS == _FROZEN_PLAYBOOK_THESIS


# ----------------------------------------------------------------- S04 manage prior (R1-② 첫 실값, 2026-07-05)
def test_s04_manage_override_registered():
    # 근거 = flow/13_strategies/S04_swing_breakout/research/01_manage_priors.md (값은 미검증 prior —
    # shadow cohort 조정 대상·원칙 G). 이 핀 = "레지스트리 선언이 곧 전략 SSOT" 동결.
    from stockbot.position.models import ManageParams

    spec = resolve_strategy("SWING_BREAKOUT")
    assert spec.strategy_id == "S04_swing_breakout"
    assert spec.manage == ManageParams(
        tp1_r=1.0, tp1_fraction=0.25, tp2_r=3.0, tp2_fraction=0.33, trail_r=2.0
    )
    # 등급 배수는 글로벌 유지(연구: 등급차 확대 실증 없음·레짐 감쇠는 ContextMult 별도 체인)
    assert spec.grade_risk_mult is None
    # byte-identical 핀: manage 실값 = S02·S03s·S04·S05·S06·S07·S09(7개) — others 3(S01·S03d·S08)은
    # 글로벌 관리(None). S03d/S08 = 디텍터·인프라 부재라 의도적 None(사문 방지·각 plan 참조),
    # S01 은 manage 만 글로벌(stop_source="orb_low" 실값은 별축). S09(CRR) = bear relief rally 빠른
    # 익절 prior(flow/13 S0D §5.6) — manage 오버라이드 있음(others 제외).
    from stockbot.strategies.strategy_spec import resolve_strategy_id as _rid
    others = [s for s in STRATEGY_REGISTRY
              if s.strategy_id not in ("S04_swing_breakout", "S02_vwap_reclaim",
                                       "S05_momentum_chase", "S03s_pullback_swing",
                                       "S06_trend_follow", "S07_gap_fill", "S09_crr_dip_buy",
                                       "S10_wyckoff_spring")]
    assert len(others) == 3
    assert all(s.manage is None for s in others)
    # 사문 방지 핀: S08 = 생산자 0 + catalyst dead gate(S03d 동형 — 디텍터/인프라 선결까지 무주입)
    assert _rid("S08_event_continuation").manage is None
    assert _rid("S03d_pullback_day").manage is None  # 사문 방지 대칭 핀


def test_s04_manage_drives_ladder_split():
    from stockbot.position.models import ManageContext, Position, PositionState
    from stockbot.position.position_manager import PositionManager

    # high_water = 현 tick 가격(=이번 틱이 신고가 아님·gb_frac=0)으로 둬 M-4 피라미딩(신고가 갱신 트리거)·
    # M-3 giveback 을 배제하고 TP1 분량 / TP2 게이팅만 격리한다(피라미딩은 별도 test_s04_manage_pyramiding).
    def _pos(strategy_id, *, state=PositionState.INITIAL_RISK, qty_open=100, stop=9_000.0,
             high_water=10_000.0):
        return Position(
            run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
            per_share_risk=1_000.0, qty_initial=100, qty_open=qty_open, current_stop=stop,
            high_water_price=high_water, state=state, strategy_id=strategy_id,
        )

    pm = PositionManager()
    tp1_ctx = ManageContext(last_price=11_200.0, data_ok=True)  # +1.2R
    # TP1 발화는 양쪽 동일(tp1_r=1.0)이나 분량이 갈라짐: 글로벌 40주 vs S04 25주(runner 보존)
    assert pm.manage(_pos(None, high_water=11_200.0), tp1_ctx).exit_qty == 40
    assert pm.manage(_pos("S04_swing_breakout", high_water=11_200.0), tp1_ctx).exit_qty == 25
    # TP2: +2.5R 에서 글로벌(tp2_r=2.0)은 발화·S04(3.0)는 HOLD — 스윙 우측꼬리 보존
    tp2_ctx = ManageContext(last_price=12_500.0, data_ok=True)
    g = pm.manage(
        _pos(None, state=PositionState.TP1_LOCKED, qty_open=60, stop=10_000.0, high_water=12_500.0),
        tp2_ctx,
    )
    s = pm.manage(
        _pos("S04_swing_breakout", state=PositionState.TP1_LOCKED, qty_open=75, stop=10_000.0,
             high_water=12_500.0),
        tp2_ctx,
    )
    assert g.exit_qty > 0
    assert s.action.value == "hold"


def test_spec_grade_risk_mult_validation_fail_loud():
    # 잠재 결함 폐쇄(2026-07-05 내부조사): override 는 ConvictionParams 의 A>=B>=C 단조 검증 밖이었음.
    import pytest

    with pytest.raises(ValueError, match="monotonic"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"A": 0.5, "B": 1.0})
    with pytest.raises(ValueError, match="keys"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"D": 1.0})
    with pytest.raises(ValueError, match="finite"):
        StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                     situation="breakout_retest", grade_risk_mult={"A": 0.0})
    # 부분 dict(명시 키끼리 단조 충족)는 합법 — 나머지 등급은 공통 폴백(conviction 계약)
    ok = StrategySpec("S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
                      situation="breakout_retest", grade_risk_mult={"A": 2.0, "C": 0.4})
    assert ok.grade_risk_mult == {"A": 2.0, "C": 0.4}


def test_spec_manage_tp_ladder_cross_validation():
    import pytest

    from stockbot.position.models import ManageParams

    with pytest.raises(ValueError, match="tp2_r"):
        StrategySpec(
            "S98_t", ("SWING_BREAKOUT",), "BREAKOUT", "breakout_momentum_long",
            situation="breakout_retest",
            manage=ManageParams(tp1_r=2.0, tp1_fraction=0.4, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0),
        )


# ----------------------------------------------------------------- S02 manage/stop_source prior (R1-②, 2026-07-05)
def test_s02_prior_registered_and_ladder_split():
    # 근거 = flow/13_strategies/S02_vwap_reclaim/research/01_manage_priors.md (미검증 prior — shadow 조정).
    from stockbot.position.models import ManageContext, ManageParams, Position, PositionState
    from stockbot.position.position_manager import PositionManager

    spec = resolve_strategy("INTRADAY_VWAP_RECLAIM")
    assert spec.strategy_id == "S02_vwap_reclaim"
    assert spec.manage == ManageParams(
        tp1_r=1.0, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0
    )
    assert spec.stop_source == "vwap"
    assert spec.grade_risk_mult is None
    assert spec.eod_flatten is True  # 단타 15:19 하드컷 불변

    pos = Position(
        run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
        per_share_risk=1_000.0, qty_initial=100, qty_open=100, current_stop=9_000.0,
        high_water_price=10_000.0, state=PositionState.INITIAL_RISK,
        strategy_id="S02_vwap_reclaim",
    )
    # "절반 익절·잔량 트레일": +1.2R 에서 50주(글로벌 40주와 갈라짐)
    r = PositionManager().manage(pos, ManageContext(last_price=11_200.0, data_ok=True))
    assert r.exit_qty == 50


def test_s02_stop_source_resolves_from_kl_vwap():
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level

    spec = resolve_strategy("INTRADAY_VWAP_RECLAIM")
    # kl.vwap 생산됨(신규 stamp) → 구조 스톱 레벨로 해석
    assert resolve_stop_source_level(spec, KeyLevels(vwap=9_800.0)) == 9_800.0
    # 구 후보(vwap 미생산) → None = tier-ATR 폴백(honest·byte-identical)
    assert resolve_stop_source_level(spec, KeyLevels()) is None


# ----------------------------------------------------------------- S05 manage/stop_source prior (2026-07-05)
def test_s05_prior_registered_and_ladder_split():
    # 근거 = flow/13_strategies/S05_momentum_chase/research/01_manage_priors.md (미검증 prior — shadow 조정).
    from stockbot.position.models import ManageContext, ManageParams, Position, PositionState
    from stockbot.position.position_manager import PositionManager

    spec = resolve_strategy("INTRADAY_MOMENTUM_CHASE")
    assert spec.strategy_id == "S05_momentum_chase"
    assert spec.manage == ManageParams(
        tp1_r=1.5, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0
    )
    assert spec.stop_source == "prior_high"
    assert spec.grade_risk_mult is None
    assert spec.eod_flatten is True  # 단타 15:19 하드컷 불변

    def _pos(strategy_id):
        return Position(
            run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
            per_share_risk=1_000.0, qty_initial=100, qty_open=100, current_stop=9_000.0,
            high_water_price=10_000.0, state=PositionState.INITIAL_RISK, strategy_id=strategy_id,
        )

    pm = PositionManager()
    # tp1_r=1.5 차등 실증: +1.2R 은 TP1 미발화(파셜 0·글로벌 tp1_r=1.0 이면 발화했을 지점). arm breakeven
    # 은 +1.2R>=arm_r 0.75 라 스톱만 breakeven 상향(TRAIL) — TP1 파셜은 여전히 미발화.
    hold = pm.manage(_pos("S05_momentum_chase"), ManageContext(last_price=11_200.0, data_ok=True))
    assert hold.exit_qty == 0
    # +1.7R(>=1.5R) 에서 TP1 발화·절반(50주) 익절
    fire = pm.manage(_pos("S05_momentum_chase"), ManageContext(last_price=11_700.0, data_ok=True))
    assert fire.exit_qty == 50


def test_s04_override_arms_breakeven_with_default_arm_r():
    # R2-c: S04 오버라이드(tp1_r=1.0·arm 필드 미지정 → default arm_r=0.35 M-U9)도 arm 이 자동 파급.
    # +0.9R(>=0.35R·<tp1 1.0R) 에서 스톱 breakeven 상향(전략별 관리에도 arm 이 걸린다).
    from stockbot.position.models import ManageContext, Position, PositionState
    from stockbot.position.position_manager import PositionManager

    spec = resolve_strategy("SWING_BREAKOUT")
    assert spec.strategy_id == "S04_swing_breakout"
    assert spec.manage.arm_r == 0.35  # 오버라이드가 default arm(M-U9) 값을 물려받음
    pos = Position(
        run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
        per_share_risk=1_000.0, qty_initial=100, qty_open=100, current_stop=9_000.0,
        high_water_price=10_000.0, state=PositionState.INITIAL_RISK,
        strategy_id="S04_swing_breakout",
    )
    r = PositionManager().manage(pos, ManageContext(last_price=10_900.0, data_ok=True))  # +0.9R
    assert r.action.value == "trail"
    assert r.reason == "breakeven_armed"
    assert r.new_stop_loss == 10_000.0  # breakeven


def test_s05_stop_source_resolves_from_kl_prior_high():
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level

    spec = resolve_strategy("INTRADAY_MOMENTUM_CHASE")
    # prior_high 채움율 100%(candidate_writer daily 폴백) → 구조 스톱 레벨로 해석
    assert resolve_stop_source_level(spec, KeyLevels(prior_high=9_500.0)) == 9_500.0
    # 부재/비유한 → None = tier-ATR 폴백(honest)
    assert resolve_stop_source_level(spec, KeyLevels()) is None


# ----------------------------------------------------------------- S03s manage prior (R1-②, 2026-07-05)
def test_s03s_prior_mean_reversion_ladder():
    """눌림 = 고승률·저RR 평균회귀 — 빠른 다량 익절(tp1 60%·tp2 1.5R). 근거 =
    flow/13_strategies/S03_pullback/research/01_manage_priors.md (미검증 prior — shadow 조정)."""
    from stockbot.position.models import ManageContext, ManageParams, Position, PositionState
    from stockbot.position.position_manager import PositionManager

    spec = resolve_strategy("SWING_PULLBACK_BUY")
    assert spec.strategy_id == "S03s_pullback_swing"
    assert spec.manage == ManageParams(
        tp1_r=1.0, tp1_fraction=0.6, tp2_r=1.5, tp2_fraction=0.5, trail_r=1.0
    )
    # S0D Phase0 P0-1: stop_source="support_zone_lo"(지지존 하단 무효화 레벨). 이전 None(tier-ATR
    # 폴백)을 Phase0 이 구조 스톱으로 배선(min-floor 가 과타이트 방지).
    assert spec.stop_source == "support_zone_lo"
    assert spec.grade_risk_mult is None

    # high_water = 현 tick(신고가 아님)으로 M-4 피라미딩(신고가 트리거)을 배제하고 TP 게이팅만 격리.
    def _pos(strategy_id, *, state=PositionState.INITIAL_RISK, qty_open=100, stop=9_000.0,
             high_water=10_000.0):
        return Position(
            run_id="r", symbol="005930", entry_price=10_000.0, initial_stop=9_000.0,
            per_share_risk=1_000.0, qty_initial=100, qty_open=qty_open, current_stop=stop,
            high_water_price=high_water, state=state, strategy_id=strategy_id,
        )

    pm = PositionManager()
    # +1.2R: S03s 60주(글로벌 40주와 갈라짐 — 평균회귀 빠른 다량 익절)
    assert pm.manage(
        _pos("S03s_pullback_swing", high_water=11_200.0),
        ManageContext(last_price=11_200.0, data_ok=True),
    ).exit_qty == 60
    # +1.7R(TP1_LOCKED): S03s tp2 1.5R 발화(글로벌 2.0R은 HOLD) — 앞당긴 2차 익절
    ctx = ManageContext(last_price=11_700.0, data_ok=True)
    s = pm.manage(
        _pos("S03s_pullback_swing", state=PositionState.TP1_LOCKED, qty_open=40, stop=10_000.0,
             high_water=11_700.0),
        ctx,
    )
    g = pm.manage(
        _pos(None, state=PositionState.TP1_LOCKED, qty_open=60, stop=10_000.0, high_water=11_700.0),
        ctx,
    )
    assert s.exit_qty > 0
    assert g.action.value == "hold"


# ----------------------------------------------------------------- S06 manage prior (R1-②, 2026-07-05)
def test_s06_prior_runner_preserving_interpolated():
    """폭증 지속형 = 러너 보존 보간값(Wilcox↔Llorente — S04보다 한 단계 완화). 근거 =
    flow/13_strategies/S06_trend_follow/research/01_manage_priors.md (미검증 prior — shadow 조정)."""
    from stockbot.position.models import ManageParams
    from stockbot.shared.contracts.candidate_schema import KeyLevels
    from stockbot.strategies.strategy_spec import resolve_stop_source_level

    spec = resolve_strategy("SWING_TREND_FOLLOW")
    assert spec.strategy_id == "S06_trend_follow"
    assert spec.manage == ManageParams(
        tp1_r=1.0, tp1_fraction=0.25, tp2_r=2.5, tp2_fraction=0.4, trail_r=1.5
    )
    # S0D Phase0 P0-1: stop_source="support"(surge_low). 2026-07-05 '~0.4ATR 초근접' 자가반증은
    # Phase0 의 STOP_MIN_ATR floor(최소거리 1.0*ATR 보장)로 해소 → support 배선 채택.
    assert spec.stop_source == "support"
    assert resolve_stop_source_level(spec, KeyLevels(support=9_500.0)) == 9_500.0
    assert spec.grade_risk_mult is None
    assert spec.eod_flatten is False  # 스윙(오버나이트) 불변


# ----------------------------------------------------------------- S07 manage prior (R1-②, 2026-07-05)
def test_s07_prior_thin_half_scale():
    """지속형 갭 회복(gap_continuation) — 표본 0이라 얇은 차등만(tp1 절반 익절). 근거 =
    flow/13_strategies/S07_gap_fill/research/01_manage_priors.md (미검증 prior — shadow 조정)."""
    from stockbot.position.models import ManageParams

    spec = resolve_strategy("EVENT_GAP_FILL")
    assert spec.strategy_id == "S07_gap_fill"
    assert spec.manage == ManageParams(
        tp1_r=1.0, tp1_fraction=0.5, tp2_r=2.0, tp2_fraction=0.5, trail_r=1.0
    )
    # S0D Phase0 P0-1: stop_source="support"(premarket_low 미생산 → trigger 실질 폴백 support = stop).
    assert spec.stop_source == "support"
    assert spec.grade_risk_mult is None
    assert spec.eod_flatten is False  # 이벤트 = 오버나이트 허용(명시 설계) 불변
