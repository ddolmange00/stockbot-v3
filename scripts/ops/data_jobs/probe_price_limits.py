"""One-off read-only probe for STR-32 WP8: KRX 상한가·하한가 as KIS states them, to close the rounding `[U]` of
``rust/stock-data/src/order_price.rs`` ``kr_limit_prices`` (upper truncated, lower rounded up onto the tick grid).

For each code: ``FHKST01010100`` inquire-price (the call ``stockbot/markets/kr/feed/kis_feed.py`` already makes)
and only four fields of its ``output`` — ``stck_sdpr`` (기준가), ``stck_mxpr`` (상한가), ``stck_llam`` (하한가),
``stck_prpr`` (현재가). The answers become the golden of ``kr_limit_prices``. Nothing is written to the lake or to
any store. The legacy ``scripts/probe_kis_price_band.py`` cannot be used: it starts with ``TraderEnvGuard``, which
refuses every run once Rust holds the authority marker.

Credentials: the data jobs' producer view (``_common.producer_settings`` — trading names dropped, the account-less
``KIS_QUOTE_*`` split kept) and ``build_quote_client``; no value is printed or written.
Output: one JSON line per code under ``data/state/logs/probe_price_limits/<UTC stamp>.jsonl`` plus the job log.
Calls are paced (0.2 s apart). Default codes span the KRX tick bands (< 2,000 won up to ≥ 500,000 won).
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from _common import (
    EXIT_OK,
    EXIT_PROVIDER,
    EXIT_USAGE,
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    redact,
    run_job,
)

JOB = "probe_price_limits"
PRICE = ("/uapi/domestic-stock/v1/quotations/inquire-price", "FHKST01010100")
FIELDS = ("stck_sdpr", "stck_mxpr", "stck_llam", "stck_prpr")
#: Liquid names whose prices sit in different tick bands; any six-digit codes may be given instead.
DEFAULT_CODES = "005930,000660,035720,005490,034020,003490,010140,000880,001440,006400"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--codes", default=DEFAULT_CODES, help="comma-separated six-digit KR codes")
    parser.add_argument("--pause-s", type=float, default=0.2)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.shared.paths import resolve_state_dir

    codes = [c.strip() for c in args.codes.split(",") if c.strip()]
    settings, missing = producer_settings(args.env_file)
    state_dir = resolve_state_dir(settings)
    out_dir = Path("data/state/logs") / JOB
    out_dir.mkdir(parents=True, exist_ok=True)
    out = out_dir / f"{datetime.now(UTC).strftime('%Y%m%dT%H%M%SZ')}.jsonl"

    def body(log: JobLog) -> int:
        if not codes or any(len(c) != 6 or not c.isdigit() for c in codes):
            log(f"[{JOB}] --codes must be six-digit KR codes: {codes}")
            return EXIT_USAGE
        if missing:
            log(f"[{JOB}] {missing}")
            return EXIT_PROVIDER
        client = build_quote_client(settings)
        failures = 0
        for code in codes:
            started = time.perf_counter()
            row: dict = {"code": code, "tr": PRICE[1]}
            try:
                payload = client.query(tr_id=PRICE[1], path=PRICE[0],
                                       params={"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": code})
                output = payload.get("output") if isinstance(payload, dict) else None
                row.update({"rt_cd": payload.get("rt_cd"), "msg_cd": payload.get("msg_cd")})
                row["answer"] = {name: output.get(name) for name in FIELDS} if isinstance(output, dict) else None
                if row["answer"] is None or payload.get("rt_cd") != "0":
                    failures += 1
            except Exception as exc:  # recorded, not raised: the probe's answer is the per-call outcome
                failures += 1
                row["error"] = f"{type(exc).__name__}: {redact(str(exc))}"
            row["latency_s"] = round(time.perf_counter() - started, 4)
            with out.open("a", encoding="utf-8") as handle:
                handle.write(json.dumps(row, ensure_ascii=False) + "\n")
            answer = row.get("answer") or {}
            log(f"[{JOB}] {code}: 기준 {answer.get('stck_sdpr')} 상한 {answer.get('stck_mxpr')} "
                f"하한 {answer.get('stck_llam')}{' — ' + row['error'] if 'error' in row else ''}")
            time.sleep(args.pause_s)
        log(f"[{JOB}] results {out} ; failures {failures}/{len(codes)}")
        return EXIT_OK if failures == 0 else EXIT_PROVIDER

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
