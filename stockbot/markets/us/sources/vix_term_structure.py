"""VIX 기간구조(term structure) 축 — Yahoo caret 지수 심볼 · DAY_LEVEL · 가중 0.

## 무엇을 재는가

VIX **수준** 하나로는 "지금 시장이 겁먹었나"만 읽힌다. 같은 15포인트라도 **단기가 장기보다 비싼
상태**(백워데이션)면 시장이 *임박한* 충격을 사고 있는 것이고, 그 반대(콘탱고)면 평시다. 그래서
같은 계열의 만기 사다리를 함께 읽는다:

  · ``^VIX1D``(1일) · ``^VIX9D``(9일) · ``^VIX``(30일) · ``^VIX3M``(93일) · ``^VIX6M``(6개월)
  · ``^VVIX`` = VIX 자체의 변동성(vol-of-vol) · ``^SKEW`` = OTM 풋 수요(테일 위험 프라이싱)

파생값은 **비율 3개 + 수준 1개**뿐이다(임의 임계 금지):
  · ``vix_vix3m`` = VIX ÷ VIX3M — **1.0 초과 = 백워데이션**(정의상 경계이지 튜닝값이 아니다)
  · ``vix9d_vix`` = VIX9D ÷ VIX — 초단기 구간의 같은 기울기
  · ``vvix_vix``  = VVIX ÷ VIX — 변동성 자체의 불확실성 상대치
  · ``skew``      = SKEW 지수 수준 그대로(발행처 정의: 100 = 로그정규, 높을수록 좌측 테일 프라이싱)

## 소스·약관 근거 (조사 W4 §1 · 2026-09-05)

엔드포인트 = ``query1.finance.yahoo.com/v8/finance/chart/<symbol>``. **저장소가 이미 같은 호스트·
같은 엔드포인트를 쓰고 있다** — ``trade/observe/providers/night_market.py`` 의 ``^VIX``
(:data:`night_market.VIX_YAHOO_SYMBOL`)·``KRW=X``·GDR, ``surface_export._fetch_yahoo_quotes_once``
의 US 선물. 즉 이 모듈은 **신규 호스트 노출을 만들지 않고** 이미 소비 중인 심볼 계열을 넓힌다.
Yahoo robots/ToS 원문은 **본 저장소가 직접 열람하지 않았다**(조사 §4-2 미확인 — 팀 C 가 ToS
2.4.ix 자동수집 조항을 인용했을 뿐이다). 그래서 이 모듈은 약관 판정을 내리지 않는다: 노출 등급
판단은 owner 소관(조사 §2 P2-5 "기존 회색 노출을 한 등급으로 관리할지")이고, 여기서는 **예의**만
코드로 강제한다 — :data:`MAX_FETCHES_PER_DAY` 회/일과 :data:`MIN_REFETCH_INTERVAL_SEC` 간격.
상한을 넘기면 fetch 하지 않고 마지막 관측을 사유와 함께 그대로 낸다(빈 화면 대신 나이가 드러나는
값 — night_market 과 같은 규율).

실호출 확정(2026-09-05 KST · 심볼당 1콜): ``^VIX`` 14.53 · ``^VIX9D`` 11.97 · ``^VIX3M`` 17.61 ·
``^VIX6M`` 19.89 · ``^VVIX`` 84.42 · ``^SKEW`` 151.58 · ``^VIX1D`` 12.03 — **전부 HTTP 200**.
``^VXN``(나스닥100 변동성)도 200 이었으나 **다른 기초자산**이라 이 축에 싣지 않는다(같은 사다리가
아니다 — 섞으면 비율이 의미를 잃는다).

## 분석 단위 = DAY_LEVEL (per-candidate vote 금지)

시장 전체 지표라 같은 날 모든 후보에서 값이 **동일**하다. 따라서
``trade/learn/measurement/reject_tracker/signal_unit_registry.py:1-14`` 의 불변식대로
``engine_vote`` 로 만들지 않는다(day-stratified 2x2 에 within-day contrast 가 없어 반보수적
이항검정을 만든다 — market_breadth·RG-M1 과 같은 취급). 측정은 :data:`DAY_RECORD_FIELDS` 의
**일 단위 관측 원장**(``history``)으로만 하고, 진입·랭킹·사이징 가중은 **0** 이다(이 모듈은
점수도 방향도 내지 않는다).

## 정직성 계약

1. 결손은 0 이 아니다 — 다리 하나가 없으면 그 비율은 ``None`` + ``blank_reason``.
2. 값에는 항상 관측 시각이 붙는다(``market_time_utc`` = Yahoo 가 알려준 거래소 시각,
   ``fetched_at_utc`` = 우리 조회 시각). 재조회 실패 시 시각을 현재로 갱신하지 않는다.
3. 일 원장은 **거래일당 마지막 관측 1행**으로 접는다(같은 날 여러 번 조회해도 행이 늘지 않는다).
   미국 휴장일 관측은 ``is_trading_day=false`` 로 남기고 지우지 않는다.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.markets.kr.sources.night_market import VIX_YAHOO_SYMBOL
from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar
from stockbot.shared.paths import vix_term_structure_path
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import market_trading_date, utc_now

log = get_logger(__name__)

VIX_TERM_SCHEMA = "vix_term_structure.v1"

# 하루 fetch 상한(예의) · 재조회 최소 간격. DAY_LEVEL 축이라 분 단위 갱신이 필요 없다.
MAX_FETCHES_PER_DAY = 6
MIN_REFETCH_INTERVAL_SEC = 1800.0
# 일 원장 보존 길이(≈ 2 US 거래연도). 측정은 forward join 이라 길이가 곧 표본이다.
HISTORY_MAX_ROWS = 500


@dataclass(frozen=True)
class VixLeg:
    """사다리 한 다리(만기 또는 보조 지수)."""

    key: str
    symbol: str
    label: str
    tenor_days: int | None   # None = 만기 축이 아닌 보조 지수(VVIX·SKEW)


# 사다리 정의(만기 오름차순 → 보조 지수). 라벨은 Yahoo fetch 계약의 ``(심볼, 라벨)`` 튜플용이다.
VIX_TERM_LEGS: tuple[VixLeg, ...] = (
    VixLeg("vix1d", "^VIX1D", "VIX 1일", 1),
    VixLeg("vix9d", "^VIX9D", "VIX 9일", 9),
    VixLeg("vix", VIX_YAHOO_SYMBOL, "VIX 30일", 30),
    VixLeg("vix3m", "^VIX3M", "VIX 3개월", 93),
    VixLeg("vix6m", "^VIX6M", "VIX 6개월", 186),
    VixLeg("vvix", "^VVIX", "VVIX(변동성의 변동성)", None),
    VixLeg("skew", "^SKEW", "SKEW(테일 프라이싱)", None),
)
VIX_TERM_SYMBOLS: tuple[tuple[str, str], ...] = tuple(
    (leg.symbol, leg.label) for leg in VIX_TERM_LEGS
)

STATUS_OK = "OK"
STATUS_NO_QUOTE = "NO_QUOTE"          # 이번 조회에 그 심볼 행이 오지 않았다
STATE_CONTANGO = "CONTANGO"
STATE_BACKWARDATION = "BACKWARDATION"
STATE_UNKNOWN = "UNKNOWN"

# 일 원장 1행의 필드 계약(측정 소비자용 SSOT — 필드 추가는 여기와 :func:`day_record` 를 함께).
DAY_RECORD_FIELDS: tuple[str, ...] = (
    "trading_date", "is_trading_day", "observed_at_utc",
    "vix", "vix9d", "vix3m", "vix1d", "vix6m", "vvix", "skew",
    "vix_vix3m", "vix9d_vix", "vvix_vix", "term_state",
)
_LEVEL_KEYS: tuple[str, ...] = ("vix", "vix9d", "vix3m", "vix1d", "vix6m", "vvix", "skew")
_RATIO_KEYS: tuple[str, ...] = ("vix_vix3m", "vix9d_vix", "vvix_vix")


def _finite(value: Any) -> float | None:
    """유한 float 이면 그 값, 아니면 None(NaN/inf/비수치를 값으로 싣지 않는다)."""
    try:
        number = float(value)
    except (TypeError, ValueError):
        return None
    return number if number == number and number not in (float("inf"), float("-inf")) else None


def _round(value: float | None, digits: int) -> float | None:
    return None if value is None else round(value, digits)


def _ratio(numerator: float | None, denominator: float | None) -> float | None:
    if numerator is None or denominator is None or denominator == 0.0:
        return None
    return numerator / denominator


def _mapping(value: Any) -> Mapping[str, Any]:
    return value if isinstance(value, Mapping) else {}


def derive_term_structure(
    rows: Sequence[Mapping[str, Any]],
    *,
    fetched_at_utc: str,
) -> dict[str, Any]:
    """Yahoo quote 행 목록 → 기간구조 관측 1건(네트워크 0 · 순수).

    ``rows`` 계약 = ``surface_export._fetch_yahoo_quotes_once`` 출력
    (``{"symbol","label","current","prev_close","change_pct","market_time_utc"}``).
    없는 다리는 **행을 만들되 값은 비우고** 사유를 단다(숨기지 않는다).
    """
    by_symbol: dict[str, Mapping[str, Any]] = {}
    for row in rows or []:
        if isinstance(row, Mapping) and row.get("symbol"):
            by_symbol[str(row["symbol"])] = row

    levels: list[dict[str, Any]] = []
    values: dict[str, float | None] = {}
    observed: list[str] = []
    for leg in VIX_TERM_LEGS:
        row = _mapping(by_symbol.get(leg.symbol))
        value = _finite(row.get("current"))
        values[leg.key] = value
        market_time = str(row.get("market_time_utc") or "").strip() or None
        if market_time:
            observed.append(market_time)
        levels.append({
            "key": leg.key,
            "symbol": leg.symbol,
            "label": leg.label,
            "tenor_days": leg.tenor_days,
            "value": _round(value, 2),
            "prev_close": _round(_finite(row.get("prev_close")), 2),
            "change_pct": _round(_finite(row.get("change_pct")), 2),
            "market_time_utc": market_time,
            "status": STATUS_OK if value is not None else STATUS_NO_QUOTE,
            "blank_reason": None if value is not None else (
                f"{leg.symbol} 시세 미수신 — 이번 조회에 해당 행이 없다."
            ),
        })

    computed = {
        "vix_vix3m": _ratio(values.get("vix"), values.get("vix3m")),
        "vix9d_vix": _ratio(values.get("vix9d"), values.get("vix")),
        "vvix_vix": _ratio(values.get("vvix"), values.get("vix")),
    }
    bases = {
        "vix_vix3m": "VIX ÷ VIX3M — 1.0 초과 = 백워데이션(정의상 경계)",
        "vix9d_vix": "VIX9D ÷ VIX — 초단기 구간 기울기",
        "vvix_vix": "VVIX ÷ VIX — 변동성의 변동성 상대치",
    }
    missing = {
        "vix_vix3m": "VIX 또는 VIX3M 결손.",
        "vix9d_vix": "VIX9D 또는 VIX 결손.",
        "vvix_vix": "VVIX 또는 VIX 결손.",
    }
    ratios = {
        key: {
            "value": _round(computed[key], 4),
            "basis": bases[key],
            "blank_reason": None if computed[key] is not None else missing[key],
        }
        for key in _RATIO_KEYS
    }
    term_ratio = computed["vix_vix3m"]
    if term_ratio is None:
        state, state_reason = STATE_UNKNOWN, "VIX/VIX3M 비율 미확보 — 기간구조 판정 불가."
    elif term_ratio > 1.0:
        state, state_reason = STATE_BACKWARDATION, None
    else:
        state, state_reason = STATE_CONTANGO, None

    available = sum(1 for level in levels if level["status"] == STATUS_OK)
    return {
        "schema": VIX_TERM_SCHEMA,
        "status": "OBSERVED" if available else "EMPTY",
        "source": "yahoo v8 chart (caret index symbols)",
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
        "levels": levels,
        "ratios": ratios,
        "term_state": state,
        "term_state_reason": state_reason,
        "available_count": available,
        "leg_count": len(VIX_TERM_LEGS),
        "fetched_at_utc": fetched_at_utc,
        "as_of": max(observed) if observed else fetched_at_utc,
        "observed_at_utc": max(observed) if observed else None,
        "blank_reason": (
            None if available
            else "변동성 사다리 전 심볼 결손 — 각 다리의 사유를 확인한다."
        ),
    }


def day_record(payload: Mapping[str, Any], *, now: datetime) -> dict[str, Any]:
    """관측 1건 → 일 원장 1행(:data:`DAY_RECORD_FIELDS` 계약).

    ``trading_date`` = 관측 시각의 **거래소 로컬(ET) 날짜**이고, 그날이 NYSE 거래일인지는
    ``is_trading_day`` 로 따로 싣는다 — 휴장일 관측을 거래일로 위장하지도, 버리지도 않는다.
    """
    levels = {
        str(level.get("key")): level.get("value")
        for level in payload.get("levels") or [] if isinstance(level, Mapping)
    }
    ratios = _mapping(payload.get("ratios"))
    trading_date = market_trading_date("US", now)
    record = {
        "trading_date": trading_date,
        "is_trading_day": UsTradingCalendar().is_open_day(trading_date.replace("-", "")),
        "observed_at_utc": payload.get("observed_at_utc") or payload.get("fetched_at_utc"),
    }
    record.update({key: levels.get(key) for key in _LEVEL_KEYS})
    record.update({key: _mapping(ratios.get(key)).get("value") for key in _RATIO_KEYS})
    record["term_state"] = payload.get("term_state")
    return record


def fold_history(
    history: Sequence[Mapping[str, Any]], record: Mapping[str, Any],
) -> list[dict[str, Any]]:
    """거래일당 **마지막 관측 1행**으로 접은 일 원장(오름차순·:data:`HISTORY_MAX_ROWS` 상한)."""
    folded: dict[str, dict[str, Any]] = {}
    for row in history or []:
        if isinstance(row, Mapping) and row.get("trading_date"):
            folded[str(row["trading_date"])] = dict(row)
    folded[str(record["trading_date"])] = dict(record)
    ordered = [folded[key] for key in sorted(folded)]
    return ordered[-HISTORY_MAX_ROWS:]


def _fetch_budget(cache: Mapping[str, Any] | None, *, now: datetime) -> dict[str, Any]:
    """오늘(UTC) 소진한 fetch 수와 마지막 시도 시각(파일이 SSOT — 프로세스 재기동에도 유지)."""
    budget = _mapping(cache).get("fetch_budget")
    today = now.astimezone(UTC).date().isoformat()
    if not isinstance(budget, Mapping) or str(budget.get("utc_date") or "") != today:
        return {"utc_date": today, "count": 0, "last_attempt_at_utc": None}
    try:
        count = int(budget.get("count") or 0)
    except (TypeError, ValueError):
        count = 0
    return {
        "utc_date": today,
        "count": max(0, count),
        "last_attempt_at_utc": budget.get("last_attempt_at_utc"),
    }


def _parse_iso(value: Any) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        moment = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    return moment if moment.tzinfo else moment.replace(tzinfo=UTC)


def skip_reason(budget: Mapping[str, Any], *, now: datetime) -> str | None:
    """이번 회차에 fetch 를 **건너뛸** 사유(없으면 None). 예의 상한의 유일한 판정 지점."""
    if int(budget.get("count") or 0) >= MAX_FETCHES_PER_DAY:
        return (
            f"오늘 fetch 상한 {MAX_FETCHES_PER_DAY}회 소진 — 마지막 관측을 그대로 유지한다"
            "(값에 붙은 시각이 나이를 드러낸다)."
        )
    last = _parse_iso(budget.get("last_attempt_at_utc"))
    if last is not None and (now - last).total_seconds() < MIN_REFETCH_INTERVAL_SEC:
        return f"최소 재조회 간격 {int(MIN_REFETCH_INTERVAL_SEC)}s 미경과 — 마지막 관측 유지."
    return None


class VixTermStructureProvider:
    """VIX 기간구조 수집기(일 단위·durable JSON 1파일).

    ``yahoo_fetch`` 는 **필수 주입**이다 — Yahoo v8 chart meta 조회의 SSOT 는
    ``surface_export._fetch_yahoo_quotes_once`` 이고 여기서 재구현하면 헤더·타임아웃·파싱이
    이원화된다(night_market 과 같은 규약).

    ``collect`` 는 예의 상한을 넘거나 조회가 실패하면 **파일을 지우지 않고** 마지막 관측에
    ``skip_reason``/``error`` 만 갱신해 다시 쓴다(조용한 빈 화면 금지).
    """

    def __init__(
        self,
        *,
        yahoo_fetch: Callable[[tuple[tuple[str, str], ...]], list[dict[str, Any]]],
        observe_dir: str | Path | None = None,
    ) -> None:
        self._yahoo_fetch = yahoo_fetch
        self._path = vix_term_structure_path(observe_dir)

    @property
    def path(self) -> Path:
        return self._path

    def collect(self, *, now: datetime | None = None) -> dict[str, Any]:
        moment = now or utc_now()
        if moment.tzinfo is None:
            moment = moment.replace(tzinfo=UTC)
        cache = read_json_or_none(self._path)
        cached = cache if isinstance(cache, dict) else None
        budget = _fetch_budget(cached, now=moment)

        skip = skip_reason(budget, now=moment)
        if skip is not None and cached is not None:
            payload = {**cached, "fetch_budget": budget, "skip_reason": skip}
            write_json(self._path, payload)
            return payload

        fetched_at = moment.astimezone(UTC).isoformat().replace("+00:00", "Z")
        budget = {**budget, "count": budget["count"] + 1, "last_attempt_at_utc": fetched_at}
        try:
            rows = self._yahoo_fetch(VIX_TERM_SYMBOLS)
        except Exception as exc:  # 축 단위 fail-soft — 마지막 관측을 사유와 함께 보존한다
            log.debug("vix_term_fetch_failed", extra={"error": repr(exc)[:120]})
            payload = self._failure_payload(cached, budget, exc)
            write_json(self._path, payload)
            return payload

        payload = derive_term_structure(rows, fetched_at_utc=fetched_at)
        history = (cached or {}).get("history")
        history = history if isinstance(history, list) else []
        # 전 다리 결손이면 일 원장에 빈 행을 남기지 않는다(값 없는 관측은 관측이 아니다).
        payload["history"] = (
            fold_history(history, day_record(payload, now=moment))
            if payload["available_count"] else history
        )
        payload["fetch_budget"] = budget
        payload["skip_reason"] = None
        payload["error"] = None
        write_json(self._path, payload)
        return payload

    @staticmethod
    def _failure_payload(
        cached: Mapping[str, Any] | None, budget: Mapping[str, Any], exc: Exception,
    ) -> dict[str, Any]:
        if cached is not None:
            return {
                **cached, "fetch_budget": dict(budget), "skip_reason": None,
                "error": f"조회 실패({type(exc).__name__}) — 마지막 관측 유지.",
            }
        return {
            "schema": VIX_TERM_SCHEMA, "status": "UNAVAILABLE",
            "source": "yahoo v8 chart (caret index symbols)",
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
            "levels": [], "ratios": {}, "term_state": STATE_UNKNOWN,
            "term_state_reason": "첫 수집 실패 — 관측 없음.",
            "available_count": 0, "leg_count": len(VIX_TERM_LEGS),
            "fetched_at_utc": None, "as_of": None, "observed_at_utc": None,
            "history": [], "fetch_budget": dict(budget), "skip_reason": None,
            "error": f"조회 실패({type(exc).__name__}).",
            "blank_reason": "변동성 사다리 첫 수집이 실패했다.",
        }


def load_term_structure(observe_dir: str | Path | None = None) -> dict[str, Any] | None:
    """durable 관측 판독(부재 = None — 호출자가 사유를 붙인다)."""
    payload = read_json_or_none(vix_term_structure_path(observe_dir))
    return payload if isinstance(payload, dict) else None


# 사실 시트·표면 카드가 쓰는 **소축 투영**(프롬프트 예산 안에서 한 줌). 사다리 전량이 아니라
# 판단 배경으로 읽히는 4값 + 신선도만 낸다 — 나머지는 durable 파일이 계속 소유한다.
FACTS_STALE_AFTER_HOURS = 36.0


def project_for_facts(
    payload: Mapping[str, Any] | None, *, now: datetime | None = None,
) -> dict[str, Any]:
    """관측 → 사실 시트 소축(부재·결손·낡음을 **사유 문자열**로 낸다 · 조용한 0 금지)."""
    if not isinstance(payload, Mapping) or not payload:
        return {
            "status": "UNAVAILABLE",
            "blank_reason": "변동성 기간구조 관측 파일이 없다(수집 슬롯 미가동).",
            "analysis_unit": "DAY_LEVEL", "decision_weight": 0.0,
        }
    levels = {
        str(level.get("key")): level.get("value")
        for level in payload.get("levels") or [] if isinstance(level, Mapping)
    }
    ratios = _mapping(payload.get("ratios"))
    as_of = payload.get("as_of")
    moment = now or utc_now()
    if moment.tzinfo is None:
        moment = moment.replace(tzinfo=UTC)
    observed = _parse_iso(as_of)
    age_hours = (moment - observed).total_seconds() / 3600.0 if observed is not None else None
    stale = age_hours is not None and age_hours > FACTS_STALE_AFTER_HOURS
    # ⚠️ 키 **순서가 계약**이다: 사실 시트의 조임 사다리(desk_trader_advisor ``_SectionRung``)는
    # 앞에서부터 ``max_fields`` 개만 남긴다(최대 조임 = 3개). 그래서 판정(term_state)·근거 수치
    # (vix_vix3m)·결손 사유가 앞이고, 원자료 수준값과 메타는 뒤다.
    return {
        "term_state": payload.get("term_state"),
        "vix_vix3m": _mapping(ratios.get("vix_vix3m")).get("value"),
        "blank_reason": (
            f"관측이 {_round(age_hours, 1)}시간 전이다"
            f"(기준 {FACTS_STALE_AFTER_HOURS}h) — 현재 상태로 읽지 말 것."
            if stale else payload.get("blank_reason")
        ),
        "status": "STALE" if stale else payload.get("status"),
        "as_of": as_of,
        "note": "시장 전체 축(DAY_LEVEL)이며 종목별 신호가 아니다. 가중 0 — 진입·사이징에 쓰지 않는다.",
        "vix": levels.get("vix"),
        "vix3m": levels.get("vix3m"),
        "vvix_vix": _mapping(ratios.get("vvix_vix")).get("value"),
        "skew": levels.get("skew"),
        "analysis_unit": "DAY_LEVEL",
        "decision_weight": 0.0,
    }


__all__ = [
    "DAY_RECORD_FIELDS",
    "FACTS_STALE_AFTER_HOURS",
    "HISTORY_MAX_ROWS",
    "MAX_FETCHES_PER_DAY",
    "MIN_REFETCH_INTERVAL_SEC",
    "STATE_BACKWARDATION",
    "STATE_CONTANGO",
    "STATE_UNKNOWN",
    "VIX_TERM_LEGS",
    "VIX_TERM_SCHEMA",
    "VIX_TERM_SYMBOLS",
    "VixLeg",
    "VixTermStructureProvider",
    "day_record",
    "derive_term_structure",
    "fold_history",
    "load_term_structure",
    "project_for_facts",
    "skip_reason",
]
