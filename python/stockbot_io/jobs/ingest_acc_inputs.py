"""HIDDEN_GEM(``STRATEGY.md`` §3-2) 입력 one-shot — 한 시장의 ``acc_inputs.v1`` 스냅샷 하나.

    python -m stockbot_io.jobs.ingest_acc_inputs --market KR|US --state-dir data/state \\
        [--env-file env/trade.env] [--out-dir DIR] [--as-of YYYY-MM-DD] [--symbols A,B] \\
        [--universe FILE] [--limit N] [--api-key-env DART_API_KEY] [--user-agent-env SEC_USER_AGENT]

산출 = ``<out-dir>/<MARKET>/<as_of>.<produced_at_ns>.acc_inputs.v1.json`` (기본 ``<state>/acc_inputs``, 원자 쓰기,
실행마다 새 파일 — 지난 파일은 그대로 둔다). 호스트(``stock-runtime``)가 그 디렉터리를 읽어
``HIDDEN_GEM.GRADE`` 를 판정한다(`rust/stock-host/src/composition/acc_inputs.rs`). 이 job 은 조건을 판정하지
않는다 — 날짜가 붙은 사실과 원천별 완전 구간만 옮긴다.

KR (원천 → 입력):

* ① 재무 — DART 정기보고서 목록(``A``, 460일) → 회사마다 최신 정기보고서 + 직전 사업보고서의
  ``fnlttSinglAcntAll``(연결 먼저) → TTM·대차·분기 EPS (`providers/kr/dart_statements.py`).
* ② 커버리지 증거 — KIS 투자의견(``FHKST663300C0``, 200일) 날짜. 보유율 = ``UNSUPPORTED``(종목별 기관 보유
  지분의 공개 원천 없음 — 외국인 보유율만 있다).
* ③ 자사주 — DART 주요사항보고(``B``, 100일)의 직접 취득 결정 + ``tsstkAqDecsn`` 목적·기간 · 내부자 — 지분공시
  (``D``)의 임원·주요주주 소유보고 날짜 · 수급 — KIS 종목별 투자자 일별(``FHPTJ04160001``) 이력 · 실적 발표 —
  정기보고서 제출일 + 거래소 공시(``I``)의 영업(잠정)실적 날짜(발표 전 저장한 추정치는 아직 없다 → ``null``).
* §7-2 논지 무효화(대표님 확정 2026-09-27)의 공시 목록 — 주요사항보고(``B``)·거래소 공시(``I``)의 제목 그대로
  (날짜·제목·접수번호, 창 = 자사주와 같은 100일 ⊇ 90일). 차단 범주 판정은 호스트 커널이 한다
  (`rust/stock-strategy/src/accumulate/thesis.rs`).

US: ① SEC ``companyfacts`` · ③ 내부자 = EDGAR Form 4 제출일 · 실적 발표 = 8-K 2.02·10-Q·10-K 제출일.
② 커버리지·보유율, ③ 자사주·수급, 논지 무효화 공시 목록은 원천이 없어 ``UNSUPPORTED``(사유 = 어떤 원천이
있어야 하는가).

공시 목록은 날짜별 캐시(``<state>/acc_inputs/cache/<MARKET>/…``) — 접수가 닫힌 날은 한 번만 받는다. 재무제표·
자사주 세부도 접수번호별 캐시, 수급은 종목별 연속 이력 캐시.

권장 일정(등록은 운영): KR = 19:30 KST(DART 접수 마감·수급 확정 뒤) · US = 06:30 ET(전날 제출분 반영, 개장 전).
호스트는 파일의 ``produced_at_ns`` + 120초 뒤에 그 스냅샷을 쓴다.

자격 이름: KR ``DART_API_KEY`` + ``KIS_QUOTE_*``(없으면 수급·투자의견만 ``MISSING``), US ``SEC_USER_AGENT``.
종료코드: 0 쓰기 완료 · 1 사용법·자격 · 2 원천 전체 실패(쓰지 않음) · 3 쓰기 실패.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import os
import sys
import time
from collections import defaultdict
from collections.abc import Callable, Mapping, Sequence
from datetime import date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

import httpx

from ..acc_inputs import document, feed, file_name, missing, present, unsupported
from ..fsio import atomic_write_json, read_json
from ..providers.base import ProviderError
from ..providers.kis import FORBIDDEN_QUOTE_VARS, KisQuoteClient, QuoteCredentials
from ..providers.kr.dart_buyback import buyback_records
from ..providers.kr.dart_client import DartClient, parse_dart_date
from ..providers.kr.dart_index import (
    REPRT_ANNUAL,
    FilingIndex,
    is_direct_buyback,
    is_preliminary_earnings,
    periodic,
)
from ..providers.kr.dart_ownership import form_of
from ..providers.kr.dart_statements import fetch_report, financials_input, period_end_of
from ..providers.kr.kis_acc import FlowHistory, fetch_flow_rows, fetch_opinion_dates, merge_flows
from ..providers.us.sec_client import SecClient
from ..providers.us.sec_facts import fetch_facts
from ..providers.us.sec_facts import financials_input as us_financials
from ..providers.us.sec_ownership import sec_symbol
from ..universe import US_DEFAULT_UNIVERSE, UniverseError, load_universe
from ._state_job import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    EXIT_WRITE,
    JobLog,
    read_env_file,
    single_run,
)
from .ingest_ownership import complete_through

JOB = "ingest_acc_inputs"
_TZ = {"KR": ZoneInfo("Asia/Seoul"), "US": ZoneInfo("America/New_York")}
_CALENDAR = {"KR": "XKRX", "US": "XNYS"}
#: ③ 60일 창 + 자사주 취득 기간 3개월.
WINDOW_DAYS = 100
#: ② 6개월 창 + 여유.
COVERAGE_DAYS = 200
#: 최신 사업보고서(3월 제출)와 그 뒤 분기·반기를 덮는 정기보고서 목록 창.
PERIODIC_DAYS = 460
#: 수급 이력이 창(60일)을 덮으려면 필요한 첫 날.
FLOW_DAYS = 61
_KIS_NAMES = ("KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL")

#: (시장, 첫 날, 끝 날) → [(거래일, 마감 UTC ns)] 오름차순.
Sessions = Callable[[str, date, date], list[tuple[date, int]]]


def exchange_sessions(market: str, start: date, end: date) -> list[tuple[date, int]]:
    import exchange_calendars as xc

    calendar = xc.get_calendar(_CALENDAR[market])
    return [
        (session.date(), int(calendar.session_close(session).value))
        for session in calendar.sessions_in_range(start.isoformat(), end.isoformat())
    ]


def latest_session(market: str, now_ns: int, sessions: Sessions) -> tuple[date, int]:
    """마감이 지난 최근 거래일과 그 마감 시각."""
    today = datetime.fromtimestamp(now_ns / 1e9, _TZ[market]).date()
    done = [
        (day, close)
        for day, close in sessions(market, today - timedelta(days=14), today)
        if close <= now_ns
    ]
    if not done:
        raise ValueError("no completed session in the last 14 days")
    return done[-1]


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n", 1)[0])
    parser.add_argument("--market", required=True, choices=["KR", "US"])
    parser.add_argument("--state-dir", default="data/state")
    parser.add_argument("--env-file")
    parser.add_argument("--out-dir")
    parser.add_argument("--as-of", help="as-of 거래일(현지). 기본 = 마감이 지난 최근 거래일")
    parser.add_argument("--symbols", help="쉼표로 나눈 종목 코드만")
    parser.add_argument("--universe", help="US 유니버스 파일(stockbot_universe.v1)")
    parser.add_argument("--limit", type=int, default=0, help="처리할 종목 수 상한(0 = 전부)")
    parser.add_argument("--api-key-env", default="DART_API_KEY")
    parser.add_argument("--user-agent-env", default="SEC_USER_AGENT")
    return parser


def _digest(revisions: Sequence[str]) -> str:
    return "sha256:" + hashlib.sha256("\n".join(sorted(revisions)).encode("utf-8")).hexdigest()


class _Cache:
    """``<dir>/<key>.json`` — 받은 뒤 바뀌지 않는 원천 한 건."""

    def __init__(self, root: Path) -> None:
        self.root = root

    def _path(self, key: str) -> Path:
        return self.root / ("".join(ch for ch in key if ch.isalnum() or ch in "-_") + ".json")

    def get(self, key: str) -> dict[str, Any] | None:
        value = read_json(self._path(key))
        return value if isinstance(value, dict) else None

    def put(self, key: str, value: Mapping[str, Any]) -> None:
        # 캐시 실패는 다음 실행의 재조회일 뿐이다.
        with contextlib.suppress(OSError):
            atomic_write_json(self._path(key), dict(value))


# ── KR ──────────────────────────────────────────────────────────────────────


def _kis_client(
    env: Mapping[str, str], http: httpx.Client, state_dir: Path
) -> tuple[KisQuoteClient | None, str | None]:
    try:
        credentials = QuoteCredentials.from_env(env)
    except ProviderError as exc:
        return None, f"KIS 시세 키 없음 — {exc}"
    return KisQuoteClient(credentials, http, token_cache_dir=state_dir), None


def run_kr(
    args: argparse.Namespace,
    env: Mapping[str, str],
    http: httpx.Client,
    state_dir: Path,
    as_of: date,
    now_ns: Callable[[], int],
    log: JobLog,
) -> tuple[list[dict[str, Any]], dict[str, Any], dict[str, dict[str, Any]]]:
    cache = state_dir / "acc_inputs" / "cache" / "KR"
    dart = DartClient(env.get(args.api_key_env, ""), http, now_ns=now_ns)
    today = datetime.fromtimestamp(now_ns() / 1e9, _TZ["KR"]).date()
    closed = complete_through("KR", today, now_ns())
    window_from = as_of - timedelta(days=WINDOW_DAYS)
    indexes = {ty: FilingIndex(dart, cache / "dart_list", ty) for ty in "ABDI"}
    periodic_rows = indexes["A"].rows(as_of - timedelta(days=PERIODIC_DAYS), today, closed)
    major_rows = indexes["B"].rows(window_from, today, closed)
    equity_rows = indexes["D"].rows(window_from, today, closed)
    exchange_rows = indexes["I"].rows(window_from, today, closed)
    revisions = [rev for index in indexes.values() for rev in index.revisions]

    # Universe: listed (KOSPI/KOSDAQ) filers of periodic reports.
    corp_of: dict[str, str] = {}
    for row in periodic_rows:
        code, corp = row.get("stock_code"), row.get("corp_code")
        if (
            isinstance(code, str)
            and code.strip()
            and isinstance(corp, str)
            and row.get("corp_cls") in ("Y", "K")
        ):
            corp_of[code.strip()] = corp
    codes = sorted(corp_of)
    if args.symbols:
        wanted = {code.strip() for code in args.symbols.split(",") if code.strip()}
        codes = [code for code in codes if code in wanted]
    if args.limit > 0:
        codes = codes[: args.limit]

    by_code: dict[str, dict[str, list[dict[str, Any]]]] = defaultdict(lambda: defaultdict(list))
    for kind, rows in (
        ("A", periodic_rows),
        ("B", major_rows),
        ("D", equity_rows),
        ("I", exchange_rows),
    ):
        for row in rows:
            code = row.get("stock_code")
            if isinstance(code, str) and code.strip() in corp_of:
                by_code[code.strip()][kind].append(row)

    span = (window_from.isoformat(), closed.isoformat())
    statements = _Cache(cache / "dart_fs")
    buyback_cache = _Cache(cache / "dart_buyback")
    kis, kis_reason = _kis_client(env, http, state_dir)
    history = FlowHistory(cache / "kis_flows")
    failures: dict[str, int] = defaultdict(int)
    instruments: dict[str, dict[str, Any]] = {}
    for code in codes:
        rows = by_code[code]
        entry: dict[str, Any] = {}
        # ① financials.
        reports = []
        for row in rows["A"]:
            meta = periodic(str(row.get("report_nm") or ""))
            filed = parse_dart_date(row.get("rcept_dt"))
            if meta is not None and filed is not None:
                reports.append((meta[1], meta[2], filed, str(row.get("rcept_no")), meta[0]))
        if not reports:
            entry["financials"] = missing("창 안 정기보고서 없음(12월 결산 아님 또는 미제출)")
        else:
            year, month, filed, rcept, code_r = max(reports)
            try:
                latest = fetch_report(
                    dart, corp_of[code], rcept, year, code_r, statements.get, statements.put
                )
                annual = None
                if code_r != REPRT_ANNUAL:
                    annuals = [r for r in reports if r[4] == REPRT_ANNUAL and r[0] == year - 1]
                    if annuals:
                        a = max(annuals)
                        annual = fetch_report(
                            dart,
                            corp_of[code],
                            a[3],
                            a[0],
                            REPRT_ANNUAL,
                            statements.get,
                            statements.put,
                        )
                entry["financials"] = financials_input(
                    latest,
                    annual,
                    period_end=period_end_of(year, month),
                    available_date=filed,
                    filings=[rcept],
                )
            except ProviderError as exc:
                failures["dart_fs"] += 1
                entry["financials"] = missing(f"재무제표 조회 실패: {exc}")
        # ③ buybacks.
        disclosures = {
            str(row["rcept_no"]): parse_dart_date(row.get("rcept_dt"))
            for row in rows["B"]
            if is_direct_buyback(str(row.get("report_nm") or ""))
            and parse_dart_date(row.get("rcept_dt"))
        }
        records: list[dict[str, Any]] = []
        if disclosures:
            cached = {rcept: buyback_cache.get(rcept) for rcept in disclosures}
            if all(value is not None for value in cached.values()):
                records = [value for value in cached.values() if value is not None]
            else:
                try:
                    records = buyback_records(dart, corp_of[code], window_from, today, disclosures)  # type: ignore[arg-type]
                    for record in records:
                        if record["purpose"]:
                            buyback_cache.put(record["filing"], record)
                except ProviderError as exc:
                    failures["dart_buyback"] += 1
                    records = [
                        {"disclosed": day, "acquisition_end": None, "purpose": "", "filing": rcept}
                        for rcept, day in disclosures.items()
                    ]
                    log(f"[{JOB}] {code} 자사주 세부 실패: {exc}")
        entry["buybacks"] = feed(*span, sorted(records, key=lambda r: r["disclosed"]))
        # ③ insider reports.
        insider = sorted(
            {
                day
                for row in rows["D"]
                if form_of(str(row.get("report_nm") or "")) == "ELESTOCK"
                and (day := parse_dart_date(row.get("rcept_dt")))
            }
        )
        entry["insider"] = feed(*span, insider)
        # ③ earnings releases (periodic filings + preliminary results).
        releases = {
            day
            for row in rows["A"]
            if periodic(str(row.get("report_nm") or ""))
            and (day := parse_dart_date(row.get("rcept_dt")))
            and day >= span[0]
        } | {
            day
            for row in rows["I"]
            if is_preliminary_earnings(str(row.get("report_nm") or ""))
            and (day := parse_dart_date(row.get("rcept_dt")))
        }
        entry["earnings"] = feed(
            *span, [{"date": day, "versus_estimate": None} for day in sorted(releases)]
        )
        # §7-2 thesis block list: every major-event and exchange title in the span, verbatim.
        filed = sorted(
            {
                (day, str(row.get("rcept_no") or ""), str(row.get("report_nm") or "").strip())
                for row in (*rows["B"], *rows["I"])
                if (day := parse_dart_date(row.get("rcept_dt")))
                and span[0] <= day <= span[1]
                and str(row.get("rcept_no") or "").strip()
                and str(row.get("report_nm") or "").strip()
            }
        )
        entry["disclosures"] = feed(
            *span, [{"date": day, "title": title, "filing": rcept} for day, rcept, title in filed]
        )
        # ③ flows and ② coverage (KIS).
        if kis is None:
            entry["flows"] = missing(kis_reason or "KIS 시세 키 없음")
            entry["coverage"] = missing(kis_reason or "KIS 시세 키 없음")
        else:
            try:
                cached_rows = history.load(code)
                merged, changed = merge_flows(cached_rows, fetch_flow_rows(kis, code, as_of))
                if merged and merged[0]["date"] > (as_of - timedelta(days=FLOW_DAYS)).isoformat():
                    older = fetch_flow_rows(kis, code, date.fromisoformat(merged[0]["date"]))
                    merged, changed_older = merge_flows(merged, older)
                    changed = changed or changed_older
                history.store(code, merged)
                if merged:
                    entry["flows"] = feed(
                        merged[0]["date"],
                        merged[-1]["date"],
                        merged,
                        "DEGRADED" if changed else "HEALTHY",
                    )
                else:
                    entry["flows"] = missing("수급 행 없음")
            except ProviderError as exc:
                failures["kis_flows"] += 1
                entry["flows"] = missing(f"수급 조회 실패: {exc}")
            try:
                dates = fetch_opinion_dates(kis, code, as_of - timedelta(days=COVERAGE_DAYS), as_of)
                entry["coverage"] = present(
                    "HEALTHY", report_dates=dates, census=None, sources=["kis_invest_opinion"]
                )
            except ProviderError as exc:
                failures["kis_opinion"] += 1
                entry["coverage"] = missing(f"투자의견 조회 실패: {exc}")
        instruments[code] = entry
    log(
        f"[{JOB}] KR 종목 {len(codes)} · DART 호출 {dart.calls} · 실패 {dict(failures)}"
        + (f" · {kis_reason}" if kis_reason else "")
    )
    sources = [
        {
            "source_id": "dart_list",
            "status": "OK",
            "detail": f"정기 {len(periodic_rows)} · 주요사항 {len(major_rows)} · 지분 {len(equity_rows)} · 거래소 {len(exchange_rows)}",
            "complete_from": window_from.isoformat(),
            "revision": _digest(revisions) if revisions else None,
        },
        {
            "source_id": "dart_fnltt_all",
            "status": "PARTIAL" if failures["dart_fs"] else "OK",
            "detail": f"실패 {failures['dart_fs']}",
            "complete_from": None,
            "revision": None,
        },
        {
            "source_id": "kis_investor_daily+invest_opinion",
            "status": "MISSING"
            if kis is None
            else ("PARTIAL" if failures["kis_flows"] or failures["kis_opinion"] else "OK"),
            "detail": kis_reason
            or f"수급 실패 {failures['kis_flows']} · 투자의견 실패 {failures['kis_opinion']}",
            "complete_from": None,
            "revision": None,
        },
    ]
    defaults = {
        "holdings": unsupported(
            "기관 보유율 원천 없음 — 종목별 기관 보유 지분의 공개 일별 원천이 없다(외국인 보유율만 KIS·KRX)"
        ),
    }
    return sources, defaults, instruments


# ── US ──────────────────────────────────────────────────────────────────────


def run_us(
    args: argparse.Namespace,
    env: Mapping[str, str],
    http: httpx.Client,
    state_dir: Path,
    as_of: date,
    now_ns: Callable[[], int],
    log: JobLog,
) -> tuple[list[dict[str, Any]], dict[str, Any], dict[str, dict[str, Any]]]:
    universe = load_universe(Path(args.universe) if args.universe else US_DEFAULT_UNIVERSE)
    members = list(universe.members)
    if args.symbols:
        wanted = {code.strip() for code in args.symbols.split(",") if code.strip()}
        members = [m for m in members if m.instrument_id in wanted]
    if args.limit > 0:
        members = members[: args.limit]
    sec = SecClient(env.get(args.user_agent_env, ""), http)
    tickers, _ = sec.tickers()
    today = datetime.fromtimestamp(now_ns() / 1e9, _TZ["US"]).date()
    closed = complete_through("US", today, now_ns())
    window_from = as_of - timedelta(days=WINDOW_DAYS)
    failures: dict[str, int] = defaultdict(int)
    unmapped: list[str] = []
    instruments: dict[str, dict[str, Any]] = {}
    for member in members:
        known = tickers.get(sec_symbol(member.symbol))
        if known is None:
            unmapped.append(member.symbol)
            reason = "SEC 티커표에 CIK 없음"
            instruments[member.instrument_id] = {
                "financials": missing(reason),
                "insider": missing(reason),
                "earnings": missing(reason),
            }
            continue
        cik, _ = known
        entry: dict[str, Any] = {}
        try:
            body, _ = fetch_facts(sec, cik)
            entry["financials"] = us_financials(body, as_of)
        except ProviderError as exc:
            failures["companyfacts"] += 1
            entry["financials"] = missing(f"companyfacts 실패: {exc}")
        try:
            filings, _ = sec.submissions(cik)
            dates = [str(row.get("filingDate") or "")[:10] for row in filings]
            oldest = min((day for day in dates if day), default=window_from.isoformat())
            # ``recent`` holds a year or a thousand filings, whichever is more.
            start = window_from.isoformat()
            if len(filings) >= 1000 and oldest > start:
                start = oldest
            span = (min(start, closed.isoformat()), closed.isoformat())
            insider = sorted(
                {
                    day
                    for row, day in zip(filings, dates, strict=True)
                    if row.get("form") in ("4", "4/A") and span[0] <= day <= span[1]
                }
            )
            releases = sorted(
                {
                    day
                    for row, day in zip(filings, dates, strict=True)
                    if span[0] <= day <= span[1]
                    and (
                        row.get("form") in ("10-Q", "10-K")
                        or (row.get("form") == "8-K" and "2.02" in str(row.get("items") or ""))
                    )
                }
            )
            entry["insider"] = feed(*span, insider)
            entry["earnings"] = feed(
                *span, [{"date": day, "versus_estimate": None} for day in releases]
            )
        except ProviderError as exc:
            failures["submissions"] += 1
            entry["insider"] = missing(f"제출 목록 실패: {exc}")
            entry["earnings"] = missing(f"제출 목록 실패: {exc}")
        instruments[member.instrument_id] = entry
    log(
        f"[{JOB}] US 종목 {len(members)} · SEC 호출 {sec.calls} · CIK 없음 {unmapped} · 실패 {dict(failures)}"
    )
    if (
        members
        and len(unmapped) + failures["companyfacts"] >= len(members)
        and failures["companyfacts"]
    ):
        raise ProviderError("every companyfacts request failed")
    sources = [
        {
            "source_id": "sec_companyfacts",
            "status": "PARTIAL" if failures["companyfacts"] or unmapped else "OK",
            "detail": f"유니버스 {universe.ref} · 실패 {failures['companyfacts']} · CIK 없음 {len(unmapped)}",
            "complete_from": None,
            "revision": None,
        },
        {
            "source_id": "sec_submissions",
            "status": "PARTIAL" if failures["submissions"] else "OK",
            "detail": f"실패 {failures['submissions']}",
            "complete_from": window_from.isoformat(),
            "revision": None,
        },
    ]
    defaults = {
        "coverage": unsupported(
            "미장 증권사 리포트 센서스 원천 없음 — 애널리스트 커버리지 수(예: 유료 컨센서스·Finnhub 추천 추이)가 있어야 한다"
        ),
        "holdings": unsupported(
            "미장 기관 보유율 원천 없음 — 13F 집계(분기·지연) 또는 유료 보유 데이터가 있어야 한다"
        ),
        "buybacks": unsupported(
            "미장 자사주 매입의 구조화 공시 원천 없음 — 10-Q Item 2 표 파싱이 있어야 한다"
        ),
        "flows": unsupported("미장에는 투자자 유형별(외국인·기관) 일별 순매수 공표가 없다"),
        "disclosures": unsupported(
            "미장 논지 무효화 공시 목록 원천 없음 — 8-K Item 4.01·1.03·3.01 과 거래소 거래정지 통지 파싱이 있어야 한다"
        ),
    }
    return sources, defaults, instruments


# ── main ────────────────────────────────────────────────────────────────────


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    environ: Mapping[str, str] | None = None,
    sessions: Sessions = exchange_sessions,
) -> int:
    args = build_parser().parse_args(argv)
    state_dir = Path(args.state_dir)
    log = JobLog(state_dir, JOB, now_ns)
    try:
        close_day, close_ns = latest_session(args.market, now_ns(), sessions)
    except (ValueError, KeyError, ImportError) as exc:
        log(f"[{JOB}] 거래일을 정하지 못했다: {type(exc).__name__}: {exc}")
        return EXIT_USAGE
    as_of, as_of_ns = close_day, close_ns
    if args.as_of:
        try:
            wanted = date.fromisoformat(args.as_of)
        except ValueError:
            log(f"[{JOB}] --as-of 가 날짜가 아니다: {args.as_of!r}")
            return EXIT_USAGE
        known = dict(sessions(args.market, wanted, wanted))
        if wanted not in known or known[wanted] > now_ns():
            log(f"[{JOB}] --as-of {wanted} 는 마감이 지난 거래일이 아니다")
            return EXIT_USAGE
        as_of, as_of_ns = wanted, known[wanted]
    names = (
        [args.api_key_env, *_KIS_NAMES, *FORBIDDEN_QUOTE_VARS]
        if args.market == "KR"
        else [args.user_agent_env]
    )
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            loaded = read_env_file(Path(args.env_file), names)
        except OSError as exc:
            log(f"[{JOB}] 자격 파일을 읽지 못했다({type(exc).__name__}) — {args.env_file}")
            return EXIT_USAGE
        env.update(loaded)
        log(f"[{JOB}] env-file 에서 가져온 이름: {sorted(loaded)}")
    if not env.get(names[0], "").strip():
        log(f"[{JOB}] 자격 이름 {names[0]} 이 비었다")
        return EXIT_USAGE
    out_dir = (Path(args.out_dir) if args.out_dir else state_dir / "acc_inputs") / args.market
    with single_run(state_dir, f"{JOB}-{args.market}") as held:
        if not held:
            log(f"[{JOB}] {args.market} 다른 실행이 진행 중 — 건너뜀")
            return EXIT_OK
        owned = client is None
        http = client if client is not None else httpx.Client(follow_redirects=False)
        try:
            runner = run_kr if args.market == "KR" else run_us
            try:
                sources, defaults, instruments = runner(
                    args, env, http, state_dir, as_of, now_ns, log
                )
            except (ProviderError, UniverseError, ValueError) as exc:
                log(f"[{JOB}] {args.market} 원천 실패 — 쓰지 않음: {exc}")
                return EXIT_PROVIDER
        finally:
            if owned:
                http.close()
        produced = now_ns()
        doc = document(
            market=args.market,
            as_of_date=as_of.isoformat(),
            as_of_ns=as_of_ns,
            produced_at_ns=produced,
            sources=sources,
            defaults=defaults,
            instruments=instruments,
        )
        out = out_dir / file_name(as_of.isoformat(), produced)
        try:
            atomic_write_json(out, doc)
        except OSError as exc:
            log(f"[{JOB}] 쓰기 실패 {out}: {type(exc).__name__}")
            return EXIT_WRITE
        log(f"[{JOB}] {args.market} as_of {as_of} · 종목 {len(instruments)} → {out}")
        return EXIT_OK


if __name__ == "__main__":
    sys.exit(main())
