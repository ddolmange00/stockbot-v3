"""팩트체크 입력(CSV) 공통 — 시각 해석과 티커 → 영구 id 판정(대표님 2026-10-10 결정, `docs/research/2026-10-05-owner-decisions.md`).

US 종가 비율 이탈을 종목마다 공시·거래소 공지·보도로 확인한 결과(`docs/research/2026-10-10-us-break-factcheck/`)를 lake 에 넣는
두 job(`jobs.commit_break_verdicts` · `jobs.commit_fact_check_actions`)이 같이 쓴다.

티커 판정 규칙(id 를 지어내지 않는다):

* 먼저 **사건 날짜**(판정한 세션·효력일)의 정오(시장 현지)에 symbol master 로 판정 → ``SESSION``.
* 그 날짜를 master 가 모르면(US master 이력은 2026-10-02 bootstrap 부터 — 과거 날짜는 ``UNKNOWN``) **확인 시각**에 다시 판정
  → ``CHECK``. US 기업행위 원천(`providers.us.ticker_resolution`)의 "사건 날짜, 안 되면 받은 순간" 규칙과 같다.
* 두 시각이 서로 **다른 id** 를 가리키면(티커 재사용) 행을 만들지 않는다 — 어느 쪽인지 고르지 않는다(원천 job 은 받은 순간 쪽을
  고르지만, 팩트체크 판정은 사람이 읽을 증거라 추정으로 붙이지 않는다).
* 둘 다 판정 못 하면(리드 2026-10-11) 그 **티커 이름의 D1 lane 마지막 봉** 시각에 판정 → ``LANE``. 이관 이력은 공급자가 나중
  티커 아래 저장한다(FLZH: 2026-03 봉은 개명 전 UGRO 의 이력, FLZH 창 06-16~08-26 · 확인 시각엔 상폐) — 가격 뷰
  (`adjust-breaks`·러너 basis)가 lane 을 바로 그 규칙(마지막 봉의 티커)으로 id 에 잇기 때문에, 판정도 뷰가 보는 id 에 붙는다.
  lane 은 같은 티커 이름으로 열쇠가 걸려 있어 그 시각의 티커가 판정 티커와 같다(다른 이름이면 그 lane 이 아니다).
* 셋 다 판정 못 하면 행 없음 + 사유.

판단 권한 0.
"""

from __future__ import annotations

import hashlib
from collections.abc import Callable, Iterable
from datetime import UTC, datetime
from pathlib import Path
from zoneinfo import ZoneInfo

from ..providers.symbols import resolve_many
from .corporate_actions import FACT_CHECK_SOURCE_ID

#: 이 입력의 원천 id(`source_id`) — 두 데이터셋 모두(원장 병합이 정정을 지키는 표지와 같은 값).
SOURCE_ID = FACT_CHECK_SOURCE_ID
#: 시장 현지 시간대(사건 날짜 정오 판정용).
MARKET_TZ = {"US": ZoneInfo("America/New_York"), "KR": ZoneInfo("Asia/Seoul")}


def parse_utc_ns(text: str) -> int:
    """``2026-10-10T08:35Z`` · ``2026-10-10T08:35:00+00:00`` → UTC ns. 시간대 없는 값은 거부한다."""
    value = text.strip()
    if value.endswith("Z"):
        value = value[:-1] + "+00:00"
    moment = datetime.fromisoformat(value)
    if moment.tzinfo is None:
        raise ValueError(f"시간대 없는 시각 {text!r} — UTC(Z) 로 적어야 한다")
    return int(moment.astimezone(UTC).timestamp()) * 1_000_000_000 + moment.microsecond * 1_000


def day_noon_ns(market: str, day: str) -> int:
    """사건 날짜(``YYYY-MM-DD``)의 정오(시장 현지) — 그날의 티커 판정 시각."""
    local = datetime.fromisoformat(day).replace(hour=12, tzinfo=MARKET_TZ[market])
    return int(local.timestamp()) * 1_000_000_000


def file_revision(path: Path) -> str:
    """입력 파일의 계보 표기 — ``<파일 이름>@sha256:<앞 16자>``(내용이 바뀌면 바뀐다)."""
    digest = hashlib.sha256(path.read_bytes()).hexdigest()[:16]
    return f"{path.name}@sha256:{digest}"


def resolve_checked(
    symbol_master: str | None,
    market: str,
    items: Iterable[tuple[str, str, int]],
    *,
    provider: str = "kis",
    lane_last: Callable[[set[str]], dict[str, int]] | None = None,
) -> tuple[dict[tuple[str, str], tuple[str, str]], dict[tuple[str, str], str]]:
    """``(티커, 사건 날짜, 확인 시각 ns)`` 들 → (``(티커, 날짜) → (영구 id, SESSION|CHECK|LANE)``, ``(티커, 날짜) → 판정 못 한 사유``).

    모듈 문서의 규칙. 판정은 Rust(`stockcore.symbol_resolve`, `providers.symbols.resolve_many`)가 한다. ``lane_last`` =
    티커들 → 그 이름의 D1 lane 마지막 봉 ``ts_ns``(없는 티커는 빠짐) — 세션·확인 시각 둘 다 실패한 티커에만 부른다.
    """
    wanted = sorted(set(items))
    by_day: dict[str, set[str]] = {}
    by_check: dict[int, set[str]] = {}
    for ticker, day, checked in wanted:
        by_day.setdefault(day, set()).add(ticker)
        by_check.setdefault(checked, set()).add(ticker)
    at_day: dict[tuple[str, str], str] = {}
    for day, tickers in sorted(by_day.items()):
        found, _ = resolve_many(
            symbol_master,
            market,
            {(t, None) for t in tickers},
            provider=provider,
            at_ns=day_noon_ns(market, day),
        )
        for (ticker, _venue), instrument in found.items():
            at_day[(ticker, day)] = instrument
    at_check: dict[tuple[str, int], str] = {}
    unresolved_check: dict[tuple[str, int], str] = {}
    for checked, tickers in sorted(by_check.items()):
        found, missing = resolve_many(
            symbol_master,
            market,
            {(t, None) for t in tickers},
            provider=provider,
            at_ns=checked,
        )
        for (ticker, _venue), instrument in found.items():
            at_check[(ticker, checked)] = instrument
        for entry in missing:
            ticker, _, status = entry.partition(":")
            unresolved_check[(ticker, checked)] = status
    neither = {
        ticker
        for ticker, day, checked in wanted
        if not at_day.get((ticker, day)) and not at_check.get((ticker, checked))
    }
    at_lane: dict[str, str] = {}
    lane_ns: dict[str, int] = {}
    if neither and lane_last is not None and symbol_master:
        lane_ns = {t: ns for t, ns in lane_last(set(neither)).items() if t in neither}
        by_lane: dict[int, set[str]] = {}
        for ticker, last_ns in lane_ns.items():
            by_lane.setdefault(last_ns, set()).add(ticker)
        for last_ns, tickers in sorted(by_lane.items()):
            found, _ = resolve_many(
                symbol_master,
                market,
                {(t, None) for t in tickers},
                provider=provider,
                at_ns=last_ns,
            )
            for (ticker, _venue), instrument in found.items():
                at_lane[ticker] = instrument
    resolved: dict[tuple[str, str], tuple[str, str]] = {}
    refused: dict[tuple[str, str], str] = {}
    for ticker, day, checked in wanted:
        session = at_day.get((ticker, day))
        check = at_check.get((ticker, checked))
        key = (ticker, day)
        if session and check and session != check:
            refused[key] = (
                f"TICKER_REUSED: {day} → {session}, 확인 시각 → {check} — 어느 증권인지 고르지 않는다"
            )
        elif session:
            resolved[key] = (session, "SESSION")
        elif check:
            resolved[key] = (check, "CHECK")
        elif ticker in at_lane:
            resolved[key] = (at_lane[ticker], "LANE")
        else:
            lane_note = (
                "lane 마지막 봉에서도 판정 못 함"
                if ticker in lane_ns
                else "이 이름의 D1 lane 없음"
                if lane_last is not None
                else "lane 판정 안 함"
            )
            refused[key] = (
                f"UNRESOLVED: 사건 날짜·확인 시각 모두 판정 못 함 "
                f"({unresolved_check.get((ticker, checked), 'NO_SYMBOL_MASTER' if not symbol_master else 'UNKNOWN')}) · {lane_note}"
            )
    return resolved, refused


__all__ = [
    "MARKET_TZ",
    "SOURCE_ID",
    "day_noon_ns",
    "file_revision",
    "parse_utc_ns",
    "resolve_checked",
]
