"""DK-8: 외부 컨텍스트 counterfactual 스탬프(관측 전용) — order/shadow 두 진입 경로의 단일 소스.

목적 = "이 신호를 적용했다면 진입이 달라졌을까"를 **진입 1건 단위**로 영속해, 신호 단위 스코어카드
(:func:`trade.application.external_context_features.record_scorecard_signals`)와 함께 승격 판정의 두
축을 만든다.

⛔ 행동 변화 0 (절대 계약): 현행 정책 authority = ``SHADOW_DECISION`` 이라
:func:`trade.entry.entry_decider.decide_external_context_entry` 는 이 경로에서 항상
``applied_to_entry=False``·``allowed=True``·``size_multiplier=1.0`` 을 낸다(entry_decider.py:99-115).
이 모듈은 그 판정을 **읽어 기록만** 한다 — 소비 지점은 관측 sink 뿐이고(order = ``EntryDecision.
entry_meta`` → ENTRY_SNAPSHOT·deny 원장 ``features`` / shadow = ``ShadowBook`` provenance →
ENTRY_SNAPSHOT ``feature_snapshot["entry_meta"]``), 액션·수량·가격·리스크 판정 어디에도 들어가지
않는다(잠금 = tests/unit/test_order_loop_external_context.py ·
tests/unit/test_shadow_external_context.py 의 뮤테이션 절).

이 모듈이 별도 파일인 이유(원칙 3 중복 금지): ``order_loop`` 이 ``observe_loop`` 를 import 하므로
(order_loop.py:156) shadow 경로가 order_loop 의 헬퍼를 재사용하면 순환 import 가 된다. 판독기·스탬프
계약을 여기 한 곳에 두고 두 루프가 각자의 런타임 표면(LiveRuntime / ShadowBook)에서 호출한다.
"""
from __future__ import annotations

import dataclasses
import math
from collections.abc import Callable, Mapping
from pathlib import Path

from trade.application.decision_feature_bundle import (
    DecisionFeatureBundle,
    FeatureAuthority,
    bundle_from_dict,
)
from trade.application.external_context_features import load_external_context_bundles
from trade.application.external_context_policy import load_external_context_policy
from trade.entry.entry_decider import decide_external_context_entry
from trade.shared.paths import external_context_bundles_path, external_context_policy_path
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

EXTERNAL_CONTEXT_BUNDLE_SCHEMA = "decision_feature_bundle.v1"
# 파일 경로 → (mtime, {심볼: 번들}). 틱당 stat 1회·문서 변경 시에만 재파싱(진입 평가마다 디스크 재읽기
# 금지) — interpretation_brief._load_brief_cached 와 같은 관례. 두 루프는 서로 다른 프로세스라 이
# 모듈 캐시를 공유해도 교차 오염이 없다(같은 프로세스 안에서는 같은 문서 = 같은 판독).
EXTERNAL_CONTEXT_CACHE: dict[str, tuple[float, dict[str, DecisionFeatureBundle]]] = {}


def ectx_float(value: object) -> float | None:
    """유한 실수만 통과(bool·문자열·NaN/Inf = None). 없는 값을 0 으로 강등하지 않는다."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    return float(value) if math.isfinite(value) else None


# 권한 서열(승격 방향). 런타임 권위의 SSOT 는 **커밋된 config**(락 테스트가 지킨다)이지
# 봇이 쓰는 data 문서가 아니다 — 문서의 authority 가 config 상한보다 높으면 조작/드리프트로
# 보고 상한으로 강등한다(safety-auditor S2-2, 2026-08-23). 권한 승격은 config 리뷰 경유만.
_AUTHORITY_RANK = {
    FeatureAuthority.OBSERVE_ONLY: 0,
    FeatureAuthority.SHADOW_DECISION: 1,
    FeatureAuthority.PAPER_DECISION: 2,
    FeatureAuthority.LIVE_DECISION: 3,
}
# [FeatureAuthority] — 프로세스당 1회 로드(정책 변경 반영 = 재기동). 테스트는 clear() 후 시드.
_POLICY_CEILING_CACHE: list[FeatureAuthority] = []


def policy_authority_ceiling() -> FeatureAuthority:
    """현행 config 정책의 authority 상한. 로드 실패 = ``SHADOW_DECISION`` 강등(fail-closed —
    어떤 mode 에서도 applied=False 인 최고 비적용 티어라 관측은 유지하되 적용은 불가)."""
    if not _POLICY_CEILING_CACHE:
        try:
            policy = load_external_context_policy(external_context_policy_path())
            _POLICY_CEILING_CACHE.append(FeatureAuthority(str(policy["authority"])))
        except Exception as exc:
            log.warning(
                "external_context_policy_ceiling_unreadable",
                extra={"error": repr(exc)[:200]},
            )
            _POLICY_CEILING_CACHE.append(FeatureAuthority.SHADOW_DECISION)
    return _POLICY_CEILING_CACHE[0]


def decision_bundle_or_none(raw: object) -> DecisionFeatureBundle | None:
    """durable 번들 dict → 타입 객체. 스키마 불일치·필드 결손 = ``None``(스탬프 생략).

    생산자(:mod:`trade.application.decision_feature_bundle`)의 ``to_dict`` 역함수다. 소비만 하므로
    이 판독기는 점수·권한을 **재계산하지 않는다** — 문서에 실린 값을 그대로 타입에 싣는다.
    """
    if not isinstance(raw, Mapping) or raw.get("schema") != EXTERNAL_CONTEXT_BUNDLE_SCHEMA:
        return None
    # 복원 로직은 판독 SSOT bundle_from_dict 한 곳(§3-J — 판단 계층 판독기와 이원화 금지).
    # 이 경로는 진입 tick 안이라 실패 계약만 다르다: 계약 위반 = None(스탬프 생략,
    # 빈 값을 만들어 채우지 않는다) — 진입 흐름은 무영향.
    try:
        return bundle_from_dict(raw)
    except (KeyError, TypeError, ValueError):
        return None


def external_context_bundles(
    state_root: str | Path,
    *,
    load: Callable[[str | Path], dict | None] = load_external_context_bundles,
) -> dict[str, DecisionFeatureBundle]:
    """durable 번들 문서 → ``{심볼: 번들}``(mtime 캐시). 부재/파손 = ``{}``(스탬프 없음).

    판독은 생산자 모듈의 공개 계약(:func:`load_external_context_bundles` — 문서 schema 검증 포함)을
    그대로 쓴다(판독 이원화 0). 데스크 워커가 새 문서를 쓰면 다음 stat 에서 캐시가 갱신된다.
    ``load`` 는 호출부가 자기 모듈의 이름을 넘길 수 있게 열어둔 주입점이다(기본 = 생산자 공개 함수).
    """
    path = external_context_bundles_path(state_root)
    key = str(path)
    try:
        mtime = path.stat().st_mtime
    except OSError:
        return {}  # 파일 부재 = 이 루프가 만들 수 없는 사실 → honest 결측(스탬프 자체를 남기지 않음)
    hit = EXTERNAL_CONTEXT_CACHE.get(key)
    if hit is not None and hit[0] == mtime:
        return hit[1]
    try:
        doc = load(state_root)
    except (OSError, ValueError, TypeError) as exc:  # 파손 JSON 등 — 진입은 그대로 진행
        doc = None
        log.warning(
            "external_context_bundles_unreadable",
            extra={"path": key, "error": repr(exc)[:200]},
        )
    symbols = (doc or {}).get("symbols")
    bundles: dict[str, DecisionFeatureBundle] = {}
    unusable = 0
    for symbol, entry in (symbols.items() if isinstance(symbols, Mapping) else ()):
        bundle = decision_bundle_or_none(
            entry.get("bundle") if isinstance(entry, Mapping) else None
        )
        if bundle is None:
            unusable += 1
            continue
        bundles[str(symbol).strip().upper()] = bundle
    if unusable:
        log.warning(
            "external_context_bundles_partial",
            extra={"path": key, "unusable": unusable, "usable": len(bundles)},
        )
    EXTERNAL_CONTEXT_CACHE[key] = (mtime, bundles)
    return bundles


def external_context_entry_stamp(
    state_root: str | Path,
    *,
    mode: str,
    symbol: str,
    read: Callable[[str | Path], dict[str, DecisionFeatureBundle]] = external_context_bundles,
) -> dict[str, object] | None:
    """진입 결정 직후의 외부 컨텍스트 counterfactual 스탬프. 번들 없음/실패 = ``None``(honest 결측).

    ``mode`` 는 이 런의 실제 파티션 모드(``live``/``paper``/``counterfactual``)를 그대로 넘긴다 —
    권한 판정을 여기서 다시 만들지 않는다. 어떤 예외도 진입 흐름으로 새지 않는다(fail-soft).
    ``read`` 는 판독기 주입점(기본 = 위 mtime 캐시 판독기).
    """
    try:
        bundles = read(state_root)
        bundle = bundles.get(symbol.strip().upper())
        if bundle is None:
            return None
        ceiling = policy_authority_ceiling()
        authority_clamped = _AUTHORITY_RANK[bundle.authority] > _AUTHORITY_RANK[ceiling]
        if authority_clamped:
            # data 문서가 config 상한보다 높은 권위를 주장 — 판정 전에 상한으로 강등한다.
            # (승격 배선이 붙는 날 이 강등이 config 리뷰 우회를 막는 마지막 가드다.)
            bundle = dataclasses.replace(bundle, authority=ceiling)
        verdict = decide_external_context_entry(bundle, mode=mode, expected_symbol=symbol)
        reason_codes = list(verdict.reason_codes)
        if authority_clamped:
            reason_codes.append("AUTHORITY_EXCEEDS_POLICY_CLAMPED")
        return {
            "bundle_id": verdict.bundle_id,
            "policy_version": verdict.policy_version,
            "authority": bundle.authority.value,
            "authority_clamped": authority_clamped,
            "mode": mode,
            "pit_cutoff_utc": bundle.pit_cutoff_utc,
            "aggregate_score": bundle.aggregate_score,
            "quality_status": bundle.quality_status,
            # applied_to_entry=False 가 정상값이다(SHADOW_DECISION) — True 로 바뀌는 날은 정책 승격이
            # 승인된 날이며, 그때도 이 스탬프는 관측이고 적용은 별도 배선이다.
            "applied_to_entry": verdict.applied_to_entry,
            "allowed": verdict.allowed,
            "counterfactual_allowed": verdict.counterfactual_allowed,
            "size_multiplier": verdict.size_multiplier,
            "reason_codes": reason_codes,
        }
    except Exception as exc:  # 관측물 1건 때문에 진입 평가를 죽이지 않는다(honest 로그 + 스탬프 생략)
        log.warning(
            "external_context_stamp_failed",
            extra={"symbol": symbol, "error": repr(exc)[:200]},
        )
        return None
