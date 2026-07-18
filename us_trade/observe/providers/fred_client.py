"""FRED releases/dates — 미 경제지표 **발표 일정**(무료·조사 확정 2026-07-19 plan_desk_report §3).

핵심 판정: `include_release_dates_with_no_data=true` 가 **미래 발표 예정일**을 반환(FRED 공식 문서
원문 — 기존 "경제지표 캘린더 무료 부재" 판정을 정정한 유일 소스). 화이트리스트는 release_id 가
아니라 **release_name 부분 문자열**(응답이 이름을 주므로 ID 매핑 날조 불요 — 원칙 A).

read-only·키 = FRED_API_KEY(caller 주입·본 모듈 os.environ 무접촉)·fail-soft 전 계층.
"""
from __future__ import annotations

import logging
from typing import Any

import httpx

logger = logging.getLogger(__name__)

_BASE = "https://api.stlouisfed.org/fred/releases/dates"
_TIMEOUT = 15.0
# 데스크 중요 지표(이름 부분매칭·대소문자 무시) — FOMC/고용/물가/GDP/소매/PCE. 조사 노트: 정확
# 명칭 세트는 첫 라이브 응답으로 보정(probe 항목) — 미매칭 = 그냥 미표시(날조 0·fail-soft).
KEY_RELEASE_PATTERNS: tuple[str, ...] = (
    "consumer price index", "employment situation", "gross domestic product",
    "fomc", "personal income", "producer price index", "advance monthly sales",
)


def fetch_us_econ_calendar(
    api_key: str, *, from_date: str, to_date: str, limit: int = 30,
    fetch_fn=None,
) -> list[dict[str, Any]]:
    """향후 발표 일정 [{date, name}](date 오름차순·핵심 지표만). 실패/키 부재 = [](fail-soft)."""
    if not api_key or not api_key.strip():
        return []
    try:
        if fetch_fn is not None:
            payload = fetch_fn(from_date, to_date)
        else:
            resp = httpx.get(_BASE, params={
                "api_key": api_key.strip(), "file_type": "json",
                "include_release_dates_with_no_data": "true",
                "realtime_start": from_date, "realtime_end": to_date,
                "sort_order": "asc", "limit": "1000",
            }, timeout=_TIMEOUT)
            resp.raise_for_status()
            payload = resp.json()
    except Exception as exc:
        logger.warning("fred econ calendar fetch failed: %s", exc)
        return []
    rows = payload.get("release_dates") if isinstance(payload, dict) else None
    if not isinstance(rows, list):
        return []
    out: list[dict[str, Any]] = []
    for r in rows:
        if not isinstance(r, dict):
            continue
        date = str(r.get("date") or "").strip()
        name = str(r.get("release_name") or "").strip()
        if not date or not name:
            continue
        if not (from_date <= date <= to_date):
            continue  # realtime 파라미터 시맨틱 방어 — 윈도우 밖 드롭(보수측)
        low = name.lower()
        if not any(pat in low for pat in KEY_RELEASE_PATTERNS):
            continue
        out.append({"date": date, "name": name})
        if len(out) >= limit:
            break
    return out


__all__ = ["KEY_RELEASE_PATTERNS", "fetch_us_econ_calendar"]
