"""Network-enriched desk axes (moved out of ``surface_export``): US index futures, KR
real-time index, US real-time index/sectors, KR night market, tokenized products and the
stock-linked perp consensus. TTL caches and session-aware refresh are unchanged.
"""
from __future__ import annotations

import math
import time as _time
from collections.abc import Callable, Sequence
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.app.runtime.idle_policy import (
    kr_session_open,
    us_session_open,
    xkrx_calendar_or_none,
)
from stockbot.markets.kr.calendar.market_session import (
    KR_CONTINUOUS_OPEN,
    KR_MANAGE_SESSION_END,
    is_in_kr_window,
)
from stockbot.markets.kr.sources.night_market import fetch_yahoo_quotes, yahoo_chart_payload
from stockbot.shared.paths import (
    index_history_cache_path,
    resolve_observe_dir,
    resolve_state_dir,
)
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import (
    utc_now,
    utc_now_iso,
)
from stockbot.shared.watchlist import read_us_watchlist_symbols, us_context_roots
from stockbot.surface.desk_sections.common import _finite

log = get_logger(__name__)

#: Where :func:`_repair_off_session_zero_reset` finds the last captured ``kr_index_live`` block
#: when its caller passes none. The legacy export installs its snapshot reader here; the desk
#: section job always passes ``prior`` from its own store.
prior_kr_index_reader: Callable[[Any], Any] | None = None


# ── 실시간 미국 지수선물 (owner 2026-07-20 "미국 지수 선물지수로 실시간") ───────────────────────
# 국장 장중엔 미국 현물이 닫혀 있어 유의미한 실시간 신호 = 지수 **선물**(ES/NQ — 글로벌 24h 근접).
# 소스 = Yahoo Finance chart API(무키 공개 JSON). **봇 소비**: `interpretation_brief.
# _facts_from_snapshot` 의 `실시간_미국선물` 로 들어가 해석 입력에 실제 반영된다(2026-07-22 배선 —
# 그 전까지는 표시 전용이었다).
# ⚠️ KIS 로 대체 불가(2026-07-22 판정 — 재조사 금지): 해외선물 TR `HHDFC55010000` 은 공식 마스터의
# 실존 심볼(ESU26)·공식 예제 심볼(BONU25)에도 `rt_cd=0` + **빈 응답**이고 앱키 2종 동일 →
# 계정 측 해외선물 **실시간시세 미개통**. 근거 전문 = `scripts/probe_kis_realtime_global.py` docstring.
# 억지로 KIS 로 바꾸면 화면이 빈칸이 되므로 Yahoo 를 유지한다.
# fail-soft: 실패 = 마지막 성공값 유지(나이 표기) 또는 honest blank — 외부 장애가 표면 export 를
# 절대 죽이지 않는다. TTL 캐시로 export 데몬(10s)의 과호출 차단.
_US_FUTURES_SYMBOLS: tuple[tuple[str, str], ...] = (
    ("ES=F", "S&P500 선물"),
    ("NQ=F", "나스닥100 선물"),
)
# ── KR 지수선물: **해결됨**(2026-08-02 실응답 — 옛 "코드 체계 미확정" 서술은 폐기) ─────────────
# owner 요구: *"장마감해도 코스피 선물이나 코스닥 선물로 실시간 확인할 수 있잖아"*.
#
# 2026-07-22 판정은 종목코드를 `101W09`/`101W3000` 형으로 시도해 output1 이 전부 공백이었고
# "코드 체계 미확정"으로 남았다. **그 코드가 틀렸던 것이다.** KIS 선물 마스터 실측 형식은 6자리
# `A01`+연도끝자리+결제월(예 2026-09월물 `A01609`)이고, 이 코드로 부르면 output1 31필드가 전부
# 채워진다(`scripts/probe_kis_night_futures.py` 2026-08-02 실행):
#   · `FID_COND_MRKT_DIV_CODE=CM`(야간세션) → futs_prpr 978.40 · futs_sdpr(기준가) 1030.65
#   · `FID_COND_MRKT_DIV_CODE=F`(정규장)   → futs_prpr 1030.65
#   · 신원 필드 `hts_kor_isnm="F 202609"` · `futs_last_tr_date=20260910`(만기 규칙과 일치)
# → 배선 위치는 여기가 아니라 `stockbot/markets/kr/sources/night_market.py` 이고, 소비 지점은
#   아래 `_kr_night_live` → 스냅샷 `kr_night_live.night_futures` 다. Yahoo 는 여전히 KR 선물을
#   싣지 않으므로(2026-07-22 실측: `quoteType=FUTURE` KR 물 부재) `_fetch_yahoo_quotes_once` 로
#   KR 선물을 태우려던 옛 계획과 그 빈 상수(`_KR_FUTURES_SYMBOLS`)는 **삭제**했다.
# ⚠️ 코스닥 실시간 지수는 별개 축이다 — `FHPUP02140000` + `FID_INPUT_ISCD=1001`(실측 753.34 ·
#   `FID_MRKT_CLS_CODE` 생략 시 OPSQ2001). `FHMIF10000000` 의 output2/output3 은 코스피 종합과
#   KOSPI200 **지수**뿐이고 코스닥은 없다. 소비 지점 = `_kr_index_live` → `kr_index_live` 섹션.
# ── 세션 인지 절전(owner 2026-08-01 · stockbot/app/runtime/idle_policy.py) ────────────────────
# *"주말에는 계속 실시간 데이터 안가져와도되는거 아니야? 장마감 데이터만 들고있어도"* — 맞다.
# 해당 시장이 닫혀 있으면 그 축의 실시간 재조회를 **보류**하고 마지막 포착값을 그대로 낸다
# (값 + 그때의 ``fetched_at_utc`` = 나이 그대로 노출). 화면을 비우거나 값을 지우는 게 아니라
# 재조회만 멈추는 것이다(숨김 아님 — 대시보드는 계속 같은 값을 읽는다).
# 콜드 캐시(부팅 직후)는 TTL 판정 **이전에** fetch 하므로 절전 중 기동해도 빈칸이 되지 않는다.
# 휴장일: 이 프로세스에는 KR 거래일 캘린더(KIS)가 없어 요일+시각 폴백이다(휴장일에 1분 TTL 로
# 재조회 = 종가 반복 조회일 뿐 무해). 미국 휴장은 규칙 캘린더라 정확히 반영된다.
_OFF_SESSION_TTL_SEC = 1800.0


def _quote_client_or_none(settings: Any) -> Any:
    """Account-less KIS quote client, or ``None`` without quote credentials.

    The same assembly as ``app.scan.live_providers._shared_quote_client_or_none``
    (``build_quote_client`` + ``KisConfigError`` → ``None``), kept here so the desk axes do not
    import the scan orchestration graph.
    """
    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.shared.kis.config import KisConfigError

    try:
        return build_quote_client(settings)
    except KisConfigError:
        return None


def _live_ttl_sec(base_ttl: float, *, market_open: bool) -> float:
    """세션이 열려 있으면 원래 TTL, 닫혀 있으면 절전 TTL(재조회 보류)."""
    return base_ttl if market_open else max(base_ttl, _OFF_SESSION_TTL_SEC)


_US_FUTURES_TTL_SEC = 90.0
_us_futures_cache: dict[str, Any] = {"at_mono": None, "rows": None, "fetched_at_utc": None}

# Yahoo v8 chart 판독 SSOT = ``stockbot.markets.kr.sources.night_market``(환율 심볼 SSOT 와 같은
# 집). 여기 있던 구현을 그리로 옮겼다 — 소비자가 표면만이 아니고(야간 축·US 리스크 게이트의 USD/KRW
# 환산) ``us_*`` 코드는 ``stockbot.surface`` 를 import 할 수 없어 표면에 두면 사본이 생긴다.
# 이름은 기존 호출부·테스트 계약 보존을 위해 그대로 둔다(동작 byte-identical).
_yahoo_chart_payload = yahoo_chart_payload
_fetch_yahoo_quotes_once = fetch_yahoo_quotes


def _fetch_us_futures_once() -> list[dict[str, Any]]:
    """US 선물 전용 얇은 래퍼(기존 호출부·테스트 계약 보존 — 동작 byte-identical)."""
    return _fetch_yahoo_quotes_once(_US_FUTURES_SYMBOLS)


# 일봉 원문은 meta 1건보다 payload 가 크고(1년 ≈ 30KB/심볼) 호출 빈도가 낮은 축(6시간 TTL)이라
# 별도 타임아웃을 둔다 — 실시간 축의 2.5s 를 그대로 쓰면 느린 응답 하나가 곡선을 통째로 날린다.
# 실측 응답 130~150ms(2026-08-02 · 4심볼)라 5s 는 그 30배 여유다. 상한을 굳이 더 키우지 않는 이유 =
# **export 루프 지연 예산**: 심볼 5개(미장 4 + KRW=X 환산용, 2026-08-03~) × 5s = 최악 25s 이고
# 이 축은 6시간에 한 번만 그 비용을 낸다.
_YAHOO_DAILY_TIMEOUT_SEC = 5.0


def _fetch_yahoo_daily_charts_once(symbols: tuple[str, ...]) -> dict[str, Any]:
    """Yahoo v8 chart 일봉(1y) **원문**을 심볼별로 1회 fetch → ``{심볼: payload}``.

    파싱하지 않는다(운반만) — 수정종가 선택·거래일 환산·신원 검증은 소비자
    (``trade.observe.providers.benchmark_race.parse_yahoo_daily_levels``)의 도메인 규칙이다.
    **한 심볼 실패가 나머지를 죽이지 않는다**(키 누락으로 표현 → 소비자가 그 축만 blank 처리).
    """
    import httpx

    out: dict[str, Any] = {}
    if not symbols:
        return out
    with httpx.Client(
        timeout=_YAHOO_DAILY_TIMEOUT_SEC, headers={"User-Agent": "Mozilla/5.0"}
    ) as http:
        for symbol in symbols:
            try:
                out[symbol] = _yahoo_chart_payload(http, symbol, interval="1d", range_="1y")
            except Exception as exc:
                log.debug(
                    "yahoo_daily_chart_failed",
                    extra={"symbol": symbol, "error": repr(exc)[:120]},
                )
    return out


def _us_futures_live(fetch_fn: Any = None) -> dict[str, Any]:
    """TTL 캐시된 라이브 선물 섹션. 실패 = 마지막 성공값(있으면) + stale 나이, 없으면 honest blank."""
    now_mono = _time.monotonic()
    at = _us_futures_cache["at_mono"]
    # 지수선물은 KR 장중(미국 야간)에도 움직이므로 **둘 다 닫힌** 국면에서만 재조회를 보류한다
    # (CME 는 주말 휴장 — 그때가 정확히 이 조건이다).
    now = utc_now()
    ttl = _live_ttl_sec(
        _US_FUTURES_TTL_SEC, market_open=(kr_session_open(now) or us_session_open(now))
    )
    if at is not None and (now_mono - at) < ttl and _us_futures_cache["rows"]:
        return {"rows": _us_futures_cache["rows"], "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    try:
        rows = (fetch_fn or _fetch_us_futures_once)()
    except Exception as exc:
        log.debug("us_futures_fetch_failed", extra={"error": repr(exc)[:120]})
        rows = []
    if rows:
        _us_futures_cache.update(
            at_mono=now_mono, rows=rows, fetched_at_utc=utc_now_iso(),
        )
        return {"rows": rows, "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    if _us_futures_cache["rows"]:  # 이번 실패 — 마지막 성공값 유지(정직: fetched_at 그대로 = 나이 노출)
        return {"rows": _us_futures_cache["rows"], "fetched_at_utc": _us_futures_cache["fetched_at_utc"],
                "source": "yahoo", "blank_reason": None}
    return {"rows": [], "fetched_at_utc": None, "source": "yahoo",
            "blank_reason": "선물 시세 조회 실패(Yahoo 무응답) — 실시간 미국 신호 결손."}


# ── KR 실시간 지수·업종 (owner 2026-07-22 "krx가 하고있는거 kis로 대체 · 실시간으로 파악가능하게") ──
# 소스 = KIS(`stockbot/markets/kr/sources/kis_index_realtime.py` · SH-8.12 그룹 C). KRX 지수 일봉은
# 완료봉이라 장중 갱신이 없고 스크래핑이 죽으면 통째로 결손된다(SH-8.5 코스닥 5거래일 연속). 이 경로는
# 장중 실시간이고 마감 후엔 **마지막 포착값 + 그때의 관측시각**을 그대로 낸다(나이 노출 — 옛 값을
# 방금 값으로 위장하지 않는다. owner 가 지적한 바로 그 결함).
# ⚠️ rate-limit: KIS 앱키 단위 프로세스 전역이고 **가동 중 러너와 공유**한다. export 데몬은 10s 주기라
# 무캐시면 분당 3콜 x 6회가 된다 → TTL 로 3콜/분으로 묶는다. 클라이언트는 새로 만들지 않고
# `_shared_quote_client_or_none`(P2-5 limiter 공유)로 얻는다.
# 소비자: ①대시보드(surface_snapshot → stockbot/surface/dashboard/surface_reader) ②해석 브리핑 입력
# (`interpretation_brief._facts_from_snapshot` 의 `실시간_국장지수` = 봇 실소비).
# ⚠️ 이 TTL 은 **국장 세션 중**의 값이다 — 마감 후에는 `_live_ttl_sec` 이 `_OFF_SESSION_TTL_SEC` 로
# 늘려 재조회를 보류하고 마지막 포착값을 그대로 낸다(owner 2026-08-01 세션 인지 절전).
_KR_INDEX_TTL_SEC = 60.0
_KR_INDEX_SECTOR_ROWS = 40  # 실측 38행 — 상한은 폭주 가드일 뿐 절단 목적이 아니다
_kr_index_cache: dict[str, Any] = {"at_mono": None, "section": None}
_kr_index_provider: Any = None


def _kr_index_quotes(snap: Any) -> dict[str, Any]:
    """``IndexSnapshot`` → 스냅샷 투영. 값과 ``fetched_at_utc`` 는 **항상 같이** 나간다.

    ``suspect``/``suspect_reason``/``plausibility_note`` = 등락률 타당성 판정(KP-4.4c ·
    ``kis_index_realtime.check_change_plausibility``). suspect 행도 **rows 에 그대로 남는다** —
    빼버리면 화면이 "원래 없는 데이터"로 읽고 원값(디버깅 증거)도 사라진다. desk 는 suspect 면
    수치 대신 사유를, ``plausibility_note`` 면 수치 + 작은 주석을 낸다(둘은 배타적).
    """
    return {
        "rows": [
            {"code": q.code, "name": q.name, "current": q.current,
             "change": q.change, "change_pct": q.change_pct,
             "suspect": q.suspect, "suspect_reason": q.suspect_reason,
             "plausibility_note": q.plausibility_note, "cross_check": q.cross_check}
            for q in snap.quotes[:_KR_INDEX_SECTOR_ROWS]
        ],
        "fetched_at_utc": snap.fetched_at_utc,
        "source": snap.source,
        "blank_reason": snap.blank_reason,
    }


def _kr_index_blank(reason: str) -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    blank: dict[str, Any] = {"rows": [], "fetched_at_utc": None, "source": "kis", "blank_reason": reason}
    return {"index": dict(blank), "kosdaq": dict(blank), "sectors": dict(blank)}


def _all_change_fields_zero(block: Any) -> bool:
    """Whether a populated KIS block has reset every change field to zero."""
    rows = block.get("rows") if isinstance(block, dict) else None
    if not isinstance(rows, list) or not rows:
        return False
    return all(
        isinstance(row, dict)
        and _finite(row.get("change")) == 0.0
        and _finite(row.get("change_pct")) == 0.0
        for row in rows
    )


def _same_index_level(left: Any, right: Any) -> bool:
    """Compare the composite level in two projected KIS blocks without trusting change fields."""
    left_rows = left.get("rows") if isinstance(left, dict) else None
    right_rows = right.get("rows") if isinstance(right, dict) else None
    if not isinstance(left_rows, list) or not isinstance(right_rows, list):
        return False
    left_by_code = {
        str(row.get("code") or row.get("name") or ""): _finite(row.get("current"))
        for row in left_rows if isinstance(row, dict)
    }
    right_by_code = {
        str(row.get("code") or row.get("name") or ""): _finite(row.get("current"))
        for row in right_rows if isinstance(row, dict)
    }
    for key in set(left_by_code) & set(right_by_code):
        a, b = left_by_code[key], right_by_code[key]
        if a is not None and b is not None:
            return math.isclose(a, b, rel_tol=1e-7, abs_tol=0.02)
    return False


def _meaningful_prior_block(prior: Any, fresh: Any) -> dict[str, Any] | None:
    """Return a same-close prior capture only when it contains a real non-zero move."""
    if not isinstance(prior, dict) or not _same_index_level(prior, fresh):
        return None
    rows = prior.get("rows")
    if not isinstance(rows, list) or not any(
        isinstance(row, dict)
        and (
            abs(_finite(row.get("change")) or 0.0) > 1e-12
            or abs(_finite(row.get("change_pct")) or 0.0) > 1e-12
        )
        for row in rows
    ):
        return None
    return {
        **prior,
        "basis": "LAST_MEANINGFUL_CAPTURE",
        "reset_reason": "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.",
    }


def _completed_daily_index_block(
    market: str, *, state_dir: str | Path, reset_block: Any,
    require_matching_quote: bool = True,
) -> dict[str, Any] | None:
    """Rebuild one composite move from the two latest completed KIS daily bars.

    The fallback is accepted only when the reset quote's level equals the newest completed close;
    this prevents an older cache from being presented as the latest session.
    """
    from stockbot.markets.kr.market_context.krx_index_history import cache_to_bars, load_cache

    path = index_history_cache_path(market, state_dir)
    bars = cache_to_bars(load_cache(path))
    if len(bars) < 2:
        return None
    previous, latest = bars[-2], bars[-1]
    rows = reset_block.get("rows") if isinstance(reset_block, dict) else None
    current = (
        _finite(rows[0].get("current"))
        if isinstance(rows, list) and rows and isinstance(rows[0], dict)
        else None
    )
    if require_matching_quote and (
        current is None
        or not math.isclose(current, latest.close, rel_tol=1e-7, abs_tol=0.02)
    ):
        return None
    if previous.close <= 0:
        return None
    change = latest.close - previous.close
    change_pct = change / previous.close * 100.0
    try:
        fetched_at = datetime.fromtimestamp(path.stat().st_mtime, UTC).isoformat()
    except OSError:
        fetched_at = None
    return {
        "rows": [{
            "code": "0001" if market == "KOSPI" else "",
            "name": "종합" if market == "KOSPI" else "코스닥 종합",
            "current": round(latest.close, 2),
            "change": round(change, 2),
            "change_pct": round(change_pct, 2),
            "suspect": False,
            "suspect_reason": None,
            "plausibility_note": "장마감 후 KIS 완료 일봉 2개로 전일대비를 재계산했습니다.",
        }],
        "fetched_at_utc": fetched_at,
        "source": "kis_daily_close",
        "data_date": datetime.strptime(latest.date, "%Y%m%d").date().isoformat(),
        "basis": "COMPLETED_DAILY_BAR",
        "reset_reason": "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.",
        "blank_reason": None,
    }


def _repair_off_session_zero_reset(
    section: dict[str, Any], *, settings: Any, prior: Any = None,
) -> dict[str, Any]:
    """Reject KIS' pre-open all-zero reset and recover only evidenced completed-session facts."""
    now = utc_now()
    # ``kr_session_open`` intentionally includes NXT pre-market from 08:00, but the KIS *index*
    # endpoint is still on its pre-open reset then: previous close remains while every change field
    # becomes 0.  The index can only be trusted as a live KRX change inside the regular/manage
    # window.  Reuse the market-session SSOT instead of duplicating 09:00/15:40 literals.
    krx_index_change_window = (
        kr_session_open(now, calendar=xkrx_calendar_or_none())
        and is_in_kr_window(now, KR_CONTINUOUS_OPEN, KR_MANAGE_SESSION_END)
    )
    if krx_index_change_window:
        return section
    if prior is None:
        prior = prior_kr_index_reader(settings) if prior_kr_index_reader is not None else None
    prior = prior if isinstance(prior, dict) else {}
    state_dir = resolve_state_dir(settings)
    repaired: dict[str, Any] = {}
    for key, market in (("index", "KOSPI"), ("kosdaq", "KOSDAQ")):
        observed = section.get(key)
        repaired[key] = (
            _completed_daily_index_block(
                market, state_dir=state_dir, reset_block=observed,
                require_matching_quote=False,
            )
            or _meaningful_prior_block(prior.get(key), observed)
            or (observed if not _all_change_fields_zero(observed) else None)
            or {
                "rows": [],
                "fetched_at_utc": None,
                "source": "kis_daily_close",
                "blank_reason": "장마감 후 0 초기화 감지 · 동일 완료 일봉 미확보",
                "reset_reason": "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.",
            }
        )
    observed_sectors = section.get("sectors")
    repaired["sectors"] = (
        _meaningful_prior_block(prior.get("sectors"), observed_sectors)
        or (observed_sectors if not _all_change_fields_zero(observed_sectors) else None)
        or {
            "rows": [],
            "fetched_at_utc": None,
            "source": "kis",
            "blank_reason": "장마감 후 0 초기화 감지 · 같은 종가의 마지막 업종 포착값 미확보",
            "reset_reason": "KIS 장마감 후 전일대비 0 초기화 응답을 제외했습니다.",
        }
    )
    # Preserve additive section-level provenance/status when repairing a carried snapshot.
    # Only the three quote blocks are replaced.
    return {
        **{
            key: value for key, value in section.items()
            if key not in {"index", "kosdaq", "sectors"}
        },
        **repaired,
    }


def _kr_index_live(settings: Any, provider: Any = None, *, prior: Any = None) -> dict[str, Any]:
    """KR 실시간 지수(코스피·KOSPI200)·코스닥 종합·코스피 업종 섹션. TTL 캐시·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 KIS quote client 로 모듈 싱글턴을 1회
    조립한다 — 매 export 마다 클라이언트를 새로 만들면 앱키 전역 rate-limit 이 프로세스 안에서
    단편화되고(P2-5), provider 가 들고 있는 **마지막 포착값도 함께 버려진다**.
    자격증명 부재 → honest blank(사유 문자열). export 를 절대 죽이지 않는다.
    """
    global _kr_index_provider

    now_mono = _time.monotonic()
    at = _kr_index_cache["at_mono"]
    # 국장이 닫혀 있으면 지수는 한 틱도 움직이지 않는다 → 재조회 보류(마지막 포착값 유지).
    market_open = kr_session_open(utc_now())
    ttl = _live_ttl_sec(_KR_INDEX_TTL_SEC, market_open=market_open)
    if provider is None and at is not None and (now_mono - at) < ttl:
        cached: dict[str, Any] | None = _kr_index_cache["section"]
        if cached is not None:
            # The completed daily-history refresh and this live quote cache have different
            # cadences.  On restart the quote cache can be built from Thursday just before the
            # history coordinator appends Friday; returning it for the 30-minute off-session TTL
            # then makes the surface disagree with /api/indices.  Reconcile from the local cache
            # on every closed-session hit (network-free) and retain sectors/observation times.
            if not market_open:
                cached = _repair_off_session_zero_reset(
                    cached, settings=settings, prior=prior,
                )
                _kr_index_cache["section"] = cached
            return cached

    if provider is None:
        if _kr_index_provider is None:
            try:
                from stockbot.markets.kr.sources.kis_index_realtime import (
                    KisIndexRealtimeProvider,
                )

                client = _quote_client_or_none(settings)
                if client is None:
                    return _kr_index_blank(
                        "KIS quote 자격증명 부재 — 실시간 지수 조회 불가(KRX 지수 일봉은 완료봉)"
                    )
                # state_dir = 등락률 타당성 가드의 교차검증 기준(지수 일봉 캐시)이 사는 계층 루트.
                # env 로 state 루트를 옮긴 구성에서 기본값을 쓰면 **다른 파일**을 기준으로 판정한다.
                _kr_index_provider = KisIndexRealtimeProvider(
                    client,
                    state_dir=resolve_state_dir(settings),
                )
            except Exception as exc:
                log.debug("kr_index_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _kr_index_blank(f"실시간 지수 provider 조립 실패({type(exc).__name__}).")
        provider = _kr_index_provider

    try:
        section = {
            "index": _kr_index_quotes(provider.get_index()),
            "kosdaq": _kr_index_quotes(provider.get_kosdaq_index()),
            "sectors": _kr_index_quotes(provider.get_sectors()),
        }
    except Exception as exc:  # provider 는 자체 fail-soft — 여기 도달은 계약 파손이므로 사유를 남긴다
        log.debug("kr_index_live_failed", extra={"error": repr(exc)[:120]})
        return _kr_index_blank(f"실시간 지수 조회 실패({type(exc).__name__}).")

    section = _repair_off_session_zero_reset(section, settings=settings, prior=prior)
    _kr_index_cache.update(at_mono=now_mono, section=section)
    return section


# ── 실시간 미국 지수·우량 섹터 (owner 2026-07-22 "미국지수 변동성, 미국 우량 섹터 이거도 실시간") ──
# 소스 = KIS 해외주식 시세(`stockbot/markets/us/sources/kis_us_realtime.py` · SH-8.14-A). 그동안 이 두 축은
# `us_market_brief.json` **일 캐시(전일 종가)** 였고 화면 라벨도 "표시 전용"이었다 — owner 가 지적한
# 지점이다. 이제 실시간이고 **해석 브리핑 입력으로 봇이 실제로 읽는다**(아래 §소비자).
# ⚠️ rate-limit: KIS 앱키 단위 프로세스 전역이고 **가동 중 러너와 공유**한다. export 데몬은 10s 주기라
# 무캐시면 분당 (3+11)x6 = 84콜이 된다. → **축별 TTL 분리**:
#   · 지수 3콜 = 60s TTL → 분당 3콜. 방향·변동성 판단축이라 해상도를 유지한다.
#   · 섹터 11콜 = 300s TTL → 분당 2.2콜. 섹터 로테이션은 분 단위로 뒤집히는 축이 아니라 5분이면
#     충분하고, 콜 수가 지수의 3.7배라 같은 TTL 을 주면 예산을 섹터가 독식한다.
#   합계 ≈ 5.2콜/분(무캐시 84콜 대비 1/16).
# 클라이언트는 새로 만들지 않고 `_shared_quote_client_or_none`(P2-5 limiter 공유)로 얻는다.
# 소비자: ①대시보드(surface_snapshot.us_market.index_live/sectors_live) ②해석 브리핑 입력
# (`interpretation_brief._facts_from_snapshot` 의 `실시간_미국지수`·`실시간_미국섹터` = 봇 실소비).
# ⚠️ 두 TTL 다 **미장 세션 중**의 값이다 — 미장 마감 후에는 `_live_ttl_sec` 이 재조회를 보류한다
# (마지막 포착값 + 그때의 관측시각 유지 · owner 2026-08-01 세션 인지 절전).
_US_INDEX_TTL_SEC = 60.0
_US_SECTOR_TTL_SEC = 300.0
_us_realtime_cache: dict[str, Any] = {
    "index_at_mono": None, "index": None, "sectors_at_mono": None, "sectors": None,
}
_us_realtime_provider: Any = None


def _us_quotes_section(snap: Any) -> dict[str, Any]:
    """``UsQuoteSnapshot`` → 스냅샷 투영. 값과 ``fetched_at_utc`` 는 **항상 같이** 나간다.

    행마다 ``market`` 을 싣는다 — 미장은 서양식 색(초록↑/빨강↓)이라 국장(빨강↑/파랑↓)과 규약이
    다르고, 표면이 심볼명으로 시장을 추측하면 안 된다.
    """
    return {
        "rows": [
            # ``change``/``change_pct`` 는 파생값이라 부동소수 잡음(5.839999999999918)이 그대로
            # 스냅샷·LLM 입력에 새면 안 된다 → 반올림. ``current``/``prev_close`` 는 KIS 원본
            # 정밀도(4자리)라 손대지 않는다(원본 훼손 금지).
            {"symbol": q.symbol, "label": q.label, "current": q.current,
             "prev_close": q.prev_close, "change": round(q.change, 4),
             "change_pct": round(q.change_pct, 2), "market": q.market}
            for q in snap.quotes
        ],
        "fetched_at_utc": snap.fetched_at_utc,
        "source": snap.source,
        "market": snap.market,
        "blank_reason": snap.blank_reason,
    }


def _us_realtime_blank(reason: str) -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    from stockbot.markets.us.sources.kis_us_realtime import US_MARKET_TAG

    blank: dict[str, Any] = {"rows": [], "fetched_at_utc": None, "source": "kis",
             "market": US_MARKET_TAG, "blank_reason": reason}
    return {"index_live": dict(blank), "sectors_live": dict(blank)}


def _us_realtime_live(settings: Any, provider: Any = None) -> dict[str, Any]:
    """실시간 미국 지수·섹터 섹션. **축별 TTL**(지수 60s · 섹터 300s)·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 KIS quote client 로 모듈 싱글턴을 1회
    조립한다 — 매 export 마다 새로 만들면 앱키 전역 rate-limit 이 프로세스 안에서 단편화되고(P2-5),
    provider 가 들고 있는 **마지막 포착값도 함께 버려진다**.
    자격증명 부재 → honest blank(사유 문자열). export 를 절대 죽이지 않는다.
    """
    global _us_realtime_provider

    # 주입 provider 는 테스트 seam 이므로 TTL 캐시를 타지 않는다(모듈 전역 캐시가 호출 간에 새지
    # 않게 — `_kr_index_live` 와 같은 규약).
    use_cache = provider is None
    if provider is None:
        if _us_realtime_provider is None:
            try:
                from stockbot.markets.us.sources.kis_us_realtime import KisUsRealtimeProvider

                client = _quote_client_or_none(settings)
                if client is None:
                    return _us_realtime_blank(
                        "KIS quote 자격증명 부재 — 실시간 미국 지수·섹터 조회 불가"
                        "(us_market_brief 는 전일 종가 일 캐시)"
                    )
                _us_realtime_provider = KisUsRealtimeProvider(client)
            except Exception as exc:
                log.debug("us_realtime_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _us_realtime_blank(f"실시간 미국 시세 provider 조립 실패({type(exc).__name__}).")
        provider = _us_realtime_provider

    now_mono = _time.monotonic()
    section: dict[str, Any] = {}
    # 두 축을 **독립 TTL** 로 판정한다 — 한 축이 만료돼도 다른 축을 덩달아 재조회하지 않는다
    # (섹터 11콜이 지수 60s 주기에 끌려가면 rate-limit 예산을 독식한다).
    axes = (
        ("index_live", "index", _US_INDEX_TTL_SEC, provider.get_index),
        ("sectors_live", "sectors", _US_SECTOR_TTL_SEC, provider.get_sectors),
    )
    # 미장이 닫혀 있으면 지수·섹터 값이 고정이라 재조회를 보류한다(마지막 포착값 + 나이 유지).
    us_open = us_session_open(utc_now())
    for out_key, cache_key, base_ttl, getter in axes:
        ttl = _live_ttl_sec(base_ttl, market_open=us_open)
        at = _us_realtime_cache[f"{cache_key}_at_mono"]
        cached = _us_realtime_cache[cache_key]
        if use_cache and at is not None and (now_mono - at) < ttl and cached is not None:
            section[out_key] = cached
            continue
        try:
            fresh = _us_quotes_section(getter())
        except Exception as exc:  # provider 는 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
            log.debug("us_realtime_failed", extra={"axis": out_key, "error": repr(exc)[:120]})
            section[out_key] = _us_realtime_blank(
                f"실시간 미국 시세 조회 실패({type(exc).__name__})."
            )[out_key]
            continue
        if use_cache:
            _us_realtime_cache[cache_key] = fresh
            _us_realtime_cache[f"{cache_key}_at_mono"] = now_mono
        section[out_key] = fresh
    return section


# ── KR 야간 시장 축 (owner 2026-08-02 · 타 서비스 실물 대조) ─────────────────────────────────
# 요구: *"정규장 닫힌 시간에 삼성·하닉·현대차가 밖에서 얼마인지"* + *"지금 시장이 공포인지 탐욕인지"*.
# 소스 = 토큰화 perp(Binance·Hyperliquid 무키) · 런던 GDR(Yahoo) · KRX 야간선물(KIS quote-split
# prod 앱키) · 환율/VIX(Yahoo). 조립은 `stockbot/markets/kr/sources/night_market.py` 소관이고 여기는
# TTL·주입·투영만 한다.
#
# ⚠️ **TTL 위상이 다른 축과 정반대다.** 다른 실시간 축(`_kr_index_live`·`_us_realtime_live`)은
# "그 시장이 열려 있을 때 자주, 닫히면 보류"인데, 야간 축은 **국장이 닫혀 있을 때가 존재 이유**다:
#   · KR 정규장 열림  → 정규장 시세가 정본이므로 야간 축 재조회 **보류**(마지막 값 유지)
#   · KR 정규장 닫힘  → 90s TTL 로 갱신(이때가 이 카드가 일하는 시간)
# 그래서 기존 `_live_ttl_sec` 을 **`market_open=not kr_session_open(...)`** 로 부른다. 여기서
# 절전 게이트를 그대로 베끼면(=kr_session_open 을 그대로 넘기면) 야간 카드가 밤새 얼어붙는다.
_KR_NIGHT_TTL_SEC = 90.0
_kr_night_cache: dict[str, Any] = {"at_mono": None, "section": None}
_kr_night_provider: Any = None
#: USD/KRW 독립 축(2026-10-12 정민님 브리핑 개편, memo §1.3) — 야간 축(국장 정규장 동안 30분 보류)에서 떼어
#: 국장·미장 어느 세션이든 90 s 로 갱신한다. 주말(외환 휴장)은 절전 TTL.
_FX_TTL_SEC = 90.0
_TOKENIZED_MARKETS_TTL_SEC = 300.0
_tokenized_markets_cache: dict[str, Any] = {"at_mono": None, "section": None}
_tokenized_markets_provider: Any = None
_STOCK_WHALE_TTL_SEC = 900.0
_stock_whale_cache: dict[str, Any] = {"at_mono": None, "symbols": None, "section": None}
_stock_whale_provider: Any = None


def _night_quote_row(quote: Any, *, price_key: str) -> dict[str, Any]:
    """``NightQuote`` → 스냅샷 행. 값과 ``fetched_at``·``status``·``blank_reason`` 은 항상 같이 간다.

    ``price_key`` = 상품 종류에 맞는 필드명(토큰화 perp = ``perp`` · GDR = ``gdr``) — 소비자가
    "무엇의 가격인지"를 키 이름으로 읽는다.
    """
    return {
        "symbol": quote.symbol,
        "name": quote.name,
        "venue": quote.venue,
        f"{price_key}_usd": quote.price_usd,
        f"{price_key}_krw": quote.price_krw,
        "close_krw": quote.close_krw,
        "close_date": quote.close_date,
        "change_pct": quote.change_pct,
        "cross_venue_diff_pct": quote.cross_venue_diff_pct,
        "fetched_at": quote.fetched_at_utc,
        "status": quote.status,
        "blank_reason": quote.blank_reason,
        "source_type": "EQUITY_PERPETUAL_PROXY" if price_key == "perp" else "DEPOSITARY_RECEIPT",
        "shareholder_rights": False if price_key == "perp" else None,
        "disclaimer": (
            "현금결제 무기한 파생상품의 마크가격; 원주 소유권·배당·의결권 없음."
            if price_key == "perp" else None
        ),
    }


def _night_futures_row(quote: Any) -> dict[str, Any]:
    """``NightFuturesQuote`` → 스냅샷 투영. ``change_basis``·``base_price`` 를 반드시 동봉한다
    (야간세션 등락의 분모는 전일 종가가 아니라 기준가다 — 라벨 없이 숫자만 내면 거짓이 된다)."""
    return {
        "contract_code": quote.contract_code,
        "contract_name": quote.contract_name,
        "market_div": quote.market_div,
        "price": quote.price,
        "base_price": quote.base_price,
        "change": quote.change,
        "change_pct": quote.change_pct,
        "change_basis": quote.change_basis,
        "last_trade_date": quote.last_trade_date,
        "session_state": quote.session_state,
        "observed_at_utc": quote.observed_at_utc,
    }


def _fear_greed_section(gauge: Any) -> dict[str, Any]:
    """``FearGreedGauge`` → 스냅샷 투영. **재료 전량**(가용·미가용 모두)을 싣는다 — 합성 점수만
    내보내면 화면이 블랙박스가 되고 소비자가 "왜 공포인지"를 검증할 수 없다."""
    return {
        "score": gauge.score,
        "label": gauge.label,
        "available_count": gauge.available_count,
        "component_count": gauge.component_count,
        "components": [
            {"key": c.key, "label": c.label, "value": c.value, "unit": c.unit,
             "score": c.score, "available": c.available, "detail": c.detail,
             # 재료별 관측 시각 — 화면이 "각 재료를 언제 불러왔는가"를 정확히 말할 수 있어야
             # 한다(owner 2026-08-26: 낡은 재료가 시각 없이 합성돼 '탐욕'으로 위장된 실사고).
             "observed_at_utc": c.observed_at_utc}
            for c in gauge.components
        ],
        "blank_reason": gauge.blank_reason,
    }


def _kr_night_section(snapshot: Any) -> dict[str, Any]:
    """``NightMarketSnapshot`` → ``kr_night_live`` 섹션."""
    from stockbot.markets.kr.sources.night_market import NIGHT_MARKET_SCHEMA

    tokenized = [_night_quote_row(q, price_key="perp") for q in snapshot.tokenized]
    gdr = [_night_quote_row(q, price_key="gdr") for q in snapshot.gdr]
    priced = [r for r in (*tokenized, *gdr) if r.get("change_pct") is not None]
    has_any = bool(priced) or snapshot.night_futures is not None
    return {
        "schema": NIGHT_MARKET_SCHEMA,
        "status": "OBSERVED" if has_any else "EMPTY",
        "tokenized": tokenized,
        "gdr": gdr,
        "night_futures": (
            _night_futures_row(snapshot.night_futures)
            if snapshot.night_futures is not None
            else {"blank_reason": snapshot.night_futures_blank_reason}
        ),
        # 역외 KOSPI200 perp — **야간선물이 아니다**. 별도 키 + 자체 기준 라벨로 분리한다.
        "index_perp": (
            _night_futures_row(snapshot.index_perp) if snapshot.index_perp is not None else None
        ),
        "fear_greed": _fear_greed_section(snapshot.fear_greed),
        "usdkrw": snapshot.usdkrw,
        "usdkrw_blank_reason": snapshot.usdkrw_blank_reason,
        "source": "binance+hyperliquid+yahoo+kis",
        "fetched_at_utc": snapshot.as_of,
        "as_of": snapshot.as_of,
        "blank_reason": None if has_any else "야간 축 전 소스 결손 — 개별 행의 사유를 확인한다.",
    }


def _kr_night_blank(reason: str, *, status: str = "EMPTY") -> dict[str, Any]:
    """조회 자체가 불가능할 때의 정직한 빈 섹션(조용한 ``x or {}`` 폴백 금지)."""
    return {
        "schema": "kr_night_live.v1",
        "status": status,
        "tokenized": [],
        "gdr": [],
        "night_futures": {"blank_reason": reason},
        "index_perp": None,
        "fear_greed": {
            "score": None, "label": "판정불가", "available_count": 0, "component_count": 0,
            "components": [], "blank_reason": reason,
        },
        "usdkrw": None,
        "usdkrw_blank_reason": reason,
        "source": "binance+hyperliquid+yahoo+kis",
        "fetched_at_utc": None,
        "as_of": None,
        "blank_reason": reason,
    }


def _fx_blank(reason: str, *, status: str = "EMPTY") -> dict[str, Any]:
    """환율을 못 읽었을 때의 정직한 빈 섹션(값 0 으로 채우지 않는다)."""
    return {
        "schema": "fx_live.v1",
        "status": status,
        "symbol": "KRW=X",
        "usdkrw": None,
        "prev_close": None,
        "change": None,
        "change_pct": None,
        "market_time_utc": None,
        "fetched_at_utc": None,
        "source": "yahoo:KRW=X",
        "blank_reason": reason,
    }


def _fx_live(fetch: Any = None) -> dict[str, Any]:
    """USD/KRW 독립 축 섹션 — Yahoo ``KRW=X`` 한 번(야간 축·NAV 환산과 같은 ``fetch_yahoo_quotes`` 경로).

    값 = ``regularMarketPrice``, 전일 종가 = 원천의 ``chartPreviousClose``(없으면 ``previousClose``), 등락 = 그
    둘의 차와 비율(원천 행이 이미 싣는 ``change_pct`` 와 같은 식). 전일 종가가 없으면 등락은 ``None`` + 사유.
    ``market_time_utc`` = 원천이 말한 마지막 체결 시각(조회 시각과 따로 — 옛 값을 방금 값으로 위장하지 않는다).
    ``fetch`` 는 테스트 주입 seam(네트워크 0).
    """
    from stockbot.markets.kr.sources.night_market import USDKRW_YAHOO_SYMBOL, fetch_yahoo_quotes

    fetch = fetch or fetch_yahoo_quotes
    try:
        rows = fetch(((USDKRW_YAHOO_SYMBOL, "USD/KRW"),))
    except Exception as exc:  # 네트워크·형식 실패는 사유로 남긴다(다음 주기 재시도)
        return _fx_blank(f"USD/KRW 조회 실패({type(exc).__name__}).", status="UNAVAILABLE")
    row = next((r for r in rows or [] if isinstance(r, dict) and r.get("symbol") == USDKRW_YAHOO_SYMBOL), None)
    rate = _finite(row.get("current")) if row else None
    if rate is None or rate <= 0.0:
        return _fx_blank("USD/KRW 값 없음 — 원천 응답에 현재가가 없음.")
    prev = _finite(row.get("prev_close"))
    prev = prev if prev is not None and prev > 0.0 else None
    change = round(rate - prev, 4) if prev is not None else None
    change_pct = round((rate - prev) / prev * 100.0, 2) if prev is not None else None
    return {
        "schema": "fx_live.v1",
        "status": "OBSERVED",
        "symbol": USDKRW_YAHOO_SYMBOL,
        "usdkrw": rate,
        "prev_close": prev,
        "change": change,
        "change_pct": change_pct,
        "market_time_utc": row.get("market_time_utc"),
        "fetched_at_utc": utc_now_iso(),
        "source": "yahoo:KRW=X",
        "blank_reason": None if prev is not None else "전일 종가 없음 — 원천이 chartPreviousClose 를 싣지 않음(등락 미표기).",
    }


def _us_futures_change_marks(futures_section: Any) -> tuple[list[float], str | None]:
    """``_us_futures_live`` 섹션에서 ES/NQ 등락% + **대표 관측 시각**(가장 오래된 기여 시각)을
    뽑는다(재조회 0 — 같은 관측을 재사용). 시각은 행의 ``market_time_utc``(거래소 체결시각)
    우선, 없으면 섹션 ``fetched_at_utc``. 하나도 못 정하면 None — 공포탐욕 신선도 게이트가
    그 재료를 제외한다(시각 없는 재료를 신선으로 강등하지 않는다).
    """
    if not isinstance(futures_section, dict):
        return [], None
    section_at = futures_section.get("fetched_at_utc")
    pcts: list[float] = []
    times: list[str | None] = []
    for row in futures_section.get("rows") or []:
        if not isinstance(row, dict):
            continue
        pct = _finite(row.get("change_pct"))
        if pct is not None:
            pcts.append(pct)
            times.append(row.get("market_time_utc") or section_at)
    from stockbot.markets.kr.sources.night_market import oldest_observed_iso

    return pcts, oldest_observed_iso(times)


def _kr_night_live(
    settings: Any,
    provider: Any = None,
    *,
    us_futures_pcts: Sequence[float] = (),
    us_futures_observed_at: str | None = None,
) -> dict[str, Any]:
    """KR 야간 시장 축 섹션(토큰화 perp · GDR · 야간선물 · 공포탐욕). TTL 캐시·fail-soft.

    ``provider`` 는 테스트 주입 seam(네트워크 0). 미주입 시 모듈 싱글턴을 1회 조립한다 — 매 export
    마다 새로 만들면 KIS 앱키 rate-limit 이 프로세스 안에서 단편화된다(P2-5).
    KIS 자격증명이 없어도 **무키 축(perp·GDR·환율·VIX)은 그대로 산다** — 야간선물 축만 blank 다.
    """
    global _kr_night_provider

    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _kr_night_cache["at_mono"]
    # 위상 반전: 국장이 **닫혀 있을 때** 자주 갱신한다(§위 주석). `market_open` 인자에 부정을 넘긴다.
    ttl = _live_ttl_sec(_KR_NIGHT_TTL_SEC, market_open=not kr_session_open(utc_now()))
    if use_cache and at is not None and (now_mono - at) < ttl:
        cached: dict[str, Any] | None = _kr_night_cache["section"]
        if cached is not None:
            return cached

    if provider is None:
        if _kr_night_provider is None:
            try:
                from stockbot.markets.kr.sources.night_market import NightMarketProvider

                _kr_night_provider = NightMarketProvider(
                    yahoo_fetch=_fetch_yahoo_quotes_once,
                    kis_client=_quote_client_or_none(settings),
                    observe_dir=resolve_observe_dir(settings),
                )
            except Exception as exc:
                log.debug("kr_night_provider_build_failed", extra={"error": repr(exc)[:120]})
                return _kr_night_blank(f"야간 축 provider 조립 실패({type(exc).__name__}).")
        provider = _kr_night_provider

    try:
        section = _kr_night_section(provider.snapshot(
            us_futures_pcts=us_futures_pcts,
            us_futures_observed_at=us_futures_observed_at,
        ))
    except Exception as exc:  # provider 는 축별 자체 fail-soft — 도달 = 계약 파손이므로 사유를 남긴다
        log.debug("kr_night_live_failed", extra={"error": repr(exc)[:120]})
        return _kr_night_blank(f"야간 축 조립 실패({type(exc).__name__}).")

    if use_cache:
        _kr_night_cache.update(at_mono=now_mono, section=section)
    return section


def _tokenized_markets_blank(reason: str, *, status: str = "UNAVAILABLE") -> dict[str, Any]:
    return {
        "schema": "tokenized_markets.v1",
        "status": status,
        "as_of": None,
        "source": "Bybit public market API",
        "rows": [],
        "counts": {"BYBIT_XSTOCK_SPOT": 0, "BYBIT_TRADFI_PERP": 0},
        "errors": [],
        "blank_reason": reason,
    }


def _tokenized_markets_live(provider: Any = None) -> dict[str, Any]:
    """Backed spot tokens and equity perps as separate, all-session product types."""
    global _tokenized_markets_provider

    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _tokenized_markets_cache["at_mono"]
    if use_cache and at is not None and now_mono - at < _TOKENIZED_MARKETS_TTL_SEC:
        cached: dict[str, Any] | None = _tokenized_markets_cache["section"]
        if cached is not None:
            return cached
    if provider is None:
        if _tokenized_markets_provider is None:
            try:
                from stockbot.analysis.tokenized_markets import TokenizedMarketsProvider

                _tokenized_markets_provider = TokenizedMarketsProvider()
            except Exception as exc:
                return _tokenized_markets_blank(
                    f"토큰화 시장 provider 조립 실패({type(exc).__name__})."
                )
        provider = _tokenized_markets_provider
    try:
        _snapshot = provider.snapshot()
        if not isinstance(_snapshot, dict):
            raise TypeError("snapshot must be a dict")
        section: dict[str, Any] = _snapshot
    except Exception as exc:
        section = _tokenized_markets_blank(
            f"토큰화 시장 조회 실패({type(exc).__name__})."
        )
    if use_cache:
        _tokenized_markets_cache.update(at_mono=now_mono, section=section)
    return section


def _stock_whale_blank(reason: str, *, status: str = "UNAVAILABLE") -> dict[str, Any]:
    return {
        "schema": "external_position_consensus.v1",
        "status": status,
        "as_of": None,
        "source": "Hyperliquid public leaderboard + xyz clearinghouseState",
        "source_type": "HL_HIP3_PERP",
        "rows": [],
        "registered_symbols": [],
        "unmapped_symbols": [],
        "attempted_wallets": 0,
        "successful_wallets": 0,
        "errors": [],
        "blank_reason": reason,
        "disclaimer": "주식 연동 perp 포지션 프록시이며 원주 주주 거래가 아닙니다.",
    }


def _stock_whale_live(
    registered_rows: Sequence[dict[str, Any]], provider: Any = None
) -> dict[str, Any]:
    """Large-account HIP-3 positions restricted to active registered stocks."""
    global _stock_whale_provider

    symbols = tuple(sorted({
        str(row.get("symbol") or "").strip().upper()
        for row in registered_rows if isinstance(row, dict) and row.get("symbol")
    }))
    if not symbols:
        return _stock_whale_blank("등록된 주식 심볼이 없어 고래 추적 대상을 만들 수 없습니다.", status="EMPTY")
    use_cache = provider is None
    now_mono = _time.monotonic()
    at = _stock_whale_cache["at_mono"]
    if (
        use_cache and at is not None
        and _stock_whale_cache["symbols"] == symbols
        and now_mono - at < _STOCK_WHALE_TTL_SEC
    ):
        cached: dict[str, Any] | None = _stock_whale_cache["section"]
        if cached is not None:
            return cached
    if provider is None:
        if _stock_whale_provider is None:
            try:
                from stockbot.analysis.stock_whale_positions import (
                    StockWhalePositionProvider,
                )

                _stock_whale_provider = StockWhalePositionProvider()
            except Exception as exc:
                return _stock_whale_blank(
                    f"주식 고래 provider 조립 실패({type(exc).__name__})."
                )
        provider = _stock_whale_provider
    try:
        _snapshot = provider.snapshot(registered_rows)
        if not isinstance(_snapshot, dict):
            raise TypeError("snapshot must be a dict")
        section: dict[str, Any] = _snapshot
    except Exception as exc:
        section = _stock_whale_blank(f"주식 고래 조회 실패({type(exc).__name__}).")
    if use_cache:
        _stock_whale_cache.update(at_mono=now_mono, symbols=symbols, section=section)
    return section


# ── the registration set of the consensus axis (moved from ``readers``: a collection input) ──


def _ownership_registration_rows(
    kr_rows: Sequence[dict[str, Any]],
    state_dir: Path,
    *,
    kr_error: object = None,
) -> tuple[list[dict[str, Any]], str | None]:
    """KR 표면 + US 활성 관심종목을 ownership 관측 등록집합으로 합친다.

    US 원장은 공용 ``WatchlistCurationStore`` 판독 경로를 재사용한다. 파일 부재는 아직 US 관심종목이
    없는 정상 상태지만, 손상은 빈 등록집합으로 숨기지 않고 호출자가 ``PARTIAL`` 로 각인할 오류다.
    """
    rows: list[dict[str, Any]] = []
    seen: set[tuple[str, str]] = set()
    for source in kr_rows:
        if not isinstance(source, dict):
            continue
        symbol = str(source.get("symbol") or "").strip().upper()
        if not symbol:
            continue
        market = str(source.get("market") or "KR").strip().upper()
        identity = (market, symbol)
        if identity in seen:
            continue
        seen.add(identity)
        rows.append({**source, "symbol": symbol, "market": market})

    roots = us_context_roots(state_dir)
    if roots is None:  # ``state_dir`` 가 필수인 현재 호출에서는 방어 분기다.
        return rows, None
    symbols, note = read_us_watchlist_symbols(roots)
    for symbol in sorted(symbols):
        normalized = str(symbol or "").strip().upper()
        identity = ("US", normalized)
        if not normalized or identity in seen:
            continue
        seen.add(identity)
        rows.append({
            "symbol": normalized,
            "name": normalized,
            "market": "US",
            "registration_source": "US_WATCHLIST",
        })
    errors = [str(kr_error)[:300]] if kr_error else []
    if note and note.startswith("UNREADABLE:"):
        errors.append(f"US 워치리스트 손상: {note}"[:300])
    error = " | ".join(errors)[:300] or None
    return rows, error
