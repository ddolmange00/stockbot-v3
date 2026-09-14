"""데스크 지도(atlas) 해설이 소비하는 **방법론 라이브 계약**.

해설 화면이 임계·가중·어휘를 자기 HTML 에 적어 두면, 코드가 바뀐 순간 그 해설은 거짓말이 된다
(문서 드리프트). 이 모듈은 그 수치를 **요청 시점에 실코드에서 조립**해 한 문서로 낸다 — 값의
소유자는 계속 각 계층 모듈이고 여기서는 **읽기만** 한다(계산·판정·쓰기 0 · 주문 능력 0).

## 규율

* **리터럴 복붙 금지.** 값은 전부 해당 모듈을 import 해 상수/기본 인스턴스에서 읽는다. 그렇게
  하지 않으면 이 API 의 존재 이유(드리프트 0)가 사라진다.
* 모듈 상수가 아닌 값(함수 내부 리터럴·호출 기본 인자)은 **지어내지 않고** 그 모듈의 소스를
  AST 로 읽어 뽑고, ``source_kind`` 로 "모듈 상수가 아니다"라는 사실을 함께 낸다.
* 각 블록은 ``source``(모듈:심볼)를 달고 다닌다 — 해설이 출처를 표기할 수 있어야 한다.
* 한 서브트리 조립이 실패해도 전체가 500 이 되지 않는다: 그 서브트리만 ``{"error": ...}`` 로
  정직하게 비운다(빈 dict 로 감추지 않는다).
* 무거운 import(엔진 레지스트리·스크린·US 계층)는 **모듈 로드 시가 아니라 요청 시 lazy**,
  그리고 프로세스당 1회만 조립해 캐시한다(표면은 read-only 라 재조립 가치가 없다).
"""

from __future__ import annotations

import ast
import copy
import re
import threading
from collections.abc import Callable, Mapping
from dataclasses import asdict, is_dataclass
from datetime import UTC, date, datetime, time
from pathlib import Path
from types import ModuleType
from typing import Any

SCHEMA = "desk_methodology.v1"

# 프로세스당 1회 조립(무거운 import 를 요청마다 반복하지 않는다). 값은 전부 코드 상수라
# 프로세스 수명 동안 바뀌지 않는다 — 코드를 고치면 서버 재기동이 반영 경계다.
_CACHE: dict[str, Any] | None = None
_CACHE_LOCK = threading.Lock()


# ── 직렬화 · provenance ────────────────────────────────────────────────────────────────
def _jsonable(value: Any) -> Any:
    """frozenset/tuple/dataclass 를 JSON 표현으로 정규화(집합은 결정론적 정렬)."""
    if is_dataclass(value) and not isinstance(value, type):
        return _jsonable(asdict(value))
    if isinstance(value, Mapping):
        return {str(key): _jsonable(item) for key, item in value.items()}
    if isinstance(value, (set, frozenset)):
        return sorted(str(item) for item in value)
    if isinstance(value, (list, tuple)):
        return [_jsonable(item) for item in value]
    if isinstance(value, (time, date, datetime)):
        return value.isoformat()
    return value


def _params(source: str, obj: Any, **extra: Any) -> dict[str, Any]:
    """dataclass 기본 인스턴스 → ``{"source": ..., <필드들>}``.

    필드를 열거하지 않고 :func:`dataclasses.asdict` 로 통째로 낸다 — 필드가 늘면 해설도 같이
    는다(열거하면 그 자리가 또 하나의 드리프트 지점이 된다).
    """
    return {"source": source, **_jsonable(obj), **extra}


def _safe(builder: Callable[[], dict[str, Any]]) -> dict[str, Any]:
    """서브트리 조립 실패를 그 서브트리 안에 가둔다(전체 500 금지 · 사유는 남긴다)."""
    try:
        return builder()
    except Exception as exc:
        # 광범위 포착이 의도다: 이 층은 해설용 판독이라 한 계층의 import/조립 실패가 나머지
        # 해설을 통째로 지우면 안 된다. 삼키지 않고 사유 문자열로 표면화한다.
        return {"error": f"{type(exc).__name__}: {exc}"[:300]}


# ── AST 추출(모듈 상수가 아닌 값 — 리터럴 복붙 대신 소스에서 읽는다) ──────────────────
def _tree(module: ModuleType) -> ast.Module:
    path = getattr(module, "__file__", None)
    if not path:
        raise ValueError(f"{module.__name__} has no source file")
    return ast.parse(Path(path).read_text(encoding="utf-8"))


def _function(tree: ast.Module, name: str) -> ast.FunctionDef:
    for node in ast.walk(tree):
        if isinstance(node, ast.FunctionDef) and node.name == name:
            return node
    raise ValueError(f"function {name} not found")


def _const(node: ast.AST) -> Any:
    return node.value if isinstance(node, ast.Constant) else None


def _call_name(node: ast.AST) -> str | None:
    if not isinstance(node, ast.Call):
        return None
    if isinstance(node.func, ast.Name):
        return node.func.id
    if isinstance(node.func, ast.Attribute):
        return node.func.attr
    return None


def _int_defaults(tree: ast.Module, *, settings_key: str) -> list[int]:
    """``settings.get_int("<key>", N)`` 의 기본값 N 전부(모듈 상수가 아닌 호출 기본 인자)."""
    found: list[int] = []
    for node in ast.walk(tree):
        if _call_name(node) != "get_int" or len(getattr(node, "args", ())) < 2:
            continue
        if _const(node.args[0]) != settings_key:
            continue
        value = _const(node.args[1])
        if isinstance(value, int) and not isinstance(value, bool):
            found.append(value)
    return found


def _measurement_top_n(tree: ast.Module) -> list[int]:
    """측정 스캔 top_n 기본값 — ``execute_measurement_scan(top_n=N)`` · ``top_n = ... else N``."""
    found: list[int] = []
    for node in ast.walk(tree):
        if _call_name(node) == "execute_measurement_scan":
            for kw in node.keywords:
                if kw.arg == "top_n" and isinstance(_const(kw.value), int):
                    found.append(_const(kw.value))
        if (
            isinstance(node, ast.Assign)
            and len(node.targets) == 1
            and isinstance(node.targets[0], ast.Name)
            and node.targets[0].id == "top_n"
            and isinstance(node.value, ast.IfExp)
            and isinstance(_const(node.value.orelse), int)
        ):
            found.append(_const(node.value.orelse))
    return found


def _axis_factory_weight(tree: ast.Module, name: str) -> float | None:
    """``_trend_axis`` 처럼 축 하나를 통째로 만드는 함수의 가중(내부 ``_axis`` 호출이 단일 값일 때)."""
    weights = {
        _const(node.args[1])
        for node in ast.walk(_function(tree, name))
        if _call_name(node) == "_axis" and len(node.args) >= 2
        and isinstance(_const(node.args[1]), (int, float))
    }
    return float(next(iter(weights))) if len(weights) == 1 else None


def _axis_weights(tree: ast.Module, func_name: str) -> dict[str, float | None]:
    """지평 함수가 돌려주는 축 이름 → 가중.

    가중은 ``_axis(score, weight, ...)`` 의 **두 번째 위치 인자**이고 모듈 상수가 아니라 함수
    안 리터럴이다(그래서 import 로는 못 읽는다). 같은 축이 분기마다 여러 번 대입되면 값이
    하나로 모일 때만 채택하고, 갈리면 ``None`` 으로 정직하게 비운다.
    """
    fn = _function(tree, func_name)
    assigned: dict[str, set[float]] = {}
    for node in ast.walk(fn):
        if not (isinstance(node, ast.Assign) and len(node.targets) == 1):
            continue
        target = node.targets[0]
        if not isinstance(target, ast.Name):
            continue
        call = node.value
        called = _call_name(call)
        weight: float | None = None
        if called == "_axis" and len(call.args) >= 2 and isinstance(_const(call.args[1]), (int, float)):
            weight = float(_const(call.args[1]))
        elif called is not None and called.endswith("_axis") and called != "_axis":
            weight = _axis_factory_weight(tree, called)
        if weight is not None:
            assigned.setdefault(target.id, set()).add(weight)

    returned: dict[str, float | None] = {}
    for node in ast.walk(fn):
        if not isinstance(node, ast.Return):
            continue
        value = node.value
        if isinstance(value, ast.Tuple) and value.elts:
            value = value.elts[0]
        if not isinstance(value, ast.Dict):
            continue
        for key_node, val_node in zip(value.keys, value.values, strict=False):
            key = _const(key_node) if key_node is not None else None
            if not isinstance(key, str):
                continue
            if isinstance(val_node, ast.Name):
                weights = assigned.get(val_node.id, set())
            elif _call_name(val_node) == "_axis" and len(val_node.args) >= 2:
                raw = _const(val_node.args[1])
                weights = {float(raw)} if isinstance(raw, (int, float)) else set()
            else:
                weights = set()
            returned[key] = next(iter(weights)) if len(weights) == 1 else None
    return returned


def _finalize_min_coverage(tree: ast.Module) -> dict[str, float]:
    """``_finalize(horizon="X", minimum_coverage=Y)`` 쌍 — 지평별 최소 커버리지."""
    out: dict[str, float] = {}
    for node in ast.walk(tree):
        if _call_name(node) != "_finalize":
            continue
        kwargs = {kw.arg: _const(kw.value) for kw in node.keywords if kw.arg}
        horizon, minimum = kwargs.get("horizon"), kwargs.get("minimum_coverage")
        if isinstance(horizon, str) and isinstance(minimum, (int, float)):
            out[horizon] = float(minimum)
    return out


def _numeric(node: ast.AST, module: ModuleType) -> float | None:
    """리터럴 · 모듈 상수 이름 · ``<상수> ± 리터럴`` 까지만 해석(그 밖은 ``None`` — 추정 금지)."""
    value = _const(node)
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        return float(value)
    if isinstance(node, ast.Name):
        attr = getattr(module, node.id, None)
        return float(attr) if isinstance(attr, (int, float)) and not isinstance(attr, bool) else None
    if isinstance(node, ast.BinOp) and isinstance(node.op, (ast.Add, ast.Sub)):
        left, right = _numeric(node.left, module), _numeric(node.right, module)
        if left is None or right is None:
            return None
        return left + right if isinstance(node.op, ast.Add) else left - right
    return None


def _cap_vocabulary(tree: ast.Module, module: ModuleType) -> list[dict[str, Any]]:
    """``{"max_score": N, "reason": "..."}`` 형태의 cap 사유 어휘 전수(중복 제거·정렬)."""
    seen: dict[tuple[str, float], dict[str, Any]] = {}
    for node in ast.walk(tree):
        if not isinstance(node, ast.Dict):
            continue
        entry = {
            _const(key): value
            for key, value in zip(node.keys, node.values, strict=False)
            if key is not None
        }
        if set(entry) != {"max_score", "reason"}:
            continue
        reason = _const(entry["reason"])
        if not isinstance(reason, str):
            continue
        # ``_GRADE_A - 0.1`` 같은 상수 연산도 모듈 상수를 실제로 읽어 푼다(리터럴 복붙 금지).
        # 못 푸는 형태면 값 없이 사유만 남긴다(추정 금지).
        max_score = _numeric(entry["max_score"], module)
        seen[(reason, max_score if max_score is not None else -1.0)] = {
            "max_score": max_score, "reason": reason,
        }
    return [seen[key] for key in sorted(seen)]


def _dict_literal_fields(tree: ast.Module, func_name: str, keys: tuple[str, ...]) -> dict[str, Any]:
    """함수 안 dict 리터럴에서 지정 키의 상수값(권한 문구처럼 상수화 안 된 계약 문자열용)."""
    out: dict[str, Any] = {}
    for node in ast.walk(_function(tree, func_name)):
        if not isinstance(node, ast.Dict):
            continue
        for key_node, value_node in zip(node.keys, node.values, strict=False):
            key = _const(key_node) if key_node is not None else None
            if key in keys and isinstance(value_node, ast.Constant):
                out[str(key)] = value_node.value
    return out


def _docstring_section(text: str | None, heading: str) -> str | None:
    """모듈 docstring 의 한 절을 원문 그대로(계약이 문서에만 있는 경우의 1차 출처)."""
    if not text or heading not in text:
        return None
    body = text.split(heading, 1)[1]
    for stop in ("\n## ", "\n# "):
        if stop in body:
            body = body.split(stop, 1)[0]
    return (heading + body).strip()


def _parse_number(text: str | None, pattern: str) -> float | int | None:
    """계약문에서 숫자 1개를 뽑는다 — 패턴이 안 맞으면 ``None``(리터럴로 때우지 않는다)."""
    if not text:
        return None
    match = re.search(pattern, text)
    if not match:
        return None
    raw = match.group(1)
    return int(raw) if raw.isdigit() else float(raw)


# ── 서브트리 ─────────────────────────────────────────────────────────────────────────
def _kr_playbooks() -> dict[str, Any]:
    """대표 전략 도해가 캡션에 쓰는 파라미터 5세트 — 각 엔진 모듈이 값의 소유자다.

    엔진마다 임계가 사는 자리가 다르다: dataclass 기본 인스턴스(VCP·ORB·급등눌림·수급)와
    enrich 모듈의 사설 상수(5분 레인지·자격 밴드)가 섞여 있어, 각 값이 어디서 왔는지를
    ``source``/``private_sources`` 로 값 옆에 붙인다.
    """
    from stockbot.strategies.signals.enrich import intraday as enrich_intraday
    from stockbot.strategies.signals.flow_signals.supply_flow import SupplyFlowParams
    from stockbot.strategies.signals.specialists.intraday_signals import IntradayParams
    from stockbot.strategies.signals.specialists.momentum_pullback import MomentumPullbackParams
    from stockbot.strategies.signals.specialists.vcp import VcpParams

    vcp, orb, pullback, supply = (
        VcpParams(), IntradayParams(), MomentumPullbackParams(), SupplyFlowParams(),
    )

    def _pct_band(low: float, high: float) -> str:
        """되돌림 버킷을 캡션용 한 값으로 — fraction 을 % 로 옮기는 환산은 생산자 몫이다."""
        return f"{low * 100:g}~{high * 100:g}"

    return {
        "vcp": {
            "source": "stockbot.strategies.signals.specialists.vcp:VcpParams",
            "min_contractions": vcp.min_contractions,
            "base_window_bars": vcp.base_window,
            "high_lookback_bars": vcp.high_lookback,
            "min_bars": vcp.min_bars,
            "max_final_depth_pct": vcp.max_final_depth_pct,
            "final_vs_first_max_ratio": vcp.final_vs_first_max_ratio,
        },
        "orb": {
            "source": "stockbot.strategies.signals.specialists.intraday_signals:IntradayParams"
            " · stockbot.strategies.signals.enrich.intraday",
            # 트리거 SSOT 는 5분 레인지(enrich 사설 상수)이고 15분은 측정 레벨(IntradayParams).
            "range_end_trigger_5m": _jsonable(enrich_intraday._ORB_RANGE_END_5M),
            "range_end_measurement_15m": _jsonable(orb.orb_range_end),
            "volume_lookback_bars": orb.orb_vol_lookback,
            "volume_surge_mult": orb.orb_vol_surge_mult,
            # ⚠️ 이름이 같은 두 "거래대금 임계"가 이 계약 안에 공존한다(L1-6 라벨 분리):
            #   ①여기 = ORB **장중** 거래대금 임계(고정) — 개장 직후 레인지 돌파가 실체 있는
            #     거래로 뒷받침되는지 보는 신호층 문턱이고, V2 orb_breakout 이 쓰던 값 그대로다
            #     (계보가 유니버스 하한과 다르므로 월별 재교정 대상이 아니다).
            #   ②kr_scan.universe.min_turnover_krw = 유니버스·발화 **일** 거래대금 하한(월별 재교정).
            # 두 값이 우연히 같은 50억에서 출발했을 뿐이라 한 이름으로 읽으면 "재교정했는데 왜
            # 50억이지?"라는 오독이 생긴다 — 라벨과 근거를 값 옆에 붙여 둔다.
            "min_turnover_krw": orb.orb_min_turnover_krw,
            "min_turnover_label": "ORB 장중 거래대금 임계(고정)",
            "min_turnover_reason": (
                "개장 직후 레인지 돌파가 실제 거래로 뒷받침되는지 보는 장중 문턱이다. "
                "구 시스템에서 그대로 이어받은 고정 임계이고, 유니버스 유동성 하한과는 계보가 "
                "달라 월별 재교정 대상이 아니다."
            ),
            "qualify_above_pct": enrich_intraday._ORB_QUALIFY_ABOVE_PCT,
            "private_sources": {
                "range_end_trigger_5m":
                    "stockbot.strategies.signals.enrich.intraday:_ORB_RANGE_END_5M",
                "qualify_above_pct":
                    "stockbot.strategies.signals.enrich.intraday:_ORB_QUALIFY_ABOVE_PCT",
            },
        },
        "vwap": {
            "source": "stockbot.strategies.signals.enrich.intraday",
            "chase_near_high_pct": enrich_intraday._CHASE_NEAR_HIGH_PCT,
            "pullback_near_vwap_pct": enrich_intraday._PULLBACK_NEAR_VWAP_PCT,
            "private_sources": {
                "chase_near_high_pct":
                    "stockbot.strategies.signals.enrich.intraday:_CHASE_NEAR_HIGH_PCT",
                "pullback_near_vwap_pct":
                    "stockbot.strategies.signals.enrich.intraday:_PULLBACK_NEAR_VWAP_PCT",
            },
        },
        "momentum_pullback": {
            "source": "stockbot.strategies.signals.specialists.momentum_pullback"
            ":MomentumPullbackParams",
            "tier1_range_pct": _pct_band(pullback.t1_lo, pullback.t1_hi),
            "tier2_range_pct": _pct_band(pullback.t2_lo, pullback.t2_hi),
            "tier3_range_pct": _pct_band(pullback.t3_lo, pullback.t3_hi),
            "surge_pct": pullback.surge_pct,
            "surge_money_krw": pullback.surge_money_krw,
            "surge_vol_mult": pullback.surge_vol_mult,
            "surge_lookback_bars": pullback.surge_lookback,
            "tier_note": (
                "T1/T2 만 진입권한(SWING_PULLBACK_BUY) 부여 · T3(통발)은 CRR 반전확인 게이트 경유 · "
                "30~33% 구간과 밴드 밖은 미해당."
            ),
        },
        "supply_streak": {
            "source": "stockbot.strategies.signals.flow_signals.supply_flow:SupplyFlowParams",
            "min_streak_days": supply.min_streak,
            "streak_cap_days": supply.streak_cap,
        },
    }


def _kr_scan() -> dict[str, Any]:
    from stockbot.app import runner as runner_mod
    from stockbot.app.scan import scan_runner as scan_runner_mod
    from stockbot.markets.kr.sources import krx_universe as universe
    from stockbot.shared.contracts.candidate_schema import (
        ACTIVATION_CONDITIONS,
        CANDIDATE_TYPE_ORDER,
        DEPRECATED_ACTIVATION_CONDITIONS,
        RISK_FLAGS,
        SCAN_MODES,
    )
    from stockbot.shared.paths import kr_liquidity_floor_path
    from stockbot.strategies.classify.candidate_type_classifier import ClassifierParams
    from stockbot.strategies.engine_registry import ENGINE_REGISTRY
    from stockbot.strategies.labels import EntryStrategyLabel
    from stockbot.strategies.ranking.screeners import SCREENER_TAGS
    from stockbot.strategies.signals.route import cheap_scout_runner as scout

    live_defaults = sorted(
        set(_int_defaults(_tree(runner_mod), settings_key="SCAN_TOP_N"))
        | set(_int_defaults(_tree(scan_runner_mod), settings_key="SCAN_TOP_N"))
    )
    measurement_defaults = sorted(
        set(_measurement_top_n(_tree(runner_mod)))
        | set(_measurement_top_n(_tree(scan_runner_mod)))
    )

    # 적용 유동성 하한(재교정 원장 판독 — 계산·쓰기 0). 원장이 없으면 고정 하한을 사유와 함께
    # 낸다(빈 값 금지). ⚠️ 계층 기본 state 루트를 읽는다: 러너가 ``DATA_STATE_DIR`` 로 루트를
    # 옮겼는데 데스크가 그대로면 두 프로세스가 다른 원장을 보게 되므로, 어느 파일을 읽었는지
    # (``ledger_path``)를 값과 함께 낸다 — 불일치는 숨기지 않고 보이게 한다.
    _floor = universe.read_liquidity_floor_ledger()
    _liquidity_floor: dict[str, Any] = (
        _floor.to_dict()
        if _floor is not None
        else {
            "value_krw": universe.KR_MIN_TURNOVER_KRW,
            "basis": universe.FLOOR_BASIS_LEDGER_ABSENT,
            "reason": "재교정 원장 부재/손상 — 고정 하한(다음 라이브 스캔이 산출)",
        }
    )
    _liquidity_floor["ledger_path"] = str(kr_liquidity_floor_path())
    _liquidity_floor["source"] = (
        "stockbot.markets.kr.sources.krx_universe:refresh_kr_liquidity_floor"
    )

    by_category: dict[str, int] = {}
    by_role: dict[str, int] = {}
    for spec in ENGINE_REGISTRY:
        by_category[str(spec.category)] = by_category.get(str(spec.category), 0) + 1
        by_role[str(spec.role)] = by_role.get(str(spec.role), 0) + 1

    return {
        "universe": {
            "source": "stockbot.markets.kr.sources.krx_universe",
            "min_market_cap_krw": universe.KR_MIN_MARKET_CAP_KRW,
            # 실제로 적용 중인 거래대금 하한 = 재교정 원장의 값(원장 부재 시 고정 상수). 해설이
            # 상수만 보여주면 "50억"이라 적어 놓고 스캔은 28억으로 도는 거짓말이 된다.
            "min_turnover_krw": _liquidity_floor["value_krw"],
            "min_turnover_label": "유니버스·발화 하한(월별 재교정)",
            "min_turnover_reason": (
                "시총 조건을 통과한 종목들의 하루 거래대금 분포에서 월별로 다시 산출하는 "
                "하루 단위 유동성 하한이다. 스캔 유니버스와 발화 확인이 같은 값을 쓰며, "
                "개장 직후 장중 거래대금 임계와는 다른 축이다."
            ),
            "fixed_min_turnover_krw": universe.KR_MIN_TURNOVER_KRW,
            "liquidity_floor": _liquidity_floor,
            "measurement_min_market_cap_krw": universe.KR_MEASUREMENT_MIN_MARKET_CAP_KRW,
            "measurement_min_turnover_krw": universe.KR_MEASUREMENT_MIN_TURNOVER_KRW,
        },
        "scout": {
            "source": "stockbot.strategies.signals.route.cheap_scout_runner",
            "rvol_min": scout.DEFAULT_SCOUT_RVOL_MIN,
            "score_min": scout.DEFAULT_SCOUT_SCORE_MIN,
            "rescue_level_min": scout.DEFAULT_SCOUT_RESCUE_LEVEL_MIN,
            "rescue_rvol_min": scout.DEFAULT_SCOUT_RESCUE_RVOL_MIN,
            "rvol_weight": scout._RVOL_WEIGHT,
            "level_weight": scout._LEVEL_WEIGHT,
            "rvol_normalize_cap": scout._RVOL_NORMALIZE_CAP,
            "private_sources": {
                "rvol_weight": "stockbot.strategies.signals.route.cheap_scout_runner:_RVOL_WEIGHT",
                "level_weight": "stockbot.strategies.signals.route.cheap_scout_runner:_LEVEL_WEIGHT",
                "rvol_normalize_cap": "stockbot.strategies.signals.route.cheap_scout_runner:_RVOL_NORMALIZE_CAP",
            },
        },
        "classifier": _params(
            "stockbot.strategies.classify.candidate_type_classifier:ClassifierParams",
            ClassifierParams(),
        ),
        "top_n": {
            "source": "stockbot.app.runner · stockbot.app.scan.scan_runner",
            "source_kind": "call_default_ast_extracted",
            "note": "모듈 상수가 아니라 호출 기본 인자다 — env SCAN_TOP_N 이 오버라이드한다.",
            "live_defaults": live_defaults,
            "measurement_defaults": measurement_defaults,
            "env_key": "SCAN_TOP_N",
        },
        "engines": {
            "source": "stockbot.strategies.engine_registry:ENGINE_REGISTRY",
            "total": len(ENGINE_REGISTRY),
            "by_category": dict(sorted(by_category.items())),
            "by_role": dict(sorted(by_role.items())),
            "entry_setup_playbooks": sorted(
                {pb for spec in ENGINE_REGISTRY for pb in spec.emits_playbooks}
            ),
            "toggle_env_key": "SCAN_DISABLED_ENGINES",
        },
        "playbooks": _kr_playbooks(),
        # 검색식 개수는 레지스트리 길이다 — 화면이 세지 않는다(태그 목록 자체는
        # selection.watchlist.screener_tags 가 이미 싣고 있어 여기서 중복하지 않는다).
        "screener_count": len(SCREENER_TAGS),
        "screener_count_source": "stockbot.strategies.ranking.screeners:SCREENER_TAGS",
        # 2차 라벨(진입 대기 상태) 어휘 — 선언 순서 그대로(우선순위가 아니라 열거 순서).
        "entry_strategy_labels": [label.value for label in EntryStrategyLabel],
        "entry_strategy_labels_source": "stockbot.strategies.labels:EntryStrategyLabel",
        "vocabulary": {
            "source": "stockbot.shared.contracts.candidate_schema",
            "scan_modes": _jsonable(SCAN_MODES),
            "candidate_types": list(CANDIDATE_TYPE_ORDER),
            "activation_conditions": _jsonable(ACTIVATION_CONDITIONS),
            "deprecated_activation_conditions": _jsonable(DEPRECATED_ACTIVATION_CONDITIONS),
            "risk_flags": _jsonable(RISK_FLAGS),
        },
    }


def _kr_entry() -> dict[str, Any]:
    from stockbot.entry.conviction import ContextMultParams, ConvictionParams
    from stockbot.risk.models import HardBlockCode, SoftPenaltyCode
    from stockbot.risk.risk_engine import RiskParams

    risk = RiskParams()
    return {
        "conviction": _params("stockbot.entry.conviction:ConvictionParams", ConvictionParams()),
        "context_multiplier": _params(
            "stockbot.entry.conviction:ContextMultParams", ContextMultParams(),
        ),
        "hard_blocks": {
            "source": "stockbot.risk.models:HardBlockCode",
            "count": len(HardBlockCode),
            "codes": [code.name for code in HardBlockCode],
        },
        "soft_penalties": {
            "source": "stockbot.risk.models:SoftPenaltyCode",
            "count": len(SoftPenaltyCode),
            "codes": [code.name for code in SoftPenaltyCode],
        },
        "sleeve_limits": {
            "source": "stockbot.risk.risk_engine:RiskParams",
            "source_kind": "dataclass_default",
            "max_stop_pct_day": risk.max_stop_pct_day,
            "max_stop_pct_swing": risk.max_stop_pct_swing,
            "min_rr_day": risk.min_rr_day,
            "min_rr_swing": risk.min_rr_swing,
            "min_rr_absolute_floor": risk.min_rr_ratio,
            "blocks": {
                "stop_width": HardBlockCode.STOP_TOO_WIDE.name,
                "sleeve_rr": HardBlockCode.RR_TOO_LOW.name,
                "absolute_rr": HardBlockCode.RR_BELOW_ABSOLUTE_MIN.name,
            },
        },
        "portfolio_limits": {
            "source": "stockbot.risk.risk_engine:RiskParams",
            "max_gross_exposure_pct": risk.max_gross_exposure_pct,
            "portfolio_heat_limit_pct": risk.portfolio_heat_limit_pct,
            "daily_loss_limit_pct": risk.daily_loss_limit_pct,
            "cumulative_drawdown_limit_pct": risk.cumulative_drawdown_limit_pct,
        },
    }


def _kr_screen() -> dict[str, Any]:
    from stockbot.analysis.core_screen_analysis_trigger import AnalysisTriggerPolicy
    from stockbot.learning.measurement import core_screen_forward as forward
    from stockbot.shared.contracts.core_screen import (
        ALL_AXES,
        ALL_EXPOSURES,
        ALL_FAMILIES,
        ALL_FLAGS,
    )
    from stockbot.shared.contracts.core_screen_deep import DEEP_ALL_AXES, DEEP_ALL_FAMILIES
    from stockbot.strategies.ranking.core_screen import (
        MISSING_DESIGN_AXES,
        SNAPSHOT_NOTES,
        CoreScreenParams,
        DeepScreenParams,
        effective_axis_exposure,
    )

    l1 = CoreScreenParams()
    contract_text = _docstring_section(forward.__doc__, "## 판정 계약")
    return {
        "l1": _params(
            "stockbot.strategies.ranking.core_screen:CoreScreenParams",
            l1,
            families=list(ALL_FAMILIES),
            axes=list(ALL_AXES),
            display_flags=list(ALL_FLAGS),
            exposure_keys=list(ALL_EXPOSURES),
            effective_axis_exposure=_jsonable(effective_axis_exposure(l1.weights)),
            missing_design_axes=list(MISSING_DESIGN_AXES),
            snapshot_notes=list(SNAPSHOT_NOTES),
            # 설계 §KP② 가중 1.00 중 이 층이 실제로 배분한 몫. 스냅샷의
            # ``CoreScreenSnapshot.design_weight_covered`` 와 **같은 규칙**을 같은 가중에 적용한다
            # (스냅샷 없이도 파라미터만으로 정해지는 값이라 여기서 산출한다).
            design_weight_covered=round(sum(l1.weights.values()), 6),
            design_weight_rule="sum(weights.values())"
            " — stockbot.shared.contracts.core_screen:CoreScreenSnapshot.design_weight_covered",
        ),
        "l2": _params(
            "stockbot.strategies.ranking.core_screen:DeepScreenParams",
            DeepScreenParams(),
            families=list(DEEP_ALL_FAMILIES),
            axes=list(DEEP_ALL_AXES),
            design_weight_covered=round(sum(DeepScreenParams().weights.values()), 6),
        ),
        "analysis_trigger": _params(
            "stockbot.analysis.core_screen_analysis_trigger:AnalysisTriggerPolicy",
            AnalysisTriggerPolicy(),
        ),
        "forward": {
            "source": "stockbot.learning.measurement.core_screen_forward",
            "schema": forward.CORE_SCREEN_FORWARD_SCHEMA,
            "horizons": list(forward.DEFAULT_HORIZONS),
            "bases": list(forward.ALL_BASES),
            "groups": list(forward.ALL_GROUPS),
            "layers": list(forward.ALL_LAYERS),
            "quintile_count": forward.QUINTILE_COUNT,
            "statuses": [forward.STATUS_MEASURED, forward.STATUS_PENDING],
            "drop_reasons": [
                forward.DROP_NO_ENTRY_BAR, forward.DROP_NO_EXIT_BAR, forward.DROP_NO_NEXT_OPEN,
                forward.DROP_CORPORATE_ACTION, forward.DROP_BAD_PRICE,
            ],
            # 판정 계약 = US(``judgment_contract_terms()``)와 **같은 구조의 한 객체**로 낸다.
            # KR 은 이 값들이 상수가 아니라 모듈 docstring 의 계약문에만 있으므로, 원문(text)을
            # 싣고 화면이 문장에서 숫자를 긁지 않도록 **여기서 파싱해** 같은 키로 병기한다.
            # 패턴이 안 맞으면 그 값만 null 이다(리터럴로 때우지 않는다). 지평 목록은 상수
            # ``DEFAULT_HORIZONS`` 라 forward.horizons 한 곳에만 둔다(같은 값 두 경로 = 별칭 금지).
            "judgment_contract": {
                "primary_basis": forward.BASIS_NEXT_OPEN_TO_CLOSE,
                "primary_layer": forward.LAYER_1,
                "primary_horizon_days": _parse_number(contract_text, r"\+(\d+)\s*거래일"),
                "primary_estimator": (
                    match.group(1)
                    if (match := re.search(r"(rank-IC\([^)]+\))", contract_text or ""))
                    else None
                ),
                "required_monthly_observations": _parse_number(
                    contract_text, r"관측\s*(\d+)\s*개",
                ),
                # 문장 끝 마침표를 숫자에 딸려 넣지 않는다("t ≥ 2." → 2, "2.0" 이면 2.0).
                "t_stat_min": _parse_number(contract_text, r"t\s*≥\s*(\d+(?:\.\d+)?)"),
                "source_kind": "module_docstring_parsed",
                "source": "stockbot.learning.measurement.core_screen_forward.__doc__ §판정 계약",
                "text": contract_text,
            },
        },
    }


def _external_context() -> dict[str, Any]:
    from stockbot.analysis.external_context_features import load_policy

    policy = load_policy()
    return {
        "source": "config/external_context_policy.json"
        " (stockbot.analysis.external_context_features:load_policy)",
        "schema": policy.get("schema"),
        "version": policy.get("version"),
        "authority": policy.get("authority"),
        "groups": _jsonable(policy.get("groups")),
        "min_entry_coverage": policy.get("min_entry_coverage"),
        "llm_max_abs_delta": policy.get("llm_max_abs_delta"),
        "calibration": _jsonable(policy.get("calibration")),
        "note": policy.get("note"),
        "aggregate_formula": {
            "source": "stockbot.analysis.decision_feature_bundle:build_bundle",
            "text": "aggregate = 50 + 50 × (관측 그룹의 가중 점수합 ÷ 관측 가중합)",
            "range": [0, 100],
            "neutral": 50,
        },
    }


def _selection() -> dict[str, Any]:
    # 표면 상수(구성 제안)는 dashboard reader 가 소유한다 — 여기서 값을 복제하지 않고
    # 요청 시 그 모듈을 읽는다(판독 전용 · 기존 선례 = stockbot.learning.measurement.eod_review_brief).
    from stockbot.analysis import desk_trader_advisor as advisor

    # 장전 선정은 2026-09-14 부터 LLM 이 아니라 결정론 승인 계층이 만든다(owner 지시) — 권한 문구도
    # 그 생산자(``shadow_approval._manifest_body``)의 dict 리터럴에서 읽는다.
    from stockbot.app.runtime import shadow_approval
    from stockbot.scenario.watchlist import WatchlistPolicy
    from stockbot.shared.watchlist import REGISTRATION_SOURCES
    from stockbot.surface.dashboard import portfolio_reader as pr

    advisor_tree = _tree(advisor)
    manifest_fields = _dict_literal_fields(
        _tree(shadow_approval), "_manifest_body",
        ("execution_authority", "eligible_for_live", "order_calls"),
    )
    sheet_fields = _dict_literal_fields(
        advisor_tree, "_build_trader_fact_sheet",
        ("mode", "may_create_scenario", "may_place_order", "may_bypass_risk_gate"),
    )
    advice_fields = _dict_literal_fields(
        advisor_tree, "generate_trader_advice", ("execution_authority",),
    )
    _plan_authority = {
        "authority": manifest_fields.get("execution_authority"),
        "authority_source": "stockbot.app.runtime.shadow_approval"
        ":_manifest_body (execution_authority=)",
        "authority_source_kind": "function_local_literal_ast_extracted",
        "advice_authority": advice_fields.get("execution_authority"),
        "selection_source": shadow_approval.SELECTION_SOURCE_DETERMINISTIC_RULE,
        "selection_rule": shadow_approval.OPERATIONAL_SELECTION_RULE,
        "eligible_for_live": manifest_fields.get("eligible_for_live"),
        "order_calls": manifest_fields.get("order_calls"),
        "fact_sheet_authority": {
            "mode": sheet_fields.get("mode"),
            "may_create_scenario": sheet_fields.get("may_create_scenario"),
            "may_place_order": sheet_fields.get("may_place_order"),
            "may_bypass_risk_gate": sheet_fields.get("may_bypass_risk_gate"),
        },
    }

    return {
        "watchlist": _params(
            "stockbot.scenario.watchlist:WatchlistPolicy",
            WatchlistPolicy(),
            registration_sources=list(REGISTRATION_SOURCES),
            note="score_cut=None 이면 점수 경로 비활성(등록 사유는 screener/maturation 태그).",
        ),
        "composition": {
            "source": "stockbot.surface.dashboard.portfolio_reader",
            "authority": pr.COMPOSITION_AUTHORITY,
            "slate_sector_cap": pr.COMPOSITION_SLATE_SECTOR_CAP,
            "slate_max_names": pr.COMPOSITION_SLATE_MAX_NAMES,
            "slate_scan_limit": pr.COMPOSITION_SLATE_SCAN_LIMIT,
            "defer_reasons": [pr.SLATE_DEFER_SECTOR_CAP, pr.SLATE_DEFER_MAX_NAMES],
            "near_cap_frac_of_cap": pr.COMPOSITION_NEAR_CAP_FRAC_OF_CAP,
            "sector_convention_pct": list(pr.COMPOSITION_SECTOR_CONVENTION_PCT),
            "evidence_axes": [
                pr.EVIDENCE_AXIS_VALUE, pr.EVIDENCE_AXIS_QUALITY, pr.EVIDENCE_AXIS_MOMENTUM,
                pr.EVIDENCE_AXIS_DEEP_VALUE, pr.EVIDENCE_AXIS_DEEP_QUALITY,
                pr.EVIDENCE_AXIS_SECTOR, pr.EVIDENCE_AXIS_EXTERNAL,
            ],
        },
        "trader_plan": {
            # 장전 섀도 선정 = 결정론 승인 계층, 데스크 수동 조언 = LLM. 두 계층을 한 절에 싣되
            # 출처를 나눠 적는다(어느 쪽이 진입 승인을 만드는지 화면에서 구분돼야 한다).
            "source": "stockbot.app.runtime.shadow_approval"
            " (선정) · stockbot.analysis.desk_trader_advisor (수동 조언)",
            "prompt_revision": advisor.PROMPT_REVISION,
            # 판정 어휘 = 수동 조언 LLM 이 후보마다 낼 수 있는 행동(_ACTIONS). 별칭 키를 만들지 않는다.
            "actions": sorted(advisor._ACTIONS),
            "stances": sorted(advisor._STANCES),
            "max_scenarios_per_sheet": advisor._MAX_SCENARIOS,
            # 권한 문구는 상수가 아니라 산출물 dict 리터럴에만 있다 — 소스에서 읽어 그대로 낸다.
            # 계층이 둘이라 나눠 싣는다: 승인 manifest(SHADOW_ONLY)와 조언 산출물(ADVISORY_ONLY).
            **_plan_authority,
            "private_sources": {
                "actions": "stockbot.analysis.desk_trader_advisor:_ACTIONS",
                "stances": "stockbot.analysis.desk_trader_advisor:_STANCES",
                "max_scenarios_per_sheet": "stockbot.analysis.desk_trader_advisor:_MAX_SCENARIOS",
            },
        },
    }


def _manage_ladder() -> dict[str, Any]:
    from stockbot.execution import us_shadow_book as us
    from stockbot.position.models import ManageParams

    kr = ManageParams()
    # US 는 같은 PositionManager 에 us_manage_params(kr) 프로파일을 주입해 관리한다 — 값 복사가
    # 아니라 같은 객체를 쓰므로 여기서는 그 프로파일이 KR 기본과 어느 필드에서 다른지(US 가 집행
    # 못 하는 축의 off)만 사실로 낸다.
    us_profile = us.us_manage_params(kr)
    kr_fields = _jsonable(kr)
    us_fields = _jsonable(us_profile)
    diverged = sorted(name for name, value in us_fields.items() if kr_fields.get(name) != value)
    return {
        "kr": _params("stockbot.position.models:ManageParams", kr),
        "us": _params(
            "stockbot.execution.us_shadow_book:us_manage_params",
            us_profile,
            position_states=[
                us.US_STATE_INITIAL_RISK, us.US_STATE_TP1_LOCKED, us.US_STATE_RUNNER,
            ],
            parity_with_kr=not diverged,
            diverged_fields=diverged,
            parity_note=(
                "US 관리 격자는 KR PositionManager 에 위임한다(사다리 판정 동일). diverged_fields 는 "
                "US 장부가 집행할 수 없어 끈 축(피라미딩·스윙 승격·재시나리오·전략 리맵)이다."
            ),
        ),
    }


def _us_scan() -> dict[str, Any]:
    from stockbot.strategies import us_scout
    from stockbot.strategies.us_catalog import US_STRATEGY_SEEDS
    from stockbot.strategies.us_intraday import UsIntradayThresholds
    from stockbot.strategies.us_scan import UsScanConfig
    from stockbot.strategies.us_scout import FAMILY_WEIGHTS, UsScoutThresholds

    seeds = [_jsonable(seed) for seed in US_STRATEGY_SEEDS]
    return {
        "thresholds": _params("stockbot.strategies.us_scout:UsScoutThresholds", UsScoutThresholds()),
        "family_weights": {
            "source": "stockbot.strategies.us_scout:FAMILY_WEIGHTS",
            "weights": _jsonable(FAMILY_WEIGHTS),
        },
        "scan_config": _params("stockbot.strategies.us_scan:UsScanConfig", UsScanConfig()),
        "momentum_window": {
            "source": "stockbot.strategies.us_scout",
            "window": us_scout._MOMENTUM_WINDOW,
            "skip": us_scout._MOMENTUM_SKIP,
            "lowvol_window": us_scout._LOWVOL_WINDOW,
            "rvol_baseline": us_scout._RVOL_BASELINE,
            "private_sources": {
                "window": "stockbot.strategies.us_scout:_MOMENTUM_WINDOW",
                "skip": "stockbot.strategies.us_scout:_MOMENTUM_SKIP",
                "lowvol_window": "stockbot.strategies.us_scout:_LOWVOL_WINDOW",
                "rvol_baseline": "stockbot.strategies.us_scout:_RVOL_BASELINE",
            },
        },
        # U-A(2026-09-05): 완료 일봉 단계의 장중 점수는 더 이상 고정 50.0 이 아니라 **일중
        # 잠재력 prior** 다. 고정값이던 시절 분봉 예산이 context_score(저변동 가중 포함) 순으로
        # 배분돼 저변동 상위만 1분봉을 받았고 S01/S04 임계 도달이 0 이었다.
        "intraday_prior": {
            "source": "stockbot.strategies.us_scout:score_cross_section (intraday=)",
            "kind": "cross_sectional_percentile_mean",
            "components": [
                "volume: rvol_20 percentile",
                "range: atr_pct_14 percentile (완료봉 Wilder ATR14 / 종가)",
                "impulse: |completed_return_pct| percentile "
                "(corporate-action 의심은 제외)",
            ],
            "component_weighting": "equal — UNMEASURED_PRIOR(세 축 상대 기여 표본 없음)",
            "absent_component": "중립 생략 + coverage shrink(관측 축 수/3)",
            "ranking_weight": _jsonable(FAMILY_WEIGHTS["intraday"]),
            "consumer": "stockbot.strategies.us_scan:_intraday_shortlist",
            "note": (
                "이 값은 장중 엣지의 주장이 아니라 **누구에게 분봉 예산을 줄지**의 사전순위다. "
                "랭킹 가중은 0이라 context/swing/event 점수와 최종 후보 순위를 바꾸지 않고, "
                "REGULAR 스캔에서 완성 KIS 1분봉이 도착하면 actual-open/time-adjusted-RVOL "
                "횡단면 점수로 교체된다."
            ),
        },
        "intraday_enrichment": {
            "source": "stockbot.strategies.us_intraday",
            "phase": "REGULAR",
            "thresholds": _params(
                "stockbot.strategies.us_intraday:UsIntradayThresholds",
                UsIntradayThresholds(),
            ),
            "complete_minutes_only": True,
            "opening_bar_required": True,
            "opening_window_minutes": 15,
            "provider": "kis_overseas_minute",
        },
        "strategy_seeds": {
            "source": "stockbot.strategies.us_catalog:US_STRATEGY_SEEDS",
            "total": len(US_STRATEGY_SEEDS),
            "active_count": sum(
                1 for seed in US_STRATEGY_SEEDS if seed.authority == "SHADOW_ELIGIBLE"
            ),
            "active_authority": "SHADOW_ELIGIBLE",
            "note": "실사용(섀도우 매칭)은 SHADOW_ELIGIBLE 시드만이다 — 나머지는 관측 전용.",
            "seeds": seeds,
        },
    }


def _us_screen() -> dict[str, Any]:
    from stockbot.learning import us_core_screen_forward as forward
    from stockbot.strategies.us_core_screen import UsCoreScreenParams

    return {
        "params": _params(
            "stockbot.strategies.us_core_screen:UsCoreScreenParams", UsCoreScreenParams(),
        ),
        "forward": {
            "source": "stockbot.learning.us_core_screen_forward:judgment_contract_terms",
            "schema": forward.US_CORE_SCREEN_FORWARD_SCHEMA,
            "horizons": list(forward.DEFAULT_HORIZONS),
            "score_layer": forward.SCORE_LAYER,
            "judgment_contract": _jsonable(forward.judgment_contract_terms()),
        },
    }


def _horizon_scoring() -> dict[str, Any]:
    import inspect

    from stockbot.analysis import horizon_scoring as hs

    tree = _tree(hs)
    grade_a_coverage = inspect.signature(hs._finalize).parameters["grade_a_coverage"].default
    axes_by_horizon = {
        "INTRADAY": _axis_weights(tree, "_intraday_axes"),
        "SWING": _axis_weights(tree, "_swing_axes"),
        "LONG_TERM": _axis_weights(tree, "_long_term_axes"),
    }
    minimum_coverage = _finalize_min_coverage(tree)
    return {
        "source": "stockbot.analysis.horizon_scoring",
        "schema": hs.SCHEMA_VERSION,
        "authority": hs.AUTHORITY,
        "aggregation_rule": "NO_CROSS_HORIZON_OVERALL_SCORE",
        "grades": {
            "a_min": hs._GRADE_A,
            "b_min": hs._GRADE_B,
            "grade_a_min_coverage": grade_a_coverage,
            "private_sources": {
                "a_min": "stockbot.analysis.horizon_scoring:_GRADE_A",
                "b_min": "stockbot.analysis.horizon_scoring:_GRADE_B",
                "grade_a_min_coverage": "stockbot.analysis.horizon_scoring:_finalize(grade_a_coverage=)",
            },
        },
        "statuses": [
            hs.STATUS_SCORED, hs.STATUS_INSUFFICIENT_DATA,
            hs.STATUS_BLOCKED, hs.STATUS_FUTURE_DATA_BLOCKED,
        ],
        "horizons": {
            horizon: {
                "axes": axes,
                "minimum_coverage": minimum_coverage.get(horizon),
            }
            for horizon, axes in axes_by_horizon.items()
        },
        "axes_source_kind": "function_local_literals_ast_extracted",
        "axes_note": (
            "축 가중은 모듈 상수가 아니라 각 지평 함수 안 ``_axis(score, weight, ...)`` 리터럴이다 — "
            "복붙하지 않고 소스를 읽어 낸다."
        ),
        "score_caps": _cap_vocabulary(tree, hs),
    }


_SECTIONS: tuple[tuple[str, Callable[[], dict[str, Any]]], ...] = (
    ("kr_scan", _kr_scan),
    ("kr_entry", _kr_entry),
    ("kr_screen", _kr_screen),
    ("external_context", _external_context),
    ("selection", _selection),
    ("manage_ladder", _manage_ladder),
    ("us_scan", _us_scan),
    ("us_screen", _us_screen),
    ("horizon_scoring", _horizon_scoring),
)

SECTION_KEYS: tuple[str, ...] = tuple(name for name, _ in _SECTIONS)


def _sections() -> dict[str, Any]:
    """서브트리 조립(프로세스당 1회) — 무거운 import 는 여기 안에서만 일어난다."""
    global _CACHE
    with _CACHE_LOCK:
        if _CACHE is None:
            _CACHE = {name: _safe(builder) for name, builder in _SECTIONS}
        return _CACHE


def build_desk_methodology(*, now: datetime | None = None) -> dict[str, Any]:
    """지도 해설이 읽는 방법론 계약 1건(read-only · 매 호출 독립 복사본)."""
    stamped = now or datetime.now(UTC)
    return {
        "schema": SCHEMA,
        "generated_at_utc": stamped.astimezone(UTC).isoformat(),
        **copy.deepcopy(_sections()),
    }


def reset_cache() -> None:
    """테스트 전용 — 조립 캐시를 비운다(런타임 호출부 없음)."""
    global _CACHE
    with _CACHE_LOCK:
        _CACHE = None


__all__ = ["SCHEMA", "SECTION_KEYS", "build_desk_methodology", "reset_cache"]
