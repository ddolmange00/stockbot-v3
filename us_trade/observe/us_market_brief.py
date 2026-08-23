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
from pathlib import Path
from typing import Any

from trade.shared.utils.atomic_json import write_json
from trade.shared.utils.time_utils import market_trading_date, utc_now_iso

logger = logging.getLogger(__name__)

# 캐시 파일명(SSOT — surface_export 가 같은 이름을 읽는다).
US_MARKET_BRIEF_FILENAME = "us_market_brief.json"
_NEWS_LIMIT = 8  # 브리핑 헤드라인 수(표시용 — 과다 나열 방지)


def _read_cache(path: Path) -> dict[str, Any] | None:
    try:
        d = json.loads(path.read_text(encoding="utf-8"))
        return d if isinstance(d, dict) else None
    except (OSError, ValueError):
        return None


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
                    "kst_date": today_kst,
                    "fetched_at_utc": utc_now_iso(),
                    "quotes": [], "sectors": [], "earnings": [], "news": [],
                    "econ_calendar": official_econ,
                }
                write_json(path, brief)
                return brief
            return cached
        from us_trade.observe.providers.finnhub_client import FinnhubClient

        client = FinnhubClient(api_key)
        quotes = client.fetch_us_market_snapshot()  # fail-soft: 실패 심볼 결측
        sectors = client.fetch_us_sector_snapshot()  # 섹터 로테이션 11종(owner — 어느 섹터가 핫했나)
        news = client.fetch_market_news(limit=_NEWS_LIMIT)  # fail-soft: 실패 = []
        # 미장 실적 캘린더(향후 14일·일 1콜 — plan_desk_report §3). amc/bmo = 내일 국장 갭 축.
        from datetime import date, timedelta
        _d0 = date.fromisoformat(f"{today_kst[:4]}-{today_kst[4:6]}-{today_kst[6:]}") \
            if len(today_kst) == 8 else date.fromisoformat(today_kst)
        earnings = client.fetch_earnings_calendar(
            from_date=_d0.isoformat(), to_date=(_d0 + timedelta(days=14)).isoformat(),
        )
        if official_econ is not None:
            econ = official_econ
        else:
            # Backward-compatible fallback for old one-shot callers.  The shared desk coordinator
            # passes official rows, so production no longer treats the broad FRED release-name
            # matcher as the authoritative calendar.
            from us_trade.observe.providers.fred_client import fetch_us_econ_calendar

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
            "earnings": sorted(earnings, key=lambda r: (r["date"], r["symbol"])),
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
        from datetime import date, timedelta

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
    return any(
        isinstance(e, dict) and e.get("date") in window
        for e in cached["econ_calendar"]
    )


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
    "US_MARKET_BRIEF_FILENAME",
    "load_us_event_soon",
    "read_us_event_soon",
    "refresh_us_market_brief",
]
