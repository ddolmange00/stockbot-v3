"""DK-8 외부 컨텍스트 counterfactual 스탬프 — **shadow(COUNTERFACTUAL) 진입 경로** 저널 배선.

order 경로(tests/unit/test_order_loop_external_context.py)와 같은 계약을 오늘 실제로 진입을 만드는
shadow 경로에서 검증한다. 두 경로는 같은 14키 SSOT(:mod:`trade.infra.runtime.external_context_stamp`)를
쓰므로 스탬프 모양이 갈라질 수 없다.

  ⓐ 스탬프 실림 — durable 번들이 있으면 shadow 진입 3경로(즉시 진입·PULLBACK ARM→체결·사다리 계획)가
    전부 ENTRY_SNAPSHOT ``feature_snapshot["entry_meta"]["external_context"]`` 를 남긴다.
  ⓑ **행동 불변(절대 계약)** — 번들 유무·counterfactual True/False 전 조합에서 반사실 진입 성립 여부·
    수량·진입가·스톱·1R 이 동일하다(뮤테이션 대조).
  ⓒ fail-soft — 스탬프 생산자가 터지거나 문서가 파손돼도 진입은 그대로 성립하고 스탬프만 없다.
  ⓓ 미주입(기존 book) = 완전 inert — ``entry_meta`` 키 자체가 생기지 않는다(구 레코드 동형).
"""
from __future__ import annotations

from datetime import datetime

from stockbot.analysis.decision_feature_bundle import build_decision_feature_bundle
from stockbot.analysis.external_context_features import (
    build_external_context_bundles,
    load_external_context_bundles,
)
from stockbot.app.runtime.external_context_stamp import (
    EXTERNAL_CONTEXT_CACHE,
    MARKET_KR,
    external_context_entry_stamp,
)
from stockbot.app.runtime.shadow_lifecycle import ShadowBook
from stockbot.entry.entry_decider import TriggerIntent
from stockbot.shared.contracts.candidate_schema import KeyLevels
from stockbot.shared.paths import external_context_bundles_path
from stockbot.shared.quant.risk_sizer import SizingParams
from stockbot.shared.utils.atomic_json import write_json

from .test_shadow_lifecycle import (
    _NOW,
    _RUN_ID,
    _cand,
    _events,
    _pos,
    _snap,
)

SYMBOL = "005930"
_CUTOFF = "2026-06-25T00:00:00+00:00"
# shadow 파티션의 실제 모드 문자열(observe main 이 runtime.mode.value 로 넘기는 값 — 발명 금지).
_MODE = "counterfactual"

_POLICY = {
    "schema": "external_context_policy.v1",
    "version": "test.v1",
    "authority": "SHADOW_DECISION",
    "groups": {"flow": {"weight": 1.0, "mandatory_for_entry": True}},
    "min_entry_coverage": 1.0,
    "llm_max_abs_delta": 10.0,
}


def _bundle(*, usable: bool):
    """usable=True → 증거 있는 USABLE 번들(counterfactual 적격). False → 증거 0(INSUFFICIENT)."""
    sources = {
        "flow": [{
            "evidence_id": "flow-1",
            "received_at_utc": "2026-06-24T06:30:00+00:00",
            "score": 0.4,
            "confidence": 1.0,
        }]
    } if usable else {"flow": []}
    return build_decision_feature_bundle(
        symbol=SYMBOL, market="KR", pit_cutoff=_CUTOFF, sources=sources, policy=_POLICY,
    )


def _write_bundles(state_root, *, usable: bool):
    """실제 생산자로 문서 봉투를 만들고 심볼 번들만 교체(봉투 스키마 드리프트 방지)."""
    doc = build_external_context_bundles(
        {}, [SYMBOL], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    bundle = _bundle(usable=usable)
    doc["symbols"][SYMBOL]["bundle"] = bundle.to_dict()
    path = external_context_bundles_path(state_root)
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)
    assert load_external_context_bundles(state_root) is not None
    return bundle


def _stamp_fn(state_root):
    """observe main 의 배선과 같은 형태 — 같은 공유 헬퍼·같은 mode/market 축."""
    def _stamp(symbol: str) -> dict[str, object] | None:
        return external_context_entry_stamp(
            state_root, mode=_MODE, symbol=symbol, market=MARKET_KR,
        )

    return _stamp


def _book(tmp_path, *, bundles: str | None, case: str, **kwargs) -> ShadowBook:
    """``bundles`` = None(문서 없음) | "usable" | "unusable" | "corrupt"."""
    EXTERNAL_CONTEXT_CACHE.clear()  # 케이스마다 파일이 다르다(모듈 캐시 격리)
    root = tmp_path / case
    state_root = root / "state"
    log_dir = root / "counterfactual"
    log_dir.mkdir(parents=True, exist_ok=True)
    if bundles in ("usable", "unusable"):
        _write_bundles(state_root, usable=(bundles == "usable"))
    elif bundles == "corrupt":
        state_root.mkdir(parents=True, exist_ok=True)
        external_context_bundles_path(state_root).write_text("{not json at all", encoding="utf-8")
    return ShadowBook(
        log_dir, run_id=_RUN_ID, external_context_stamp=_stamp_fn(state_root), **kwargs
    ), log_dir


def _entry_meta(log_dir) -> dict:
    snapshots = [e for e in _events(log_dir) if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert len(snapshots) == 1, f"ENTRY_SNAPSHOT 1건이 아님: {len(snapshots)}"
    return snapshots[0]["payload"]["feature_snapshot"].get("entry_meta") or {}


def _ladder_candidate():
    """사다리(loose tranche) 조립이 가능한 후보 — test_shadow_lifecycle 의 loose 케이스와 같은 좌표."""
    from dataclasses import replace

    return replace(
        _cand(),
        key_levels=KeyLevels(
            orb_high=73_000.0, support=71_800.0, prior_low=71_200.0, resistance=80_000.0,
        ),
    )


# --------------------------- ⓐ 스탬프 영속(진입 3경로) ---------------------------


def test_immediate_shadow_entry_journals_the_counterfactual_stamp(tmp_path):
    """즉시 진입(consider_entry) → ENTRY_SNAPSHOT feature_snapshot 까지 14키 스탬프 관통."""
    book, log_dir = _book(tmp_path, bundles="usable", case="immediate")
    bundle = _bundle(usable=True)

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    stamp = _entry_meta(log_dir)["external_context"]
    assert stamp["bundle_id"] == bundle.bundle_id
    assert stamp["policy_version"] == "test.v1"
    assert stamp["authority"] == "SHADOW_DECISION"
    assert stamp["mode"] == _MODE
    assert stamp["pit_cutoff_utc"] == bundle.pit_cutoff_utc
    assert stamp["quality_status"] == bundle.quality_status
    assert stamp["aggregate_score"] == bundle.aggregate_score
    assert stamp["counterfactual_allowed"] is True   # SHADOW 권한 = 반사실 적격
    assert stamp["applied_to_entry"] is False        # 진입에는 적용되지 않는다(현행 권한)
    assert stamp["allowed"] is True
    assert stamp["size_multiplier"] == 1.0
    assert "EXTERNAL_CONTEXT_NOT_APPLIED" in stamp["reason_codes"]


def test_pullback_arm_freezes_the_stamp_into_the_later_fill_snapshot(tmp_path):
    """PULLBACK_LIMIT: ARM(결정) tick 에 동결된 스탬프가 나중 체결의 ENTRY_SNAPSHOT 으로 나온다."""
    book, log_dir = _book(tmp_path, bundles="usable", case="pullback")
    candidate = _cand(allowed_playbooks=("SWING_PULLBACK_BUY",))

    book.consider_entry(
        candidate, _snap(price=73000.0), would_trigger=True, now=_NOW,
        intent=TriggerIntent.PULLBACK_LIMIT, limit_price=72000.0,
    )
    # ARM 시점 prov 에 이미 동결(D7 왕복 대상) — 체결 전에도 관측 가능.
    pending = next(iter(book.pending_limits.values()))
    assert pending.provenance["entry_meta"]["external_context"]["mode"] == _MODE

    book.consider_pending(SYMBOL, _snap(price=72000.0), now=_NOW)  # 앵커 풀백 체결
    assert _entry_meta(log_dir)["external_context"]["counterfactual_allowed"] is True


def test_ladder_plan_entry_keeps_both_loose_meta_and_the_stamp(tmp_path):
    """사다리(loose) 경로: caller 의 entry_meta(loose_entry)와 스탬프가 **둘 다** 남는다(덮어쓰기 금지)."""
    book, log_dir = _book(
        tmp_path, bundles="usable", case="ladder", sizing_params=SizingParams(),
    )
    loose_meta = {"loose_entry": {"loose": True, "tranche_fraction": 1.0 / 3.0,
                                  "reason": "loose_immediate"}}

    assert book.consider_loose_plan_entry(
        _ladder_candidate(), _snap(price=72_600.0), now=_NOW, tranche_fraction=1.0 / 3.0,
        atr=1_000.0, setup_playbook="SWING_BREAKOUT", entry_meta=loose_meta,
    )

    meta = _entry_meta(log_dir)
    assert meta["loose_entry"] == loose_meta["loose_entry"]
    assert meta["external_context"]["counterfactual_allowed"] is True


def test_unusable_bundle_records_counterfactual_false(tmp_path):
    """증거 0(INSUFFICIENT_COVERAGE) 번들도 스탬프는 남고 counterfactual 은 False 로 정직하게 기록."""
    book, log_dir = _book(tmp_path, bundles="unusable", case="unusable")

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    stamp = _entry_meta(log_dir)["external_context"]
    assert stamp["counterfactual_allowed"] is False
    assert stamp["quality_status"] == "INSUFFICIENT_COVERAGE"
    assert stamp["aggregate_score"] is None
    assert "INSUFFICIENT_COVERAGE" in stamp["reason_codes"]


def test_absent_bundle_leaves_no_stamp_instead_of_faking_one(tmp_path):
    """번들 문서 부재 = honest 결측 — 빈 dict·중립값을 만들어 채우지 않는다."""
    book, log_dir = _book(tmp_path, bundles=None, case="absent")

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    assert "external_context" not in _entry_meta(log_dir)


# --------------------------- ⓑ 행동 불변(뮤테이션) ---------------------------


def _behaviour(tmp_path, case: str, *, bundles: str | None) -> tuple:
    book, log_dir = _book(tmp_path, bundles=bundles, case=case)
    opened = book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    pos = _pos(book, SYMBOL).position
    return (
        opened, pos.qty_initial, pos.qty_open, pos.entry_price, pos.initial_stop,
        pos.per_share_risk, pos.current_stop, pos.strategy_id, _entry_meta(log_dir),
    )


def test_shadow_entry_behaviour_is_identical_across_all_bundle_states(tmp_path):
    """절대 계약: 번들 유무·counterfactual True/False 어느 조합에서도 반사실 진입이 같다.

    스탬프는 관측 sink 로만 흐르므로 이 등식이 깨지면 = 외부 컨텍스트가 진입 경계를 넘은 것이다.
    """
    absent = _behaviour(tmp_path, "b_absent", bundles=None)
    usable = _behaviour(tmp_path, "b_usable", bundles="usable")
    unusable = _behaviour(tmp_path, "b_unusable", bundles="unusable")
    corrupt = _behaviour(tmp_path, "b_corrupt", bundles="corrupt")

    assert usable[:-1] == absent[:-1]
    assert unusable[:-1] == absent[:-1]
    assert corrupt[:-1] == absent[:-1]
    # 뮤테이션이 유효했는지(서로 다른 counterfactual 판정이 실제로 실렸는지) 확인.
    assert usable[-1]["external_context"]["counterfactual_allowed"] is True
    assert unusable[-1]["external_context"]["counterfactual_allowed"] is False
    assert "external_context" not in absent[-1] and "external_context" not in corrupt[-1]


# --------------------------- ⓒ fail-soft / ⓓ inert ---------------------------


def test_corrupt_bundle_file_never_blocks_the_shadow_entry(tmp_path):
    """파손 문서: 진입은 정상 성립하고 스탬프만 없다(예외가 진입 경로로 새지 않는다)."""
    book, log_dir = _book(tmp_path, bundles="corrupt", case="corrupt")

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert "external_context" not in _entry_meta(log_dir)


def test_exploding_stamp_producer_never_blocks_the_shadow_entry(tmp_path):
    """스탬프 생산자가 예외를 던져도 반사실 진입은 무영향(book 측 fail-soft 가드 직접 가격)."""
    def _boom(_symbol: str) -> dict[str, object] | None:
        raise RuntimeError("stamp exploded")

    log_dir = tmp_path / "boom"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id=_RUN_ID, external_context_stamp=_boom)

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)
    assert "external_context" not in _entry_meta(log_dir)


def test_book_without_a_stamp_producer_is_completely_inert(tmp_path):
    """미주입(기존 book·테스트 전량) = entry_meta 키 자체 없음(구 레코드 동형)."""
    log_dir = tmp_path / "inert"
    log_dir.mkdir()
    book = ShadowBook(log_dir, run_id=_RUN_ID)

    assert book.consider_entry(_cand(), _snap(price=72000.0), would_trigger=True, now=_NOW)

    snapshots = [e for e in _events(log_dir) if e["event_type"] == "ENTRY_SNAPSHOT"]
    assert "entry_meta" not in snapshots[0]["payload"]["feature_snapshot"]
