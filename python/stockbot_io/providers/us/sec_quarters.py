"""SEC DERA 분기 데이터셋(FSDS · N-PORT)의 **어느 분기를 받을지** — 게시 목록 판정 + 받은 분기 원장(DAT-24d).

2026-10-03 두 번째 실행: 래퍼가 "오늘의 바로 앞 분기"(``2026q3``)를 넘겼고, 분기가 9-30 에 끝난 직후라 SEC 가 아직 올리지 않아
``…/2026q3.zip`` · ``…/2026q3_nport.zip`` 둘 다 HTTP 404 → 종료코드 2 였다. 실패가 아니라 미게시다.

* **게시 판정** = SEC 데이터셋 페이지(키 없음)의 zip 링크 목록. 2026-10-03 실독: FSDS 페이지
  ``www.sec.gov/data-research/sec-markets-data/financial-statement-data-sets`` 에 2009q1~2026q2 (70개), N-PORT 페이지
  ``…/form-n-port-data-sets`` 에 2019q4~2026q2 (27개). 같은 날 HEAD: zip ``Last-Modified`` FSDS 2025q4 = 2026-01-13 ·
  2026q1 = 04-13 · 2026q2 = 08-19, N-PORT 2025q4 = 2026-01-07 · 2026q1 = 04-06 · 2026q2 = 07-09 — 분기말 뒤 1~7주. 링크가 하나도
  없으면 페이지 모양이 바뀐 것이라 실패(빈 목록을 "게시 없음" 으로 꾸미지 않는다).
* **기본 대상** = 게시된 가장 최근 분기 + 그 앞 ``backfill`` 분기 중 아직 원장에 없는 것, 최근 것부터 한 실행에 ``max_per_run``
  개까지(나머지는 다음 실행이 이어 받는다). 끝난 분기인데 목록에 없으면 사유 한 줄("미게시 — 다음 실행")이고 실패가 아니다.
* **원장** = ``<state>/open_data/sec_quarters/<source>.json`` (``open_data_sec_quarters.v1``): 커밋 실행이 종료코드 0 으로 끝난
  분기만 ``done`` 에 남는다(분기 이름 · 끝난 순간). URL·응답·키는 싣지 않는다. 잃어버려도 다시 받을 뿐이다(병합은 재관측).
"""

from __future__ import annotations

import re
import time
from collections.abc import Callable, Iterable
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any

from ...fsio import atomic_write_json, read_json
from ..base import ProviderError

SCHEMA = "open_data_sec_quarters.v1"
LISTING_URLS = {
    "sec_fsds": "https://www.sec.gov/data-research/sec-markets-data/financial-statement-data-sets",
    "sec_nport": "https://www.sec.gov/data-research/sec-markets-data/form-n-port-data-sets",
}
_LINKS = {
    "sec_fsds": re.compile(r"/financial-statement-data-sets/(\d{4})q([1-4])\.zip"),
    "sec_nport": re.compile(r"/form-n-port-data-sets/(\d{4})q([1-4])_nport\.zip"),
}
#: 첫 실행이 거슬러 받는 분기 수(최근 게시 분기 제외) · 한 실행에 받는 분기 수(기본 = 첫 실행에 기본 범위 전부).
#: 2026-10-03 실측(2026q2, 데스크 PC): FSDS zip 60 MB · 받기+처리 28 s · 메모리 정점 66 MB(목록 표기 zip 57~122 MB) — 2년
#: 9분기 ≈ 0.8 GB 받기 · 5분 안팎. N-PORT zip 441 MB · 받기 ≈ 35 s + 처리 95~120 s · SQLite 임시 정점 1.28 GB · 메모리 정점
#: 250 MB — 1년 5분기 ≈ 2.2 GB 받기 · 13분 안팎, 디스크 정점 ≈ 1.7 GB(분기마다 zip·SQLite 를 지우고 다음으로).
DEFAULT_BACKFILL = {"sec_fsds": 8, "sec_nport": 4}
DEFAULT_MAX_PER_RUN = {"sec_fsds": 9, "sec_nport": 5}
_QUARTER = re.compile(r"^(\d{4})q([1-4])$")


def parse_quarter(text: str) -> tuple[int, int]:
    found = _QUARTER.match(str(text or "").strip().lower())
    if not found:
        raise ProviderError(f"분기 표기는 2026q2 꼴: {text!r}")
    return int(found.group(1)), int(found.group(2))


def quarter_name(year: int, quarter: int) -> str:
    return f"{year}q{quarter}"


def step_back(name: str, count: int) -> str:
    year, quarter = parse_quarter(name)
    index = year * 4 + (quarter - 1) - count
    return quarter_name(index // 4, index % 4 + 1)


def last_ended_quarter(today: date) -> str:
    """오늘 이전에 끝난 가장 최근 분기(``2026-10-03`` → ``2026q3``)."""
    return step_back(quarter_name(today.year, (today.month - 1) // 3 + 1), 1)


def published_quarters(html: str, source: str) -> list[str]:
    """데이터셋 페이지의 zip 링크 → 게시된 분기(오름차순). 링크가 없으면 ProviderError."""
    pattern = _LINKS[source]
    found = sorted({(int(y), int(q)) for y, q in pattern.findall(html or "")})
    if not found:
        raise ProviderError(
            f"{source}: SEC 데이터셋 페이지에 분기 zip 링크가 없다 — 페이지 모양이 바뀌었는지 확인"
        )
    return [quarter_name(y, q) for y, q in found]


@dataclass
class QuarterPlan:
    todo: list[str] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)


def plan_quarters(
    source: str,
    published: Iterable[str],
    done: Iterable[str],
    *,
    today: date,
    backfill: int,
    max_per_run: int,
) -> QuarterPlan:
    """받을 분기(최근 것부터) + 사유. ``backfill`` = 최근 게시 분기 앞으로 몇 분기까지, ``max_per_run`` = 이번에 몇 개."""
    if backfill < 0 or max_per_run < 1:
        raise ProviderError("--backfill-quarters 는 0 이상, --max-quarters 는 1 이상")
    listed = sorted(set(published), key=parse_quarter)
    latest = listed[-1]
    plan = QuarterPlan()
    ended = last_ended_quarter(today)
    if parse_quarter(ended) > parse_quarter(latest):
        missing = []
        cursor = ended
        while parse_quarter(cursor) > parse_quarter(latest):
            missing.append(cursor)
            cursor = step_back(cursor, 1)
        plan.notes.append(
            f"{source}: {', '.join(missing)} 은 분기가 끝났지만 SEC 목록에 아직 없다(목록 최신 {latest}) — 미게시, "
            "다음 실행"
        )
    floor = parse_quarter(step_back(latest, backfill))
    finished = set(done)
    wanted = [q for q in reversed(listed) if parse_quarter(q) >= floor]
    pending = [q for q in wanted if q not in finished]
    plan.todo = pending[:max_per_run]
    rest = pending[max_per_run:]
    plan.notes.append(
        f"{source}: 대상 {wanted[-1]}~{latest} {len(wanted)}분기 · 받음 {len(wanted) - len(pending)} · "
        f"이번 {', '.join(plan.todo) or '없음'}"
        + (f" · 다음 실행 {len(rest)}분기({rest[0]}~{rest[-1]})" if rest else "")
    )
    return plan


class QuarterLedger:
    """받은 분기 원장 — 원천 하나에 파일 하나. 바꿀 때마다 원자적으로 쓴다."""

    def __init__(
        self, path: Path, *, source: str, now_ns: Callable[[], int] = time.time_ns
    ) -> None:
        self.path = Path(path)
        self.source = source
        self._now_ns = now_ns
        document = read_json(self.path) if self.path.exists() else None
        if self.path.exists() and not isinstance(document, dict):
            raise ProviderError(f"분기 원장을 읽을 수 없다: {self.path}")
        document = document or {}
        if document and (document.get("schema") != SCHEMA or document.get("source") != source):
            raise ProviderError(
                f"분기 원장이 다른 원천의 것이다: {document.get('schema')}/{document.get('source')}"
            )
        self.done: dict[str, dict[str, Any]] = dict(document.get("done") or {})

    @classmethod
    def for_state(
        cls, state_dir: Path, source: str, now_ns: Callable[[], int] = time.time_ns
    ) -> QuarterLedger:
        return cls(
            Path(state_dir) / "open_data" / "sec_quarters" / f"{source}.json",
            source=source,
            now_ns=now_ns,
        )

    def mark_done(self, quarter: str) -> None:
        parse_quarter(quarter)
        at = int(self._now_ns())
        self.done[quarter] = {
            "finished_at_ns": at,
            "finished_at": datetime.fromtimestamp(at / 1e9, UTC).isoformat(timespec="seconds"),
        }
        atomic_write_json(
            self.path,
            {"schema": SCHEMA, "source": self.source, "done": dict(sorted(self.done.items()))},
        )


__all__ = [
    "DEFAULT_BACKFILL",
    "DEFAULT_MAX_PER_RUN",
    "LISTING_URLS",
    "SCHEMA",
    "QuarterLedger",
    "QuarterPlan",
    "last_ended_quarter",
    "parse_quarter",
    "plan_quarters",
    "published_quarters",
    "quarter_name",
    "step_back",
]
