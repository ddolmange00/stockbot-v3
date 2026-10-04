"""KR 사업보고서 전체 재무제표 이력 백필 — 재개 가능 · 일 호출 상한 원장 (analysis_universe 의 연간 EPS 깊이).

왜: 검색식 입력 ``SUE_EARNINGS_PREMIUM``(`stock_data::screen::inputs`, 레거시 ``sue_pead``)은 같은 기간 **연간 EPS 가 연속
4개년 이상**이어야 판정한다. 전 종목 1단(`analysis_universe`)의 KR 재무는 사업보고서 3개년뿐이고, 그중 EPS 를 가진 것은
OpenDART **전체 재무제표**(``fnlttSinglAcntAll``) 캐시가 있는 회사뿐이다 — 다중회사 주요계정(``fnlttMultiAcnt``)에는 EPS
계정이 없다. 2026-10-04 스테이징 실측(읽기 전용): 연간 기간 2023 = 전체 617사 · 주요계정 1,772사, 2024 = 649 · 1,875,
2025 = 1,192 · 1,428; 연간 EPS 연수 분포 1년 532 · 2년 66 · 3년 514(4년 이상 0).

무엇을: KR 1단 유니버스(스테이징 ``reference_rows`` 의 DART 고유번호 행 — 직전 ``analysis_universe --market KR`` 이 정한
종목)의 회사마다 사업보고서(``11011``) 전체 재무제표를 **심층 분석과 같은 요청·같은 캐시**로 받는다
(:func:`~stockbot.markets.kr.sources.dart_company_fundamentals.load_full_financial_report_cached`, 키
``financial_<고유번호>_<연도>_11011_<CFS|OFS>``, 분석 lake ``provider_cache``). 연결(CFS) 먼저, 없으면(013) 별도(OFS) —
심층 분석 ``_load_report`` 와 같은 순서라 같은 연도에 두 범위가 갈리지 않는다. 단, 같은 보고서의 다중회사 주요계정 응답에
그 회사의 연결 행이 하나도 없으면(스테이징 ``dart_multi_rows``, DART 자신의 응답) 별도를 먼저 부른다(같은 결과, 호출 1회 절약).
캐시에 이미 있는 보고서는 부르지 않는다. 받은 보고서는 다음 ``analysis_universe --market KR`` 이 읽어
``fundamental_periods`` 로 옮긴다(가용일 = 접수번호 앞 8자리 — 정정 보고서면 정정 접수일, 늦은 쪽).

순서: 연도 내림차순(최근 연도 전 회사 → 그다음 해) — 상한에 닿아도 판정에 가장 필요한 최근 연도가 먼저 찬다. 한 회사의
어떤 연도가 ``NO_DATA``(연결·별도 모두 013 — 그해 사업보고서 없음, 예: 그 뒤 상장)면 그보다 이전 연도는 부르지 않는다
(``BEYOND_GAP``): SUE 는 연속 연도만 읽고 첫 공백에서 멈춘다.

원장(SQLite, 기본 ``<data>/state/analysis_universe/dart_annual_backfill.sqlite``): 호출 **전에** 한국 날짜(KST)별 사용량을
예약해 커밋한다(reserve-then-call — 기업행위 백필 원장과 같은 규약, 죽어도 쓴 것으로 남는다). 일 상한(기본 15,000 —
OpenDART 개인 일 20,000 에서 공시 폴 4,000 · 1단 주요계정 ~100 을 뺀 몫)에 닿으면 그 단위를 끝내지 않고 멈춘다(다음
실행이 그 단위부터). 단위 = (고유번호, 사업연도): ``DONE``(받음) · ``CACHED``(이미 있음) · ``NO_DATA``(013, 90일 뒤 다시) ·
``FAILED``(다른 오류 — 다음 실행이 다시, 5회 뒤 포기). 원장에 키·URL·응답을 싣지 않는다.

판단 권한 0 · 주문·계좌 0. 캐시 쓰기는 기존 provider_cache 항목 교체 규칙 그대로(요청키 불변 → 같은 보고서).
"""

from __future__ import annotations

import sqlite3
import time
from collections.abc import Callable, Collection, Iterable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import UTC, date, datetime
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

SCHEMA = "dart_annual_backfill.v1"
ANNUAL_CODE = "11011"
DONE, CACHED, NO_DATA, FAILED = "DONE", "CACHED", "NO_DATA", "FAILED"
DEFAULT_DAILY_CAP = 15_000
DEFAULT_RETRY_NO_DATA_DAYS = 90
MAX_ATTEMPTS = 5
#: 연속 실패가 이만큼이면 망·원천 장애로 보고 이번 실행을 멈춘다.
MAX_CONSECUTIVE_FAILURES = 20
#: 연간 이력 깊이(최근 사업연도 포함) — SUE 는 최근 5개년까지 읽는다; 7 = 과거 시점 재생 여유 2년.
DEFAULT_ANNUAL_YEARS = 7


class DailyCapReached(RuntimeError):
    """원장의 오늘 상한(이 백필 몫)에 닿았다 — 호출하지 않았다."""


class DartLimitReached(RuntimeError):
    """OpenDART 가 키의 사용 한도(status 020)를 알렸다 — 같은 키를 쓰는 다른 수집도 멈춘 상태다."""


#: OpenDART 의 일 한도는 한국 날짜 단위로 본다 — UTC 날짜로 세면 KST 09:00 에 원장만 0 으로 돌아가 같은 한국 날짜에
#: 상한의 두 배를 쓸 수 있다(기업행위 백필 원장의 UTC 규약과 다른 이유).
_KST = ZoneInfo("Asia/Seoul")


def _kst_day(at_ns: int) -> str:
    return datetime.fromtimestamp(at_ns / 1_000_000_000, UTC).astimezone(_KST).date().isoformat()


def latest_due_year(today_kst: date) -> int:
    """모든 12월 결산 회사의 사업보고서 제출기한(사업연도 종료 후 90일 = 3월 말)이 지난 가장 늦은 사업연도.
    4월 1일 전이면 작년 보고서는 아직 다 나오지 않았다(013 을 '없음'으로 적지 않는다)."""
    return today_kst.year - 1 if (today_kst.month, today_kst.day) >= (4, 1) else today_kst.year - 2


class BackfillLedger:
    """호출 예산 + 단위 진행. 바꿀 때마다 커밋한다(WAL)."""

    def __init__(
        self, path: Path, *, daily_cap: int, now_ns: Callable[[], int] = time.time_ns
    ) -> None:
        if daily_cap < 1:
            raise ValueError(f"일 호출 상한은 1 이상: {daily_cap}")
        self.path = Path(path)
        self.daily_cap = daily_cap
        self._now_ns = now_ns
        self.path.parent.mkdir(parents=True, exist_ok=True)
        self.conn = sqlite3.connect(str(self.path))
        self.conn.execute("PRAGMA journal_mode=WAL")
        with self.conn:
            self.conn.executescript(
                """
                CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE IF NOT EXISTS calls_by_kst_day (kst_day TEXT PRIMARY KEY, used INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS units (
                    corp_code TEXT NOT NULL, business_year INTEGER NOT NULL, status TEXT NOT NULL,
                    fs_div TEXT, receipt_no TEXT, calls INTEGER NOT NULL, attempts INTEGER NOT NULL,
                    reason TEXT, updated_at_ns INTEGER NOT NULL,
                    PRIMARY KEY (corp_code, business_year));
                """
            )
            found = self.conn.execute("SELECT value FROM meta WHERE key = 'schema'").fetchone()
            if found is None:
                self.conn.execute("INSERT INTO meta VALUES ('schema', ?)", (SCHEMA,))
            elif found[0] != SCHEMA:
                raise ValueError(f"원장이 다른 형식이다: {found[0]} ≠ {SCHEMA}")

    def close(self) -> None:
        self.conn.close()

    # ── 예산 ───────────────────────────────────────────────────────────────
    def used_today(self) -> int:
        row = self.conn.execute(
            "SELECT used FROM calls_by_kst_day WHERE kst_day = ?", (_kst_day(int(self._now_ns())),)
        ).fetchone()
        return int(row[0]) if row else 0

    def reserve(self) -> bool:
        """오늘 상한 안이면 하나를 쓰고 커밋한 뒤 True. 넘으면 아무것도 쓰지 않고 False."""
        day = _kst_day(int(self._now_ns()))
        with self.conn:
            row = self.conn.execute(
                "SELECT used FROM calls_by_kst_day WHERE kst_day = ?", (day,)
            ).fetchone()
            used = int(row[0]) if row else 0
            if used + 1 > self.daily_cap:
                return False
            self.conn.execute(
                "INSERT INTO calls_by_kst_day VALUES (?, 1) ON CONFLICT(kst_day) DO UPDATE SET used = used + 1",
                (day,),
            )
        return True

    # ── 진행 ───────────────────────────────────────────────────────────────
    def unit(self, corp_code: str, year: int) -> tuple[str, int, int] | None:
        """``(status, attempts, updated_at_ns)``."""
        row = self.conn.execute(
            "SELECT status, attempts, updated_at_ns FROM units WHERE corp_code = ? AND business_year = ?",
            (corp_code, year),
        ).fetchone()
        return (str(row[0]), int(row[1]), int(row[2])) if row else None

    def record(
        self,
        corp_code: str,
        year: int,
        status: str,
        *,
        fs_div: str | None = None,
        receipt_no: str | None = None,
        calls: int = 0,
        reason: str | None = None,
    ) -> None:
        held = self.unit(corp_code, year)
        attempts = (held[1] if held else 0) + (1 if calls else 0)
        with self.conn:
            self.conn.execute(
                "INSERT OR REPLACE INTO units VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
                (corp_code, year, status, fs_div, receipt_no, int(calls), attempts,
                 (reason or "")[:200] or None, int(self._now_ns())),
            )  # fmt: skip

    def counts(self) -> dict[str, int]:
        return {
            str(status): int(n)
            for status, n in self.conn.execute("SELECT status, COUNT(*) FROM units GROUP BY status")
        }


# ── 스테이징 읽기(읽기 전용) ───────────────────────────────────────────────────


def _readonly(staging: Path) -> sqlite3.Connection:
    return sqlite3.connect(f"{Path(staging).resolve().as_uri()}?mode=ro", uri=True, timeout=10.0)


def staging_universe(staging: Path) -> dict[str, tuple[str, ...]]:
    """KR 1단 스테이징의 DART 고유번호 행 → ``{고유번호: (종목코드…)}``(직전 실행이 정한 유니버스)."""
    conn = _readonly(staging)
    try:
        rows = conn.execute(
            "SELECT issuer_code, instrument_id FROM reference_rows "
            "WHERE market = 'KR' AND source_id = 'opendart_corp_code' AND issuer_code IS NOT NULL"
        ).fetchall()
    finally:
        conn.close()
    out: dict[str, list[str]] = {}
    for corp, symbol in rows:
        corp = str(corp).strip()
        if len(corp) == 8 and corp.isdigit():
            out.setdefault(corp, []).append(str(symbol))
    return {corp: tuple(sorted(symbols)) for corp, symbols in sorted(out.items())}


def separate_only(staging: Path, years: Iterable[int]) -> set[tuple[str, int]]:
    """``(고유번호, 연도)`` 중 그 사업보고서의 다중회사 주요계정 응답에 **별도 행만** 있었던 것(연결 재무제표 없음)."""
    wanted = [str(y) for y in years]
    if not wanted:
        return set()
    conn = _readonly(staging)
    try:
        marks = ", ".join("?" for _ in wanted)
        rows = conn.execute(
            f"SELECT corp_code, bsns_year, GROUP_CONCAT(DISTINCT fs_div) FROM dart_multi_rows "
            f"WHERE reprt_code = ? AND bsns_year IN ({marks}) GROUP BY corp_code, bsns_year",
            (ANNUAL_CODE, *wanted),
        ).fetchall()
    except sqlite3.OperationalError:  # 주요계정 표가 아직 없는 스테이징
        return set()
    finally:
        conn.close()
    return {
        (str(corp), int(year))
        for corp, year, divs in rows
        if corp and "CFS" not in str(divs or "").split(",")
    }


# ── 실행 ──────────────────────────────────────────────────────────────────────


@dataclass
class RunSummary:
    years: list[int]
    corps: int
    calls: int = 0
    fetched: int = 0
    no_data: int = 0
    failed: int = 0
    cached: int = 0
    beyond_gap: int = 0
    skipped_done: int = 0
    known_no_data: int = 0
    gave_up: int = 0
    pending_by_year: dict[int, int] = field(default_factory=dict)
    stop: str | None = None

    def as_dict(self) -> dict[str, Any]:
        return {
            "years": self.years, "corps": self.corps, "calls": self.calls, "fetched": self.fetched,
            "no_data": self.no_data, "failed": self.failed, "cached": self.cached,
            "beyond_gap": self.beyond_gap, "already_done": self.skipped_done,
            "known_no_data": self.known_no_data, "gave_up": self.gave_up,
            "pending_by_year": {str(k): v for k, v in sorted(self.pending_by_year.items(), reverse=True)},
            "stop": self.stop,
        }  # fmt: skip


def run_backfill(
    *,
    corps: Sequence[str],
    years: Sequence[int],
    ledger: BackfillLedger,
    cached: Mapping[tuple[str, int], str | None],
    fetch: Callable[[str, int, str], str | None],
    calls_made: Callable[[], int],
    separate_first: Collection[tuple[str, int]] = frozenset(),
    max_calls: int | None = None,
    dry_run: bool = False,
    retry_no_data_days: int = DEFAULT_RETRY_NO_DATA_DAYS,
    now_ns: Callable[[], int] = time.time_ns,
    log: Callable[[str], None] = print,
) -> RunSummary:
    """연도 내림차순 × 회사 순으로 빠진 사업보고서를 받는다(모듈 문서). ``cached`` = 캐시에 이미 있는
    ``(고유번호, 연도) → 접수번호``. ``fetch`` 는 호출 전에 원장 예산을 예약하고(넘으면 :class:`DailyCapReached`),
    ``calls_made()`` = 지금까지의 HTTP 호출 수(단위별 호출 수 계산용). ``fetch(고유번호, 연도, 범위)`` → 받은 보고서의
    접수번호, 013(없음)이면 None, 그 밖의 실패는 예외. ``dry_run`` = 부르지도 쓰지도 않고 남은 단위만 센다."""
    ordered_years = sorted(set(years), reverse=True)
    summary = RunSummary(years=ordered_years, corps=len(corps))
    retry_ns = retry_no_data_days * 86_400 * 1_000_000_000
    consecutive_failures = 0
    gap: set[str] = set()  # 이번 판정으로 공백이 확인된 회사(더 이른 연도는 부르지 않는다)

    def fresh_no_data(state: tuple[str, int, int] | None) -> bool:
        return state is not None and state[0] == NO_DATA and now_ns() - state[2] < retry_ns

    for year in ordered_years:
        for corp in corps:
            if corp in gap:
                summary.beyond_gap += 1
                continue
            state = ledger.unit(corp, year)
            if state is not None and state[0] in {DONE, CACHED}:
                summary.skipped_done += 1
                continue
            if fresh_no_data(state):
                summary.known_no_data += 1  # 이 연도 자체가 공백 — 이전 연도부터 건너뛴다
                gap.add(corp)
                continue
            if (corp, year) in cached:
                summary.cached += 1
                if not dry_run:
                    ledger.record(corp, year, CACHED, receipt_no=cached[(corp, year)])
                continue
            if state is not None and state[0] == FAILED and state[1] >= MAX_ATTEMPTS:
                summary.gave_up += 1
                continue
            if dry_run or summary.stop is not None:
                summary.pending_by_year[year] = summary.pending_by_year.get(year, 0) + 1
                continue
            if max_calls is not None and summary.calls >= max_calls:
                summary.stop = f"실행 호출 상한 {max_calls}"
                summary.pending_by_year[year] = summary.pending_by_year.get(year, 0) + 1
                continue
            order = ("OFS", "CFS") if (corp, year) in separate_first else ("CFS", "OFS")
            before = calls_made()
            receipt: str | None = None
            used_div: str | None = None
            try:
                for fs_div in order:
                    receipt = fetch(corp, year, fs_div)
                    if receipt is not None:
                        used_div = fs_div
                        break
            except DailyCapReached:
                summary.calls += calls_made() - before
                summary.stop = f"원장 일 상한 {ledger.daily_cap}"
                summary.pending_by_year[year] = summary.pending_by_year.get(year, 0) + 1
                continue
            except DartLimitReached:
                summary.calls += calls_made() - before
                summary.stop = "OpenDART status 020(키 일 한도)"
                summary.pending_by_year[year] = summary.pending_by_year.get(year, 0) + 1
                continue
            except (
                Exception
            ) as exc:  # 한 보고서의 실패가 백필 전체를 멈추지 않는다(연속이면 멈춘다)
                made = calls_made() - before
                summary.calls += made
                summary.failed += 1
                ledger.record(
                    corp, year, FAILED, calls=max(made, 1), reason=f"{type(exc).__name__}: {exc}"
                )
                consecutive_failures += 1
                if consecutive_failures >= MAX_CONSECUTIVE_FAILURES:
                    summary.stop = (
                        f"연속 실패 {consecutive_failures}회 — 마지막 {type(exc).__name__}"
                    )
                continue
            consecutive_failures = 0
            made = calls_made() - before
            summary.calls += made
            if receipt is None:
                summary.no_data += 1
                ledger.record(corp, year, NO_DATA, calls=made)
                gap.add(corp)
            else:
                summary.fetched += 1
                ledger.record(corp, year, DONE, fs_div=used_div, receipt_no=receipt, calls=made)
        log(
            f"사업연도 {year}: 받음 누적 {summary.fetched} · 없음 {summary.no_data} · 실패 {summary.failed} · "
            f"캐시 {summary.cached} · 남음 {summary.pending_by_year.get(year, 0)} · 호출 {summary.calls}"
        )
    return summary


__all__ = [
    "ANNUAL_CODE",
    "CACHED",
    "DEFAULT_ANNUAL_YEARS",
    "DEFAULT_DAILY_CAP",
    "DONE",
    "FAILED",
    "NO_DATA",
    "BackfillLedger",
    "DailyCapReached",
    "DartLimitReached",
    "RunSummary",
    "latest_due_year",
    "run_backfill",
    "separate_only",
    "staging_universe",
]
