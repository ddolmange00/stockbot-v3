"""KR-EC — 국장 실적 캘린더(예정일 추정) 일 캐시 (plan_desk_report §3-1 · owner 스크래핑 채택 2026-07-19).

국장은 실적 "예정일" 공식 API 가 없다(DART = 사후 공시만). 층위 설계(신뢰 우선순위):
  L1 KIND IR일정 스크래핑 — **미배선**(엔드포인트 probe 잔여 — §3-1 등재. 이 모듈의 rows 병합
     자리에 끼우는 플러그인 구조).
  L2 DART IR개최 공시 — **미배선**(개최 예정일이 본문에 있어 표제만으로 불가 — 본문 파싱 후속).
  L3 **과거 발표일 패턴 역산(이 모듈의 코어)** — 직전 2년 실적 공시(잠정실적·분기/반기/사업보고서)
     접수일의 분기말-오프셋 중앙값으로 다음 발표일 추정. 상장사 발표일은 관성이 강함(토스류 수집
     방식의 무료 재현). basis="pattern"·estimated=true 정직 라벨.
  L4 법정기한 폴백 — 표본 부족 시 분기말+45일(사업연도말+90일) **마감일** 기준. basis="statutory".

산출 = 단일 calendar dict(KST 일 캐시 `kr_earnings_calendar.json`): rows[{symbol, date, basis,
estimated, n_samples, deadline}]. 소비 = ①surface_export "kr_earnings"(표시) ②`load_kr_earnings_soon`
(보유 심볼 발표 임박 = 불타기 보류 채널 OR 합류 — R5 load_us_event_soon 동형·demote-only·
basis="pattern" 만 발화[statutory 는 45/90일 폭 마감일이라 임박 신호로 부정직]).

fail-soft 계약(us_market_brief 동형): 키 부재/전량 실패 = 구 캐시 유지·same-day = fetch 0.
날조 금지(원칙 A): 모든 날짜는 추정 라벨을 달고 나가며 확정일 소스(L1/L2)가 생기면 상위 층이 덮는다.
"""
from __future__ import annotations

import logging
import re
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

import httpx

from trade.observe.providers.dart_client import (
    DartApiError,
    fetch_corp_code_map,
    fetch_disclosure_list,
)
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.time_utils import market_trading_date

log = logging.getLogger(__name__)

KR_EARNINGS_CALENDAR_FILENAME = "kr_earnings_calendar.json"

# 실적 공시 표제(rcept 표제 실어휘): 잠정 영업실적 + 정기보고서 3종. 광의 매칭 금지(원칙 A —
# "실적" 단독은 IR/전망 공시 오포함).
_EARNINGS_TITLE_RX = re.compile(r"영업\s*\(?잠정\)?\s*실적|분기보고서|반기보고서|사업보고서")
_LOOKBACK_DAYS = 730          # 패턴 표본 = 직전 2년(≈8분기)
_MIN_PATTERN_SAMPLES = 2      # 표본 < 2 = 패턴 부정직 → L4 statutory 폴백
_MAX_SYMBOLS = 60             # 일 배치 상한(DART 일 한도 대비 미미·후보+보유 커버)
_STATUTORY_QUARTER_DAYS = 45  # 분기·반기보고서 법정 제출기한
_STATUTORY_ANNUAL_DAYS = 90   # 사업보고서(4Q) 법정 제출기한


def _quarter_end_on_or_before(d: date) -> date:
    """d 이전(포함) 가장 최근 분기말."""
    for m, day in ((12, 31), (9, 30), (6, 30), (3, 31)):
        q = date(d.year, m, day)
        if q <= d:
            return q
    return date(d.year - 1, 12, 31)


def _next_quarter_end(q: date) -> date:
    return _quarter_end_on_or_before(q + timedelta(days=93))


def _statutory_days(qend: date) -> int:
    return _STATUTORY_ANNUAL_DAYS if qend.month == 12 else _STATUTORY_QUARTER_DAYS


def estimate_next_earnings(past_filings: list[date], today: date) -> dict[str, Any]:
    """과거 실적 공시일들 → 다음 발표 추정(L3 패턴 · 부족 시 L4 statutory).

    오프셋 = 공시일 - 직전 분기말. 연차(4Q·기한 90일)와 분기(45일)는 구조가 달라 **버킷 분리**
    (annual vs quarterly) 후 대상 분기의 버킷 중앙값을 쓴다(혼합 중앙값 = 계통 편향). 추정일은
    법정기한을 넘지 않게 클램프(기한 후 발표 = 규정 위반이라 prior 로 부정직). 대상 분기 =
    직전 분기말(이미 그 분기 공시가 관측됐으면 다음 분기말).
    """
    latest_q = _quarter_end_on_or_before(today)
    target_q = latest_q
    if any(f > latest_q for f in past_filings):
        target_q = _next_quarter_end(latest_q)
    deadline = target_q + timedelta(days=_statutory_days(target_q))

    offsets: list[int] = []
    for f in past_filings:
        anchor = _quarter_end_on_or_before(f - timedelta(days=1))
        is_annual_anchor = anchor.month == 12
        if is_annual_anchor != (target_q.month == 12):
            continue  # 버킷 불일치(연차↔분기) 표본 제외
        off = (f - anchor).days
        if 1 <= off <= _STATUTORY_ANNUAL_DAYS + 30:  # 비정상(지연 공시 등) 아웃라이어 컷
            offsets.append(off)

    if len(offsets) >= _MIN_PATTERN_SAMPLES:
        offsets.sort()
        median = offsets[len(offsets) // 2]
        est = min(target_q + timedelta(days=median), deadline)
        return {
            "date": est.isoformat(), "basis": "pattern", "estimated": True,
            "n_samples": len(offsets), "deadline": deadline.isoformat(),
        }
    return {
        "date": deadline.isoformat(), "basis": "statutory", "estimated": True,
        "n_samples": len(offsets), "deadline": deadline.isoformat(),
    }


def _read_cache(path: Path) -> dict[str, Any] | None:
    raw = read_json_or_none(path)
    return raw if isinstance(raw, dict) else None


def _default_get_json(url: str, params: dict[str, str]) -> dict:
    with httpx.Client(timeout=10.0) as client:
        r = client.get(url, params=params)
        r.raise_for_status()
        return r.json()


def _default_get_bytes(url: str, params: dict[str, str]) -> bytes:
    with httpx.Client(timeout=30.0) as client:
        r = client.get(url, params=params)
        r.raise_for_status()
        return r.content


def refresh_kr_earnings_calendar(
    api_key: str | None,
    symbols: list[str],
    state_dir: str | Path,
    *,
    now: datetime | None = None,
    get_json=None,
    get_bytes=None,
) -> dict[str, Any] | None:
    """KST 일 캐시 갱신(same-day = fetch 0). 키 부재/전량 실패 = 구 캐시 유지(fail-soft).

    콜 예산: same-day 히트 0콜 · 미스 = corpCode 1콜 + 심볼당 list.json 1콜(상한 _MAX_SYMBOLS —
    DART 일 한도 대비 미미). 절대 raise 하지 않는다(러너 export 데몬 무중단 계약 — us brief 동형).
    """
    try:
        path = Path(state_dir) / KR_EARNINGS_CALENDAR_FILENAME
        kst_date = market_trading_date("KR", now)
        kst_iso = f"{kst_date[:4]}-{kst_date[4:6]}-{kst_date[6:]}" if len(kst_date) == 8 else kst_date
        cached = _read_cache(path)
        if cached is not None and cached.get("kst_date") == kst_iso:
            return cached
        if not api_key or not symbols:
            return cached  # 키/대상 부재 = 구 캐시 유지(정직 no-op)

        gj = get_json or _default_get_json
        gb = get_bytes or _default_get_bytes
        try:
            corp_map = fetch_corp_code_map(gb, api_key)
        except Exception as exc:
            log.warning("kr_earnings: corpCode 실패 — 구 캐시 유지: %r", exc)
            return cached

        today = datetime.now(UTC).astimezone().date() if now is None else (
            now.date() if isinstance(now, datetime) else now
        )
        bgn = (today - timedelta(days=_LOOKBACK_DAYS)).strftime("%Y%m%d")
        end = today.strftime("%Y%m%d")
        rows: list[dict[str, Any]] = []
        for sym in symbols[:_MAX_SYMBOLS]:
            corp = corp_map.get(sym)
            if not corp:
                continue
            try:
                recs = fetch_disclosure_list(gj, api_key, corp, bgn, end)
            except (DartApiError, Exception) as exc:  # 심볼 독립 fail-soft
                log.debug("kr_earnings[%s]: list 실패 skip: %r", sym, exc)
                continue
            past = sorted({
                date(int(r.rcept_dt[:4]), int(r.rcept_dt[4:6]), int(r.rcept_dt[6:]))
                for r in recs
                if r.rcept_dt and _EARNINGS_TITLE_RX.search(r.report_nm or "")
            })
            est = estimate_next_earnings(list(past), today)
            rows.append({"symbol": sym, **est})

        if not rows:
            log.warning("kr_earnings: 산출 0행 — 구 캐시 유지")
            return cached
        rows.sort(key=lambda r: r["date"])
        out = {
            "kst_date": kst_iso,
            "generated_at_utc": datetime.now(UTC).isoformat(),
            "source": "DART pattern-backcast (L3) + statutory fallback (L4) — L1 KIND/L2 IR 미배선",
            "rows": rows,
        }
        write_json(path, out)
        return out
    except Exception as exc:  # 러너 데몬 무중단 계약 — 절대 전파 금지
        log.warning("kr_earnings: refresh 실패(fail-soft): %r", exc)
        return None


def load_kr_earnings_soon(
    state_dir: str | Path, symbol: str, *, now: datetime | None = None, days: int = 1
) -> bool:
    """보유 심볼의 실적 발표 임박(오늘~+days) 여부 — 불타기 보류 채널 OR 합류(demote-only).

    basis=="pattern" 만 발화: statutory 는 45/90일 폭 '마감일'이라 임박 신호로 부정직(false
    positive 로 불타기를 상시 잠가버림 — 위험 감소라도 무근거 상시 veto 는 채널 오염). 캐시
    부재/파손/심볼 미등재 = False(inert)·절대 raise 없음.
    """
    try:
        cached = _read_cache(Path(state_dir) / KR_EARNINGS_CALENDAR_FILENAME)
        if not cached:
            return False
        kst = market_trading_date("KR", now)
        d0 = date.fromisoformat(f"{kst[:4]}-{kst[4:6]}-{kst[6:]}" if len(kst) == 8 else kst)
        window = {(d0 + timedelta(days=i)).isoformat() for i in range(days + 1)}
        return any(
            isinstance(r, dict) and r.get("symbol") == symbol
            and r.get("basis") == "pattern" and r.get("date") in window
            for r in cached.get("rows") or []
        )
    except Exception:
        return False


def symbols_from_latest_candidates(
    observe_dir: str | Path, *, market: str = "KR", cap: int = _MAX_SYMBOLS
) -> list[str]:
    """최신 후보 파일(이름순 최대 = 최신 날짜)의 심볼 목록 — 일 배치 대상(추가 콜 0·직독).

    후보 파일 부재/파손 = [](배치 no-op — refresh 가 구 캐시 유지). rank 순 유지·상한 cap.
    """
    try:
        files = sorted(Path(observe_dir).glob(f"{market}_*.json"))
        if not files:
            return []
        doc = read_json_or_none(files[-1])
        if not isinstance(doc, dict):
            return []
        out: list[str] = []
        for c in doc.get("candidates") or []:
            sym = c.get("symbol") if isinstance(c, dict) else None
            if isinstance(sym, str) and sym and sym not in out:
                out.append(sym)
        return out[:cap]
    except Exception:
        return []


__all__ = [
    "KR_EARNINGS_CALENDAR_FILENAME",
    "estimate_next_earnings",
    "load_kr_earnings_soon",
    "refresh_kr_earnings_calendar",
    "symbols_from_latest_candidates",
]
