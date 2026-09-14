#!/usr/bin/env python3
"""KIS current-session price-band field discovery probe (SH-4.1b).

Calls the repository-confirmed inquire-price and orderbook endpoints only.
Prints every response key plus fields whose names suggest an upper limit,
lower limit, or reference price. No field is promoted to an authoritative
band source by this script alone.
"""
from __future__ import annotations

import argparse
import math
import sys
from pathlib import Path

_REPO = Path(__file__).resolve().parent.parent
# 파일 경로 실행(`python scripts/probe_kis_price_band.py`)은 repo root 가 sys.path 에 없어 trade
# import 가 실패한다 — 장중 1회성 probe 라 실행 형태로 넘어지면 그대로 시간 손실. 저장소 관례
# (run_eod_cohort.py 등)대로 root 선삽입해 `-m` 형태와 파일 경로 형태를 모두 지원한다.
if str(_REPO) not in sys.path:
    sys.path.insert(0, str(_REPO))

from stockbot.markets.kr.kr_tick import (  # noqa: E402
    is_kr_tick_aligned,
    kr_tick_size,
    round_to_kr_tick,
)
from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client  # noqa: E402
from stockbot.shared.utils.env_loader import TraderEnvGuard, load_env  # noqa: E402
from stockbot.shared.utils.logging import configure_logging  # noqa: E402

_PRICE_PATH = "/uapi/domestic-stock/v1/quotations/inquire-price"
_ORDERBOOK_PATH = (
    "/uapi/domestic-stock/v1/quotations/"
    "inquire-asking-price-exp-ccn"
)

# Repository parser-confirmed context. hgpr/lwpr are session high/low,
# not upper/lower price limits.
_KNOWN_CONTEXT_FIELDS = (
    "stck_prpr",
    "wghn_avrg_stck_prc",
    "stck_hgpr",
    "stck_lwpr",
    "acml_vol",
)

# Supplied as review candidates, but absent from current repo parsers/search.
_UNVERIFIED_CANDIDATE_FIELDS = (
    "stck_mxpr",
    "stck_llam",
    "stck_prdy_clpr",
)

_SUGGESTIVE_FRAGMENTS = (
    "mxpr",
    "llam",
    "prdy_clpr",
    "upper",
    "lower",
    "limit",
    "base",
    "상한",
    "하한",
    "기준",
)


def _sections(envelope: dict) -> list[tuple[str, list[dict]]]:
    sections: list[tuple[str, list[dict]]] = []

    for key in ("output", "output1", "output2"):
        value = envelope.get(key)
        if isinstance(value, dict):
            sections.append((key, [value]))
        elif isinstance(value, list):
            sections.append(
                (
                    key,
                    [row for row in value if isinstance(row, dict)],
                )
            )

    return sections


def _suggestive(field: str) -> bool:
    lowered = field.lower()
    return (
        field in _UNVERIFIED_CANDIDATE_FIELDS
        or any(fragment in lowered for fragment in _SUGGESTIVE_FRAGMENTS)
    )


def _positive_float(value: object) -> float | None:
    try:
        parsed = float(value)
    except (TypeError, ValueError):
        return None

    if not math.isfinite(parsed) or parsed <= 0.0:
        return None
    return parsed


def _print_tick_grid(field: str, raw: object) -> None:
    value = _positive_float(raw)
    if value is None:
        print(
            f"      tick-grid {field}: "
            "unavailable (not finite positive)"
        )
        return

    print(
        f"      tick-grid {field}: "
        f"tick={kr_tick_size(value)} "
        f"aligned={is_kr_tick_aligned(value)} "
        f"down={round_to_kr_tick(value, 'down')} "
        f"nearest={round_to_kr_tick(value, 'nearest')} "
        f"up={round_to_kr_tick(value, 'up')}"
    )


def _report_envelope(label: str, envelope: dict) -> bool:
    print(
        f"\n[{label}] rt_cd={envelope.get('rt_cd')!r} "
        f"msg={envelope.get('msg1')!r}"
    )

    found = False

    for section, rows in _sections(envelope):
        print(f"  {section}: rows={len(rows)}")

        for index, row in enumerate(rows):
            keys = sorted(row)
            print(
                f"    row[{index}] ALL fields({len(keys)}): {keys}"
            )

            context = {
                key: row.get(key)
                for key in _KNOWN_CONTEXT_FIELDS
                if key in row
            }
            if context:
                print(
                    f"    row[{index}] parser-known context: {context}"
                )

            matches = [
                (key, row.get(key))
                for key in keys
                if _suggestive(key)
            ]

            if not matches:
                print(
                    f"    row[{index}] "
                    "limit/reference-suggestive fields: NONE"
                )
                continue

            found = True
            print(
                f"    row[{index}] "
                "limit/reference-suggestive fields:"
            )

            for key, raw in matches:
                if key in _UNVERIFIED_CANDIDATE_FIELDS:
                    verification = "UNVERIFIED candidate name"
                else:
                    verification = "name-match only; semantics unverified"

                print(
                    f"      {key}={raw!r} ({verification})"
                )

                if key in _UNVERIFIED_CANDIDATE_FIELDS:
                    _print_tick_grid(key, raw)

    return found


def probe(env_file: str, ticker: str) -> int:
    settings = load_env(env_file)
    TraderEnvGuard.check(settings)
    client = build_quote_client(settings)

    params = {
        "FID_COND_MRKT_DIV_CODE": "J",
        "FID_INPUT_ISCD": ticker,
    }

    print(
        "=== KIS current-session price-band probe "
        f"(ticker={ticker}, read-only) ==="
    )

    price = client.query(
        tr_id=client.config.tr_ids.price,
        path=_PRICE_PATH,
        params=params,
    )
    orderbook = client.query(
        tr_id=client.config.tr_ids.orderbook,
        path=_ORDERBOOK_PATH,
        params=params,
    )

    found = _report_envelope("inquire-price", price)
    found = _report_envelope("orderbook", orderbook) or found

    if found:
        print(
            "\n[done] candidate fields printed; Monday values and "
            "semantics still require reviewer confirmation"
        )
        return 0

    print(
        "\n[done] INCONCLUSIVE: no limit/reference-suggestive "
        "field found in either response"
    )
    return 1


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(
        description="KIS current-session price-band field probe"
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
    ap.add_argument("--log-json", action="store_true")
    args = ap.parse_args(argv)

    configure_logging(level="INFO", json_output=args.log_json)
    return probe(args.env_file, args.ticker)


if __name__ == "__main__":
    raise SystemExit(main())
