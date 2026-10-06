"""KIS 종목별 투자자매매동향(일별, FHPTJ04160001) 과거 깊이 실측 — STR-29 트랙 B 백필 전 1회성 조회.

기준일(`FID_INPUT_DATE_1`)을 받은 행 중 가장 오래된 날로 다시 넣어 과거로 넘긴다(`ingest_acc_inputs` 와 같은 방식).
빈 응답·오류·진전 없음·쪽 상한에서 멈추고, 쪽마다 요청 기준일·행 수·날짜 범위·값이 비거나 0인 행 수를 적는다.
첫 쪽은 응답 헤더 연속조회(`tr_cont`) 여부도 적는다. 시세 전용 키(`KIS_QUOTE_*`)만 쓰고 키 값은 출력하지 않는다.

    C:\\stock\\bin\\py-module.cmd scripts.research.kr_flow_depth_probe --symbols "005930,060310,087220,077280"
    (py-module.cmd 가 --env-file env\\trade.env 를 붙인다 — 예약 작업으로만 실행, 세션은 env 파일을 읽지 않는다)

출력 = data/research/kr-flow-depth-2026-10-06/probe.json (요약, 종목 몇 개 — 대량 저장 아님).
"""

from __future__ import annotations

import argparse
import json
import os
import sys
import time
from datetime import UTC, datetime
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
if str(REPO / "python") not in sys.path:
    sys.path.insert(0, str(REPO / "python"))

FLOW_PATH = "/uapi/domestic-stock/v1/quotations/investor-trade-by-stock-daily"
FLOW_TR = "FHPTJ04160001"
QUOTE_NAMES = ("KIS_QUOTE_APP_KEY", "KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL")
VALUE_KEYS = ("frgn_ntby_qty", "orgn_ntby_qty", "prsn_ntby_qty")


def log(msg: str) -> None:
    print(f"{time.strftime('%H:%M:%S')} {msg}", flush=True)


def page_summary(request_date: str, body: dict, more: bool | None) -> dict:
    rows = [r for r in (body.get("output2") or []) if isinstance(r, dict) and str(r.get("stck_bsop_date") or "").strip()]
    dates = sorted(str(r["stck_bsop_date"]).strip() for r in rows)

    def blank_or_zero(r: dict) -> bool:
        vals = [str(r.get(k) or "").strip() for k in VALUE_KEYS]
        return all(v in ("", "0") for v in vals)

    return {
        "request_date": request_date,
        "rows": len(rows),
        "min_date": dates[0] if dates else None,
        "max_date": dates[-1] if dates else None,
        "blank_or_zero_rows": sum(blank_or_zero(r) for r in rows),
        "tr_cont_more": more,
        "fields": sorted(rows[0].keys()) if rows else [],
    }


def probe_symbol(client, symbol: str, start: str, max_pages: int) -> dict:
    from stockbot_io.providers.base import ProviderError

    pages: list[dict] = []
    stop = "max_pages"
    date = start
    seen_oldest = None
    for i in range(max_pages):
        params = {"FID_COND_MRKT_DIV_CODE": "J", "FID_INPUT_ISCD": symbol, "FID_INPUT_DATE_1": date,
                  "FID_ORG_ADJ_PRC": "", "FID_ETC_CLS_CODE": ""}
        try:
            body, more = client.get_page(FLOW_PATH, FLOW_TR, params)
        except ProviderError as exc:
            pages.append({"request_date": date, "error": str(exc)[:300]})
            stop = "error"
            break
        s = page_summary(date, body, more if i == 0 else None)
        if i > 0:
            s.pop("fields")
        pages.append(s)
        if not s["rows"]:
            stop = "empty"
            break
        if seen_oldest is not None and s["min_date"] >= seen_oldest:
            stop = "no_progress"
            break
        seen_oldest = s["min_date"]
        date = s["min_date"]
    ok = [p for p in pages if p.get("rows")]
    oldest = min((p["min_date"] for p in ok), default=None)
    return {"symbol": symbol, "pages": len(pages), "stop": stop, "oldest_date": oldest,
            "rows_per_page": sorted({p["rows"] for p in ok}), "calls": len(pages), "page_log": pages}


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--symbols", required=True)
    ap.add_argument("--start", default="20261002", help="첫 기준일(거래일, YYYYMMDD)")
    ap.add_argument("--max-pages", type=int, default=170)
    ap.add_argument("--env-file", default=None)
    ap.add_argument("--data-root", default=str(REPO / "data"))
    ap.add_argument("--out", default=str(REPO / "data" / "research" / "kr-flow-depth-2026-10-06" / "probe.json"))
    a = ap.parse_args()

    import httpx

    from stockbot_io.jobs._state_job import read_env_file
    from stockbot_io.providers.kis import FORBIDDEN_QUOTE_VARS, KisQuoteClient, QuoteCredentials

    env = dict(os.environ)
    if a.env_file:
        loaded = read_env_file(Path(a.env_file), [*QUOTE_NAMES, *FORBIDDEN_QUOTE_VARS])
        env.update(loaded)
        log(f"env-file 에서 가져온 이름: {sorted(loaded)}")
    client = KisQuoteClient(QuoteCredentials.from_env(env), httpx.Client(), token_cache_dir=Path(a.data_root) / "state")
    t0 = time.time()
    results = []
    for sym in [s.strip() for s in a.symbols.split(",") if s.strip()]:
        r = probe_symbol(client, sym, a.start, a.max_pages)
        log(f"{sym}: {r['calls']}콜 · 가장 오래된 날 {r['oldest_date']} · 멈춤 {r['stop']} · 쪽당 행 {r['rows_per_page']}")
        results.append(r)
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    doc = {"schema": "kr_flow_depth_probe.v1", "tr": FLOW_TR, "run_at": datetime.now(UTC).isoformat(),
           "elapsed_s": round(time.time() - t0, 1), "start": a.start, "results": results}
    tmp = out.with_suffix(".tmp")
    tmp.write_text(json.dumps(doc, ensure_ascii=False, indent=1), encoding="utf-8")
    os.replace(tmp, out)
    log(f"→ {out} ({doc['elapsed_s']}s) exit=0")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
