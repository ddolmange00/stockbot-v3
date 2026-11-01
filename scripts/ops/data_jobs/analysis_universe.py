#!/usr/bin/env python3
"""전 종목 1단 분석(analysis_universe) — 구 데스크 재고 + 일괄 원천 → SQLite 스테이징 → Rust 적재·계산(lake Parquet).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\data_jobs\\analysis_universe.py --market KR|US
        [--data-root data] [--env-file env\\trade.env] [--compute-bin C:\\stock\\bin\\stock-analysis.exe]
        [--no-compute] [--no-network] [--dart-max-calls 1500] [--sec-limit 600] [--sec-symbols A,B]
        [--us-reference nasdaq|open]   (US 업종·시총: NASDAQ 스크리너(기본) | SEC SIC·SEC 주식수 × KIS 종가, T4.12)

왜(대표님 2026-09-27): 종목분석 정본이 KR 682 · US 136 뿐이었다. 심층 분석(`company_analysis`)은 종목당 외부 호출
수십 번이라 9,000 종목에 돌릴 수 없고(OpenDART 일 20,000건 · Finnhub 분당 60건), 1단은 종목 수에 비례해 호출이
늘지 않는 원천과 이미 받아 둔 재고로 전 종목을 채운다. 계산은 Rust(`rust/stock-analysis`)가 lake 에서 한 번에 한다.

한 실행(한 시장):

1. **재고 먼저**(읽기만, 원본 수정 0) — KR: KIS 업종 마스터(``state/kis_sector_master.json``+이름) · KIS 밸류 마스터
   (``state/kis_value_master.json``) · DART 고유번호 캐시 · 구 데스크 OpenDART 전체 재무제표 캐시
   (분석 lake ``provider_cache`` 의 ``financial_*``, 옛 ``observe/dart_analysis_cache/financial_*``). US: NASDAQ 명부(``state/us_universe_master.json``) · 스크리너 캐시 ·
   SEC CIK 맵 · SEC compact 재무(``us/observe/sec_facts``) · 심층 분석 정본의 SEC 재무 기간.
2. **부족분만 일괄 원천** — KR: KRX Open API 일별(유가·코스닥 2콜 = 전 종목 상장주식수·시가총액) · OpenDART 다중회사
   주요계정(``fnlttMultiAcnt``, 1콜 = 100사, 보고서 슬롯마다 ~28콜; 재무제표 캐시가 없는 보고서만 쓴다). US: SEC
   companyfacts(종목당 1콜 · 10 req/s 공용 스로틀) — 처음 보는 종목 · EDGAR 일별 색인에 새 10-K/10-Q/20-F/40-F 가 뜬
   종목 · 연간 깊이가 ``ANNUAL_YEARS`` 보다 얕게 받은 종목 · 30일 넘은 종목 순, 실행당 ``--sec-limit`` 까지(이어 하기).
3. SQLite 스테이징(``state/analysis_universe/<M>.sqlite``) 교체 → ``stock-analysis run --market <M>`` 이 lake
   (``lake/analysis``)에 적재(``instrument_reference.v1``·``fundamental_periods.v1``)하고 전 종목을 계산해
   ``analysis_universe.v1``·``analysis_evaluations.v1`` 을 쓴다. JSON 파일은 새로 쓰지 않는다.

재실행 무변화: 같은 입력이면 lake 에 새 세대가 생기지 않는다(적재 = 키·값 비교, 계산 = 내용 해시 비교).
판단 권한 0 · 주문·계좌 0 · 자격은 ``--env-file`` 에서 ``DART_API_KEY``·``KRX_OPENAPI_KEY`` 이름만 읽는다(값은 로그에 없음).

종료: 0 성공 · 1 사용법/입력 · 2 원천 실패(일부 결손 포함 — 다음 실행이 이어서) · 3 lake 계산/적재 실패 · 5 fenced.
US: 한 종목의 재무 계약 위반(``CompanyAnalysisContractError``)은 그 종목만 실패로 남기고(``sec_status`` FAILED +
사유 · ``run_counts`` ``sec_contract_failed``) 나머지와 계산은 이어 가며, 끝에 2 를 돌려준다(계산 실패면 3).
"""

from __future__ import annotations

import argparse
import json
import logging
import math
import subprocess
import sys
import time
from collections import Counter
from collections.abc import Callable, Mapping, Sequence
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd
from _common import (
    EXIT_FENCED,
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    JobLog,
    producer_settings,
    redact,
    run_job,
)

logging.getLogger("httpx").setLevel(logging.WARNING)  # OpenDART 키가 쿼리스트링에 있다

JOB = "analysis_universe"
EXIT_LAKE = 3
DEFAULT_COMPUTE_BIN = r"C:\stock\bin\stock-analysis.exe"
MULTI_URL = "https://opendart.fss.or.kr/api/fnlttMultiAcnt.json"
#: OpenDART 다중회사 주요계정 한 번에 넣는 회사 수(2026-09-27 실측: 100 사 요청 → 85 사 응답·status 000).
MULTI_CHUNK = 100
#: 기말 뒤 이 일수 안의 보고서 슬롯은 매일 다시 받는다(제출·정정 창). 그 밖은 30일마다.
OPEN_SLOT_DAYS = 200
#: SEC: EDGAR 일별 색인을 거슬러 읽는 최대 일수(그보다 오래 멈췄으면 나이 기준으로만 갱신).
EDGAR_INDEX_MAX_DAYS = 10
SEC_REFRESH_DAYS = 30
#: ``sec_status.reason`` of a companyfacts read that produced no period — the us-gaap-only reading
#: (before 2026-10-04) and the us-gaap + ifrs-full one. A V1 row is read again once.
SEC_NO_PERIOD_REASON_V1 = "정규화 가능한 기간 없음"
SEC_NO_PERIOD_REASON = "정규화 가능한 기간 없음(us-gaap·ifrs-full)"
#: 연간 재무 깊이(최근 사업연도 포함). 검색식 SUE(`stock_data::screen::inputs`)는 연속 연간 EPS 4개년 이상·최근 5개년까지
#: 읽고(분석 계산은 최근 3개년), 7 = 과거 시점 재생 여유 2년. KR 은 1단 슬롯(3개년) 밖의 해를 전체 재무제표 **캐시에서만**
#: 읽는다(받는 일 = `dart_annual_backfill.py`), US 는 SEC companyfacts 한 응답에 이미 들어 있다.
ANNUAL_YEARS = 7
#: ``sec_status.reason`` prefix of an instrument whose companyfacts broke the financial contract
#: (one symbol fails, the run goes on). Such rows are read again on every run until they pass.
SEC_CONTRACT_FAILED_PREFIX = "재무 계약 위반: "
SEC_FORMS = frozenset({"10-K", "10-K/A", "10-Q", "10-Q/A", "20-F", "20-F/A", "40-F", "40-F/A", "10-KT", "10-QT"})
_KST = ZoneInfo("Asia/Seoul")
_ET = ZoneInfo("America/New_York")


class DartLimitReached(RuntimeError):
    """OpenDART 가 사용 한도(status 020)를 알렸다 — 오늘은 더 부르지 않는다."""


def _us_reference_default() -> str:
    from stockbot.markets.us.sources.us_open_reference import US_REFERENCE

    return US_REFERENCE


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", default=None, help="DART_API_KEY · KRX_OPENAPI_KEY 이름만 읽는다")
    parser.add_argument("--compute-bin", default=DEFAULT_COMPUTE_BIN)
    parser.add_argument("--no-compute", action="store_true", help="스테이징까지만(Rust 적재·계산 생략)")
    parser.add_argument("--no-network", action="store_true", help="재고만(일괄 원천 호출 0)")
    parser.add_argument("--dart-max-calls", type=int, default=1500, help="이번 실행 OpenDART 호출 상한")
    parser.add_argument("--sec-limit", type=int, default=600, help="이번 실행 SEC companyfacts 호출 상한")
    parser.add_argument("--sec-symbols", default="", help="SEC 를 먼저 받을 종목(쉼표) — 격리 검증용")
    parser.add_argument("--months", type=int, default=26, help="계산이 읽는 D1 개월 수")
    parser.add_argument(
        "--us-reference", choices=("nasdaq", "open"), default=_us_reference_default(),
        help="US 업종·시총 원천(T4.12): nasdaq = NASDAQ 스크리너(약관 C6 금지) · open = SEC SIC·SEC 주식수 × KIS 종가 "
        "(us_open_reference, 스크리너 호출 0). 기본 = us_open_reference.US_REFERENCE(전환 커밋이 바꾼다 — "
        "scripts/ops/us_reference_parity.py --gate 통과 뒤)",
    )
    return parser


def _utc_ns(text: str | None) -> int | None:
    if not text:
        return None
    try:
        moment = datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    if moment.tzinfo is None:
        return None
    return int(moment.timestamp() * 1_000_000_000)


def _number(value: object) -> float | None:
    try:
        number = float(str(value).replace(",", "").replace("$", "").strip())
    except (TypeError, ValueError):
        return None
    return number if math.isfinite(number) else None


# ── lake 의 최근 종목(가격만 있는 종목도 1단 대상) ─────────────────────────────


def lake_recent_instruments(lake_root: Path, market: str, today: date) -> set[str]:
    """최근 두 달 D1 파티션에 봉이 있는 종목(기준지수 행 포함 — 호출부가 거른다).

    종목 열만 Rust 에서 읽는다(``stockcore.bars_instruments`` — 두 달치 행을 dict 로 만들지 않는다, 리드 46 2026-10-13
    메모리 인벤토리 #8a). 커밋이 없는 달은 빈 집합이다. 옛 읽기(``lake_read_bars``)와 다른 점 하나: 격리된 파일이 있는 달은
    통째로 건너뛴다(옛 읽기는 검증된 파일의 행만 셌다 — ``bars_instruments`` 는 격리를 거부하고, 그 거부를 여기서 건너뛴다).
    """
    try:
        import stockcore
    except ImportError:
        return set()
    found: set[str] = set()
    for first in (today.replace(day=1), (today.replace(day=1) - timedelta(days=1)).replace(day=1)):
        try:
            found |= stockcore.bars_instruments(str(lake_root), market, "D1", first.isoformat())
        except (RuntimeError, ValueError, OSError):
            continue
    return found


# ── KR ────────────────────────────────────────────────────────────────────────


def dart_slots(today: date) -> list[tuple[int, str, date]]:
    """이 실행이 볼 보고서 슬롯 — 사업보고서 3개년 + 기말이 지난 최근 분기·반기 8개(심층 분석과 같은 깊이)."""
    slots = [(year, "11011", date(year, 12, 31)) for year in (today.year - 1, today.year - 2, today.year - 3)]
    quarterly: list[tuple[int, str, date]] = []
    for year in (today.year, today.year - 1, today.year - 2):
        for code, month, day in (("11014", 9, 30), ("11012", 6, 30), ("11013", 3, 31)):
            end = date(year, month, day)
            if end < today:
                quarterly.append((year, code, end))
    return slots + quarterly[:8]


def history_slots(today: date, annual_years: int = ANNUAL_YEARS) -> list[tuple[int, str, date]]:
    """:func:`dart_slots` 의 사업보고서 3개년보다 이른 해(최근 ``annual_years`` 개년까지) — 전체 재무제표 캐시만 읽는다
    (주요계정을 받지 않는다: EPS 가 없고, 이 해들은 SUE 의 EPS 를 위해 읽는다)."""
    return [(year, "11011", date(year, 12, 31)) for year in range(today.year - 4, today.year - annual_years - 1, -1)]


def slot_due(fetched_at_ns: int | None, period_end: date, now: datetime) -> bool:
    if fetched_at_ns is None:
        return True
    age = now - datetime.fromtimestamp(fetched_at_ns / 1e9, UTC)
    open_slot = (now.date() - period_end).days <= OPEN_SLOT_DAYS
    return age > (timedelta(hours=20) if open_slot else timedelta(days=30))


def fetch_multi(client: Any, api_key: str, corp_codes: Sequence[str], year: int, code: str) -> list[dict[str, Any]]:
    """OpenDART ``fnlttMultiAcnt`` 1콜. 013 = 데이터 없음(빈 목록) · 020 = 한도 → :class:`DartLimitReached`."""
    try:
        response = client.get(
            MULTI_URL,
            params={"crtfc_key": api_key, "corp_code": ",".join(corp_codes), "bsns_year": str(year), "reprt_code": code},
            timeout=60.0,
        )
    except Exception as exc:  # httpx 예외 문자열에는 키가 든 URL 이 있다 — 형식 이름만
        raise RuntimeError(f"OpenDART 전송 실패({type(exc).__name__})") from None
    if response.status_code != 200:
        raise RuntimeError(f"OpenDART HTTP {response.status_code}")
    body = response.json()
    status = str(body.get("status") or "")
    if status == "013":
        return []
    if status == "020":
        raise DartLimitReached("OpenDART 사용 한도 초과(status 020)")
    if status != "000":
        raise RuntimeError(f"OpenDART status {status}")
    rows = body.get("list") or []
    return [row for row in rows if isinstance(row, dict)]


def fetch_krx_board(client: Any, api_key: str, today: date, log: Callable[[str], None]) -> tuple[str, list[dict[str, Any]]] | None:
    """KRX Open API 유가·코스닥 일별(2콜) — 오늘부터 거슬러 첫 거래일. 전 종목 상장주식수·시가총액."""
    from stockbot_io.providers.base import ProviderError
    from stockbot_io.providers.kr.krx_daily import ENDPOINTS, fetch_block

    for back in range(0, 8):
        day = today - timedelta(days=back)
        if day.weekday() >= 5:
            continue
        bas_dd = day.strftime("%Y%m%d")
        rows: list[dict[str, Any]] = []
        try:
            for endpoint in ENDPOINTS:
                payload = fetch_block(client, api_key, endpoint, {"basDd": bas_dd}, timeout_s=30.0, now_ns=time.time_ns)
                rows.extend(dict(row) for row in payload.body.get("OutBlock_1") or [])
        except ProviderError as exc:
            log(f"KRX 일별 {bas_dd} 실패 — {redact(str(exc))}")
            return None
        if rows:
            return bas_dd, rows
    return None


def store_krx_board(conn: Any, bas_dd: str, rows: Sequence[Mapping[str, Any]], fetched_at_ns: int) -> int:
    """KRX 보드 한 날(유가·코스닥 행)을 스테이징 ``krx_daily`` 에 넣는다 — 매일 작업과 시총 소급 채움(`krx_cap_backfill.py`)이 같이
    쓴다. 같은 날·같은 값을 다시 받으면 처음 받은 시각을 둔다(받은 시각이 바뀌면 lake 에 같은 사실의 새 revision 이 생긴다).
    값이 달라졌을 때만 이번 시각이 새 관측이다. 반환 = 넣은 행 수(``ISU_CD`` 없는 행은 뺀다)."""
    values = [
        (bas_dd, str(r.get("ISU_CD") or ""), r.get("ISU_NM"), r.get("MKT_NM"),
         _number(r.get("MKTCAP")), _number(r.get("LIST_SHRS")), _number(r.get("TDD_CLSPRC")), fetched_at_ns)
        for r in rows if r.get("ISU_CD")
    ]
    with conn:
        conn.executemany(
            "INSERT INTO krx_daily VALUES (?, ?, ?, ?, ?, ?, ?, ?) "
            "ON CONFLICT(bas_dd, isu_cd) DO UPDATE SET "
            "fetched_at_ns = CASE WHEN krx_daily.market_cap IS excluded.market_cap "
            "AND krx_daily.listed_shares IS excluded.listed_shares AND krx_daily.name IS excluded.name "
            "AND krx_daily.board IS excluded.board AND krx_daily.close IS excluded.close "
            "THEN krx_daily.fetched_at_ns ELSE excluded.fetched_at_ns END, "
            "name = excluded.name, board = excluded.board, market_cap = excluded.market_cap, "
            "listed_shares = excluded.listed_shares, close = excluded.close",
            values,
        )
    return len(values)


def krx_reference_rows(conn: Any, days: Sequence[str], ingested_at_ns: int) -> list[dict[str, Any]]:
    """스테이징 ``krx_daily`` 의 그날들 → ``instrument_reference`` 행(원천 ``krx_openapi_daily``, as-of = 그 보드 날,
    available_at = 받은 시각). 시총·상장주식수 0 이하 = 없음(null)."""
    from stockbot.analysis import universe_inputs as ui

    out: list[dict[str, Any]] = []
    for day in days:
        for isu, name, board, cap, shares, fetched in conn.execute(
            "SELECT isu_cd, name, board, market_cap, listed_shares, fetched_at_ns FROM krx_daily WHERE bas_dd = ? ORDER BY isu_cd",
            (day,),
        ):
            out.append(ui.reference_row(
                symbol=isu, market="KR", as_of_date=day, source_id=ui.SRC_KRX_DAILY,
                values={"name": name, "board": board, "market_cap": cap if cap and cap > 0 else None,
                        "listed_shares": shares if shares and shares > 0 else None, "currency": "KRW"},
                ingested_at_ns=ingested_at_ns, available_at_ns=fetched,
            ))
    return out


def kr_collect(
    data_root: Path,
    conn: Any,
    env: Mapping[str, str],
    log: Callable[[str], None],
    now: datetime,
    args: argparse.Namespace,
    *,
    client: Any = None,
) -> dict[str, int]:
    from stockbot.analysis import universe_inputs as ui
    from stockbot.markets.kr.sources.kis_sector_master import (
        load_cached_taxonomy,
        load_value_master_cache,
    )

    counts: dict[str, int] = {}
    state = data_root / "state"
    observe = data_root / "observe"
    cache_dir = observe / "dart_analysis_cache"
    ingested = time.time_ns()
    today = now.astimezone(_KST).date()

    taxonomy = load_cached_taxonomy(state)
    value = load_value_master_cache(state / "kis_value_master.json")
    from stockbot.shared.analysis_lake import cached_json

    corp = cached_json(cache_dir / "corp_codes.json")
    corp_map: dict[str, str] = dict((corp or {}).get("mapping") or {}) if isinstance(corp, dict) else {}
    corp_date = str((corp or {}).get("date") or "") if isinstance(corp, dict) else ""
    lake = lake_recent_instruments(data_root / "lake" / "canonical", "KR", today)
    universe = set(taxonomy.rows) if taxonomy else set()
    universe |= {code for code in lake if len(code) == 6 and code.isalnum()}
    counts.update(
        taxonomy=len(taxonomy.rows) if taxonomy else 0,
        value_master=len(value.rows) if value else 0,
        corp_map=len(corp_map),
        lake_recent=len(lake),
        universe=len(universe),
    )
    log(f"KR 재고: 업종 마스터 {counts['taxonomy']} · 밸류 마스터 {counts['value_master']} · DART 고유번호 {len(corp_map)}"
        f"({corp_date}) · lake 최근 {len(lake)} → 대상 {len(universe)}")

    references: list[dict[str, Any]] = []
    if taxonomy:
        fetched = _utc_ns(taxonomy.fetched_at_utc)
        for code, row in taxonomy.rows.items():
            references.append(ui.reference_row(
                symbol=code, market="KR", as_of_date=taxonomy.asof, source_id=ui.SRC_KIS_SECTOR,
                values={"name": row.name, "sector": row.sector or None, "sector_code": row.sector_code or None,
                        "board": row.market or None},
                ingested_at_ns=ingested, available_at_ns=fetched,
                quality="HEALTHY" if row.sector else "DEGRADED",
            ))
    if value:
        fetched = _utc_ns(value.fetched_at_utc)
        for code, row in value.rows.items():
            m = row.metrics
            references.append(ui.reference_row(
                symbol=code, market="KR", as_of_date=value.asof, source_id=ui.SRC_KIS_VALUE,
                values={
                    "name": row.name, "board": row.market or None, "currency": "KRW",
                    "market_cap": row.market_cap_100m * 1e8 if row.market_cap_100m is not None else None,
                    "earnings_yield": m.earnings_yield, "sales_yield": m.sales_yield,
                    "operating_yield": m.operating_yield, "book_to_price": m.book_to_price,
                    "roe_pct": m.roe_pct,
                    "book_equity": m.equity_100m * 1e8 if m.equity_100m is not None else None,
                    "fiscal_period_end": row.fiscal_period_end or None,
                    "fiscal_month": row.settle_month,
                },
                ingested_at_ns=ingested, available_at_ns=fetched,
                quality="DEGRADED" if m.blank_reasons else "HEALTHY",
            ))
    if corp_date:
        for code in sorted(universe):
            if code in corp_map:
                references.append(ui.reference_row(
                    symbol=code, market="KR", as_of_date=corp_date, source_id=ui.SRC_DART_CORP,
                    values={"issuer_code": corp_map[code]}, ingested_at_ns=ingested,
                ))

    # KRX 일별 — 전 종목 상장주식수·시가총액(2콜).
    krx_key = env.get("KRX_OPENAPI_KEY", "")
    if not args.no_network and krx_key and client is not None:
        board = fetch_krx_board(client, krx_key, today, log)
        counts["krx_calls"] = 2 if board else 0
        if board:
            bas_dd, rows = board
            store_krx_board(conn, bas_dd, rows, ingested)
            log(f"KRX 일별 {bas_dd}: {len(rows)}행")
    latest = conn.execute("SELECT MAX(bas_dd) FROM krx_daily").fetchone()[0]
    if latest:
        references.extend(krx_reference_rows(conn, [latest], ingested))
        counts["krx_rows"] = sum(1 for r in references if r["source_id"] == ui.SRC_KRX_DAILY)

    # OpenDART 다중회사 주요계정 — 슬롯마다(재무제표 캐시가 없는 보고서를 채우는 원천).
    corps = sorted({corp_map[c] for c in universe if c in corp_map})
    dart_key = env.get("DART_API_KEY", "")
    calls = 0
    slots = dart_slots(today)
    if not args.no_network and dart_key and client is not None:
        for year, code, end in slots:
            cached = ui.load_multi_slot(conn, year, code)
            if not slot_due(cached[1] if cached else None, end, now):
                continue
            chunks = [corps[i:i + MULTI_CHUNK] for i in range(0, len(corps), MULTI_CHUNK)]
            if calls + len(chunks) > args.dart_max_calls:
                log(f"OpenDART 호출 상한 {args.dart_max_calls} — {year}/{code} 부터 다음 실행")
                break
            rows: list[dict[str, Any]] = []
            try:
                for chunk in chunks:
                    rows.extend(fetch_multi(client, dart_key, chunk, year, code))
                    calls += 1
            except DartLimitReached as exc:
                log(f"{exc} — 오늘 OpenDART 중단({year}/{code} 미완)")
                break
            except RuntimeError as exc:
                log(f"OpenDART {year}/{code} 실패 — {exc}(이 슬롯은 캐시 유지)")
                continue
            ui.store_multi_slot(conn, year, code, rows, companies=len({r.get('stock_code') for r in rows}),
                                calls=len(chunks), fetched_at_ns=time.time_ns())
            log(f"OpenDART 주요계정 {year}/{code}: {len(chunks)}콜 · {len({r.get('stock_code') for r in rows})}사")
    counts["dart_calls"] = calls

    # 회사별 보고서 = 재무제표 캐시(있으면) → 없으면 주요계정.
    multi: dict[tuple[int, str], ui.MultiAccountSlot] = {}
    for year, code, _end in slots:
        cached = ui.load_multi_slot(conn, year, code)
        if cached:
            multi[(year, code)] = ui.multi_account_reports(cached[0], business_year=year, report_code=code)
    read_slots = slots + history_slots(today)
    full_reports = ui.cached_full_reports(
        cache_dir,
        [(corp_map[s], year, code) for s in sorted(universe) if s in corp_map for year, code, _end in read_slots],
    )
    period_rows: list[dict[str, Any]] = []
    full_used = multi_used = companies_with = 0
    failed_normalize: dict[str, int] = {}
    for symbol in sorted(universe):
        corp_code = corp_map.get(symbol)
        if corp_code is None:
            continue
        candidates: list[list[tuple[Any, str]]] = []
        for year, code, _end in read_slots:
            choices: list[tuple[Any, str]] = []
            full = full_reports.get((corp_code, year, code))
            if full is not None:
                choices.append((full, ui.SRC_DART_FULL))
            slot = multi.get((year, code))
            main = slot.reports.get(symbol) if slot else None
            if main is not None:
                choices.append((main, ui.SRC_DART_MULTI))
            if choices:
                candidates.append(choices)
        if not candidates:
            continue
        periods = ui.kr_periods(candidates, failures=failed_normalize)
        if not periods:
            continue
        full_used += sum(1 for _p, source, _d in periods if source == ui.SRC_DART_FULL)
        multi_used += sum(1 for _p, source, _d in periods if source == ui.SRC_DART_MULTI)
        companies_with += 1
        for period, source_id, available in periods:
            period_rows.append(ui.period_row(symbol=symbol, market="KR", period=period, source_id=source_id,
                                             available_date=available, ingested_at_ns=ingested))
    for reason, n in sorted(failed_normalize.items(), key=lambda kv: -kv[1]):
        log(f"재무 정규화 실패 {n}사 — {reason}")
    counts.update(full_reports=full_used, multi_reports=multi_used, companies_with_periods=companies_with,
                  normalize_failed=sum(failed_normalize.values()),
                  period_rows=len(period_rows), reference_rows=len(references))
    ui.replace_reference_rows(conn, "KR", references)
    ui.replace_period_rows(conn, "KR", period_rows)
    return counts


# ── US ────────────────────────────────────────────────────────────────────────


def edgar_changed_ciks(since: date, until: date, fetch: Callable[[str], bytes], log: Callable[[str], None]) -> set[int] | None:
    """EDGAR 일별 색인(form.YYYYMMDD.idx)에서 ``SEC_FORMS`` 를 낸 CIK. 색인을 못 읽은 날이 있으면 None."""
    ciks: set[int] = set()
    day = since
    while day <= until:
        if day.weekday() < 5:
            quarter = (day.month - 1) // 3 + 1
            url = f"https://www.sec.gov/Archives/edgar/daily-index/{day.year}/QTR{quarter}/form.{day:%Y%m%d}.idx"
            try:
                text = fetch(url).decode("latin-1")
            except Exception as exc:
                if "404" in str(exc):  # 휴장일 — 색인이 없다
                    day += timedelta(days=1)
                    continue
                log(f"EDGAR 색인 {day} 실패({type(exc).__name__}) — 나이 기준으로만 갱신")
                return None
            for line in text.splitlines():
                parts = line.split()
                if len(parts) < 5 or parts[0] not in SEC_FORMS:
                    continue
                digits = [p for p in parts if p.isdigit() and 3 <= len(p) <= 10]
                if digits:
                    ciks.add(int(digits[-1]))
        day += timedelta(days=1)
    return ciks


#: The tree whose ``config/`` holds the SIC → sector table and the atlas taxonomy (T4.12).
_TREE = Path(__file__).resolve().parents[3]


def open_reference_rows(
    data_root: Path,
    master_rows: Sequence[Mapping[str, Any]],
    universe: Sequence[str],
    cik_map: Mapping[str, int],
    compact_docs: Sequence[Mapping[str, Any]],
    book_rows: Sequence[Mapping[str, Any]],
    *,
    now: datetime,
    today_et: date,
    ingested_at_ns: int,
) -> tuple[list[dict[str, Any]], dict[str, float], dict[str, int]]:
    """``--us-reference open`` (T4.12): the ``sec_sic_sector`` and ``sec_shares_kis_close`` reference rows
    (``stockbot.markets.us.sources.us_open_reference``) — SEC SIC of the filer's latest ``sec_filers.v1``
    read, and the ``sec_facts.v1`` cover count (else a weighted average its NI ÷ EPS confirms) × the KIS
    close of the latest market session in the canonical lake. Returns the rows, the known caps and the
    counts by cause (``open_sector_unknown_sec_filer_not_read`` …) — a value no source states is not a row."""
    from stockbot.markets.us.sources import us_open_reference as uo

    analysis = data_root / "lake" / "analysis"
    now_ns = int(now.timestamp()) * 1_000_000_000 + now.microsecond * 1_000
    table = uo.load_sic_table(_TREE / uo.SIC_TABLE_FILE, _TREE / uo.TAXONOMY_FILE)
    cik_of = uo.cik_lookup(cik_map, universe)
    sectors = uo.sector_readings(universe, cik_of, uo.latest_filer_reads(analysis, now_ns), table)
    counts = uo.sec_facts_counts(analysis, now_ns)
    wavg = uo.wavg_from_rows(book_rows, now_ns)
    for symbol, facts in uo.wavg_from_compact_docs(compact_docs, now_ns).items():
        wavg.setdefault(symbol, []).extend(facts)
    counts.wavg = wavg
    closes = uo.kis_closes(data_root / "lake" / "canonical", now_ns)
    session = uo.latest_session(closes)
    names = {str(r.get("symbol") or "").upper(): str(r.get("name_en") or r.get("name") or "") for r in master_rows}
    caps = uo.cap_readings(universe, session, closes, counts, cik_of=cik_of, names=names) if session else {}
    rows = uo.sector_reference_rows(sectors, as_of_date=today_et.isoformat(), ingested_at_ns=ingested_at_ns)
    rows += uo.cap_reference_rows(caps, ingested_at_ns=ingested_at_ns)
    # The screener cache's readers (investor_flow, us_market_daily) read the day's values here.
    uo.write_open_cache(data_root / "us" / "observe" / "universe", sectors, caps,
                        fetched_date=today_et.strftime("%Y%m%d"), session=session, written_at=now)
    tally: Counter[str] = Counter()
    for reading in sectors.values():
        tally["open_sector_known" if reading.sector else f"open_sector_unknown_{(reading.cause or '?').split(':')[0].lower()}"] += 1
    for reading in caps.values():
        known = reading.market_cap_usd is not None
        tally["open_cap_known" if known else f"open_cap_unknown_{(reading.cause or '?').split(':')[0].lower()}"] += 1
    if not session:
        tally["open_cap_no_session"] = len(universe)
    known_caps = {s: r.market_cap_usd for s, r in caps.items() if r.market_cap_usd is not None}
    return rows, known_caps, dict(tally)


def us_collect(
    data_root: Path,
    conn: Any,
    log: Callable[[str], None],
    now: datetime,
    args: argparse.Namespace,
) -> dict[str, int]:
    from stockbot.analysis import universe_inputs as ui
    from stockbot.markets.us.sources.sec_edgar_client import (
        FLOW_SKIP_REASONS,
        SecEdgarClient,
        fetch_sec_document,
        latest_book_value_inputs,
        normalize_sec_financials_counted,
    )
    from stockbot.markets.us.sources.us_sector_provider import load_us_sectors
    from stockbot.shared.contracts.company_analysis import (
        CompanyAnalysisContractError,
        FinancialPeriod,
    )
    from stockbot.shared.utils.atomic_json import read_json_or_none

    counts: dict[str, int] = {}
    state = data_root / "state"
    us_observe = data_root / "us" / "observe"
    ingested = time.time_ns()
    today_et = now.astimezone(_ET).date()
    master = read_json_or_none(state / "us_universe_master.json")
    rows = [r for r in (master or {}).get("symbols") or [] if isinstance(r, dict) and r.get("symbol")]
    source_date = str((master or {}).get("source_date") or today_et.strftime("%Y%m%d"))
    universe = [str(r["symbol"]).upper() for r in rows]
    references: list[dict[str, Any]] = []
    # The master names its own source: the KIS-built one (T4.12) is staged under its id, never the directory's.
    master_source = ui.SRC_US_KIS_MASTER if (master or {}).get("source") == ui.SRC_US_KIS_MASTER else ui.SRC_US_MASTER
    for r in rows:
        references.append(ui.reference_row(
            symbol=str(r["symbol"]).upper(), market="US", as_of_date=source_date, source_id=master_source,
            values={"name": r.get("name"), "name_local": r.get("name_ko"), "board": r.get("exchange")},
            ingested_at_ns=ingested, available_at_ns=_utc_ns((master or {}).get("fetched_at_utc")),
        ))
    open_reference = getattr(args, "us_reference", "nasdaq") == "open"
    if open_reference:
        sectors, screener_date = None, ""  # no screener call (T4.12): the open rows come after the SEC inventory
    else:
        try:
            sectors = load_us_sectors(cache_dir=us_observe / "universe", today_yyyymmdd=today_et.strftime("%Y%m%d"))
            screener = read_json_or_none(us_observe / "universe" / "nasdaq_screener.json")
            screener_date = str((screener or {}).get("fetched_date") or today_et.strftime("%Y%m%d"))
        except Exception as exc:
            log(f"스크리너 없음({type(exc).__name__}) — 업종·시총 없이 진행")
            sectors, screener_date = None, ""
    if sectors is not None:
        for symbol in universe:
            row = sectors.rows.get(symbol)
            if row is None:
                continue
            references.append(ui.reference_row(
                symbol=symbol, market="US", as_of_date=screener_date, source_id=ui.SRC_US_SCREENER,
                values={"sector": row.sector or None, "industry": row.industry or None,
                        "market_cap": row.market_cap_usd, "currency": "USD"},
                ingested_at_ns=ingested,
            ))
    # The SEC ticker->CIK map is the client's day cache, refreshed on its first lookup of a day. This run
    # read the file directly, so nothing refreshed it: frozen at 2026-10-18 (audit 11-01), and the
    # month-window readers (stock-analysis statements US) lose it from 12-02. One SEC GET a day here;
    # a failure keeps the stored map and says so.
    if not args.no_network and args.sec_limit > 0:
        try:
            SecEdgarClient(cik_map_path=state / "us_cik_map.json", now=now).cik_for("AAPL")
        except Exception as exc:  # noqa: BLE001 - the stored map stays; the run goes on
            log(f"CIK 지도 갱신 실패({type(exc).__name__}) — 저장된 지도로 진행")
    cik_doc = read_json_or_none(state / "us_cik_map.json") or {}
    cik_map = {str(k).upper(): int(v) for k, v in (cik_doc.get("map") or {}).items() if isinstance(v, int)}
    cik_date = str(cik_doc.get("source_date") or "")

    def cik_of(symbol: str) -> int | None:
        return cik_map.get(symbol.replace(".", "-"))

    if cik_date:
        for symbol in universe:
            cik = cik_of(symbol)
            if cik is not None:
                references.append(ui.reference_row(
                    symbol=symbol, market="US", as_of_date=cik_date, source_id=ui.SRC_SEC_CIK,
                    values={"issuer_code": str(cik)}, ingested_at_ns=ingested,
                ))
    compact_dir = us_observe / "sec_facts"
    compact = 0
    compact_docs: list[dict[str, Any]] = []
    for symbol in universe:
        doc = read_json_or_none(compact_dir / f"{symbol}.json")
        if not isinstance(doc, dict) or doc.get("schema") != "us_sec_facts.v1":
            continue
        if open_reference:
            compact_docs.append(doc)
        refresh = str(doc.get("refresh_date") or "")
        references.append(ui.reference_row(
            symbol=symbol, market="US", as_of_date=refresh or source_date, source_id=ui.SRC_SEC_COMPACT,
            values={"book_equity": doc.get("total_equity"), "listed_shares": doc.get("shares_outstanding"),
                    "ttm_net_income": doc.get("ttm_net_income"), "ttm_revenue": doc.get("ttm_revenue"),
                    "fiscal_period_end": doc.get("fiscal_period_end") or None, "currency": doc.get("currency") or "USD"},
            ingested_at_ns=ingested, available_at_ns=_utc_ns(doc.get("fetched_at_utc")),
        ))
        compact += 1
    counts.update(universe=len(universe), screener=len(sectors.rows) if sectors else 0, cik=len(cik_map), sec_compact=compact)
    log(f"US 재고: 명부 {len(universe)}({source_date}) · 스크리너 {counts['screener']} · CIK {len(cik_map)} · SEC compact {compact}")
    open_caps: dict[str, float] = {}
    if open_reference:
        # Before the SEC loop: its caps order the companyfacts calls; a count this run refetches is
        # staged by the next run (the readings use the inventory the loop starts from).
        try:
            open_rows, open_caps, open_counts = open_reference_rows(
                data_root, rows, universe, cik_map, compact_docs, ui.sec_book_reference_rows(conn, ingested_at_ns=ingested),
                now=now, today_et=today_et, ingested_at_ns=ingested,
            )
        except Exception as exc:  # a missing dependency (pyarrow) or an unreadable table/lake: no rows, a cause
            log(f"open reference 실패({type(exc).__name__}: {str(exc)[:200]}) — 업종·시총 행 없음")
            open_rows, open_counts = [], {"open_reference_failed": 1}
        references.extend(open_rows)
        counts.update(open_counts)
        log("open reference: " + " · ".join(f"{k}={v}" for k, v in open_counts.items()))

    # 심층 분석 정본의 SEC 재무 기간(재고) — SEC 를 아직 받지 않은 종목의 기간으로 쓴다.
    fetched = {row[0] for row in conn.execute("SELECT symbol FROM sec_status WHERE status = 'OK'")}
    harvested = 0
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    # A bucket's documents at a time (every current US document at once is 564 MB of text).
    lake = analysis_lake_dir(data_root / "observe")
    texts = (
        item
        for bucket in range(analysis_lake.deep_buckets())
        for item in analysis_lake.deep_texts(lake, "US", bucket=bucket)
    )
    for symbol, text in texts:
        if symbol in fetched:
            continue
        try:
            doc = json.loads(text)
        except ValueError:
            continue
        if not isinstance(doc, dict):
            continue
        items = [p for p in doc.get("financial_periods") or [] if isinstance(p, dict)
                 and str(p.get("source_revision") or "").startswith("sec:")]
        if not items:
            continue
        try:
            periods = tuple(FinancialPeriod.from_dict(p) for p in items)
        except (ValueError, TypeError):
            continue
        ui.replace_period_rows(conn, "US", ui.sec_period_rows(symbol, periods, ingested_at_ns=ingested), instruments=[symbol])
        harvested += 1
    counts["deep_doc_periods"] = harvested

    # SEC companyfacts — 처음 보는 종목 · 새 제출 · 오래된 순(실행당 상한).
    calls = 0
    contract_failed: list[tuple[str, str]] = []
    flow_skipped: Counter[str] = Counter()
    if not args.no_network and args.sec_limit > 0:
        status = {row[0]: (row[1], row[2]) for row in conn.execute("SELECT symbol, fetched_at_ns, status FROM sec_status")}
        # 연간 깊이가 지금보다 얕게 받은 종목(ANNUAL_YEARS 도입 전 = 3개년) — 새 제출 다음, 나이순 앞. 실행당 상한으로 이어 간다.
        shallow_set = {row[0] for row in conn.execute(
            "SELECT symbol FROM sec_status WHERE status = 'OK' AND (annual_depth IS NULL OR annual_depth < ?)",
            (ANNUAL_YEARS,),
        )}  # fmt: skip
        watermark_row = conn.execute("SELECT value FROM run_counts WHERE run_id = 'edgar_index' AND key = 'through'").fetchone()
        through = date.fromordinal(watermark_row[0]) if watermark_row else None
        changed: set[int] | None = None
        yesterday = today_et - timedelta(days=1)
        if through is not None and (yesterday - through).days <= EDGAR_INDEX_MAX_DAYS:
            changed = edgar_changed_ciks(through + timedelta(days=1), yesterday, fetch_sec_document, log)
        if open_reference:
            caps = {s: open_caps.get(s, 0.0) for s in universe}
        else:
            caps = {s: (sectors.rows[s].market_cap_usd or 0.0) if sectors and s in sectors.rows else 0.0 for s in universe}
        forced = [s.strip().upper() for s in args.sec_symbols.split(",") if s.strip()]
        never = [s for s in universe if s not in status and cik_of(s) is not None]
        news = [s for s in universe if s in status and changed is not None and cik_of(s) in changed]
        stale_cut = time.time_ns() - SEC_REFRESH_DAYS * 86_400 * 1_000_000_000
        stale = sorted((s for s in universe if s in status and status[s][0] < stale_cut), key=lambda s: status[s][0])
        shallow = sorted((s for s in universe if s in shallow_set and cik_of(s) is not None),
                         key=lambda s: -caps.get(s, 0.0))  # fmt: skip
        # Fetched under the us-gaap-only normalizer and found nothing: read once more with ifrs-full
        # (its rows say SEC_NO_PERIOD_REASON_V1; a re-read writes SEC_NO_PERIOD_REASON).
        # A contract failure (SEC_CONTRACT_FAILED_PREFIX) is read again every run until it passes.
        us_gaap_only = {
            row[0] for row in conn.execute(
                "SELECT symbol FROM sec_status WHERE (status = 'OK' AND periods = 0 AND reason = ?) "
                "OR (status = 'FAILED' AND substr(reason, 1, ?) = ?)",
                (SEC_NO_PERIOD_REASON_V1, len(SEC_CONTRACT_FAILED_PREFIX), SEC_CONTRACT_FAILED_PREFIX),
            )
        }
        reread = sorted((s for s in universe if s in us_gaap_only), key=lambda s: -caps.get(s, 0.0))
        order = list(dict.fromkeys([
            *forced, *sorted(never, key=lambda s: -caps.get(s, 0.0)), *news, *reread, *shallow, *stale,
        ]))
        counts["sec_shallow"] = len(shallow)
        client = SecEdgarClient(cik_map_path=state / "us_cik_map.json", now=now)
        filed_before = (now.astimezone(UTC) + timedelta(days=1)).date()
        started = time.monotonic()
        for symbol in order[: args.sec_limit]:
            cik = cik_of(symbol)
            if cik is None:
                continue
            calls += 1
            facts = client.fetch_companyfacts(cik, filed_before=filed_before)
            stamp = time.time_ns()
            if facts is None:
                with conn:
                    conn.execute("INSERT OR REPLACE INTO sec_status (symbol, cik, fetched_at_ns, status, reason, periods) "
                                 "VALUES (?, ?, ?, 'FAILED', 'companyfacts 없음 또는 형식 위반', 0)", (symbol, cik, stamp))
                continue
            # IFRS filers (20-F/40-F) carry their statements under ifrs-full in the same payload —
            # periods in their reporting currency, no EPS (sec_edgar_client._IFRS_TAGS). The Rust
            # compute gates valuation on the USD price and compares sizes only within a currency.
            try:
                periods, skipped = normalize_sec_financials_counted(facts, include_ifrs=True, max_annuals=ANNUAL_YEARS)
                rows = ui.sec_period_rows(symbol, periods, ingested_at_ns=stamp)
            except CompanyAnalysisContractError as exc:
                # This instrument fails (its earlier staged periods stay as they were); the run goes on.
                reason = SEC_CONTRACT_FAILED_PREFIX + redact(str(exc))
                contract_failed.append((symbol, reason))
                log(f"SEC {symbol}(CIK {cik}) 실패 — {reason}")
                with conn:
                    conn.execute("INSERT OR REPLACE INTO sec_status (symbol, cik, fetched_at_ns, status, reason, periods) "
                                 "VALUES (?, ?, ?, 'FAILED', ?, 0)", (symbol, cik, stamp, reason))
                continue
            flow_skipped.update(skipped)
            book = latest_book_value_inputs(facts)
            ui.replace_period_rows(conn, "US", rows, instruments=[symbol])
            with conn:
                conn.execute(
                    "INSERT OR REPLACE INTO sec_status (symbol, cik, fetched_at_ns, status, reason, periods, equity, "
                    "equity_as_of, shares, shares_basis, shares_as_of, annual_depth) "
                    "VALUES (?, ?, ?, 'OK', ?, ?, ?, ?, ?, ?, ?, ?)",
                    (symbol, cik, stamp, None if periods else SEC_NO_PERIOD_REASON, len(periods),
                     book.equity if book else None, book.equity_end.isoformat() if book else None,
                     book.shares if book else None, book.shares_basis if book else None,
                     book.shares_end.isoformat() if book else None, ANNUAL_YEARS),
                )
        if changed is not None or through is None:
            with conn:
                conn.execute("INSERT OR REPLACE INTO run_counts VALUES ('edgar_index', 'US', 'through', ?)",
                             (yesterday.toordinal(),))
        counts["sec_seconds"] = int(time.monotonic() - started)
        counts["sec_backlog"] = max(len(order) - args.sec_limit, 0)
    counts["sec_calls"] = calls
    counts["sec_contract_failed"] = len(contract_failed)
    for reason in FLOW_SKIP_REASONS:
        counts[f"sec_flow_facts_skipped_{reason.lower()}"] = flow_skipped.get(reason, 0)
    if contract_failed:
        log(f"SEC 재무 계약 위반 {len(contract_failed)}종목(종목만 실패 · 다음 실행이 다시 읽는다): "
            + ", ".join(symbol for symbol, _ in contract_failed))
    # Observation date partitions remain separate from original equity/share reporting dates.
    references.extend(ui.sec_book_reference_rows(conn, ingested_at_ns=ingested))
    counts["reference_rows"] = len(references)
    counts["period_rows"] = conn.execute("SELECT COUNT(*) FROM period_rows WHERE market = 'US'").fetchone()[0]
    ui.replace_reference_rows(conn, "US", references)
    return counts


# ── compute(Rust) ─────────────────────────────────────────────────────────────


def run_compute(binary: str, market: str, data_root: Path, months: int, log: Callable[[str], None]) -> int:
    if not Path(binary).is_file():
        log(f"계산기 없음: {binary} — 스테이징까지만(리드 배포 뒤 다시)")
        return EXIT_LAKE
    started = time.monotonic()
    proc = subprocess.run(
        [binary, "run", "--market", market, "--data-root", str(data_root), "--months", str(months)],
        capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
    )
    for line in (proc.stdout + proc.stderr).splitlines():
        log(line)
    log(f"stock-analysis run exit={proc.returncode} ({time.monotonic() - started:.1f}s)")
    return EXIT_OK if proc.returncode == 0 else EXIT_LAKE


def main(argv: list[str] | None = None, *, now: datetime | None = None, client: Any = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    env: dict[str, str] = {}
    if args.env_file:
        # The repository loader (explicit path, inline comments handled) with every trading name
        # dropped; only the two names this job needs are kept from it.
        settings, missing = producer_settings(args.env_file)
        if missing:
            print(f"[{JOB}] {missing}", file=sys.stderr)
            return EXIT_USAGE
        env = {name: (settings.get(name) or "").strip() for name in ("DART_API_KEY", "KRX_OPENAPI_KEY")}

    def body(log: JobLog) -> int:
        from stockbot.analysis import universe_inputs as ui

        staging = data_root / "state" / "analysis_universe" / f"{args.market}.sqlite"
        conn = ui.open_staging(staging)
        run_id = f"{args.market}-{moment:%Y%m%dT%H%M%S}"
        started = time.monotonic()
        http = client
        owned = None
        if http is None and not args.no_network:
            import httpx

            owned = http = httpx.Client(timeout=60.0)
        try:
            if args.market == "KR":
                counts = kr_collect(data_root, conn, env, log, moment, args, client=http)
            else:
                counts = us_collect(data_root, conn, log, moment, args)
        finally:
            if owned is not None:
                owned.close()
        counts["collect_seconds"] = int(time.monotonic() - started)
        ui.record_counts(conn, run_id, args.market, counts)
        conn.close()
        log(f"{args.market} 스테이징: " + " · ".join(f"{k}={v}" for k, v in counts.items()))
        # Some instruments failed their contract: the rest is staged and computed, the exit says partial.
        partial = EXIT_PROVIDER if counts.get("sec_contract_failed", 0) or counts.get("open_reference_failed", 0) else EXIT_OK
        if args.no_compute:
            return partial
        computed = run_compute(args.compute_bin, args.market, data_root, args.months, log)
        return computed if computed != EXIT_OK else partial

    code = run_job(JOB, data_root / "state", body, lock_name=f"{JOB}-{args.market}")
    return code if code != EXIT_FENCED else EXIT_FENCED


if __name__ == "__main__":
    raise SystemExit(main())
