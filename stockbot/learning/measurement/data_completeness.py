"""DAT-0 채움률 측정기 — 요구 입력표(:mod:`stockbot.market_data.data_requirements`) × 실산출물.

`PLAN.md` BP-2 의 완성 기준은 "완결성 리포트 결손 0"이다. 이 모듈은 그 리포트를 만든다:
최근 N 거래일의 **실제 산출물**(후보 파일·거래 원장)을 읽어 요구 입력표의 축마다
``{attempted, filled, fill_rate, last_seen_at, freshness_status}`` 를 세고, 채움률이 100% 가
아닌 축을 **사유와 함께** 전부 드러낸다.

## 정직성 규율 (원칙 D — 0 강등 금지)

결손은 한 가지가 아니라 넷이고, 넷을 같은 0% 로 접으면 고칠 곳을 못 찾는다.

* ``absent_producer`` — 그 사실을 **만드는 코드가 없다**(표가 ``producer=None`` 으로 선언).
  데이터를 더 모아도 채워지지 않는다. 고칠 곳 = 생산자 구현.
* ``absent_imprint`` — 생산자·소비자는 실재하나 **관측 아티팩트에 그 축을 적는 자리가 없다**.
  채움률이 0% 인 게 아니라 **측정 불가**다. 고칠 곳 = 원장/후보 스키마의 각인.
* ``absent_data`` — 잴 자리는 있는데 창 안에서 한 번도 안 찼다(또는 관측 기회 0).
* ``partial_fill`` — 일부만 찼다(종목에 따라 있고 없고).
* ``stale`` — 100% 찼지만 마지막 채움이 창의 **최신 세션이 아니다**.

신선도 임계는 **새로 만들지 않는다**: 각 축의 ``freshness`` 규칙은 표가 소유하고, 여기서는
"**달력상 최신 완료 세션**에 찼는가"만 본다(일 단위 산출물에만 적용 — 월 재교정·진입 동결 축은
``not_applicable``). 기준선을 관측 파일 중 최신으로 잡으면 자기참조가 된다 — 스캔이 2주 멈춰도
"가장 최근 파일 = 최신"이라 전 축이 fresh 로 나온다. 그래서 기준선은 시장 캘린더가 소유한다
(KR ``kr_calendar.kr_is_open_day`` + ``market_session.latest_completed_session`` · US
``UsTradingCalendar``). 캘린더를 못 읽으면 관측 최신으로 폴백하되 **그 사실을 ``errors`` 에 적는다**.

## 무엇을 읽나

* 후보 파일 ``data/observe/candidates/<MARKET>_<PROFILE>_<date>.json`` — 스캔·채점·시나리오·
  진입 축의 관측 자리.
* 거래 원장 ``data/ledger/<mode>/trade_events-<date>.jsonl`` 의 ``MANAGE_DECISION`` — 관리 축.

읽기 전용이다. 이 모듈은 어떤 판정도 바꾸지 않는다(측정 부산물).
"""
from __future__ import annotations

import json
import math
import re
from collections import defaultdict
from collections.abc import Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.market_data.data_requirements import (
    DATA_AXES,
    EV_CANDIDATE_FIELD,
    EV_KEY_LEVEL,
    EV_MANAGE_PAYLOAD,
    EV_MATCH_OUTCOME,
    EV_NONE,
    EV_SCAN_HEADER,
    EV_SCORE_AXIS,
    EV_VOTE_PREFIX,
    FRESH_FROZEN_AT_ENTRY,
    FRESH_MONTHLY,
    STAGES,
    DataAxis,
    axes_for,
    requirements_summary,
)
from stockbot.shared.paths import data_completeness_dir

SCHEMA_VERSION = "data_completeness.v1"

#: 기본 관측 창(거래일). 후보 파일이 그만큼 없으면 있는 만큼만 본다(정직).
DEFAULT_SESSIONS = 5

REASON_ABSENT_PRODUCER = "absent_producer"
REASON_ABSENT_IMPRINT = "absent_imprint"
REASON_ABSENT_DATA = "absent_data"
REASON_PARTIAL_FILL = "partial_fill"
REASON_STALE = "stale"
GAP_REASONS: tuple[str, ...] = (
    REASON_ABSENT_PRODUCER, REASON_ABSENT_IMPRINT, REASON_ABSENT_DATA,
    REASON_PARTIAL_FILL, REASON_STALE,
)

FRESHNESS_FRESH = "fresh"
FRESHNESS_STALE = "stale"
FRESHNESS_UNKNOWN = "unknown"
FRESHNESS_NA = "not_applicable"

STATUS_OK = "ok"
STATUS_GAP = "gap"

_CANDIDATE_FILE_RE = re.compile(
    r"^(?P<market>[A-Z]+)_(?P<profile>[A-Z0-9_]+)_(?P<date>\d{4}-\d{2}-\d{2})\.json$"
)
_TRADE_EVENTS_RE = re.compile(r"^trade_events-(?P<date>\d{4}-\d{2}-\d{2})\.jsonl$")

#: 요구 입력표가 **일 단위 신선도를 요구하지 않는** 규칙들 — stale 판정 대상이 아니다.
_NON_DAILY_FRESHNESS: frozenset[str] = frozenset({FRESH_MONTHLY, FRESH_FROZEN_AT_ENTRY})

#: 달력상 최신 완료 세션을 찾기 위해 오늘부터 거슬러 훑는 **달력일 수**. 판정 임계가 아니라
#: 탐색 범위다(이 창 안에 개장일이 하나도 없으면 날조 대신 None + errors). KR 최장 연휴
#: (설·추석 + 임시공휴일)도 이 창을 넘지 않는다.
_CALENDAR_SCAN_DAYS = 30

#: 관리 판정은 후보 파일처럼 프로파일이 없다 — 세션 키의 프로파일 자리에 이 값을 쓴다.
LEDGER_PROFILE = "LEDGER"

BASELINE_CALENDAR = "market_calendar"
BASELINE_OBSERVED = "observed_latest"


# ── 달력상 최신 완료 세션 (신선도 기준선) ────────────────────────────────────────────────
def calendar_latest_completed_session(market: str, now: datetime) -> str | None:
    """``now`` 시점에 **달력상 마지막으로 끝난** 거래 세션(``YYYY-MM-DD``). 모르면 None.

    KR = 기존 SSOT 두 개 조합(개장일 술어 ``kr_calendar.kr_is_open_day`` + 당일 완료 규칙
    ``market_session.latest_completed_session`` = 15:30 마감 동시호가). US = ``UsTradingCalendar``
    의 개장일 중 **오늘(ET) 직전**까지 — 미장 당일 완료 시각 규칙이 코드에 없어 새로 만들지 않고
    보수적으로 어제까지만 완료로 센다(오판 방향 = stale 을 덜 잡는 쪽, 날조 0).
    """
    if market == "KR":
        from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
        from stockbot.markets.kr.calendar.market_session import KST, latest_completed_session

        today = now.astimezone(KST).date()
        days = [
            d for i in range(_CALENDAR_SCAN_DAYS)
            if kr_is_open_day((d := today - timedelta(days=i)).strftime("%Y%m%d")) is True
        ]
        session = latest_completed_session(now, days)
        return session.isoformat() if session is not None else None
    if market == "US":
        from zoneinfo import ZoneInfo

        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

        today = now.astimezone(ZoneInfo("America/New_York")).date()
        sessions = UsTradingCalendar().trading_days_between(
            today - timedelta(days=_CALENDAR_SCAN_DAYS), today - timedelta(days=1)
        )
        return sessions[-1].isoformat() if sessions else None
    return None


# ── 값 판정 ──────────────────────────────────────────────────────────────────────────────
def _is_filled(value: Any) -> bool:
    """"생산자가 이 사실을 실제로 냈는가".

    숫자는 **유한**해야 하고(NaN/Inf 는 결손), 문자열은 비어있지 않아야 한다. 리스트·딕트는
    **빈 것도 채움**이다 — ``risk_flags=[]`` 는 "위험 플래그를 재어 보니 없다"는 관측 결과이지
    결손이 아니다(원칙 D: 관측된 0 과 미관측을 같게 두지 않는다).
    """
    if value is None:
        return False
    if isinstance(value, bool):
        return True
    if isinstance(value, (int, float)):
        return math.isfinite(float(value))
    if isinstance(value, str):
        return value.strip() != ""
    if isinstance(value, (list, tuple, dict, set)):
        return True
    return True


def _dotted(source: Mapping[str, Any], path: str) -> Any:
    """``a.b.c`` 경로로 중첩 매핑을 읽는다. 중간이 매핑이 아니면 None."""
    cur: Any = source
    for part in path.split("."):
        if not isinstance(cur, Mapping) or part not in cur:
            return None
        cur = cur[part]
    return cur


# ── 집계 단위 ────────────────────────────────────────────────────────────────────────────
@dataclass
class _AxisTally:
    """축 1개의 계수. 세션 키 = ``(거래일, 프로파일)``.

    같은 날 PREMARKET·INTRADAY·CLOSE_REVIEW 가 한 분모에 섞이면 두 사고가 난다: ①같은 종목이
    프로파일 수만큼 중복 계상돼 표본이 부풀고 ②분봉 축(ORB·VWAP)이 분봉 없는 PREMARKET 분모에
    묶여 "채움률 9%"처럼 보인다 — 실제로는 INTRADAY 에서 거의 100% 다. 그래서 프로파일별로
    따로 세고 합산은 파생물로만 낸다.
    """

    attempted: int = 0
    filled: int = 0
    #: (trading_date, profile) -> [attempted, filled]
    per_session: dict[tuple[str, str], list[int]] = field(default_factory=dict)

    def add(self, trading_date: str, profile: str, *, attempted: int, filled: int) -> None:
        self.attempted += attempted
        self.filled += filled
        row = self.per_session.setdefault((trading_date, profile), [0, 0])
        row[0] += attempted
        row[1] += filled

    def last_filled_date(self) -> str | None:
        dates = [d for (d, _p), (_a, f) in self.per_session.items() if f > 0]
        return max(dates) if dates else None

    def per_profile(self) -> dict[str, dict[str, Any]]:
        """프로파일별 분해 — 혼합 fill_rate 가 가리는 사실(분봉 축의 진짜 채움률)을 드러낸다."""
        acc: dict[str, list[int]] = {}
        for (_d, profile), row in self.per_session.items():
            cur = acc.setdefault(profile, [0, 0])
            cur[0] += row[0]
            cur[1] += row[1]
        return {
            profile: {
                "attempted": a,
                "filled": f,
                "fill_rate": round(f / a, 4) if a else None,
            }
            for profile, (a, f) in sorted(acc.items())
        }

    def per_date(self) -> dict[str, dict[str, int]]:
        """거래일별 합산(파생물 — 권위는 :attr:`per_session`)."""
        acc: dict[str, list[int]] = {}
        for (trading_date, _p), row in self.per_session.items():
            cur = acc.setdefault(trading_date, [0, 0])
            cur[0] += row[0]
            cur[1] += row[1]
        return {d: {"attempted": a, "filled": f} for d, (a, f) in sorted(acc.items())}


@dataclass(frozen=True)
class CandidateFile:
    path: Path
    market: str
    profile: str
    trading_date: str
    header: dict[str, Any]
    candidates: list[dict[str, Any]]


def discover_candidate_files(
    candidates_dir: Path, *, market: str, sessions: int, errors: list[str]
) -> list[CandidateFile]:
    """최근 ``sessions`` 거래일의 후보 파일을 읽는다(같은 날 여러 프로파일이면 전부).

    파일명 날짜가 아니라 **헤더 ``trading_date``** 를 권위로 쓴다(파일명은 표기일 뿐).
    """
    try:
        names = sorted(p.name for p in candidates_dir.iterdir() if p.is_file())
    except OSError as exc:
        errors.append(f"후보 디렉터리를 읽지 못함: {candidates_dir} ({type(exc).__name__})")
        return []

    parsed: list[CandidateFile] = []
    for name in names:
        m = _CANDIDATE_FILE_RE.match(name)
        if m is None or m.group("market") != market:
            continue
        path = candidates_dir / name
        try:
            body = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            errors.append(f"{name} 판독 실패: {type(exc).__name__}: {exc}"[:200])
            continue
        if not isinstance(body, dict):
            errors.append(f"{name} 최상위가 객체가 아님")
            continue
        rows = body.get("candidates")
        if not isinstance(rows, list):
            errors.append(f"{name} candidates 배열 부재")
            rows = []
        trading_date = body.get("trading_date")
        if not isinstance(trading_date, str) or not trading_date.strip():
            errors.append(f"{name} trading_date 부재 — 파일명 날짜로 대체")
            trading_date = m.group("date")
        parsed.append(CandidateFile(
            path=path, market=market, profile=m.group("profile"),
            trading_date=trading_date,
            header={k: v for k, v in body.items() if k != "candidates"},
            candidates=[r for r in rows if isinstance(r, dict)],
        ))

    wanted = sorted({f.trading_date for f in parsed})[-sessions:] if parsed else []
    return [f for f in parsed if f.trading_date in set(wanted)]


def load_manage_decisions(
    ledger_partition_dir: Path, *, dates: Sequence[str], errors: list[str]
) -> dict[str, list[dict[str, Any]]]:
    """``trade_events-<date>.jsonl`` 에서 ``MANAGE_DECISION`` payload 를 날짜별로 모은다."""
    out: dict[str, list[dict[str, Any]]] = {d: [] for d in dates}
    if not ledger_partition_dir.is_dir():
        errors.append(f"거래 원장 파티션 부재: {ledger_partition_dir}")
        return out
    wanted = set(dates)
    for path in sorted(ledger_partition_dir.iterdir()):
        m = _TRADE_EVENTS_RE.match(path.name)
        if m is None or m.group("date") not in wanted:
            continue
        date = m.group("date")
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except OSError as exc:
            errors.append(f"{path.name} 판독 실패: {type(exc).__name__}")
            continue
        for line in lines:
            if not line.strip():
                continue
            try:
                row = json.loads(line)
            except ValueError:
                errors.append(f"{path.name} 손상된 JSONL 행 1건")
                continue
            if not (isinstance(row, dict) and row.get("event_type") == "MANAGE_DECISION"):
                continue
            payload = row.get("payload")
            if not isinstance(payload, dict):
                # 빈 dict 로 대체하면 "관측했는데 비었다"가 되어 분모를 늘린다 — 실제로는
                # 계약 위반이라 그 이벤트로는 어떤 축도 잴 수 없다(원칙 D).
                errors.append(f"{path.name} MANAGE_DECISION payload 형식 위반(dict 아님) 1건")
                continue
            out[date].append(payload)
    return out


# ── 축별 계수 ────────────────────────────────────────────────────────────────────────────
def _count_candidate_axis(axis: DataAxis, cf: CandidateFile) -> tuple[int, int]:
    kind = axis.evidence.kind
    keys = axis.evidence.keys

    if kind == EV_SCAN_HEADER:
        return 1, 1 if any(_is_filled(_dotted(cf.header, k)) for k in keys) else 0

    attempted = 0
    filled = 0
    for row in cf.candidates:
        if kind == EV_CANDIDATE_FIELD:
            attempted += 1
            if any(_is_filled(_dotted(row, k)) for k in keys):
                filled += 1
        elif kind == EV_KEY_LEVEL:
            levels = row.get("key_levels")
            attempted += 1
            if isinstance(levels, Mapping) and any(_is_filled(levels.get(k)) for k in keys):
                filled += 1
        elif kind == EV_VOTE_PREFIX:
            votes = row.get("engine_votes")
            attempted += 1
            if isinstance(votes, list) and any(
                isinstance(v, str) and v.startswith(p) for v in votes for p in keys
            ):
                filled += 1
        elif kind == EV_SCORE_AXIS:
            # attempted = 이 후보의 채점 분해가 **그 축을 선언한 경우만**. 분해 자체가 없으면
            # 관측 기회가 0 이고(0% 아님) 사유는 absent_data 로 난다.
            breakdown = row.get("score_breakdown")
            rows = breakdown.get("axes") if isinstance(breakdown, Mapping) else None
            if not isinstance(rows, list):
                continue
            for entry in rows:
                if not isinstance(entry, Mapping) or entry.get("axis") not in keys:
                    continue
                attempted += 1
                if entry.get("state") == "scored":
                    filled += 1
        elif kind == EV_MATCH_OUTCOME:
            match_set = row.get("scenario_match_set")
            outcomes = match_set.get("outcomes") if isinstance(match_set, Mapping) else None
            if not isinstance(outcomes, list):
                continue
            for outcome in outcomes:
                if not isinstance(outcome, Mapping):
                    continue
                attempted += 1
                if any(_is_filled(outcome.get(k)) for k in keys):
                    filled += 1
    return attempted, filled


def _count_manage_axis(axis: DataAxis, payloads: Sequence[Mapping[str, Any]]) -> tuple[int, int]:
    keys = axis.evidence.keys
    attempted = len(payloads)
    filled = sum(
        1 for payload in payloads if any(_is_filled(_dotted(payload, k)) for k in keys)
    )
    return attempted, filled


def _resolve_reason(
    axis: DataAxis, tally: _AxisTally, freshness_status: str
) -> str | None:
    if not axis.has_producer:
        return REASON_ABSENT_PRODUCER
    if axis.evidence.kind == EV_NONE:
        return REASON_ABSENT_IMPRINT
    if tally.attempted == 0 or tally.filled == 0:
        return REASON_ABSENT_DATA
    if tally.filled < tally.attempted:
        return REASON_PARTIAL_FILL
    if freshness_status == FRESHNESS_STALE:
        return REASON_STALE
    return None


def _freshness_status(axis: DataAxis, tally: _AxisTally, baseline_session: str | None) -> str:
    """``baseline_session`` = **달력상 최신 완료 세션**(폴백 시 관측 최신). 그날 못 찼으면 stale."""
    if axis.freshness in _NON_DAILY_FRESHNESS:
        return FRESHNESS_NA
    last = tally.last_filled_date()
    if last is None or baseline_session is None:
        return FRESHNESS_UNKNOWN
    return FRESHNESS_FRESH if last >= baseline_session else FRESHNESS_STALE


def _collect_unregistered_score_axes(
    files: Iterable[CandidateFile], known: frozenset[str]
) -> list[str]:
    """후보 파일에 나타났는데 요구 입력표에 없는 채점 축 = **표 드리프트**(경고).

    표에 없는 축이 판단에 들어가면 그 축은 아무도 채움률을 재지 않는다 — 조용한 결손이 된다.
    """
    seen: set[str] = set()
    for cf in files:
        for row in cf.candidates:
            breakdown = row.get("score_breakdown")
            rows = breakdown.get("axes") if isinstance(breakdown, Mapping) else None
            if not isinstance(rows, list):
                continue
            for entry in rows:
                if isinstance(entry, Mapping) and isinstance(entry.get("axis"), str):
                    seen.add(entry["axis"])
    return sorted(seen - known)


def build_data_completeness(
    *,
    candidates_dir: Path,
    ledger_partition_dir: Path,
    market: str = "KR",
    sessions: int = DEFAULT_SESSIONS,
    now: datetime | None = None,
) -> dict[str, Any]:
    """요구 입력표 × 최근 ``sessions`` 거래일 산출물 → ``data_completeness.v1`` 리포트."""
    if sessions <= 0:
        raise ValueError("sessions must be >= 1")
    errors: list[str] = []
    moment = (now or datetime.now(UTC)).astimezone(UTC)
    files = discover_candidate_files(
        Path(candidates_dir), market=market, sessions=sessions, errors=errors
    )
    dates = sorted({f.trading_date for f in files})
    latest_session = dates[-1] if dates else None
    if not files:
        errors.append(
            f"{market} 후보 파일이 창 안에 없습니다 — 스캔 미가동이면 전 축이 absent_data 로 납니다."
        )

    # 신선도 기준선은 **달력**이 소유한다(관측 파일 중 최신을 쓰면 자기참조 — 스캔이 멈춰도 fresh).
    calendar_session = calendar_latest_completed_session(market, moment)
    if calendar_session is None:
        baseline_session, baseline_basis = latest_session, BASELINE_OBSERVED
        errors.append(
            f"{market} 시장 캘린더를 읽지 못해 신선도 기준선을 관측 최신({latest_session})으로 "
            "폴백했습니다 — 이 리포트의 stale 판정은 신뢰할 수 없습니다."
        )
    else:
        baseline_session, baseline_basis = calendar_session, BASELINE_CALENDAR
        if latest_session is not None and latest_session < calendar_session:
            errors.append(
                f"관측 최신 세션 {latest_session} < 달력 최신 완료 세션 {calendar_session} — "
                "창 전체가 stale 입니다(스캔 미가동/산출 지연)."
            )

    manage_payloads = load_manage_decisions(
        Path(ledger_partition_dir), dates=dates, errors=errors
    )

    axes = axes_for(market=market)
    tallies: dict[str, _AxisTally] = {a.id: _AxisTally() for a in axes}

    for axis in axes:
        tally = tallies[axis.id]
        if axis.evidence.kind == EV_NONE:
            continue
        if axis.evidence.kind == EV_MANAGE_PAYLOAD:
            for trading_date in dates:
                attempted, filled = _count_manage_axis(
                    axis, manage_payloads.get(trading_date, [])
                )
                if attempted:
                    tally.add(trading_date, LEDGER_PROFILE, attempted=attempted, filled=filled)
            continue
        for cf in files:
            attempted, filled = _count_candidate_axis(axis, cf)
            if attempted:
                tally.add(cf.trading_date, cf.profile, attempted=attempted, filled=filled)

    axis_rows: list[dict[str, Any]] = []
    by_reason: dict[str, int] = defaultdict(int)
    by_stage: dict[str, dict[str, int]] = {
        stage: {"total": 0, "ok": 0, "gap": 0} for stage in STAGES
    }
    for axis in axes:
        tally = tallies[axis.id]
        freshness_status = _freshness_status(axis, tally, baseline_session)
        reason = _resolve_reason(axis, tally, freshness_status)
        fill_rate = (tally.filled / tally.attempted) if tally.attempted else None
        status = STATUS_OK if reason is None else STATUS_GAP
        by_stage[axis.stage]["total"] += 1
        by_stage[axis.stage]["ok" if reason is None else "gap"] += 1
        if reason is not None:
            by_reason[reason] += 1
        axis_rows.append({
            "id": axis.id,
            "stage": axis.stage,
            "producer": axis.producer,
            "consumers": list(axis.consumers),
            "source": axis.source,
            "market": axis.market,
            "freshness_rule": axis.freshness,
            "evidence_kind": axis.evidence.kind,
            "evidence_keys": list(axis.evidence.keys),
            # 키가 항상 직렬화되는 자리 = 100% 가 "늘 채워진다"가 아니라 "키가 늘 있다"는 뜻이다.
            "always_present": axis.always_present,
            "attempted": tally.attempted,
            "filled": tally.filled,
            "fill_rate": round(fill_rate, 4) if fill_rate is not None else None,
            "last_seen_at": tally.last_filled_date(),
            "freshness_status": freshness_status,
            "status": status,
            "reason": reason,
            "note": axis.note,
            "per_profile": tally.per_profile(),
            "per_date": tally.per_date(),
        })

    # 드리프트 판정은 **표 전체**와 대조한다(시장 필터 아님) — 다른 시장으로 등록된 축을
    # "미등록"으로 부르면 표가 멀쩡한데 경고가 뜬다(거짓 드리프트).
    known_score_axes = frozenset(
        key
        for axis in DATA_AXES
        if axis.evidence.kind == EV_SCORE_AXIS
        for key in axis.evidence.keys
    )
    unregistered = _collect_unregistered_score_axes(files, known_score_axes)
    if unregistered:
        errors.append(
            "요구 입력표 미등록 채점 축이 후보 파일에 나타남(표 드리프트): " + ", ".join(unregistered)
        )

    gap_ids = [row["id"] for row in axis_rows if row["status"] == STATUS_GAP]
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": moment.isoformat(),
        "market": market,
        "window": {
            "sessions_requested": sessions,
            "sessions_observed": dates,
            "profiles_observed": sorted({f.profile for f in files}),
            "calendar_latest_session": calendar_session,
            "baseline_session": baseline_session,
            "baseline_basis": baseline_basis,
            "candidate_files": [f.path.name for f in files],
            "manage_decisions": {d: len(manage_payloads.get(d, [])) for d in dates},
        },
        "requirements": requirements_summary(),
        "axes": axis_rows,
        "summary": {
            "total_axes": len(axis_rows),
            "ok": len(axis_rows) - len(gap_ids),
            "gaps": len(gap_ids),
            "by_reason": dict(sorted(by_reason.items())),
            "by_stage": by_stage,
            # 사람이 지금 손댈 수 있는 결손(생산자 구현·각인 신설은 별 작업이라 뺀다).
            "actionable": sum(
                by_reason.get(r, 0)
                for r in (REASON_ABSENT_DATA, REASON_PARTIAL_FILL, REASON_STALE)
            ),
            "gap_axis_ids": gap_ids,
        },
        "drift": {"unregistered_score_axes": unregistered},
        "errors": errors,
    }


def format_completeness_summary(report: Mapping[str, Any]) -> str:
    """표준출력 요약 — 결손 축을 사유별로 묶어 그대로 보여준다(숨김 0)."""
    summary = report.get("summary", {})
    window = report.get("window", {})
    lines = [
        f"data_completeness {report.get('market')} — "
        f"축 {summary.get('total_axes')}개 · 결손 {summary.get('gaps')}개 "
        f"(창 {window.get('sessions_observed')})",
    ]
    by_reason = summary.get("by_reason", {})
    for reason in GAP_REASONS:
        if reason not in by_reason:
            continue
        ids = [
            row["id"] for row in report.get("axes", []) if row.get("reason") == reason
        ]
        lines.append(f"  [{reason}] {by_reason[reason]}축: {', '.join(ids)}")
    for err in report.get("errors", []):
        lines.append(f"  ! {err}")
    return "\n".join(lines)


__all__ = [
    "DEFAULT_SESSIONS",
    "FRESHNESS_FRESH",
    "FRESHNESS_NA",
    "FRESHNESS_STALE",
    "FRESHNESS_UNKNOWN",
    "GAP_REASONS",
    "REASON_ABSENT_DATA",
    "REASON_ABSENT_IMPRINT",
    "REASON_ABSENT_PRODUCER",
    "REASON_PARTIAL_FILL",
    "REASON_STALE",
    "SCHEMA_VERSION",
    "STATUS_GAP",
    "STATUS_OK",
    "CandidateFile",
    "build_data_completeness",
    "data_completeness_dir",
    "discover_candidate_files",
    "format_completeness_summary",
    "load_manage_decisions",
]
