"""W1-C1 (flow_V2/entry/plan.md §W1-C1): C1c 리테스트 래치 상태를 emission 강등 게이트로 승격.

오프라인 완결(소비자 없이 전 분기 커버 — 원칙 H). 커버 축:
  1. ``breakout_strength_ok`` 순수 fn — rvol{None/weak/strong} x turnover{None/weak/strong}, fail-CLOSED.
  2. ``demote_immediate_for_retest`` 분기표 — {SWING/DAY}x{BREAKOUT/PULLBACK}x{state None/WATCH/
     APPROACH/RETEST_ARMED/TRIGGERED}x{strength T/F} 유효칸 전수 + 강등-only 단조 + 앵커부재 폴백.
  3. ``ScenarioQueueStore.state_for``/``state_map`` — 매핑/미매핑/TRIGGERED/terminal-evict(→None), 부수효과 0.
  4. ``ScenarioQueueReloader.state_for`` 위임 — playbook None / read 오류 fail-open(None).
  5. observe/order 파리티(stub state_fn) + **실 큐 + advance 경로 순서 파리티**(F1: 확증 틱 advance→평가).
  6. **SA-1**: 강등-집합 = 사다리 라우팅-집합 정렬(``is_breakout_family``) — 비정렬 클래스(EVENT_DRIVEN) 강등 제외.
  7. **SA-2**: ``state_for`` 틱-스코프 memoize — 반복 조회 1회 read 상환 + write(advance) 후 무효화 freshness.

불변식: 강등-only(격상 금지·새 진입 경로 0). 발주 자체는 would_trigger/fire_gate 권위 불변 — 이 helper 는
intent 만 강등한다(발주 미게이트).
"""
from __future__ import annotations

import math
from datetime import UTC, datetime, timedelta
from typing import ClassVar

import pytest

from stockbot.app.runtime.observe_loop import ScenarioQueueReloader
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.entry.watch.entry_confirm import breakout_strength_ok
from stockbot.entry.watch.models import WatchResult
from stockbot.entry.watch.watcher import demote_immediate_for_retest
from stockbot.scenario.scenario_queue import (
    Archetype,
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioState,
)
from stockbot.shared.contracts.candidate_schema import (
    CandidateItem,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.contracts.feed_models import PriceSnapshot

_REF = 72000.0
_NOW = datetime(2026, 6, 15, 0, 0, 0, tzinfo=UTC)


# ── breakout_strength_ok ─────────────────────────────────────────────────────────
def _snap(price: float, volume: float | None) -> PriceSnapshot:
    return PriceSnapshot(symbol="000660", ts_iso=_NOW.isoformat(), price=price, volume=volume)


_RVOL_STRONG = 3.0
_TURN_STRONG = 10_000_000_000.0


class TestBreakoutStrengthOk:
    """강한 돌파 = rvol AND turnover 둘 다 강함. rvol None/turnover None = fail-CLOSED(False)."""

    def test_both_strong_is_true(self):
        # turnover = 10000 x 2_000_000 = 2e10 >= 1e10
        assert breakout_strength_ok(
            5.0, _snap(10_000.0, 2_000_000.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is True

    @pytest.mark.parametrize("rvol", [None, float("nan"), 2.99, 0.0])
    def test_weak_or_missing_rvol_is_false(self, rvol):
        assert breakout_strength_ok(
            rvol, _snap(10_000.0, 2_000_000.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    def test_strong_rvol_but_weak_turnover_is_false(self):
        # turnover = 10000 x 100 = 1e6 < 1e10
        assert breakout_strength_ok(
            5.0, _snap(10_000.0, 100.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    @pytest.mark.parametrize("snap", [
        _snap(10_000.0, None),               # no producer
        _snap(float("nan"), 2_000_000.0),    # bad price
        _snap(10_000.0, float("-1")),        # negative vol
    ])
    def test_missing_turnover_is_false(self, snap):
        assert breakout_strength_ok(
            5.0, snap, rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is False

    def test_exact_threshold_is_inclusive(self):
        # rvol == strong, turnover == strong → True (>= 경계 포함)
        assert breakout_strength_ok(
            _RVOL_STRONG, _snap(_TURN_STRONG, 1.0),
            rvol_strong=_RVOL_STRONG, turnover_strong=_TURN_STRONG,
        ) is True


# ── demote_immediate_for_retest ──────────────────────────────────────────────────
def _watch(intent: TriggerIntent, *, archetype: Archetype | None = Archetype.BREAKOUT,
           ref: float | None = _REF, limit: float | None = None) -> WatchResult:
    return WatchResult(
        intent=intent, limit_price=limit, archetype=archetype,
        trigger_ref=ref, ref_source="orb_high",
    )


_PRE_CONFIRM_STATES = [
    ScenarioState.WATCH, ScenarioState.APPROACH, ScenarioState.RETEST_ARMED,
]


class TestDemoteFires:
    """강등 발생 = SWING ∧ BREAKOUT ∧ IMMEDIATE ∧ 매핑됨 ∧ (state != TRIGGERED) ∧ ¬strength."""

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_swing_breakout_preconfirm_weak_demotes_to_queue(self, state):
        src = _watch(TriggerIntent.IMMEDIATE)
        out = demote_immediate_for_retest(src, state, strength_ok=False, style="SWING")
        assert out is not src  # identity = 강등 판정 계약(provenance)
        assert out.intent is TriggerIntent.QUEUE
        assert out.limit_price == _REF  # QUEUE limit = trigger 레벨(chase/conviction-demote 동형)
        assert out.trigger_ref == src.trigger_ref  # 나머지 필드 보존
        assert out.archetype is src.archetype


class TestDemoteNoOp:
    """무변경(byte-parity·identity) 케이스 전수."""

    def test_triggered_keeps_immediate(self):
        """리테스트 확증(TRIGGERED) → IMMEDIATE 허용(당연 발화)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, ScenarioState.TRIGGERED, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_strong_breakout_bypasses(self, state):
        """강한 돌파(strength_ok) → 확증 전이라도 IMMEDIATE 유지(bypass)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, state, strength_ok=True, style="SWING") is src

    def test_unmapped_none_state_is_permissive(self):
        """큐 미매핑(state None) → permissive 폴백(현행 IMMEDIATE 보존·점진 도입)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, None, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("style", ["DAY", None, "swing"])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_swing_untouched(self, style, state):
        """비SWING(DAY/None/대소문자 불일치) → 무접촉(단타는 EOD flatten·리테스트 부재)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style=style) is src

    @pytest.mark.parametrize("archetype", [
        Archetype.PULLBACK, Archetype.RECLAIM, None,
    ])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_breakout_untouched(self, archetype, state):
        """비BREAKOUT(눌림/리클레임/None) → 무접촉(리테스트 사다리 대상 아님)."""
        src = _watch(TriggerIntent.IMMEDIATE, archetype=archetype)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING") is src

    @pytest.mark.parametrize("intent", [
        TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE, TriggerIntent.WATCH,
    ])
    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_immediate_intent_untouched(self, intent, state):
        """지정가/사다리/관망 = 강등 대상 아님(IMMEDIATE 만 금지)."""
        limit = 71000.0 if intent in (
            TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        src = _watch(intent, limit=limit)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING") is src


class TestAnchorMissingFallback:
    """앵커(trigger_ref) 부재: QUEUE(limit 필수) 불가 → WATCH. 진입을 만들지 않는다(강등-only)."""

    @pytest.mark.parametrize("ref", [None, float("nan"), float("inf"), 0.0, -1.0])
    def test_bad_anchor_demotes_to_watch(self, ref):
        out = demote_immediate_for_retest(
            _watch(TriggerIntent.IMMEDIATE, ref=ref),
            ScenarioState.WATCH, strength_ok=False, style="SWING",
        )
        assert out.intent is TriggerIntent.WATCH
        assert out.limit_price is None


class TestDemoteOnlyMonotonic:
    """강등-only 불변식: 전 조합에서 출력 intent 는 입력보다 공격적일 수 없다.

    공격성 순서: WATCH < QUEUE < PULLBACK_LIMIT < IMMEDIATE.
    """

    _RANK: ClassVar[dict[TriggerIntent, int]] = {
        TriggerIntent.WATCH: 0, TriggerIntent.QUEUE: 1,
        TriggerIntent.PULLBACK_LIMIT: 2, TriggerIntent.IMMEDIATE: 3,
    }

    @pytest.mark.parametrize("intent", list(TriggerIntent))
    @pytest.mark.parametrize("state", [None, *_PRE_CONFIRM_STATES, ScenarioState.TRIGGERED])
    @pytest.mark.parametrize("strength_ok", [True, False])
    @pytest.mark.parametrize("style", ["SWING", "DAY"])
    @pytest.mark.parametrize("archetype", [Archetype.BREAKOUT, Archetype.PULLBACK])
    def test_never_escalates(self, intent, state, strength_ok, style, archetype):
        limit = 71000.0 if intent in (
            TriggerIntent.PULLBACK_LIMIT, TriggerIntent.QUEUE) else None
        out = demote_immediate_for_retest(
            _watch(intent, archetype=archetype, limit=limit),
            state, strength_ok=strength_ok, style=style,
        )
        assert self._RANK[out.intent] <= self._RANK[intent]
        if out.intent is TriggerIntent.QUEUE and limit is None:
            # 새로 QUEUE 로 강등했으면 limit 계약(decide QUEUE = limit 필수) 충족
            assert out.limit_price is not None and math.isfinite(out.limit_price)


# ── ScenarioQueueStore.state_for ─────────────────────────────────────────────────
def _view(symbol: str) -> CandidateItem:
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(), allowed_playbooks=(),
        key_levels=KeyLevels(), activation_required=(), risk_flags=(), engine_votes=(),
    )


def _swing_breakout(symbol="000660", playbook="momentum_breakout", **over) -> ScenarioRecord:
    base = {
        "symbol": symbol, "playbook": playbook, "archetype": Archetype.BREAKOUT,
        "entry1": 200.0, "stop": 180.0, "candidate_view": _view(symbol),
        "target": 260.0, "zone_lo": 190.0, "zone_hi": 205.0, "style": "SWING",
    }
    base.update(over)
    return ScenarioRecord(**base)


def _store(tmp_path) -> ScenarioQueueStore:
    return ScenarioQueueStore(
        tmp_path / "scenario_queue.json",
        ttl_hours_by_style={"DAY": 24.0, "SWING": 120.0},
        default_ttl_hours=24.0, cooldown_hours=24.0, approach_pct=0.01,
    )


class TestStoreStateFor:
    def test_mapped_returns_state(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("000660", "momentum_breakout") is ScenarioState.WATCH

    def test_unmapped_symbol_returns_none(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("999999", "momentum_breakout") is None

    def test_unmapped_playbook_returns_none(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        assert store.state_for("000660", "other_playbook") is None

    def test_triggered_state_is_read(self, tmp_path):
        store = _store(tmp_path)
        enq = store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        store.mark_triggered(enq.scenario_id, at=(_NOW + timedelta(minutes=1)).isoformat())
        assert store.state_for("000660", "momentum_breakout") is ScenarioState.TRIGGERED

    def test_missing_file_returns_none(self, tmp_path):
        assert _store(tmp_path).state_for("000660", "momentum_breakout") is None

    def test_state_for_is_side_effect_free(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        before = [(r.symbol, r.state) for r in store.active_records()]
        store.state_for("000660", "momentum_breakout")
        store.state_for("999999", "x")
        after = [(r.symbol, r.state) for r in store.active_records()]
        assert before == after


# ── ScenarioQueueReloader.state_for delegation ───────────────────────────────────
class _Boom:
    """상태 read(state_map)가 raise 하는 store 스텁(reloader fail-open 검증)."""

    path = "/nonexistent/scenario_queue.json"

    def records_watching(self):
        return []

    def state_map(self):
        raise OSError("disk gone")


class TestReloaderStateForDelegation:
    def _reloader(self, tmp_path, store):
        return ScenarioQueueReloader(
            {"DATA_STATE_DIR": str(tmp_path)}, store=store,
        )

    def test_delegates_to_store(self, tmp_path):
        store = _store(tmp_path)
        store.enqueue(_swing_breakout(), data_quality="OK", now=_NOW)
        rel = self._reloader(tmp_path, store)
        assert rel.state_for("000660", "momentum_breakout") is ScenarioState.WATCH

    def test_none_playbook_returns_none(self, tmp_path):
        store = _store(tmp_path)
        rel = self._reloader(tmp_path, store)
        assert rel.state_for("000660", None) is None

    def test_store_error_is_fail_open_none(self, tmp_path):
        rel = self._reloader(tmp_path, _Boom())
        assert rel.state_for("000660", "momentum_breakout") is None


# ── observe/order 파리티: 배선 통합(강등이 eval_row 까지 관통, 두 루프 동일) ────────────
import dataclasses  # noqa: E402
from types import SimpleNamespace  # noqa: E402

import httpx  # noqa: E402

from stockbot.app.runtime import order_loop as order_loop_mod  # noqa: E402
from stockbot.app.runtime.live_boot import build_live_runtime  # noqa: E402
from stockbot.app.runtime.observe_loop import (  # noqa: E402
    _dry_run_entry,
    build_observe_runtime,
    observe_once,
)
from stockbot.app.runtime.order_loop import (  # noqa: E402
    LoopLedger,
    build_order_runtime,
)
from stockbot.entry.activation.models import (  # noqa: E402
    ActivationResult,
    ActivationState,
)
from stockbot.entry.conviction import ConvictionParams  # noqa: E402
from stockbot.shared.utils.env_loader import Settings  # noqa: E402

_PAPER_URL = "https://openapivts.koreainvestment.com:29443"
_PROD_URL = "https://openapi.koreainvestment.com:9443"
_NOW_ISO = "2026-05-29T06:00:00+00:00"
# C1b 직교화: 전 후보 A등급(conviction 강등 무발동)으로 고정 — 이 파일은 C1c(리테스트) 강등만 검증.
_GRADE_A = ConvictionParams(grade_a_min=1, grade_b_min=0)


class _StubActivation:
    def evaluate(self, ctx):
        return ActivationResult(
            state=ActivationState.ACTIVATED, outcomes={}, unmet=(), rvol_band=None,
        )


class _StubWatcher:
    """항상 IMMEDIATE breakout 방출(강등 前 상태) — 실 watcher 기하 의존 제거."""

    def evaluate(self, candidate, snapshot, *, vi_recent=False, now=None,
                 primary_override=None, sector_caution=False):  # D-3 seam
        return WatchResult(
            intent=TriggerIntent.IMMEDIATE, limit_price=None, archetype=Archetype.BREAKOUT,
            trigger_ref=100.0, ref_source="test",
        )


def _transport():
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        return httpx.Response(200, json={"rt_cd": "0", "output1": []})

    return httpx.MockTransport(handler)


def _order_settings(tmp_path):
    return Settings({
        "KIS_ENV": "prod", "KIS_BASE_URL": _PROD_URL,
        "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND", "ENABLE_TRADING": "true",
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678", "KIS_ACCOUNT_PD": "01",
        "DATA_STATE_DIR": str(tmp_path / "s"), "DATA_LEDGER_DIR": str(tmp_path / "l"),
    }, "test")


def _paper_settings(tmp_path):
    return Settings({
        "KIS_ENV": "paper", "KIS_BASE_URL": _PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": "12345678", "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "s"), "DATA_LEDGER_DIR": str(tmp_path / "l"),
    }, "test")


def _swing_breakout_candidate() -> CandidateItem:
    return CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("momentum_breakout",), key_levels=KeyLevels(resistance=100.0),
        activation_required=(), risk_flags=(), engine_votes=(), style="SWING",
    )


def _weak_snap() -> PriceSnapshot:
    # volume None → turnover None → strength_ok False (bypass 불가·강등 적용).
    return PriceSnapshot(symbol="000660", ts_iso=_NOW_ISO, price=101.0, volume=None)


def _order_eval(tmp_path, state_fn):
    http = httpx.Client(transport=_transport())
    with http:
        live = build_live_runtime(_order_settings(tmp_path), now_iso=_NOW_ISO, nonce="ab12", http=http)
        rt = build_order_runtime(live, conviction_params=_GRADE_A)
        rt = dataclasses.replace(
            rt, observe=dataclasses.replace(
                rt.observe, activation=_StubActivation(), watcher=_StubWatcher()),
        )
        eval_row, _sub = order_loop_mod._evaluate_and_submit_entry(
            live, rt, _swing_breakout_candidate(), _weak_snap(), True,
            open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=True,
            account_equity=1e8, kill_switch_active=False, daily_pnl_pct=0.0,
            data_quality_status="ok", trading_date="2026-05-29",
            scenario_state_fn=state_fn,
        )
    return eval_row


def _observe_eval(tmp_path, state_fn):
    http = httpx.Client(transport=_transport())
    with http:
        live = build_live_runtime(_paper_settings(tmp_path), now_iso=_NOW_ISO, nonce="ab12", http=http)
        obs = build_observe_runtime(live, conviction_params=_GRADE_A)
        obs = dataclasses.replace(obs, activation=_StubActivation(), watcher=_StubWatcher())
        return _dry_run_entry(
            obs, _swing_breakout_candidate(), _weak_snap(), True,
            now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC), scenario_state_fn=state_fn,
        )


class TestObserveOrderParity:
    """배선 통합: scenario_state_fn 이 두 루프에서 동일하게 IMMEDIATE→QUEUE 강등을 관통한다."""

    @pytest.mark.parametrize("state,expected_intent,expected_prov", [
        (ScenarioState.WATCH, "queue", "retest_pending"),        # 확증 전 weak → 강등
        (ScenarioState.RETEST_ARMED, "queue", "retest_pending"),  # 리테스트 무장 中 → 강등
        (ScenarioState.TRIGGERED, "immediate", None),            # 확증됨 → IMMEDIATE 유지
        (None, "immediate", None),                               # 미매핑 → permissive
    ])
    def test_order_and_observe_agree(self, tmp_path, state, expected_intent, expected_prov):
        def _fn(_sym, _pb):
            return state

        order_row = _order_eval(tmp_path / "o", _fn)
        obs_row = _observe_eval(tmp_path / "b", _fn)
        assert order_row.trigger_intent == expected_intent
        assert obs_row.trigger_intent == expected_intent
        assert order_row.intent_demoted_by == expected_prov
        assert obs_row.intent_demoted_by == expected_prov

    def test_unwired_state_fn_is_byte_identical_immediate(self, tmp_path):
        """scenario_state_fn None(미배선) = 강등 무접촉(IMMEDIATE 보존·기존 거동)."""
        order_row = _order_eval(tmp_path / "o", None)
        obs_row = _observe_eval(tmp_path / "b", None)
        assert order_row.trigger_intent == "immediate"
        assert obs_row.trigger_intent == "immediate"
        assert order_row.intent_demoted_by is None
        assert obs_row.intent_demoted_by is None


# ── 실 큐 파일 + advance 경로: 순서 파리티(확증 틱 = advance→평가) ──────────────────
# 위 TestObserveOrderParity 는 stub state_fn(상수)라 루프 내부의 advance↔평가 *순서* 역전을 못 잡는다
# (F1 검수 findings). 여기서는 실 ScenarioQueueStore 를 RETEST_ARMED 로 시드하고 확증 바(되돌림 홀드:
# close≥level ∧ low≤level·tol)를 공급해 **루프 내부 advance 가 RETEST_ARMED→TRIGGERED 로 먼저 전진**
# 해야만 강등이 무접촉(IMMEDIATE)이 되도록 만든다. observe 가 (구판처럼) 평가→advance 순서면 확증 틱에
# RETEST_ARMED 를 읽어 QUEUE 로 강등 → order(advance→평가)와 판정이 갈린다 = 충실도 파괴. 이 테스트가
# 그 순서 버그를 직접 잡는다(non-confirm 케이스는 강등 경로가 살아 있음을 대조로 증명).
_C_NOW = datetime(2026, 5, 29, 6, 0, 0, tzinfo=UTC)
_C_NOW2 = _C_NOW + timedelta(seconds=1)
_LEVEL = 100.0  # candidate.key_levels.resistance == record.entry1
# 실 store 는 candidate_view 를 직렬화→재검증(스키마)하므로 등록된 playbook 이어야 한다(stub 파리티가 쓰던
# 'momentum_breakout' 은 PLAYBOOKS 미등록 → corrupt-evict). SWING_BREAKOUT = swing 돌파(select_primary_playbook
# SWING_* 우선과 정합).
_REAL_PB = "SWING_BREAKOUT"


def _real_candidate() -> CandidateItem:
    return CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=(_REAL_PB,), key_levels=KeyLevels(resistance=_LEVEL),
        activation_required=(), risk_flags=(), engine_votes=(), style="SWING",
    )


def _armed_store(tmp_path):
    """실 store 를 WATCH→RETEST_ARMED 로 시드(확증 직전 상태). advance 는 루프가 쓰는 SAME 메서드."""
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    rec = ScenarioRecord(
        symbol="000660", playbook=_REAL_PB, archetype=Archetype.BREAKOUT,
        entry1=_LEVEL, stop=90.0, candidate_view=_real_candidate(),
        target=130.0, style="SWING",
    )
    store.enqueue(rec, data_quality="OK", now=_C_NOW)
    reloader = ScenarioQueueReloader(
        Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), store=store,
    )
    # setup: 종가 돌파(close=102 > 100*1.005) → RETEST_ARMED (WATCH 은 retest 미평가·day_low 무관).
    reloader.advance(
        lambda _s: 102.0, now=_C_NOW,
        retest_buffer_pct=0.5, retest_tol_pct=0.5,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=101.9, mark=102.0),
    )
    assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
    return store, reloader


def _confirm_price_transport(*, low: float):
    """token + 빈 잔고 + inquire-price(확증 바: close=101) + 호가창. day_low(=low)로 confirm/non-confirm 제어."""
    body = {"rt_cd": "0", "output": {
        "stck_prpr": "101", "wghn_avrg_stck_prc": "101",
        "stck_hgpr": "106", "stck_lwpr": str(low), "acml_vol": "1000000",
    }}
    book = {"rt_cd": "0", "output1": {"bidp1": "100", "askp1": "101"}}

    def handler(req: httpx.Request) -> httpx.Response:
        p = req.url.path
        if p == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        if "inquire-asking-price" in p:
            return httpx.Response(200, json=book)
        if "inquire-price" in p:
            return httpx.Response(200, json=body)
        return httpx.Response(200, json={"rt_cd": "0", "output1": []})

    return httpx.MockTransport(handler)


def _observe_confirm(tmp_path, *, low: float):
    """실 observe_once 확증 틱 — 내부 advance(평가 앞·W1-C1 파리티)가 상태를 전진시킨 뒤 평가한다."""
    store, reloader = _armed_store(tmp_path)
    http = httpx.Client(transport=_confirm_price_transport(low=low))
    with http:
        live = build_live_runtime(
            _paper_settings(tmp_path / "rt"), now_iso=_NOW_ISO, nonce="ab12", http=http,
        )
        obs = build_observe_runtime(live, conviction_params=_GRADE_A)
        obs = dataclasses.replace(obs, activation=_StubActivation(), watcher=_StubWatcher())
        report = observe_once(
            live, obs, candidates=[_real_candidate()],
            entry_ledger=reloader, now=_C_NOW2,
        )
    return report.entry_evals.get("000660"), store


def _order_confirm(tmp_path):
    """order_tick 순서 재현(advance→평가) — 확증 바로 advance 후 state_for 로 평가."""
    store, reloader = _armed_store(tmp_path)
    # 확증 틱 advance(order_tick 내부 advance 와 SAME 메서드·인자) → RETEST_ARMED→TRIGGERED.
    reloader.advance(
        lambda _s: 101.0, now=_C_NOW2,
        retest_buffer_pct=0.5, retest_tol_pct=0.5,
        wait_ctx_fn=lambda _s: SimpleNamespace(day_low=100.4, mark=101.0),
    )
    assert store.active_records()[0].state is ScenarioState.TRIGGERED
    http = httpx.Client(transport=_transport())
    with http:
        live = build_live_runtime(
            _order_settings(tmp_path / "rt"), now_iso=_NOW_ISO, nonce="ab12", http=http,
        )
        rt = build_order_runtime(live, conviction_params=_GRADE_A)
        rt = dataclasses.replace(
            rt, observe=dataclasses.replace(
                rt.observe, activation=_StubActivation(), watcher=_StubWatcher()),
        )
        eval_row, _sub = order_loop_mod._evaluate_and_submit_entry(
            live, rt, _real_candidate(), _weak_snap(), True,
            open_symbols=frozenset(), ledger=LoopLedger(), skip_submit=True,
            account_equity=1e8, kill_switch_active=False, daily_pnl_pct=0.0,
            data_quality_status="ok", trading_date="2026-05-29",
            scenario_state_fn=reloader.state_for,
        )
    return eval_row


class TestRealQueueAdvanceParity:
    """실 큐 + advance 경로: 확증 틱에 observe(내부 advance→평가)·order(advance→평가)가 동일 판정."""

    def test_confirm_tick_both_keep_immediate(self, tmp_path):
        # confirm 바(low=100.4 ≤ 100*1.005 터치·close=101 홀드) → 내부 advance 가 평가 **앞**에서
        # RETEST_ARMED→TRIGGERED 전진 → 강등 무접촉(IMMEDIATE). 구판(평가→advance) observe 면 QUEUE 로 갈림.
        obs_row, obs_store = _observe_confirm(tmp_path / "obs", low=100.4)
        order_row = _order_confirm(tmp_path / "ord")
        assert obs_store.active_records()[0].state is ScenarioState.TRIGGERED  # advance 가 실제로 돎
        assert obs_row is not None
        assert obs_row.trigger_intent == "immediate"
        assert obs_row.intent_demoted_by is None
        assert order_row.trigger_intent == "immediate"
        assert order_row.intent_demoted_by is None

    def test_nonconfirm_tick_observe_demotes_to_queue(self, tmp_path):
        # non-confirm(low=100.8 = 되돌림 없음·레벨 미터치) → 내부 advance no-op(RETEST_ARMED 잔존) → 평가가
        # 실 상태를 읽어 QUEUE 강등. 강등 경로가 살아 있음(=confirm 케이스의 IMMEDIATE 가 advance 의 전진
        # 덕임)을 대조 증명. old·new 둘 다 QUEUE 라 순서 버그를 잡진 않지만 confirm 케이스의 전제를 굳힌다.
        obs_row, obs_store = _observe_confirm(tmp_path, low=100.8)
        assert obs_store.active_records()[0].state is ScenarioState.RETEST_ARMED
        assert obs_row is not None
        assert obs_row.trigger_intent == "queue"
        assert obs_row.intent_demoted_by == "retest_pending"


# ── SA-1: 강등-집합 = 사다리 라우팅-집합 정렬(candidate_is_breakout) ────────────────────
# 강등(demote_immediate_for_retest)이 SWINGxBREAKOUT-archetype-매핑-weak 를 QUEUE 로 내리는데, 그 보상인
# 리테스트 사다리(breakout_retest_queue)는 candidate_is_breakout(스캔 X-A breakout-family)일 때만 성립한다.
# 정렬이 어긋나면 비-family(EVENT_DRIVEN 등: watcher archetype 은 BREAKOUT 이나 candidate_types 는 event)가
# 강등되고도 사다리를 못 받아 발화가 순손실된다(검수 SA-1). is_breakout_family 게이트로 두 집합을 정렬한다.
def _event_candidate() -> CandidateItem:
    """EVENT_DRIVEN 후보 — candidate_types ∉ BREAKOUT_FAMILY_TYPES(비정렬 클래스·발화 사다리 없음)."""
    return CandidateItem(
        symbol="000660", rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=60.0, candidate_types=("EVENT_DRIVEN",),
        engine_family_scores=EngineFamilyScores(liquidity=90.0),
        allowed_playbooks=("EVENT_CONTINUATION",), key_levels=KeyLevels(resistance=_LEVEL),
        activation_required=(), risk_flags=(), engine_votes=(), style="SWING",
    )


def _dry_eval(tmp_path, candidate, state):
    """실 _dry_run_entry 통합: stub watcher(IMMEDIATE·BREAKOUT·trigger_ref=100)·stub state_fn(state 고정)."""
    http = httpx.Client(transport=_transport())
    with http:
        live = build_live_runtime(
            _paper_settings(tmp_path), now_iso=_NOW_ISO, nonce="ab12", http=http,
        )
        obs = build_observe_runtime(live, conviction_params=_GRADE_A)
        obs = dataclasses.replace(obs, activation=_StubActivation(), watcher=_StubWatcher())
        return _dry_run_entry(
            obs, candidate, _weak_snap(), True,
            now=datetime(2026, 5, 29, 6, 0, tzinfo=UTC),
            scenario_state_fn=lambda _s, _pb: state,
        )


class TestBreakoutFamilyAlignment:
    """SA-1: 강등-집합을 사다리 라우팅-집합(candidate_is_breakout)과 정렬 — 비정렬 클래스는 강등 제외."""

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_non_family_pure_keeps_immediate(self, state):
        """순수 fn: is_breakout_family=False → SWINGxBREAKOUT·매핑·weak 여도 강등 제외(IMMEDIATE 유지)."""
        src = _watch(TriggerIntent.IMMEDIATE)
        assert demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING", is_breakout_family=False) is src

    @pytest.mark.parametrize("state", _PRE_CONFIRM_STATES)
    def test_family_pure_still_demotes(self, state):
        """순수 fn: is_breakout_family=True → 정렬 돌파는 종전대로 QUEUE 강등."""
        src = _watch(TriggerIntent.IMMEDIATE)
        out = demote_immediate_for_retest(
            src, state, strength_ok=False, style="SWING", is_breakout_family=True)
        assert out.intent is TriggerIntent.QUEUE

    def test_event_driven_divergent_keeps_immediate_no_ladder(self, tmp_path):
        """통합: EVENT_DRIVEN divergent — 강등 제외·IMMEDIATE 유지·사다리 미발화(발화 순손실 차단)."""
        row = _dry_eval(tmp_path, _event_candidate(), ScenarioState.RETEST_ARMED)
        assert row.trigger_intent == "immediate"
        assert row.intent_demoted_by is None
        assert row.breakout_retest_queue is False

    def test_breakout_family_demotes_and_fires_ladder(self, tmp_path):
        """통합: 정렬 돌파(SWING_BREAKOUT) — 강등 QUEUE + breakout_retest_queue 실발화(보상 사다리 성립)."""
        row = _dry_eval(tmp_path, _real_candidate(), ScenarioState.RETEST_ARMED)
        assert row.trigger_intent == "queue"
        assert row.intent_demoted_by == "retest_pending"
        assert row.breakout_retest_queue is True


# ── SA-2: state_for 틱-스코프 memoize(반복 조회 1회 read 상환 + write 후 무효화 freshness) ──────
def _seeded_reloader(tmp_path):
    store = ScenarioQueueStore(tmp_path / "scenario_queue.json")
    store.enqueue(
        ScenarioRecord(
            symbol="000660", playbook=_REAL_PB, archetype=Archetype.BREAKOUT,
            entry1=_LEVEL, stop=90.0, candidate_view=_real_candidate(), style="SWING",
        ), data_quality="OK", now=_C_NOW,
    )
    reloader = ScenarioQueueReloader(
        Settings({"DATA_STATE_DIR": str(tmp_path)}, "test"), store=store,
    )
    return reloader, store


class TestStateForTickMemoize:
    """SA-2: state_for 가 틱당 1회 store.state_map read 로 상환하고, 큐 write 가 캐시를 무효화(freshness)."""

    def test_repeat_reads_amortize_to_single_store_read(self, tmp_path, monkeypatch):
        # 여러 (symbol, playbook)·반복 조회여도 store.state_map 은 1회만(후보·setup 반복 read 제거).
        reloader, store = _seeded_reloader(tmp_path)
        calls = {"n": 0}
        real = store.state_map

        def _counting():
            calls["n"] += 1
            return real()

        monkeypatch.setattr(store, "state_map", _counting)
        for _ in range(5):
            assert reloader.state_for("000660", _REAL_PB) is ScenarioState.WATCH
            assert reloader.state_for("999999", "SWING_BREAKOUT") is None  # 미매핑
        assert calls["n"] == 1

    def test_advance_invalidates_cache_reflects_fresh_state(self, tmp_path):
        # advance 후 스냅샷 계약: 첫 조회(WATCH) 캐시 후 advance(돌파)→RETEST_ARMED 가 다음 조회에 반영.
        reloader, store = _seeded_reloader(tmp_path)
        assert reloader.state_for("000660", _REAL_PB) is ScenarioState.WATCH  # 캐시 채움
        reloader.advance(
            lambda _s: 102.0, now=_C_NOW,
            retest_buffer_pct=0.5, retest_tol_pct=0.5,
            wait_ctx_fn=lambda _s: SimpleNamespace(day_low=101.9, mark=102.0),
        )
        assert store.active_records()[0].state is ScenarioState.RETEST_ARMED
        assert reloader.state_for("000660", _REAL_PB) is ScenarioState.RETEST_ARMED  # 무효화→재로드
