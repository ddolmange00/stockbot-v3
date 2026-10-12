"""One-off read-only probe for STR-32 WP5 (PB-MOM intraday discovery, `plan/impl/STR-32-playbooks.md` §3):
the KR ranking TRs a minute snapshot would read, answered from KIS quote responses. Nothing is written to the
lake or to any store.

Questions (run during the regular session, 09:00-15:30 KST):

1. ``volume`` — ``FHPST01710000`` volume-rank and ``fluctuation`` — ``FHPST01700000`` change-rate rank, with the
   parameter sets the legacy client received ``rt_cd=0`` for (2026-07-22, ``scripts/probe_kis_krx_replacement.py``;
   the deleted ``stockbot/markets/kr/sources/kis_ranking.py``, last at 174eea55^ — case kept as it was): how many rows
   (the legacy client saw 30, no continuation), which fields (only the ticker and the name were ever confirmed),
   and whether ``FID_INPUT_ISCD`` 0001 / 1001 split KOSPI / KOSDAQ.
2. ``power`` — ``FHPST01680000`` volume-power (execution-strength rank): **never called in this repository**; the
   parameter set below is the KIS sample's as remembered, unverified — the probe records the server's answer
   (``rt_cd`` / ``msg_cd`` / ``msg1``) either way.
3. Latency per call and whether three rounds a minute apart return different rows (a snapshot moves).

Credentials: the data jobs' producer view (``_common.producer_settings`` — trading names dropped, the account-less
``KIS_QUOTE_*`` split kept) and ``build_quote_client``; no value is printed or written. Output: one JSON line per
call under ``data/state/logs/probe_kr_rank/<UTC stamp>.jsonl`` (rows, field names, the first three rows as
answered — public market data) plus the job log. Calls are paced (default 0.2 s apart, 5/s — below the
collector's 8/s share of the key): 9 calls a round, 3 rounds.

    C:\\stock\\bin\\data-job.cmd probe_kr_rank [--rounds 3] [--gap-s 60]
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

JOB = "probe_kr_rank"

VOLUME = ("/uapi/domestic-stock/v1/quotations/volume-rank", "FHPST01710000")
VOLUME_PARAMS = {
    "FID_COND_MRKT_DIV_CODE": "J", "FID_COND_SCR_DIV_CODE": "20171",
    "FID_INPUT_ISCD": "0000", "FID_DIV_CLS_CODE": "0", "FID_BLNG_CLS_CODE": "0",
    "FID_TRGT_CLS_CODE": "111111111", "FID_TRGT_EXLS_CLS_CODE": "000000",
    "FID_INPUT_PRICE_1": "", "FID_INPUT_PRICE_2": "", "FID_VOL_CNT": "",
    "FID_INPUT_DATE_1": "",
}
FLUCT = ("/uapi/domestic-stock/v1/ranking/fluctuation", "FHPST01700000")
FLUCT_PARAMS = {
    "fid_cond_mrkt_div_code": "J", "fid_cond_scr_div_code": "20170",
    "fid_input_iscd": "0000", "fid_rank_sort_cls_code": "0",
    "fid_input_cnt_1": "0", "fid_prc_cls_code": "0", "fid_input_price_1": "",
    "fid_input_price_2": "", "fid_vol_cnt": "", "fid_trgt_cls_code": "0",
    "fid_trgt_exls_cls_code": "0", "fid_div_cls_code": "0", "fid_rsfl_rate1": "",
    "fid_rsfl_rate2": "",
}
#: Unverified (module doc, question 2).
POWER = ("/uapi/domestic-stock/v1/ranking/volume-power", "FHPST01680000")
POWER_PARAMS = {
    "fid_trgt_exls_cls_code": "0", "fid_cond_mrkt_div_code": "J", "fid_cond_scr_div_code": "20168",
    "fid_input_iscd": "0000", "fid_div_cls_code": "0", "fid_input_price_1": "", "fid_input_price_2": "",
    "fid_vol_cnt": "", "fid_trgt_cls_code": "0",
}
#: (kind, endpoint, params, the market-code key of that parameter set).
CALLS = (
    ("volume", VOLUME, VOLUME_PARAMS, "FID_INPUT_ISCD"),
    ("fluctuation", FLUCT, FLUCT_PARAMS, "fid_input_iscd"),
    ("power", POWER, POWER_PARAMS, "fid_input_iscd"),
)
MARKETS = ("0000", "0001", "1001")


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog=f"data_jobs/{JOB}.py", description=__doc__.split("\n")[0])
    add_common_arguments(parser)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--gap-s", type=float, default=60.0, help="seconds between rounds")
    parser.add_argument("--pause-s", type=float, default=0.2)
    return parser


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
        for round_no in range(args.rounds):
            if round_no:
                time.sleep(args.gap_s)
            for kind, (path, tr), params, market_key in CALLS:
                for market in MARKETS:
                    asked = {**params, market_key: market}
                    started = time.perf_counter()
                    try:
                        payload, error = client.query(tr_id=tr, path=path, params=asked), None
                    except Exception as exc:  # recorded: the probe's answer is the per-call outcome
                        payload, error = None, f"{type(exc).__name__}: {redact(str(exc))}"
                    row = {"round": round_no, "kind": kind, "tr": tr, "market": market,
                           "at_utc": datetime.now(UTC).isoformat(),
                           "latency_s": round(time.perf_counter() - started, 4)}
                    if payload is None:
                        failures += 1
                        row["error"] = error
                    else:
                        output = payload.get("output")
                        rows = [r for r in output if isinstance(r, dict)] if isinstance(output, list) else []
                        row.update({"rt_cd": payload.get("rt_cd"), "msg_cd": payload.get("msg_cd"),
                                    "msg1": (payload.get("msg1") or "")[:80], "rows": len(rows),
                                    "fields": sorted(rows[0]) if rows else [], "first": rows[:3]})
                        if payload.get("rt_cd") != "0":
                            failures += 1
                    with out.open("a", encoding="utf-8") as handle:
                        handle.write(json.dumps(row, ensure_ascii=False) + "\n")
                    log(f"[{JOB}] r{round_no} {kind} {market}: rt_cd={row.get('rt_cd')} rows={row.get('rows')} "
                        f"{row['latency_s']}s{' ' + row['error'] if 'error' in row else ''}")
                    time.sleep(args.pause_s)
        log(f"[{JOB}] results {out} ; failures {failures}")
        return EXIT_OK if failures == 0 else EXIT_PROVIDER

    return run_job(JOB, state_dir, body)


if __name__ == "__main__":
    raise SystemExit(main())
