#!/usr/bin/env python3
"""TXSE 이전 5종목을 KIS 가 시세로 주는지 한 번 묻는 읽기 전용 확인(대표님 승인 2026-10-08, 1회성 예약 작업).

    <python> scripts/ops/probe_kis_txse.py --env-file env/trade.env --token-cache-dir data/state \\
        [--symbols ET,SUN,SUNC,USAC,DDS] [--codes NYS,NAS,AMS,BAY,BAQ,BAA] [--allow-market-hours] [--out FILE]

왜: ET·SUN·SUNC·USAC·DDS 는 2026-10-05 개장부터 주 상장을 Texas Stock Exchange(TXSE)로 옮겼다(Nasdaq Trader
``otherlisted.txt`` 거래소 코드 ``F``). 러너·적재의 KIS 거래소 표는 ``NASDAQ→NAS · NYSE→NYS · AMEX→AMS``
(`stockbot_io.universe.US_KIS_EXCD`) 뿐이고, 주간거래 코드 ``BAQ·BAY·BAA`` 는 `stock-stream` 이 안다. 저장소의
KIS 문서·코드 어디에도 TXSE 용 거래소 코드는 없다 — 그래서 새 코드를 지어내지 않고, 아는 코드마다 그 종목을
물어 KIS 가 어느 코드로 답하는지를 사실로 남긴다. 지원 안 하면 사유와 함께 유니버스 제외(대표님 결정).

하는 일(종목 × 거래소 코드마다 두 번, 그 밖의 호출 없음):

* 현재가 ``HHDFS00000300`` (``/uapi/overseas-price/v1/quotations/price``, ``AUTH``·``EXCD``·``SYMB``) —
  ``output`` 의 ``rsym``·``last``·``tvol``·``base`` 만.
* 기간별시세 ``HHDFS76240000`` (``/uapi/overseas-price/v1/quotations/dailyprice``, ``GUBN=0``·``BYMD`` 빈 값·
  ``MODP=0`` — 매일 적재와 같은 TR) — ``output2`` 첫 행(가장 최근 일자)의 ``xymd``·``clos``·``tvol`` 과 행 수.

출력 = 한 줄에 종목·코드·TR·HTTP·``rt_cd``·``msg_cd``·위 칸만. 거절은 클라이언트가 만든 문구(TR · HTTP · ``rt_cd`` ·
``msg_cd`` · KIS 고정 안내문 ``msg1`` 앞 80자 — `providers/kis.py`)만 옮긴다. 키·토큰·계좌·env 내용은 어디에도
찍지 않는다. ``--out`` 이 있으면 같은 행을 JSON 으로도 쓴다.

자격 = ``--env-file`` 에서 ``KIS_QUOTE_*`` 네 이름(+ 계좌 가드가 봐야 하는 이름)만 읽는다(자동 탐색 없음).
시세 전용 클라이언트(`KisQuoteClient`)라 GET · ``/quotations/`` · ``HH`` TR 만 통과한다. 토큰은 다른 작업과 같은
캐시(``--token-cache-dir``)를 쓴다 — 같은 앱키의 발급 한도(분당 1회)를 나눠 쓰므로.

러너 창(KR·US 정규장) 안이면 ``--allow-market-hours`` 없이는 부르지 않는다(시세 키 초당 예산 공유,
`kis_observe.runner_window`).

종료코드: 0 = 모든 조합을 물었다(답이 거절이어도 사실이다) · 1 = 사용법·자격 파일·러너 창 · 2 = 자격 거부(계좌 변수
등)·전송이 모두 실패.
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from collections.abc import Callable, Mapping, Sequence
from pathlib import Path
from typing import Any

_REPO = Path(__file__).resolve().parents[2]
if str(_REPO / "python") not in sys.path:
    sys.path.insert(0, str(_REPO / "python"))

import httpx  # noqa: E402
from stockbot_io.jobs._state_job import read_env_file  # noqa: E402
from stockbot_io.providers.base import ProviderError  # noqa: E402
from stockbot_io.providers.kis import (  # noqa: E402
    FORBIDDEN_QUOTE_VARS,
    KisQuoteClient,
    KisRejected,
    QuoteCredentials,
)
from stockbot_io.providers.kis_observe import runner_window  # noqa: E402

EXIT_OK, EXIT_USAGE, EXIT_PROVIDER = 0, 1, 2

#: 2026-10-05 개장부터 TXSE 가 주 상장인 5종목(Nasdaq Trader ``otherlisted.txt`` 거래소 ``F``).
DEFAULT_SYMBOLS = ("ET", "SUN", "SUNC", "USAC", "DDS")
#: 저장소가 아는 KIS 해외 거래소 코드 — 정규장(``stockbot_io.universe.US_KIS_EXCD``) + 주간거래(`stock-stream`
#: ``live/session.rs`` ``us_exchange``). TXSE 코드는 저장소의 KIS 문서에 없다.
DEFAULT_CODES = ("NYS", "NAS", "AMS", "BAY", "BAQ", "BAA")
KIS_QUOTE_NAMES = (
    "KIS_QUOTE_APP_KEY",
    "KIS_QUOTE_APP_SECRET",
    "KIS_QUOTE_ENV",
    "KIS_QUOTE_BASE_URL",
)

PRICE = ("/uapi/overseas-price/v1/quotations/price", "HHDFS00000300")
DAILY = ("/uapi/overseas-price/v1/quotations/dailyprice", "HHDFS76240000")
PRICE_FIELDS = ("rsym", "last", "tvol", "base")
DAILY_FIELDS = ("xymd", "clos", "tvol")
#: 한 실행의 호출 상한(종목 5 × 코드 6 × TR 2 = 60).
MAX_CALLS = 80
MIN_INTERVAL_S = 0.15


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--env-file", default=None, help="KIS_QUOTE_* 이름만 읽는 자격 파일")
    parser.add_argument(
        "--token-cache-dir", default=None, help="KIS 토큰 캐시 폴더(다른 작업과 공유)"
    )
    parser.add_argument("--symbols", default=",".join(DEFAULT_SYMBOLS))
    parser.add_argument("--codes", default=",".join(DEFAULT_CODES))
    parser.add_argument("--allow-market-hours", action="store_true")
    parser.add_argument("--out", default=None, help="같은 행을 JSON 으로도 쓴다")
    return parser


def _items(text: str) -> list[str]:
    return [part.strip().upper() for part in text.split(",") if part.strip()]


def _first(value: Any) -> Mapping[str, Any] | None:
    """KIS 블록은 객체이거나 행 목록이다 — 첫 행(목록) 또는 그 객체."""
    if isinstance(value, list):
        value = value[0] if value else None
    return value if isinstance(value, Mapping) else None


def _fields(block: Mapping[str, Any] | None, names: Sequence[str]) -> dict[str, str | None]:
    """``names`` 칸만, 원문 그대로(빈 칸 = 빈 문자열, 칸 없음 = None)."""
    return {
        name: (None if block is None or name not in block else str(block[name]).strip())
        for name in names
    }


def probe_one(kis: KisQuoteClient, symbol: str, code: str, tr: tuple[str, str]) -> dict[str, Any]:
    """한 조합의 한 TR — 결과 행(출력할 칸만)."""
    path, tr_id = tr
    params = {"AUTH": "", "EXCD": code, "SYMB": symbol}
    if tr == DAILY:
        params.update({"GUBN": "0", "BYMD": "", "MODP": "0"})
    row: dict[str, Any] = {"symbol": symbol, "code": code, "tr": tr_id}
    try:
        body = kis.get(path, tr_id, params)
    except KisRejected as exc:
        row.update({"http": None, "rt_cd": None, "msg_cd": exc.msg_cd or None, "error": str(exc)})
        return row
    except ProviderError as exc:
        row.update({"http": None, "rt_cd": None, "msg_cd": None, "error": str(exc)})
        return row
    row.update(
        {
            "http": 200,
            "rt_cd": str(body.get("rt_cd")),
            "msg_cd": str(body.get("msg_cd") or "") or None,
        }
    )
    if tr == PRICE:
        row["fields"] = _fields(_first(body.get("output")), PRICE_FIELDS)
    else:
        rows = body.get("output2")
        row["rows"] = len(rows) if isinstance(rows, list) else None
        row["fields"] = _fields(_first(rows), DAILY_FIELDS)
    return row


def line(row: Mapping[str, Any]) -> str:
    head = f"{row['symbol']:<5} {row['code']:<4} {row['tr']}"
    if row.get("error"):
        return f"{head} error: {row['error']}"
    fields = " ".join(f"{k}={v!r}" for k, v in (row.get("fields") or {}).items())
    rows = f" rows={row['rows']}" if "rows" in row else ""
    return f"{head} HTTP {row['http']} rt_cd={row['rt_cd']} msg_cd={row['msg_cd'] or '-'}{rows} {fields}"


def main(
    argv: Sequence[str] | None = None,
    *,
    client: httpx.Client | None = None,
    environ: Mapping[str, str] | None = None,
    now_ns: Callable[[], int] = time.time_ns,
    sleep: Callable[[float], None] = time.sleep,
    out: Callable[[str], None] = print,
) -> int:
    args = _parser().parse_args(argv)
    symbols, codes = _items(args.symbols), _items(args.codes)
    if not symbols or not codes or len(symbols) * len(codes) * 2 > MAX_CALLS:
        out(f"[probe_kis_txse] 종목·코드가 비었거나 호출이 {MAX_CALLS} 를 넘는다")
        return EXIT_USAGE
    if not args.allow_market_hours and (busy := runner_window(now_ns())):
        out(f"[probe_kis_txse] {busy} — --allow-market-hours 로만 부른다")
        return EXIT_USAGE
    env: dict[str, str] = dict(os.environ if environ is None else environ)
    if args.env_file:
        try:
            env.update(
                read_env_file(Path(args.env_file), [*KIS_QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
            )
        except OSError as exc:
            out(f"[probe_kis_txse] 자격 파일을 읽지 못했다({type(exc).__name__})")
            return EXIT_USAGE
    try:
        credentials = QuoteCredentials.from_env(env)
    except ProviderError as exc:
        out(f"[probe_kis_txse] 자격 거부: {exc}")
        return EXIT_PROVIDER
    owned = client is None
    http = client if client is not None else httpx.Client()
    rows: list[dict[str, Any]] = []
    try:
        kis = KisQuoteClient(
            credentials,
            http,
            token_cache_dir=Path(args.token_cache_dir) if args.token_cache_dir else None,
            sleep=sleep,
            min_interval_s=MIN_INTERVAL_S,
        )
        for symbol in symbols:
            for code in codes:
                for tr in (PRICE, DAILY):
                    row = probe_one(kis, symbol, code, tr)
                    rows.append(row)
                    out(line(row))
    finally:
        if owned:
            http.close()
    answered = [r for r in rows if not r.get("error")]
    for symbol in symbols:
        priced = [
            r["code"]
            for r in answered
            if r["symbol"] == symbol
            and r["tr"] == PRICE[1]
            and (r["fields"].get("last") or "") not in ("", "0", "0.0000")
        ]
        dated = sorted(
            {
                f"{r['code']}:{r['fields'].get('xymd')}"
                for r in answered
                if r["symbol"] == symbol and r["tr"] == DAILY[1] and r["fields"].get("xymd")
            }
        )
        out(
            f"[summary] {symbol}: 현재가 응답 코드 {priced or '없음'} · 최근 일자 {dated or '없음'}"
        )
    if args.out:
        Path(args.out).parent.mkdir(parents=True, exist_ok=True)
        Path(args.out).write_text(
            json.dumps(
                {"schema": "probe_kis_txse.v1", "at_ns": now_ns(), "rows": rows},
                ensure_ascii=False,
                indent=1,
            ),
            encoding="utf-8",
        )
    if not answered and all("전송 실패" in str(r.get("error")) for r in rows):
        return EXIT_PROVIDER
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
