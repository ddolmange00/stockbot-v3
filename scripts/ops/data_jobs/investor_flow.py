#!/usr/bin/env python3
"""투자자 수급 생산자 — 국장 투자자 유형별 순매수(시장 합계 · 종목) · 미장은 FINRA 장외 공매도 거래량(별도 축).

    python scripts/ops/data_jobs/investor_flow.py --market KR --phase close    [--env-file env/trade.env]
    python scripts/ops/data_jobs/investor_flow.py --market KR --phase intraday [--env-file env/trade.env]

``--env-file`` 기본값 = ``<repo>/env/trade.env``(다른 데이터 작업과 같은 파일). 파일이 없거나 ``KIS_QUOTE_*`` 가
비어 있으면 아무것도 쓰지 않고 종료 1 + 사유 로그. 매 실행 마지막 로그 줄 = ``exit=<코드>``(예약 작업의 결과 코드는
conhost 래퍼가 0 으로 덮으므로 성공 여부는 이 줄로 본다).
    python scripts/ops/data_jobs/investor_flow.py --market US

국장(계좌 없는 시세 키 `KIS_QUOTE_*` 만 — `stockbot_io.providers.kis.KisQuoteClient`):

* ``--phase close`` — 마감 + ``--settle-minutes``(기본 150분 = 18:00 KST, KRX 투자자별 확정치 게시 뒤)가
  지난 마지막 거래일까지:
  - 시장 합계 = ``FHPTJ04040000`` 시장별 투자자매매동향(일별, 코스피 ``0001/KSP`` · 코스닥 ``1001/KSQ``,
    두 날짜 모두 끝 날 — `kis_market_investor_flow` 에 적힌 앵커 규칙). 외국인·기관·개인·기관 분해의
    순매수 **수량**과 **금액**(`kis_research_axes.parse_market_investor_daily`). 단위 = 금액 ``*_ntby_tr_pbmn``
    **백만원** · 수량 ``*_ntby_qty`` **천주**(:data:`UNIT_NOTE` 의 근거 — 2026-10-25 대조) → ``*_unit_verified: true``.
  - 끝나지 않았거나 정산 전인 날의 행은 싣지 않는다(``dropped_unsettled`` 로 센다).
  - 종목 일별은 더 받지 않는다(DAT-29 ③) — 정본 = ``investor_flows`` 데이터셋(`scripts/ops/ingest_investor_flows.py`,
    전 종목 18:40). 종목 분석·데스크·ACC 입력·업종 합산이 그 데이터셋을 읽는다. 종목 파일의 지난 ``daily`` 블록은
    지우지 않고 두며(읽는 곳 없음), 이 단계는 더 쓰지 않는다.
* ``--phase intraday`` — 정규장 안에서만: 종목별 외인·기관 **추정 가집계** ``HHPTJ04160200``
  (증권사 직원이 장중 입력한 수치의 단순 누계 — 입력 시각 외국인 09:30·11:20·13:20·14:30, 기관
  10:00·11:20·13:20·14:30, KIS 문서). 확정치가 아니다 — 파일에 그 문장을 싣고 표면도 "추정"으로 보인다.
  장 밖이면 아무것도 쓰지 않는다(종료 0, 로그 사유).

종목 집합 = Toss 계좌(보유 + 주문 원장) + 분석 정본이 있는 종목 + ``--symbols``(쉼표). ``--max-symbols`` 상한.

출력(원자 쓰기):

* ``<data-root>/observe/investor_flow/KR_market.json``(`market_investor_flow.v1`)
* ``<data-root>/observe/investor_flow/KR/<종목>.json``(`investor_flow.v1` — ``intraday_estimate``. 지난 ``daily``
  블록은 남아 있을 수 있으나 갱신하지 않는다)

미장: 투자자 유형별(외국인·기관·개인) 순매수는 **공개 원천이 없다**(거래소·FINRA 가 공표하지 않음,
13F 는 분기 보유 잔고·45일 지연 — 흐름이 아니다). 그래서 "수급"을 만들지 않는다. 대신 무료 공개 원천
FINRA Reg SHO 일별 공매도 거래량(CNMS 통합 파일 — 장외 TRF·ADF·ORF 보고분)을 **별도 축**으로 싣는다:
``<data-root>/us/observe/finra_short_volume/US_<거래일>.json``(`finra_short_volume.v1`) — 종목별
(공매도·면제·총 거래량) + 합계 + NASDAQ 스크리너 섹터별 합(당일 스크리너 캐시가 있을 때만). 마감 +
``--settle-minutes``(미장 기본 150분 — FINRA 게시 뒤) 지난 마지막 거래일, 이미 있으면 건너뜀.

권장 일정: 국장 close 18:10 KST · intraday 09:40·11:30·13:30·14:40 KST · 미장 18:40 ET(다음날 07:40 KST 전후).
"""

from __future__ import annotations

import argparse
import sys
from collections.abc import Callable, Iterable, Mapping
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "investor_flow"
MARKET_SCHEMA = "market_investor_flow.v1"
SYMBOL_SCHEMA = "investor_flow.v1"
US_SCHEMA = "finra_short_volume.v1"
MARKET_TR = "FHPTJ04040000"
MARKET_PATH = "/uapi/domestic-stock/v1/quotations/inquire-investor-daily-by-market"
ESTIMATE_TR = "HHPTJ04160200"
ESTIMATE_PATH = "/uapi/domestic-stock/v1/quotations/investor-trend-estimate"
#: board → (FID_INPUT_ISCD, FID_INPUT_ISCD_1, FID_INPUT_ISCD_2) — `kis_market_investor_flow._BOARD_PARAMS`.
BOARDS: dict[str, tuple[str, str, str]] = {
    "KOSPI": ("0001", "KSP", "0001"),
    "KOSDAQ": ("1001", "KSQ", "1001"),
}
MARKET_ROWS = 60
#: 시장 TR(FHPTJ04040000) 행의 단위 — 금액(``*_net_value`` ← ``*_ntby_tr_pbmn``) = 백만원, 수량(``*_net_qty`` ←
#: ``*_ntby_qty``) = 천주. KIS 포털 명세의 이 TR 칸 설명은 비어 있어, 같은 계열 종목 TR(FHPTJ04160001) 명세의 단위와
#: 전 종목 합 대조로 정했다(:data:`UNIT_NOTE`). 표면(`stock-host` refdata.rs)이 같은 단위를 TR 기준으로 갖고 있다.
VALUE_UNIT = "KRW_MILLION"
QTY_UNIT = "THOUSAND_SHARES"
UNIT_NOTE = (
    "금액 = 백만원 · 수량 = 천주 — KIS 종목별 투자자매매동향(일별, FHPTJ04160001) 명세의 '단위 : 백만원'·'단위 : 주'와, "
    "2026-10-15~22 KOSPI·KOSDAQ 투자자 13칸(156칸) 보드 합계 = 같은 날 전 종목 합(정본 investor_flows) 대조: "
    "금액 차 34백만원 이하(종목별 백만원 반올림) · 수량 = 종목 주식수 합 ÷ 1,000 과 모두 일치"
)
#: 국장 시세 키 파일 기본값 — ``_common.DEFAULT_ENV_FILE``(``env/trade.env``)과 같은 파일을 저장소 기준 절대
#: 경로로. 2026-09-27 전환 뒤 예약 작업이 ``--env-file`` 없이 불렀고 기본값이 비어 있어 키를 한 번도 못 읽었다.
DEFAULT_ENV_FILE = str(rd.REPO / "env" / "trade.env")
ESTIMATE_BASIS = (
    "KIS 종목별 외인기관 추정가집계(HHPTJ04160200) — 증권사 직원이 장중 입력한 수치의 단순 누계"
    "(입력 시각 외국인 09:30·11:20·13:20·14:30 · 기관 10:00·11:20·13:20·14:30, 사정에 따라 변동). 확정치 아님"
)
FINRA_BASIS = (
    "FINRA Reg SHO 일별 공매도 거래량(CNMS 통합 파일) — 장외(TRF·ADF·ORF) 보고 체결 중 공매도 표시분. "
    "거래소 체결은 빠져 있고, 공매도 잔고가 아니며, 투자자 유형별 순매수가 아니다"
)


def _row_dict(row: Any) -> dict[str, Any]:
    return row.to_dict() if hasattr(row, "to_dict") else dict(row)


# ── 국장 ────────────────────────────────────────────────────────────────────


def fetch_market(query: Any, board: str, end: str) -> list[dict[str, Any]]:
    from stockbot.markets.kr.sources.kis_research_axes import parse_market_investor_daily

    iscd, iscd1, iscd2 = BOARDS[board]
    compact = end.replace("-", "")
    payload = query.query(
        tr_id=MARKET_TR,
        path=MARKET_PATH,
        params={
            "FID_COND_MRKT_DIV_CODE": "U",
            "FID_INPUT_ISCD": iscd,
            "FID_INPUT_DATE_1": compact,
            "FID_INPUT_ISCD_1": iscd1,
            "FID_INPUT_DATE_2": compact,
            "FID_INPUT_ISCD_2": iscd2,
        },
    )
    return [_row_dict(r) for r in parse_market_investor_daily(payload)]


def parse_estimate(payload: Mapping[str, Any]) -> list[dict[str, Any]]:
    """추정 가집계 응답(``output2``) → 행. 원 순서 그대로, 수치 원값(주). 컨테이너 없으면 KeyError."""
    rows = payload.get("output2")
    if not isinstance(rows, list):
        raise KeyError("output2 가 배열이 아님(추정 가집계 응답 계약 이탈)")

    def number(value: Any) -> float | None:
        try:
            parsed = float(str(value).replace(",", "").strip())
        except (TypeError, ValueError):
            return None
        return parsed if parsed == parsed and abs(parsed) != float("inf") else None

    out = []
    for row in rows:
        if not isinstance(row, Mapping):
            continue
        entry = {
            "slot": str(row.get("bsop_hour_gb") or "").strip() or None,
            "foreign_qty": number(row.get("frgn_fake_ntby_qty")),
            "institution_qty": number(row.get("orgn_fake_ntby_qty")),
            "sum_qty": number(row.get("sum_fake_ntby_qty")),
        }
        if entry["foreign_qty"] is None and entry["institution_qty"] is None and entry["sum_qty"] is None:
            continue
        out.append(entry)
    return out


def kr_symbols(
    data_root: Path, explicit: Iterable[str], cap: int, held: rd.TossHoldings | None = None
) -> tuple[list[str], int]:
    """(대상 종목, 상한으로 빠진 수). 순서 = 계좌 종목 → ``--symbols`` → 분석 정본(코드 순) — 상한이 걸려도
    계좌 종목은 빠지지 않는다. 빠진 수는 호출자가 로그에 남긴다(조용히 자르지 않는다). 계좌가 NOT_READY 면
    계좌 종목 없이 나머지로 간다(호출자가 사유를 로그에 남긴다)."""
    def valid(code: str) -> bool:
        return code.isalnum() and len(code) == 6

    held = held if held is not None else rd.held_symbols(data_root)
    ordered: list[str] = []
    for group in (
        sorted(held.symbols["KR"]),
        [s.strip() for s in explicit if s.strip()],
        sorted(rd.analysed_symbols(data_root, "KR")),
    ):
        ordered.extend(code for code in group if valid(code) and code not in ordered)
    return ordered[:cap], max(0, len(ordered) - cap)


def _symbol_path(data_root: Path, symbol: str) -> Path:
    return data_root / "observe" / "investor_flow" / "KR" / f"{symbol}.json"


def _merge_symbol(data_root: Path, symbol: str, now: datetime, **blocks: Any) -> None:
    path = _symbol_path(data_root, symbol)
    old = rd.read_json(path)
    doc = old if isinstance(old, dict) and old.get("schema") == SYMBOL_SCHEMA else {}
    doc.update({"schema": SYMBOL_SCHEMA, "market": "KR", "symbol": symbol, "generated_at_utc": rd.utc_iso(now)})
    for key, value in blocks.items():
        doc[key] = value
    for key in ("daily", "daily_blank_reason", "intraday_estimate", "intraday_blank_reason"):
        doc.setdefault(key, None)
    rd.write_json(path, doc)


def run_kr_close(
    data_root: Path, query: Any, now: datetime, settle_minutes: int,
    log: Callable[[str], None],
) -> int:
    sessions = rd.completed_sessions("KR", now, settle_minutes=settle_minutes)
    if not sessions:
        log("창 안에 정산된 거래일이 없다 — 할 일 없음")
        return rd.EXIT_OK
    through = sessions[-1][0]
    failures = 0
    boards = []
    for board in BOARDS:
        try:
            rows = fetch_market(query, board, through)
            dropped = sum(1 for r in rows if r["date"] > through)
            rows = [r for r in rows if r["date"] <= through][-MARKET_ROWS:]
            boards.append({
                "board": board, "source": MARKET_TR, "through_session": through,
                "rows": rows, "dropped_unsettled": dropped,
                "blank_reason": None if rows else "KIS 응답에 이 기간 행 없음(휴장 구간?)",
            })
        except Exception as exc:
            failures += 1
            boards.append({
                "board": board, "source": MARKET_TR, "through_session": through, "rows": [],
                "dropped_unsettled": 0, "blank_reason": f"조회 실패 {type(exc).__name__}: {str(exc)[:160]}",
            })
    market_doc = {
        "schema": MARKET_SCHEMA,
        "market": "KR",
        "generated_at_utc": rd.utc_iso(now),
        "through_session": through,
        "settle_minutes": settle_minutes,
        "qty_unit": QTY_UNIT,
        "qty_unit_verified": True,
        "value_unit": VALUE_UNIT,
        "value_unit_verified": True,
        "unit_note": UNIT_NOTE,
        "boards": boards,
    }
    rd.write_json(data_root / "observe" / "investor_flow" / "KR_market.json", market_doc)
    log(f"시장 합계 through={through} " + ", ".join(f"{b['board']}={len(b['rows'])}" for b in boards))

    if failures and failures >= len(BOARDS):
        return rd.EXIT_SOURCE
    return rd.EXIT_PARTIAL if failures else rd.EXIT_OK


def run_kr_intraday(
    data_root: Path, client_get: Callable[..., Mapping[str, Any]], symbols: list[str],
    now: datetime, log: Callable[[str], None],
) -> int:
    session = rd.session_now("KR", now)
    if session is None:
        log("정규장 밖 — 추정 가집계를 받지 않는다")
        return rd.EXIT_OK
    failures = 0
    for symbol in symbols:
        try:
            payload = client_get(ESTIMATE_PATH, ESTIMATE_TR, {"MKSC_SHRN_ISCD": symbol})
            rows = parse_estimate(payload)
            block = {
                "session_date": session[0],
                "observed_at_utc": rd.utc_iso(now),
                "source": ESTIMATE_TR,
                "basis": ESTIMATE_BASIS,
                "qty_unit": "SHARES",
                "rows": rows,
            }
            _merge_symbol(
                data_root, symbol, now, intraday_estimate=block if rows else None,
                intraday_blank_reason=None if rows else "아직 입력된 가집계 없음(첫 입력 외국인 09:30 · 기관 10:00)",
            )
        except Exception as exc:
            failures += 1
            log(f"{symbol} 가집계 실패 {type(exc).__name__}: {str(exc)[:120]}")
    log(f"가집계 종목 {len(symbols)} · 실패 {failures}")
    if symbols and failures == len(symbols):
        return rd.EXIT_SOURCE
    return rd.EXIT_PARTIAL if failures else rd.EXIT_OK


# ── 미장 ────────────────────────────────────────────────────────────────────


def _us_universe(
    data_root: Path,
    runner_universe: Callable[[], tuple[str | None, list[str]]],
    held: rd.TossHoldings | None = None,
) -> set[str]:
    """Toss 계좌 미장 종목(NOT_READY 면 없음 — 호출자가 사유를 남긴다) + 검색 유니버스 마스터 + 러너 미장 유니버스."""
    held = held if held is not None else rd.held_symbols(data_root)
    out = set(held.symbols["US"])
    master = rd.read_json(data_root / "state" / "us_universe_master.json")
    if isinstance(master, dict):
        out |= {str(r.get("symbol")).upper() for r in master.get("symbols") or [] if isinstance(r, dict) and r.get("symbol")}
    out |= set(runner_universe()[1])
    return out


def _screener_sectors(
    data_root: Path, now: datetime, open_reference: bool = False
) -> tuple[dict[str, str] | None, str | None, str | None]:
    from stockbot.markets.us.sources.us_sector_provider import load_us_sectors

    if open_reference:  # T4.12: the day's SEC SIC sectors (analysis_universe --us-reference open)
        from zoneinfo import ZoneInfo

        from stockbot.markets.us.sources.us_open_reference import (
            OPEN_CACHE_FILE,
            load_open_us_sectors,
        )

        today = now.astimezone(ZoneInfo("America/New_York")).strftime("%Y%m%d")
        try:
            sector_map = load_open_us_sectors(data_root / "us" / "observe" / "universe", today_yyyymmdd=today)
        except Exception as exc:
            return None, None, f"SEC SIC 섹터 당일 캐시 없음({OPEN_CACHE_FILE}) — 섹터별 합 생략({type(exc).__name__})"
        return {s: r.sector for s, r in sector_map.rows.items() if r.sector}, f"{OPEN_CACHE_FILE}(당일 캐시)", None

    def no_new_call(url: str) -> str:
        raise OSError("당일 스크리너 캐시 없음 — 새 콜 금지")

    try:
        sector_map = load_us_sectors(
            cache_dir=data_root / "us" / "observe" / "universe",
            http_get=no_new_call,
            today_yyyymmdd=now.astimezone(UTC).strftime("%Y%m%d"),
        )
    except Exception as exc:
        return None, None, f"NASDAQ 스크리너 당일 캐시 없음 — 섹터별 합 생략({type(exc).__name__})"
    sectors = {s: r.sector for s, r in sector_map.rows.items() if r.sector}
    return sectors, "nasdaq_screener.json(당일 캐시)", None


def build_us_document(
    rows: Mapping[str, Any], trade_date: str, wanted: set[str],
    sectors: Mapping[str, str] | None, sector_source: str | None, sector_reason: str | None,
    now: datetime,
) -> dict[str, Any]:
    kept = {s: r for s, r in rows.items() if s in wanted}
    short = sum(r.short_volume for r in kept.values())
    total = sum(r.total_volume for r in kept.values())
    by_sector: dict[str, list[float]] = {}
    if sectors is not None:
        for symbol, row in kept.items():
            label = sectors.get(symbol)
            if not label:
                continue
            acc = by_sector.setdefault(label, [0, 0.0, 0.0])
            acc[0] += 1
            acc[1] += row.short_volume
            acc[2] += row.total_volume
    return {
        "schema": US_SCHEMA,
        "market": "US",
        "trade_date": trade_date,
        "generated_at_utc": rd.utc_iso(now),
        "source": "FINRA Reg SHO daily short sale volume — CNMSshvol<날짜>.txt",
        "basis": FINRA_BASIS,
        "columns": ["short_volume", "short_exempt_volume", "total_volume"],
        "rows": {s: [r.short_volume, r.short_exempt_volume, r.total_volume] for s, r in sorted(kept.items())},
        "totals": {
            "symbols": len(kept),
            "short_volume": short,
            "total_volume": total,
            "short_ratio": (short / total) if total > 0 else None,
            "universe_symbols": len(wanted),
            "missing_symbols": len(wanted - set(kept)),
        },
        "sectors": None if sectors is None else [
            {"sector": label, "symbols": int(acc[0]), "short_volume": acc[1], "total_volume": acc[2],
             "short_ratio": (acc[1] / acc[2]) if acc[2] > 0 else None}
            for label, acc in sorted(by_sector.items())
        ],
        "sector_source": sector_source,
        "sectors_blank_reason": sector_reason,
    }


def run_us(
    data_root: Path, fetch_all: Callable[[str], Mapping[str, Any]], now: datetime,
    settle_minutes: int, log: Callable[[str], None],
    runner_universe: Callable[[], tuple[str | None, list[str]]] = rd.runner_universe_us,
    open_reference: bool = False,
) -> int:
    sessions = rd.completed_sessions("US", now, settle_minutes=settle_minutes)
    if not sessions:
        log("창 안에 게시 시각이 지난 거래일이 없다 — 할 일 없음")
        return rd.EXIT_OK
    trade_date = sessions[-1][0]
    out = data_root / "us" / "observe" / "finra_short_volume" / f"US_{trade_date}.json"
    if out.exists():
        log(f"{out.name} 이미 있다 — 건너뜀")
        return rd.EXIT_OK
    try:
        rows = fetch_all(trade_date)
    except Exception as exc:
        log(f"FINRA {trade_date} 조회 실패 {type(exc).__name__}: {str(exc)[:160]}")
        return rd.EXIT_SOURCE
    if not rows:
        log(f"FINRA {trade_date} 행 없음 — 아직 게시 전일 수 있다")
        return rd.EXIT_SOURCE
    sectors, sector_source, sector_reason = _screener_sectors(data_root, now, open_reference)
    held = rd.held_symbols(data_root)
    log(held.describe())
    document = build_us_document(rows, trade_date, _us_universe(data_root, runner_universe, held), sectors, sector_source, sector_reason, now)
    rd.write_json(out, document, compact=True)
    log(f"done → {out} 종목 {document['totals']['symbols']} / {document['totals']['universe_symbols']}")
    return rd.EXIT_OK


def _us_reference_default() -> str:
    from stockbot.markets.us.sources.us_open_reference import US_REFERENCE

    return US_REFERENCE


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="투자자 수급(국장) · FINRA 공매도 거래량(미장)")
    parser.add_argument("--market", required=True, choices=("KR", "US"))
    parser.add_argument("--phase", default="close", choices=("close", "intraday"))
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument(
        "--env-file", default=DEFAULT_ENV_FILE,
        help="국장 시세 키(KIS_QUOTE_*) 파일 — 기본 = 다른 데이터 작업과 같은 <repo>/env/trade.env. 없으면 종료 1(사유 로그)",
    )
    parser.add_argument("--symbols", default="", help="추가 종목(쉼표)")
    parser.add_argument("--max-symbols", type=int, default=1000, help="종목 상한(계좌 종목 먼저 · 넘친 수는 로그)")
    parser.add_argument("--settle-minutes", type=int, default=150)
    parser.add_argument(
        "--us-reference", choices=("nasdaq", "open"), default=_us_reference_default(),
        help="미장 섹터별 합의 섹터: nasdaq = NASDAQ 스크리너 당일 캐시 · open = SEC SIC 당일 캐시"
        "(us_open_reference.json, T4.12). 기본 = us_open_reference.US_REFERENCE(전환 커밋이 바꾼다)",
    )
    return parser


def main(
    argv: list[str] | None = None,
    *,
    client: Any = None,
    finra_fetch: Callable[[str], Mapping[str, Any]] | None = None,
    now: datetime | None = None,
    runner_universe: Callable[[], tuple[str | None, list[str]]] = rd.runner_universe_us,
) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    log = rd.JobLog(data_root, JOB, args.market, moment)
    log(f"start market={args.market} phase={args.phase}")
    code = _run(args, data_root, moment, log, client=client, finra_fetch=finra_fetch,
                runner_universe=runner_universe)
    # 예약 작업은 ``conhost.exe --headless`` 로 감싸여 종료 코드가 작업 결과(LastTaskResult)에 닿지 않는다
    # (실측 2026-10-04: 자식 종료 3 → conhost 0). 성공 판정은 이 로그 줄로만 한다.
    log(f"exit={code}")
    return code


def _run(
    args: argparse.Namespace, data_root: Path, moment: datetime, log: Callable[[str], None], *,
    client: Any, finra_fetch: Callable[[str], Mapping[str, Any]] | None,
    runner_universe: Callable[[], tuple[str | None, list[str]]],
) -> int:
    if args.market == "US":
        if finra_fetch is None:
            from stockbot.markets.us.sources.finra_short import FinraShortClient

            finra_fetch = FinraShortClient().fetch_regsho_all
        return run_us(data_root, finra_fetch, moment, args.settle_minutes, log, runner_universe,
                      open_reference=args.us_reference == "open")
    if client is None:
        if not args.env_file or not Path(args.env_file).is_file():
            log(f"시세 키 파일이 없다({args.env_file or '지정 없음'}) — KIS_QUOTE_* 없이는 국장 수급을 받지 못한다")
            return rd.EXIT_USAGE
        try:
            client = rd.build_quote_client(rd.quote_environ(args.env_file, log), data_root)
        except Exception as exc:
            log(f"시세 클라이언트를 만들지 못했다({type(exc).__name__}: {exc})")
            return rd.EXIT_USAGE
    held = rd.held_symbols(data_root)
    log(held.describe())
    symbols, cut = kr_symbols(data_root, args.symbols.split(","), args.max_symbols, held)
    log(f"종목 {len(symbols)}" + (f" · 상한 {args.max_symbols} 으로 {cut}개 제외(분석 정본 쪽 코드 순 끝)" if cut else ""))
    if args.phase == "intraday":
        return run_kr_intraday(data_root, client.get, symbols, moment, log)
    return run_kr_close(data_root, rd.QueryAdapter(client), moment, args.settle_minutes, log)


if __name__ == "__main__":
    raise SystemExit(main())
