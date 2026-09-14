"""전일 미국장 브리핑 캐시 — Finnhub 스냅샷(ETF 3종)+시장 뉴스를 KST 일 1회 fetch·영속(표시 전용).

owner 2026-07-19: "미장 소식이 브리핑에 안 들어온다" — FinnhubClient(us_trade/observe/providers/
finnhub_client.py)는 있었으나 소비처 0. 이 모듈이 그 첫 소비처다: KR trade 러너의 export 데몬이
매 사이클 :func:`refresh_us_market_brief` 를 호출하고, 함수는 **KST 날짜 일 캐시**(같은 날 = 파일
읽기만·fetch 0)로 하루 1회만 Finnhub 를 친다. surface_export 가 캐시를 화이트리스트 투영 →
대시보드 "전일 미국장" 카드. 매매 무접촉(표시 전용 — 컨텍스트 소비 배선은 별도 결정).

fail-soft 전 계층: 키 부재(FINNHUB_API_KEY) = None(honest·경고 1회 로그) · fetch 실패 = 구 캐시
유지(있으면) 또는 None · 캐시 파손 = 재fetch. 절대 raise 하지 않는다(export 데몬 무중단 계약).
"""
from __future__ import annotations

import json
import logging
import math
from datetime import date, timedelta
from pathlib import Path
from typing import Any

from stockbot.market_data.event_windows import (
    LEDGER_KINDS_US,
    MARKET_US,
    active_event_windows,
)
from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.time_utils import market_trading_date, utc_now, utc_now_iso

logger = logging.getLogger(__name__)

# 캐시 파일명(SSOT — surface_export 가 같은 이름을 읽는다).
US_MARKET_BRIEF_FILENAME = "us_market_brief.json"
US_MARKET_BRIEF_SCHEMA_VERSION = "us_market_brief.v2"
# 이벤트 창 스탬프 계약 — KR ``stockbot.app.runtime.event_window_stamp`` 와 **같은 문자열**을 쓴다
# (같은 커널·같은 키·같은 스키마라 두 시장의 기록이 한 자로 읽힌다. 그 모듈은 KR 코어라 여기서
# import 할 수 없으므로[tests/unit/test_us_layer_boundary.py] 값을 미러하고 출처를 각인한다).
EVENT_WINDOW_STAMP_SCHEMA = "event_window_stamp.v1"
MAX_EVENT_WINDOW_ROWS = 8
_EVENT_WINDOW_LEDGER_LIVE = "LIVE"
_EVENT_WINDOW_LEDGER_MISSING = "MISSING"
_EVENT_WINDOW_LEDGER_UNREADABLE = "UNREADABLE"
_NEWS_LIMIT = 8  # 브리핑 헤드라인 수(표시용 — 과다 나열 방지)
# 화면이 쓰는 예정 실적 상한과 동일. 전 종목 과거 실적을 추가 호출하지 않고 실제 표시 후보만
# exact 회계분기 join한다. 기본 일 갱신 16콜 + 최대 12 unique-symbol 콜 = 무료 60콜/분 내 bounded burst.
_EARNINGS_YOY_LIMIT = 12


def _read_cache(path: Path) -> dict[str, Any] | None:
    try:
        d = json.loads(path.read_text(encoding="utf-8"))
        return d if isinstance(d, dict) else None
    except (OSError, ValueError):
        return None


def _finite(value: object) -> float | None:
    if isinstance(value, bool):
        return None
    try:
        number = float(value)  # type: ignore[arg-type]
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


def _eps_yoy_comparison(estimate: object, prior_actual: object) -> dict[str, Any]:
    """예정 EPS와 전년 동일 회계분기 실제 EPS의 결정적 읽기(투자판정 아님)."""
    current = _finite(estimate)
    prior = _finite(prior_actual)
    if current is None or prior is None:
        return {
            "eps_yoy_status": "UNAVAILABLE",
            "eps_yoy_delta": None,
            "eps_yoy_pct": None,
        }
    delta = current - prior
    pct = (delta / abs(prior) * 100.0) if prior > 0 else None
    if current == prior:
        status = "UNCHANGED"
    elif prior < 0 <= current:
        status = "TURN_TO_PROFIT"
    elif prior >= 0 > current:
        status = "TURN_TO_LOSS"
    elif prior < 0 and current < 0:
        status = "LOSS_NARROWING" if delta > 0 else "LOSS_WIDENING"
    else:
        status = "PROFIT_GROWTH" if delta > 0 else "PROFIT_DECLINE"
    return {
        "eps_yoy_status": status,
        "eps_yoy_delta": delta,
        # 적자 분모의 부호반전 %는 '성장률'처럼 읽히기 쉬워 내지 않는다. 원값·delta는 보존한다.
        "eps_yoy_pct": pct,
    }


def _enrich_upcoming_earnings(
    client: Any,
    rows: list[dict[str, Any]],
    *,
    limit: int = _EARNINGS_YOY_LIMIT,
) -> list[dict[str, Any]]:
    """표시 예정 행만 전년 동일 fiscal quarter 실제 EPS와 exact join한다.

    ``quarter/year``가 없으면 날짜 근접으로 찍지 않는다. 호출 실패·과거 실제값 부재·일일 상한은
    각각 reason으로 남고, 예정 EPS 자체는 그대로 표시된다.
    """
    enriched: list[dict[str, Any]] = []
    displayed = 0
    history_cache: dict[str, tuple[list[dict[str, Any]] | None, str | None]] = {}
    for raw in rows:
        row = {
            **raw,
            "eps_prior_year_actual": None,
            "eps_prior_year_period": None,
            "eps_yoy_status": "UNAVAILABLE",
            "eps_yoy_delta": None,
            "eps_yoy_pct": None,
            "eps_yoy_reason": None,
        }
        estimate = _finite(row.get("eps_estimate"))
        revenue_estimate = _finite(row.get("revenue_estimate"))
        if estimate is not None or revenue_estimate is not None:
            displayed += 1
        quarter = row.get("quarter")
        fiscal_year = row.get("year")
        symbol = str(row.get("symbol") or "").strip().upper()
        if estimate is None:
            row["eps_yoy_reason"] = "EPS_ESTIMATE_MISSING"
        elif not (
            symbol and isinstance(quarter, int) and not isinstance(quarter, bool)
            and 1 <= quarter <= 4
            and isinstance(fiscal_year, int) and not isinstance(fiscal_year, bool)
        ):
            row["eps_yoy_reason"] = "FISCAL_IDENTITY_MISSING"
        elif displayed > max(0, limit):
            row["eps_yoy_reason"] = "DISPLAY_ENRICHMENT_LIMIT"
        else:
            cached_history = history_cache.get(symbol)
            if cached_history is None:
                try:
                    history = client.fetch_company_earnings(
                        symbol=symbol,
                        limit=12,
                        raise_on_error=True,
                    )
                except Exception:
                    history_cache[symbol] = (None, "HISTORY_SOURCE_UNAVAILABLE")
                else:
                    history_cache[symbol] = (history, None)
                cached_history = history_cache[symbol]
            history, history_error = cached_history
            if history_error is not None or history is None:
                row["eps_yoy_reason"] = history_error or "HISTORY_SOURCE_UNAVAILABLE"
            else:
                prior = next(
                    (
                        event for event in history
                        if str(event.get("symbol") or "").strip().upper() == symbol
                        if event.get("quarter") == quarter
                        and event.get("year") == fiscal_year - 1
                        and _finite(event.get("eps_actual")) is not None
                    ),
                    None,
                )
                if prior is None:
                    row["eps_yoy_reason"] = "PRIOR_YEAR_ACTUAL_NOT_RETURNED"
                else:
                    prior_actual = _finite(prior.get("eps_actual"))
                    row.update(_eps_yoy_comparison(estimate, prior_actual))
                    row["eps_prior_year_actual"] = prior_actual
                    row["eps_prior_year_period"] = str(prior.get("period") or "") or None
        enriched.append(row)
    return enriched


def refresh_us_market_brief(
    api_key: str | None, state_dir: str | Path, *, now=None,
    fred_api_key: str | None = None,
    official_macro_rows: list[dict[str, Any]] | None = None,
) -> dict[str, Any] | None:
    """일 캐시 갱신 + 현재 브리핑 dict 반환(부재/불가 = None·절대 raise 없음).

    같은 KST 날짜 캐시가 있으면 fetch 0(파일 읽기만). 날짜가 바뀌면 Finnhub 1회
    (quote 3콜 + news 1콜) 후 atomic 재작성. fetch 전량 실패 시 구 캐시를 지우지
    않고 그대로 반환(어제 브리핑 > 빈 화면 — 화면엔 asof 로 정직 표기).

    ``official_macro_rows`` 계약: **None = 이번 회차 미제공**(캐시 econ_calendar 보존) ·
    **[] = 확인된 빈 일정**(덮어쓰기 허용). 수집 실패를 [] 로 내려보내면 econ_calendar 가
    비워지고 이 캐시를 읽는 :func:`load_us_event_soon`(불타기 보류 게이트)이 조용히 꺼진다.
    """
    try:
        path = Path(state_dir) / US_MARKET_BRIEF_FILENAME
        today_kst = market_trading_date("KR", now)
        cached = _read_cache(path)
        official_econ = (
            _project_official_macro_rows(official_macro_rows)
            if official_macro_rows is not None else None
        )
        if official_macro_rows and not official_econ:
            # 입력은 있었는데 투영이 전량 탈락 = 수집 성공이 아니라 형식 결손. 빈 일정으로
            # 강등하지 않고 미제공으로 취급해 기존 캘린더를 보존한다.
            logger.warning(
                "us_market_brief: official macro %d행이 투영 0행 — econ_calendar 보존",
                len(official_macro_rows),
            )
            official_econ = None
        # 스키마 업그레이드 재fetch: 오늘자라도 "sectors" 키가 없으면(구 스키마 캐시) stale 취급 —
        # 새 필드가 다음 날까지 빈 채 남는 것 방지. 정상 운영에선 하루 1회 그대로.
        if (cached is not None and cached.get("kst_date") == today_kst
                and cached.get("schema_version") == US_MARKET_BRIEF_SCHEMA_VERSION
                and "sectors" in cached and "earnings" in cached
                and "econ_calendar" in cached):
            if official_econ is not None and cached.get("econ_calendar") != official_econ:
                cached = {**cached, "econ_calendar": official_econ}
                write_json(path, cached)
            return cached  # 오늘 이미 fetch — no-op(fetch 0)
        if not api_key or not api_key.strip():
            # 키 부재 = honest None. 캐시가 남아 있으면 구 브리핑이라도 반환(asof 정직).
            if cached is not None and official_econ is not None:
                cached = {**cached, "econ_calendar": official_econ}
                write_json(path, cached)
                return cached
            if cached is None and official_econ:
                brief = {
                    "schema_version": US_MARKET_BRIEF_SCHEMA_VERSION,
                    "kst_date": today_kst,
                    "fetched_at_utc": utc_now_iso(),
                    "quotes": [], "sectors": [], "earnings": [], "news": [],
                    "econ_calendar": official_econ,
                }
                write_json(path, brief)
                return brief
            return cached
        from stockbot.markets.us.sources.finnhub_client import FinnhubClient

        client = FinnhubClient(api_key)
        quotes = client.fetch_us_market_snapshot()  # fail-soft: 실패 심볼 결측
        sectors = client.fetch_us_sector_snapshot()  # 섹터 로테이션 11종(owner — 어느 섹터가 핫했나)
        news = client.fetch_market_news(limit=_NEWS_LIMIT)  # fail-soft: 실패 = []
        # 미장 실적 캘린더(향후 14일·일 1콜 — plan_desk_report §3). amc/bmo = 내일 국장 갭 축.
        _d0 = date.fromisoformat(f"{today_kst[:4]}-{today_kst[4:6]}-{today_kst[6:]}") \
            if len(today_kst) == 8 else date.fromisoformat(today_kst)
        earnings = sorted(
            client.fetch_earnings_calendar(
                from_date=_d0.isoformat(), to_date=(_d0 + timedelta(days=14)).isoformat(),
            ),
            key=lambda row: (row["date"], row["symbol"]),
        )
        earnings = _enrich_upcoming_earnings(client, earnings)
        if official_econ is not None:
            econ = official_econ
        else:
            # Backward-compatible fallback for old one-shot callers.  The shared desk coordinator
            # passes official rows, so production no longer treats the broad FRED release-name
            # matcher as the authoritative calendar.
            from stockbot.markets.us.sources.fred_client import fetch_us_econ_calendar

            econ = fetch_us_econ_calendar(
                fred_api_key or "", from_date=_d0.isoformat(),
                to_date=(_d0 + timedelta(days=14)).isoformat(),
            )
        if not quotes and not news and not econ:
            # 전량 실패 — 구 캐시 유지(있으면). 오늘자 빈 캐시로 덮어 어제 데이터를 지우지 않는다.
            logger.warning("us_market_brief: finnhub 전량 실패 — 구 캐시 유지")
            return cached
        if not econ and official_econ is None and cached and cached.get("econ_calendar"):
            # 일정 소스 미제공(공식 행 부재 + FRED 폴백 결손) = "확인된 빈 일정"이 아니다.
            # 직전 캘린더를 승계해 load_us_event_soon 게이트가 조용히 꺼지는 것을 막는다.
            econ = cached["econ_calendar"]
        brief = {
            "schema_version": US_MARKET_BRIEF_SCHEMA_VERSION,
            "kst_date": today_kst,
            "fetched_at_utc": utc_now_iso(),
            "quotes": [
                {
                    "symbol": q.symbol, "label": q.label,
                    "current": q.current, "prev_close": q.prev_close,
                    "change_pct": q.change_pct, "ts_epoch": q.ts_epoch,
                }
                for q in quotes
            ],
            # 섹터 로테이션(등락률 내림차순 정렬 — 크로스섹션 랭킹이 곧 해석 축).
            "sectors": sorted(
                (
                    {"symbol": q.symbol, "label": q.label, "change_pct": q.change_pct}
                    for q in sectors
                ),
                key=lambda r: r["change_pct"], reverse=True,
            ),
            # 미장 실적 캘린더(향후 14일·date 오름차순 — 표시가 곧 일정표).
            "earnings": earnings,
            # R5: 미 경제지표 일정(핵심 지표만·이름 화이트리스트).
            "econ_calendar": econ,
            # url = 클릭 이동(owner "제목만 띡 = 알 수 없다") · summary = Finnhub 제공 요약(해석 재료).
            "news": [
                {"headline": n.headline, "source": n.source, "ts_epoch": n.ts_epoch,
                 "url": n.url, "summary": n.summary}
                for n in news
            ],
        }
        write_json(path, brief)
        return brief
    except Exception as exc:  # 데몬 무중단 계약 — 어떤 실패도 export 를 죽이지 않는다
        logger.warning("us_market_brief refresh skipped (fail-soft): %s", exc)
        return None


def _project_official_macro_rows(rows: list[dict[str, Any]] | None) -> list[dict[str, Any]]:
    projected: list[dict[str, Any]] = []
    for row in rows or []:
        if not isinstance(row, dict):
            continue
        scheduled = str(row.get("scheduled_at_utc") or "")
        date = scheduled[:10] if len(scheduled) >= 10 else str(row.get("date") or "")
        kind = str(row.get("kind") or "").strip()
        if not date or not kind:
            continue
        projected.append({
            "event_id": row.get("event_id"),
            "date": date,
            "name": kind,
            "actual": row.get("actual"),
            "estimate": row.get("survey_consensus"),
            "survey_consensus": row.get("survey_consensus"),
            "model_nowcast": row.get("model_nowcast"),
            "previous": row.get("previous_revised", row.get("previous_initial")),
            "previous_initial": row.get("previous_initial"),
            "previous_revised": row.get("previous_revised"),
            "unit": row.get("unit"),
            "importance": row.get("importance"),
            "scheduled_at_utc": row.get("scheduled_at_utc"),
            "released_at_utc": row.get("released_at_utc"),
            "source_url": row.get("source_url"),
            "quality": row.get("quality"),
            "source_status": row.get("source_status"),
        })
    return sorted(projected, key=lambda row: (str(row["date"]), str(row["event_id"] or "")))


EVENT_GATE_UNREADABLE = "EVENT_GATE_UNREADABLE"


def read_us_event_soon(state_dir: str | Path, *, now=None) -> bool | None:
    """R5 이벤트 임박 **3상** 판독(safety-auditor S3-8, 2026-08-23).

      * ``True``  = 오늘/내일(KST) 주요 미 경제지표 발표가 캘린더에 있다.
      * ``False`` = 정상 판독 결과 해당 발표가 없다(캐시 부재 = 생산자 미가동 = inert 포함).
      * ``None``  = **판독 실패**(파일 손상·JSON 파손·스키마 결손·OS 오류) = 알 수 없음.

    구 계약은 판독 실패를 ``False`` 로 접었다 — "일정 없음"과 "읽을 수 없음"이 한 값이라, 캐시가
    깨진 날 이벤트 보류 게이트가 조용히 꺼졌다(fail-open). 여기서는 두 사실을 분리만 하고 **정책은
    소비자가 정한다**: US shadow 러너는 ``None`` 을 신규 진입 보류(fail-safe·사유
    :data:`EVENT_GATE_UNREADABLE`)로, KR 불타기 채널(:func:`load_us_event_soon`)은 주의 True 로
    접는다 — 양쪽 다 보수 방향이다.

    캐시 **부재**를 판독 실패로 보지 않는 이유: 미장 브리핑 생산자가 아직 안 돈 환경(신규 설치·US
    비활성)에서 부재는 정상이며, 그걸 UNREADABLE 로 올리면 US shadow 신규 진입이 영구 정지한다.
    부재는 "볼 문서가 없다"이고 손상은 "봤는데 못 읽었다"이다.
    """
    path = Path(state_dir) / US_MARKET_BRIEF_FILENAME
    try:
        raw = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return False
    except OSError as exc:
        logger.warning("us_market_brief: 이벤트 캘린더 판독 실패(io) — %s", exc)
        return None
    try:
        cached = json.loads(raw)
    except ValueError as exc:
        logger.warning("us_market_brief: 이벤트 캘린더 파손 — %s", exc)
        return None
    if not isinstance(cached, dict) or not isinstance(cached.get("econ_calendar"), list):
        # 봉투는 있는데 캘린더 축이 없다 = 구 스키마/부분 기록 → 없음으로 강등하지 않는다.
        logger.warning("us_market_brief: 이벤트 캘린더 스키마 결손 — econ_calendar 부재")
        return None
    try:
        kst = market_trading_date("KR", now)
        d0 = (
            date.fromisoformat(f"{kst[:4]}-{kst[4:6]}-{kst[6:]}")
            if len(kst) == 8
            else date.fromisoformat(kst)
        )
    except (TypeError, ValueError) as exc:
        logger.warning("us_market_brief: 이벤트 창 기준일 산출 실패 — %s", exc)
        return None
    window = {d0.isoformat(), (d0 + timedelta(days=1)).isoformat()}
    # 게이트 권위 = **공식 일정**만(감사 A7).  보조(비문서화 무료 export) 전용 행이 게이트 일수를
    # 늘리면, 스위치 하나로 비공식 소스가 신규 진입 보류를 만들 수 있다.  quality 가
    # SUPPLEMENTAL* 인 행은 표시·예상 축으로만 쓰고 게이트 계산에서 제외한다.
    return any(
        isinstance(e, dict)
        and e.get("date") in window
        and not str(e.get("quality") or "").startswith("SUPPLEMENTAL")
        for e in cached["econ_calendar"]
    )


#: 브리핑 ``econ_calendar`` 행의 ``name`` → 이벤트 창 커널의 ``kind``. 커널이 아는 어휘
#: (``stockbot.market_data.event_windows.LEDGER_KINDS_US``) 밖의 이름은 창을 만들지 않는다 —
#: 여기서 새 kind 를 발명하면 커널의 ``WINDOW_SPECS`` 에 없는 창을 요구하게 되고, 그건 폭이
#: 근거 없는 창이다. 이름이 이미 kind 와 같은 어휘라 매핑은 항등이고, 이 상수는 "무엇을 통과
#: 시키는지"를 코드에 남기는 역할이다.
_EVENT_WINDOW_KINDS: frozenset[str] = frozenset(LEDGER_KINDS_US)

#: 파일 경로 → (mtime, 정규화된 행). 진입 계획 등록마다 72KB JSON 을 다시 파싱하지 않는다.
#: KR 형제 = ``stockbot.app.runtime.event_window_stamp.MACRO_LEDGER_CACHE`` 의 같은 관례이며,
#: **창 판정은 캐시하지 않는다**(창은 시각 함수라 매 호출 다시 계산한다 — 행만 캐시한다).
EVENT_WINDOW_ROW_CACHE: dict[str, tuple[float, list[dict[str, Any]]]] = {}


def us_event_window_rows(state_dir: str | Path) -> tuple[list[dict[str, Any]], str, str | None]:
    """이벤트 창 커널 입력 행 + 판독 상태(``LIVE``/``MISSING``/``UNREADABLE``).

    출처는 :func:`read_us_event_soon` 과 **같은 파일·같은 배열**(``us_market_brief.json`` 의
    ``econ_calendar``)이다 — 미 발표 일정의 두 번째 사본을 만들지 않는다. 다른 것은 해상도뿐:
    게이트는 날짜(오늘/내일)로 읽고, 창은 ``scheduled_at_utc`` 시각으로 읽는다.

    보조(비문서화 export) 행은 게이트와 **같은 기준**으로 뺀다(``quality`` 가 ``SUPPLEMENTAL``
    로 시작) — 비공식 시각으로 창을 만들면 관측 표본에 근거 없는 처치군이 생긴다.
    """
    path = Path(state_dir) / US_MARKET_BRIEF_FILENAME
    key = str(path)
    try:
        mtime = path.stat().st_mtime
    except FileNotFoundError:
        return [], _EVENT_WINDOW_LEDGER_MISSING, "미장 이벤트 캘린더 캐시가 아직 없습니다(생산자 미가동)."
    except OSError as exc:
        return [], _EVENT_WINDOW_LEDGER_UNREADABLE, f"이벤트 캘린더 판독 실패(io): {type(exc).__name__}"
    hit = EVENT_WINDOW_ROW_CACHE.get(key)
    if hit is not None and hit[0] == mtime:
        return hit[1], _EVENT_WINDOW_LEDGER_LIVE, None
    try:
        raw = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return [], _EVENT_WINDOW_LEDGER_MISSING, "미장 이벤트 캘린더 캐시가 아직 없습니다(생산자 미가동)."
    except OSError as exc:
        return [], _EVENT_WINDOW_LEDGER_UNREADABLE, f"이벤트 캘린더 판독 실패(io): {type(exc).__name__}"
    try:
        cached = json.loads(raw)
    except ValueError as exc:
        return [], _EVENT_WINDOW_LEDGER_UNREADABLE, f"이벤트 캘린더 파손: {type(exc).__name__}"
    if not isinstance(cached, dict) or not isinstance(cached.get("econ_calendar"), list):
        return [], _EVENT_WINDOW_LEDGER_UNREADABLE, "이벤트 캘린더 스키마 결손 — econ_calendar 부재"
    rows: list[dict[str, Any]] = []
    for row in cached["econ_calendar"]:
        if not isinstance(row, dict):
            continue
        name = str(row.get("name") or "").strip().upper()
        if name not in _EVENT_WINDOW_KINDS:
            continue
        if str(row.get("quality") or "").startswith("SUPPLEMENTAL"):
            continue
        rows.append({
            "kind": name,
            "country": "US",          # 이 배열은 US 행만 담는다(생산자 계약).
            "scheduled_at_utc": row.get("scheduled_at_utc"),
            "event_id": row.get("event_id"),
        })
    EVENT_WINDOW_ROW_CACHE[key] = (mtime, rows)
    return rows, _EVENT_WINDOW_LEDGER_LIVE, None


def us_event_window_stamp(state_dir: str | Path, *, now=None) -> dict[str, Any] | None:
    """진입 계획 확정 시각의 이벤트 창 기록(관측 전용·가중 0 — KR 스탬프의 US 대칭).

    KR 형제 = ``trade.infra.runtime.event_window_stamp.event_window_entry_stamp``. us_trade 는 그
    모듈(KR 코어)을 import 할 수 없으므로 **같은 커널**(``trade.shared.quant.event_windows``)을
    직접 부르고, 같은 스키마 문자열·같은 키를 낸다 — 두 시장의 창 기록을 같은 자로 읽기 위해서다.
    미장 축은 KR 규칙 창(만기·MSCI·실적시즌)을 보지 않으므로 휴장 캘린더 주입도 필요 없다.

    ⛔ 행동 변화 0: 반환값은 ENTRY_SNAPSHOT ``entry_meta["event_window"]`` 로만 흐른다. 이미
    가동 중인 :func:`read_us_event_soon` 진입 보류 게이트는 건드리지 않는다(날짜 단위 게이트 ≠
    시각 단위 창). 예기치 못한 실패만 None(fail-soft·honest 결측).
    """
    try:
        instant = now or utc_now()
        rows, ledger_status, blank_reason = us_event_window_rows(state_dir)
        scan = active_event_windows(now=instant, market=MARKET_US, macro_rows=rows)
        return {
            "schema": EVENT_WINDOW_STAMP_SCHEMA,
            "market": MARKET_US,
            "as_of_utc": instant.isoformat(),
            "would_block": list(scan.event_kinds),
            "tags": list(scan.tags),
            "windows": [window.to_dict() for window in scan.windows[:MAX_EVENT_WINDOW_ROWS]],
            "window_count": len(scan.windows),
            "unresolved": list(scan.unresolved),
            "macro_ledger_status": ledger_status,
            "blank_reason": blank_reason,
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
            "applied_to_entry": False,
        }
    except Exception as exc:  # 관측물 1건 때문에 계획 등록을 죽이지 않는다
        logger.warning("us_event_window_stamp 실패 — %s", repr(exc)[:200])
        return None


def load_us_event_soon(state_dir: str | Path, *, now=None) -> bool:
    """KR 불타기 보류 채널용 **불리언 뷰**(오늘/내일 미 지표 발표 임박 여부).

    KR 소비자 2곳(``order_loop`` · ``observe_loop`` 의 ``_interp_caution``)은 이 값을 demote-only
    주의 플래그로만 쓴다 — True 는 피라미딩 ADD 제안만 거부하고(position_manager.py:683) 청산·스톱·
    TP·신규 진입은 건드리지 않는다. 따라서 **판독 실패(None)는 True 로 접는다**: "모르면 더 사지
    않는다"가 이 채널의 보수 방향이다. 캐시 부재는 여전히 False(inert)다.

    3상이 필요한 소비자는 :func:`read_us_event_soon` 을 직접 쓴다.
    """
    verdict = read_us_event_soon(state_dir, now=now)
    return True if verdict is None else verdict


__all__ = [
    "EVENT_GATE_UNREADABLE",
    "EVENT_WINDOW_ROW_CACHE",
    "EVENT_WINDOW_STAMP_SCHEMA",
    "MAX_EVENT_WINDOW_ROWS",
    "US_MARKET_BRIEF_FILENAME",
    "US_MARKET_BRIEF_SCHEMA_VERSION",
    "load_us_event_soon",
    "read_us_event_soon",
    "refresh_us_market_brief",
    "us_event_window_rows",
    "us_event_window_stamp",
]
