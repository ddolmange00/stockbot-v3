"""이벤트 창 would-block 스탬프(관측 전용) — order/shadow 두 진입 경로의 단일 소스.

목적 = "이 진입이 알려진 일정 이벤트(FOMC·CPI·KR 옵션만기·MSCI 리밸·실적시즌)의 창 안에서
일어났는가"를 **진입 1건 단위**로 영속해, 나중에 창 안/밖 진입의 net R 을 비교할 수 있게 한다.
그 비교가 나오기 전까지 이 층은 아무것도 막지 않는다(measure-then-weight·원칙 G).

⛔ 행동 변화 0 (절대 계약): 산출은 ``EntryDecision.entry_meta["event_window"]``(→ ENTRY_SNAPSHOT
feature_snapshot·저널) · deny 원장 ``features`` · shadow ``ShadowBook`` provenance 세 관측 sink 로만
흐르고 액션·수량·가격·리스크 판정 어디에도 들어가지 않는다.  ``would_block`` 이라는 이름 그대로
"게이트였다면 막았을 종류"의 **기록**이다(잠금 = tests/unit/test_event_windows.py 뮤테이션 절).

이미 가동 중인 이벤트 게이트와의 관계
------------------------------------
US shadow 러너의 ``read_us_event_soon``(W11-A, 오늘/내일 미 지표 발표 = 신규 진입 보류)와 KR 불타기
채널의 ``load_us_event_soon``/``load_kr_macro_event_soon`` 은 **그대로 둔다**.  이 모듈은 그것들을
호출하지도 대체하지도 않고, 같은 원장을 **시각 단위**로 다시 읽어 관측만 만든다(날짜 단위 게이트 ≠
시각 단위 창).

판독 계약
--------
* 원장 = ``data/state/macro_releases.sqlite3``(:class:`~trade.infra.macro_release_store.
  MacroReleaseStore`).  **부재 = MISSING**(생산자 미가동 = 정상), **판독 실패 = UNREADABLE**.  둘을
  한 값으로 접지 않는다 — "볼 문서가 없다"와 "봤는데 못 읽었다"는 다른 사실이다.
* 진입 tick 마다 sqlite 를 다시 여는 것을 막기 위해 **파일 mtime 캐시**를 쓴다
  (:data:`MACRO_LEDGER_CACHE`, ``external_context_stamp`` 의 같은 관례).  창 판정은 캐시된 행에
  대해 매 호출 다시 계산한다 — 창은 시각 함수라 캐시하면 안 된다.
* 원장이 없어도 KR 규칙 창(만기·MSCI·실적시즌)은 계산된다.  그래서 스탬프는 **항상** 만들어지고
  (예외 시에만 ``None``), 창 0 건도 기록된다 — 창 밖 진입이 곧 측정의 대조군이라 "확인했는데 없음"과
  "확인한 적 없음"이 구분돼야 한다.
"""
from __future__ import annotations

from collections.abc import Callable, Mapping, Sequence
from datetime import datetime
from pathlib import Path
from typing import Any

from stockbot.market_data.event_windows import (
    MARKET_KR,
    MARKET_US,
    active_event_windows,
)
from stockbot.market_data.macro_release_store import MACRO_RELEASE_STORE_FILENAME, MacroReleaseStore
from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
from stockbot.shared.utils.logging import get_logger
from stockbot.shared.utils.time_utils import utc_now

log = get_logger(__name__)

EVENT_WINDOW_STAMP_SCHEMA = "event_window_stamp.v1"

LEDGER_LIVE = "LIVE"
LEDGER_MISSING = "MISSING"
LEDGER_UNREADABLE = "UNREADABLE"

#: 저널 1건에 싣는 창 상세의 상한.  창은 보통 0~3 건이지만 실적시즌+만기+발표가 겹치면 늘어난다 —
#: ``would_block`` 목록(종류)은 항상 전량이고 잘리는 것은 **상세**뿐이다.
MAX_WINDOW_ROWS = 8

#: 파일 경로 → (mtime, 원장 행).  진입 tick 당 stat 1회·원장 갱신 시에만 재판독.
MACRO_LEDGER_CACHE: dict[str, tuple[float, list[dict[str, Any]]]] = {}


def macro_ledger_rows(state_root: str | Path) -> tuple[list[dict[str, Any]], str, str | None]:
    """``(행, 상태, 사유)``.  상태 = LIVE / MISSING / UNREADABLE(원칙 D — 결손을 0 으로 강등 금지)."""
    path = Path(state_root) / MACRO_RELEASE_STORE_FILENAME
    key = str(path)
    try:
        mtime = path.stat().st_mtime
    except FileNotFoundError:
        return [], LEDGER_MISSING, "거시 발표 PIT 원장이 아직 없습니다(수집기 미가동)."
    except OSError as exc:
        return [], LEDGER_UNREADABLE, f"거시 발표 원장 stat 실패: {type(exc).__name__}"
    hit = MACRO_LEDGER_CACHE.get(key)
    if hit is not None and hit[0] == mtime:
        return hit[1], LEDGER_LIVE, None
    try:
        # 창 판정은 시각 함수라 여기서 날짜로 자르지 않는다(행 전량을 캐시하고 판정에서 필터).
        rows = [row for row in MacroReleaseStore(path).latest(None, None) if isinstance(row, dict)]
    except Exception as exc:  # sqlite 손상·경합·스키마 결손 — 진입은 그대로 진행
        log.warning("event_window_macro_ledger_unreadable", extra={"error": repr(exc)[:200]})
        return [], LEDGER_UNREADABLE, f"거시 발표 원장 판독 실패: {type(exc).__name__}"
    MACRO_LEDGER_CACHE[key] = (mtime, rows)
    return rows, LEDGER_LIVE, None


def event_window_entry_stamp(
    state_root: str | Path,
    *,
    market: str,
    now: datetime | None = None,
    read: Callable[
        [str | Path], tuple[Sequence[Mapping[str, Any]], str, str | None]
    ] = macro_ledger_rows,
) -> dict[str, object] | None:
    """진입 결정 시각의 이벤트 창 기록.  예기치 못한 실패만 ``None``(fail-soft·honest 결측).

    ``market`` = 이 진입 경로가 서는 시장 축(KR 주문/shadow 루프 = ``KR``).  기본값을 두지 않는
    이유는 축을 빠뜨린 호출부가 생기는 순간 미장 진입에 KR 만기 창이 붙기 때문이다.
    """
    try:
        instant = now or utc_now()
        rows, ledger_status, blank_reason = read(state_root)
        axis = str(market).strip().upper()
        scan = active_event_windows(
            now=instant,
            market=axis,
            macro_rows=rows,
            # KR 축에서만 휴장 캘린더가 필요하다(규칙 창). 미장은 원장 창만 본다.
            is_open_day=kr_is_open_day if axis == MARKET_KR else None,
        )
        return {
            "schema": EVENT_WINDOW_STAMP_SCHEMA,
            "market": axis,
            "as_of_utc": instant.isoformat(),
            # lead 계약의 ``event_window_would_block`` = 이 목록(활성 창의 이벤트 종류).
            "would_block": list(scan.event_kinds),
            "tags": list(scan.tags),
            "windows": [window.to_dict() for window in scan.windows[:MAX_WINDOW_ROWS]],
            "window_count": len(scan.windows),
            # 판정 불가 사유(휴장 캘린더 미상·원장 행 파손). 빈 목록 = 전부 판정됨.
            "unresolved": list(scan.unresolved),
            "macro_ledger_status": ledger_status,
            "blank_reason": blank_reason,
            # 관측 계약 각인 — 이 값을 읽는 사람이 "가중이 걸려 있나"를 추측하지 않게 한다.
            "analysis_unit": "DAY_LEVEL",
            "decision_weight": 0.0,
            "applied_to_entry": False,
        }
    except Exception as exc:  # 관측물 1건 때문에 진입 평가를 죽이지 않는다
        log.warning(
            "event_window_stamp_failed",
            extra={"market": market, "error": repr(exc)[:200]},
        )
        return None


__all__ = [
    "EVENT_WINDOW_STAMP_SCHEMA",
    "LEDGER_LIVE",
    "LEDGER_MISSING",
    "LEDGER_UNREADABLE",
    "MACRO_LEDGER_CACHE",
    "MARKET_KR",
    "MARKET_US",
    "MAX_WINDOW_ROWS",
    "event_window_entry_stamp",
    "macro_ledger_rows",
]
