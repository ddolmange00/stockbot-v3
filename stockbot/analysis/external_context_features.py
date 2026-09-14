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
  **이미 수집돼 로컬에 있는 산출물**뿐이다 — 표면 export 가 만든 섹션 + 다른 생산자가 이미 영속한
  파일(US 원장 · quote_poll 마크 · 스캐너 수급 일 캐시 :func:`load_scanner_supply_flows`). 어느
  쪽도 이 층이 수집하지 않고 판독만 하며 LLM 도 부르지 않는다. 판단은 워커 슬롯이 **로컬 Ollama
  1콜/심볼**로 따로 만들어 durable 에 남기고, export 는 그것을 승계만 한다.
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

US 대칭(2026-08-23)
-------------------
이 층은 KR 표면 섹션만 훑어서 **번들 178 심볼 중 US 는 1건**(KR 관심종목에 섞여 들어온 ATOM)뿐이었고,
미상 심볼의 시장을 ``"KR"`` 로 하드코딩했으며, 정산은 스스로 "KR 전용 v1 경계"를 선언했다. 아래가
그 대칭을 닫은 사실이며, **각 축의 판정 근거는 그 함수 도크스트링에 각인**한다:

* **심볼 풀** = KR 표면 섹션 + US 관심종목 원장 + 최신 미만료 US 후보 파일 + US shadow book(합집합)
  (:func:`collect_us_context_symbols`). 각 소스는 부재/만료/스키마 불일치면 **정직 skip** 이고 사유가
  번들 문서 ``symbol_sources`` 에 남는다.
* **시장 각인** = 하드코딩 폐지. 우선순위는 ①저장된 종목분석의 ``market``(생산자 각인) ②그 심볼을
  가져온 소스(US 원장 = ``US``, KR 섹션 = ``KR``) ③어느 쪽도 아니면 ``UNKNOWN``(발행 보류) 이다 —
  모르는 시장을 KR 로 위장하면 KR 캘린더로 발행·정산돼 결과가 조용히 틀린다.
* **증거 어댑터** = ``ownership``(SEC Form 4 ``shares_change`` 부호)·``derivative_positioning``
  (HIP-3 US 티커 프록시)·``macro`` 는 KR 로직이 그대로 정직하게 성립하고, ``flow`` 만 US 에서
  **원천 부재**라 :data:`US_GROUP_UNAVAILABLE_NOTES` 로 사유를 밝힌 UNAVAILABLE 이다.
* **시장별 세션축** = 발행 게이트·세션 키·정산 캘린더가 전부 시장별이다(KR=XKRX, US=NYSE 규칙
  캘린더). KR 휴장·US 개장일에 US 신호가 ``NON_TRADING_SESSION`` 으로 막히지 않는다.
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

from stockbot.analysis.decision_feature_bundle import (
    DecisionFeatureBundle,
    build_decision_feature_bundle,
    bundle_from_dict,
    evaluate_eligibility,
    pit_instant,
)
from stockbot.analysis.external_context_judgment import (
    ExternalContextJudgment,
    apply_llm_judgment,
    validate_external_context_judgment,
)
from stockbot.analysis.external_context_policy import load_external_context_policy
from stockbot.analysis.filing_digest import (
    # 로컬 Ollama 호출 SSOT. 이 함수는 (model, messages, json_schema) → 응답 body 만 하는
    # 공시-무관 전송 계층이라 사본을 만들지 않고 그대로 쓴다(filing_digest 가
    # ``filing_intelligence._StructuralTextExtractor`` 를 쓰는 것과 같은 관례).
    _default_chat as _ollama_chat,
)
from stockbot.learning.signal_scorecard_store import (
    BASELINE_REVISION,
    BASELINE_UNIVERSE_LEDGER,
    SignalScorecardSchemaError,
    SignalScorecardStore,
)
from stockbot.shared.contracts.candidate_schema import CandidateSchemaError, parse_candidate_file
from stockbot.shared.local_llm import DEFAULT_LOCAL_LLM_MODEL
from stockbot.shared.paths import (
    external_context_bundles_path,
    external_context_policy_path,
    krx_supply_short_cache_dir,
    market_ohlcv_cache_dir,
    signal_scorecard_path,
    us_market_ohlcv_cache_dir,
    watchlist_path,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.text_hygiene import injection_reason
from stockbot.shared.utils.time_utils import is_expired, market_trading_date
from stockbot.shared.watchlist import WatchlistCurationStore, WatchlistStoreError
from stockbot.strategies.signals.flow_signals.supply_flow import (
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

# 시장 코드. ``UNKNOWN`` 은 "어느 시장인지 모른다"는 사실 그대로이며 발행·정산이 보류된다 —
# 모르는 시장을 KR 로 위장하면 KR 캘린더로 발행돼 결과가 조용히 틀린다.
MARKET_KR = "KR"
MARKET_US = "US"
MARKET_UNKNOWN = "UNKNOWN"

# 기준선 원장(W6-a) — 적중률을 무엇과 비교하는지의 사전 고정 계약. 발행 시 payload 에 동결해
# **그 신호가 어떤 기준선으로 채점될지**를 결과를 보기 전에 못박는다(사후에 유리한 기준으로
# 갈아끼우는 것을 구조적으로 막는다). 실제 수치는 정산 시점에 같은 원장으로 계산한다.
BASELINE_SOURCE_BY_MARKET = {
    MARKET_KR: "market_ohlcv_history",
    MARKET_US: "us_market_ohlcv_history",
}

# 시장별로 **원천이 다른** 그룹의 사유(시장 무관 사유 = GROUP_UNAVAILABLE_NOTES).
US_GROUP_UNAVAILABLE_NOTES = {
    "flow": (
        "US_NO_INVESTOR_FLOW_PRIMARY: 미국은 KR 식 '일별 투자자별 순매수' 공개 정본이 없다 — "
        "13F 는 분기·45일 지연 보유 스냅샷이라 일 단위 수급 축이 아니고, 그 외 축(다크풀·거래소별 "
        "체결)은 이 저장소에 생산자가 없다. 없는 축을 지어내지 않는다"
    ),
}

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
    # 표면 섹션 밖 소스(스캐너가 이미 영속한 수급 원본). 섹션만으로 만든 색인은 비어 있고
    # :func:`_with_supply_flows` 가 덧입힌다 — :func:`_with_us_prices` 와 같은 관례.
    supply_flows: Mapping[str, ScannerSupplyFlow] = field(default_factory=dict)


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


# ── 스캐너 수급 원본(스캔이 이미 영속한 일 캐시) ─────────────────────────────────────
# 왜 이 레인이 있는가(S12-b): flow 그룹은 정책 가중 0.30 · ``mandatory_for_entry`` 인데 어댑터가
# ``CompanyAnalysis.full.investor_flow`` **하나만** 읽었다. 종목분석은 사람이 연 종목에만 있어
# (실측 2026-09-05: KR 분석 294건 중 수급 절 보유 15건) 번들 368 심볼이 전부
# ``INSUFFICIENT_COVERAGE`` 였다 — 그런데 **같은 KIS 투자자 수급을 스캐너가 매 스캔 받아 이미
# 디스크에 영속**한다. 소비자가 종목분석 경유로만 읽던 구조적 단절이었고, 이 레인이 그 단절을
# 닫는다(새 수집·새 영속 0 — 이미 있는 원본을 읽는다).
#
# 생산자 경로(1차 출처 · 이 층은 판독만 한다):
#   stockbot/app/scan/live_providers.py:111  build_supply_flow_provider
#     → KisSupplyFlowProvider(krx_supply_short_cache_dir(state)/"supply", client)
#   stockbot/markets/kr/sources/kis_supply_short_providers.py:302  _cache_prefix = "KR_supply_flow_kis"
#   stockbot/markets/kr/sources/krx_supply_short_providers.py:89·122·140  _date_file/_store_symbol
#     → "<prefix>_<YYYYMMDD>.json" = {"version": 1, "bars": {심볼: [InvestorFlowDay, ...]}}
# 아래 상수가 그 계약과 어긋나면 tests/unit/test_external_context_features.py 의 계약 락이 red 다.
SUPPLY_FLOW_CACHE_SUBDIR = "supply"
SUPPLY_FLOW_CACHE_PREFIX = "KR_supply_flow_kis"
SUPPLY_FLOW_CACHE_VERSION = 1
# 캐시 행의 축 = KIS ``frgn/orgn_ntby_tr_pbmn``(순매수 **대금**, 백만원). 종목분석 레인의
# ``*_net_value``(``InvestorFlowSeries.value_unit = "KIS_TR_PBMN"``)와 같은 축·같은 단위라 두
# 소스가 같은 basis 로 채점된다(축이 섞이면 streak 이 스케일 점프로 오염된다 — supply_flow 계약).
SUPPLY_FLOW_CACHE_BASIS = "value"
SUPPLY_FLOW_CACHE_TR_ID = "FHKST01010900"
# 신선도 창(캘린더일) = 생산자가 시계열 1개를 만들 때 쓰는 창과 같은 값
# (krx_supply_short_providers._SUPPLY_LOOKBACK_CALENDAR_DAYS = 14 · 테스트가 두 값을 잠근다).
# 마지막 관측일이 이 창보다 오래된 캐시는 "지금의 수급"이 아니므로 증거로 승격하지 않는다.
# 창 경계는 cutoff 의 **UTC 날짜**로 자른다(행의 거래일 라벨은 KST) — 14일 창에서 경계 ±1일은
# 신선도 판정을 뒤집지 않고, PIT(도착시각) 판정은 별개로 UTC 인스턴트끼리 비교한다.
SUPPLY_FLOW_RECENCY_CALENDAR_DAYS = 14

FLOW_SOURCE_ANALYSIS = "COMPANY_ANALYSIS"
FLOW_SOURCE_SCANNER_CACHE = "SCANNER_SUPPLY_CACHE"


@dataclass(frozen=True)
class ScannerSupplyFlow:
    """한 심볼의 스캐너 수급 시계열(오름차순) + 그 캐시 파일의 도착시각(PIT) + 출처 파일명."""

    days: tuple[InvestorFlowDay, ...]
    received_at_utc: str
    origin: str


def supply_flow_cache_dir(state_dir: str | Path | None) -> Path | None:
    """스캐너 수급 일 캐시 디렉터리. ``state_dir`` 이 없으면 ``None``(판독 생략)."""
    if state_dir is None:
        return None
    return krx_supply_short_cache_dir(state_dir) / SUPPLY_FLOW_CACHE_SUBDIR


def _cache_days(raw_rows: object) -> list[InvestorFlowDay]:
    """캐시의 직렬화 행 → 오름차순 ``InvestorFlowDay``. 형이 어긋나면 빈 목록(날조 0).

    결측(``null``)은 ``NaN`` 으로 복원한다 — 생산자는 두 net 이 모두 NaN 인 행만 버리고 한쪽
    결측은 NaN 으로 들고 있으며(``parse_kis_investor_flow``), 원자적 쓰기가 NaN 을 ``null`` 로
    정규화한다(``atomic_json`` O-2). ``compute_supply_flow_signal`` 은 비유한 net 을 0 으로 읽어
    streak 을 잇지 않으므로, 0.0 으로 복원하면 "순매수 0 관측"이라는 다른 사실이 된다.
    """
    if not isinstance(raw_rows, list):
        return []
    days: list[InvestorFlowDay] = []
    for row in raw_rows:
        if not isinstance(row, Mapping):
            return []
        date = str(row.get("date") or "").strip().replace("-", "")
        if len(date) != 8 or not date.isdigit():
            return []
        foreign = _finite(row.get("foreign_net"))
        inst = _finite(row.get("inst_net"))
        if foreign is None and inst is None:
            return []
        days.append(
            InvestorFlowDay(
                date=date,
                foreign_net=foreign if foreign is not None else float("nan"),
                inst_net=inst if inst is not None else float("nan"),
            )
        )
    days.sort(key=lambda day: day.date)
    return days


def load_scanner_supply_flows(
    state_dir: str | Path | None, *, now: datetime
) -> tuple[dict[str, ScannerSupplyFlow], dict[str, Any]]:
    """스캐너 수급 일 캐시 → (심볼별 최신 시계열, 소스 상태 보고). 판독 전용 · 네트워크 0 · 쓰기 0.

    선택 규칙 = **도착시각(파일 mtime)이 cutoff 이하**인 캐시 파일만 보고, 최신 도착부터 훑어
    심볼을 처음 만나는 파일의 시계열을 그 심볼의 증거로 삼는다. 도착이 cutoff 뒤인 파일은
    통째로 제외한다(lookahead) — 번들 게이트의 ``EVIDENCE_AFTER_CUTOFF`` 와 같은 규칙을 파일
    단위로 한 번 더 적용하는 것이라 두 판정이 어긋날 수 없다.

    왜 mtime 이 도착시각인가: 이 캐시 payload 에는 수집시각 필드가 없다(생산자 소유 스키마이고
    이 층은 판독자다). 파일 mtime = 그 날짜 캐시에 **마지막으로 쓴** 시각이라 개별 심볼의 실제
    도착은 항상 그 이전이다 — 즉 mtime 은 도착시각의 상한이고, PIT 판정에서 보수적이다(늦게
    도착했다고 보면 cutoff 를 못 넘어 제외될 뿐 미래 정보를 과거로 끌어오지 않는다).
    """
    report: dict[str, Any] = {
        "status": "SKIPPED",
        "files_read": 0,
        "files_after_cutoff": 0,
        "files_stale": 0,
        "files_unreadable": 0,
        "symbols": 0,
        "newest_received_at_utc": None,
        "reason": None,
    }
    directory = supply_flow_cache_dir(state_dir)
    if directory is None:
        report["reason"] = "NO_STATE_DIR: state 루트가 주입되지 않았다"
        return {}, report
    if not directory.is_dir():
        report["reason"] = f"NOT_PRESENT: 수급 캐시 디렉터리가 없다({directory.name})"
        return {}, report
    cutoff = now.astimezone(UTC)
    oldest_observed = (cutoff - timedelta(days=SUPPLY_FLOW_RECENCY_CALENDAR_DAYS)).strftime(
        "%Y%m%d"
    )
    dated: list[tuple[datetime, Path]] = []
    try:
        candidates = sorted(directory.glob(f"{SUPPLY_FLOW_CACHE_PREFIX}_*.json"))
    except OSError as exc:
        report["reason"] = f"UNREADABLE: 캐시 디렉터리 접근 실패({type(exc).__name__})"
        return {}, report
    for path in candidates:
        try:
            arrival = datetime.fromtimestamp(path.stat().st_mtime, UTC)
        except OSError:
            report["files_unreadable"] += 1
            continue
        if arrival > cutoff:
            report["files_after_cutoff"] += 1
            continue
        if arrival.strftime("%Y%m%d") < oldest_observed:
            # 도착이 신선도 창보다 오래된 파일은 마지막 관측일도 그 창 밖이다(관측일 <= 도착일).
            report["files_stale"] += 1
            continue
        dated.append((arrival, path))
    flows: dict[str, ScannerSupplyFlow] = {}
    for arrival, path in sorted(dated, key=lambda item: item[0], reverse=True):
        try:
            payload = read_json_or_none(path)
        except (OSError, ValueError):
            report["files_unreadable"] += 1
            continue
        if not isinstance(payload, Mapping) or payload.get("version") != SUPPLY_FLOW_CACHE_VERSION:
            report["files_unreadable"] += 1
            continue
        bars = payload.get("bars")
        if not isinstance(bars, Mapping):
            report["files_unreadable"] += 1
            continue
        report["files_read"] += 1
        received = arrival.isoformat()
        if report["newest_received_at_utc"] is None:
            report["newest_received_at_utc"] = received
        for raw_symbol, raw_rows in bars.items():
            symbol = str(raw_symbol).strip().upper()
            if not symbol or symbol in flows:
                continue
            days = _cache_days(raw_rows)
            if not days or days[-1].date < oldest_observed:
                continue  # 형 위반 또는 창 밖 관측 — 조용히 채우지 않는다
            flows[symbol] = ScannerSupplyFlow(
                days=tuple(days), received_at_utc=received, origin=path.name
            )
    report["symbols"] = len(flows)
    report["status"] = "OBSERVED" if flows else "SKIPPED"
    if not flows and report["reason"] is None:
        report["reason"] = (
            "NO_FRESH_ROWS: cutoff 이하·신선도 창 안의 수급 캐시 행이 없다"
            f"(after_cutoff={report['files_after_cutoff']} · stale={report['files_stale']} · "
            f"unreadable={report['files_unreadable']})"
        )
    return flows, report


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


def _flow_evidence_row(
    days: Sequence[InvestorFlowDay],
    *,
    symbol: str,
    received: str,
    basis: str,
    source: str,
    source_kind: str,
    evidence_id: str,
) -> dict[str, Any] | None:
    """수급 시계열 → 증거 행 1개. **점수·신뢰도 규칙의 유일 지점**(관측일 0 이면 ``None``).

    두 소스(저장된 종목분석 · 스캐너 수급 일 캐시)가 같은 ``InvestorFlowDay`` 시퀀스를 만들어
    이 함수 하나로 채점한다 — 소스별 채점 규칙이 두 벌 생기면 같은 종목의 점수가 "어느 파일을
    읽었나"로 달라진다(이원화 금지).
    """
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
    confidence = round(
        min(len(days) / _FLOW_CONFIDENCE_FULL_DAYS, 1.0) * _FLOW_CONFIDENCE_CEILING, 10
    )
    if confidence <= 0:
        return None
    return {
        "evidence_id": evidence_id,
        "symbol": symbol,
        "received_at_utc": received,
        "as_of_utc": received,
        "status": "OBSERVED",
        "score": _clamp(signed_streak / _FLOW_PARAMS.streak_cap),
        "confidence": confidence,
        "combined_streak_signed": signed_streak,
        "observed_days": len(days),
        # 마지막 관측 거래일 — 도착시각(PIT)과 다른 사실이라 따로 싣는다(사람·감사가 읽는다).
        "observed_through": days[-1].date,
        "basis": basis,
        "source": source,
        "source_kind": source_kind,
    }


def _flow_evidence(full: Mapping[str, Any], symbol: str) -> tuple[list[dict[str, Any]], str | None]:
    """저장된 종목분석 레인(``CompanyAnalysis.full.investor_flow``)."""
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
    row = _flow_evidence_row(
        days,
        symbol=symbol,
        received=received,
        basis=basis,
        source=str(flow.get("source") or ""),
        source_kind=FLOW_SOURCE_ANALYSIS,
        evidence_id=f"flow:{symbol}:{days[-1].date}:{basis}",
    )
    if row is None:
        return [], "FLOW_CONFIDENCE_ZERO: 관측일 0"
    return [row], None


def _scanner_flow_evidence(
    snapshot: ScannerSupplyFlow | None, symbol: str
) -> tuple[list[dict[str, Any]], str | None]:
    """스캐너 수급 일 캐시 레인(:func:`load_scanner_supply_flows` 산출 직독)."""
    if snapshot is None:
        return [], (
            "NO_SCANNER_SUPPLY_CACHE: 스캐너 수급 일 캐시에 이 심볼의 최근 시계열이 없다"
        )
    days = list(snapshot.days)
    row = _flow_evidence_row(
        days,
        symbol=symbol,
        received=snapshot.received_at_utc,
        basis=SUPPLY_FLOW_CACHE_BASIS,
        source=f"{SUPPLY_FLOW_CACHE_TR_ID}:{snapshot.origin}",
        source_kind=FLOW_SOURCE_SCANNER_CACHE,
        # 접미사로 레인을 구분한다 — 같은 종목·같은 마지막 관측일이라도 두 소스의 증거는 다른
        # 사실이고, 판단 승계(:func:`carry_forward_judgments`)가 지문으로 그 차이를 봐야 한다.
        evidence_id=f"flow:{symbol}:{days[-1].date}:{SUPPLY_FLOW_CACHE_BASIS}:scan",
    )
    if row is None:
        return [], "FLOW_CONFIDENCE_ZERO: 관측일 0"
    return [row], None


def _flow_group_evidence(
    full: Mapping[str, Any] | None, snapshot: ScannerSupplyFlow | None, symbol: str
) -> tuple[list[dict[str, Any]], str | None]:
    """flow 그룹 = 두 소스 중 **더 최신 PIT** 하나. 둘 다 없으면 두 사유를 함께 남긴다.

    우선순위를 소스 이름이 아니라 도착시각으로 정하는 이유: 두 소스는 같은 KIS TR 의 같은 축을
    담고(모듈 상수 :data:`SUPPLY_FLOW_CACHE_BASIS` 주석) 차이는 "언제 받았나"뿐이다. 더 오래된
    쪽을 이유 없이 우대하면 오늘 스캔이 받은 수급을 지난달 분석이 덮는다.
    """
    analysis_rows, analysis_note = (
        _flow_evidence(full, symbol) if full is not None
        else ([], "NO_COMPANY_ANALYSIS: 저장된 종목분석이 없다")
    )
    scanner_rows, scanner_note = _scanner_flow_evidence(snapshot, symbol)
    if analysis_rows and scanner_rows:
        analysis_at = pit_instant(analysis_rows[0]["received_at_utc"])
        scanner_at = pit_instant(scanner_rows[0]["received_at_utc"])
        # 동률·판독불가면 종목분석을 남긴다(같은 도착시각이면 기관 분해까지 실린 쪽이 사실이 더 많다).
        newer = (
            scanner_rows
            if analysis_at is None or (scanner_at is not None and scanner_at > analysis_at)
            else analysis_rows
        )
        return newer, None
    if analysis_rows:
        return analysis_rows, None
    if scanner_rows:
        return scanner_rows, None
    return [], " · ".join(note for note in (analysis_note, scanner_note) if note)


def _ownership_evidence(
    full: Mapping[str, Any], symbol: str
) -> tuple[list[dict[str, Any]], str | None]:
    """지분 증거(KR·US 공통 · 2026-08-23 US 실물 대조로 대칭 확인).

    US 판정 근거(실데이터): ``produce_us_company_analysis`` 의 governance 섹션은 KR 과 **같은**
    ``GovernanceEvents`` 계약을 쓴다 — ``data/observe/company_analysis/US_AAPL.json`` 실측에서
    ``insider_trades`` 16 행이 ``filed_date``/``receipt_no``/부호 있는 ``shares_change``(예 -1439.0,
    SEC Form 4 비파생 공개시장 P/S)를 갖는다. 그래서 이 어댑터는 시장 분기 없이 US 행에도 그대로
    성립하고, 실제로 ATOM 번들의 유일한 관측 그룹이 이 축이다.
    ``major_holders`` 는 US 에서 Schedule 13D/G 행이라 ``shares_change`` 가 대체로 ``None`` 이며
    (13G 는 변동분이 아니라 보유 총량 보고), 그런 행은 아래 부호 게이트에서 정직하게 빠진다.

    **기각한 대안**: 표면 ``watchlist_disclosures`` 의 SEC 행을 US 지분 증거로 쓰는 안은 실물
    대조로 기각했다 — 실측 3 행이 전부 8-K 메타데이터(``filing_items`` = Item 번호)이고 지분 변동
    **부호를 담은 필드가 없다**. 방향 없는 행을 증거로 승격하지 않는다.
    """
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
    """파생 포지셔닝 증거(KR·US 공통 · 시장 분기 없음).

    US 판정 근거: 고래 프록시의 티커 매핑은 이미 US 를 지원한다 —
    :func:`trade.observe.providers.stock_whale_positions.stock_asset_mapping` 이 US 티커를
    ``xyz:{TICKER}`` 로 매핑하되 **거래소 universe 에 실재할 때만** 매핑한다(미상장 자산의 "포지션
    0"을 사실로 만들지 않기 위한 기존 가드). 따라서 이 어댑터는 US 심볼에도 그대로 성립한다.

    **다만 도달 조건이 KR 표면에 묶여 있다**: 레이더 행은 ``build_stock_ownership_radar`` 가
    **KR 표면 관심종목 rows** 를 등록 집합으로 받아 만든다. 그래서 US 원장(관심종목·후보·shadow
    book)에서만 온 US 심볼은 레이더 행 자체가 없어 아래 ``NO_DERIVATIVE_PROXY`` 로 남는다. 이
    한계를 없애려면 레이더 등록 집합에 US 심볼을 넣는 표면 export 변경이 필요하고, 그것은 이
    작업의 경계 밖(``trade/infra/surface_export.py``)이라 사유로 남긴다.
    """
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
    """거시 증거(시장 공통 행 — KR·US 같은 값).

    US 판정 근거: 이 그룹의 원천은 미국 공식 발표(BLS·BEA 등)의 **관측된 시장 반응 확인**이라
    US 심볼에는 KR 보다 오히려 직접적이다. 그럼에도 :data:`_MACRO_CONFIDENCE` 를 시장별로
    올리지 않는다 — 그 값을 US 에서 더 높게 둘 근거(측정)가 아직 0 건이고, 근거 없는 상향은
    지어낸 수치다. 보수적으로 같은 값을 쓰고 표본이 쌓이면 시장별로 보정한다.
    """
    rows: list[dict[str, Any]] = []
    missing_arrival = 0
    unconfirmed = 0
    # 감사 A11: 창(90일) 안 전 발표를 동일 가중 평균하면 89일 전 CPI 가 오늘 발표와 같은 무게다.
    # 시장이 읽는 것은 **kind 별 최신 발표**이므로 그것만 증거로 남긴다 — 감쇠 상수를 지어내는
    # 대신 표본 정의 자체를 "현재 레짐 = 각 지표의 최신 확인 반응"으로 좁힌다.
    latest_by_kind: dict[str, Mapping[str, Any]] = {}
    for event in macro_rows:
        kind = str(event.get("kind") or "").strip() or "UNKNOWN"
        stamp = str(
            event.get("released_at_utc") or event.get("scheduled_at_utc") or ""
        )
        held = latest_by_kind.get(kind)
        held_stamp = str(
            (held or {}).get("released_at_utc") or (held or {}).get("scheduled_at_utc") or ""
        )
        if held is None or stamp > held_stamp:
            latest_by_kind[kind] = event
    for event in latest_by_kind.values():
        # 감사 A5: confirmation 은 반응 캡처가 있어야 존재한다 — 그 지식이 완성된 시각은 발표
        # 도착이 아니라 **반응 관측 시각**이다.  둘 중 늦은 쪽이 이 증거의 도착시각이다.
        received = _iso_or_none(event.get("received_at_utc"))
        reaction_at = _iso_or_none(event.get("reaction_captured_at_utc"))
        arrival = max(
            (stamp for stamp in (received, reaction_at) if stamp is not None),
            default=None,
        )
        if arrival is None:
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
            "received_at_utc": arrival,
            "as_of_utc": arrival,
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
    market: str = MARKET_KR,
) -> SymbolEvidence:
    """한 심볼의 정책 그룹별 증거 행(기존 산출물 판독만 · 네트워크 0 · 날조 0).

    ``market`` 은 **원천이 시장마다 다른 그룹**에만 쓴다(현재 ``flow`` 하나 —
    :data:`US_GROUP_UNAVAILABLE_NOTES`). 나머지 그룹은 각 어댑터 도크스트링에 각인한 대로 US
    실물에서도 같은 로직이 정직하게 성립하므로 분기하지 않는다.
    """
    normalized = symbol.strip().upper()
    market_code = str(market or "").strip().upper() or MARKET_KR
    market_notes = US_GROUP_UNAVAILABLE_NOTES if market_code == MARKET_US else {}
    sources: dict[str, list[dict[str, Any]]] = {}
    notes: dict[str, str] = {}
    full = index.analysis_by_symbol.get(normalized)
    for group in policy["groups"]:
        if group in GROUP_UNAVAILABLE_NOTES:
            sources[group] = []
            notes[group] = GROUP_UNAVAILABLE_NOTES[group]
            continue
        if group in market_notes:
            sources[group] = []
            notes[group] = market_notes[group]
            continue
        if group == "flow":
            rows, note = _flow_group_evidence(
                full, index.supply_flows.get(normalized), normalized,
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


@dataclass(frozen=True)
class UsContextRoots:
    """US 4계층 루트 중 이 층이 읽는 둘(state·observe). 판독 전용 · 쓰기 없음."""

    state_dir: Path
    observe_dir: Path


def us_context_roots(state_dir: str | Path | None) -> UsContextRoots | None:
    """KR state 루트 **옆**의 US 루트(``<data>/us/{state,observe}``). 루트가 없으면 ``None``.

    왜 파생인가: 이 함수의 호출자(표면 export)는 KR state 루트만 주입받고 US env 키를 보지 않는다.
    저장소 규약상 US 4계층은 KR 4계층과 같은 data 루트 아래 ``us/`` 에 있고
    (``us_trade/paths.py``: ``data/us/state`` ↔ ``trade/shared/paths.py``: ``data/state``), 워커의
    :func:`scripts.ops.stock_analysis_worker.worker_us_dirs` 도 오버라이드 환경에서 정확히 이
    파생(``kr_state.parent / "us" / "state"``)을 쓴다 — 같은 규약을 한 번 더 적는 대신 그 규약을
    따르고, 두 상수의 관계가 어긋나면 테스트가 red 다(계약 락).
    tmp 루트(테스트)에서는 파생 경로가 존재하지 않아 US 소스가 정직 skip 되므로 hermetic 하다.
    """
    if state_dir is None:
        return None
    base = Path(state_dir).parent
    return UsContextRoots(state_dir=base / "us" / "state", observe_dir=base / "us" / "observe")


US_SYMBOL_SOURCES = ("US_WATCHLIST", "US_CANDIDATES", "US_SHADOW_BOOK")
# US shadow book 문서의 허용 스키마(생산자 = stockbot/execution/us_shadow_book.py::persist).
# v2 가 현행이고 v1 은 구 원장 파일 호환 — 그 밖은 CONTRACT_VIOLATION 이다.
US_SHADOW_BOOK_SCHEMAS = frozenset({"us_shadow_book.v1", "us_shadow_book.v2"})


def read_us_watchlist_symbols(roots: UsContextRoots) -> tuple[list[str], str | None]:
    """US 관심종목 원장의 active 심볼. 판독기는 KR/US 공용 SSOT 를 그대로 쓴다.

    ``WatchlistCurationStore`` 는 KR·US 가 같은 파일 스키마를 공유하도록 만든 판독층이고
    (``trade/shared/watchlist.py`` 모듈 도크스트링), 워커의 시세 폴도 US 워치를 이 판독기로 읽는다
    — 스키마 해석을 여기서 다시 쓰지 않는다.
    """
    path = watchlist_path(roots.state_dir)
    if not path.exists():
        return [], "NOT_PRESENT: US 관심종목 원장 파일이 없다"
    try:
        store = WatchlistCurationStore(path)
        return list(store.active_symbols(store.load())), None
    except WatchlistStoreError as exc:
        return [], f"UNREADABLE: {type(exc).__name__}: {str(exc)[:120]}"


def _us_candidate_symbols(roots: UsContextRoots, *, now: datetime) -> tuple[list[str], str | None]:
    """최신 **미만료** US 후보 파일 1개의 심볼.

    판독은 후보 계약 SSOT(:func:`trade.shared.contracts.candidate_schema.parse_candidate_file`)로
    한다. 표시용 리더(``dashboard/us_observe_reader.py``)를 재사용하지 않는 이유는 계층 경계다 —
    코어(trade)가 표면(dashboard)을 import 하면 headless 경계가 깨진다
    (``tests/unit/test_process_boundary.py``). 만료 판정도 그 리더와 같은 공용 헬퍼를 쓴다.
    """
    directory = roots.observe_dir / "candidates"
    try:
        files = sorted(
            (path for path in directory.glob("US_*.json") if path.is_file()),
            key=lambda path: path.stat().st_mtime,
            reverse=True,
        )
    except OSError as exc:
        return [], f"UNREADABLE: 후보 디렉터리 접근 실패({type(exc).__name__})"
    if not files:
        return [], "NOT_PRESENT: US 후보 파일이 없다"
    latest = files[0]
    try:
        raw = read_json_or_none(latest)
    except (OSError, ValueError) as exc:
        return [], f"UNREADABLE: {latest.name} 판독 실패({type(exc).__name__})"
    if not isinstance(raw, dict):
        return [], f"UNREADABLE: {latest.name} 이 JSON 객체가 아니다"
    try:
        parsed = parse_candidate_file(raw)
    except CandidateSchemaError as exc:
        return [], f"CONTRACT_VIOLATION: {latest.name}: {str(exc)[:120]}"
    if parsed.market != MARKET_US:
        return [], f"MARKET_MISMATCH: {latest.name} market={parsed.market!r}"
    if is_expired(parsed.expires_at, now):
        # 만료 후보는 "오늘 감시할 계약서"가 아니다 — 지난 스캔의 목록을 오늘 신호 대상으로
        # 승격하면 그 심볼의 발행이 근거 없는 관성이 된다.
        return [], f"EXPIRED: {latest.name} 이 {parsed.expires_at} 에 만료됨"
    return [
        symbol for symbol in (
            str(getattr(item, "symbol", "") or "").strip().upper() for item in parsed.candidates
        ) if symbol
    ], None


def _us_shadow_book_symbols(roots: UsContextRoots) -> tuple[list[str], str | None]:
    """US shadow book 의 보유·대기 심볼(문서 직독 · 계층 import 0).

    ``us_trade.manage.us_shadow_book`` 을 import 하지 않는 이유: 그 모듈은 US 집행 그래프에 속해
    있고 이 층은 표시·측정용 판독자다. 스키마는 문서가 자기 이름(``schema_version``)을 들고 있어
    형태 검증이 가능하므로, 계약 위반은 조용히 빈 목록이 아니라 사유로 남긴다.

    허용 집합이 v1·v2 인 이유(2026-09-05 수리): 생산자는 커밋 995d42c4 에서 ``us_shadow_book.v2``
    로 올라갔는데(``us_trade/manage/us_shadow_book.py``: ``persist``) 이 판독기의 핀은 v1 에
    남아 있어 **실물 원장이 CONTRACT_VIOLATION 으로 통째로 버려졌다** — US 보유·대기 심볼이 번들
    대상에서 전건 빠졌다. v2 는 v1 에 필드를 더한 것이고(leg ``external_context`` · 관리 사다리
    상태 8종) 이 판독기가 읽는 두 컨테이너(``positions``·``pending``)의 형태는 그대로다.
    생산자 자신의 판독도 키 교집합만 취해 v1 문서를 복원하므로, 두 버전을 함께 허용하는 것이
    같은 관대함이다. 목록 밖 버전은 계속 사유 있는 거부다(모르는 스키마를 추측 판독하지 않는다).
    """
    path = roots.state_dir / "us_shadow_book.json"
    if not path.exists():
        return [], "NOT_PRESENT: US shadow book 파일이 없다"
    try:
        raw = read_json_or_none(path)
    except (OSError, ValueError) as exc:
        return [], f"UNREADABLE: {type(exc).__name__}"
    if not isinstance(raw, Mapping) or raw.get("schema_version") not in US_SHADOW_BOOK_SCHEMAS:
        return [], (
            "CONTRACT_VIOLATION: schema_version 이 허용 집합"
            f"({'·'.join(sorted(US_SHADOW_BOOK_SCHEMAS))})이 아니다"
        )
    symbols: list[str] = []
    positions = raw.get("positions")
    if isinstance(positions, Mapping):
        symbols.extend(str(symbol).strip().upper() for symbol in positions)
    pending = raw.get("pending")
    if isinstance(pending, list):
        symbols.extend(
            _symbol_of(row) for row in pending if isinstance(row, Mapping)
        )
    return [symbol for symbol in symbols if symbol], None


def collect_us_context_symbols(
    roots: UsContextRoots | None, *, now: datetime | None
) -> tuple[dict[str, list[str]], dict[str, dict[str, Any]]]:
    """US 소스별 (심볼 목록, 상태 보고). 소스 부재·만료·손상은 전부 **사유와 함께** 보고한다.

    ``roots``/``now`` 중 하나라도 없으면 US 확장을 하지 않는다(호출자가 US 루트를 주지 않았거나
    결정 시각이 없는 경우 — 만료 판정에 벽시계를 몰래 쓰면 풀이 비결정적이 된다).
    """
    if roots is None or now is None:
        return {}, {}
    collected: dict[str, list[str]] = {}
    report: dict[str, dict[str, Any]] = {}
    for key, symbols, note in (
        ("US_WATCHLIST", *read_us_watchlist_symbols(roots)),
        ("US_CANDIDATES", *_us_candidate_symbols(roots, now=now)),
        ("US_SHADOW_BOOK", *_us_shadow_book_symbols(roots)),
    ):
        unique = sorted({symbol for symbol in symbols if symbol})
        collected[key] = unique
        report[key] = {
            "status": "OBSERVED" if note is None else "SKIPPED",
            "count": len(unique),
            "reason": note,
        }
    return collected, report


def _context_symbol_pool(
    sections: Mapping[str, Any],
    *,
    us_roots: UsContextRoots | None,
    now: datetime | None,
) -> tuple[dict[str, str], dict[str, dict[str, Any]]]:
    """(심볼 → 시장, 소스 보고). KR 섹션 심볼은 ``KR``, US 원장 심볼은 ``US`` 로 각인한다."""
    markets: dict[str, str] = {}
    for section_key, row_key in (
        ("watchlist", "rows"),
        ("candidates", "items"),
        ("candidates", "top"),
        ("positions", "rows"),
    ):
        for row in _rows(sections.get(section_key), row_key):
            symbol = _symbol_of(row)
            if symbol:
                markets.setdefault(symbol, MARKET_KR)
    lanes = (sections.get("positions") or {}).get("lanes") if isinstance(
        sections.get("positions"), Mapping
    ) else None
    if isinstance(lanes, Mapping):
        for lane in lanes.values():
            for row in _rows(lane, "items"):
                symbol = _symbol_of(row)
                if symbol:
                    markets.setdefault(symbol, MARKET_KR)
    collected, report = collect_us_context_symbols(us_roots, now=now)
    for symbols in collected.values():
        for symbol in symbols:
            # US 원장에서 온 심볼은 KR 섹션에도 있더라도 시장이 US 다(그 반대는 성립하지 않는다).
            markets[symbol] = MARKET_US
    return dict(sorted(markets.items())), report


def resolve_context_symbols(
    sections: Mapping[str, Any],
    *,
    us_roots: UsContextRoots | None = None,
    now: datetime | None = None,
) -> dict[str, str]:
    """번들 대상 심볼 → 시장 각인(심볼 오름차순).

    대상 = KR 표면(워치리스트·오늘 후보·현재 포지션·외부 보유 lane)과 US 원장(관심종목 ·
    최신 미만료 후보 · shadow book)의 합집합. ``us_roots``/``now`` 를 주지 않으면 KR 섹션만 본다.
    """
    return _context_symbol_pool(sections, us_roots=us_roots, now=now)[0]


def build_external_context_bundles(
    sections: Mapping[str, Any],
    symbols: Iterable[str] | None = None,
    *,
    now: datetime,
    policy: Mapping[str, Any],
    index: ExternalEvidenceIndex | None = None,
    us_roots: UsContextRoots | None = None,
) -> dict[str, Any]:
    """심볼별 PIT 번들 문서. ``symbols`` 미지정이면 :func:`resolve_context_symbols` 가 대상을 고른다.

    시장 각인 우선순위 = ①저장된 종목분석의 ``market``(생산자 각인) ②심볼을 가져온 소스
    (US 원장 = ``US``, KR 섹션 = ``KR``) ③ :data:`MARKET_UNKNOWN`. ③은 호출자가 ``symbols`` 를
    직접 준 심볼 중 어느 소스에도 없는 경우에만 나오며, 그 심볼은 발행·정산에서 보류된다 —
    모르는 시장을 KR 로 위장하면 KR 캘린더로 발행돼 결과가 조용히 틀린다.

    ``us_roots`` 를 주면 US 원장(파일 판독 · 네트워크 0)까지 대상에 넣는다.
    """
    index = index if index is not None else build_evidence_index(sections)
    pool, source_report = _context_symbol_pool(sections, us_roots=us_roots, now=now)
    targets = (
        sorted({str(symbol).strip().upper() for symbol in symbols if str(symbol).strip()})
        if symbols is not None
        else sorted(pool)
    )
    cutoff = now.astimezone(UTC).isoformat()
    entries: dict[str, Any] = {}
    for symbol in targets:
        market = index.market_by_symbol.get(symbol) or pool.get(symbol) or MARKET_UNKNOWN
        evidence = build_symbol_evidence_sources(
            index, symbol=symbol, policy=policy, market=market,
        )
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
        # 심볼 풀의 소스별 상태(부재·만료·손상 사유 포함). 대상이 왜 그만큼인지 문서 자체가 말한다.
        "symbol_sources": source_report,
        "market_counts": _market_counts(entries),
        "symbols": entries,
    }


def _market_counts(entries: Mapping[str, Mapping[str, Any]]) -> dict[str, int]:
    counts: dict[str, int] = {}
    for entry in entries.values():
        market = str(entry.get("market") or MARKET_UNKNOWN)
        counts[market] = counts.get(market, 0) + 1
    return dict(sorted(counts.items()))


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
def _session_key(now: datetime, market: str = MARKET_KR) -> str | None:
    """그 시장의 **거래소 로컬 날짜** 키(YYYYMMDD). 모르는 시장이면 ``None``.

    시장별로 날짜가 다르다: 한국 시각 월요일 오전은 뉴욕에서 아직 일요일이다. 세션 키를 KR 하나로
    두면 US 신호가 KR 날짜로 발행돼 US 거래일 캘린더에 없는 세션이 되고, 정산기가 영원히
    ``ISSUED_SESSION_NOT_IN_CALENDAR`` 로 남긴다.
    """
    code = str(market or "").strip().upper()
    if code not in {MARKET_KR, MARKET_US}:
        return None
    return market_trading_date(code, now).replace("-", "")


# XKRX 캘린더는 첫 구성이 세션 테이블 계산(수 초)이라 **프로세스당 1회만** 만들고 재사용한다
# (surface_export 의 같은 관례). ``_built`` 플래그가 "아직 안 만듦"과 "만들었는데 미가용(None)"을
# 구분해, 패키지가 없는 환경에서 매 export 마다 재시도하지 않는다.
_kr_calendar: Any = None
_kr_calendar_built = False
# US 캘린더는 규칙 계산(외부 패키지 0)이라 항상 만들어진다 — 미가용 상태가 없다.
_us_calendar: Any = None


def _kr_calendar_or_none() -> Any:
    global _kr_calendar, _kr_calendar_built
    if not _kr_calendar_built:
        from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none

        _kr_calendar = xkrx_calendar_or_none()
        _kr_calendar_built = True
    return _kr_calendar


def _us_calendar_or_none() -> Any:
    global _us_calendar
    if _us_calendar is None:
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

        _us_calendar = UsTradingCalendar()
    return _us_calendar


def _market_calendar_or_none(market: str) -> Any:
    if str(market or "").strip().upper() == MARKET_US:
        return _us_calendar_or_none()
    return _kr_calendar_or_none()


def _mark_session_key(as_of: str, market: str) -> str | None:
    """관측가의 시각/명시 EOD 날짜 → **그 시장의 세션 키**.

    발행 세션과 대조하는 용도다(감사 A13). 시각을 세션으로 바꾸는 규칙은 발행 세션 키와 같은
    :func:`_session_key` 를 쓴다 — 두 축이 다른 규칙을 쓰면 대조 자체가 무의미해진다.

    ``YYYY-MM-DD``는 watchlist의 완료세션 EOD 폴백이 직접 각인한 거래일이라 그 날짜를 세션 키로
    인정한다. 반면 timezone 없는 datetime은 어느 시장 날짜인지 결정할 수 없어 계속 거부한다.
    """
    text = str(as_of).strip()
    if len(text) == 10:
        try:
            return datetime.strptime(text, "%Y-%m-%d").strftime("%Y%m%d")
        except ValueError:
            return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except (TypeError, ValueError):
        return None
    if parsed.tzinfo is None or parsed.utcoffset() is None:
        return None
    return _session_key(parsed, market)


def _baseline_source(market: str) -> dict[str, Any]:
    """발행 payload 에 동결하는 **기준선 계약**(원장·모집단·기준·revision).

    수치가 아니라 정의만 동결한다: 값을 발행 시점에 계산하면 결과 세션이 아직 오지 않았으므로
    look-ahead 가 되고, 정의를 안 남기면 나중에 유리한 기준을 골라 끼울 수 있다. 실제 상승비율은
    :func:`settle_external_context_signals` 가 결과 세션 종가 확정 뒤 같은 원장으로 계산한다.
    """
    return {
        "revision": BASELINE_REVISION,
        "ledger": BASELINE_SOURCE_BY_MARKET.get(market, "UNKNOWN"),
        "universe": BASELINE_UNIVERSE_LEDGER,
        "basis": "CLOSE_TO_CLOSE",
        "denominator": "UP_PLUS_DOWN",
        "note": (
            "발행 모집단(관심종목·후보·보유 심볼 풀)은 이 유니버스의 부분집합이라 종목 선택 "
            "효과가 skill 에 포함된다"
        ),
    }


def _is_issuable_session(session: str, market: str = MARKET_KR) -> bool:
    """발행 가능한 **그 시장의** 거래일인가.

    휴장일에 발행하면 그 세션 키가 **거래일 캘린더에 없어** 정산기가 영원히
    ``ISSUED_SESSION_NOT_IN_CALENDAR`` 로 남긴다(2026-08-23 일요일 실측에서 적발). 게다가 장이
    닫힌 날의 mark 는 직전 종가라 새 정보가 없다 — 그래서 거래일에만 발행한다.
    캘린더가 시장별이라 **KR 휴장·US 개장일에 US 신호가 막히지 않는다**(그 반대도 같다).
    캘린더 미가용(KR 패키지 부재)이면 저장소 표준 폴백인 요일 판정을 쓴다: 공휴일을 놓칠 수 있고
    그런 행은 정산 리포트의 ``ISSUED_SESSION_NOT_IN_CALENDAR`` 로 드러난다(숨기지 않는다).
    """
    calendar = _market_calendar_or_none(market)
    if calendar is None:
        return datetime.strptime(session, "%Y%m%d").weekday() < 5
    try:
        verdict = calendar.is_open_day(session)
    except Exception:  # 캘린더 판정 실패 = 모름 → 요일 폴백(발행을 조용히 멈추지 않는다)
        return datetime.strptime(session, "%Y%m%d").weekday() < 5
    if verdict is None:  # 캘린더가 판정을 못 낸 입력 — 같은 폴백
        return datetime.strptime(session, "%Y%m%d").weekday() < 5
    return bool(verdict)


def record_scorecard_signals(
    doc: Mapping[str, Any],
    *,
    index: ExternalEvidenceIndex,
    learning_dir: str | Path | None,
    now: datetime,
) -> dict[str, Any]:
    """발행 **시장별 세션**당 심볼 1건씩 불변 신호를 기록한다(같은 세션 재실행 = no-op).

    기록 조건 = ⓪그 심볼 시장의 거래일(:func:`_is_issuable_session` — KR=XKRX·US=NYSE) ①시장이
    알려져 있음 ②aggregate_score 존재 ③50 이 아님(50 = 방향 없음) ④**실관측 현재가**가 있음.
    하나라도 없으면 기록하지 않고 사유를 센다 — 없는 값을 채워 표본을 만들지 않는다.

    세션 키가 시장별이라 **KR 휴장·US 개장일에 US 신호가 억울하게 막히지 않는다**. 같은 세션
    재실행 판정은 ``recorded`` 의 signal_id 접미사(=발행 세션)로 하므로 두 시장의 세션 날짜가
    달라도(한국 월요일 = 뉴욕 일요일) 각자 정확히 1회만 발행된다.

    레인은 둘이다: **결정적**(정책 집계 점수)과 **판단 가산**(LLM 델타 반영 점수). 후자는
    ``<policy_version>+llm`` 네임스페이스로 따로 발행돼 적중률이 섞이지 않는다 — LLM 의 증분가치는
    같은 원장에 합쳐 놓으면 영원히 측정할 수 없다(§G). 방향 산출 규칙(50 기준 LONG/SHORT)과 기준가·
    지평은 두 레인이 동일해 **점수 축만 다른 대조**가 된다.
    """
    entries = {
        symbol: entry
        for symbol, entry in sorted((doc.get("symbols") or {}).items())
        if isinstance(entry, Mapping)
    }
    sessions: dict[str, str] = {}
    for entry in entries.values():
        market = str(entry.get("market") or MARKET_UNKNOWN).strip().upper()
        if market not in sessions:
            key = _session_key(now, market)
            if key is not None:
                sessions[market] = key
    kr_session = _session_key(now, MARKET_KR)
    prior = doc.get("scorecard")
    already: set[str] = set()
    if isinstance(prior, Mapping):
        # signal_id = ``ectx:<version>:<symbol>:<session>`` — 접미사가 현재 발행 세션 중 하나인
        # 것만 이어받는다(세션이 바뀌면 자동으로 비고, 시장별 세션이 달라도 각각 유지된다).
        current = set(sessions.values())
        already = {
            str(value) for value in (prior.get("recorded") or [])
            if str(value).rsplit(":", 1)[-1] in current
        }
    journal_rows = list(_journal_rows(doc))
    journal_ids = {
        str(row.get("signal_id") or "") for row in journal_rows if row.get("signal_id")
    }
    recovered = 0
    recorded: list[str] = sorted(already)
    skipped: dict[str, int] = {}
    policy_version = str(doc.get("policy_version") or "")
    llm_version = llm_policy_version(policy_version)
    store: SignalScorecardStore | None = None
    store_unavailable = False
    issuable: dict[str, bool] = {}

    def _open_store() -> SignalScorecardStore | None:
        """스코어카드 원장 lazy open — 실패는 사유로 세고 이 패스의 기록을 멈춘다."""
        nonlocal store, store_unavailable
        if store is not None or store_unavailable:
            return store
        try:
            store = SignalScorecardStore(signal_scorecard_path(learning_dir))
        except (SignalScorecardSchemaError, OSError, sqlite3.Error) as exc:
            log.warning(
                "signal_scorecard_unavailable",
                extra={"error": type(exc).__name__, "detail": str(exc)[:200]},
            )
            skipped["STORE_UNAVAILABLE"] = skipped.get("STORE_UNAVAILABLE", 0) + 1
            store_unavailable = True
        return store

    def _recover_journal_row(signal_id: str) -> bool:
        """원장에 있는데 저널 색인에서 사라진 신호를 **원장 사실 그대로** 되살린다(감사 A16).

        저널은 정산기가 "어느 심볼의 종가를 읽어야 하나"를 아는 유일한 색인이다. 트림·문서 손상으로
        행이 사라지면 그 신호는 원장에 PENDING 으로 남은 채 **영원히 정산되지 않는다**. 여기서
        복구하지 않으면 그 사실을 아무도 다시 알 수 없다(원장에 미정산 목록 API 가 없다).
        """
        nonlocal recovered
        if signal_id in journal_ids:
            return False
        opened = _open_store()
        if opened is None:
            return False
        try:
            row = opened.get(signal_id)
        except (OSError, sqlite3.Error):
            return False
        if row is None:
            return False
        journal_rows.append({
            "signal_id": signal_id,
            "symbol": str(row.get("symbol") or ""),
            "market": str(row.get("market") or ""),
            "issued_session": str(row.get("issued_session") or ""),
            "direction": str(row.get("direction") or ""),
            # 발행 시각이 아니라 **복구 시각**이다 — 원장의 원 발행 시각을 지어내지 않는다.
            "recorded_at_utc": now.astimezone(UTC).isoformat(),
            "index_recovered": True,
        })
        journal_ids.add(signal_id)
        recovered += 1
        return True
    for symbol, entry in entries.items():
        if store_unavailable:
            break
        bundle = _bundle_from_entry(entry)
        if bundle is None:
            continue
        market = str(entry.get("market") or MARKET_UNKNOWN).strip().upper()
        session = sessions.get(market)
        if session is None:
            # 시장을 모르면 어느 거래일 캘린더로 발행·정산할지 정할 수 없다(KR 로 위장 금지).
            skipped["UNKNOWN_MARKET"] = skipped.get("UNKNOWN_MARKET", 0) + 1
            continue
        if market not in issuable:
            issuable[market] = _is_issuable_session(session, market)
        if not issuable[market]:
            skipped["NON_TRADING_SESSION"] = skipped.get("NON_TRADING_SESSION", 0) + 1
            continue
        aggregate = _finite(bundle.get("aggregate_score"))
        judgment = symbol_judgment(entry)
        judged = (
            _finite(judgment.get("score_with_llm"))
            if judgment is not None and judgment.get("status") == "JUDGED"
            else None
        )
        observed = index.price_by_symbol.get(symbol)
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
                # 오늘 이미 발행됨 — 재발행은 없지만 **색인이 살아 있는지**는 확인한다.
                _recover_journal_row(signal_id)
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
            # A13/U7-l — 기준가는 **발행 세션의 관측가**여야 한다. live mark가 신선도 창 안에
            # 있어도 전 세션 값이면 그 뒤 관측하지 않은 구간의 수익률이 오늘 신호에 귀속된다.
            # KR의 날짜형 EOD 폴백은 _mark_session_key가 명시 세션으로 판독하므로 같은 세션이면
            # 살아 있고, US/KR 모두 다른 세션·판독 불가 시각은 동일하게 발행을 보류한다.
            if _mark_session_key(price_as_of, market) != session:
                key = f"{prefix}MARK_SESSION_MISMATCH"
                skipped[key] = skipped.get(key, 0) + 1
                continue
            direction = "LONG" if score > 50.0 else "SHORT"
            opened = _open_store()
            if opened is None:
                break
            try:
                if opened.get(signal_id) is not None:
                    # 원장에 이미 있다(문서만 뒤처짐) — 색인 복구까지 해야 정산이 도달한다.
                    _recover_journal_row(signal_id)
                    recorded.append(signal_id)
                    continue
                opened.record_signal(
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
                    # 채점 기준선 동결(W6-a) — 결과를 보기 전에 "무엇과 비교할지"를 못박는다.
                    baseline_source=_baseline_source(market),
                    # 확률 축의 정직한 현재값. 정책 calibration 이 비어 있으면 None 이고, 그때
                    # 스코어카드는 Brier 를 NOT_A_PROBABILITY 로 미산출한다 —
                    # aggregate_score/100 을 확률로 위장하지 않는다.
                    calibrated_probability=_finite(bundle.get("calibrated_probability")),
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
            journal_ids.add(signal_id)
    trimmed = _trim_journal(journal_rows)
    # 트림 초과 = **정산 전 신호가 색인에서 밀려났다**는 경보다(감사 A16). 조용히 자르면 그
    # 신호들은 원장에 PENDING 으로 남은 채 아무도 종가를 읽어주지 않는다.
    dropped = _journal_unique_count(journal_rows) - len(trimmed)
    if dropped > 0:
        log.warning(
            "signal_scorecard_journal_overflow",
            extra={"dropped": dropped, "cap": _JOURNAL_MAX_ROWS},
        )
    return {
        # ``session`` = KR 발행 세션(기존 소비자 호환). 시장별 실제 발행 세션은 ``sessions``.
        "session": kr_session,
        "sessions": dict(sorted(sessions.items())),
        "recorded": sorted(set(recorded)),
        "skipped": dict(sorted(skipped.items())),
        "horizon_sessions": SIGNAL_HORIZON_SESSIONS,
        "journal_index_recovered": recovered,
        "journal_overflow_dropped": max(dropped, 0),
        "journal_rows": trimmed,
    }


# 발행 저널 상한. 스코어카드 sqlite 는 "미정산 신호 목록"을 내는 API 가 없으므로(판독 계약이
# signal_id 단건 조회뿐), 정산기가 **어느 심볼의 종가를 읽어야 하는지** 알기 위한 최소 색인을
# 이 문서가 들고 있는다. 트림은 **오래된 세션부터** 버리므로 상한이 낮으면 정산 직전의 신호가
# 색인에서 사라져 영원히 PENDING 이 된다 — 그래서 최악 발행량 × (지평 + 여유)를 덮어야 한다.
# 2026-08-23 US 대칭으로 심볼 풀이 178 → 204(US 27 포함)로 늘어 구 상한 2,000 이 최악치
# (204 심볼 × 2 레인 × 5 세션 = 2,040)를 넘겼다. 6,000 = 300 심볼 × 2 레인 × 10 세션으로
# 지평(5)의 2 배 창을 덮는다(워커가 며칠 꺼져 있어도 색인이 남는다).
_JOURNAL_MAX_ROWS = 6_000


def _journal_rows(doc: Mapping[str, Any]) -> list[dict[str, Any]]:
    scorecard = doc.get("scorecard")
    if not isinstance(scorecard, Mapping):
        return []
    rows = scorecard.get("journal_rows")
    if not isinstance(rows, list):
        return []
    return [dict(row) for row in rows if isinstance(row, Mapping)]


def _journal_unique_count(rows: Sequence[Mapping[str, Any]]) -> int:
    """트림 전 고유 signal_id 수(트림으로 몇 건이 밀려났나의 분모)."""
    return len({str(row.get("signal_id") or "") for row in rows if row.get("signal_id")})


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
def us_quote_marks(
    state_dir: str | Path | None, *, now: datetime
) -> dict[str, tuple[float, str]]:
    """US 심볼의 **실관측 현재가**(가격, 관측시각) — ``quote_poll`` 산출 직독 · 네트워크 0.

    왜 섹션이 아니라 여기서 읽는가: 표면 marks 투영
    (:func:`trade.application.quote_poll.quote_marks_snapshot`)은 **KR 행만** 내보낸다(통화·세션
    의미가 달라 화면 현재가 보강에 섞지 않기로 한 기존 판정). 그래서 US 심볼은 표면 섹션 어디에도
    관측 현재가가 없고, 그대로 두면 US 신호가 전부 ``NO_OBSERVED_PRICE`` 로 발행 0 이 된다 —
    측정 레인이 통째로 죽는다. 이 함수는 같은 생산자(``quote_poll``)의 US 행을 **판독 투영과 같은
    유효성·신선도 계약**으로 읽어 발행측에만 쓴다(화면 표시는 바꾸지 않는다).

    싣는 조건 = ``valid``(대역 검사 통과) ∧ ``stale`` 아님 ∧ ``asof_utc`` 존재 ∧ 양수 가격.
    stale 을 제외하는 이유: US 폴은 미장 세션에만 돌아 며칠 전 값이 남아 있을 수 있고, 그것을
    오늘 발행의 기준가로 쓰면 관측하지 않은 구간의 수익률을 신호에 귀속시킨다. ``quotes_snapshot``
    의 신선도 규칙은 종가를 밤·주말 4일까지 유효한 기준으로 인정하므로 정상 발행은 막지 않는다.
    통화는 USD 이고 정산 종가도 USD 라 비율 계산에서 상쇄된다.
    """
    from stockbot.analysis.quote_poll import quotes_snapshot

    marks: dict[str, tuple[float, str]] = {}
    rows = quotes_snapshot(state_dir, now=now).get("quotes") or {}
    for row in rows.values():
        if not isinstance(row, Mapping) or str(row.get("market") or "").upper() != MARKET_US:
            continue
        if row.get("valid") is not True or row.get("stale") is True:
            continue
        symbol = str(row.get("symbol") or "").strip().upper()
        price = _finite(row.get("price"))
        as_of = _iso_or_none(row.get("asof_utc"))
        if not symbol or price is None or price <= 0 or as_of is None:
            continue
        marks.setdefault(symbol, (price, as_of))
    return marks


def _with_us_prices(
    index: ExternalEvidenceIndex, marks: Mapping[str, tuple[float, str]]
) -> ExternalEvidenceIndex:
    """US 마크를 색인에 덧입힌다. **섹션에서 온 관측가가 우선**(표면 진실을 덮지 않는다)."""
    if not marks:
        return index
    merged = dict(index.price_by_symbol)
    for symbol, observed in marks.items():
        merged.setdefault(symbol, observed)
    return ExternalEvidenceIndex(
        analysis_by_symbol=index.analysis_by_symbol,
        market_by_symbol=index.market_by_symbol,
        proxy_by_symbol=index.proxy_by_symbol,
        macro_rows=index.macro_rows,
        price_by_symbol=merged,
        supply_flows=index.supply_flows,
    )


def _with_supply_flows(
    index: ExternalEvidenceIndex, flows: Mapping[str, ScannerSupplyFlow]
) -> ExternalEvidenceIndex:
    """스캐너 수급 시계열을 색인에 덧입힌다(섹션 색인은 이 소스를 모른다)."""
    if not flows:
        return index
    return ExternalEvidenceIndex(
        analysis_by_symbol=index.analysis_by_symbol,
        market_by_symbol=index.market_by_symbol,
        proxy_by_symbol=index.proxy_by_symbol,
        macro_rows=index.macro_rows,
        price_by_symbol=index.price_by_symbol,
        supply_flows=dict(flows),
    )


def refresh_external_context_features(
    sections: Mapping[str, Any],
    *,
    state_dir: str | Path | None,
    learning_dir: str | Path | None,
    now: datetime,
    policy: Mapping[str, Any] | None = None,
    us_roots: UsContextRoots | None = None,
) -> dict[str, Any]:
    """번들 빌드 → durable 영속 → 신호 발행 → 표면 섹션. 실패는 섹션 error 로만 말한다.

    ``policy`` 를 주지 않으면 :func:`load_policy` 가 커밋된 config 를 읽는다(런타임 경로).
    ``us_roots`` 를 주지 않으면 :func:`us_context_roots` 가 KR state 루트 옆의 US 루트를 쓴다 —
    표면 export 호출자는 US env 키를 보지 않으므로 이 파생이 US 대칭의 유일한 배선 지점이다.
    """
    try:
        policy = policy if policy is not None else load_policy()
    except (OSError, ValueError) as exc:
        return _features_error_section(
            f"외부 컨텍스트 정책 판독 실패: {type(exc).__name__}: {exc}",
            as_of=now.astimezone(UTC).isoformat(),
        )
    roots = us_roots if us_roots is not None else us_context_roots(state_dir)
    try:
        supply_flows, supply_report = load_scanner_supply_flows(state_dir, now=now)
        index = _with_supply_flows(
            _with_us_prices(
                build_evidence_index(sections), us_quote_marks(state_dir, now=now),
            ),
            supply_flows,
        )
        doc = build_external_context_bundles(
            sections, now=now, policy=policy, index=index, us_roots=roots,
        )
        # 증거 소스의 상태를 문서 자체가 말한다(심볼 풀의 ``symbol_sources`` 와 같은 규율).
        doc["evidence_sources"] = {FLOW_SOURCE_SCANNER_CACHE: supply_report}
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
        # 적중률을 읽는 규칙을 섹션 자체가 들고 다닌다(소비자가 다시 정의하지 않게).
        "baseline_revision": BASELINE_REVISION,
        "baseline_status": "NOT_COMPUTED",
        "independent_sessions": 0,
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
    # 표본 판정은 **독립 관측(세션쌍)** 축으로 낸다 — 신호 건수는 같은 하루를 공유해 독립이 아니다.
    baseline = summary.get("baseline") if isinstance(summary.get("baseline"), Mapping) else {}
    return {
        **base,
        "baseline_status": str(baseline.get("status") or "NOT_COMPUTED"),
        "independent_sessions": int(baseline.get("independent_sessions") or 0),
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


def _calendar_sessions(calendar: Any, *, start: datetime, end: datetime) -> list[str]:
    """그 캘린더의 개장일만 오름차순으로. 캘린더가 없으면 빈 목록(요일 추정으로 날조하지 않는다)."""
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


def _kr_closes(
    state_dir: str | Path | None, *, symbols: Sequence[str], sessions: Sequence[str]
) -> dict[str, dict[str, float]]:
    """KR 종가 맵 — ``market_ohlcv_history`` per-date 벌크 캐시(판독은 MarketOhlcvCache 소유).

    이 캐시는 **미수정(unadjusted) 종가**라 액면분할 구간은 provider 의 corporate-action 가드가
    시리즈를 통째로 비우고, 그 심볼은 정산되지 않은 채 사유와 함께 남는다(오값 주입 금지).
    """
    from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(state_dir), submarkets=("KOSPI", "KOSDAQ"), prefix="KR"
    )
    cache.load_cached_trading_days(since=sessions[0], end_date=sessions[-1])
    closes: dict[str, dict[str, float]] = {}
    for symbol in symbols:
        bars = cache.history_fetch(sessions[0], sessions[-1], symbol)
        if bars:
            closes[symbol] = {bar.date: bar.close for bar in bars}
    return closes


def _us_closes(
    us_state_dir: str | Path | None, *, symbols: Sequence[str], sessions: Sequence[str]
) -> tuple[dict[str, dict[str, float]], bool]:
    """(US 종가 맵, 원장 보유 여부) — US per-date 원장 :class:`UsMarketOhlcvStore` 직독.

    이 원장은 US 스캔이 **이미 받은** 벌크 봉의 write-through 결과라 네트워크 콜이 0 이고
    (그 store 의 모듈 계약), 판독 시그니처는 KR 캐시와 대칭이다. 아직 스캔이 한 번도 돌지 않아
    날짜 파일이 하나도 없으면 두 번째 값이 ``False`` 이고, 호출자는 그것을
    ``US_CLOSES_UNAVAILABLE`` 로 보고한다 — "심볼이 없다"와 "원장 자체가 아직 없다"는 다른 사실이다.

    ⚠️ **기준 축 불일치(감사 A10 · 정직 각인)**: 이 함수가 내는 결과가는 yfinance
    ``auto_adjust=True`` **조정 종가**인데, 같은 신호의 **기준가**(``reference_price``)는 발행
    시점의 KIS 미장 시세 = **원시(미조정) 가격**이다(:func:`us_quote_marks`). 두 축이 다르므로 5
    세션 창 안에 분할·특별배당이 있으면 ``outcome/reference`` 가 그 배수만큼 어긋나 WIN/LOSS 가
    통째로 뒤집힌다. 게다가 원장은 fetch 시점 기준 조정가라 파일마다 조정기준이 다를 수 있다
    (store 도크스트링 ⚠️ 절 · 파일의 ``fetched_at`` 이 그 기준이다).

    이 층은 값을 소급 수정하지 않는다. 대신 정산기가 |수익률| ≥
    :data:`_US_CORPORATE_ACTION_ABS_RETURN` 인 신호를 ``CORPORATE_ACTION_SUSPECT`` 로 **미정산
    격리**한다. 근본 수리(기준가를 같은 조정 축의 원장 종가로 바꾸기)는 발행 시점에 그 세션이
    아직 원장에 없어(완료 세션만 write-through) 지금은 불가능하다.
    """
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore

    store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(us_state_dir))
    if not store.load_cached_trading_days():
        return {}, False
    series = store.close_series(symbols, start=sessions[0], end=sessions[-1])
    return (
        {symbol: dict(rows) for symbol, rows in series.items() if rows},
        True,
    )


# US 정산 corporate-action 격리 임계 = |signed_return| (5 개장일 gross). 이 이상이면 그 심볼의
# 5 세션 창을 그대로 믿지 않고 **미정산 격리**한다(감사 A10).
#
# 왜 US 에만 있나: US 신호의 **기준가**는 KIS 미장 시세(원시·미조정)이고 **결과가**는 yfinance
# ``auto_adjust`` 원장(조정)이라 두 축의 조정기준이 다르다. 그 사이에 분할이 나면 outcome/reference
# 가 분할 배수만큼 어긋나 WIN/LOSS 가 통째로 뒤집힌다(2:1 = -50%, 4:1 = -75%). KR 은 양쪽 다
# 미조정 축이고 provider 가드가 앞단에서 series 를 비우므로 같은 문제가 없고, KR 은 5 세션 연속
# 상한가(+30%×3)로 0.5 를 정상 초과할 수 있어 같은 임계를 두면 오격리가 된다.
#
# 0.5 = 최소 분할비(2:1)의 어긋남과 정확히 같은 크기다. 잔여(정직): 5 세션 +50% 인 정상 급등도
# 격리되고(측정 표본에서 빠진다 = 상방 절단), 2:1 미만 조정(특별배당 락)은 통과한다. 근본 수리는
# 기준가·결과가를 같은 조정 축으로 맞추는 것인데, 발행 시점에는 원장이 아직 그 세션을 담지
# 않아(원장은 완료 세션 write-through) 지금은 불가능하다 — 그래서 이 가드가 정직한 차선이다.
_US_CORPORATE_ACTION_ABS_RETURN = 0.5


# ── 기준선 팔: 세션쌍 유니버스 상승비율(W6-a) ──────────────────────────────────────────
# 스코어카드의 적중률은 "그 날 시장이 올랐나"와 "신호가 맞았나"를 구분하지 못한다. 여기서 같은
# 발행→정산 세션쌍의 **원장 전 종목** 상승/하락/보합을 세어 무정보 기준선을 만든다. 결과 세션이
# 완료된 뒤(정산 시점)에만 계산하므로 look-ahead 가 0 이고, 종가 판독은 신호 정산과 **같은 reader**
# (KR ``history_fetch`` · US ``close_series``)를 쓴다 — 신호에 걸리는 조정기준·분할 가드가 기준선
# 모집단에도 똑같이 걸린다.
#
# ⚠️ 유니버스 심볼 열거만 각 store 의 per-date 판독기(``_load_file``/``_load_bars``)를 직접 부른다:
# 두 store 모두 "그 날짜의 전 종목" 공개 API 가 없고, 파일 포맷을 여기서 재구현하는 것은 저장소
# 규약이 금지한다(``candidate_grade_forward``: "캐시 파일 포맷 판독은 각 시장의 store 가 소유한다").
# 판독기가 사라지면 지어내지 않고 ``LEDGER_UNIVERSE_UNREADABLE`` 로 보고한다. 공개
# ``bars_on(date)`` 승격은 그 store 소유자의 몫이다.
_BASELINE_READERS = {MARKET_KR: "_load_file", MARKET_US: "_load_bars"}
# 한 정산 패스가 소급 계산하는 세션쌍 상한. 첫 실행에서 원장 전체를 훑지 않게 묶고, 남은 코호트는
# 다음 패스가 이어받는다(요약의 ``cohorts_missing_baseline`` 이 남은 수를 말한다).
_BASELINE_MAX_COHORTS_PER_PASS = 10


def _ledger_session_symbols(store: Any, session: str, *, market: str) -> frozenset[str] | None:
    """그 세션 원장 파일의 종목 집합. 판독기 부재·빈 파일 → None(빈 유니버스로 위장 금지)."""
    loader = getattr(store, _BASELINE_READERS[market], None)
    if not callable(loader):
        return None
    try:
        bars = loader(session)
    except (OSError, ValueError, TypeError):
        return None
    if not isinstance(bars, Mapping) or not bars:
        return None
    return frozenset(str(key) for key in bars)


def _count_pair_moves(
    closes_by_symbol: Mapping[str, Mapping[str, Any]], *, issued: str, outcome: str
) -> dict[str, int]:
    """세션쌍 종가 → 상승·하락·보합 수. 두 종가가 다 있는 종목만 센다."""
    counts = {"up": 0, "down": 0, "flat": 0}
    for closes in closes_by_symbol.values():
        start = _finite(closes.get(issued))
        end = _finite(closes.get(outcome))
        if start is None or end is None or start <= 0 or end <= 0:
            continue
        if end > start:
            counts["up"] += 1
        elif end < start:
            counts["down"] += 1
        else:
            counts["flat"] += 1
    return counts


def _pair_price_basis(first: str | None, second: str | None) -> str:
    """세션쌍의 조정기준 계보. 다르면 섞였다는 사실을 그대로 남긴다(수치를 고치지 않는다)."""
    left = first or "unknown"
    right = second or "unknown"
    return left if left == right else f"MIXED:{left}+{right}"


def _kr_session_pair_baseline(
    state_dir: str | Path | None, *, issued: str, outcome: str
) -> tuple[dict[str, Any] | None, str]:
    """KR 세션쌍 기준선 — ``market_ohlcv_history`` 원장 전 종목 종가 대비 종가."""
    from stockbot.markets.kr.sources.krx_ohlcv_cache import MarketOhlcvCache

    cache = MarketOhlcvCache(
        market_ohlcv_cache_dir(state_dir), submarkets=("KOSPI", "KOSDAQ"), prefix="KR"
    )
    loaded = set(cache.load_cached_trading_days(since=issued, end_date=outcome))
    if issued not in loaded or outcome not in loaded:
        return None, "LEDGER_SESSION_MISSING"
    start_symbols = _ledger_session_symbols(cache, issued, market=MARKET_KR)
    end_symbols = _ledger_session_symbols(cache, outcome, market=MARKET_KR)
    if start_symbols is None or end_symbols is None:
        return None, "LEDGER_UNIVERSE_UNREADABLE"
    common = start_symbols & end_symbols
    if not common:
        return None, "LEDGER_UNIVERSE_EMPTY"
    closes = {
        symbol: {bar.date: bar.close for bar in cache.history_fetch(issued, outcome, symbol)}
        for symbol in sorted(common)
    }
    counts = _count_pair_moves(closes, issued=issued, outcome=outcome)
    if counts["up"] + counts["down"] <= 0:
        return None, "LEDGER_NO_DECIDED_MEMBERS"
    start_envelope = cache.envelope(issued)
    end_envelope = cache.envelope(outcome)
    return {
        **counts,
        "price_basis": _pair_price_basis(
            start_envelope.price_basis if start_envelope else None,
            end_envelope.price_basis if end_envelope else None,
        ),
        "source": BASELINE_SOURCE_BY_MARKET[MARKET_KR],
    }, "OK"


def _us_session_pair_baseline(
    us_state_dir: str | Path | None, *, issued: str, outcome: str
) -> tuple[dict[str, Any] | None, str]:
    """US 세션쌍 기준선 — ``us_market_ohlcv_history`` 원장 전 종목 종가 대비 종가."""
    from stockbot.markets.us.sources.us_ohlcv_history_store import UsMarketOhlcvStore

    store = UsMarketOhlcvStore(us_market_ohlcv_cache_dir(us_state_dir))
    loaded = set(store.load_cached_trading_days(since=issued, end_date=outcome))
    if issued not in loaded or outcome not in loaded:
        return None, "LEDGER_SESSION_MISSING"
    start_symbols = _ledger_session_symbols(store, issued, market=MARKET_US)
    end_symbols = _ledger_session_symbols(store, outcome, market=MARKET_US)
    if start_symbols is None or end_symbols is None:
        return None, "LEDGER_UNIVERSE_UNREADABLE"
    common = start_symbols & end_symbols
    if not common:
        return None, "LEDGER_UNIVERSE_EMPTY"
    series = store.close_series(sorted(common), start=issued, end=outcome)
    counts = _count_pair_moves(
        {symbol: dict(rows) for symbol, rows in series.items()},
        issued=issued, outcome=outcome,
    )
    if counts["up"] + counts["down"] <= 0:
        return None, "LEDGER_NO_DECIDED_MEMBERS"
    return {
        **counts,
        "price_basis": _pair_price_basis(
            store.price_basis(issued), store.price_basis(outcome)
        ),
        "source": BASELINE_SOURCE_BY_MARKET[MARKET_US],
    }, "OK"


def _record_session_baselines(
    store: SignalScorecardStore,
    *,
    market: str,
    sessions: Sequence[str],
    baseline_fn: Any,
    now: datetime,
) -> dict[str, Any]:
    """이 시장의 **기준선 없는 정산 코호트**를 계산해 원장에 기록한다(정산 패스 뒤).

    이 패스의 캘린더 안에 두 세션이 모두 있는 코호트만 다룬다 — 창 밖 세션쌍은 그 패스가 종가를
    확인한 범위가 아니므로 다음 패스(캘린더가 그 날짜를 덮을 때)로 넘긴다.
    """
    known = set(sessions)
    computed_at = now.astimezone(UTC).isoformat()
    try:
        cohorts = store.unbaselined_cohorts(market=market)
    except (OSError, sqlite3.Error, ValueError) as exc:
        return {"status": "STORE_ERROR", "reason": type(exc).__name__}
    eligible = [
        row for row in cohorts
        if str(row.get("issued_session") or "") in known
        and str(row.get("outcome_session") or "") in known
    ]
    unavailable: dict[str, int] = {}
    report: dict[str, Any] = {
        "status": "OK",
        "revision": BASELINE_REVISION,
        "cohorts_pending": len(cohorts),
        "cohorts_out_of_window": len(cohorts) - len(eligible),
        "recorded": 0,
        "unchanged": 0,
        "conflict": 0,
    }
    for row in eligible[:_BASELINE_MAX_COHORTS_PER_PASS]:
        issued = str(row["issued_session"])
        outcome = str(row["outcome_session"])
        try:
            counts, reason = baseline_fn(issued=issued, outcome=outcome)
        except (OSError, RuntimeError, ValueError, TypeError, KeyError) as exc:
            # 기준선 계산 실패가 **정산을 죽이지 않는다** — 사유를 세고 다음 코호트로 간다
            # (정산은 이미 끝났고, 기준선 없는 코호트는 요약에서 MISSING 으로 보인다).
            counts, reason = None, f"LEDGER_READ_FAILED:{type(exc).__name__}"
        if counts is None:
            unavailable[reason] = unavailable.get(reason, 0) + 1
            continue
        try:
            status = store.record_session_baseline(
                market=market,
                issued_session=issued,
                outcome_session=outcome,
                up_count=counts["up"],
                down_count=counts["down"],
                flat_count=counts["flat"],
                universe=BASELINE_UNIVERSE_LEDGER,
                source=str(counts["source"]),
                price_basis=str(counts["price_basis"]),
                computed_at_utc=computed_at,
            )
        except (OSError, sqlite3.Error, ValueError) as exc:
            key = f"RECORD_FAILED:{type(exc).__name__}"
            unavailable[key] = unavailable.get(key, 0) + 1
            continue
        report[{"RECORDED": "recorded", "UNCHANGED": "unchanged", "CONFLICT": "conflict"}[status]] += 1
    report["unavailable"] = dict(sorted(unavailable.items()))
    return report


def _corporate_action_suspects(
    store: SignalScorecardStore,
    *,
    rows: Sequence[Mapping[str, Any]],
    closes: Mapping[str, Mapping[str, float]],
    sessions: Sequence[str],
    limit: float,
) -> dict[str, int]:
    """(심볼 → 격리할 신호 수) — 도래한 미정산 신호의 |수익률| 이 임계 이상인 것.

    정산 **전에** 판정해 그 심볼의 종가를 원장 판정기에 넘기지 않는다. 스코어카드는 불변 원장이라
    한 번 WIN/LOSS 로 확정되면 되돌릴 수 없기 때문이다 — 의심스러운 단면은 확정하지 않고 PENDING
    으로 남겨 사유와 함께 보고한다(다음 패스에서 같은 판정이 반복된다 = 조용히 사라지지 않는다).
    """
    index = {session: position for position, session in enumerate(sessions)}
    suspects: dict[str, int] = {}
    for row in rows:
        signal_id = str(row.get("signal_id") or "")
        # 원장 조회(연결 1회/행) 전에 저널 사실로 걸러낸다 — 종가가 없거나 캘린더 밖인 행은
        # 어차피 정산 대상이 아니므로 열 필요가 없다(저널은 수천 행까지 자란다).
        if not signal_id or str(row.get("symbol") or "") not in closes:
            continue
        if str(row.get("issued_session") or "") not in index:
            continue
        try:
            record = store.get(signal_id)
        except (OSError, sqlite3.Error):
            continue
        if record is None or record.get("outcome_status") != "PENDING":
            continue
        symbol = str(record.get("symbol") or "")
        symbol_closes = closes.get(symbol)
        reference = _finite(record.get("reference_price"))
        start = index.get(str(record.get("issued_session") or ""))
        horizon = record.get("horizon_sessions")
        if not symbol_closes or reference is None or reference <= 0 or start is None:
            continue
        if not isinstance(horizon, int) or horizon <= 0:
            continue
        window = list(sessions[start + 1 : start + 1 + horizon])
        if len(window) < horizon:
            continue
        outcome = _finite(symbol_closes.get(window[-1]))
        if outcome is None or outcome <= 0:
            continue
        if abs(outcome / reference - 1.0) >= limit:
            suspects[symbol] = suspects.get(symbol, 0) + 1
    return suspects


def _settle_one_market(
    store: SignalScorecardStore,
    *,
    market: str,
    rows: Sequence[Mapping[str, Any]],
    calendar: Any,
    now: datetime,
    closes_fn: Any,
    corporate_action_abs_return: float | None = None,
    baseline_fn: Any = None,
) -> dict[str, Any]:
    """한 시장의 정산 1패스. 다른 시장 행은 리포트에서 제외한다(사유 카운트 오염 방지).

    ``store.settle_due_signals`` 는 원장 전체의 PENDING 행을 훑으므로, 이 시장 캘린더에 없는 다른
    시장 행이 ``ISSUED_SESSION_NOT_IN_CALENDAR``/``SYMBOL_NOT_PROVIDED`` 로 섞여 나온다. 그 행들은
    **이 패스의 대상이 아니므로** 사유 집계에서 뺀다(정산 자체는 심볼 맵이 분리돼 안전하다 —
    이 패스는 자기 시장 심볼의 종가만 넘긴다).
    """
    symbols = sorted({str(row.get("symbol") or "") for row in rows if row.get("symbol")})
    oldest = min(str(row.get("issued_session") or "") for row in rows)
    try:
        start = datetime.strptime(oldest, "%Y%m%d").replace(tzinfo=UTC)
    except ValueError:
        return {
            "status": "BAD_JOURNAL", "settled": 0, "pending": len(rows),
            "reason": f"세션 키 손상: {oldest!r}", "signals": len(rows),
        }
    sessions = _calendar_sessions(calendar, start=start, end=now)
    if not sessions:
        return {
            "status": "NO_CALENDAR", "settled": 0, "pending": len(rows),
            "reason": f"{market} 거래일 캘린더 미가용 — 요일 추정으로 정산하지 않는다",
            "signals": len(rows),
        }
    closes, ledger_present = closes_fn(symbols=symbols, sessions=sessions)
    if not ledger_present:
        return {
            "status": "NO_CLOSES", "settled": 0, "pending": len(rows),
            "reason": f"{market}_CLOSES_UNAVAILABLE",
            "unsettled_reasons": {f"{market}_CLOSES_UNAVAILABLE": len(rows)},
            "sessions": len(sessions), "symbols_with_closes": 0, "signals": len(rows),
        }
    quarantined: dict[str, int] = {}
    if corporate_action_abs_return is not None:
        quarantined = _corporate_action_suspects(
            store, rows=rows, closes=closes, sessions=sessions,
            limit=corporate_action_abs_return,
        )
        if quarantined:
            # 그 심볼의 종가를 아예 넘기지 않는다 → 원장은 PENDING 을 유지한다(확정 금지).
            closes = {
                symbol: values for symbol, values in closes.items()
                if symbol not in quarantined
            }
    report = store.settle_due_signals(closes, expected_sessions=sessions)
    mine = set(symbols)
    unsettled_reasons: dict[str, int] = {}
    unsettled_mine = 0
    for row in report.get("unsettled") or []:
        symbol = str(row.get("symbol") or "")
        if symbol not in mine:
            continue
        unsettled_mine += 1
        # 격리한 심볼은 원장 입장에서 "종가 미제공"이지만 그 사유는 우리가 안다 — 진짜 결측과
        # 섞으면 "왜 정산이 안 됐나"가 지워진다.
        reason = (
            "CORPORATE_ACTION_SUSPECT" if symbol in quarantined
            else str(row.get("reason") or "UNKNOWN")
        )
        unsettled_reasons[reason] = unsettled_reasons.get(reason, 0) + 1
    return {
        "status": "OK",
        "settled": int(report.get("settled") or 0),
        "pending": unsettled_mine,
        "corrupt_closes": int(report.get("corrupt_closes") or 0),
        "unsettled_reasons": dict(sorted(unsettled_reasons.items())),
        "corporate_action_quarantined_symbols": dict(sorted(quarantined.items())),
        "sessions": len(sessions),
        "symbols_with_closes": len(closes),
        "signals": len(rows),
        # 기준선 팔(W6-a) — 방금 확정된 세션쌍의 무정보 기준선을 **같은 패스에서** 계산한다.
        # 정산과 분리하면 "적중률은 있는데 비교 대상이 없는" 상태가 다시 생긴다.
        "baseline": (
            _record_session_baselines(
                store, market=market, sessions=sessions, baseline_fn=baseline_fn, now=now,
            )
            if baseline_fn is not None
            else {"status": "NOT_WIRED", "reason": f"{market} 기준선 원장 판독기 미주입"}
        ),
    }


def settle_external_context_signals(
    *,
    state_dir: str | Path | None,
    learning_dir: str | Path | None,
    now: datetime,
    calendar: Any = None,
    us_state_dir: str | Path | None = None,
    us_calendar: Any = None,
) -> dict[str, Any]:
    """발행 신호를 **시장별** exact 5 세션 종가로 정산한다(네트워크 0 · 로컬 원장 판독만).

    구 "KR 전용 v1 경계"는 해제됐다: US 신호는 US per-date OHLCV 원장
    (:class:`us_trade.observe.providers.us_ohlcv_history_store.UsMarketOhlcvStore`) + NYSE 규칙
    캘린더(:class:`trade.shared.us_calendar.UsTradingCalendar`)로 같은 계약(정확히 5 개장일 뒤
    종가)으로 정산한다. 원장이 아직 없으면(첫 US 스캔 전) 지어낸 종가 대신
    ``US_CLOSES_UNAVAILABLE`` 로 센다.

    시장별로 캘린더와 종가 원장이 다르므로 패스도 시장당 하나다. 각 패스는 자기 시장 심볼의
    종가만 넘기므로 다른 시장 행이 잘못 정산될 수 없고(심볼 축이 분리), 리포트도 자기 행만 센다.

    ``us_state_dir`` 미지정 시 :func:`us_context_roots` 파생(KR state 루트 옆의 ``us/state``)을 쓴다.

    정산과 **같은 패스에서** 세션쌍 기준선(그 발행→정산 쌍의 원장 유니버스 상승비율)을 계산해
    기록한다(W6-a). 결과 세션 종가가 확정된 뒤에만 계산하므로 look-ahead 가 0 이고, 기준선이 없는
    적중률은 그 날 시장이 오른 것과 구분되지 않는다 — 그래서 선택 사양이 아니라 정산의 일부다.
    """
    path = signal_scorecard_path(learning_dir)
    if not path.exists():
        return {"status": "NO_STORE", "settled": 0, "reason": "스코어카드 원장 없음"}
    doc = load_external_context_bundles(state_dir)
    journal = _journal_rows(doc or {})
    if not journal:
        return {"status": "NO_JOURNAL", "settled": 0, "reason": "발행 저널 없음"}
    if calendar is None:
        from stockbot.markets.kr.calendar.kr_calendar import xkrx_calendar_or_none

        calendar = xkrx_calendar_or_none()
    if us_state_dir is None:
        roots = us_context_roots(state_dir)
        us_state_dir = roots.state_dir if roots is not None else None
    rows_by_market: dict[str, list[Mapping[str, Any]]] = {}
    for row in journal:
        # 시장 미기재 = 구 저널 행(시장 축 도입 전) → KR. 그 시절 발행은 KR 전용이었다.
        market = str(row.get("market") or MARKET_KR).strip().upper()
        rows_by_market.setdefault(market, []).append(row)
    store = SignalScorecardStore(path)
    markets: dict[str, Any] = {}
    for market, rows in sorted(rows_by_market.items()):
        if market == MARKET_KR:
            markets[market] = _settle_one_market(
                store, market=market, rows=rows, calendar=calendar, now=now,
                closes_fn=lambda **kw: (_kr_closes(state_dir, **kw), True),
                baseline_fn=lambda **kw: _kr_session_pair_baseline(state_dir, **kw),
            )
        elif market == MARKET_US:
            markets[market] = _settle_one_market(
                store, market=market, rows=rows,
                calendar=us_calendar if us_calendar is not None else _us_calendar_or_none(),
                now=now,
                closes_fn=lambda **kw: _us_closes(us_state_dir, **kw),
                corporate_action_abs_return=_US_CORPORATE_ACTION_ABS_RETURN,
                baseline_fn=lambda **kw: _us_session_pair_baseline(us_state_dir, **kw),
            )
        else:
            # 시장을 모르는 행은 캘린더를 고를 수 없다(KR 로 위장 금지 — 발행측이 이미 막지만
            # 구 문서의 잔여 행이 있을 수 있다).
            markets[market] = {
                "status": "UNKNOWN_MARKET", "settled": 0, "pending": len(rows),
                "reason": "시장 미상 — 정산 캘린더를 고를 수 없다", "signals": len(rows),
            }
    ran = [name for name, report in markets.items() if report.get("status") == "OK"]
    if ran:
        status = "OK"
    elif len(markets) == 1:
        status = str(next(iter(markets.values())).get("status") or "UNKNOWN")
    else:
        status = "NO_SETTLEMENT"
    merged_reasons: dict[str, int] = {}
    baseline_recorded = 0
    baseline_pending = 0
    for report in markets.values():
        for reason, count in (report.get("unsettled_reasons") or {}).items():
            merged_reasons[reason] = merged_reasons.get(reason, 0) + int(count)
        baseline = report.get("baseline")
        if isinstance(baseline, Mapping):
            baseline_recorded += int(baseline.get("recorded") or 0)
            baseline_pending += int(baseline.get("cohorts_pending") or 0)
    return {
        "status": status,
        # 기준선 팔의 진행 — 정산만 되고 비교 대상이 없는 코호트가 남았는지 한 눈에 보인다.
        "baseline_recorded": baseline_recorded,
        "baseline_cohorts_pending": baseline_pending,
        "settled": sum(int(report.get("settled") or 0) for report in markets.values()),
        "pending": sum(int(report.get("pending") or 0) for report in markets.values()),
        "corrupt_closes": sum(
            int(report.get("corrupt_closes") or 0) for report in markets.values()
        ),
        "unsettled_reasons": dict(sorted(merged_reasons.items())),
        "markets": markets,
    }


__all__ = [
    "BUNDLES_SCHEMA",
    "FEATURES_SCHEMA",
    "GROUP_UNAVAILABLE_NOTES",
    "JUDGMENT_PROMPT_REVISION",
    "JUDGMENT_SCHEMA",
    "JUDGMENT_TRANSPORT_PREFIX",
    "LLM_POLICY_VERSION_SUFFIX",
    "MARKET_KR",
    "MARKET_UNKNOWN",
    "MARKET_US",
    "SCORECARD_SECTION_SCHEMA",
    "SIGNAL_HORIZON_SESSIONS",
    "US_GROUP_UNAVAILABLE_NOTES",
    "US_SYMBOL_SOURCES",
    "ExternalEvidenceIndex",
    "JudgmentOutcome",
    "SymbolEvidence",
    "UsContextRoots",
    "build_evidence_index",
    "build_external_context_bundles",
    "build_features_section",
    "build_signal_scorecard_section",
    "build_symbol_evidence_sources",
    "bundle_evidence_fingerprint",
    "carry_forward_judgments",
    "collect_us_context_symbols",
    "llm_policy_version",
    "load_external_context_bundles",
    "load_external_context_summaries",
    "load_policy",
    "produce_symbol_judgment",
    "read_us_watchlist_symbols",
    "record_scorecard_signals",
    "refresh_external_context_features",
    "resolve_context_symbols",
    "select_judgment_targets",
    "settle_external_context_signals",
    "store_symbol_judgments",
    "symbol_judgment",
    "us_context_roots",
    "us_quote_marks",
]
