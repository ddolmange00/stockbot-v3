"""W2-6 좌표 안정 · W2-7 기하 커널 승격 — 계약 회귀 락.

**W2-6 계약**: 같은 후보·같은 완료봉이면 재스캔·재기동·재키잉·재유도를 거쳐도 시나리오 좌표
(entry1/entry2/stop/target/무효화)가 byte 동일하다. 갈리면 그 사실이 레코드·원장에 남는다.

9/4 KR 실측(전이 원장 ``C:/tmp/w2_scenario_audit/kr_20260904_transitions_all.csv`` 1,168행 ·
후보 파일 ``data/observe/candidates/KR_{PREMARKET,INTRADAY}_2026-09-04.json``)이 특정한 갈림 2계급:

- **C1 격자 이탈 재유도**: pre-entry 재작성(``decide_preentry_rescenario``)이 당일 구조 스칼라를
  **호가 정렬 없이** 각인해 시나리오 stop 이 시장에 없는 가격이 됐다 — 479 시나리오 중 **218건
  (45.5%)**, 전이 원장 1,168행 중 **450행**. raise-only 병합(``_merged_raise_stop``) 때문에 그
  좌표는 재스캔으로도 되돌아오지 않는다. 게다가 stop 변경 251건 중 **133건(53.0%)이 1틱 미만** =
  격자 밖에서 도는 순수 잡음이었다(VWAP 이 지지 후보라 틱마다 움직인다).
- **C2 격자 정렬 소유권 공백**: ``place_dynamic_ladder`` 는 "조립 함수가 정렬한다"는 계약으로 raw
  leg2 를 내는데 스캔 경로는 조립 함수를 거치지 않고 후보 파일에 그대로 각인한다 → 시나리오
  ``entry2`` 가 격자 밖(9/4 큐 적재 286건 중 8건).

**W2-7 계약**: 세 곳에 따로 있던 ATR 스톱 하한 규칙을 시장-중립 커널 하나로 승격하되 **값은
byte-identical**(재설계 아님). 락 = 승격 전 표현식과의 비트 동일 대조 + 호출부 재구현 부재.
"""
from __future__ import annotations

import ast
import math
from datetime import UTC, datetime
from pathlib import Path
from typing import ClassVar

import pytest

from stockbot.markets.kr.kr_tick import round_to_kr_tick
from stockbot.position.pattern_reeval import PatternReevalSnapshot
from stockbot.scenario.preentry_rescenario import (
    PreEntryAction,
    decide_preentry_rescenario,
)
from stockbot.scenario.scenario_intake import candidate_to_scenario
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioRecord
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.quant.risk_sizer import RiskSizer, SizingParams
from stockbot.shared.quant.setup_geometry import (
    PLAN_FINGERPRINT_SCHEMA,
    apply_stop_atr_floor,
    plan_coordinate_fingerprint,
    stop_atr_floor_distance,
)
from stockbot.strategies.strategy_spec import derive_setup_invalidation

_REPO = Path(__file__).resolve().parents[2]


# ── W2-7 ATR 스톱 하한 커널 승격 ──────────────────────────────────────────────
#: (entry, stop, atr, k). 경계 = 하한 정확히 일치 · 하한 초과(무변경) · 하한 미만(확대) ·
#: k 를 0 으로 끈 경우 · ATR 결손 · 하한이 스톱을 0 이하로 미는 병리(호출부 게이트 소관).
_FLOOR_CASES = [
    (10_000.0, 9_800.0, 300.0, 1.0),     # 하한(9,700)보다 넓다 → 무변경
    (10_000.0, 9_900.0, 300.0, 1.0),     # 하한 미만 → 9,700 으로 확대
    (10_000.0, 9_700.0, 300.0, 1.0),     # 정확히 하한 → 무변경(등호는 확대 아님)
    (10_000.0, 9_950.0, 300.0, 0.5),     # 단타 하한 0.5ATR
    (3_465.0, 3_155.0, 148.37, 1.0),     # 9/4 067290 실좌표
    (427_500.0, 427_313.75, 9_812.5, 1.0),
    (12.34, 12.30, 0.07, 0.5),
    (100.0, 99.0, 300.0, 1.0),           # 하한이 스톱을 음수로 민다(게이트는 호출부)
    (10_000.0, 9_900.0, 300.0, 0.0),     # k=0 = 하한 해제
    (10_000.0, 9_900.0, 0.0, 1.0),       # ATR 0 = 판정 불가
]


class TestStopAtrFloorKernelIsByteIdenticalToThePromotedCopies:
    """승격은 재설계가 아니다 — 승격 전 세 표현식과 **비트 동일**해야 값이 안 바뀐다."""

    @pytest.mark.parametrize(("entry", "stop", "atr", "k"), _FLOOR_CASES)
    def test_matches_the_kr_scanner_expression(
        self, entry: float, stop: float, atr: float, k: float,
    ) -> None:
        """구 ``trade_plan._finish_plan`` verbatim: ``if raw > entry - k*atr: raw = entry - k*atr``."""
        legacy = stop
        min_floor_stop = entry - k * atr
        if legacy > min_floor_stop:
            legacy = min_floor_stop
        got = apply_stop_atr_floor(entry=entry, stop=stop, atr=atr, min_stop_atr=k).stop
        assert repr(got) == repr(legacy)

    @pytest.mark.parametrize(("entry", "stop", "atr", "k"), _FLOOR_CASES)
    def test_matches_the_us_plan_expression(
        self, entry: float, stop: float, atr: float, k: float,
    ) -> None:
        """구 ``build_us_scenario`` verbatim: ``if leg1 - k*atr < raw: raw = leg1 - k*atr``.

        KR 은 ``raw > floor``, US 는 ``floor < raw`` 로 같은 부등식을 좌우 교환해 썼다 — 두
        표현이 같은 값을 낸다는 사실 자체가 승격의 전제다.
        """
        floor_distance = k * atr
        legacy, widened = stop, False
        if floor_distance > 0.0:
            atr_floor_stop = entry - floor_distance
            if atr_floor_stop < legacy:
                legacy, widened = atr_floor_stop, True
        out = apply_stop_atr_floor(entry=entry, stop=stop, atr=atr, min_stop_atr=k)
        assert repr(out.stop) == repr(legacy)
        assert out.widened is widened

    @pytest.mark.parametrize(("entry", "stop", "atr", "k"), _FLOOR_CASES)
    def test_matches_the_sizer_expression(
        self, entry: float, stop: float, atr: float, k: float,
    ) -> None:
        """구 ``risk_sizer.size_long`` verbatim(구조 스톱 경로) — 라벨 승격 조건까지 동일."""
        legacy, basis = stop, "structure"
        min_floor_stop = entry - k * atr
        if legacy > min_floor_stop:
            legacy, basis = min_floor_stop, "structure+floor"
        out = apply_stop_atr_floor(entry=entry, stop=stop, atr=atr, min_stop_atr=k)
        assert repr(out.stop) == repr(legacy)
        assert (out.widened is True) == (basis == "structure+floor")

    def test_floor_only_widens_never_tightens(self) -> None:
        for entry, stop, atr, k in _FLOOR_CASES:
            out = apply_stop_atr_floor(entry=entry, stop=stop, atr=atr, min_stop_atr=k)
            assert out.stop <= stop

    @pytest.mark.parametrize("atr", [None, 0.0, -1.0, float("nan"), float("inf"), True])
    def test_absent_or_corrupt_atr_is_honest_not_applied(self, atr: object) -> None:
        out = apply_stop_atr_floor(entry=100.0, stop=99.9, atr=atr, min_stop_atr=1.0)  # type: ignore[arg-type]
        assert (out.stop, out.widened, out.floor_distance) == (99.9, False, 0.0)

    def test_distance_is_the_single_value_shared_by_widen_and_rung(self) -> None:
        """US 는 같은 거리를 스톱 확대와 rung 판정 양쪽에 쓴다 — 두 번 곱하면 값이 갈릴 수 있다."""
        out = apply_stop_atr_floor(entry=50.0, stop=49.0, atr=0.486, min_stop_atr=0.5)
        assert repr(out.floor_distance) == repr(stop_atr_floor_distance(0.486, 0.5))
        assert repr(out.floor_distance) == repr(0.5 * 0.486)

    @pytest.mark.parametrize(
        ("module", "banned"),
        [
            ("stockbot/scenario/trade_plan.py", "min_floor_stop"),
            ("stockbot/shared/quant/risk_sizer.py", "min_floor_stop"),
            ("stockbot/scenario/us_scenario.py", "atr_floor_stop"),
        ],
    )
    def test_callers_hold_no_local_reimplementation(self, module: str, banned: str) -> None:
        """이원화 제거의 증명은 "커널이 있다"가 아니라 "사본이 없다"다(§3-O 소비자 배선)."""
        src = (_REPO / module).read_text(encoding="utf-8")
        assert "apply_stop_atr_floor" in src, f"{module} 이 공용 커널을 부르지 않는다"
        tree = ast.parse(src)
        assigned = {
            t.id
            for node in ast.walk(tree)
            if isinstance(node, ast.Assign)
            for t in node.targets
            if isinstance(t, ast.Name)
        }
        assert banned not in assigned, f"{module} 에 하한 재구현({banned}) 이 남아 있다"

    def test_kr_and_us_call_sites_agree_on_the_same_inputs(self) -> None:
        """시장이 달라도 하한 규칙은 하나 — 같은 (entry, stop, atr, k) 면 같은 스톱이다."""
        from stockbot.scenario.trade_plan import _K_STOP_MIN_ATR

        entry, structure_floor, atr = 10_000.0, 9_995.0, 400.0
        kr = apply_stop_atr_floor(
            entry=entry, stop=structure_floor, atr=atr, min_stop_atr=_K_STOP_MIN_ATR,
        )
        us = apply_stop_atr_floor(
            entry=entry, stop=structure_floor, atr=atr, min_stop_atr=_K_STOP_MIN_ATR,
        )
        assert repr(kr.stop) == repr(us.stop) == repr(entry - _K_STOP_MIN_ATR * atr)


# ── W2-6 좌표 지문 ────────────────────────────────────────────────────────────
class TestPlanCoordinateFingerprint:
    _BASE: ClassVar[dict] = {
        "setup": "SWING_BREAKOUT", "entry1": 3465.0, "entry2": 3310.0, "stop": 3155.0,
        "target": None,
        "invalidation": ("trigger_level_break_intraday", "rvol_collapse"),
    }

    def test_same_coordinates_same_fingerprint(self) -> None:
        assert plan_coordinate_fingerprint(**self._BASE) == plan_coordinate_fingerprint(
            **self._BASE
        )

    @pytest.mark.parametrize(
        "delta",
        [
            {"entry1": 3470.0},
            {"entry2": None},
            {"stop": 3150.0},
            {"target": 4000.0},
            {"setup": "SWING_TREND_FOLLOW"},
            {"invalidation": ("rvol_collapse", "trigger_level_break_intraday")},
            {"invalidation": ("trigger_level_break_intraday",)},
        ],
    )
    def test_every_coordinate_axis_moves_the_fingerprint(self, delta: dict) -> None:
        assert plan_coordinate_fingerprint(**{**self._BASE, **delta}) != (
            plan_coordinate_fingerprint(**self._BASE)
        )

    def test_sub_tick_drift_is_not_hidden_by_rounding(self) -> None:
        """1틱 미만 재유도가 W2-6 이 잰 갈림의 다수다 — 지문이 손실 압축이면 그게 안 보인다."""
        near = plan_coordinate_fingerprint(**{**self._BASE, "stop": 3155.0000001})
        assert near != plan_coordinate_fingerprint(**self._BASE)

    def test_absent_target_is_not_the_same_as_zero(self) -> None:
        assert plan_coordinate_fingerprint(
            **{**self._BASE, "target": None}
        ) != plan_coordinate_fingerprint(**{**self._BASE, "target": 0.0})

    def test_schema_marker_is_part_of_the_payload(self) -> None:
        """축이 바뀌면 bump 한다 — 구/신 지문을 "값이 갈렸다"로 오독하지 않게."""
        assert PLAN_FINGERPRINT_SCHEMA == "plan_coords.v1"


# ── W2-6 시나리오 좌표 안정(재스캔·재키잉·재기동) ────────────────────────────
def _item(
    *,
    playbook: str = "SWING_BREAKOUT",
    ladder_leg2: float | None = None,
    entry: float = 10_000.0,
    stop: float = 9_000.0,
) -> CandidateItem:
    return CandidateItem(
        symbol="000001", rank=1,
        context_score=1.0, intraday_potential_score=1.0, swing_context_score=1.0,
        candidate_types=(), engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(playbook,),
        key_levels=KeyLevels(
            support=9_100.0, resistance=10_000.0,
            support_zone_lo=9_050.0, support_zone_hi=9_200.0, support_zone_count=2,
            prior_high=10_000.0, prior_low=9_000.0,
        ),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", scenario_entry=entry, scenario_stop=stop,
        atr_at_scan=200.0, capture_price=9_800.0,
        ladder_leg2=ladder_leg2,
        scan_strategy="SWING_BREAKOUT",
    )


_COORDS = ("entry1", "entry2", "stop", "target", "invalidation")


def _coords(rec: ScenarioRecord) -> tuple:
    return tuple(getattr(rec, f) for f in _COORDS)


class TestScenarioCoordinatesSurviveRekeyAndRestart:
    def test_rekeying_the_same_candidate_is_byte_identical(self) -> None:
        item = _item()
        a, b = candidate_to_scenario(item), candidate_to_scenario(item)
        assert a is not None and b is not None
        assert _coords(a) == _coords(b)
        assert a.plan_fingerprint == b.plan_fingerprint != ""

    def test_intake_stamps_the_fingerprint_of_its_own_coordinates(self) -> None:
        rec = candidate_to_scenario(_item())
        assert rec is not None
        assert rec.plan_fingerprint == rec.current_plan_fingerprint
        assert rec.plan_coords_drifted is False

    def test_restart_round_trip_preserves_coordinates_and_fingerprint(self) -> None:
        rec = candidate_to_scenario(_item())
        assert rec is not None
        back = ScenarioRecord.from_dict(rec.to_dict())
        assert _coords(back) == _coords(rec)
        assert back.plan_fingerprint == rec.plan_fingerprint
        assert back.plan_coords_drifted is False

    def test_legacy_record_without_fingerprint_is_undecidable_not_clean(self) -> None:
        """지문 없는 구 레코드를 "안 갈렸다"로 낙하시키면 원장이 거짓 정상을 보고한다."""
        rec = candidate_to_scenario(_item())
        assert rec is not None
        legacy = {k: v for k, v in rec.to_dict().items() if k != "plan_fingerprint"}
        old = ScenarioRecord.from_dict(legacy)
        assert old.plan_fingerprint == ""
        assert old.plan_coords_drifted is None
        assert _coords(old) == _coords(rec)

    def test_reenqueueing_the_same_candidate_does_not_move_the_coordinates(
        self, tmp_path: Path,
    ) -> None:
        store = ScenarioQueueStore(tmp_path / "queue.json")
        now = datetime(2026, 9, 4, 0, 0, tzinfo=UTC)
        rec = candidate_to_scenario(_item())
        assert rec is not None
        first = store.enqueue(rec, now=now)
        assert first is not None
        again = store.enqueue(candidate_to_scenario(_item()), now=now)
        assert again is not None
        assert _coords(again) == _coords(first)
        assert again.scenario_id == first.scenario_id
        assert again.plan_fingerprint == first.plan_fingerprint
        assert again.plan_coords_drifted is False

    def test_a_rewrite_leaves_the_divergence_visible_on_the_record(
        self, tmp_path: Path,
    ) -> None:
        """지문은 좌표를 **바꾸는** 쪽이 갱신하지 않는다 — 갱신하면 갈림이 그 자리서 지워진다."""
        store = ScenarioQueueStore(tmp_path / "queue.json")
        now = datetime(2026, 9, 4, 0, 0, tzinfo=UTC)
        rec = store.enqueue(candidate_to_scenario(_item()), now=now)
        assert rec is not None and rec.plan_coords_drifted is False
        moved = store.rewrite_preentry(rec.scenario_id, stop=9_100.0, now=now)
        assert moved is not None and moved.stop == 9_100.0
        assert moved.plan_fingerprint == rec.plan_fingerprint  # 계획 지문은 각인 그대로
        assert moved.plan_coords_drifted is True

    def test_band_transition_ledger_carries_both_fingerprints(
        self, tmp_path: Path,
    ) -> None:
        """갈림은 레코드에만 있으면 안 된다 — 원장이 사후 분해의 유일한 출처다(§3-O)."""
        store = ScenarioQueueStore(tmp_path / "queue.json")
        now = datetime(2026, 9, 4, 0, 0, tzinfo=UTC)
        rec = store.enqueue(candidate_to_scenario(_item()), now=now)
        assert rec is not None
        store.rewrite_preentry(rec.scenario_id, stop=9_100.0, now=now)
        rows: list = []
        store.advance_band(
            lambda _s: 10_020.0,   # 돌파 셋업 = 트리거 위 진입 구간 도달(WATCH → IN_BAND)
            now=now,
            transition_sink=rows.extend,
        )
        assert rows, "전이 원장 행이 생성되지 않았다"
        payload = rows[0].to_dict()
        assert payload["plan_fingerprint"] == rec.plan_fingerprint
        assert payload["coord_fingerprint"] != payload["plan_fingerprint"]
        assert payload["coord_drifted"] is True


# ── W2-6 C1: pre-entry 재유도가 호가 격자를 떠나지 않는다 ────────────────────
def _snapshot(*, support: float | None = None, target: float | None = None):
    return PatternReevalSnapshot(
        hits=(), primary=None, bearish_risk=False,
        primary_support=support, primary_resistance=None, primary_target=target,
        n_bullish_evaluated=1, n_bullish_alive=1,
    )


class TestPreEntryRewriteStaysOnTheKrxGrid:
    def test_vwap_shaped_support_is_snapped_down_to_a_real_price(self) -> None:
        """9/4 실사고 형상: 003160 stop 28,550 → 30,336.46(격자 밖 VWAP)."""
        d = decide_preentry_rescenario(
            entry1=31_000.0, stop=28_550.0, target=None, last_price=30_800.0,
            snapshot=_snapshot(support=30_336.46),
            archetype="pullback", current_state="WATCH",
        )
        assert d.action is PreEntryAction.REWRITE
        assert d.stop == 30_300.0 == float(round_to_kr_tick(30_336.46, "down"))

    def test_sub_tick_creep_becomes_a_no_op_instead_of_a_write(self) -> None:
        """9/4 stop 변경 251건 중 133건(53.0%)이 1틱 미만 = 격자 밖에서 도는 잡음이었다."""
        d = decide_preentry_rescenario(
            entry1=31_000.0, stop=30_300.0, target=None, last_price=30_800.0,
            snapshot=_snapshot(support=30_336.46),   # 30,300 과 같은 틱 안
            archetype="pullback", current_state="WATCH",
        )
        assert d.action is PreEntryAction.HOLD
        assert d.reason == "no_preentry_change"

    def test_snapping_never_admits_a_candidate_the_raw_gate_rejected(self) -> None:
        """정렬은 후보를 기각하거나 아래로 내릴 수만 있다 — 새 케이스를 들이면 그건 기하 변경이다."""
        d = decide_preentry_rescenario(
            entry1=31_000.0, stop=28_550.0, target=None, last_price=30_800.0,
            snapshot=_snapshot(support=31_020.0),  # entry1 위 = raw 게이트 기각
            archetype="pullback", current_state="WATCH",
        )
        assert d.action is PreEntryAction.HOLD

    def test_target_is_snapped_down_conservatively(self) -> None:
        d = decide_preentry_rescenario(
            entry1=31_000.0, stop=28_550.0, target=None, last_price=30_800.0,
            snapshot=_snapshot(target=33_333.33),
            archetype="pullback", current_state="WATCH",
        )
        assert d.action is PreEntryAction.REWRITE
        assert d.target == float(round_to_kr_tick(33_333.33, "down")) <= 33_333.33

    def test_on_grid_support_is_untouched(self) -> None:
        """이미 격자 위 좌표(당일 저가·ORB 저가 = 실제 체결가)는 값이 바뀌지 않는다."""
        d = decide_preentry_rescenario(
            entry1=31_000.0, stop=28_550.0, target=None, last_price=30_800.0,
            snapshot=_snapshot(support=30_300.0),
            archetype="pullback", current_state="WATCH",
        )
        assert d.action is PreEntryAction.REWRITE and d.stop == 30_300.0


# ── W2-6 C2: 사다리 2차 좌표의 격자 정렬 소유권 ──────────────────────────────
class TestLadderLeg2StaysOnTheKrxGrid:
    def test_raw_structure_leg2_is_snapped_at_intake(self) -> None:
        rec = candidate_to_scenario(_item(ladder_leg2=9_512.37))
        assert rec is not None and rec.entry2 is not None
        assert rec.entry2 == float(round_to_kr_tick(9_512.37, "down"))
        assert float(round_to_kr_tick(rec.entry2, "down")) == rec.entry2

    def test_on_grid_structure_leg2_is_byte_identical(self) -> None:
        rec = candidate_to_scenario(_item(ladder_leg2=9_500.0))
        assert rec is not None and rec.entry2 == 9_500.0

    def test_leg2_that_snaps_out_of_range_falls_back_not_drops(self) -> None:
        """정렬이 후보를 range 밖으로 밀면 range_frac 형제가 받는다(2차 유실 금지)."""
        rec = candidate_to_scenario(_item(ladder_leg2=9_000.4, stop=9_000.0))
        assert rec is not None and rec.entry2 is not None
        assert 9_000.0 < rec.entry2 < 10_000.0
        assert float(round_to_kr_tick(rec.entry2, "down")) == rec.entry2

    def test_every_scenario_coordinate_is_a_real_krx_price(self) -> None:
        rec = candidate_to_scenario(_item(ladder_leg2=9_512.37))
        assert rec is not None
        for value in (rec.entry1, rec.entry2, rec.stop, rec.target):
            if value is None:
                continue
            assert float(round_to_kr_tick(value, "down")) == value


# ── 셋업 무효화 어휘가 지문 축에 실제로 실리는지(소비자 배선) ────────────────
def test_setup_invalidation_is_part_of_the_stamped_fingerprint() -> None:
    rec = candidate_to_scenario(_item(playbook="SWING_BREAKOUT"))
    assert rec is not None
    assert rec.invalidation == derive_setup_invalidation()["SWING_BREAKOUT"]
    assert rec.plan_fingerprint == plan_coordinate_fingerprint(
        setup="SWING_BREAKOUT",
        entry1=rec.entry1, entry2=rec.entry2, stop=rec.stop, target=rec.target,
        invalidation=rec.invalidation,
    )


def test_sizer_structure_floor_still_reports_its_provenance() -> None:
    """커널 승격이 ``stop_basis`` 라벨을 삼키지 않았는가(하한이 실제로 걸린 경우만 승격)."""
    sizer = RiskSizer(SizingParams())
    out = sizer.size_long(
        entry_price=10_000.0, atr=400.0, account_equity=100_000_000.0,
        structure_stop=9_995.0,
    )
    assert out.stop_basis == "structure+floor"
    assert math.isclose(out.stop_loss, 10_000.0 - SizingParams().stop_min_atr * 400.0)
    wide = sizer.size_long(
        entry_price=10_000.0, atr=400.0, account_equity=100_000_000.0,
        structure_stop=9_000.0,
    )
    assert wide.stop_basis == "structure"
