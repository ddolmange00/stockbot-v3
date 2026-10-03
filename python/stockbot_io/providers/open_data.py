"""DAT-24 오픈·무료 원천 수집기 공통 — 수집 결과 모양 · 종목 판정 대기 · 시각 라벨 · 수치 표기.

원천 모듈(`providers/us/*`, `providers/kr/*` 의 DAT-24 후반 원천)은 네트워크 → **원문 그대로의 행 재료**까지만 하고,
symbol master 판정과 lake 커밋은 job(`jobs/ingest_open_data.py`)이 한다. 판정이 필요한 행은 :class:`Pending` 으로
돌려준다 — ``make(ids)`` 가 판정된 영구 id(또는 None)를 받아 행을 만든다. 판정 순간 = 수집 시작(원천이 지금의 티커로
답한다 — `ingest_symbol_features` 와 같은 규칙). 판정이 꼭 필요한 행(``required``)은 판정 못 하면 행 없음 + 사유.

시각 규칙(행마다 원천 모듈 문서가 무엇을 쓰는지 밝힌다):

* ``ts_ns`` = 값이 가리키는 순간. 날짜만 아는 값은 그 날짜의 **라벨 시각**(아래 함수)이지 그 순간에 알려졌다는 뜻이 아니다.
* ``available_at_ns`` = 우리가 그 값을 알 수 있었던 가장 이른 순간의 **보수적 추정** — 원천 공개 시각(서버 ``Last-Modified``
  · 덤프 커밋 시각 · 원 공시 시각) 중 확인된 것, 확인 못 하면 수신 순간. 수신 순간을 넘지 않는다.
* 0 은 값이고 빈 칸은 값이 아니다 — 빈 칸 = MISSING 행이거나 행 없음 + 사유.
"""

from __future__ import annotations

import re
from collections.abc import Callable, Iterator, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, time, timedelta, timezone
from decimal import Decimal, InvalidOperation
from typing import Any
from zoneinfo import ZoneInfo

from ..normalize.bars import NormalizeError, session_open_ns
from .base import ProviderError

NY = ZoneInfo("America/New_York")
KST = timezone(timedelta(hours=9))
NS = 1_000_000_000
#: feature id 한 칸(`[a-z0-9_]`)으로 줄이는 규칙 — 원천 표기(대문자·점·하이픈)를 소문자·밑줄로.
_TOKEN = re.compile(r"[^a-z0-9]+")


def token(text: str) -> str:
    """``"CNMS"`` → ``"cnms"`` · ``"en.wikipedia"`` → ``"en_wikipedia"``. 빈 결과 = ValueError(이름을 지어내지 않는다)."""
    out = _TOKEN.sub("_", str(text).lower()).strip("_")
    if not out:
        raise ValueError(f"{text!r} 에서 feature 이름 칸을 만들 수 없다")
    return out


def ns_of(moment: datetime) -> int:
    if moment.tzinfo is None:
        raise ValueError("시각대 없는 시각")
    return int(moment.timestamp()) * NS + moment.microsecond * 1_000


def iso_instant_ns(text: str) -> int | None:
    """ISO-8601(``Z``·오프셋 포함) → UTC ns. 시각대 없는 문자열·해석 불가 = None(시각대를 지어내지 않는다)."""
    if not text:
        return None
    raw = str(text).strip().replace("Z", "+00:00")
    try:
        moment = datetime.fromisoformat(raw)
    except ValueError:
        return None
    if moment.tzinfo is None:
        return None
    return ns_of(moment)


_MONTHS = {
    name: number
    for number, name in enumerate(
        ("JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC"), 1
    )
}
_DAY_MON_YEAR = re.compile(r"^(\d{1,2})-([A-Za-z]{3})-(\d{4})$")


def day_of(text: Any) -> date | None:
    """``YYYY-MM-DD``·``YYYYMMDD``·``M/D/YYYY``·``YYYY-MM-DDT…``·``DD-MON-YYYY``(SEC N-PORT 데이터셋 표기 ``24-APR-2026``,
    2026q2 zip 실측 — 영문 월 약어를 locale 없이 읽는다) → 날짜. 그 밖 = None."""
    raw = str(text or "").strip()
    if not raw:
        return None
    for fmt, size in (("%Y-%m-%d", 10), ("%Y%m%d", 8)):
        try:
            return datetime.strptime(raw[:size], fmt).date()
        except ValueError:
            pass
    found = _DAY_MON_YEAR.match(raw)
    if found:
        month = _MONTHS.get(found.group(2).upper())
        try:
            return date(int(found.group(3)), month, int(found.group(1))) if month else None
        except ValueError:
            return None
    try:
        return datetime.strptime(raw, "%m/%d/%Y").date()
    except ValueError:
        return None


def us_open_ns(day: date) -> int:
    """그 날짜 US 정규장 개장(실제 거래일만 — 아니면 NormalizeError). 일별 원천 값의 라벨(봉과 같은 규칙)."""
    return session_open_ns("US", day.isoformat())


def kr_open_ns(day: date) -> int:
    return session_open_ns("KR", day.isoformat())


def us_close_label_ns(day: date) -> int:
    """그 날짜 16:00 America/New_York — 거래일 여부와 무관한 **기준 시각 라벨**(월말·결제일 포지션·분기말 보유)."""
    return ns_of(datetime.combine(day, time(16, 0), NY))


def kr_close_label_ns(day: date) -> int:
    """그 날짜 15:30 KST — KR 일별 잔고(신용·대차·예탁금)의 기준 시각 라벨."""
    return ns_of(datetime.combine(day, time(15, 30), KST))


def utc_day_ns(day: date) -> int:
    """UTC 하루 집계(위키 조회수 등)의 구간 시작."""
    return ns_of(datetime.combine(day, time(0, 0), UTC))


def decimal_text(value: Any) -> Decimal | None:
    """원문 수(문자열·JSON 수) → 유한 Decimal. 빈 칸·글자·비유한 = None."""
    if value is None or isinstance(value, bool):
        return None
    text = str(value).replace(",", "").strip()
    if not text or text in {"-", "NA", "N/A", "null", "None"}:
        return None
    try:
        number = Decimal(text)
    except InvalidOperation:
        return None
    return number if number.is_finite() else None


@dataclass(frozen=True)
class Pending:
    """판정을 기다리는 행 묶음. ``keys`` = (심볼, venue) 들(None = 판정할 노드 없음), ``make(ids)`` → 행 목록."""

    dataset: str
    keys: tuple[tuple[str, str | None] | None, ...]
    make: Callable[[tuple[str | None, ...]], list[dict[str, Any]]]
    required: tuple[bool, ...]
    label: str


@dataclass
class Collected:
    """원천 하나의 실행 결과(판정 전). ``rows`` = 판정이 필요 없는 행(데이터셋 → 행)."""

    source: str
    market: str
    rows: dict[str, list[dict[str, Any]]] = field(default_factory=dict)
    pending: list[Pending] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    revisions: list[str] = field(default_factory=list)
    calls: int = 0
    #: 대량 원천(관계 간선 연 단위 수십만 행) — ``(데이터셋, 행)`` 청크를 하나씩 내는 생성기. job 이 청크마다 커밋하고
    #: 다음 청크를 부른다(전 구간을 한꺼번에 메모리에 들지 않는다). 판정은 원천이 미리 끝낸 행이다.
    chunks: Iterator[tuple[str, list[dict[str, Any]]]] | None = None
    #: 불렀는데 하나도 받지 못한 실패(사유). 행이 0 이면 job 이 종료코드 2 로 끝낸다 — 사유 줄은 manifest 에 남은 뒤.
    failure: str | None = None
    #: 원천이 스스로 판정하다 못 한 노드(``<심볼>:<상태>``) — job 이 판정 대기 미판정과 합쳐 manifest 에 싣는다.
    unresolved: list[str] = field(default_factory=list)

    def add(self, dataset: str, rows: Sequence[dict[str, Any]]) -> None:
        if rows:
            self.rows.setdefault(dataset, []).extend(rows)

    def note(self, line: str) -> None:
        self.skipped.append(line)


def require(condition: bool, message: str) -> None:
    if not condition:
        raise ProviderError(message)


def label_or_skip(
    collected: Collected, what: str, day: date, label: Callable[[date], int]
) -> int | None:
    """라벨 시각 — 거래일이 아니면 None + 사유(그 날짜 행을 만들지 않는다)."""
    try:
        return label(day)
    except NormalizeError as exc:
        collected.note(f"{what} {day}: 거래일이 아니다 — 행 없음 ({exc})")
        return None


__all__ = [
    "KST",
    "NS",
    "NY",
    "Collected",
    "Pending",
    "day_of",
    "decimal_text",
    "iso_instant_ns",
    "kr_close_label_ns",
    "kr_open_ns",
    "label_or_skip",
    "ns_of",
    "require",
    "token",
    "us_close_label_ns",
    "us_open_ns",
    "utc_day_ns",
]
