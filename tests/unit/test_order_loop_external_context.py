"""DK-8 external-context bundles: the policy ceiling clamps document authority before the verdict."""
from __future__ import annotations

from datetime import datetime

from stockbot.analysis.decision_feature_bundle import build_decision_feature_bundle
from stockbot.analysis.external_context_features import (
    build_external_context_bundles,
    load_external_context_bundles,
)
from stockbot.shared.paths import external_context_bundles_path
from stockbot.shared.utils.atomic_json import write_json

TARGET = "000660"
_CUTOFF = "2026-05-29T00:00:00+00:00"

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
            "received_at_utc": "2026-05-28T06:30:00+00:00",
            "score": 0.4,
            "confidence": 1.0,
        }]
    } if usable else {"flow": []}
    return build_decision_feature_bundle(
        symbol=TARGET, market="KR", pit_cutoff=_CUTOFF, sources=sources, policy=_POLICY,
    )


def _write_bundles(root, *, usable: bool):
    """실제 생산자로 문서 봉투를 만들고 심볼 번들만 교체(봉투 스키마 드리프트 방지)."""
    doc = build_external_context_bundles(
        {}, [TARGET], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    bundle = _bundle(usable=usable)
    doc["symbols"][TARGET]["bundle"] = bundle.to_dict()
    path = external_context_bundles_path(root / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)
    # 판독 계약 자기점검: 생산자 문서가 공개 판독기를 통과해야 스탬프가 성립한다.
    assert load_external_context_bundles(root / "state") is not None
    return bundle


# --------------------------- 판독 캐시 ---------------------------


def test_document_authority_above_policy_ceiling_is_clamped_before_the_verdict(tmp_path):
    """S2-2(safety-auditor 2026-08-23): 런타임 권위의 SSOT 는 커밋된 config 다.

    data 문서의 bundle.authority 를 LIVE_DECISION 으로 조작해도 스탬프는 config 상한
    (배포 정책 = SHADOW_DECISION)으로 강등해 판정한다 — mode=live 에서도 applied=False.
    이 케이스가 없으면 "config 락 테스트"는 문서 편집 경로를 못 지킨다.
    """
    from stockbot.app.runtime import external_context_stamp as ecs

    root = tmp_path / "clamp"
    root.mkdir()
    live_policy = {**_POLICY, "authority": "LIVE_DECISION"}
    doc = build_external_context_bundles(
        {}, [TARGET], now=datetime.fromisoformat(_CUTOFF), policy=_POLICY,
    )
    elevated = build_decision_feature_bundle(
        symbol=TARGET, market="KR", pit_cutoff=_CUTOFF,
        sources={"flow": [{
            "evidence_id": "flow-1", "received_at_utc": "2026-05-28T06:30:00+00:00",
            "score": 0.4, "confidence": 1.0,
        }]},
        policy=live_policy,
    )
    assert elevated.authority.value == "LIVE_DECISION"
    doc["symbols"][TARGET]["bundle"] = elevated.to_dict()
    path = external_context_bundles_path(root / "state")
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, doc)

    ecs.EXTERNAL_CONTEXT_CACHE.clear()
    ecs._POLICY_CEILING_CACHE.clear()  # 실 config(배포 파일)에서 상한을 다시 읽게 한다
    try:
        stamp = ecs.external_context_entry_stamp(
            root / "state", mode="live", symbol=TARGET, market=ecs.MARKET_KR,
        )
        assert stamp is not None
        # 배포 config 의 상한이 곧 강등 결과다 — 상한 자체가 SHADOW 임은 정책 락 테스트가 지킨다.
        assert stamp["authority"] == "SHADOW_DECISION"
        assert stamp["authority_clamped"] is True
        assert stamp["applied_to_entry"] is False
        assert stamp["size_multiplier"] == 1.0
        assert "AUTHORITY_EXCEEDS_POLICY_CLAMPED" in stamp["reason_codes"]
    finally:
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        ecs._POLICY_CEILING_CACHE.clear()


def test_runtime_policy_ceiling_reads_the_deployed_config(tmp_path):
    """상한 로더가 배포 config 실파일을 직독하고, 정상 문서(상한 이하)는 강등 없이 통과한다."""
    from stockbot.app.runtime import external_context_stamp as ecs

    ecs._POLICY_CEILING_CACHE.clear()
    try:
        assert ecs.policy_authority_ceiling().value == "SHADOW_DECISION"
        root = tmp_path / "noclamp"
        root.mkdir()
        _write_bundles(root, usable=True)
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        stamp = ecs.external_context_entry_stamp(
            root / "state", mode="counterfactual", symbol=TARGET, market=ecs.MARKET_KR,
        )
        assert stamp is not None
        assert stamp["authority_clamped"] is False
        assert "AUTHORITY_EXCEEDS_POLICY_CLAMPED" not in stamp["reason_codes"]
    finally:
        ecs.EXTERNAL_CONTEXT_CACHE.clear()
        ecs._POLICY_CEILING_CACHE.clear()
