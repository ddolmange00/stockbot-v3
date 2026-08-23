"""Runtime assembly of the external-context decision layer (DK-8 wiring).

Why this module exists
----------------------
``decision_feature_bundle``(PIT 피처 + authority firewall) · ``external_context_policy``(가중·필수
그룹 계약) · ``signal_scorecard_store``(불변 발행 + exact-session 정산)는 전부 구현돼 있었지만
**프로덕션 호출부가 0**이었다(테스트만). 이 모듈이 그 끊김을 닫는다: 이미 수집된 로컬 산출물을
정책 그룹별 증거로 어댑팅 → 심볼별 번들 → durable 영속 → 표면 섹션 → 스코어카드 발행.

2026-08-23 추가: 남아 있던 마지막 끊김(``external_context_judgment`` = 증거 결속 LLM 판단, 호출부 0)도
이 모듈이 닫는다 — :func:`produce_symbol_judgment` 가 durable 번들 1건을 로컬 Ollama 에 물어 판단을
만들고(호출자 = 워커 슬롯 ``desk-external-judgment``), :func:`store_symbol_judgments` 가 같은 durable
문서에 additive 로 남기며, 표면 행·스코어카드 **별도 레인**이 그것을 소비한다.

발명 금지 계약
--------------
* **표면 경로의 새 네트워크 콜 0.** export 경로(:func:`refresh_external_context_features`)의 입력은
  표면 export 가 이미 만든 섹션(=이미 수집된 로컬 파일)뿐이고 LLM 도 부르지 않는다. 판단은 워커
  슬롯이 **로컬 Ollama 1콜/심볼**로 따로 만들어 durable 에 남기고, export 는 그것을 승계만 한다.
* **방향은 읽을 수 있을 때만.** 그룹에 방향(부호)을 정직하게 읽을 수 있는 1차 필드가 없으면 그
  그룹은 증거 0(``UNAVAILABLE``)이고 사유를 :data:`GROUP_UNAVAILABLE_NOTES` 로 남긴다 — 점수를
  지어내지 않는다.
* **PIT = 도착시각.** 모든 증거 행의 ``received_at_utc`` 는 **우리가 그 사실을 수집한 시각**이며
  사건 시각(공시일·발표일)이 아니다. ``decision_feature_bundle._feature`` 가 도착시각만으로
  cutoff 를 판정하므로(사건 시각 폴백은 lookahead), 도착시각을 못 만드는 행은 증거가 아니다.
* **권한.** 정책의 ``authority`` 는 ``SHADOW_DECISION`` 이고 진입 경로는 이 산출물을 읽지 않는다.
  소비자는 표면 표시·분석 맥락·조언 LLM 입력뿐이다.

점수·신뢰도의 근거(§E — 새 수치는 근거를 각인한다)
-------------------------------------------------
아래 상수는 전부 **prior(출발점)** 이며 측정 대상이다. 측정 경로가 같은 배선 안에 있다:
:func:`record_scorecard_signals` 가 발행한 신호를 :func:`settle_external_context_signals` 가
5 세션 뒤 실제 종가로 정산한다. 표본이 쌓이기 전에는 어떤 상수도 "검증됐다"고 말하지 않는다.
"""
from __future__ import annotations

import hashlib
import json
import math
import sqlite3
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from trade.application.decision_feature_bundle import (
    DecisionFeatureBundle,
    build_decision_feature_bundle,
    bundle_from_dict,
    evaluate_eligibility,
)
from trade.application.external_context_judgment import (
    ExternalContextJudgment,
    apply_llm_judgment,
    validate_external_context_judgment,
)
from trade.application.external_context_policy import load_external_context_policy
from trade.application.filing_digest import (
    # 로컬 Ollama 호출 SSOT. 이 함수는 (model, messages, json_schema) → 응답 body 만 하는
    # 공시-무관 전송 계층이라 사본을 만들지 않고 그대로 쓴다(filing_digest 가
    # ``filing_intelligence._StructuralTextExtractor`` 를 쓰는 것과 같은 관례).
    _default_chat as _ollama_chat,
)
from trade.infra.signal_scorecard_store import (
    SignalScorecardSchemaError,
    SignalScorecardStore,
)
from trade.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL
from trade.shared.paths import (
    external_context_bundles_path,
    external_context_policy_path,
    market_ohlcv_cache_dir,
    signal_scorecard_path,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger
from trade.shared.utils.text_hygiene import injection_reason
from trade.shared.utils.time_utils import market_trading_date
from trade.strategy.signals.flow_signals.supply_flow import (
    InvestorFlowDay,
    SupplyFlowParams,
    compute_supply_flow_signal,
)

log = get_logger(__name__)

FEATURES_SCHEMA = "external_context_features.v1"
BUNDLES_SCHEMA = "external_context_bundles.v1"
SCORECARD_SECTION_SCHEMA = "signal_scorecard.v1"
JUDGMENT_SCHEMA = "external_context_judgment.v1"
JUDGMENT_PROMPT_REVISION = "external_context_judgment.v1"
# 전송 실패(모델 판단이 아닌 것)의 사유 접두사 — filing_digest 와 같은 규율. 호출자가 "모델이
# 기권했다"와 "로컬 LLM 이 꺼져 있었다"를 구분해 후자만 다음 주기에 다시 시도한다.
JUDGMENT_TRANSPORT_PREFIX = "llm_call_failed:"
# 판단 가산 점수로 발행한 신호의 policy_version 네임스페이스. 결정적 신호와 **같은 원장에 섞이면**
# 적중률이 합쳐져 LLM 의 증분가치를 영원히 못 잰다(§G) — 접미사로 분리해 따로 집계한다.
LLM_POLICY_VERSION_SUFFIX = "+llm"

# ── 측정 계약(사전 고정 · 원칙 E) ─────────────────────────────────────────────────────
# 결과를 보기 전에 고정한다: 발행 신호는 **5 거래일 뒤 종가**로 판정한다. 5 세션인 이유 = 이 층의
# 입력(수급 streak·공시·파생 포지셔닝)이 일 단위 관측이라 인트라데이 지평은 측정 불가이고, 국내
# 수급 streak 연구가 보는 주 단위 창의 하한이 1주(=5 거래일)다. **출발점이며 측정 후 보정한다.**
SIGNAL_HORIZON_SESSIONS = 5

# 수급(flow) — 부호 있는 combined streak 를 streak_cap 으로 정규화한다. cap 은 기존 SSOT
# (:class:`SupplyFlowParams`.streak_cap = 5)를 그대로 쓴다: 이 층이 자기 상한을 따로 만들면
# 스캔 층과 다른 "긴 streak" 정의가 두 벌 생긴다.
_FLOW_PARAMS = SupplyFlowParams()
# 신뢰도 = min(관측일수/20, 1) × 0.6. 20 일 = 정책이 요구하는 z-score 창과 같은 관측 길이이고
# (DK-1 수급 근본수리에서 확정한 20 일 창), 0.6 상한은 "가장 직접적인 그룹이지만 단일 소스(KIS
# 투자자별 순매수)이고 아직 표본 0"이라는 사실의 정직한 천장이다.
_FLOW_CONFIDENCE_FULL_DAYS = 20
_FLOW_CONFIDENCE_CEILING = 0.6

# 지분(ownership) — 방향은 신고 수량 변화의 **부호**만 쓴다. 1 주 매수와 100 만 주 매수를 같은
# ±1 로 읽는 대신 크기를 지어내지 않는 선택이며, 크기는 그룹 안 여러 사건의 합의(가중 평균)로
# 자연히 나타난다. 신뢰도가 0.5 미만인 이유 = 공시는 거래일 뒤에 도착하고(보고 지연) 이 저장소에
# 이 신호의 적중률 측정치가 아직 0 건이다.
_OWNERSHIP_CONFIDENCE_INSIDER = 0.4      # 내부자(임원·주요주주) 본인 계좌 변동 = 가장 직접적
_OWNERSHIP_CONFIDENCE_MAJOR_HOLDER = 0.3  # 5% 대량보유 보고 = 지분 변동이지만 목적이 다양
_OWNERSHIP_MAX_EVENTS_PER_KIND = 8        # 종류별 최신 N 건(프롬프트·CPU 예산 · 최신성 선택 규칙)

# 파생 포지셔닝(derivative_positioning) — 고래 프록시의 **순노출 변화**를 순노출 크기로 정규화한다.
# 기준(net)이 0 이면 비율이 정의되지 않으므로 부호만 쓰고 크기는 보수 상수로 둔다.
_DERIVATIVE_SIGN_ONLY_SCORE = 0.3
# 0.3 = 이 그룹의 구조적 한계(원주가 아닌 연동 perp · 지갑 수 한 자리 · KR 수익률과의 매핑 미검증)를
# 반영한 낮은 천장. 정책 가중(0.10)과 곱해져 총합에서 3% 를 넘지 못한다.
_DERIVATIVE_CONFIDENCE = 0.3

# 거시(macro) — 발표 자체가 아니라 **관측된 시장 반응 확인**(``confirmation``)만 방향으로 쓴다.
# 서프라이즈 부호를 정책 전달경로로 번역하는 것은 이 층이 검증하지 않은 가정이라 쓰지 않는다.
_MACRO_CONFIRMATION_SCORE = {"CONFIRMED_RISK_ON": 1.0, "CONFIRMED_RISK_OFF": -1.0}
# 0.35 = 미국 발표의 확인 반응이 KR 개별 종목까지 오는 경로가 간접적(2년물·달러 → 나스닥 → 외국인
# 수급)이라는 사실의 반영. 그룹 자체는 전 종목 공통 값이므로 종목 선별력이 아니라 레짐 배경이다.
_MACRO_CONFIDENCE = 0.35

# 방향을 읽을 1차 필드가 **없는** 그룹의 사유. 침묵하지 않고 그룹별 사유를 표면·번들에 싣는다.
GROUP_UNAVAILABLE_NOTES = {
    "policy": (
        "NO_DIRECTIONAL_POLICY_PRODUCER: 정책 방향(완화/긴축)을 부호로 내는 생산자가 없다 — "
        "macro_release_analysis 는 발표 서프라이즈이고 public_figure 해석은 decision_use=CONTEXT_ONLY 다"
    ),
    "linked_assets": (
        "NO_DIRECTION_CONTRACT: linked_ideas 의 zscore 는 스프레드 **발산 크기**이고 "
        "평균회귀/모멘텀 중 어느 방향으로 읽을지가 registry 에 등록돼 있지 않다"
    ),
    "public_figures": (
        "SOURCE_DECLARES_CONTEXT_ONLY: public_figure 해석은 positive_case 와 risk_case 를 함께 내고 "
        "decision_use=CONTEXT_ONLY 로 자기 권한을 선언한다 — 방향 필드가 없다"
    ),
}


# ── 작은 도우미 ────────────────────────────────────────────────────────────────────────
def _finite(value: object) -> float | None:
    try:
        result = float(value)  # type: ignore[arg-type]
    except (TypeError, ValueError):
        return None
    return result if math.isfinite(result) else None


def _clamp(value: float, low: float = -1.0, high: float = 1.0) -> float:
    return max(low, min(high, value))


def _iso_or_none(value: object) -> str | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return text


def _symbol_of(row: object) -> str:
    if not isinstance(row, Mapping):
        return ""
    return str(row.get("symbol") or "").strip().upper()


def _rows(section: object, key: str) -> list[Mapping[str, Any]]:
    if not isinstance(section, Mapping):
        return []
    rows = section.get(key)
    if not isinstance(rows, list):
        return []
    return [row for row in rows if isinstance(row, Mapping)]


# ── 증거 어댑터 ────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class SymbolEvidence:
    """한 심볼의 그룹별 증거 행 + 증거를 못 만든 그룹의 사유."""

    sources: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    notes: dict[str, str] = field(default_factory=dict)


@dataclass(frozen=True)
class ExternalEvidenceIndex:
    """섹션 전수를 한 번만 훑어 만든 심볼 색인(종목마다 섹션을 다시 스캔하지 않는다)."""

    analysis_by_symbol: dict[str, Mapping[str, Any]]
    market_by_symbol: dict[str, str]
    proxy_by_symbol: dict[str, Mapping[str, Any]]
    macro_rows: tuple[Mapping[str, Any], ...]
    price_by_symbol: dict[str, tuple[float, str]]


def build_evidence_index(sections: Mapping[str, Any]) -> ExternalEvidenceIndex:
    """섹션 묶음 → 심볼 색인. 입력은 표면 스냅샷(또는 조립 중의 섹션 dict) 그대로다."""
    analysis_by_symbol: dict[str, Mapping[str, Any]] = {}
    market_by_symbol: dict[str, str] = {}
    for item in _rows(sections.get("company_analysis"), "items"):
        symbol = _symbol_of(item)
        full = item.get("full")
        if not symbol or not isinstance(full, Mapping):
            continue
        analysis_by_symbol[symbol] = full
        market = str(item.get("market") or "").strip().upper()
        if market:
            market_by_symbol[symbol] = market

    proxy_by_symbol: dict[str, Mapping[str, Any]] = {}
    for row in _rows(sections.get("stock_ownership_radar"), "rows"):
        symbol = _symbol_of(row)
        proxy = row.get("derivative_proxy")
        if not symbol or not isinstance(proxy, Mapping):
            continue
        proxy_by_symbol[symbol] = {
            **proxy,
            "proxy_status": row.get("proxy_status"),
            "proxy_as_of": row.get("proxy_as_of"),
        }

    # 거시는 종목이 없는 **시장 공통** 증거다(전 심볼에 같은 행이 들어간다).
    macro_rows = tuple(_rows(sections.get("macro_release_analysis"), "rows"))

    price_by_symbol: dict[str, tuple[float, str]] = {}
    for section_key, row_key in (
        ("watchlist", "rows"), ("positions", "rows"),
        ("candidates", "items"), ("candidates", "top"),
    ):
        for row in _rows(sections.get(section_key), row_key):
            symbol = _symbol_of(row)
            price = _finite(row.get("current_price"))
            as_of = _iso_or_none(row.get("current_price_asof"))
            if not symbol or symbol in price_by_symbol or price is None or price <= 0:
                continue
            if as_of is None:
                continue  # 관측시각 없는 값은 "실관측 현재가"가 아니다(기록 스킵 사유로 남는다)
            price_by_symbol[symbol] = (price, as_of)
    return ExternalEvidenceIndex(
        analysis_by_symbol=analysis_by_symbol,
        market_by_symbol=market_by_symbol,
        proxy_by_symbol=proxy_by_symbol,
        macro_rows=macro_rows,
        price_by_symbol=price_by_symbol,
    )


def _flow_days(flow: Mapping[str, Any]) -> tuple[list[InvestorFlowDay], str] | None:
    """``investor_flow.rows`` → (오름차순 InvestorFlowDay, basis). 단위 혼합이면 ``None``.

    한 시계열에 순매수 **대금**과 **수량**을 섞으면 streak/가속 판정이 스케일 점프로 오염되므로
    (supply_flow 모듈 계약), 전 행이 같은 축을 가질 때만 그 축으로 만든다. 대금 우선인 이유 =
    라이브 스캔 어댑터가 이미 ``frgn/orgn_ntby_tr_pbmn``(순매수 대금)을 쓴다.
    """
    rows = [row for row in (flow.get("rows") or []) if isinstance(row, Mapping)]
    if not rows:
        return None
    for basis, foreign_key, inst_key in (
        ("value", "foreign_net_value", "institution_net_value"),
        ("qty", "foreign_net_qty", "institution_net_qty"),
    ):
        days: list[InvestorFlowDay] = []
        for row in rows:
            date = str(row.get("date") or "").strip()
            foreign = _finite(row.get(foreign_key))
            inst = _finite(row.get(inst_key))
            if not date or foreign is None or inst is None:
                days = []
                break
            days.append(InvestorFlowDay(date=date, foreign_net=foreign, inst_net=inst))
        if days:
            return days, basis
    return None


def _flow_evidence(full: Mapping[str, Any], symbol: str) -> tuple[list[dict[str, Any]], str | None]:
    flow = full.get("investor_flow")
    if not isinstance(flow, Mapping):
        return [], "NO_INVESTOR_FLOW_SECTION: 저장된 분석에 일별 수급 시계열이 없다"
    received = _iso_or_none(flow.get("as_of"))
    if received is None:
        return [], "RECEIVED_AT_MISSING: investor_flow.as_of(수집 PIT)가 없다"
    built = _flow_days(flow)
    if built is None:
        return [], "FLOW_ROWS_UNUSABLE: 전 행이 같은 축(대금 또는 수량)을 갖지 않는다"
    days, basis = built
    buy = compute_supply_flow_signal(days, _FLOW_PARAMS)
    # 매도 streak 는 부호를 뒤집은 같은 순수 함수로 구한다(판정 규칙 1벌 — SSOT 재사용).
    sell = compute_supply_flow_signal(
        [
            InvestorFlowDay(date=day.date, foreign_net=-day.foreign_net, inst_net=-day.inst_net)
            for day in days
        ],
        _FLOW_PARAMS,
    )
    # 두 streak 은 상호배타다(같은 날 외인·기관이 동시에 순매수이면서 순매도일 수 없다).
    signed_streak = buy.combined_streak - sell.combined_streak
    score = _clamp(signed_streak / _FLOW_PARAMS.streak_cap)
    confidence = round(
        min(len(days) / _FLOW_CONFIDENCE_FULL_DAYS, 1.0) * _FLOW_CONFIDENCE_CEILING, 10
    )
    if confidence <= 0:
        return [], "FLOW_CONFIDENCE_ZERO: 관측일 0"
    return [{
        "evidence_id": f"flow:{symbol}:{days[-1].date}:{basis}",
        "symbol": symbol,
        "received_at_utc": received,
        "as_of_utc": received,
        "status": "OBSERVED",
        "score": score,
        "confidence": confidence,
        "combined_streak_signed": signed_streak,
        "observed_days": len(days),
        "basis": basis,
        "source": str(flow.get("source") or ""),
    }], None


def _ownership_evidence(
    full: Mapping[str, Any], symbol: str
) -> tuple[list[dict[str, Any]], str | None]:
    governance = full.get("governance")
    if not isinstance(governance, Mapping):
        return [], "NO_GOVERNANCE_SECTION: 저장된 분석에 지분·자본거래 이벤트가 없다"
    received = _iso_or_none(governance.get("as_of")) or _iso_or_none(full.get("pit_cutoff"))
    if received is None:
        return [], "RECEIVED_AT_MISSING: governance.as_of/pit_cutoff(수집 PIT)가 없다"
    rows: list[dict[str, Any]] = []
    for kind, key, confidence in (
        ("insider", "insider_trades", _OWNERSHIP_CONFIDENCE_INSIDER),
        ("major_holder", "major_holders", _OWNERSHIP_CONFIDENCE_MAJOR_HOLDER),
    ):
        events = [row for row in (governance.get(key) or []) if isinstance(row, Mapping)]
        events.sort(key=lambda row: str(row.get("filed_date") or ""), reverse=True)
        for index, event in enumerate(events[:_OWNERSHIP_MAX_EVENTS_PER_KIND]):
            change = _finite(event.get("shares_change"))
            if change is None or change == 0:
                continue  # 방향 없음 = 증거 아님(0 을 중립 관측으로 승격하지 않는다)
            receipt = str(event.get("receipt_no") or "").strip() or f"idx{index}"
            rows.append({
                "evidence_id": f"{kind}:{symbol}:{receipt}:{index}",
                "symbol": symbol,
                "received_at_utc": received,
                "as_of_utc": _iso_or_none(event.get("filed_date")) or received,
                "status": "OBSERVED",
                "score": 1.0 if change > 0 else -1.0,
                "confidence": confidence,
                "event_kind": kind,
                "filed_date": event.get("filed_date"),
                "shares_change": change,
            })
    if not rows:
        # 자기주식(treasury) 이벤트는 의도적으로 제외한다: 실측 행의 다수가 RSU 교부·보수 지급 같은
        # 비-시장 처분이라 DISPOSAL 을 매도 방향으로 읽으면 거짓 신호가 된다.
        return [], "NO_SIGNED_OWNERSHIP_EVENT: 부호 있는 지분 변동(내부자·5% 보고)이 없다"
    return rows, None


def _derivative_evidence(
    proxy: Mapping[str, Any] | None, symbol: str
) -> tuple[list[dict[str, Any]], str | None]:
    if proxy is None:
        return [], "NO_DERIVATIVE_PROXY: 등록 종목 레이더에 파생 프록시 행이 없다"
    delta = _finite(proxy.get("delta_net_notional_usd"))
    if delta is None:
        # 직전 관측이 없으면 provider 가 delta 를 None 으로 낸다(정직화 완료) — 변화량 없이
        # 방향을 만들 수 없으므로 증거 0.
        return [], "DERIVATIVE_DELTA_UNAVAILABLE: 직전 관측이 없어 순노출 변화가 없다"
    received = _iso_or_none(proxy.get("as_of")) or _iso_or_none(proxy.get("proxy_as_of"))
    if received is None:
        return [], "RECEIVED_AT_MISSING: 파생 프록시 관측시각이 없다"
    net = _finite(proxy.get("net_notional_usd"))
    if net is not None and abs(net) > 0:
        score = _clamp(delta / abs(net))
        basis = "delta_over_abs_net"
    elif delta == 0:
        score, basis = 0.0, "sign_only"
    else:
        score = _DERIVATIVE_SIGN_ONLY_SCORE if delta > 0 else -_DERIVATIVE_SIGN_ONLY_SCORE
        basis = "sign_only"
    return [{
        "evidence_id": f"derivative:{symbol}:{received}",
        "symbol": symbol,
        "received_at_utc": received,
        "as_of_utc": received,
        # 파생 소스의 수집 상태를 그대로 전파한다 — UNAVAILABLE/ERROR 사이클의 잔여 행은
        # 번들 게이트가 EVIDENCE_UNUSABLE 로 거른다(행 단위 재승격 금지).
        "status": str(proxy.get("proxy_status") or "OBSERVED"),
        "score": score,
        "confidence": _DERIVATIVE_CONFIDENCE,
        "score_basis": basis,
        "delta_net_notional_usd": delta,
        "net_notional_usd": net,
        "source_type": proxy.get("source_type"),
    }], None


def _macro_evidence(
    macro_rows: Sequence[Mapping[str, Any]],
) -> tuple[list[dict[str, Any]], str | None]:
    rows: list[dict[str, Any]] = []
    missing_arrival = 0
    unconfirmed = 0
    for event in macro_rows:
        received = _iso_or_none(event.get("received_at_utc"))
        if received is None:
            missing_arrival += 1
            continue
        score = _MACRO_CONFIRMATION_SCORE.get(str(event.get("confirmation") or ""))
        if score is None:
            unconfirmed += 1
            continue
        event_id = str(event.get("event_id") or "").strip()
        if not event_id:
            continue
        rows.append({
            "evidence_id": f"macro:{event_id}",
            "received_at_utc": received,
            "as_of_utc": received,
            "status": "OBSERVED",
            "score": score,
            "confidence": _MACRO_CONFIDENCE,
            "confirmation": event.get("confirmation"),
            "kind": event.get("kind"),
        })
    if rows:
        return rows, None
    if missing_arrival:
        return [], f"RECEIVED_AT_MISSING: 수집시각 없는 발표 {missing_arrival}건"
    if unconfirmed:
        return [], (
            f"NO_CONFIRMED_REACTION: 관측 반응이 확인(RISK_ON/RISK_OFF)되지 않은 발표 {unconfirmed}건"
        )
    return [], "NO_MACRO_RELEASE_ROWS: 공식 발표 PIT 행이 없다"


def build_symbol_evidence_sources(
    index: ExternalEvidenceIndex,
    *,
    symbol: str,
    policy: Mapping[str, Any],
) -> SymbolEvidence:
    """한 심볼의 정책 그룹별 증거 행(기존 산출물 판독만 · 네트워크 0 · 날조 0)."""
    normalized = symbol.strip().upper()
    sources: dict[str, list[dict[str, Any]]] = {}
    notes: dict[str, str] = {}
    full = index.analysis_by_symbol.get(normalized)
    for group in policy["groups"]:
        if group in GROUP_UNAVAILABLE_NOTES:
            sources[group] = []
            notes[group] = GROUP_UNAVAILABLE_NOTES[group]
            continue
        if group == "flow":
            rows, note = (
                _flow_evidence(full, normalized) if full is not None
                else ([], "NO_COMPANY_ANALYSIS: 저장된 종목분석이 없다")
            )
        elif group == "ownership":
            rows, note = (
                _ownership_evidence(full, normalized) if full is not None
                else ([], "NO_COMPANY_ANALYSIS: 저장된 종목분석이 없다")
            )
        elif group == "derivative_positioning":
            rows, note = _derivative_evidence(index.proxy_by_symbol.get(normalized), normalized)
        elif group == "macro":
            rows, note = _macro_evidence(index.macro_rows)
        else:
            # 정책에 새 그룹이 추가되면 조용히 빈 그룹으로 통과시키지 않는다 — 어댑터 부재를 말한다.
            rows, note = [], f"NO_ADAPTER: '{group}' 그룹의 증거 어댑터가 없다"
        sources[group] = rows
        if note:
            notes[group] = note
    return SymbolEvidence(sources=sources, notes=notes)


# ── 번들 조립 ─────────────────────────────────────────────────────────────────────────
def load_policy(path: str | Path | None = None) -> dict[str, Any]:
    """런타임의 **유일한** 외부 컨텍스트 정책 로드 지점(``config/external_context_policy.json``)."""
    return load_external_context_policy(path or external_context_policy_path())


def resolve_context_symbols(sections: Mapping[str, Any]) -> list[str]:
    """번들 대상 = 워치리스트 + 오늘 후보 + 현재 포지션(외부 보유 lane 포함)의 합집합."""
    symbols: list[str] = []
    seen: set[str] = set()
    for section_key, row_key in (
        ("watchlist", "rows"),
        ("candidates", "items"),
        ("candidates", "top"),
        ("positions", "rows"),
    ):
        for row in _rows(sections.get(section_key), row_key):
            symbol = _symbol_of(row)
            if symbol and symbol not in seen:
                seen.add(symbol)
                symbols.append(symbol)
    lanes = (sections.get("positions") or {}).get("lanes") if isinstance(
        sections.get("positions"), Mapping
    ) else None
    if isinstance(lanes, Mapping):
        for lane in lanes.values():
            for row in _rows(lane, "items"):
                symbol = _symbol_of(row)
                if symbol and symbol not in seen:
                    seen.add(symbol)
                    symbols.append(symbol)
    return sorted(symbols)


def build_external_context_bundles(
    sections: Mapping[str, Any],
    symbols: Iterable[str] | None = None,
    *,
    now: datetime,
    policy: Mapping[str, Any],
    index: ExternalEvidenceIndex | None = None,
) -> dict[str, Any]:
    """심볼별 PIT 번들 문서(순수 함수 · IO 0). ``symbols`` 미지정이면 섹션에서 대상을 고른다."""
    index = index if index is not None else build_evidence_index(sections)
    targets = (
        sorted({str(symbol).strip().upper() for symbol in symbols if str(symbol).strip()})
        if symbols is not None
        else resolve_context_symbols(sections)
    )
    cutoff = now.astimezone(UTC).isoformat()
    entries: dict[str, Any] = {}
    for symbol in targets:
        market = index.market_by_symbol.get(symbol, "KR")
        evidence = build_symbol_evidence_sources(index, symbol=symbol, policy=policy)
        bundle = build_decision_feature_bundle(
            symbol=symbol,
            market=market,
            pit_cutoff=cutoff,
            sources=evidence.sources,
            policy=policy,
        )
        entries[symbol] = {
            "market": market,
            "bundle": bundle.to_dict(),
            "evidence_ids": sorted({
                evidence_id
                for feature in bundle.features.values()
                for evidence_id in feature.evidence_ids
            }),
            "group_notes": dict(sorted(evidence.notes.items())),
            # 권한 판정은 번들 계약이 소유한다 — 이 층이 "쓸 수 있다"를 따로 계산하지 않는다.
            "reason_codes": list(evaluate_eligibility(bundle).reason_codes),
        }
    return {
        "schema": BUNDLES_SCHEMA,
        "generated_at_utc": cutoff,
        "pit_cutoff_utc": cutoff,
        "policy_version": str(policy["version"]),
        "authority": str(policy["authority"]),
        "symbols": entries,
    }


def _bundle_from_entry(entry: Mapping[str, Any]) -> Mapping[str, Any] | None:
    bundle = entry.get("bundle")
    return bundle if isinstance(bundle, Mapping) else None


def build_features_section(doc: Mapping[str, Any]) -> dict[str, Any]:
    """번들 문서 → 표면 섹션(``external_context_features.v1``)."""
    rows: list[dict[str, Any]] = []
    for symbol, entry in sorted((doc.get("symbols") or {}).items()):
        if not isinstance(entry, Mapping):
            continue
        bundle = _bundle_from_entry(entry)
        if bundle is None:
            continue
        features = bundle.get("features") or {}
        notes = entry.get("group_notes") or {}
        groups: dict[str, Any] = {}
        for name, feature in sorted(features.items()):
            if not isinstance(feature, Mapping):
                continue
            reason_codes = list(feature.get("reason_codes") or [])
            note = notes.get(name) if isinstance(notes, Mapping) else None
            if isinstance(note, str) and note:
                reason_codes.append(note)
            groups[name] = {
                "score": feature.get("score"),
                "confidence": feature.get("confidence"),
                "status": feature.get("status"),
                "reason_codes": reason_codes,
            }
        judgment = symbol_judgment(entry)
        rows.append({
            "symbol": symbol,
            "market": entry.get("market"),
            "bundle_id": bundle.get("bundle_id"),
            "pit_cutoff_utc": bundle.get("pit_cutoff_utc"),
            "aggregate_score": bundle.get("aggregate_score"),
            "coverage": bundle.get("coverage"),
            "quality_status": bundle.get("quality_status"),
            "groups": groups,
            "evidence_count": len(entry.get("evidence_ids") or []),
            "reason_codes": list(entry.get("reason_codes") or []),
            # LLM 판단 투영(additive · 섹션 스키마 v1 유지). 판단이 없으면 PENDING 이고 점수는
            # 결정적 집계 그대로다 — 없는 판단을 중립(0 델타)으로 위장하지 않는다.
            "judgment_status": (
                str(judgment.get("status") or "ABSTAINED") if judgment is not None else "PENDING"
            ),
            "judged_delta": judgment.get("applied_score_delta") if judgment is not None else None,
            "judged_applied_score": (
                judgment.get("score_with_llm") if judgment is not None else None
            ),
            "clamped": bool(judgment.get("clamped")) if judgment is not None else None,
            "judgment_reason": (
                judgment.get("abstain_reason") if judgment is not None else None
            ),
            "judgment_thesis": judgment.get("thesis") if judgment is not None else None,
            "judgment_counter_case": (
                judgment.get("counter_case") if judgment is not None else None
            ),
            "judgment_evidence_ids": (
                list(judgment.get("evidence_ids") or []) if judgment is not None else []
            ),
        })
    return {
        "schema": FEATURES_SCHEMA,
        "status": "OBSERVED" if rows else "EMPTY",
        "as_of": doc.get("generated_at_utc"),
        "policy_version": doc.get("policy_version"),
        "authority": doc.get("authority"),
        "rows": rows,
        "blank_reason": None if rows else "외부 컨텍스트 번들 대상 종목이 없습니다.",
        "error": None,
    }


def _features_error_section(reason: str, *, as_of: str) -> dict[str, Any]:
    return {
        "schema": FEATURES_SCHEMA,
        "status": "BROKEN",
        "as_of": as_of,
        "policy_version": None,
        "authority": None,
        "rows": [],
        "blank_reason": None,
        "error": reason[:300],
        # 계약 키는 실패 경로에서도 사라지지 않는다(소비자가 존재 여부로 분기하지 않게).
        "durable_status": "NOT_ATTEMPTED",
    }


# ── 스코어카드 발행 ────────────────────────────────────────────────────────────────────
def _session_key(now: datetime) -> str:
    return market_trading_date("KR", now).replace("-", "")


# XKRX 캘린더는 첫 구성이 세션 테이블 계산(수 초)이라 **프로세스당 1회만** 만들고 재사용한다
# (surface_export 의 같은 관례). ``_built`` 플래그가 "아직 안 만듦"과 "만들었는데 미가용(None)"을
# 구분해, 패키지가 없는 환경에서 매 export 마다 재시도하지 않는다.
_kr_calendar: Any = None
_kr_calendar_built = False


def _kr_calendar_or_none() -> Any:
    global _kr_calendar, _kr_calendar_built
    if not _kr_calendar_built:
        from trade.shared.kr_calendar import xkrx_calendar_or_none

        _kr_calendar = xkrx_calendar_or_none()
        _kr_calendar_built = True
    return _kr_calendar


def _is_issuable_session(session: str) -> bool:
    """발행 가능한 KR 거래일인가.

    휴장일에 발행하면 그 세션 키가 **거래일 캘린더에 없어** 정산기가 영원히
    ``ISSUED_SESSION_NOT_IN_CALENDAR`` 로 남긴다(2026-08-23 일요일 실측에서 적발). 게다가 장이
    닫힌 날의 mark 는 직전 종가라 새 정보가 없다 — 그래서 거래일에만 발행한다.
    캘린더 미가용(패키지 부재)이면 저장소 표준 폴백인 요일 판정을 쓴다: 공휴일을 놓칠 수 있고
    그런 행은 정산 리포트의 ``ISSUED_SESSION_NOT_IN_CALENDAR`` 로 드러난다(숨기지 않는다).
    """
    calendar = _kr_calendar_or_none()
    if calendar is None:
        return datetime.strptime(session, "%Y%m%d").weekday() < 5
    try:
        return bool(calendar.is_open_day(session))
    except Exception:  # 캘린더 판정 실패 = 모름 → 요일 폴백(발행을 조용히 멈추지 않는다)
        return datetime.strptime(session, "%Y%m%d").weekday() < 5


def record_scorecard_signals(
    doc: Mapping[str, Any],
    *,
    index: ExternalEvidenceIndex,
    learning_dir: str | Path | None,
    now: datetime,
) -> dict[str, Any]:
    """발행 세션당 심볼 1건씩 불변 신호를 기록한다(같은 세션 재실행 = no-op).

    기록 조건 = ⓪KR 거래일(:func:`_is_issuable_session`) ①aggregate_score 존재 ②50 이 아님
    (50 = 방향 없음) ③**실관측 현재가**가 있음. 하나라도 없으면 기록하지 않고 사유를 센다 —
    없는 값을 채워 표본을 만들지 않는다.

    레인은 둘이다: **결정적**(정책 집계 점수)과 **판단 가산**(LLM 델타 반영 점수). 후자는
    ``<policy_version>+llm`` 네임스페이스로 따로 발행돼 적중률이 섞이지 않는다 — LLM 의 증분가치는
    같은 원장에 합쳐 놓으면 영원히 측정할 수 없다(§G). 방향 산출 규칙(50 기준 LONG/SHORT)과 기준가·
    지평은 두 레인이 동일해 **점수 축만 다른 대조**가 된다.
    """
    session = _session_key(now)
    prior = doc.get("scorecard")
    already: set[str] = set()
    if isinstance(prior, Mapping) and prior.get("session") == session:
        already = {str(value) for value in (prior.get("recorded") or [])}
    journal_rows = list(_journal_rows(doc))
    recorded: list[str] = sorted(already)
    skipped: dict[str, int] = {}
    if not _is_issuable_session(session):
        return {
            "session": session,
            "recorded": [],
            "skipped": {"NON_TRADING_SESSION": len(doc.get("symbols") or {})},
            "horizon_sessions": SIGNAL_HORIZON_SESSIONS,
            "journal_rows": _trim_journal(journal_rows),
        }
    policy_version = str(doc.get("policy_version") or "")
    llm_version = llm_policy_version(policy_version)
    store: SignalScorecardStore | None = None
    store_unavailable = False
    for symbol, entry in sorted((doc.get("symbols") or {}).items()):
        if store_unavailable:
            break
        if not isinstance(entry, Mapping):
            continue
        bundle = _bundle_from_entry(entry)
        if bundle is None:
            continue
        aggregate = _finite(bundle.get("aggregate_score"))
        judgment = symbol_judgment(entry)
        judged = (
            _finite(judgment.get("score_with_llm"))
            if judgment is not None and judgment.get("status") == "JUDGED"
            else None
        )
        observed = index.price_by_symbol.get(symbol)
        market = str(entry.get("market") or "KR")
        for prefix, version, score, missing_reason, extra in (
            (
                "",
                policy_version,
                aggregate,
                "NO_AGGREGATE_SCORE",
                {},
            ),
            (
                "LLM_",
                llm_version,
                judged,
                "NO_JUDGED_SCORE",
                {} if judgment is None else {
                    "judgment_score_delta": judgment.get("applied_score_delta"),
                    "judgment_confidence": judgment.get("confidence"),
                    "judgment_model": judgment.get("model"),
                    "judgment_prompt_revision": judgment.get("prompt_revision"),
                    "judgment_clamped": bool(judgment.get("clamped")),
                },
            ),
        ):
            signal_id = f"ectx:{version}:{symbol}:{session}"
            if signal_id in already:
                continue
            if score is None:
                key = f"{prefix}{missing_reason}"
                skipped[key] = skipped.get(key, 0) + 1
                continue
            if score == 50.0:
                key = f"{prefix}NEUTRAL_AGGREGATE"
                skipped[key] = skipped.get(key, 0) + 1
                continue
            if observed is None:
                key = f"{prefix}NO_OBSERVED_PRICE"
                skipped[key] = skipped.get(key, 0) + 1
                continue
            price, price_as_of = observed
            direction = "LONG" if score > 50.0 else "SHORT"
            if store is None:
                try:
                    store = SignalScorecardStore(signal_scorecard_path(learning_dir))
                except (SignalScorecardSchemaError, OSError, sqlite3.Error) as exc:
                    log.warning(
                        "signal_scorecard_unavailable",
                        extra={"error": type(exc).__name__, "detail": str(exc)[:200]},
                    )
                    skipped["STORE_UNAVAILABLE"] = skipped.get("STORE_UNAVAILABLE", 0) + 1
                    store_unavailable = True
                    break
            try:
                if store.get(signal_id) is not None:
                    recorded.append(signal_id)
                    continue
                store.record_signal(
                    signal_id=signal_id,
                    symbol=symbol,
                    market=market,
                    issued_session=session,
                    direction=direction,
                    reference_price=price,
                    horizon_sessions=SIGNAL_HORIZON_SESSIONS,
                    policy_version=version,
                    bundle_id=str(bundle.get("bundle_id") or ""),
                    aggregate_score=score,
                    coverage=bundle.get("coverage"),
                    quality_status=bundle.get("quality_status"),
                    reference_price_as_of=price_as_of,
                    **extra,
                )
            except (ValueError, OSError, sqlite3.Error) as exc:
                # 같은 signal_id 로 다른 payload = 다른 writer 가 이미 오늘치를 남겼다는 뜻이다.
                # 덮어쓰지 않고 사실만 센다(불변 원장). sqlite3.Error(잠금·파일 문제)도 기록 1건
                # 결손으로 격리한다 — 피처 섹션 전체를 BROKEN 으로 태우지 않는다(감사 S3-5).
                skipped["RECORD_CONFLICT"] = skipped.get("RECORD_CONFLICT", 0) + 1
                log.info(
                    "signal_scorecard_record_skipped",
                    extra={"signal_id": signal_id, "error": type(exc).__name__},
                )
                continue
            recorded.append(signal_id)
            journal_rows.append({
                "signal_id": signal_id,
                "symbol": symbol,
                "market": market,
                "issued_session": session,
                "direction": direction,
                "recorded_at_utc": now.astimezone(UTC).isoformat(),
            })
    return {
        "session": session,
        "recorded": sorted(set(recorded)),
        "skipped": dict(sorted(skipped.items())),
        "horizon_sessions": SIGNAL_HORIZON_SESSIONS,
        "journal_rows": _trim_journal(journal_rows),
    }


# 발행 저널 상한. 스코어카드 sqlite 는 "미정산 신호 목록"을 내는 API 가 없으므로(판독 계약이
# signal_id 단건 조회뿐), 정산기가 **어느 심볼의 종가를 읽어야 하는지** 알기 위한 최소 색인을
# 이 문서가 들고 있는다. 2,000 행 ≈ 심볼 400 × 5 세션으로, 5 세션 지평의 정산에 필요한 창을 덮는다.
_JOURNAL_MAX_ROWS = 2_000


def _journal_rows(doc: Mapping[str, Any]) -> list[dict[str, Any]]:
    scorecard = doc.get("scorecard")
    if not isinstance(scorecard, Mapping):
        return []
    rows = scorecard.get("journal_rows")
    if not isinstance(rows, list):
        return []
    return [dict(row) for row in rows if isinstance(row, Mapping)]


def _trim_journal(rows: Sequence[Mapping[str, Any]]) -> list[dict[str, Any]]:
    unique: dict[str, dict[str, Any]] = {}
    for row in rows:
        signal_id = str(row.get("signal_id") or "")
        if signal_id:
            unique[signal_id] = dict(row)
    ordered = sorted(
        unique.values(),
        key=lambda row: (str(row.get("issued_session") or ""), str(row.get("signal_id") or "")),
    )
    return ordered[-_JOURNAL_MAX_ROWS:]


# ── durable 판독 ──────────────────────────────────────────────────────────────────────
def load_external_context_bundles(state_dir: str | Path | None = None) -> dict[str, Any] | None:
    """durable 번들 문서 직독. 부재/구스키마 → ``None``(없는 사실을 만들지 않는다)."""
    raw = read_json_or_none(external_context_bundles_path(state_dir))
    if not isinstance(raw, dict) or raw.get("schema") != BUNDLES_SCHEMA:
        return None
    return raw


def load_external_context_summaries(
    state_dir: str | Path | None = None,
) -> dict[str, dict[str, Any]]:
    """심볼 → 번들 요약(분석 맥락용 bounded 투영). 파일 부재 → 빈 dict."""
    doc = load_external_context_bundles(state_dir)
    if doc is None:
        return {}
    summaries: dict[str, dict[str, Any]] = {}
    for symbol, entry in (doc.get("symbols") or {}).items():
        if not isinstance(entry, Mapping):
            continue
        bundle = _bundle_from_entry(entry)
        if bundle is None:
            continue
        features = bundle.get("features") or {}
        summaries[str(symbol)] = {
            "schema": BUNDLES_SCHEMA,
            "generated_at_utc": doc.get("generated_at_utc"),
            "policy_version": doc.get("policy_version"),
            "authority": doc.get("authority"),
            "bundle_id": bundle.get("bundle_id"),
            "pit_cutoff_utc": bundle.get("pit_cutoff_utc"),
            "aggregate_score": bundle.get("aggregate_score"),
            "coverage": bundle.get("coverage"),
            "quality_status": bundle.get("quality_status"),
            "groups": {
                name: {
                    "score": feature.get("score"),
                    "confidence": feature.get("confidence"),
                    "status": feature.get("status"),
                }
                for name, feature in sorted(features.items())
                if isinstance(feature, Mapping)
            },
            "evidence_count": len(entry.get("evidence_ids") or []),
        }
    return summaries


# ── LLM 판단(증거 결속) ───────────────────────────────────────────────────────────────
# 판단 신원은 **번들 내용**이지 bundle_id 가 아니다. ``bundle_id`` 는 canonical 에
# ``pit_cutoff_utc`` 를 포함하는데 그 cutoff 는 export 시각(=60 초마다 새 값)이라, bundle_id 로만
# 캐싱하면 증거가 그대로여도 매 사이클 판단이 무효화돼 **화면엔 영원히 판단이 안 뜨고 로컬 LLM 은
# 쉬지 않고 돈다**. 그래서 cutoff·id 를 뺀 나머지(그룹 점수·신뢰도·상태·증거 id·집계)로 지문을
# 만들어 그것이 같을 때만 판단을 승계한다 — 증거가 바뀌면 지문이 바뀌고 재판단 대상이 된다.
_JUDGMENT_VOLATILE_KEYS = frozenset({"bundle_id", "pit_cutoff_utc", "schema"})
_JUDGMENT_MAX_TEXT_CHARS = 400
_JUDGMENT_MAX_INVALIDATIONS = 8
_JUDGMENT_MAX_INVALIDATION_CHARS = 160

_JUDGMENT_SYSTEM_PROMPT = """당신은 한국 주식의 **차트 밖 맥락**(수급·지분 공시·파생 포지셔닝·
거시 발표)을 읽는 애널리스트 보조다. 주어진 한 종목의 증거 행만 보고 JSON 객체 하나로 답한다.

규칙:
- 한국어로 쓴다. 주어진 증거에 없는 사실·수치·전망을 지어내지 않는다.
- evidence_ids: 실제로 근거로 삼은 증거 id 만 고른다. 목록에 없는 id 를 만들면 판단 전체가 폐기된다.
- score_delta: 결정적 집계 점수(0~100)를 얼마나 움직일지. 허용 범위를 넘기지 않는다.
  근거가 약하거나 증거가 서로 모순되면 0 에 가깝게 쓰고, 판단할 수 없으면 abstain=true 로 답한다.
- counter_case: 이 판단이 틀렸을 때의 반대 논지(필수). 비우면 판단 전체가 폐기된다.
- invalidations: 이 판단이 무효가 되는 관측 조건.
- 매수·매도 지시를 쓰지 않는다. 이 산출은 관측·표시용이며 주문 권한이 없다.
- 다른 키를 추가하지 않는다."""


@dataclass(frozen=True)
class JudgmentOutcome:
    """한 심볼 판단의 결과. ``record`` 가 없으면 영속할 것이 없다."""

    symbol: str
    status: str  # JUDGED | ABSTAINED | TRANSPORT_FAILED | SKIPPED
    record: dict[str, Any] | None = None
    detail: str | None = None


def llm_policy_version(policy_version: str) -> str:
    """판단 가산 신호의 원장 네임스페이스(결정적 신호와 분리 집계)."""
    return f"{policy_version}{LLM_POLICY_VERSION_SUFFIX}"


def bundle_evidence_fingerprint(bundle: Mapping[str, Any]) -> str:
    """번들의 **증거 내용** 지문(cutoff·id 제외). 같은 증거 = 같은 지문 = 판단 승계 가능."""
    canonical = {
        key: value for key, value in bundle.items() if key not in _JUDGMENT_VOLATILE_KEYS
    }
    return hashlib.sha256(
        json.dumps(canonical, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    ).hexdigest()[:16]


def symbol_judgment(entry: Mapping[str, Any]) -> dict[str, Any] | None:
    """이 entry 의 **현재 번들에 유효한** 판단. 지문이 어긋나면 없는 것으로 본다.

    옛 증거 위에서 만든 판단을 새 번들에 붙이지 않는다(그 순간 화면의 점수와 근거가 어긋난다).
    """
    judgment = entry.get("judgment")
    bundle = _bundle_from_entry(entry)
    if not isinstance(judgment, Mapping) or bundle is None:
        return None
    if judgment.get("schema") != JUDGMENT_SCHEMA:
        return None
    if judgment.get("evidence_fingerprint") != bundle_evidence_fingerprint(bundle):
        return None
    return dict(judgment)


def carry_forward_judgments(doc: dict[str, Any], prior: Mapping[str, Any] | None) -> int:
    """직전 durable 문서의 판단 중 **증거가 그대로인 것**만 새 문서로 승계한다. 승계 건수 반환."""
    if not isinstance(prior, Mapping):
        return 0
    prior_symbols = prior.get("symbols")
    if not isinstance(prior_symbols, Mapping):
        return 0
    carried = 0
    for symbol, entry in (doc.get("symbols") or {}).items():
        prior_entry = prior_symbols.get(symbol)
        if not isinstance(entry, dict) or not isinstance(prior_entry, Mapping):
            continue
        prior_judgment = prior_entry.get("judgment")
        bundle = _bundle_from_entry(entry)
        if not isinstance(prior_judgment, Mapping) or bundle is None:
            continue
        if prior_judgment.get("schema") != JUDGMENT_SCHEMA:
            continue
        if prior_judgment.get("evidence_fingerprint") != bundle_evidence_fingerprint(bundle):
            continue
        entry["judgment"] = dict(prior_judgment)
        carried += 1
    return carried


def select_judgment_targets(
    doc: Mapping[str, Any],
    *,
    watchlist: Iterable[str] = (),
    limit: int,
) -> list[str]:
    """판단 대상 심볼(우선순위 = 관심종목 → |aggregate-50| 큰 순 → 심볼).

    대상 조건 = ①번들이 있고 ②현재 증거에 유효한 판단이 **없고** ③``aggregate_score`` 가 있고
    ④인용할 증거 id 가 있다. 증거 없이 판단을 만들면 결속 계약이 성립하지 않는다(폐기될 판단에
    로컬 LLM 시간을 쓰지 않는다).
    """
    watched = {str(symbol).strip().upper() for symbol in watchlist if str(symbol).strip()}
    ranked: list[tuple[int, float, str]] = []
    for symbol, entry in (doc.get("symbols") or {}).items():
        if not isinstance(entry, Mapping):
            continue
        bundle = _bundle_from_entry(entry)
        if bundle is None or symbol_judgment(entry) is not None:
            continue
        aggregate = _finite(bundle.get("aggregate_score"))
        if aggregate is None or not (entry.get("evidence_ids") or []):
            continue
        ranked.append((0 if symbol in watched else 1, -abs(aggregate - 50.0), str(symbol)))
    ranked.sort()
    return [symbol for _watch, _distance, symbol in ranked[: max(0, limit)]]


def _delta_limit(policy: Mapping[str, Any]) -> float:
    value = _finite(policy.get("llm_max_abs_delta"))
    return max(0.0, value if value is not None else 0.0)


def _bundle_object(bundle: Mapping[str, Any]) -> DecisionFeatureBundle:
    """durable 문서의 번들 dict → 계약 객체(``apply_llm_judgment`` 입력).

    복원 로직은 판독 SSOT :func:`trade.application.decision_feature_bundle.bundle_from_dict`
    한 곳에 있다(runtime 스탬프 판독기와 이원화 금지 — §3-J). 이 계층은 생산자가 방금 쓴
    문서를 읽으므로 계약 위반 = 그대로 raise(조용한 강등 없음).
    """
    return bundle_from_dict(bundle)


def _judgment_output_schema(allowed_evidence: Sequence[str], *, limit: float) -> dict[str, Any]:
    """Ollama ``format`` 스키마. evidence_id 는 **이 심볼의 증거 목록**을 enum 으로 묶는다.

    생성 단계에서 이미 다른 심볼·가공된 id 를 못 만들게 하고, 그래도 새어 나오면
    :func:`validate_external_context_judgment` 가 ``UNKNOWN_EVIDENCE_ID`` 로 기권시킨다(2중 방어).
    """
    return {
        "type": "object",
        "required": [
            "thesis", "score_delta", "confidence", "evidence_ids",
            "counter_case", "invalidations", "abstain",
        ],
        "properties": {
            "thesis": {"type": "string"},
            "score_delta": {"type": "number", "minimum": -limit, "maximum": limit},
            "confidence": {"type": "number", "minimum": 0, "maximum": 1},
            "evidence_ids": {
                "type": "array",
                "items": {"type": "string", "enum": list(allowed_evidence)},
                "minItems": 1,
                "maxItems": max(1, len(allowed_evidence)),
            },
            "counter_case": {"type": "string", "minLength": 1},
            "invalidations": {
                "type": "array",
                "items": {"type": "string", "minLength": 1},
                "maxItems": _JUDGMENT_MAX_INVALIDATIONS,
            },
            "abstain": {"type": "boolean"},
        },
        "additionalProperties": False,
    }


def _judgment_messages(
    entry: Mapping[str, Any],
    *,
    symbol: str,
    bundle: Mapping[str, Any],
    allowed_evidence: Sequence[str],
    limit: float,
) -> list[dict[str, str]]:
    """프롬프트 = **이 심볼의 증거 행만**. 다른 심볼의 값·id 는 한 글자도 들어가지 않는다."""
    notes = entry.get("group_notes") if isinstance(entry.get("group_notes"), Mapping) else {}
    groups = []
    for name, feature in sorted((bundle.get("features") or {}).items()):
        if not isinstance(feature, Mapping):
            continue
        groups.append({
            "그룹": name,
            "score": feature.get("score"),
            "confidence": feature.get("confidence"),
            "status": feature.get("status"),
            "evidence_ids": list(feature.get("evidence_ids") or ()),
            "사유": notes.get(name),
        })
    payload = {
        "종목": symbol,
        "시장": bundle.get("market"),
        "관측기준시각_utc": bundle.get("pit_cutoff_utc"),
        "결정적_집계점수": bundle.get("aggregate_score"),
        "커버리지": bundle.get("coverage"),
        "품질": bundle.get("quality_status"),
        "그룹별_증거": groups,
        "인용가능_evidence_ids": list(allowed_evidence),
        "score_delta_허용범위": [-limit, limit],
    }
    return [
        {"role": "system", "content": _JUDGMENT_SYSTEM_PROMPT},
        {"role": "user", "content": json.dumps(payload, ensure_ascii=False)},
    ]


def _abstained(reason: str) -> ExternalContextJudgment:
    return ExternalContextJudgment(
        thesis="", score_delta=0.0, confidence=0.0, evidence_ids=(), counter_case="",
        invalidations=(), abstain=True, reason=reason,
    )


def _hygiene_reason(judgment: ExternalContextJudgment) -> str | None:
    for value in (judgment.thesis, judgment.counter_case, *judgment.invalidations):
        reason = injection_reason(value)
        if reason is not None:
            return reason
    return None


def produce_symbol_judgment(
    entry: Mapping[str, Any],
    *,
    symbol: str,
    policy: Mapping[str, Any],
    now: datetime,
    model: str = DEFAULT_LOCAL_LLM_MODEL,
    chat_fn: Any | None = None,
) -> JudgmentOutcome:
    """한 심볼의 번들 → 증거 결속 LLM 판단 레코드(영속은 호출자 소관 · 네트워크 = 로컬 Ollama 1콜).

    정직성 계약:

    * ``allowed_evidence`` 는 **그 심볼 번들의 evidence_ids 합집합**이다. 이 결속이 느슨해지면
      모델이 지어낸 근거로 점수를 움직일 수 있으므로 스키마 enum + 검증 2중으로 묶는다.
    * 전송 실패(Ollama 미가동·타임아웃)는 ``TRANSPORT_FAILED`` 로만 보고하고 **레코드를 만들지
      않는다** — 실패를 기권으로 위장하면 그 심볼이 "모델이 판단을 보류했다"로 영구 기록된다.
    * 모델이 스스로 낸 기권(``abstain``)과 계약 위반으로 강제된 기권은 ``model_abstain`` 으로
      구분해 남긴다(둘 다 점수는 안 움직이지만 원인이 다르다).
    """
    bundle_doc = _bundle_from_entry(entry)
    if bundle_doc is None:
        return JudgmentOutcome(symbol, "SKIPPED", None, "NO_BUNDLE")
    allowed = sorted({
        str(value).strip() for value in (entry.get("evidence_ids") or []) if str(value).strip()
    })
    if not allowed:
        return JudgmentOutcome(symbol, "SKIPPED", None, "NO_EVIDENCE")
    try:
        bundle = _bundle_object(bundle_doc)
    except (KeyError, TypeError, ValueError) as exc:
        return JudgmentOutcome(
            symbol, "SKIPPED", None, f"BUNDLE_UNREADABLE:{type(exc).__name__}",
        )
    limit = _delta_limit(policy)
    chat = chat_fn if chat_fn is not None else _ollama_chat
    try:
        body = chat(
            model,
            _judgment_messages(
                entry, symbol=symbol, bundle=bundle_doc, allowed_evidence=allowed, limit=limit,
            ),
            _judgment_output_schema(allowed, limit=limit),
        )
    except Exception as exc:  # 로컬 LLM 미가동·타임아웃 — 판단을 남기지 않는다
        return JudgmentOutcome(
            symbol, "TRANSPORT_FAILED", None, f"{JUDGMENT_TRANSPORT_PREFIX}{type(exc).__name__}",
        )
    model_abstain = False
    try:
        content = body["message"]["content"]
        raw = json.loads(content) if isinstance(content, str) else content
    except (KeyError, TypeError, ValueError) as exc:  # JSONDecodeError ⊂ ValueError
        judgment = _abstained(f"INVALID_RESPONSE_BODY:{type(exc).__name__}")
    else:
        if not isinstance(raw, Mapping):
            judgment = _abstained("INVALID_RESPONSE_BODY:NotAnObject")
        else:
            judgment = validate_external_context_judgment(
                raw, allowed_evidence=set(allowed), policy=policy,
            )
            model_abstain = judgment.abstain and judgment.reason == "MODEL_ABSTAIN"
    hygiene = _hygiene_reason(judgment)
    if hygiene is not None:
        # 오염된 서술은 화면·프롬프트로 나가면 안 된다 — 통째로 기권 처리한다(형제 경로
        # ``filing_digest._validate`` 와 같은 규율). 모델의 기권이 아니므로 그렇게 표기하지 않는다.
        judgment = _abstained(f"OUTPUT_HYGIENE:{hygiene}"[:200])
        model_abstain = False
    applied = apply_llm_judgment(bundle, judgment, policy=policy)
    record = {
        "schema": JUDGMENT_SCHEMA,
        "status": "ABSTAINED" if judgment.abstain else "JUDGED",
        "bundle_id": bundle.bundle_id,
        "evidence_fingerprint": bundle_evidence_fingerprint(bundle_doc),
        "policy_version": str(policy.get("version") or ""),
        "model": model,
        "prompt_revision": JUDGMENT_PROMPT_REVISION,
        "created_at_utc": now.astimezone(UTC).isoformat(),
        "thesis": judgment.thesis[:_JUDGMENT_MAX_TEXT_CHARS],
        "counter_case": judgment.counter_case[:_JUDGMENT_MAX_TEXT_CHARS],
        "invalidations": [
            value[:_JUDGMENT_MAX_INVALIDATION_CHARS]
            for value in judgment.invalidations[:_JUDGMENT_MAX_INVALIDATIONS]
        ],
        "evidence_ids": list(judgment.evidence_ids),
        "confidence": judgment.confidence,
        "score_delta": judgment.score_delta,
        "applied_score_delta": applied.applied_score_delta,
        "score_without_llm": applied.score_without_llm,
        "score_with_llm": applied.score_with_llm,
        "clamped": judgment.clamped,
        "abstain": judgment.abstain,
        "abstain_reason": judgment.reason,
        "model_abstain": model_abstain,
        "decision_reason_codes": list(applied.decision_eligibility.reason_codes),
    }
    return JudgmentOutcome(symbol, str(record["status"]), record, judgment.reason)


def store_symbol_judgments(
    state_dir: str | Path | None, records: Mapping[str, Mapping[str, Any]],
) -> int:
    """판단 레코드를 durable 번들 문서에 심볼별 additive 로 영속한다. 반영 건수 반환.

    표면 export 가 같은 파일을 60 초마다 다시 쓰므로 **쓰기 직전에 다시 읽고**, 그 사이 번들이
    갱신돼 증거 지문이 달라진 심볼의 판단은 붙이지 않고 버린다(옛 증거의 판단을 새 번들에 붙이지
    않는다). state 루트가 없으면 쓰지 않는다(파생 관측물이 계층 루트를 만들지 않는 규약).
    """
    if not records:
        return 0
    path = external_context_bundles_path(state_dir)
    if not path.parent.exists():
        return 0
    doc = load_external_context_bundles(state_dir)
    if doc is None:
        return 0
    attached = 0
    for symbol, record in records.items():
        entry = (doc.get("symbols") or {}).get(symbol)
        bundle = _bundle_from_entry(entry) if isinstance(entry, Mapping) else None
        if not isinstance(entry, dict) or bundle is None:
            continue
        if record.get("evidence_fingerprint") != bundle_evidence_fingerprint(bundle):
            continue
        entry["judgment"] = dict(record)
        attached += 1
    if attached:
        write_json(path, doc)
    return attached


# ── 표면 진입점 ───────────────────────────────────────────────────────────────────────
def refresh_external_context_features(
    sections: Mapping[str, Any],
    *,
    state_dir: str | Path | None,
    learning_dir: str | Path | None,
    now: datetime,
    policy: Mapping[str, Any] | None = None,
) -> dict[str, Any]:
    """번들 빌드 → durable 영속 → 신호 발행 → 표면 섹션. 실패는 섹션 error 로만 말한다.

    ``policy`` 를 주지 않으면 :func:`load_policy` 가 커밋된 config 를 읽는다(런타임 경로).
    """
    try:
        policy = policy if policy is not None else load_policy()
    except (OSError, ValueError) as exc:
        return _features_error_section(
            f"외부 컨텍스트 정책 판독 실패: {type(exc).__name__}: {exc}",
            as_of=now.astimezone(UTC).isoformat(),
        )
    try:
        index = build_evidence_index(sections)
        doc = build_external_context_bundles(sections, now=now, policy=policy, index=index)
        prior = load_external_context_bundles(state_dir)
        # 워커 슬롯이 만든 LLM 판단을 **증거가 그대로인 심볼만** 승계한다(재빌드가 판단을 지우지
        # 않게 · 옛 증거의 판단이 새 번들에 붙지 않게). 판단 생산은 워커 소유이고 여기선 보존만 한다.
        carry_forward_judgments(doc, prior)
        # 발행 저널·오늘 기록 목록은 durable 문서가 이어받는다(재기동해도 같은 세션 재발행 0).
        doc["scorecard"] = prior.get("scorecard") if isinstance(prior, Mapping) else None
        doc["scorecard"] = record_scorecard_signals(
            doc, index=index, learning_dir=learning_dir, now=now,
        )
        durable_status = _persist_bundles(doc, state_dir=state_dir)
    except (OSError, ValueError, TypeError, KeyError, sqlite3.Error) as exc:
        return _features_error_section(
            f"외부 컨텍스트 번들 조립 실패: {type(exc).__name__}: {exc}",
            as_of=now.astimezone(UTC).isoformat(),
        )
    section = build_features_section(doc)
    section["durable_status"] = durable_status
    return section


def _persist_bundles(doc: Mapping[str, Any], *, state_dir: str | Path | None) -> str:
    """번들 문서 영속. **state 계층 루트를 새로 만들지는 않는다.**

    이 모듈은 state 계층의 *판독자*이고 그 계층을 세우는 주체(관측 루프·큐)가 따로 있다. 파생
    관측물이 루트를 만들면 "producer 가 엉뚱한 state 루트를 가리킨다"는 SC-0 지문(``state_dir_exists``
    = False)이 첫 export 에서 지워진다. 그래서 루트가 없으면 쓰지 않고 그 사실을 섹션에 싣는다
    (조용한 폴백 금지 — 소비자가 durable_status 로 읽는다).
    """
    path = external_context_bundles_path(state_dir)
    if not path.parent.exists():
        return "SKIPPED_STATE_ROOT_MISSING"
    write_json(path, doc)
    return "WRITTEN"


def build_signal_scorecard_section(
    *,
    learning_dir: str | Path | None,
    policy_version: str | None,
    horizon_sessions: int = SIGNAL_HORIZON_SESSIONS,
) -> dict[str, Any]:
    """스코어카드 요약 섹션. 파일이 없으면 만들지 않고 사유만 낸다(빈 표본을 만들지 않는다).

    ``llm_summary`` 는 **판단 가산 레인**(``<policy_version>+llm``)의 같은 지평 요약이다. 두 요약을
    나란히 두는 것이 이 층의 유일한 LLM 증분가치 측정면이며, 표본이 쌓이기 전에는 어느 쪽도
    "낫다"고 말하지 않는다(둘 다 gross · 정산 완료 표본만 분모).
    """
    base = {
        "schema": SCORECARD_SECTION_SCHEMA,
        "policy_version": policy_version,
        "llm_policy_version": llm_policy_version(policy_version) if policy_version else None,
        "horizon_sessions": horizon_sessions,
        "returns_basis": "GROSS_PRICE_RETURN_NO_FEES_TAX_SLIPPAGE",
        "error": None,
    }
    path = signal_scorecard_path(learning_dir)
    if not policy_version or not path.exists():
        return {
            **base,
            "status": "UNAVAILABLE",
            "as_of": None,
            "summary": None,
            "llm_summary": None,
            "blank_reason": (
                "발행된 외부 컨텍스트 신호가 없습니다(스코어카드 원장 미생성)."
                if policy_version else "외부 컨텍스트 정책을 읽지 못해 요약 대상이 없습니다."
            ),
        }
    try:
        store = SignalScorecardStore(path)
        summary = store.summarize(policy_version, horizon_sessions)
        llm_summary = store.summarize(llm_policy_version(policy_version), horizon_sessions)
    except (SignalScorecardSchemaError, OSError, ValueError) as exc:
        return {
            **base,
            "status": "BROKEN",
            "as_of": None,
            "summary": None,
            "llm_summary": None,
            "blank_reason": None,
            "error": f"스코어카드 판독 실패: {type(exc).__name__}"[:300],
        }
    decided = int(summary.get("n") or 0) + int(llm_summary.get("n") or 0)
    pending = int(summary.get("pending_n") or 0) + int(llm_summary.get("pending_n") or 0)
    return {
        **base,
        "status": "OBSERVED" if decided else ("PENDING" if pending else "EMPTY"),
        "as_of": None,
        "summary": summary,
        "llm_summary": llm_summary,
        "blank_reason": (
            None if decided else (
                f"정산 완료 표본 0건(미정산 {pending}건 — {horizon_sessions} 세션 경과 후 판정)."
                if pending else "발행된 신호가 없습니다."
            )
        ),
    }


# ── 정산(워커 데일리 슬롯) ─────────────────────────────────────────────────────────────
# 정산 창 상한: 저널의 가장 오래된 미정산 세션부터 오늘까지, 최대 이 만큼의 거래일만 캘린더로
# 만든다(무한 소급 방지). 지평 5 세션의 12 배라 워커가 며칠 꺼져 있어도 따라잡는다.
_SETTLE_MAX_SESSIONS = 60


def _kr_sessions(calendar: Any, *, start: datetime, end: datetime) -> list[str]:
    """XKRX 개장일만 오름차순으로. 캘린더가 없으면 빈 목록(요일 추정으로 날조하지 않는다)."""
    if calendar is None:
        return []
    sessions: list[str] = []
    cursor = start.date()
    last = end.date()
    while cursor <= last:
        key = cursor.strftime("%Y%m%d")
        try:
            if calendar.is_open_day(key):
                sessions.append(key)
        except Exception:  # 캘린더 판정 실패 = 그 날짜를 세지 않는다(모름을 개장일로 날조 금지)
            pass
        cursor += timedelta(days=1)
    return sessions[-_SETTLE_MAX_SESSIONS:]


def settle_external_context_signals(
    *,
    state_dir: str | Path | None,
    learning_dir: str | Path | None,
    now: datetime,
    calendar: Any = None,
) -> dict[str, Any]:
    """발행된 KR 신호를 exact 5 세션 종가로 정산한다(네트워크 0 · 로컬 캐시 판독만).

    종가 = ``market_ohlcv_history`` per-date 벌크 캐시(판독은 :class:`MarketOhlcvCache` 소유).
    이 캐시는 **미수정(unadjusted) 종가**라 액면분할 구간은 provider 의 corporate-action 가드가
    시리즈를 통째로 비우고, 그 심볼은 정산되지 않은 채 사유와 함께 남는다(오값 주입 금지).

    **v1 경계**: KR 심볼만 정산한다. US 신호는 이 캐시에 종가가 없어 미정산으로 남고 그 수를
    ``us_pending`` 으로 보고한다 — 지어낸 종가로 판정하지 않는다.
    """
    from trade.observe.providers.krx_ohlcv_cache import MarketOhlcvCache

    path = signal_scorecard_path(learning_dir)
    if not path.exists():
        return {"status": "NO_STORE", "settled": 0, "reason": "스코어카드 원장 없음"}
    doc = load_external_context_bundles(state_dir)
    journal = _journal_rows(doc or {})
    if not journal:
        return {"status": "NO_JOURNAL", "settled": 0, "reason": "발행 저널 없음"}
    if calendar is None:
        from trade.shared.kr_calendar import xkrx_calendar_or_none

        calendar = xkrx_calendar_or_none()
    kr_rows = [row for row in journal if str(row.get("market") or "KR").upper() == "KR"]
    us_pending = len(journal) - len(kr_rows)
    if not kr_rows:
        return {
            "status": "NO_KR_SIGNAL", "settled": 0, "us_pending": us_pending,
            "reason": "정산 가능한 KR 신호 없음",
        }
    oldest = min(str(row.get("issued_session") or "") for row in kr_rows)
    try:
        start = datetime.strptime(oldest, "%Y%m%d").replace(tzinfo=UTC)
    except ValueError:
        return {"status": "BAD_JOURNAL", "settled": 0, "reason": f"세션 키 손상: {oldest!r}"}
    sessions = _kr_sessions(calendar, start=start, end=now)
    if not sessions:
        return {
            "status": "NO_CALENDAR", "settled": 0, "us_pending": us_pending,
            "reason": "XKRX 캘린더 미가용 — 요일 추정으로 정산하지 않는다",
        }
    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(state_dir), submarkets=("KOSPI", "KOSDAQ"), prefix="KR"
    )
    cache.load_cached_trading_days(since=sessions[0], end_date=sessions[-1])
    closes_by_symbol: dict[str, dict[str, float]] = {}
    for symbol in sorted({str(row.get("symbol") or "") for row in kr_rows if row.get("symbol")}):
        bars = cache.history_fetch(sessions[0], sessions[-1], symbol)
        if bars:
            closes_by_symbol[symbol] = {bar.date: bar.close for bar in bars}
    store = SignalScorecardStore(path)
    report = store.settle_due_signals(closes_by_symbol, expected_sessions=sessions)
    unsettled_reasons: dict[str, int] = {}
    for row in report.get("unsettled") or []:
        reason = str(row.get("reason") or "UNKNOWN")
        unsettled_reasons[reason] = unsettled_reasons.get(reason, 0) + 1
    return {
        "status": "OK",
        "settled": int(report.get("settled") or 0),
        "pending": int(report.get("pending") or 0),
        "corrupt_closes": int(report.get("corrupt_closes") or 0),
        "unsettled_reasons": dict(sorted(unsettled_reasons.items())),
        "sessions": len(sessions),
        "symbols_with_closes": len(closes_by_symbol),
        "us_pending": us_pending,
    }


__all__ = [
    "BUNDLES_SCHEMA",
    "FEATURES_SCHEMA",
    "GROUP_UNAVAILABLE_NOTES",
    "JUDGMENT_PROMPT_REVISION",
    "JUDGMENT_SCHEMA",
    "JUDGMENT_TRANSPORT_PREFIX",
    "LLM_POLICY_VERSION_SUFFIX",
    "SCORECARD_SECTION_SCHEMA",
    "SIGNAL_HORIZON_SESSIONS",
    "ExternalEvidenceIndex",
    "JudgmentOutcome",
    "SymbolEvidence",
    "build_evidence_index",
    "build_external_context_bundles",
    "build_features_section",
    "build_signal_scorecard_section",
    "build_symbol_evidence_sources",
    "bundle_evidence_fingerprint",
    "carry_forward_judgments",
    "llm_policy_version",
    "load_external_context_bundles",
    "load_external_context_summaries",
    "load_policy",
    "produce_symbol_judgment",
    "record_scorecard_signals",
    "refresh_external_context_features",
    "resolve_context_symbols",
    "select_judgment_targets",
    "settle_external_context_signals",
    "store_symbol_judgments",
    "symbol_judgment",
]
