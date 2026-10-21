"""HIDDEN_GEM(``STRATEGY.md`` §3-2) 입력 one-shot — 한 시장의 ``acc_inputs.v1`` 스냅샷 하나.

    python -m stockbot_io.jobs.ingest_acc_inputs --market KR|US --state-dir data/state \\
        [--env-file env/trade.env] [--out-dir DIR] [--as-of YYYY-MM-DD] [--symbols A,B] \\
        [--universe FILE] [--limit N] [--api-key-env DART_API_KEY] [--user-agent-env SEC_USER_AGENT]

산출 = ``<out-dir>/<MARKET>/<as_of>.<produced_at_ns>.acc_inputs.v1.json`` (기본 ``<state>/acc_inputs``, 원자 쓰기,
실행마다 새 파일 — 지난 파일은 그대로 둔다). 호스트(``stock-runtime``)가 그 디렉터리를 읽어
``HIDDEN_GEM.GRADE`` 를 판정한다(`rust/stock-host/src/composition/acc_inputs.rs`). 이 job 은 조건을 판정하지
않는다 — 날짜가 붙은 사실과 원천별 완전 구간만 옮긴다.

같은 스냅샷을 분석 lake 에도 쓴다(2026-10-04, KR 하루 ~22 MB JSON 대신): ``<lake-root>/acc_inputs/market=<M>/
snapshot=<as_of>.<produced_at_ns>`` (``acc_inputs_rows.v1``, `rust/stock-analysis/src/acc_inputs.rs`, stockcore
``acc_inputs_put``). 기본 lake = ``--state-dir`` 가 ``…/state`` 일 때 그 옆 ``…/lake/analysis``. 러너가 lake 에서
읽게 바뀌기 전까지 JSON 도 계속 쓴다 — 바뀐 뒤 ``--no-json``. 지난 파일은 ``--import-json FILE…`` 로 옮긴다(원천
호출 없음, 파일은 지우지 않는다). 설치된 stockcore 에 바인딩이 없으면 lake 는 건너뛰고 로그에 남긴다.

KR (원천 → 입력):

* ① 재무 — DART 정기보고서 목록(``A``, 460일) → 회사마다 최신 정기보고서 + 직전 사업보고서(+ 최신이 분기·반기면
  전년 같은 정기보고서 — 1년 전 자본)의 ``fnlttSinglAcntAll``(연결 먼저) → TTM·대차·분기 EPS·지배주주 순이익과
  지분·리스부채 (`providers/kr/dart_statements.py`, 2026-10-21 정의).
* ② 커버리지 증거 — KIS 투자의견(``FHKST663300C0``, 200일) 날짜. 2026-10-21 정의(정민님 위임 결정): 커버리지 =
  투자의견을 낸 리포트, 그 원장이 센서스 — 조회가 성공하면 ``census`` = 조회 구간. ② 거래대금(2026-10-21 리드 결정
  [U], 옛 '기관 보유율' 대체 — 그 원천은 없었다) = 분석 lake 의 core 스크린(as-of 이하 최근 거래일, 생성 시각 ≤ 실행
  시각) 행의 ``median_turnover_krw`` 와 같은 ``sector`` 행들의 중앙값(``turnover``, 판정은 호스트 커널).
* ③ 자사주 — DART 주요사항보고(``B``, 100일)의 직접 취득 결정 + ``tsstkAqDecsn`` 목적·기간 · 내부자 — 지분공시
  (``D``)의 임원·주요주주 소유보고 날짜 · 수급 — 정본 ``investor_flows``(DAT-29, ``--canonical-lake``, 기본 =
  ``<state>/../lake/canonical``)의 외국인·기관 순매수 수량·금액(``net_value``), LIVE 시점 한 번 읽기(61일 창, 덮인 연속
  구간만) + 레코드마다 그날까지 완료 일봉 20개의 평균 거래대금(``avg_traded_value_20d``, canonical ``bars`` D1
  ``turnover`` — ③ 연속에 세는 날의 1 % 하한 분모 [U]) · 실적 발표 —
  정기보고서 제출일 + 거래소 공시(``I``)의 영업(잠정)실적 날짜(발표 전 저장한 영업이익 컨센서스 원천이 아직
  없다 — KIS 투자의견은 목표가뿐 → ``operating_income``·``operating_income_consensus`` = ``null``).
* §7-2 논지 무효화(대표님 확정 2026-09-27)의 공시 목록 — 주요사항보고(``B``)·거래소 공시(``I``)의 제목 그대로
  (날짜·제목·접수번호, 창 = 자사주와 같은 100일 ⊇ 90일). 차단 범주 판정은 호스트 커널이 한다
  (`rust/stock-strategy/src/accumulate/thesis.rs`).

KR 우선주·종류주(대표님 결정 2026-10-06 — 유니버스에서 빼지 않고 발행사 공시를 연결): DART 는 보통주 단축코드에만
붙어 위 목록에 우선주가 없다. KRX 종목기본정보 상장 이력(``<state>/symbol_master/kr_listing_history.json``,
``kr_listing_history.v1``, ``--listing-history``)의 표준코드(ISIN, ``ISU_CD``) 발행체 자리(``KR7`` 뒤 5자)가 같은 유일한
``보통주`` 가 발행사다 — 단축코드 모양으로 추정하지 않는다. 그 우선주(``주권`` · 주식종류 ≠ ``보통주``)는 발행사의
``disclosures``·``financials``·``earnings`` 를 그대로 받고(회사 단위 사실), 증권 단위인 ``flows``·``coverage``·``insider``·
``buybacks`` 는 발행사 코드를 적은 ``MISSING`` 이다. 연결 근거는 ``sources`` 의 ``krx_isin_issuer_link`` 항목(연결 표
전부 · 상장 이력 판본). 발행사가 이 스냅샷에 없거나 이력 문서가 없으면 연결하지 않는다(러너는 "모름").

US: ① SEC ``companyfacts`` · ③ 내부자 = EDGAR Form 4 제출일 · 실적 발표 = 8-K 2.02·10-Q·10-K 제출일 · ② 거래대금 =
KR 과 같은 구조(core 스크린 US 행의 ``median_dollar_volume_usd``). ② 커버리지, ③ 자사주·수급, 논지 무효화 공시 목록은
원천이 없어 ``UNSUPPORTED``(사유 = 어떤 원천이 있어야 하는가).

공시 목록은 날짜별 캐시(``<state>/acc_inputs/cache/<MARKET>/…``) — 접수가 닫힌 날은 한 번만 받는다. 재무제표·
자사주 세부도 접수번호별 캐시.

권장 일정(등록은 운영): KR = 19:30 KST(DART 접수 마감·수급 확정 뒤) · US = 06:30 ET(전날 제출분 반영, 개장 전).
호스트는 파일의 ``produced_at_ns`` + 120초 뒤에 그 스냅샷을 쓴다.

자격 이름: KR ``DART_API_KEY`` + ``KIS_QUOTE_*``(없으면 투자의견만 ``MISSING``), US ``SEC_USER_AGENT``.
종료코드: 0 쓰기 완료 · 1 사용법·자격 · 2 원천 전체 실패(쓰지 않음) · 3 쓰기 실패.
"""

from __future__ import annotations

import argparse
import contextlib
import copy
import hashlib
import json
import math
import os
import statistics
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
from ..normalize.sessions import exchange_sessions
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
from ..providers.kr.kis_acc import fetch_opinion_dates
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


def release(day: str) -> dict[str, Any]:
    """An earnings release record: no released operating income or consensus stored before it is
    carried yet (module doc) — ``null``, never 0."""
    return {"date": day, "operating_income": None, "operating_income_consensus": None}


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
    parser.add_argument(
        "--listing-history",
        help="KR 우선주 → 발행사 연결의 KRX 상장 이력(kr_listing_history.v1). "
        "기본 = <state-dir>/symbol_master/kr_listing_history.json",
    )
    parser.add_argument(
        "--lake-root",
        help="분석 lake 루트(acc_inputs 데이터셋). 기본 = --state-dir 가 `…/state` 이면 그 옆 `…/lake/analysis`, "
        "아니면 쓰지 않는다",
    )
    parser.add_argument("--no-lake", action="store_true", help="lake 에 쓰지 않는다")
    parser.add_argument(
        "--canonical-lake",
        help="수급(investor_flows)을 읽을 canonical lake. 기본 = --state-dir 가 `…/state` 이면 그 옆 `…/lake/canonical`",
    )
    parser.add_argument(
        "--analysis-lake",
        help="② 거래대금의 core 스크린을 읽을 분석 lake. 기본 = --state-dir 가 `…/state` 이면 그 옆 `…/lake/analysis`",
    )
    parser.add_argument(
        "--no-json",
        action="store_true",
        help="JSON 파일을 쓰지 않는다 — 러너가 lake 에서 읽게 바뀐 뒤(`stock_analysis::acc_inputs`)",
    )
    parser.add_argument(
        "--import-json",
        nargs="+",
        metavar="FILE",
        help="원천 호출 없이 기존 acc_inputs.v1 파일들을 lake 에 옮기고 끝낸다(파일은 그대로 둔다)",
    )
    return parser


def canonical_root_of(args: argparse.Namespace) -> Path | None:
    """`--canonical-lake`, 또는 기본 `data/state` 옆 `data/lake/canonical`(수급 = `investor_flows`, DAT-29)."""
    if args.canonical_lake:
        return Path(args.canonical_lake)
    state = Path(args.state_dir)
    return state.parent / "lake" / "canonical" if state.name == "state" else None


#: 수급 블록이 쓰는 군(`investor_flows`) — 레코드 `foreign`·`institution` = 그 군의 순매수 수량(주).
FLOW_GROUPS = ("foreign", "institution")


def read_flow_window(
    root: Path, sessions: list[str], cutoff_ns: int, tickers: list[str]
) -> dict[str, Any]:
    """`investor_flows` 의 LIVE 창(`stockcore.investor_flows_window`) — 시험이 바꿔 끼운다."""
    import stockcore

    window = getattr(stockcore, "investor_flows_window", None)
    if window is None:
        raise RuntimeError("설치된 stockcore 에 investor_flows_window 가 없다(wheel 재설치 필요)")
    return window(
        str(root), sessions, cutoff_ns, tickers=tickers, mode="LIVE", groups=list(FLOW_GROUPS)
    )


def flow_blocks(
    window: Mapping[str, Any],
    codes: Sequence[str],
    averages: Mapping[str, Mapping[str, int | None]] | None = None,
) -> dict[str, dict[str, Any]]:
    """창 → 종목마다 ``flows`` 블록(DAT-29 ②).

    레코드 = 그 종목의 가장 최근 아는 세션(행 또는 거래 없음)부터 거슬러 아는 세션이 끊기지 않는 구간(모름 = 아직 적재
    안 됐거나 그 세션을 쓴 수집이 이 종목을 묻지 않았다 — 0 이 아니다). 거래 없음(``NO_TRADE`` = 세션을 덮은 수집이 그 달
    이 종목을 추적했는데 행이 없다) → 순매수 0(KIS 응답도 그날은 0 이었다). 한 군의 원천 칸이 비면 그 세션에서 구간을
    끊는다. 품질 = 정정 revision 이 있거나 구간이 창의 마지막 세션에 닿지 않으면 DEGRADED.

    레코드 금액 = 그 군의 ``net_value``(원, 원천 칸이 비면 ``None`` — 0 이 아니다), ``avg_traded_value_20d`` =
    ``averages[종목][세션]``(:func:`traded_value_averages`, 없으면 ``None``).
    """
    averages = averages or {}
    sessions: list[str] = list(window["sessions"])
    out: dict[str, dict[str, Any]] = {}
    for code in codes:
        cells = window["cells"].get(code) or [None] * len(sessions)
        known = [i for i, cell in enumerate(cells) if cell is not None]
        if not known:
            out[code] = missing(
                "investor_flows: 창 안에 아는 세션 없음 — 적재 전(정기 수집 18:40)이거나 이 종목을 묻지 않은 수집"
            )
            continue
        end = known[-1]
        start = end
        while start > 0 and cells[start - 1] is not None:
            start -= 1
        records: list[dict[str, Any]] = []
        revised = False
        average_of = averages.get(code) or {}
        for i in range(start, end + 1):
            cell = cells[i]
            average = average_of.get(sessions[i])
            if cell == "NO_TRADE":
                records.append(
                    {
                        "date": sessions[i],
                        "foreign": 0,
                        "institution": 0,
                        "foreign_value": 0,
                        "institution_value": 0,
                        "avg_traded_value_20d": average,
                    }
                )
                continue
            groups = cell["groups"]
            foreign, institution = groups["foreign"]["net_qty"], groups["institution"]["net_qty"]
            if foreign is None or institution is None:
                records = []  # 원천이 비운 칸 — 그 앞은 이어진 구간이 아니다
                continue
            revised = revised or int(cell["revision"]) > 0
            records.append(
                {
                    "date": sessions[i],
                    "foreign": foreign,
                    "institution": institution,
                    "foreign_value": groups["foreign"].get("net_value"),
                    "institution_value": groups["institution"].get("net_value"),
                    "avg_traded_value_20d": average,
                }
            )
        if not records:
            out[code] = missing("investor_flows: 이어진 구간 없음(원천 칸이 빈 세션)")
            continue
        degraded = revised or end < len(sessions) - 1
        out[code] = feed(
            records[0]["date"], records[-1]["date"], records, "DEGRADED" if degraded else "HEALTHY"
        )
    return out


#: ③ 연속에 세는 날의 금액 하한 분모 = 그날까지 완료 일봉 이만큼의 평균 거래대금(module doc).
AVG_TURNOVER_SESSIONS = 20


def read_turnover_panel(
    root: Path, market: str, start: date, end: date, codes: list[str], known_at_ns: int
) -> dict[str, Any]:
    """canonical ``bars`` D1 의 ``turnover`` 열(`stockcore.bars_daily_panel`) — 시험이 바꿔 끼운다."""
    import stockcore

    return stockcore.bars_daily_panel(
        str(root), market, start.isoformat(), end.isoformat(), symbols=codes, known_at_ns=known_at_ns
    )


def traded_value_averages(
    panel: Mapping[str, Any], sessions: Sequence[str]
) -> dict[str, dict[str, int | None]]:
    """종목 → 세션(``YYYY-MM-DD``) → 그 세션까지(포함) 완료 일봉 :data:`AVG_TURNOVER_SESSIONS` 개의 평균 거래대금(원,
    반올림). 그 20개 중 하나라도 거래대금이 비었거나 20개가 안 되면 ``None``(0 이 아니다)."""
    out: dict[str, dict[str, int | None]] = {}
    for code, lane in (panel.get("bars") or {}).items():
        days = [f"{d[:4]}-{d[4:6]}-{d[6:8]}" for d in lane.get("days") or []]
        values = list(lane.get("turnover") or [])
        by_session: dict[str, int | None] = {}
        upto = 0
        for session in sessions:
            while upto < len(days) and days[upto] <= session:
                upto += 1
            window = values[max(0, upto - AVG_TURNOVER_SESSIONS) : upto]
            ok = len(window) == AVG_TURNOVER_SESSIONS and all(
                isinstance(v, (int, float)) and math.isfinite(v) and v >= 0 for v in window
            )
            by_session[session] = round(sum(window) / AVG_TURNOVER_SESSIONS) if ok else None
        out[str(code)] = by_session
    return out


#: ② 거래대금(2026-10-21 리드 결정 [U]) — 시장마다 core 스크린 행의 종목 중앙 거래대금 열과 통화.
TURNOVER_COLUMNS = {"KR": ("median_turnover_krw", "KRW"), "US": ("median_dollar_volume_usd", "USD")}


def read_core_screen(root: Path, market: str, as_of: date, now_ns: int) -> dict[str, Any] | None:
    """as-of 이하 거래일의 가장 최근 core 스크린 문서(생성 시각 ≤ ``now_ns``) — 시험이 바꿔 끼운다."""
    import stockcore

    days = [d for d in stockcore.core_screen_dates(str(root), market) if d <= as_of.isoformat()]
    for day in reversed(days):
        text = stockcore.core_screen_get(str(root), market, day)
        if text is None:
            continue
        doc = json.loads(text)
        try:
            made_ns = int(datetime.fromisoformat(str(doc.get("generated_at_utc"))).timestamp() * 1e9)
        except ValueError:
            continue
        if made_ns <= now_ns:
            return doc
    return None


def turnover_blocks(
    doc: Mapping[str, Any] | None, codes: Sequence[str], market: str, why_absent: str
) -> dict[str, dict[str, Any]]:
    """core 스크린 문서 → 종목마다 ② ``turnover`` 블록: 그 종목의 중앙 거래대금과 같은 ``sector`` 행들(값 있는 행)의
    중앙값. 스크린이 없거나 행·업종·값이 없으면 ``MISSING``(사유) — 판정은 호스트 커널."""
    column, currency = TURNOVER_COLUMNS[market]
    if doc is None:
        return {code: missing(why_absent) for code in codes}
    trading_date = str(doc.get("trading_date"))
    by_sector: dict[str, list[float]] = defaultdict(list)
    of: dict[str, tuple[str, Any]] = {}
    for row in doc.get("rows") or []:
        symbol = str(row.get("symbol") or "").strip()
        sector = str(row.get("sector") or "").strip()
        value = row.get(column)
        of[symbol] = (sector, value)
        if sector and isinstance(value, (int, float)) and math.isfinite(value) and value >= 0:
            by_sector[sector].append(float(value))
    medians = {sector: statistics.median(values) for sector, values in by_sector.items()}
    out: dict[str, dict[str, Any]] = {}
    for code in codes:
        if code not in of:
            out[code] = missing(
                f"core 스크린 {trading_date} 순위 행에 없음(스크린 제외 종목 — 사유는 그 스크린의 제외 사유 집계)"
            )
            continue
        sector, value = of[code]
        if not sector:
            out[code] = missing(f"core 스크린 {trading_date} 행에 업종 없음")
        elif not (isinstance(value, (int, float)) and math.isfinite(value) and value >= 0):
            out[code] = missing(f"core 스크린 {trading_date} 행에 {column} 없음")
        else:
            out[code] = present(
                "HEALTHY",
                value=round(value),
                currency=currency,
                sector=sector,
                sector_median=round(medians[sector]),
                sector_size=len(by_sector[sector]),
                trading_date=trading_date,
                source=f"core_screen_rows.{column}",
            )
    return out


def analysis_root_of(args: argparse.Namespace) -> Path | None:
    """core 스크린을 읽을 분석 lake: ``--analysis-lake``, 또는 기본 `data/state` 옆 `data/lake/analysis`."""
    if args.analysis_lake:
        return Path(args.analysis_lake)
    state = Path(args.state_dir)
    return state.parent / "lake" / "analysis" if state.name == "state" else None


def turnover_of(
    args: argparse.Namespace, market: str, as_of: date, now_ns: int, codes: Sequence[str]
) -> tuple[dict[str, dict[str, Any]], dict[str, Any]]:
    """② ``turnover`` 블록과 그 원천 항목(``sources``)."""
    root = analysis_root_of(args)
    doc: dict[str, Any] | None = None
    if root is None:
        why = "분석 lake 없음 — core 스크린을 읽지 못함(--analysis-lake)"
    else:
        try:
            doc = read_core_screen(root, market, as_of, now_ns)
            why = f"core 스크린 없음 — {as_of} 이하 거래일의 {market} 스크린이 분석 lake 에 없다"
        except (ImportError, RuntimeError, ValueError, OSError) as exc:
            why = f"core 스크린 읽기 실패: {type(exc).__name__}: {exc}"
    blocks = turnover_blocks(doc, codes, market, why)
    source = {
        "source_id": "core_screen",
        "status": "OK" if doc is not None else "MISSING",
        "detail": (
            f"{market} core 스크린 {doc.get('trading_date')} · 행 {len(doc.get('rows') or [])}"
            if doc is not None
            else why
        ),
        "complete_from": None,
        "revision": str(doc.get("generated_at_utc")) if doc is not None else None,
    }
    return blocks, source


def _averages(
    root: Path, sessions: Sequence[str], codes: list[str], now_ns: int, log: Callable[[str], None]
) -> tuple[dict[str, dict[str, int | None]], str | None]:
    """③ 금액 하한의 분모(:func:`traded_value_averages`) — D1 을 못 읽으면 빈 표(레코드 평균 ``None``)와 사유."""
    if not sessions:
        return {}, None
    first = date.fromisoformat(sessions[0]) - timedelta(days=45)
    try:
        panel = read_turnover_panel(
            root, "KR", first, date.fromisoformat(sessions[-1]), codes, now_ns
        )
    except (ImportError, RuntimeError, ValueError, OSError) as exc:
        reason = f"D1 거래대금 읽기 실패: {type(exc).__name__}: {exc}"
        log(f"[{JOB}] {reason}")
        return {}, reason
    return traded_value_averages(panel, sessions), None


def lake_root_of(args: argparse.Namespace) -> Path | None:
    """`--lake-root`, 또는 기본 `data/state` 옆 `data/lake/analysis`(테스트의 임시 state 는 lake 없음)."""
    if args.no_lake:
        return None
    if args.lake_root:
        return Path(args.lake_root)
    state = Path(args.state_dir)
    return state.parent / "lake" / "analysis" if state.name == "state" else None


def put_lake(lake_root: Path, text: str, log: Callable[[str], None]) -> bool | None:
    """스냅샷 하나를 lake 에 — True 씀/이미 있음 · None 바인딩 없음(구 wheel) · False 거부."""
    import stockcore

    put = getattr(stockcore, "acc_inputs_put", None)
    if put is None:
        log(f"[{JOB}] lake 건너뜀 — 설치된 stockcore 에 acc_inputs_put 이 없다(wheel 재설치 필요)")
        return None
    try:
        report = put(str(lake_root), text)
    except (ValueError, RuntimeError, OSError) as exc:
        log(f"[{JOB}] lake 거부 {lake_root}: {type(exc).__name__}: {exc}")
        return False
    log(
        f"[{JOB}] lake {report['partition']} rows={report['rows']} "
        f"generation={report['generation']} added={report['added']}"
    )
    return True


def import_json(
    args: argparse.Namespace, lake_root: Path | None, log: Callable[[str], None]
) -> int:
    """`--import-json`: 지난 스냅샷 파일들을 lake 에 옮긴다(읽기만, 지우지 않는다)."""
    if lake_root is None:
        log(f"[{JOB}] --import-json 에는 lake 가 필요하다(--lake-root)")
        return EXIT_USAGE
    worst = EXIT_OK
    for name in args.import_json:
        path = Path(name)
        try:
            text = path.read_text(encoding="utf-8")
            doc = json.loads(text)
        except (OSError, ValueError) as exc:
            log(f"[{JOB}] 읽지 못했다 {path}: {type(exc).__name__}")
            worst = EXIT_WRITE
            continue
        if not isinstance(doc, dict) or doc.get("market") != args.market:
            log(f"[{JOB}] {path}: {args.market} 스냅샷이 아니다 — 건너뜀")
            worst = EXIT_WRITE
            continue
        written = put_lake(lake_root, text, log)
        if written is None:
            return EXIT_WRITE
        if not written:
            worst = EXIT_WRITE
    return worst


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

LINK_SOURCE = "krx_isin_issuer_link"
#: Company-level facts a preferred shares with its issuer (the issuer's filings, statements, releases).
ISSUER_BLOCKS = ("disclosures", "financials", "earnings")
#: Per-security inputs: the issuer's values are not the preferred's (its own flows, coverage, the class a
#: buyback or an insider report concerns).
SECURITY_BLOCKS = ("flows", "coverage", "insider", "buybacks")
LISTING_HISTORY_SCHEMA = "kr_listing_history.v1"


def issuer_links(
    doc: Any, as_of: date
) -> tuple[dict[str, str], dict[str, str], str | None, str | None]:
    """KRX 상장 이력 → (우선주 → 발행사 보통주, 연결 못 한 우선주 → 사유, 기준 표본일, 판본).

    기준 = ``as_of`` 이전 마지막 표본일에 상장 구간(처음~마지막 표본)이 걸친 행. 우선주 = 증권구분 ``주권`` 이고
    주식종류가 ``보통주`` 가 아닌 행. 발행사 = 같은 표준코드 앞 8자(``KR7`` + 발행체 5자)의 ``보통주`` 행이 정확히
    하나일 때 그 단축코드. 문서가 아니면 ``ValueError``.
    """
    if not isinstance(doc, dict) or doc.get("schema_version") != LISTING_HISTORY_SCHEMA:
        raise ValueError(f"{LISTING_HISTORY_SCHEMA} 문서가 아니다")
    day = as_of.isoformat()
    bases = [s for s in doc.get("snapshots") or [] if isinstance(s, str) and s <= day]
    if not bases:
        raise ValueError(f"{day} 이전 표본이 없다")
    base = max(bases)
    listed: list[dict[str, Any]] = [
        row
        for row in doc.get("observations") or []
        if isinstance(row, dict)
        and isinstance(row.get("isin"), str)
        and len(row["isin"]) == 12
        and isinstance(row.get("symbol"), str)
        and str(row.get("first_snapshot") or "9999") <= base <= str(row.get("last_snapshot") or "")
    ]
    commons: dict[str, list[str]] = defaultdict(list)
    for row in listed:
        if row.get("security_group") == "주권" and row.get("share_kind") == "보통주":
            commons[row["isin"][:8]].append(row["symbol"])
    links: dict[str, str] = {}
    unlinked: dict[str, str] = {}
    for row in listed:
        kind = row.get("share_kind")
        if row.get("security_group") != "주권" or not kind or kind == "보통주":
            continue
        found = sorted(set(commons.get(row["isin"][:8], [])))
        if len(found) == 1:
            links[row["symbol"]] = found[0]
        else:
            unlinked[row["symbol"]] = f"표준코드 발행체 {row['isin'][3:8]} 의 보통주 {len(found)}개"
    revision = doc.get("source_revision")
    return links, unlinked, base, revision if isinstance(revision, str) else None


def link_preferred(
    instruments: dict[str, dict[str, Any]],
    links: Mapping[str, str],
    wanted: set[str] | None,
) -> tuple[dict[str, str], dict[str, str]]:
    """발행사가 이 스냅샷에 있는 우선주에 발행사의 회사 단위 입력을 붙인다(module doc). 이미 있는 종목은 건드리지
    않는다. → (붙인 것, 발행사가 스냅샷에 없는 것)."""
    attached: dict[str, str] = {}
    absent: dict[str, str] = {}
    for preferred, issuer in sorted(links.items()):
        if preferred in instruments or (wanted is not None and preferred not in wanted):
            continue
        source = instruments.get(issuer)
        if source is None:
            absent[preferred] = issuer
            continue
        entry: dict[str, Any] = {
            block: copy.deepcopy(source[block]) for block in ISSUER_BLOCKS if block in source
        }
        for block in SECURITY_BLOCKS:
            entry[block] = missing(
                f"우선주·종류주 — 발행사 {issuer} 의 공시·재무·실적만 연결({LINK_SOURCE}), "
                "이 입력은 증권 단위라 발행사 값을 쓰지 않는다"
            )
        instruments[preferred] = entry
        attached[preferred] = issuer
    return attached, absent


def _link_source(
    path: Path,
    as_of: date,
    instruments: dict[str, dict[str, Any]],
    wanted: set[str] | None,
) -> dict[str, Any]:
    """우선주 연결을 하고 그 근거를 ``sources`` 항목 하나로 — 문서가 없으면 연결 0 · ``MISSING``."""
    entry: dict[str, Any] = {"source_id": LINK_SOURCE, "complete_from": None, "revision": None}
    doc = read_json(path)
    if doc is None:
        return {
            **entry,
            "status": "MISSING",
            "detail": f"KRX 상장 이력을 읽지 못했다({path.name}) — 우선주 연결 0",
        }
    try:
        links, unlinked, base, revision = issuer_links(doc, as_of)
    except ValueError as exc:
        return {
            **entry,
            "status": "MISSING",
            "detail": f"KRX 상장 이력({path.name}): {exc} — 우선주 연결 0",
        }
    unlinked = {
        code: why
        for code, why in unlinked.items()
        if code not in instruments and (wanted is None or code in wanted)
    }
    attached, absent = link_preferred(instruments, links, wanted)
    pairs = " ".join(f"{p}<{i}" for p, i in sorted(attached.items()))
    # The screen shows `detail` (one short count line); the lists go to the job log only.
    detail = (
        f"우선주 연결 {len(attached)} · 발행사 미확인 {len(absent)}"
        f" · 발행사 보통주 불명 {len(unlinked)} (KRX 표본 {base})"
    )
    return {
        **entry,
        "status": "PARTIAL" if absent or unlinked else "OK",
        "detail": detail,
        "revision": revision,
        "_log": (
            f"발행사 스냅샷에 없음 {sorted(absent)} · 발행사 보통주 불명 {sorted(unlinked)}"
            f" · 우선주<발행사 {pairs}"
        ),
    }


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
    sessions: Sessions = exchange_sessions,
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
    wanted: set[str] | None = None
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
    failures: dict[str, int] = defaultdict(int)
    # ③ flows: the canonical investor_flows dataset (DAT-29 ②), one LIVE read for every code.
    flow_root = canonical_root_of(args)
    flow_sessions = [
        day.isoformat() for day, _close in sessions("KR", as_of - timedelta(days=FLOW_DAYS), as_of)
    ]
    flow_partitions: list[Any] = []
    if flow_root is None:
        flows_of: dict[str, dict[str, Any]] = {
            code: missing("canonical lake 없음 — investor_flows 를 읽지 못함") for code in codes
        }
        flow_reason: str | None = "canonical lake 없음"
    else:
        try:
            window = read_flow_window(flow_root, flow_sessions, now_ns(), list(codes))
            averages, average_reason = _averages(flow_root, flow_sessions, list(codes), now_ns(), log)
            flows_of = flow_blocks(window, codes, averages)
            flow_partitions = list(window.get("partitions") or [])
            flow_reason = None
            if average_reason:
                failures["turnover_avg"] = len(codes)
        except (RuntimeError, ValueError, OSError) as exc:
            flows_of = {code: missing(f"investor_flows 읽기 실패: {exc}") for code in codes}
            flow_reason = f"investor_flows 읽기 실패: {type(exc).__name__}"
            failures["flows"] = len(codes)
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
                year_ago = None
                if code_r != REPRT_ANNUAL:
                    same = [r for r in reports if r[4] == code_r and r[0] == year - 1]
                    if same:
                        y = max(same)
                        year_ago = fetch_report(
                            dart,
                            corp_of[code],
                            y[3],
                            y[0],
                            code_r,
                            statements.get,
                            statements.put,
                        )
                entry["financials"] = financials_input(
                    latest,
                    annual,
                    period_end=period_end_of(year, month),
                    available_date=filed,
                    filings=[rcept],
                    year_ago=year_ago,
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
        entry["earnings"] = feed(*span, [release(day) for day in sorted(releases)])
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
        # ③ flows (investor_flows, read above) and ② coverage (KIS).
        entry["flows"] = flows_of[code]
        if kis is None:
            entry["coverage"] = missing(kis_reason or "KIS 시세 키 없음")
        else:
            try:
                start = as_of - timedelta(days=COVERAGE_DAYS)
                dates = fetch_opinion_dates(kis, code, start, as_of)
                # The opinion ledger is the coverage census over the span it answered (module doc).
                entry["coverage"] = present(
                    "HEALTHY",
                    report_dates=dates,
                    census={
                        "complete_from": start.isoformat(),
                        "complete_through": as_of.isoformat(),
                    },
                    sources=["kis_invest_opinion"],
                )
            except ProviderError as exc:
                failures["kis_opinion"] += 1
                entry["coverage"] = missing(f"투자의견 조회 실패: {exc}")
        instruments[code] = entry
    # Preferred and class shares: the issuer's company-level inputs (module doc).
    listing_history = (
        Path(args.listing_history)
        if args.listing_history
        else state_dir / "symbol_master" / "kr_listing_history.json"
    )
    link = _link_source(listing_history, as_of, instruments, wanted)
    link_lists = link.pop("_log", None)
    # ② turnover is a security's own (a preferred share's too): every listed code, after the link.
    turnover, turnover_source = turnover_of(args, "KR", as_of, now_ns(), sorted(instruments))
    for code, block in turnover.items():
        instruments[code]["turnover"] = block
    log(
        f"[{JOB}] KR 종목 {len(codes)} · DART 호출 {dart.calls} · 실패 {dict(failures)}"
        + (f" · {kis_reason}" if kis_reason else "")
        + f" · 우선주 연결({listing_history}) {link['status']} {link['detail']}"
    )
    if link_lists:
        log(f"[{JOB}] 우선주 연결 상세 — {link_lists}")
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
            "source_id": "investor_flows",
            "status": "MISSING" if flow_reason else "OK",
            "detail": flow_reason
            or f"canonical investor_flows LIVE · 파티션 {[name for name, _gen in flow_partitions]}"
            + (" · 20거래일 평균 거래대금 읽기 실패" if failures["turnover_avg"] else ""),
            "complete_from": flow_sessions[0] if flow_sessions else None,
            "revision": _digest([f"{name}@{gen}" for name, gen in flow_partitions])
            if flow_partitions
            else None,
        },
        {
            "source_id": "kis_invest_opinion",
            "status": "MISSING"
            if kis is None
            else ("PARTIAL" if failures["kis_opinion"] else "OK"),
            "detail": kis_reason or f"투자의견 실패 {failures['kis_opinion']}",
            "complete_from": None,
            "revision": None,
        },
        link,
        turnover_source,
    ]
    return sources, {}, instruments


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
    turnover, turnover_source = turnover_of(
        args, "US", as_of, now_ns(), [m.instrument_id for m in members]
    )
    for member in members:
        known = tickers.get(sec_symbol(member.symbol))
        if known is None:
            unmapped.append(member.symbol)
            reason = "SEC 티커표에 CIK 없음"
            instruments[member.instrument_id] = {
                "financials": missing(reason),
                "insider": missing(reason),
                "earnings": missing(reason),
                "turnover": turnover[member.instrument_id],
            }
            continue
        cik, _ = known
        entry: dict[str, Any] = {"turnover": turnover[member.instrument_id]}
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
            entry["earnings"] = feed(*span, [release(day) for day in releases])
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
        turnover_source,
    ]
    defaults = {
        "coverage": unsupported(
            "미장 증권사 리포트 센서스 원천 없음 — 애널리스트 커버리지 수(예: 유료 컨센서스·Finnhub 추천 추이)가 있어야 한다"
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
    lake_root = lake_root_of(args)
    if args.import_json:
        return import_json(args, lake_root, log)
    if args.no_json and lake_root is None:
        log(f"[{JOB}] --no-json 이면 lake 가 있어야 한다(--lake-root)")
        return EXIT_USAGE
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
            try:
                sources, defaults, instruments = (
                    run_kr(args, env, http, state_dir, as_of, now_ns, log, sessions)
                    if args.market == "KR"
                    else run_us(args, env, http, state_dir, as_of, now_ns, log)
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
        code = EXIT_OK
        if lake_root is not None:
            written = put_lake(lake_root, json.dumps(doc, ensure_ascii=False), log)
            if written is False or (written is None and args.no_json):
                code = EXIT_WRITE
        if not args.no_json:
            out = out_dir / file_name(as_of.isoformat(), produced)
            try:
                atomic_write_json(out, doc)
            except OSError as exc:
                log(f"[{JOB}] 쓰기 실패 {out}: {type(exc).__name__}")
                return EXIT_WRITE
            log(f"[{JOB}] {args.market} as_of {as_of} · 종목 {len(instruments)} → {out}")
        return code


if __name__ == "__main__":
    sys.exit(main())
