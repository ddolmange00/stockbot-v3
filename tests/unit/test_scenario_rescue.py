"""W7-1b: 장중 stop 재산출 rescue — 순수 함수 + orchestration + coord_source provenance + 배선.

계약:
- fixable gap(no_stop_level·stale_breakout·no_support_zone)만 rescue · deny 사유(rr_below_floor·
  evidence_conflict)는 절대 rescue 안 됨.
- 재산출 stop == build_trade_plan 직접 호출 stop(SSOT parity·이원화 0).
- coord_source 왕복·구 레코드 기본 scan·enqueue 멱등 갱신(scan→intraday_rescue 승격).
- fail-soft(feed 예외 → 틱 생존).
"""
from __future__ import annotations

from dataclasses import replace
from datetime import UTC, datetime, timedelta
from pathlib import Path

import pytest

from stockbot.app.runtime.observe_loop import ScenarioQueueReloader
from stockbot.scenario.scenario_intake import (
    candidate_to_scenario,
    rescue_scenarioless_candidates,
)
from stockbot.scenario.scenario_queue import (
    ScenarioQueueStore,
    ScenarioRecord,
    ScenarioRecordError,
)
from stockbot.scenario.scenario_rescue import rescue_scenarioless_candidate
from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)
from stockbot.shared.paths import candidates_dir
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.env_loader import Settings

_NOW = datetime(2026, 7, 17, 4, 0, 0, tzinfo=UTC)

# S03s_pullback_swing: 진입 앵커=paired.support(=100)·stop_source=support_zone_lo
# → flat support/zone 부재면 no_stop_level. STR-3(2026-09-15): 그 gap 을 fresh
# ``intraday_swing_low`` 로 되살리던 레버(S-U2 override)는 **단타 전용**이었고 단타 폐기와 함께
# 삭제됐다 — 스윙 셋업은 선언 구조가 없으면 좌표를 날조하지 않는다(honest-skip 유지). 그래서
# 아래 no_stop_level 픽스처는 paired 에 선언 존을 갖추고, rescue 는 fresh **가격**으로 성립한다.
_PULLBACK_PB = "SWING_PULLBACK_BUY"
# S04_swing_breakout: 진입 앵커=resistance(=100)·breakout → 눌린 price=유효/달아난 price=stale_breakout.
_BREAKOUT_PB = "SWING_BREAKOUT"


def _no_stop_cand(symbol="A", *, invalidation=(), gap_reason="no_support_zone"):
    """scenario-less 후보: paired 선언 존으로 entry/stop 이 나오나 스캔 시점엔 좌표 미산출."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(_PULLBACK_PB,),
        key_levels=KeyLevels(),  # flat: 레벨 부재
        playbook_levels={_PULLBACK_PB: KeyLevels(   # paired: entry 앵커 + 선언 구조 스톱
            support=100.0, support_zone_hi=100.0, support_zone_lo=96.0, support_zone_count=2,
        )},
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=100.0, scenario_stop=None, scenario_target=None,
        scenario_gap_reason=gap_reason,
        scan_strategy="SCREENER_X", entry_strategy="PULLBACK_WAIT",
        invalidation=tuple(invalidation),
    )


def _stale_breakout_cand(symbol="B"):
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(_BREAKOUT_PB,),
        key_levels=KeyLevels(resistance=100.0, support=90.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=None, scenario_stop=None, scenario_target=None,
        scenario_gap_reason="stale_breakout",
        scan_strategy="SCREENER_Y", entry_strategy="BREAKOUT_WAIT",
    )


def _plain_cand(symbol="P"):
    """좌표 완비 후보(scan 시나리오) — coord_source/멱등 테스트용."""
    return CandidateItem(
        symbol=symbol, rank=1, context_score=80.0, intraday_potential_score=70.0,
        swing_context_score=80.0, candidate_types=("SWING_BREAKOUT",),
        engine_family_scores=EngineFamilyScores(),
        allowed_playbooks=(_PULLBACK_PB,),
        key_levels=KeyLevels(support=100.0),
        activation_required=(), risk_flags=(), engine_votes=(),
        style="SWING", atr_at_scan=5.0,
        scenario_entry=100.0, scenario_stop=90.0, scenario_target=130.0,
        scan_strategy="SCREENER_X", entry_strategy="PULLBACK_WAIT",
    )


# ── ① fixable gap + fresh price → 좌표 재산출·entry 불변·record 생성 ──────────────
def test_scenarioless_candidate_rescued_with_fresh_price():
    cand = _no_stop_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    assert fixed is not None
    assert fixed.scenario_stop is not None and fixed.scenario_stop > 0.0
    assert fixed.scenario_entry == 100.0  # entry 불변(재산출 전후 동일 앵커)
    assert fixed.scenario_stop < fixed.scenario_entry
    # 재산출 후 시나리오 큐 record 가 실제로 생성된다(honest-skip 해소).
    rec = candidate_to_scenario(fixed)
    assert rec is not None and rec.symbol == "A"


# ── ② fresh 가격 부재 → None(fresh 관측 없이 되살리지 않는다) ─────────────────────
def test_rescue_without_fresh_price_returns_none():
    cand = _no_stop_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=None,
    ) is None


# ── ③ stale_breakout: 눌린 price → 유효 / 여전히 달아난 price → None ─────────────────
def test_stale_breakout_pulled_back_price_rescued():
    cand = _stale_breakout_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=None, last_confirmed_price=101.0,  # 진입 레벨 근처로 눌림
    )
    assert fixed is not None
    assert fixed.scenario_entry == 100.0
    assert fixed.scenario_stop is not None and 0.0 < fixed.scenario_stop < 100.0


def test_stale_breakout_still_stale_returns_none():
    cand = _stale_breakout_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=None, last_confirmed_price=130.0,  # 여전히 한참 위 = stale
    ) is None


# ── ③b price 부재 = None(stale 판정 skip fail-open loophole 차단) ────────────────────
def test_missing_confirmed_price_returns_none():
    cand = _stale_breakout_cand()
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=None,
    ) is None


# ── ④ deny 사유(rr_below_floor·evidence_conflict)는 절대 rescue 안 됨 ─────────────────
@pytest.mark.parametrize("gap", ["rr_below_floor", "evidence_conflict", "no_primary_playbook"])
def test_deny_reasons_not_rescued(gap):
    cand = _no_stop_cand(gap_reason=gap)
    assert rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    ) is None


# ── ⑦ SSOT parity: 재산출 stop == build_trade_plan 직접 호출 stop(이원화 0) ──────────
def test_rescue_stop_equals_build_trade_plan_direct():
    from stockbot.scenario.trade_plan import build_trade_plan

    cand = _no_stop_cand()
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    plan = build_trade_plan(
        _PULLBACK_PB,
        replace(cand.key_levels, intraday_swing_low=94.0),
        cand.playbook_levels.get(_PULLBACK_PB),
        cand.atr_at_scan,
        price=101.0,
        scan_strategy=cand.scan_strategy,
        preserve_entry_anchor=True,
    )
    assert fixed is not None and plan.plan_stop is not None
    assert fixed.scenario_stop == plan.plan_stop
    assert fixed.scenario_entry == plan.entry_anchor


# ── ⑧ invalidation 승계 보존 ──────────────────────────────────────────────────────
def test_invalidation_preserved():
    cand = _no_stop_cand(invalidation=("support_break_intraday",))
    fixed = rescue_scenarioless_candidate(
        cand, intraday_swing_low=94.0, last_confirmed_price=101.0,
    )
    assert fixed is not None
    assert fixed.invalidation == ("support_break_intraday",)


# ── ⑤ enqueue 멱등: scan → intraday_rescue 좌표 refresh·중복 레코드 0 ────────────────
def test_enqueue_idempotent_scan_upgraded_to_rescue(tmp_path):
    store = ScenarioQueueStore(path=tmp_path / "q.json")
    scan_rec = candidate_to_scenario(_plain_cand("A"))
    e0 = store.enqueue(scan_rec, data_quality="OK", now=_NOW)
    assert e0.coord_source == "scan"
    # 재산출 좌표(entry1 refresh) — incoming(rescue) 라벨 채택(W7 ⓐ: 좌표 출처와 라벨 일치).
    rescue_rec = replace(scan_rec, coord_source="intraday_rescue", entry1=101.0)
    e1 = store.enqueue(rescue_rec, data_quality="OK", now=_NOW)
    assert e1.scenario_id == e0.scenario_id     # 동일 레코드(멱등)
    assert e1.entry1 == 101.0                   # 좌표 refresh
    assert e1.coord_source == "intraday_rescue"  # incoming 라벨(rescue) 채택
    assert len(store.active_records()) == 1     # 중복 적재 0


def test_enqueue_scan_over_rescue_takes_incoming_label(tmp_path):
    """W7 ⓐ(라벨 정합): 이미 intraday_rescue 인 레코드에 scan re-enqueue → 좌표가 scan-fresh 이므로
    coord_source 도 incoming(scan) 채택(구 승격-only 규칙은 좌표 scan·라벨 rescue = contract-lie·폐기).
    rescue 후보는 파일 좌표가 무효라 re-intake 재적재 자체가 불가 → scan 갱신 = 유효한 새 좌표 = scan 정직."""
    store = ScenarioQueueStore(path=tmp_path / "q.json")
    base = candidate_to_scenario(_plain_cand("A"))
    store.enqueue(replace(base, coord_source="intraday_rescue"), data_quality="OK", now=_NOW)
    e1 = store.enqueue(replace(base, coord_source="scan"), data_quality="OK", now=_NOW)
    assert e1.coord_source == "scan"


# ── ⑥ coord_source 왕복 + 구 레코드 기본 scan ──────────────────────────────────────
def test_coord_source_roundtrip_and_legacy_default():
    base = candidate_to_scenario(_plain_cand("A"))
    rec = replace(base, coord_source="intraday_rescue")
    assert ScenarioRecord.from_dict(rec.to_dict()).coord_source == "intraday_rescue"
    # 구 레코드(coord_source 키 부재) → "scan" 폴백.
    d = rec.to_dict()
    del d["coord_source"]
    assert ScenarioRecord.from_dict(d).coord_source == "scan"


def test_coord_source_invalid_domain_rejected():
    base = candidate_to_scenario(_plain_cand("A"))
    with pytest.raises(ScenarioRecordError):
        replace(base, coord_source="bogus")


# ── orchestration: 파일 → fixable 선별 → 재산출 → enqueue(coord_source 스탬프) ────────
def _file_dict(items, *, status="OK", trading_date="2026-07-17", expires_at=None):
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION, trading_date=trading_date, market="KR",
        scan_mode="CLOSE", created_at_utc="2026-07-17T00:00:00+00:00",
        expires_at=expires_at or "2026-07-17T08:00:00+00:00",
        data_quality=DataQuality(status=status, provider="fake"),
        candidates=tuple(items), scan_profile="close_daily",
    )
    return cf.to_dict()


def _write_candidate_file(tmp_path: Path, items, *, name="KR_CLOSE_2026-07-17.json", **kw):
    cdir = candidates_dir(tmp_path)
    cdir.mkdir(parents=True, exist_ok=True)
    write_json(cdir / name, _file_dict(items, **kw))


def test_orchestration_rescues_and_stamps_coord_source(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    summary = rescue_scenarioless_candidates(
        store,
        swing_low_fn=lambda s: 94.0,
        confirmed_price_fn=lambda s: 101.0,
        now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
    )
    assert summary["attempted"] == 1
    assert summary["rescued"] == 1
    assert summary["enqueued_new"] == 1
    recs = store.active_records()
    assert len(recs) == 1
    assert recs[0].symbol == "A"
    assert recs[0].coord_source == "intraday_rescue"


def test_orchestration_skips_already_queued_and_deny_reasons(tmp_path):
    _write_candidate_file(
        tmp_path,
        [_no_stop_cand("A"), _no_stop_cand("D", gap_reason="rr_below_floor"), _plain_cand("Q")],
    )
    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    # Q 를 미리 큐에 적재(활성) → rescue eligible 에서 제외돼야.
    store.enqueue(candidate_to_scenario(_plain_cand("Q")), data_quality="OK", now=_NOW)
    summary = rescue_scenarioless_candidates(
        store,
        swing_low_fn=lambda s: 94.0,
        confirmed_price_fn=lambda s: 101.0,
        now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
    )
    # D(rr_below_floor=deny), Q(plain=fixable 아님·이미 활성) 둘 다 eligible 아님 → A 만.
    assert summary["attempted"] == 1
    assert summary["rescued"] == 1
    assert {r.symbol for r in store.active_records()} == {"Q", "A"}


def test_orchestration_no_file_is_noop(tmp_path):
    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    summary = rescue_scenarioless_candidates(
        store, swing_low_fn=lambda s: 94.0, confirmed_price_fn=lambda s: 101.0,
        now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
    )
    assert summary["attempted"] == 0 and summary["noop_reason"] == "no_candidate_file"
    assert store.active_records() == []


# ── ⑨ fail-soft: feed 예외가 rescue 패스를 죽이지 않는다 ─────────────────────────────
def test_orchestration_feed_exception_is_failsoft(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")

    def _boom(_s):
        raise RuntimeError("feed down")

    summary = rescue_scenarioless_candidates(  # 예외 전파 없음(per-symbol 삼킴)
        store, swing_low_fn=lambda s: 94.0, confirmed_price_fn=_boom,
        now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path,
    )
    # price 예외 → price=None → fresh 관측 부재로 재산출 불가 → rescue_failed(크래시 아님).
    assert summary["skipped_by_reason"].get("rescue_failed") == 1
    assert store.active_records() == []


def test_orchestration_top_n_caps_feed_fetch(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand(f"S{i}") for i in range(5)])
    store = ScenarioQueueStore(path=tmp_path / "state" / "q.json")
    fetched: list[str] = []

    def _swing(sym):
        fetched.append(sym)
        return 94.0

    summary = rescue_scenarioless_candidates(
        store, swing_low_fn=_swing, confirmed_price_fn=lambda s: 101.0,
        now=_NOW, trading_date="2026-07-17", observe_dir=tmp_path, top_n=2,
    )
    assert summary["attempted"] == 2
    assert len(fetched) == 2  # TOP_N cap = feed 조회 예산 제한


# ── 배선: ScenarioQueueReloader.rescue_scenarioless(cadence·enabled·fail-soft) ──────
def _reloader(tmp_path: Path, *, env=None) -> tuple[ScenarioQueueReloader, ScenarioQueueStore]:
    store = ScenarioQueueStore(tmp_path / "state" / "q.json")
    values = {"DATA_STATE_DIR": str(tmp_path / "state"), "DATA_OBSERVE_DIR": str(tmp_path)}
    values.update(env or {})
    settings = Settings(values, source="test")
    return ScenarioQueueReloader(settings, store=store), store


def test_reloader_rescue_enqueues_on_first_call(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    reloader, store = _reloader(tmp_path)
    reloader.rescue_scenarioless(
        lambda s: 94.0, lambda s: 101.0, now=_NOW, trading_date="2026-07-17",
    )
    [record] = store.active_records()
    assert record.symbol == "A"
    assert record.plan_qty_leg1 is not None and record.plan_risk_krw is not None
    assert reloader._last_rescue_at == _NOW


def test_reloader_rescue_skips_when_plan_budget_cannot_buy_one_share(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    reloader, store = _reloader(
        tmp_path,
        env={"SHADOW_RISK_BUDGET_KRW": "1", "SIZING_RISK_PER_TRADE_PCT": "0.5"},
    )
    reloader.rescue_scenarioless(
        lambda s: 94.0, lambda s: 101.0, now=_NOW, trading_date="2026-07-17",
    )
    assert store.active_records() == []


def test_reloader_rescue_cadence_gated(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    reloader, _store = _reloader(tmp_path, env={"RESCUE_INTERVAL_SEC": "180"})
    reloader.rescue_scenarioless(lambda s: 94.0, lambda s: 101.0, now=_NOW, trading_date="2026-07-17")
    # interval 미도달(+60s) → skip(앵커 불변).
    reloader.rescue_scenarioless(
        lambda s: 94.0, lambda s: 101.0, now=_NOW + timedelta(seconds=60), trading_date="2026-07-17",
    )
    assert reloader._last_rescue_at == _NOW
    # interval 도달(+200s) → 실행(앵커 갱신).
    later = _NOW + timedelta(seconds=200)
    reloader.rescue_scenarioless(lambda s: 94.0, lambda s: 101.0, now=later, trading_date="2026-07-17")
    assert reloader._last_rescue_at == later


def test_reloader_rescue_disabled_is_noop(tmp_path):
    _write_candidate_file(tmp_path, [_no_stop_cand("A")])
    reloader, store = _reloader(tmp_path, env={"RESCUE_ENABLED": "false"})
    reloader.rescue_scenarioless(lambda s: 94.0, lambda s: 101.0, now=_NOW, trading_date="2026-07-17")
    assert store.active_records() == []
    assert reloader._last_rescue_at is None


def test_reloader_rescue_feed_exception_failsoft(tmp_path):
    # gap=no_stop_level 은 fresh intraday_swing_low 가 유일한 복구 근거다 — 그 feed 가 죽으면
    # 재산출은 실패해야 한다(가비지 좌표 날조 금지). no_support_zone 은 선언 존만으로도 복구되므로
    # 이 fail-soft 축을 못 잡는다.
    _write_candidate_file(tmp_path, [_no_stop_cand("A", gap_reason="no_stop_level")])
    reloader, store = _reloader(tmp_path)

    def _boom(_s):
        raise RuntimeError("feed down")

    # 예외 전파 없음(틱 생존) — swing 예외 → per-symbol 삼킴 → rescue_failed.
    reloader.rescue_scenarioless(_boom, lambda s: 101.0, now=_NOW, trading_date="2026-07-17")
    assert store.active_records() == []


def test_entry_unreachable_never_rescued():
    """SH-3.1a: 도달성 게이트가 폐기한 좌표를 rescue 가 재날조하면 게이트 무효화 — allowlist 밖 고정."""
    from stockbot.scenario.scenario_rescue import RESCUE_FIXABLE_GAP_REASONS

    assert "entry_unreachable" not in RESCUE_FIXABLE_GAP_REASONS
