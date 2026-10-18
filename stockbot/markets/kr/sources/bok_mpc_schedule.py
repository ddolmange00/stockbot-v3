"""한국은행 금융통화위원회 통화정책방향 결정회의 일정 — 손으로 선언한 표(``config/bok_mpc_meetings.v1.json``) → 상태 캐시.

**왜 수집기가 아니라 표인가**: 한국은행 저작권보호방침(https://www.bok.or.kr/portal/main/contents.do?menuNo=200228,
2026-10-18 원문) 3항이 공공데이터 목록 밖 정보를 직접·심층 링크 밖의 방법으로 쓰려면 사전 승인을 받으라고 한다. 회의 일정은
그 목록에서 찾지 못했다. 그래서 리드 결정(2026-10-18, (b))대로 사람이 공지를 보고 **날짜만** 표에 적는다 — 날짜는 사실이지
복제가 아니다. 공지에 발표 시각이 없어 시각을 싣지 않는다(지어내지 않는다).

**만료**: 표의 마지막 회의가 지나고 다음 해 일정이 아직 적히지 않았으면 행을 만들지 않고 ``TABLE_EXPIRED`` 와 사유를 남긴다
(날짜를 추측하지 않는다). 사람이 연 2회(다음 해 일정 공지 · 변경 공지) 표를 고친다.

네트워크 0. 데스크 조정자(``refresh_desk_market_data``)가 하루 한 번 캐시를 쓰고, Rust 데스크 투영
(``legacy_import::desk_projection::files::kr_macro_calendar``)이 국장 경제 일정에 합친다.
"""

from __future__ import annotations

import json
from collections.abc import Mapping
from datetime import date, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.utils.atomic_json import write_json
from stockbot.shared.utils.time_utils import market_trading_date

BOK_MPC_TABLE = Path("config") / "bok_mpc_meetings.v1.json"
BOK_MPC_TABLE_SCHEMA = "bok_mpc_meetings.v1"
BOK_MPC_CACHE_FILENAME = "bok_mpc_schedule.json"
BOK_MPC_CACHE_SCHEMA = "bok_mpc_schedule.v1"
BOK_MPC_KIND = "BOK_MPC"
BOK_MPC_TITLE = "금융통화위원회 통화정책방향 결정회의"
BOK_MPC_ATTRIBUTION = "한국은행 금융통화위원회 회의 일정 공지(사람이 날짜만 옮긴 표)"
#: 공지에 시각이 없다는 행 칸의 사유(데스크가 그대로 보인다).
NO_TIME_REASON = "한국은행 공지에 발표 시각 없음 — 날짜만(시각을 지어내지 않음)"


def build_schedule(table: Mapping[str, Any], *, today_kst: str) -> dict[str, Any]:
    """선언 표 → 캐시 문서. 순수 함수 — 표가 계약과 다르면 ``ValueError``."""
    if table.get("schema") != BOK_MPC_TABLE_SCHEMA:
        raise ValueError(f"bok_mpc table schema {table.get('schema')!r} (expected {BOK_MPC_TABLE_SCHEMA})")
    source_url = str(table.get("source_url") or "")
    if not source_url.startswith("https://www.bok.or.kr/"):
        raise ValueError("bok_mpc table source_url must be the BOK announcement")
    checked_on = date.fromisoformat(str(table["checked_on"])).isoformat()
    today = date.fromisoformat(today_kst)
    meetings = sorted({date.fromisoformat(str(row["date"])) for row in table.get("meetings") or []})
    if not meetings:
        raise ValueError("bok_mpc table has no meeting")
    rows = [
        {
            "event_id": f"KR:BOK:{BOK_MPC_KIND}:{day.isoformat()}",
            "kind": BOK_MPC_KIND,
            "country": "KR",
            "title": BOK_MPC_TITLE,
            "scheduled_at_kst": day.isoformat(),
            "scheduled_at_utc": None,
            "scheduled_at_utc_blank_reason": NO_TIME_REASON,
            "source_url": source_url,
            "attribution": BOK_MPC_ATTRIBUTION,
            "schedule_source": "BOK_MPC_DECLARED",
            "quality": "DECLARED_SCHEDULE",
            "checked_on": checked_on,
        }
        for day in meetings
    ]
    upcoming = [day for day in meetings if day >= today]
    next_year = table.get("next_year") if isinstance(table.get("next_year"), Mapping) else {}
    if upcoming:
        status, blank_reason = "OK", None
    else:
        status = "TABLE_EXPIRED"
        blank_reason = (
            f"금통위 일정 표 만료 — 마지막 회의 {meetings[-1].isoformat()} 이 지났고 "
            f"{next_year.get('year') or meetings[-1].year + 1}년 일정이 표에 없음"
            f"(공지 확인 {next_year.get('checked_on') or checked_on}: {next_year.get('status') or '미확인'}) — 사람이 표를 갱신해야 함"
        )
    return {
        "schema": BOK_MPC_CACHE_SCHEMA,
        "kst_date": today_kst,
        "status": status,
        "rows": rows,
        "last_meeting": meetings[-1].isoformat(),
        "checked_on": checked_on,
        "source_url": source_url,
        "attribution": BOK_MPC_ATTRIBUTION,
        "blank_reason": blank_reason,
    }


def refresh_bok_mpc_schedule(state_dir: str | Path, *, project_root: Path, now: datetime) -> dict[str, Any]:
    """선언 표를 읽어 ``<state_dir>/bok_mpc_schedule.json`` 을 쓴다(같은 KST 날 = 다시 씀, 네트워크 0)."""
    table = json.loads((project_root / BOK_MPC_TABLE).read_text(encoding="utf-8"))
    doc = build_schedule(table, today_kst=market_trading_date("KR", now))
    write_json(Path(state_dir) / BOK_MPC_CACHE_FILENAME, doc)
    return {"status": doc["status"], "row_count": len(doc["rows"]), "blank_reason": doc["blank_reason"]}


__all__ = [
    "BOK_MPC_CACHE_FILENAME",
    "BOK_MPC_KIND",
    "BOK_MPC_TABLE",
    "build_schedule",
    "refresh_bok_mpc_schedule",
]
