"""DAT-0 채움률 측정기 — 요구 입력표(:mod:`stockbot.market_data.data_requirements`) × 가동 생산자의 실산출물.

`PLAN.md` BP-2 의 완성 기준은 "완결성 리포트 결손 0"이다. 이 모듈은 그 리포트(``data_completeness.v1``)를
만든다: 시장 달력의 최근 N 완료 세션마다 각 축의 생산자가 lake·런타임에 사실을 남겼는지 세고
``{attempted, filled, fill_rate, last_seen_at, freshness_status}`` 와 결손 사유를 낸다.

2026-10-04 전에는 구 스캔의 후보 파일과 구 거래 원장을 쟀다 — 그 생산자는 퇴역했다(표 머리말 참조). 지금은
예약 작업과 Rust 러너가 실제로 쓰는 자리만 읽는다:

* lake ``bars`` — ``D1`` 월 파티션 계보의 ``coverage:`` 표지(manifest 만 읽는다) · 세션별 종목 수
  (``stockcore.bars_daily_panel`` 의 행 없는 판독) · ``M1`` 일 파티션의 커밋 여부;
* lake ``features`` — ``MKT:<M>`` 월 파티션 행과 ``scope=INSTRUMENT/set=<set>`` 파티션 행(``ts_ns`` 의 UTC 날짜 =
  수집기 규약의 세션 날짜);
* lake ``events`` — ``market=<M>/source=<src>/period=<해>`` 현재 세대의 커밋 시각;
* Rust 러너 ``runtime.sqlite``(``mode=ro``) ``candidate_record`` — 배포 인자를 줄 때만.

## 정직성 규율 (원칙 D — 0 강등 금지)

* ``absent_data`` — 잴 자리는 있는데 창 안에서 한 번도 안 찼다.
* ``partial_fill`` — 창의 일부 세션만 찼다.
* ``stale`` — 창은 찼는데 창의 마지막 세션이 비었다(``FRESH_SESSION`` 축만).
* ``absent_imprint`` — 잴 자리를 읽지 못했다(lake 판독 실패 · 러너 배포 인자 없음). 채움률 0% 가 아니라
  **측정 불가**이고, 사유는 ``errors`` 에 남는다.
* ``absent_producer`` — 표가 가동 생산자만 담으므로 나오지 않는다(리포트 계약상 어휘만 남는다).

기준선(최신 완료 세션)은 시장 달력이 소유한다 — 관측 최신을 기준으로 잡으면 수집이 멈춰도 자기참조로
fresh 가 된다. 축의 ``lag_sessions`` 만큼 그 축의 창을 앞당긴다(다음 날 아침에 수집되는 축).

읽기 전용이다. 이 모듈은 어떤 판정도 바꾸지 않는다(측정 부산물).
"""
from __future__ import annotations

import math
import sqlite3
from collections import defaultdict
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any, Protocol
from zoneinfo import ZoneInfo

from stockbot.market_data.data_requirements import (
    EV_BARS_COVERAGE,
    EV_BARS_CROSS_SECTION,
    EV_BARS_DAY_PARTITION,
    EV_EVENTS_COMMIT,
    EV_INSTRUMENT_FEATURE_SET,
    EV_MARKET_FEATURE,
    EV_RUNNER_CANDIDATES,
    FRESH_PERIODIC,
    STAGES,
    DataAxis,
    axes_for,
    requirements_summary,
)
from stockbot.shared.paths import data_completeness_dir

SCHEMA_VERSION = "data_completeness.v1"

#: 기본 관측 창(거래일).
DEFAULT_SESSIONS = 5
#: 시장 단면 판정 — 그 세션 종목 수 ≥ 기준(지난 :data:`CROSS_SECTION_REFERENCE_DAYS` 일 중 가장 많은 세션) × 이 값
#: (옛 미장 원장의 ``MIN_ROW_COVERAGE`` 와 같은 선). 기준을 창 안에서만 잡으면 아틀라스가 몇 주 멈춘 창은 러너
#: 135 종목만 있는 날끼리 비교돼 "단면"이 된다.
CROSS_SECTION_SHARE = 0.5
CROSS_SECTION_REFERENCE_DAYS = 365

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

#: 달력상 최신 완료 세션을 찾기 위해 오늘부터 거슬러 훑는 달력일 수(탐색 범위 — 판정 임계가 아님).
_CALENDAR_SCAN_DAYS = 30

BASELINE_CALENDAR = "market_calendar"
_NS = 1_000_000_000
#: ``stockcore.bars_partition`` 이 주는 domain 경로의 머리(``stockbot_io.jobs.ingest_bars.bars_partition`` 과 같은 절삭).
_BARS_DOMAIN_PREFIX = "lake/canonical/bars/"
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}


# ── 달력 ────────────────────────────────────────────────────────────────────────────────
def calendar_sessions(market: str, now: datetime, count: int) -> list[str]:
    """``now`` 에 끝난 최근 ``count`` 거래 세션(``YYYY-MM-DD``, 오름차순). 모르면 빈 목록.

    KR = 개장일 술어 ``kr_calendar.kr_is_open_day`` + 당일 완료 규칙 ``market_session.latest_completed_session``.
    US = ``UsTradingCalendar`` 의 개장일 중 오늘(ET) **직전**까지(미장 당일 완료 시각 규칙을 새로 만들지 않는다 —
    보수적으로 어제까지만 완료).
    """
    span = max(_CALENDAR_SCAN_DAYS, count * 2 + 14)
    if market == "KR":
        from stockbot.markets.kr.calendar.kr_calendar import kr_is_open_day
        from stockbot.markets.kr.calendar.market_session import KST, latest_completed_session

        today = now.astimezone(KST).date()
        days = [
            d for i in range(span)
            if kr_is_open_day((d := today - timedelta(days=i)).strftime("%Y%m%d")) is True
        ]
        latest = latest_completed_session(now, days)
        if latest is None:
            return []
        done = sorted(d for d in days if d <= latest)
        return [d.isoformat() for d in done[-count:]]
    if market == "US":
        from stockbot.markets.us.calendar.us_calendar import UsTradingCalendar

        today = now.astimezone(_TZ["US"]).date()
        days = UsTradingCalendar().trading_days_between(today - timedelta(days=span), today - timedelta(days=1))
        return [d.isoformat() for d in days[-count:]]
    return []


def calendar_latest_completed_session(market: str, now: datetime) -> str | None:
    """``now`` 시점에 달력상 마지막으로 끝난 거래 세션(``YYYY-MM-DD``). 모르면 None."""
    sessions = calendar_sessions(market, now, 1)
    return sessions[-1] if sessions else None


# ── lake·런타임 판독 seam ─────────────────────────────────────────────────────────────────
class LakeProbe(Protocol):
    """측정기가 읽는 자리. 실구현 = :class:`StockcoreProbe`, 테스트 = 사전 고정 값."""

    def coverage(self, market: str, day: str) -> set[tuple[str, str]]: ...

    def session_rows(self, market: str, start: str, end: str) -> dict[str, int]: ...

    def day_partition(self, market: str, timeframe: str, day: str) -> bool: ...

    def market_feature_days(self, market: str, start: str, end: str) -> dict[str, set[str]]: ...

    def instrument_set_days(self, market: str, set_name: str, start: str, end: str) -> set[str]: ...

    def events_committed_ns(self, market: str, source: str, years: Sequence[int]) -> int | None: ...

    def runner_candidate_days(self, market: str, start: str, end: str) -> set[str] | None: ...


def _utc_day(ts_ns: int) -> str:
    return datetime.fromtimestamp(ts_ns / _NS, UTC).date().isoformat()


def _months(start: str, end: str) -> list[datetime]:
    first = date.fromisoformat(start).replace(day=1)
    last = date.fromisoformat(end)
    out: list[datetime] = []
    while first <= last:
        out.append(datetime(first.year, first.month, 1, tzinfo=UTC))
        first = (first.replace(day=28) + timedelta(days=4)).replace(day=1)
    return out


@dataclass
class StockcoreProbe:
    """lake(``stockcore``, 읽기 전용) + 러너 ``runtime.sqlite``(``mode=ro``) 판독."""

    lake_root: Path
    features_root: Path
    deployments: Sequence[tuple[Path, Sequence[Path]]] = ()
    _coverage: dict[tuple[str, str], set[tuple[str, str]]] = field(default_factory=dict)
    _feature_months: dict[tuple[str, str], dict[str, set[str]]] = field(default_factory=dict)

    @staticmethod
    def _bars_partition(market: str, timeframe: str, day: str) -> str:
        import stockcore

        domain = stockcore.bars_partition(market, timeframe, day)
        if not domain.startswith(_BARS_DOMAIN_PREFIX):
            raise RuntimeError(f"bars 파티션 경로가 {_BARS_DOMAIN_PREFIX} 로 시작하지 않는다: {domain}")
        return domain[len(_BARS_DOMAIN_PREFIX) :]

    def coverage(self, market: str, day: str) -> set[tuple[str, str]]:
        import stockcore

        partition = self._bars_partition(market, "D1", day)
        if (partition, day) not in self._coverage:
            lineage = stockcore.lake_generation_lineage(str(self.lake_root), "bars", partition)
            by_day: dict[str, set[tuple[str, str]]] = defaultdict(set)
            if lineage is not None:
                coverage, _statuses = stockcore.bars_coverage_of(list(lineage["source_revisions"]))
                for timeframe, day_iso, sources in coverage:
                    if timeframe == "D1":
                        by_day[day_iso].update((src, scope) for src, scope in sources)
            for key, value in by_day.items():
                self._coverage[(partition, key)] = value
            self._coverage.setdefault((partition, day), set())
        return self._coverage[(partition, day)]

    def session_rows(self, market: str, start: str, end: str) -> dict[str, int]:
        import stockcore

        panel = stockcore.bars_daily_panel(str(self.lake_root), market, start, end, symbols=[])
        return {f"{k[:4]}-{k[4:6]}-{k[6:]}": int(v) for k, v in panel["session_rows"].items()}

    def day_partition(self, market: str, timeframe: str, day: str) -> bool:
        import stockcore

        partition = self._bars_partition(market, timeframe, day)
        return stockcore.lake_current_generation(str(self.lake_root), "bars", partition) is not None

    def _feature_rows(self, partition: str) -> list[dict[str, Any]]:
        import stockcore

        current = stockcore.lake_current_generation(str(self.features_root), "features", partition)
        if current is None:
            return []
        read = stockcore.lake_read_features(str(self.features_root), partition)
        if read["quarantined"] or read["generation"] != current:
            raise RuntimeError(f"{partition}: 격리된 파일이 있거나 읽는 사이 generation 이 바뀌었다")
        return read["rows"]

    def market_feature_days(self, market: str, start: str, end: str) -> dict[str, set[str]]:
        import stockcore

        out: dict[str, set[str]] = defaultdict(set)
        for month in _months(start, end):
            partition = stockcore.market_features_partition(market, int(month.timestamp()) * _NS)
            for row in self._feature_rows(partition):
                day = _utc_day(int(row["ts_ns"]))
                if start <= day <= end and row.get("quality") != "MISSING":
                    out[str(row["feature_id"])].add(day)
        return out

    def instrument_set_days(self, market: str, set_name: str, start: str, end: str) -> set[str]:
        import stockcore

        out: set[str] = set()
        for month in _months(start, end):
            partition = stockcore.instrument_features_partition(market, set_name, int(month.timestamp()) * _NS)
            for row in self._feature_rows(partition):
                day = _utc_day(int(row["ts_ns"]))
                if start <= day <= end:
                    out.add(day)
        return out

    def events_committed_ns(self, market: str, source: str, years: Sequence[int]) -> int | None:
        import stockcore

        latest: int | None = None
        for year in years:
            partition = f"market={market}/source={source}/period={year}"
            lineage = stockcore.lake_generation_lineage(str(self.lake_root), "events", partition)
            if lineage is not None:
                at = int(lineage["committed_at_ns"])
                latest = at if latest is None else max(latest, at)
        return latest

    def runner_candidate_days(self, market: str, start: str, end: str) -> set[str] | None:
        if not self.deployments:
            return None
        from stockbot.analysis.session_brief_inputs import (
            SUPPORTED_RUNTIME_SCHEMA_VERSIONS,
            _instrument_markets,
        )

        tz = _TZ[market]
        out: set[str] = set()
        for state_dir, configs in self.deployments:
            instruments, _notes = _instrument_markets(configs)
            ours = {iid for iid, (m, _sym) in instruments.items() if m == market}
            db = Path(state_dir) / "runtime.sqlite"
            if not ours or not db.exists():
                continue
            conn = sqlite3.connect(f"file:{db.as_posix()}?mode=ro", uri=True, timeout=0.25)
            try:
                conn.execute("PRAGMA query_only = 1")
                version = conn.execute("PRAGMA user_version").fetchone()[0]
                if version not in SUPPORTED_RUNTIME_SCHEMA_VERSIONS:
                    raise RuntimeError(f"러너 기록 판본 {version} — 지원 {SUPPORTED_RUNTIME_SCHEMA_VERSIONS}")
                for instrument_id, created in conn.execute(
                    "SELECT instrument_id, created_at_ns FROM candidate_record"
                ):
                    if instrument_id not in ours:
                        continue
                    day = datetime.fromtimestamp(int(created) / _NS, tz).date().isoformat()
                    if start <= day <= end:
                        out.add(day)
            finally:
                conn.close()
        return out


# ── 축별 계수 ────────────────────────────────────────────────────────────────────────────
@dataclass
class _Tally:
    attempted: int = 0
    filled: int = 0
    per_date: dict[str, dict[str, int]] = field(default_factory=dict)
    last: str | None = None
    unreadable: str | None = None

    def add(self, day: str, filled: bool) -> None:
        self.attempted += 1
        self.filled += int(filled)
        self.per_date[day] = {"attempted": 1, "filled": int(filled)}
        if filled and (self.last is None or day > self.last):
            self.last = day


def _axis_window(axis: DataAxis, sessions: Sequence[str], count: int) -> list[str]:
    """그 축이 재는 세션 — 창 끝에서 ``lag_sessions`` 만큼 앞당긴 ``count`` 세션."""
    end = len(sessions) - axis.lag_sessions
    return list(sessions[max(0, end - count) : end])


def _measure(axis: DataAxis, window: Sequence[str], probe: LakeProbe, now: datetime, market: str) -> _Tally:
    tally = _Tally()
    if not window:
        tally.unreadable = "창에 세션이 없다(달력)"
        return tally
    kind, keys = axis.evidence.kind, axis.evidence.keys
    start, end = window[0], window[-1]
    if axis.freshness == FRESH_PERIODIC:
        if kind == EV_EVENTS_COMMIT:
            years = sorted({int(start[:4]), int(end[:4]), now.astimezone(UTC).year})
            at = probe.events_committed_ns(market, keys[0], years)
            begin_ns = int(datetime.combine(date.fromisoformat(start), datetime.min.time(), _TZ[market]).timestamp()) * _NS
            filled = at is not None and at >= begin_ns
            day = datetime.fromtimestamp(at / _NS, _TZ[market]).date().isoformat() if at else None
        elif kind == EV_MARKET_FEATURE:
            seen = probe.market_feature_days(market, start, end)
            days = sorted(d for fid, ds in seen.items() if fid.startswith(keys) for d in ds)
            filled, day = bool(days), (days[-1] if days else None)
        else:
            raise ValueError(f"{axis.id}: periodic 축이 모르는 증거 {kind}")
        tally.attempted, tally.filled = 1, int(filled)
        tally.per_date[end] = {"attempted": 1, "filled": int(filled)}
        tally.last = day if filled else None
        return tally
    if kind == EV_BARS_COVERAGE:
        source, scope = keys
        for day in window:
            tally.add(day, any(s == source and sc.startswith(scope) for s, sc in probe.coverage(market, day)))
    elif kind == EV_BARS_CROSS_SECTION:
        reference_start = (date.fromisoformat(end) - timedelta(days=CROSS_SECTION_REFERENCE_DAYS)).isoformat()
        rows = probe.session_rows(market, min(start, reference_start), end)
        floor = math.ceil(CROSS_SECTION_SHARE * max(rows.values(), default=0)) or 1
        for day in window:
            tally.add(day, rows.get(day, 0) >= floor)
    elif kind == EV_BARS_DAY_PARTITION:
        for day in window:
            tally.add(day, probe.day_partition(market, keys[0], day))
    elif kind == EV_MARKET_FEATURE:
        seen = probe.market_feature_days(market, start, end)
        for day in window:
            tally.add(day, any(fid.startswith(keys) and day in ds for fid, ds in seen.items()))
    elif kind == EV_INSTRUMENT_FEATURE_SET:
        # every named set must hold the session (a job that writes several sets is filled only when all are)
        days = set.intersection(*(probe.instrument_set_days(market, name, start, end) for name in keys))
        for day in window:
            tally.add(day, day in days)
    elif kind == EV_RUNNER_CANDIDATES:
        days = probe.runner_candidate_days(market, start, end)
        if days is None:
            tally.unreadable = "러너 배포 인자(--runtime-state · --shadow-config)가 없어 runtime.sqlite 를 읽지 않음"
            return tally
        for day in window:
            tally.add(day, day in days)
    else:
        raise ValueError(f"{axis.id}: 모르는 증거 {kind}")
    return tally


def _resolve(axis: DataAxis, tally: _Tally, window: Sequence[str]) -> tuple[str | None, str]:
    """(결손 사유 | None, 신선도)."""
    if tally.unreadable is not None:
        return REASON_ABSENT_IMPRINT, FRESHNESS_UNKNOWN
    if axis.freshness == FRESH_PERIODIC:
        return (None if tally.filled else REASON_ABSENT_DATA), FRESHNESS_NA
    if tally.filled == 0:
        return REASON_ABSENT_DATA, FRESHNESS_STALE
    fresh = tally.last == window[-1]
    if tally.filled < tally.attempted:
        return REASON_PARTIAL_FILL, (FRESHNESS_FRESH if fresh else FRESHNESS_STALE)
    return None, FRESHNESS_FRESH


def build_data_completeness(
    *,
    market: str = "KR",
    sessions: int = DEFAULT_SESSIONS,
    probe: LakeProbe,
    now: datetime | None = None,
) -> dict[str, Any]:
    """요구 입력표 × 최근 ``sessions`` 거래일의 lake·런타임 → ``data_completeness.v1`` 리포트."""
    if sessions <= 0:
        raise ValueError("sessions must be >= 1")
    moment = (now or datetime.now(UTC)).astimezone(UTC)
    errors: list[str] = []
    calendar = calendar_sessions(market, moment, sessions + 1)
    baseline = calendar[-1] if calendar else None
    if baseline is None:
        errors.append(f"{market} 시장 달력을 읽지 못했다 — 창을 정할 수 없다")

    axis_rows: list[dict[str, Any]] = []
    by_reason: dict[str, int] = defaultdict(int)
    by_stage: dict[str, dict[str, int]] = {stage: {"total": 0, "ok": 0, "gap": 0} for stage in STAGES}
    observed: set[str] = set()
    for axis in axes_for(market=market):
        window = _axis_window(axis, calendar, sessions)
        try:
            tally = _measure(axis, window, probe, moment, market)
        except Exception as exc:  # 한 축의 판독 실패가 리포트 전체를 지우지 않는다 — 측정 불가로 남긴다
            tally = _Tally(unreadable=f"{type(exc).__name__}: {exc}"[:300])
        if tally.unreadable is not None:
            errors.append(f"{axis.id}: {tally.unreadable}")
        observed.update(tally.per_date)
        reason, freshness = _resolve(axis, tally, window)
        status = STATUS_OK if reason is None else STATUS_GAP
        by_stage[axis.stage]["total"] += 1
        by_stage[axis.stage]["ok" if reason is None else "gap"] += 1
        if reason is not None:
            by_reason[reason] += 1
        fill_rate = (tally.filled / tally.attempted) if tally.attempted else None
        axis_rows.append({
            "id": axis.id,
            "stage": axis.stage,
            "producer": axis.producer,
            "task": axis.task,
            "consumers": list(axis.consumers),
            "source": axis.source,
            "market": axis.market,
            "freshness_rule": axis.freshness,
            "lag_sessions": axis.lag_sessions,
            "evidence_kind": axis.evidence.kind,
            "evidence_keys": list(axis.evidence.keys),
            "always_present": False,
            "window": list(window),
            "attempted": tally.attempted,
            "filled": tally.filled,
            "fill_rate": round(fill_rate, 4) if fill_rate is not None else None,
            "last_seen_at": tally.last,
            "freshness_status": freshness,
            "status": status,
            "reason": reason,
            "note": tally.unreadable or axis.note,
            "per_profile": {},
            "per_date": dict(sorted(tally.per_date.items())),
        })

    gap_ids = [row["id"] for row in axis_rows if row["status"] == STATUS_GAP]
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_at_utc": moment.isoformat(),
        "market": market,
        "window": {
            "sessions_requested": sessions,
            "sessions_observed": sorted(observed),
            "profiles_observed": [],
            "calendar_latest_session": baseline,
            "baseline_session": baseline,
            "baseline_basis": BASELINE_CALENDAR,
            "candidate_files": [],
        },
        "requirements": requirements_summary(),
        "axes": axis_rows,
        "summary": {
            "total_axes": len(axis_rows),
            "ok": len(axis_rows) - len(gap_ids),
            "gaps": len(gap_ids),
            "by_reason": dict(sorted(by_reason.items())),
            "by_stage": by_stage,
            "actionable": sum(
                by_reason.get(r, 0) for r in (REASON_ABSENT_DATA, REASON_PARTIAL_FILL, REASON_STALE)
            ),
            "gap_axis_ids": gap_ids,
        },
        "drift": {},
        "errors": errors,
    }


def format_completeness_summary(report: Mapping[str, Any]) -> str:
    """표준출력 요약 — 결손 축을 사유별로 묶어 그대로 보여준다(숨김 0)."""
    summary = report.get("summary", {})
    window = report.get("window", {})
    lines = [
        f"data_completeness {report.get('market')} — "
        f"축 {summary.get('total_axes')}개 · 결손 {summary.get('gaps')}개 "
        f"(기준 세션 {window.get('baseline_session')})",
    ]
    by_reason = summary.get("by_reason", {})
    for reason in GAP_REASONS:
        if reason not in by_reason:
            continue
        ids = [row["id"] for row in report.get("axes", []) if row.get("reason") == reason]
        lines.append(f"  [{reason}] {by_reason[reason]}축: {', '.join(ids)}")
    for err in report.get("errors", []):
        lines.append(f"  ! {err}")
    return "\n".join(lines)


__all__ = [
    "CROSS_SECTION_REFERENCE_DAYS",
    "CROSS_SECTION_SHARE",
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
    "LakeProbe",
    "StockcoreProbe",
    "build_data_completeness",
    "calendar_latest_completed_session",
    "calendar_sessions",
    "data_completeness_dir",
    "format_completeness_summary",
]
