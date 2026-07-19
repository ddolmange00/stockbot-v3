"""O-7(2026-07-19) SAME-env 파리티 래칫 — 양 루프 main 의 인라인 env 파싱을 기계 대조.

배경: shadow(observe main)와 live(order main)가 같은 SAME-env 계약 노브를 각자 인라인
`settings.get*()` 로 두 벌 파싱해 왔다 — 키/기본값이 한쪽만 바뀌면 **무음 파리티 드리프트**
(O-1 의 DATA_OBSERVE_DIR 사고가 실증 사례). 구조적 봉합 = params 소유 모듈의 `load_*_params`
공유 로더(이관 완료: sizing·ladder·anticipatory·news_invalidation·retest — watcher/conviction/
context_mult/entry_confirm 은 애초 공유 로더). 이 테스트는 남은 인라인 구간을 두 불변식으로 잠근다:

1. **값 드리프트 차단**: 양 파일 모두에서 인라인 파싱되는 모든 키는 정규화된 호출식이 완전 동일.
2. **래칫(축소 전용)**: 그 교집합 = 정확히 ``KNOWN_DUAL_PARSED`` — 새 SAME-env 노브를 인라인
   이중 파싱으로 추가하면 red(공유 로더에 넣어라). 그룹 이관이 진행되면 이 집합에서 지운다.
   집합이 늘어나는 변경 = 회귀.
"""
from __future__ import annotations

import re
from pathlib import Path

_REPO = Path(__file__).resolve().parents[2]
_ORDER = _REPO / "trade" / "infra" / "runtime" / "order_loop.py"
_OBSERVE = _REPO / "trade" / "infra" / "runtime" / "observe_loop.py"

# 멀티라인 호출( settings.get_float(\n "KEY", ... ) 포함) 대응 — 단일라인 regex 는 과소집계했다.
_CALL_RX = re.compile(
    r'settings\.get(?:_float|_bool|_int|_time)?\(\s*"([A-Z_0-9]+)"(?:[^()]|\([^()]*\))*\)', re.S
)

# 이관 잔여(2026-07-19 동결·축소 전용). 다음 이관 후보 = ManageParams 계열(TP/TRAIL/LOCK/GIVEBACK/
# PYRAMID/TIME_STOP/CATALYST/SECTOR_BIAS/VELOCITY/INTERPRETATION)·RiskParams 미러 계열·StaleProtection.
# LOG_LEVEL/LOG_JSON/DATA_STATE_DIR 는 부트 공통 관례(각 entrypoint 로깅/경로 해석)로 이관 대상이나
# 우선순위 낮음 — 여기 남아 있는 동안에도 불변식 1(식 동일)이 값 드리프트는 차단한다.
KNOWN_DUAL_PARSED = {
    "ARM_R", "CANDIDATE_SNAPSHOTS_PER_TICK", "CATALYST_CAP", "CATALYST_CONVICTION_ENABLED",
    "CATALYST_SEVERITY_SCALE", "CATALYST_W", "CUMULATIVE_DRAWDOWN_LIMIT_PCT",
    "DAILY_LOSS_LIMIT_PCT", "DART_API_KEY", "DATA_STATE_DIR", "ENTRY_BAND_ADVANCE_ENABLED",
    "EOD_FLATTEN_HHMM", "GIVEBACK_ARM_R", "GIVEBACK_FRAC", "INTERPRETATION_ADD_VETO_ENABLED",
    "INTERPRETATION_CATALYST_MAX", "KOSDAQ_INDEX_ISCD", "LADDER_DYNAMIC_PLACEMENT", "LOCK_R",
    "LOG_JSON", "LOG_LEVEL", "MAX_GROSS_EXPOSURE_PCT", "MAX_POSITIONS", "MAX_STOP_PCT_DAY",
    "MAX_STOP_PCT_SWING", "MIN_RR_DAY", "MIN_RR_SWING", "NEWS_CHECK_INTERVAL_SEC",
    "NEWS_INVALIDATION_ENABLED", "PYRAMID_ARM_R", "PYRAMID_CONVICTION_ADD_THR",
    "PYRAMID_CONVICTION_GATED", "PYRAMID_MAX_ADDS", "PYRAMID_SIZE_RATIO", "REAP_RVOL_FLOOR",
    "REAP_SUPPORT_LOST_BUFFER_PCT", "RISK_PORTFOLIO_HEAT_LIMIT_PCT", "SECTOR_BIAS_CAP",
    "SECTOR_BIAS_W", "STALE_PROTECTION_GRACE_SEC", "STALE_PROTECTION_MAX_AGE_SEC",
    "STRATEGY_DISABLED", "TIME_STOP_MIN_MFE_R", "TIME_STOP_STALL_BARS", "TP1_ANCHOR",
    "TP1_FRACTION", "TP1_R", "TP2_FRACTION", "TP2_R", "TRAIL_CHANDELIER_MULT", "TRAIL_R",
    "VELOCITY_CATALYST_MAX_AGE_SEC", "VELOCITY_CATALYST_SEVERITY",
}


def _inline_keys(src: str) -> set[str]:
    return set(_CALL_RX.findall(src))


# O-7 이관 대기 중 식이 (값 동치인데) 표기만 다른 키 — **동결 쌍**: 어느 쪽이든 식이 또 바뀌면 red.
# STALE 2키 = F-7 잔여 영역(ShadowBook 이 자기 노브 소유·StaleProtection 그룹은 다음 이관 배치).
# 값 동치 근거: unpriced_grace_sec 기본 = 60.0(F-6)·max_snapshot_age_sec 기본 = DEFAULT_MAX_SNAPSHOT_AGE_SEC.
PENDING_EXPR_DIFF = {
    "STALE_PROTECTION_GRACE_SEC": (
        ['settings.get_float("STALE_PROTECTION_GRACE_SEC", _stale_def.unpriced_grace_sec)'],
        ['settings.get_float("STALE_PROTECTION_GRACE_SEC", 60.0)'],
    ),
    "STALE_PROTECTION_MAX_AGE_SEC": (
        ['settings.get_float("STALE_PROTECTION_MAX_AGE_SEC", _stale_def.max_snapshot_age_sec or 0.0)'],
        ['settings.get_float("STALE_PROTECTION_MAX_AGE_SEC", DEFAULT_MAX_SNAPSHOT_AGE_SEC)'],
    ),
}


def _normalized_exprs(src: str, key: str) -> set[str]:
    """key 의 호출식 전체를 정규화(공백 붕괴 + 기본값 alias 동치화)해 집합으로."""
    out = set()
    for m in re.finditer(
        r'settings\.get(?:_float|_bool|_int|_time)?\(\s*"' + key + r'"(?:[^()]|\([^()]*\))*\)',
        src, re.S,
    ):
        e = re.sub(r"\s+", " ", m.group(0))
        e = re.sub(r"\(\s+", "(", e)          # 여는 괄호 뒤 공백
        e = re.sub(r"\s*,?\s*\)", ")", e)     # 닫는 괄호 앞 공백·트레일링 콤마
        # 같은 기본값 소스의 표기 alias 를 동치화(_rp_def = RiskParams(), _mp_def = ManageParams()).
        e = e.replace("RiskParams().", "_rp_def.").replace("ManageParams().", "_mp_def.")
        out.add(e)
    return out


def test_dual_parsed_keys_are_exactly_the_known_set():
    order_keys = _inline_keys(_ORDER.read_text(encoding="utf-8"))
    observe_keys = _inline_keys(_OBSERVE.read_text(encoding="utf-8"))
    both = order_keys & observe_keys
    new = both - KNOWN_DUAL_PARSED
    gone = KNOWN_DUAL_PARSED - both
    assert not new, (
        f"새 SAME-env 노브가 인라인 이중 파싱으로 추가됨 {sorted(new)} — 소유 모듈의 "
        f"load_*_params 공유 로더에 넣어라(O-7 래칫)."
    )
    assert not gone, (
        f"이중 파싱이 해소된 키 {sorted(gone)} — KNOWN_DUAL_PARSED 에서 지워 래칫을 조여라."
    )


def test_dual_parsed_expressions_are_identical():
    """불변식 1: 아직 이중 파싱인 키는 양 파일 호출식이 (정규화 후) 완전 동일 — 기본값/타입 드리프트 즉시 red."""
    order_src = _ORDER.read_text(encoding="utf-8")
    observe_src = _OBSERVE.read_text(encoding="utf-8")
    drift = {}
    for key in sorted(KNOWN_DUAL_PARSED):
        a = _normalized_exprs(order_src, key)
        b = _normalized_exprs(observe_src, key)
        if key in PENDING_EXPR_DIFF:
            # 동결 쌍: 현 표기 그대로여야만 통과 — 어느 쪽이든 또 바뀌면 red(추가 발산 차단).
            frozen_a, frozen_b = PENDING_EXPR_DIFF[key]
            if sorted(a) != frozen_a or sorted(b) != frozen_b:
                drift[key] = {"order": sorted(a), "observe": sorted(b),
                              "frozen": PENDING_EXPR_DIFF[key]}
            continue
        # 각 파일 안에서 같은 키의 식이 여럿이면 그 자체가 드리프트 표면 — 집합 동일성으로 잡는다.
        if a != b:
            drift[key] = {"order": sorted(a), "observe": sorted(b)}
    assert not drift, f"SAME-env 파싱식 드리프트: {drift}"


def test_scan_is_not_vacuous():
    assert _inline_keys(_ORDER.read_text(encoding="utf-8")), "order_loop 인라인 파싱 0 = regex 죽음 의심"
    assert _inline_keys(_OBSERVE.read_text(encoding="utf-8")), "observe_loop 인라인 파싱 0 = regex 죽음 의심"
