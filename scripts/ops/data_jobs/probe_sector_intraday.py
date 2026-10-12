"""One-off read-only probe for the briefing memo §8 (docs/research/2026-10-12-briefing-split-atlas-memo.md).

Two questions, both answered from KIS quote responses; nothing is written to the lake or to any store:

1. ``industry`` — do the atlas KR fields' KIS industry codes (``config/atlas_taxonomy.v1.json``
   ``kr_fields[].kis_codes``: 24 KOSPI + 22 KOSDAQ) answer ``FHPUP02100000`` (inquire-index-price,
   ``FID_COND_MRKT_DIV_CODE=U``) with the index value, its change rate and the advance/decline counts
   the market-context provider reads for 0001/1001 (``python/stockbot_io/providers/kr/kis_market_context.py``)?
   And are the KOSPI codes in the one ``FHPUP02140000`` call the desk already makes (38 rows)?
2. ``bulk`` — ``FHKST11300006`` (intstock-multprice, 30 codes a call; the contract in
   ``scripts/probe_kis_call_latency.py``): latency per call, rows, fields, and whether a change rate
   and a volume come back — the cost of a whole-KR intraday sweep.

Credentials: the data jobs' producer view (``_common.producer_settings`` — trading names dropped, the
account-less ``KIS_QUOTE_*`` split kept) and ``build_quote_client``; no value is printed or written.
Output: one JSON line per call under ``data/state/logs/probe_sector_intraday/<UTC stamp>.jsonl`` plus the
job log. Calls are paced (default 0.2 s apart, 5/s - below the collector's 8/s share of the key).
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
    JobLog,
    add_common_arguments,
    enter_cwd,
    producer_settings,
    redact,
    run_job,
)

JOB = "probe_sector_intraday"

INDEX_PRICE = ("/uapi/domestic-stock/v1/quotations/inquire-index-price", "FHPUP02100000")
CATEGORY = ("/uapi/domestic-stock/v1/quotations/inquire-index-category-price", "FHPUP02140000")
CATEGORY_KOSPI = {
    "FID_COND_MRKT_DIV_CODE": "U",
    "FID_INPUT_ISCD": "0001",
    "FID_COND_SCR_DIV_CODE": "20214",
    "FID_MRKT_CLS_CODE": "K",
    "FID_BLNG_CLS_CODE": "0",
}
BULK = ("/uapi/domestic-stock/v1/quotations/intstock-multprice", "FHKST11300006")
BULK_MAX = 30
#: Fields the memo needs from an industry answer (the market-context provider's names).
INDEX_FIELDS = ("bstp_nmix_prpr", "bstp_nmix_prdy_ctrt", "ascn_issu_cnt", "down_issu_cnt",
                "stnr_issu_cnt", "uplm_issu_cnt", "lslm_issu_cnt")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--part", choices=("industry", "bulk", "both"), default="both")
    parser.add_argument("--taxonomy", default="config/atlas_taxonomy.v1.json")
    parser.add_argument("--master", default="data/state/kis_sector_master.json",
                        help="KR codes for the bulk calls: the first ST codes of each board, in code order")
    parser.add_argument("--bulk-calls", type=int, default=3, help="bulk calls of 30 codes (default 3)")
    parser.add_argument("--pause-s", type=float, default=0.2)
    return parser


def bulk_codes(master_path: Path, calls: int) -> list[list[str]]:
    master = json.loads(master_path.read_text(encoding="utf-8"))
    boards = master["markets"]
    per_board = {name: sorted(code for code, row in rows.items() if len(row) > 1 and row[1] == "ST")
                 for name, rows in boards.items()}
    mixed: list[str] = []
    for i in range(max(len(v) for v in per_board.values())):
        for name in sorted(per_board):
            if i < len(per_board[name]):
                mixed.append(per_board[name][i])
    return [mixed[k * BULK_MAX:(k + 1) * BULK_MAX] for k in range(calls)]


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    enter_cwd(args.cwd)
    from stockbot.markets.kr.sources.kis_quote_feed import build_quote_client
    from stockbot.shared.paths import resolve_state_dir

    settings, missing = producer_settings(args.env_file)
    state_dir = resolve_state_dir(settings)
    out_dir = Path("data/state/logs") / JOB
    out_dir.mkdir(parents=True, exist_ok=True)
    out = out_dir / f"{datetime.now(UTC).strftime('%Y%m%dT%H%M%SZ')}.jsonl"

    def body(log: JobLog) -> int:
        if missing:
            log(f"[{JOB}] {missing}")
            return EXIT_PROVIDER
        client = build_quote_client(settings)
        failures = 0

        def call(kind: str, endpoint: tuple[str, str], params: dict[str, str], extra: dict) -> dict | None:
            nonlocal failures
            started = time.perf_counter()
            try:
                payload = client.query(tr_id=endpoint[1], path=endpoint[0], params=params)
                error = None
            except Exception as exc:  # recorded, not raised: the probe's answer is the per-call outcome
                payload, error = None, f"{type(exc).__name__}: {redact(str(exc))}"
            elapsed = time.perf_counter() - started
            row = {"kind": kind, "tr": endpoint[1], "latency_s": round(elapsed, 4), **extra}
            if payload is None:
                failures += 1
                row["error"] = error
            else:
                row["rt_cd"] = payload.get("rt_cd")
                row["msg_cd"] = payload.get("msg_cd")
                row["msg1"] = (payload.get("msg1") or "")[:80]
            with out.open("a", encoding="utf-8") as handle:
                handle.write(json.dumps({**row, **({"answer": answer_of(kind, payload)} if payload else {})},
                                        ensure_ascii=False) + "\n")
            time.sleep(args.pause_s)
            return payload

        def answer_of(kind: str, payload: dict) -> dict:
            if kind == "industry":
                output = payload.get("output")
                output = output[0] if isinstance(output, list) and output else output
                if not isinstance(output, dict):
                    return {"output": None}
                return {"fields": len(output), **{name: output.get(name) for name in INDEX_FIELDS},
                        "missing": [name for name in INDEX_FIELDS if name not in output]}
            if kind == "category":
                rows = payload.get("output2")
                rows = rows if isinstance(rows, list) else []
                return {"rows": len(rows), "codes": [r.get("bstp_cls_code") for r in rows if isinstance(r, dict)]}
            rows = payload.get("output")
            rows = [r for r in rows if isinstance(r, dict)] if isinstance(rows, list) else []
            return {"rows": len(rows), "fields": sorted(rows[0]) if rows else [],
                    "distinct": len({r.get("inter_shrn_iscd") for r in rows if r.get("inter_shrn_iscd")})}

        if args.part in ("industry", "both"):
            taxonomy = json.loads(Path(args.taxonomy).read_text(encoding="utf-8"))
            codes = sorted({code for field in taxonomy["kr_fields"] for code in field["kis_codes"]})
            log(f"[{JOB}] industry: {len(codes)} codes")
            answered = 0
            for code in codes:
                payload = call("industry", INDEX_PRICE, {"FID_COND_MRKT_DIV_CODE": "U", "FID_INPUT_ISCD": code},
                               {"code": code})
                answer = answer_of("industry", payload) if payload else {}
                if payload and payload.get("rt_cd") == "0" and not answer.get("missing") and answer.get("fields"):
                    answered += 1
            payload = call("category", CATEGORY, CATEGORY_KOSPI, {"code": "0001"})
            listed = set(answer_of("category", payload).get("codes", [])) if payload else set()
            kospi = [c for c in codes if c < "1000"]
            log(f"[{JOB}] industry: {answered}/{len(codes)} codes answered with every field; "
                f"KOSPI codes in the 38-row call: {sum(c in listed for c in kospi)}/{len(kospi)}")
        if args.part in ("bulk", "both"):
            groups = bulk_codes(Path(args.master), args.bulk_calls)
            for group in groups:
                params: dict[str, str] = {}
                for i, code in enumerate(group, start=1):
                    params[f"FID_COND_MRKT_DIV_CODE_{i}"] = "J"
                    params[f"FID_INPUT_ISCD_{i}"] = code
                call("bulk", BULK, params, {"asked": len(group)})
            log(f"[{JOB}] bulk: {len(groups)} calls of up to {BULK_MAX} codes")
        log(f"[{JOB}] results {out} ; call failures {failures}")
        return EXIT_OK if failures == 0 else EXIT_PROVIDER

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
