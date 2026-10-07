"""DAT-30 ⓓ — 교차 CIK 후보마다 SEC 승계 발행인 공시(8-K12B·8-K12G3) 증거(읽기 전용, 키 없음 · SEC UA 만).

    python -m scripts.research.us_successor_filings --links <dir>/us_same_issuer_links.csv \\
        --env-file env/trade.env --out <dir>/sec_submissions

레인 봉의 연속성은 교차 CIK 전환에서 증거가 약하다: 원천이 오늘 티커 아래 지금 보유자의 과거를 통째로 싣기 때문에
티커 재사용(GOLD 2019 = Randgold → Barrick)도 "연속"으로 보인다. 지주사 재편·재설립·본사 이전은 새 발행인이
**승계 발행인 신고**(Form 8-K12B · 8-K12G3, 12(b)/12(g) 승계)를 낸다 — 이것이 같은 증권이 이어졌다는 1차 근거다.

``--links`` 의 ``CANDIDATE_*`` 행마다 앞·뒤 CIK 의 ``data.sec.gov/submissions/CIK##########.json`` 을 받아(``<out>/CIK#.json.gz``,
있으면 다시 받지 않음 — 재개 가능, 초당 ≤ 5 요청) 뒤 CIK 의 승계 신고가 [앞 창 끝 - 120 일, 뒤 시작 + 60 일] 안에 있는지 본다.
``SEC_USER_AGENT`` **이름** 하나만 — 프로세스 환경 먼저, ``--env-file`` 에 있으면 그것이 덮는다(AGENTS §4). 출력 ``<out>/../us_successor_filings.csv``:
``ticker,old_id,new_id,old_ciks,new_ciks,new_start,successor_forms,successor_dates,accessions,new_cik_first_filing``.
종료코드: 0 · 1 사용법·자격 · 2 원천(받은 것은 남김, 다시 돌리면 이어 감).
"""

from __future__ import annotations

import argparse
import csv
import gzip
import json
import sys
import time
from collections.abc import Mapping
from datetime import date, timedelta
from pathlib import Path

import httpx
from stockbot_io.jobs._state_job import named_value

SUCCESSOR_FORMS = {"8-K12B", "8-K12B/A", "8-K12G3", "8-K12G3/A", "8-K15D5"}
URL = "https://data.sec.gov/submissions/CIK{cik}.json"
BEFORE, AFTER = timedelta(days=120), timedelta(days=60)


def fetch(cik: str, out: Path, client: httpx.Client, ua: str) -> dict | None:
    path = out / f"CIK{cik}.json.gz"
    if not path.is_file():
        resp = client.get(
            URL.format(cik=cik), headers={"User-Agent": ua, "Accept-Encoding": "gzip, deflate"}
        )
        if resp.status_code == 404:
            path.write_bytes(gzip.compress(b"null", mtime=0))
        else:
            resp.raise_for_status()
            json.loads(resp.content)
            path.write_bytes(gzip.compress(resp.content, mtime=0))
        time.sleep(0.2)
    return json.loads(gzip.decompress(path.read_bytes()))


def filings(doc: dict | None) -> list[tuple[str, date, str]]:
    """(form, filing date, accession) of the submissions' recent block (a new filer's whole life)."""
    if not doc:
        return []
    recent = (doc.get("filings") or {}).get("recent") or {}
    forms, dates, accs = (
        recent.get("form", []),
        recent.get("filingDate", []),
        recent.get("accessionNumber", []),
    )
    return [(f, date.fromisoformat(d), a) for f, d, a in zip(forms, dates, accs, strict=False) if d]


def main(
    argv: list[str] | None = None,
    *,
    http: httpx.Client | None = None,
    environ: Mapping[str, str] | None = None,
) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--links", required=True)
    ap.add_argument("--env-file", default=None)
    ap.add_argument("--ua-env", default="SEC_USER_AGENT")
    ap.add_argument("--out", required=True)
    args = ap.parse_args(argv)
    env_file = Path(args.env_file) if args.env_file else None
    ua = (
        named_value(args.ua_env, env_file, environ)
        if env_file is None or env_file.is_file()
        else ""
    )
    if "@" not in ua:
        where = env_file or "(env 파일 없음)"
        print(
            f"연락처 있는 {args.ua_env} 가 환경에도 {where} 에도 없다(SEC 공정 이용) exit=1",
            flush=True,
        )
        return 1
    with Path(args.links).open(encoding="utf-8", newline="") as fh:
        rows = [r for r in csv.DictReader(fh) if r["verdict"].startswith("CANDIDATE")]
    out = Path(args.out)
    out.mkdir(parents=True, exist_ok=True)
    client = http or httpx.Client(timeout=60.0, follow_redirects=True)
    docs: dict[str, dict | None] = {}
    try:
        for cik in sorted(
            {c for r in rows for c in (r["old_ciks"] + ";" + r["new_ciks"]).split(";") if c}
        ):
            docs[cik] = fetch(cik, out, client, ua)
    except (httpx.HTTPError, ValueError) as exc:
        print(
            f"SEC submissions: {type(exc).__name__}: {str(exc)[:160]} — 받은 {len(docs)} CIK 는 남김 exit=2",
            flush=True,
        )
        return 2
    result = []
    for r in rows:
        lo = date.fromisoformat(r["old_end"]) - BEFORE
        hi = date.fromisoformat(r["new_start"]) + AFTER
        hits, first = [], None
        for cik in [c for c in r["new_ciks"].split(";") if c]:
            fs = filings(docs.get(cik))
            if fs:
                first = min(first or fs[0][1], min(d for _, d, _ in fs))
            hits += [(f, d, a) for f, d, a in fs if f in SUCCESSOR_FORMS and lo <= d <= hi]
        hits.sort(key=lambda h: h[1])
        result.append(
            {
                "ticker": r["ticker"],
                "old_id": r["old_id"],
                "new_id": r["new_id"],
                "old_ciks": r["old_ciks"],
                "new_ciks": r["new_ciks"],
                "new_start": r["new_start"],
                "successor_forms": ";".join(h[0] for h in hits),
                "successor_dates": ";".join(h[1].isoformat() for h in hits),
                "accessions": ";".join(h[2] for h in hits),
                "new_cik_first_filing": first.isoformat() if first else "",
            }
        )
    target = out.parent / "us_successor_filings.csv"
    with target.open("w", encoding="utf-8", newline="") as fh:
        w = csv.DictWriter(fh, fieldnames=list(result[0]) if result else ["ticker"])
        w.writeheader()
        w.writerows(result)
    print(
        f"candidates {len(rows)} · CIKs {len(docs)} · with a successor filing "
        f"{sum(1 for x in result if x['successor_forms'])} → {target} exit=0",
        flush=True,
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
