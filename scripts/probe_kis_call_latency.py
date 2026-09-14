#!/usr/bin/env python3
"""KIS inquire-price latency + bulk-quote probe (SH-2.5-A, read-only).

Default:
    .venv/bin/python -m scripts.probe_kis_call_latency

The inquire-price leg exactly mirrors KisDataFeed.get_snapshot(). The bulk
request remains fail-closed until its path/parameter names are confirmed
against KIS documentation.
"""
from __future__ import annotations

import argparse
import math
import statistics
import sys
import time
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(`python scripts/probe_kis_call_latency.py`)은 repo root 가 sys.path 에 없어 trade
# import 가 실패한다 — 장중 1회성 probe 라 실행 형태로 넘어지면 그대로 시간 손실. 저장소 관례
# (run_eod_cohort.py 등)대로 root 선삽입해 `-m` 형태와 파일 경로 형태를 모두 지원한다.
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client  # noqa: E402
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env  # noqa: E402
from stockbot.shared.utils.logging import configure_logging  # noqa: E402

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_BULK_TR_ID = "FHKST11300006"
# KIS 공식 저장소(koreainvestment/open-trading-api, examples_llm/domestic_stock/intstock_multprice)
# 에서 확정한 관심종목 멀티시세 계약(2026-07-20 lead 문서확인 — 추측 아님):
#   path   = /uapi/domestic-stock/v1/quotations/intstock-multprice
#   params = FID_COND_MRKT_DIV_CODE_1..30("J"=KRX·"NX"=NXT) + FID_INPUT_ISCD_1..30(종목코드)
#            _1 만 필수, 2~30 선택 → 1콜 최대 30종목
#   output = 배열(종목당 1행). 종목 식별 = inter_shrn_iscd, 현재가 = inter2_prpr
_BULK_PATH = "/uapi/domestic-stock/v1/quotations/intstock-multprice"
_BULK_SYMBOL_FIELD = "inter_shrn_iscd"
_BULK_MAX_SYMBOLS = 30
_LATENCY_DOWNGRADE_SEC = 0.3


def _nearest_rank(values: list[float], quantile: float) -> float:
    """Nearest-rank percentile; N=20 p95 is the 19th ordered observation."""
    ordered = sorted(values)
    rank = math.ceil(quantile * len(ordered))
    return ordered[max(0, min(len(ordered) - 1, rank - 1))]


def _parse_params(items: list[str]) -> dict[str, str]:
    params: dict[str, str] = {}
    for item in items:
        key, sep, value = item.partition("=")
        if not sep or not key.strip():
            raise ValueError(f"parameter must be KEY=VALUE, got {item!r}")
        params[key.strip()] = value
    return params


def _response_rows(envelope: dict) -> tuple[str | None, list[dict]]:
    candidates: list[tuple[str, list[dict]]] = []
    for key in ("output", "output1", "output2"):
        value = envelope.get(key)
        if isinstance(value, list):
            candidates.append(
                (key, [row for row in value if isinstance(row, dict)])
            )
        elif isinstance(value, dict):
            candidates.append((key, [value]))

    return max(
        candidates,
        key=lambda item: len(item[1]),
        default=(None, []),
    )


def probe(
    env_file: str,
    ticker: str,
    samples: int,
    bulk_path: str | None,
    bulk_param_items: list[str],
    bulk_symbol_field: str | None,
) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    price_params = {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": ticker,
    }

    latencies: list[float] = []
    print(
        "=== KIS inquire-price latency probe "
        f"(ticker={ticker}, N={samples}, read-only) ==="
    )

    for index in range(1, samples + 1):
        started = time.perf_counter()
        payload = client.query(
            tr_id=client.config.tr_ids.price,
            path=_PRICE_PATH,
            params=price_params,
        )
        elapsed = time.perf_counter() - started

        output = payload.get("output")
        if not isinstance(output, dict):
            raise RuntimeError(
                f"sample {index}: inquire-price output is not a dict "
                f"(rt_cd={payload.get('rt_cd')!r}, "
                f"msg={payload.get('msg1')!r})"
            )

        latencies.append(elapsed)
        print(
            f"[price {index:02d}/{samples:02d}] "
            f"{elapsed:.6f}s stck_prpr={output.get('stck_prpr')}"
        )

    p50 = statistics.median(latencies)
    p95 = _nearest_rank(latencies, 0.95)

    print(
        "[price-summary] "
        f"min={min(latencies):.6f}s "
        f"p50={p50:.6f}s "
        f"p95(nearest-rank)={p95:.6f}s "
        f"max={max(latencies):.6f}s"
    )

    # SH-2.5-A decision rule:
    # If p95 <= 0.3 s/call, the three old freshness-S2 concerns are downgradable.
    latency_ok = p95 <= _LATENCY_DOWNGRADE_SEC
    print(
        "[decision] "
        + (
            "DOWNGRADABLE: p95 <= 0.300000s/call"
            if latency_ok
            else "NOT DOWNGRADABLE: p95 > 0.300000s/call"
        )
    )

    # path/params/응답필드는 KIS 공식 저장소로 확정됐다(위 _BULK_PATH 주석) — 더 이상 fail-closed 가
    # 아니다. --bulk-path/--bulk-param 은 override 로만 남긴다(문서가 바뀌면 실측으로 덮어쓰기).
    path = bulk_path or _BULK_PATH
    try:
        overrides = _parse_params(bulk_param_items)
    except ValueError as exc:
        print(f"[bulk] INVALID params: {exc}")
        return 2

    if overrides:
        bulk_params = overrides
        symbols_probed = None
    else:
        # 확정 계약대로 ticker 를 30종목 배치로 채운다(같은 종목 반복 = 응답 dedup 특성도 함께 관측).
        symbols_probed = [ticker] * _BULK_MAX_SYMBOLS
        bulk_params = {}
        for i, sym in enumerate(symbols_probed, start=1):
            bulk_params[f"FID_COND_MRKT_DIV_CODE_{i}"] = "J"
            bulk_params[f"FID_INPUT_ISCD_{i}"] = sym
        print(f"[bulk] 확정 계약 사용: path={path} · {_BULK_MAX_SYMBOLS}종목 배치(FID_*_1..30)")

    started = time.perf_counter()
    bulk_payload = client.query(
        tr_id=_BULK_TR_ID,
        path=path,
        params=bulk_params,
    )
    bulk_elapsed = time.perf_counter() - started

    section, rows = _response_rows(bulk_payload)
    print(
        f"[bulk] tr={_BULK_TR_ID} path={path!r} "
        f"latency={bulk_elapsed:.6f}s section={section!r} "
        f"returned_rows={len(rows)} "
        f"rt_cd={bulk_payload.get('rt_cd')!r}"
    )

    if rows:
        print(
            f"[bulk] first-row fields({len(rows[0])}): "
            f"{sorted(rows[0])}"
        )

    bulk_symbol_field = bulk_symbol_field or _BULK_SYMBOL_FIELD
    if bulk_symbol_field:
        symbols = {
            str(row.get(bulk_symbol_field)).strip()
            for row in rows
            if row.get(bulk_symbol_field) not in (None, "")
        }
        print(
            f"[bulk] symbol_field={bulk_symbol_field!r} "
            f"distinct_symbols={len(symbols)}"
        )
        bulk_ok = bool(symbols)
    else:
        print(
            "[bulk] distinct_symbols=UNVERIFIED: pass the KIS-doc-confirmed "
            "--bulk-symbol-field to count symbol identities"
        )
        bulk_ok = bool(rows)

    return 0 if latency_ok and bulk_ok else 1


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="KIS inquire-price xN + bulk quote latency probe"
    )
    ap.add_argument(
        "--env-file",
        default="env/trade.env",
        help="trade.env (KIS keys)",
    )
    ap.add_argument(
        "--ticker",
        default="005930",
        help="6-digit KR symbol",
    )
    ap.add_argument(
        "--samples",
        type=int,
        default=20,
        help="sequential inquire-price calls",
    )
    ap.add_argument(
        "--bulk-path",
        help=(
            "UNVERIFIED until reviewed against KIS docs: "
            "FHKST11300006 endpoint path"
        ),
    )
    ap.add_argument(
        "--bulk-param",
        action="append",
        default=[],
        metavar="KEY=VALUE",
        help=(
            "UNVERIFIED until reviewed; repeat for every exact "
            "KIS request parameter"
        ),
    )
    ap.add_argument(
        "--bulk-symbol-field",
        help=(
            "KIS-doc-confirmed response field used to count "
            "distinct returned symbols"
        ),
    )
    ap.add_argument("--log-json", action="store_true")
    args = ap.parse_args(argv)

    if args.samples < 2:
        ap.error("--samples must be >= 2")

    configure_logging(level="INFO", json_output=args.log_json)
    return probe(
        args.env_file,
        args.ticker,
        args.samples,
        args.bulk_path,
        args.bulk_param,
        args.bulk_symbol_field,
    )


if __name__ == "__main__":
    raise SystemExit(main())
