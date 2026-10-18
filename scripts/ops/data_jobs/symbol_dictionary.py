#!/usr/bin/env python3
"""종목명 사전 생산자 — 두 시장의 보유·유니버스 종목이 이름을 갖게 한다.

    python scripts/ops/data_jobs/symbol_dictionary.py [--markets KR,US] [--data-root data]
        [--env-file env/trade.env] [--no-legacy-caches]

왜: 데스크의 종목명 사전(`stock-surface` NameIndex)은 두 검색 마스터만 읽었다 — 국장
`kis_sector_master.json`(주식 ``ST`` 만) · 미장 `us_universe_master.json`(보통주만, ETF 제외).
그래서 Toss 계좌가 실제로 거래한 레버리지 ETF(TSLL · AMDL · SNXX · LINT · IRE …)와 국장 ETF 는
"종목명 사전에 … 없음"이었다. 두 마스터를 쓰던 프로세스(레거시 러너 · 분석 워커)는 전환 뒤 멈춘다.

하는 일(모두 공개 파일 + 계좌 없는 시세 키 — 주문·계좌 0):

1. **국장** — KIS 공개 마스터 `kospi_code.mst.zip` · `kosdaq_code.mst.zip`(무인증)을 한 번 받아
   모든 그룹(주식 ST · ETF EF · ETN EN · 리츠 …)의 코드·이름을 사전에 싣는다
   (`kis_sector_master.parse_master_names`). 같은 다운로드로 레거시 캐시 세 개
   (`kis_sector_master.json` · `kis_sector_names.json` · `kis_value_master.json`)를 **같은 함수**
   (`load_or_build_taxonomy`)로 갱신한다 — 지도·core 스크린·검색이 그 파일을 읽는다(``--no-legacy-caches``
   로 끈다). 업종명 스윕은 시세 키가 있을 때만(없으면 마지막 성공 이름 유지 — 그 함수의 규칙).
2. **미장** — KIS 공개 해외 마스터 `nas/nys/ams mst.cod.zip`(무인증)에서 주식(2)과 **ETP(3)** 의
   한글명·영문명을 싣는다. 같은 다운로드로 검색 유니버스 마스터(`us_universe_master.json`, NASDAQ 심볼
   디렉터리 · 보통주)를 **같은 함수**(`refresh_us_universe_master`)로 갱신한다.
3. **상장지수상품 마스터** — 같은 다운로드로 ``etp_universe.v1`` 두 문서(``kr_etp_master.json`` = KIS 그룹 EF·EN
   + 리츠·인프라펀드·예탁증권·외국주·투자회사 RT·IF·DR·FS·MF(2026-10-13, 종류 기록용),
   ``us_etp_master.json`` = NASDAQ 디렉터리 ETF=Y)를 쓴다. symbol master 가 ETF·ETN 에 영구 id 와 종류를 주는
   입력(``stock-migrate symbols bootstrap``)이고, 스캔 유니버스(보통주 문서)는 그대로다 — 스캔은 이 문서를 읽지 않는다.
4. **덮음 확인** — Toss 계좌(보유 + 주문 원장)와 러너 미장 유니버스(`stockbot_io/universe`)의 모든 종목이
   사전(또는 두 마스터)에 있는지 보고, 없는 것은 `coverage.unresolved[]` 에 이유와 함께 적는다(이름을
   짓지 않는다).

출력 = ``<data-root>/state/symbol_dictionary.json``(`symbol_dictionary.v1`, 원자 쓰기). 한 시장 다운로드가
실패하면 그 시장 블록은 직전 파일의 것을 그 기준일 그대로 유지하고 ``status: STALE_KEPT`` + 사유(종료 3).

권장 일정(각 시장 현지): 국장 장전 07:40 KST(마스터는 전일 밤 갱신) · 미장 장전 08:30 ET(=21:30/22:30 KST).
하루 한 번이면 충분하다 — 같은 날 다시 돌면 레거시 캐시 함수가 다운로드를 건너뛴다.
"""

from __future__ import annotations

import argparse
import sys
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "symbol_dictionary"
SCHEMA = "symbol_dictionary.v1"
COLUMNS = ("name", "name_en", "board", "kind")
KR_BOARDS = ("KOSPI", "KOSDAQ")
#: KIS 마스터 그룹 코드 → 사전 종류(모르는 코드는 원문 그대로 싣는다 — 짓지 않는다).
KR_KINDS = {"ST": "STOCK", "EF": "ETF", "EN": "ETN", "RT": "REIT", "MF": "FUND", "IF": "INFRA_FUND"}
US_KINDS = {"2": "STOCK", "3": "ETP"}


@dataclass
class Deps:
    """네트워크 경계(테스트는 fixture 를 주입한다)."""

    #: URL → bytes(KIS 공개 마스터 zip).
    get_bytes: Callable[[str], bytes]
    #: security_types → {symbol: KisUsSymbolName}.
    us_names: Callable[[frozenset[str]], Mapping[str, Any]]
    #: NASDAQ 심볼 디렉터리 텍스트 조회(검색 마스터 갱신용).
    nasdaq_get: Callable[[str], str] | None = None
    #: 계좌 없는 시세 클라이언트(`query` 모양) 또는 None(업종명 스윕 생략).
    kis_query: Any = None
    now: Callable[[], datetime] = field(default=lambda: datetime.now(UTC))
    #: 러너 미장 유니버스 ``(판본, 심볼)`` — 덮음 확인 대상.
    runner_universe: Callable[[], tuple[str | None, list[str]]] = rd.runner_universe_us


def _http_bytes(url: str) -> bytes:
    import httpx

    return httpx.get(url, timeout=60.0, follow_redirects=True).content


def _live_deps(environ: Mapping[str, str], data_root: Path, log: Callable[[str], None]) -> Deps:
    from stockbot.markets.us.sources.kis_us_symbol_master import load_kis_us_symbol_names

    memo: dict[str, bytes] = {}

    def get_bytes(url: str) -> bytes:
        if url not in memo:
            memo[url] = _http_bytes(url)
        return memo[url]

    def us_names(types: frozenset[str]) -> Mapping[str, Any]:
        return load_kis_us_symbol_names(http_get=get_bytes, security_types=types)

    kis_query = None
    try:
        kis_query = rd.QueryAdapter(rd.build_quote_client(environ, data_root))
    except Exception as exc:  # 자격 없음 = 업종명 스윕만 생략(마스터는 무인증)
        log(f"시세 키 없음 — 국장 업종명 스윕 생략({type(exc).__name__}: {exc})")
    return Deps(get_bytes=get_bytes, us_names=us_names, kis_query=kis_query)


def _kr_block(deps: Deps, now: datetime) -> dict[str, Any]:
    from stockbot.markets.kr.sources.kis_sector_master import (
        MASTER_URLS,
        parse_master_names,
        unzip_master,
    )

    rows: dict[str, list[Any]] = {}
    kinds: dict[str, int] = {}
    for board in KR_BOARDS:
        parsed = parse_master_names(unzip_master(deps.get_bytes(MASTER_URLS[board])), board)
        for code, (name, group) in parsed.items():
            kind = KR_KINDS.get(group, group or "UNKNOWN")
            if code in rows:
                continue  # 두 시장에 같은 코드 = 첫 줄 유지(마스터 순서 KOSPI → KOSDAQ)
            rows[code] = [name, None, board, kind]
            kinds[kind] = kinds.get(kind, 0) + 1
    return {
        "status": "OK",
        "source": "KIS 공개 종목 마스터(kospi_code.mst · kosdaq_code.mst) — 전 그룹",
        "as_of": rd.local_date("KR", now),
        "fetched_at_utc": rd.utc_iso(now),
        "count": len(rows),
        "kinds": dict(sorted(kinds.items())),
        "rows": dict(sorted(rows.items())),
        "blank_reason": None,
    }


def _us_block(deps: Deps, now: datetime) -> dict[str, Any]:
    names = deps.us_names(frozenset(US_KINDS))
    rows: dict[str, list[Any]] = {}
    kinds: dict[str, int] = {}
    for symbol, item in names.items():
        kind = US_KINDS.get(str(getattr(item, "security_type", "2")), "UNKNOWN")
        rows[str(symbol)] = [
            getattr(item, "name_ko", "") or None,
            getattr(item, "name_en", "") or None,
            getattr(item, "venue", None),
            kind,
        ]
        kinds[kind] = kinds.get(kind, 0) + 1
    if not rows:
        raise ValueError("KIS 해외 마스터에서 주식·ETP 행이 하나도 없음")
    return {
        "status": "OK",
        "source": "KIS 공개 해외 마스터(nasmst · nysmst · amsmst) — 주식(2)·ETP(3)",
        "as_of": rd.local_date("US", now),
        "fetched_at_utc": rd.utc_iso(now),
        "count": len(rows),
        "kinds": dict(sorted(kinds.items())),
        "rows": dict(sorted(rows.items())),
        "blank_reason": None,
    }


def _refresh_kr_legacy(
    deps: Deps, data_root: Path, now: datetime, log: Callable[[str], None]
) -> None:
    from stockbot.markets.kr.sources.kis_sector_master import load_or_build_taxonomy

    state = data_root / "state"
    taxonomy = load_or_build_taxonomy(
        master_cache_path=state / "kis_sector_master.json",
        names_cache_path=state / "kis_sector_names.json",
        value_cache_path=state / "kis_value_master.json",
        client=deps.kis_query,
        get_bytes=deps.get_bytes,
        today=rd.local_date("KR", now).replace("-", ""),
    )
    if taxonomy is None:
        log("국장 업종·밸류 캐시 갱신 실패 — 캐시도 없음(지도·core 스크린 입력 없음)")
    else:
        log(f"국장 업종·밸류 캐시 as-of {taxonomy.asof} · 종목 {len(taxonomy.rows)}")


def _refresh_us_kis(deps: Deps, data_root: Path, now: datetime, log: Callable[[str], None]) -> None:
    """``--us-master kis`` (T4.12): the search/universe master and the ETP master from the KIS overseas
    masters this run already downloaded (``us_open_reference.build_open_master``) — no nasdaqtrader call.
    Liveness reads the lake's KIS daily bars and SEC's ``company_tickers`` (``us_cik_map.json``)."""
    from stockbot.markets.us.sources import us_open_reference as uo
    from stockbot.shared.utils.atomic_json import write_json

    state = data_root / "state"
    listings = uo.kis_listings_from_names(deps.us_names(frozenset({"2", "3"})))
    cik_doc = rd.read_json(state / "us_cik_map.json")
    cik_map = {str(k).upper(): v for k, v in ((cik_doc or {}).get("map") or {}).items() if isinstance(v, int)}
    if not cik_map:
        raise ValueError("us_cik_map.json 없음 — SEC 티커 없이는 상장 확인(unverified) 규칙을 적용할 수 없다")
    now_ns = int(now.timestamp() * 1_000_000_000)
    live = uo.liveness(uo.kis_closes(data_root / "lake" / "canonical", now_ns), cik_map)
    funds = uo.fund_signals(data_root / "lake" / "analysis", now_ns)  # D1: closed-end funds and BDCs out
    source_date = rd.local_date("US", now).replace("-", "")
    built = uo.build_open_master(listings, source_date=source_date, fetched_at=now, cik_map=cik_map, live=live,
                                 funds=funds)
    write_json(state / "us_universe_master.json", built.document)
    log(f"미장 검색 마스터(KIS) {len(built.document['symbols'])} 종목 · {built.document['counts']}")
    etp = uo.build_open_etp_master(listings, source_date=source_date, fetched_at=now)
    write_json(state / "us_etp_master.json", etp)
    log(f"US 상장지수상품 마스터(KIS) {len(etp['symbols'])} 종목")


def _refresh_us_legacy(
    deps: Deps, data_root: Path, now: datetime, log: Callable[[str], None]
) -> None:
    from stockbot.markets.us.sources.nasdaq_universe import refresh_us_universe_master

    stocks_only = dict(deps.us_names(frozenset({"2"})))
    kwargs: dict[str, Any] = {}
    if deps.nasdaq_get is not None:
        kwargs["http_get"] = deps.nasdaq_get
    document = refresh_us_universe_master(
        data_root / "state" / "us_universe_master.json",
        cache_dir=data_root / "us" / "observe" / "universe",
        today_yyyymmdd=rd.local_date("US", now).replace("-", ""),
        now=now,
        korean_name_loader=lambda: stocks_only,
        **kwargs,
    )
    log(f"미장 검색 마스터 {len(document.get('symbols') or [])} 종목 ({document.get('source_date')})")


def _refresh_etp_master(
    market: str, deps: Deps, data_root: Path, now: datetime, log: Callable[[str], None]
) -> None:
    """``etp_universe.v1`` — symbol master 의 ETF·ETN 입력(스캔 유니버스와 별개 문서)."""
    state = data_root / "state"
    if market == "KR":
        from stockbot.markets.kr.sources.kis_sector_master import refresh_kr_etp_master

        document = refresh_kr_etp_master(
            state / "kr_etp_master.json",
            asof=rd.local_date("KR", now).replace("-", ""),
            now=now,
            get_bytes=deps.get_bytes,
        )
    else:
        from stockbot.markets.us.sources.nasdaq_universe import refresh_us_etp_master

        kwargs: dict[str, Any] = {}
        if deps.nasdaq_get is not None:
            kwargs["http_get"] = deps.nasdaq_get
        document = refresh_us_etp_master(
            state / "us_etp_master.json",
            cache_dir=data_root / "us" / "observe" / "universe",
            today_yyyymmdd=rd.local_date("US", now).replace("-", ""),
            now=now,
            **kwargs,
        )
    log(f"{market} 상장지수상품 마스터 {len(document['symbols'])} 종목 {document['counts']}")


def _master_codes(data_root: Path) -> dict[str, set[str]]:
    """두 검색 마스터의 코드(사전 밖이어도 이름이 이미 있는 종목)."""
    out: dict[str, set[str]] = {"KR": set(), "US": set()}
    kr = rd.read_json(data_root / "state" / "kis_sector_master.json")
    if isinstance(kr, dict):
        for rows in (kr.get("markets") or {}).values():
            if isinstance(rows, dict):
                out["KR"].update(str(code) for code in rows)
    us = rd.read_json(data_root / "state" / "us_universe_master.json")
    if isinstance(us, dict):
        for row in us.get("symbols") or []:
            if isinstance(row, dict) and row.get("symbol"):
                out["US"].add(str(row["symbol"]).strip().upper())
    return out


def coverage(
    markets: Mapping[str, Mapping[str, Any]],
    data_root: Path,
    runner_universe: Callable[[], tuple[str | None, list[str]]] = rd.runner_universe_us,
) -> dict[str, Any]:
    held = rd.held_symbols(data_root)
    masters = _master_codes(data_root)
    universe_ref, universe = runner_universe()
    unresolved: list[dict[str, str]] = []

    def check(market: str, symbol: str, source: str) -> None:
        rows = (markets.get(market) or {}).get("rows") or {}
        if symbol in rows or symbol in masters[market]:
            return
        block = markets.get(market) or {}
        reason = (
            f"{'국장' if market == 'KR' else '미장'} 사전 블록 없음 — {block.get('blank_reason') or '생산 실패'}"
            if block.get("status") not in {"OK", "STALE_KEPT"}
            else "KIS 공개 마스터(주식·ETF/ETP)와 검색 마스터 어디에도 없음 — 상장폐지·장외·표기 차이 가능(이름을 짓지 않음)"
        )
        unresolved.append({"market": market, "symbol": symbol, "source": source, "reason": reason})

    for market in ("KR", "US"):
        for symbol in sorted(held.symbols[market]):
            check(market, symbol, "toss_account")
    for symbol in universe:
        check("US", symbol, "runner_universe")
    return {
        "held": {market: sorted(symbols) for market, symbols in held.symbols.items()},
        # Where "held" came from: READY, or NOT_READY with the reason (then "held" is empty
        # because the account could not be read, not because it holds nothing).
        "held_source": {"status": held.status, "reason": held.reason, "observed_at": held.observed_at},
        "runner_universe_us": {"ref": universe_ref, "count": len(universe)},
        "unresolved": unresolved,
    }


def _us_master_default() -> str:
    from stockbot.markets.us.sources.us_open_reference import us_master_default

    return us_master_default()


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="종목명 사전 생산자(국장·미장)")
    parser.add_argument("--markets", default="KR,US")
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--env-file", default=None, help="KIS_QUOTE_* 이름만 읽는다(업종명 스윕용)")
    parser.add_argument(
        "--no-legacy-caches", action="store_true", help="검색·업종·밸류·상장지수상품 마스터 갱신 생략"
    )
    parser.add_argument(
        "--us-master", choices=("nasdaqtrader", "kis"), default=_us_master_default(),
        help="미장 검색·상장지수상품 마스터의 원천(T4.12): nasdaqtrader 디렉터리 | KIS 해외 마스터. 기본 = "
        "us_open_reference.us_master_default()(US_REFERENCE 를 따른다 — 전환 커밋이 바꾼다)",
    )
    return parser


def main(argv: list[str] | None = None, *, deps: Deps | None = None) -> int:
    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    wanted = [m.strip().upper() for m in args.markets.split(",") if m.strip()]
    if not wanted or any(m not in ("KR", "US") for m in wanted):
        print("--markets 는 KR,US 중에서", file=sys.stderr)
        return rd.EXIT_USAGE
    now = (deps.now if deps else lambda: datetime.now(UTC))()
    log = rd.JobLog(data_root, JOB, "ALL" if len(wanted) > 1 else wanted[0], now)
    log(f"start markets={wanted}")
    if deps is None:
        deps = _live_deps(rd.quote_environ(args.env_file, log), data_root, log)

    path = data_root / "state" / "symbol_dictionary.json"
    previous = rd.read_json(path)
    previous_markets = previous.get("markets") if isinstance(previous, dict) else None
    markets: dict[str, Any] = {}
    partial = False
    for market in ("KR", "US"):
        old = (previous_markets or {}).get(market) if isinstance(previous_markets, dict) else None
        if market not in wanted:
            if isinstance(old, dict):
                markets[market] = old
            continue
        try:
            markets[market] = (_kr_block if market == "KR" else _us_block)(deps, now)
            log(f"{market} 사전 {markets[market]['count']} 종목 {markets[market]['kinds']}")
        except Exception as exc:
            partial = True
            reason = f"이번 수집 실패({type(exc).__name__}: {str(exc)[:160]})"
            log(f"{market} 사전 실패 — {reason}")
            if isinstance(old, dict) and old.get("rows"):
                markets[market] = {**old, "status": "STALE_KEPT", "blank_reason": f"{reason} — 직전 사전({old.get('as_of')}) 유지"}
            else:
                markets[market] = {
                    "status": "UNAVAILABLE", "source": None, "as_of": None, "fetched_at_utc": None,
                    "count": 0, "kinds": {}, "rows": {}, "blank_reason": reason,
                }
        if not args.no_legacy_caches:
            us_kis = market == "US" and args.us_master == "kis"
            try:
                if market == "KR":
                    _refresh_kr_legacy(deps, data_root, now, log)
                elif us_kis:
                    _refresh_us_kis(deps, data_root, now, log)
                else:
                    _refresh_us_legacy(deps, data_root, now, log)
            except Exception as exc:
                partial = True
                log(f"{market} 검색·업종 마스터 갱신 실패({type(exc).__name__}: {str(exc)[:160]})")
            if us_kis:
                continue  # the KIS path wrote the ETP master with the stock master
            try:
                _refresh_etp_master(market, deps, data_root, now, log)
            except Exception as exc:
                partial = True
                log(f"{market} 상장지수상품 마스터 갱신 실패 — 직전 파일 유지({type(exc).__name__}: {str(exc)[:160]})")

    document = {
        "schema": SCHEMA,
        "generated_at_utc": rd.utc_iso(now),
        "columns": list(COLUMNS),
        "markets": markets,
        "coverage": coverage(markets, data_root, deps.runner_universe),
    }
    try:
        rd.write_json(path, document, compact=True)
    except Exception as exc:
        log(f"쓰기 실패 {path}: {type(exc).__name__}")
        return rd.EXIT_WRITE
    unresolved = document["coverage"]["unresolved"]
    log(f"done → {path} · 미해결 {len(unresolved)} {[u['symbol'] for u in unresolved][:20]}")
    if all(markets.get(m, {}).get("status") == "UNAVAILABLE" for m in wanted):
        return rd.EXIT_SOURCE
    return rd.EXIT_PARTIAL if partial else rd.EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
