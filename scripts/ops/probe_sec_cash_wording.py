"""Read-only probe (INSTALL-20261104b #4/#5, LXP 11-04): one filer's 8-Ks since a date, each primary document's
sentences that name a dollar figure beside a merger / delisting word, and what the poll's readers make of it
(``sec_listing_notice.reading`` · ``merger_agreement_reading`` · ``cash_per_share``) — so a reader that misses the
cash a share can be fixed against the filing's own wording.

Reads SEC only (submissions JSON + the primary documents), at most --max-docs documents, 0.25 s apart; writes
nothing but its own output file. The User-Agent is the process' SEC_USER_AGENT (the data jobs' name).

    $env:PYTHONPATH = "C:\\Users\\ddolm\\orca\\stockbot-v3\\python;C:\\Users\\ddolm\\orca\\stockbot-v3"
    C:\\stock\\venv-dev\\Scripts\\python.exe scripts\\ops\\probe_sec_cash_wording.py --cik 910108 --since 2026-07-01
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import time
import urllib.request
from pathlib import Path

from stockbot_io.providers.us import sec_listing_notice as notice

WORDS = re.compile(r"merger|acquir|delist|consideration|right to receive|per share|tender offer", re.I)


def get(url: str, agent: str) -> bytes:
    req = urllib.request.Request(url, headers={"User-Agent": agent, "Accept-Encoding": "identity"})
    with urllib.request.urlopen(req, timeout=30) as resp:
        return resp.read()


def sentences(text: str) -> list[str]:
    parts = re.split(r"(?<=[.;])\s+", re.sub(r"\s+", " ", text))
    return [p.strip() for p in parts if "$" in p and WORDS.search(p)]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--cik", type=int, required=True)
    parser.add_argument("--since", default="2026-07-01")
    parser.add_argument("--max-docs", type=int, default=12)
    parser.add_argument("--out", default=r"C:\stock\tmp\sec_cash_wording.txt")
    args = parser.parse_args(argv)
    agent = os.environ.get("SEC_USER_AGENT", "").strip()
    if not agent:
        print("SEC_USER_AGENT is not set in this process", file=sys.stderr)
        return 2
    subs = json.loads(get(f"https://data.sec.gov/submissions/CIK{args.cik:010d}.json", agent))
    recent = subs["filings"]["recent"]
    lines: list[str] = [f"cik {args.cik} {subs.get('name')} since {args.since}"]
    done = 0
    for i, form in enumerate(recent["form"]):
        if not form.startswith("8-K") or recent["filingDate"][i] < args.since or done >= args.max_docs:
            continue
        accession, document = recent["accessionNumber"][i], recent["primaryDocument"][i]
        items = recent.get("items", [""] * len(recent["form"]))[i]
        url = f"https://www.sec.gov/Archives/edgar/data/{args.cik}/{accession.replace('-', '')}/{document}"
        time.sleep(0.25)
        try:
            raw = get(url, agent)
        except Exception as exc:  # a probe: say what failed and go on
            lines.append(f"\n== {recent['filingDate'][i]} {accession} {form} items {items} — read failed: {exc}")
            continue
        done += 1
        lines.append(f"\n== {recent['filingDate'][i]} {accession} {form} items {items} {document}")
        lines.append(f"   cash_per_share        = {notice.cash_per_share(raw)}")
        if "3.01" in items:
            r = notice.reading(raw, document)
            lines.append(f"   3.01 reading          = {r['class']} {r.get('cash_per_share')}")
        if "1.01" in items:
            r = notice.merger_agreement_reading(raw, document)
            lines.append(f"   1.01 reading          = {r['class']} {r.get('cash_per_share')} evidence={r.get('evidence')}")
        for s in sentences(notice.document_text(raw))[:12]:
            lines.append(f"   > {s[:400]}")
    Path(args.out).parent.mkdir(parents=True, exist_ok=True)
    Path(args.out).write_text("\n".join(lines) + "\n", encoding="utf-8")
    print("\n".join(lines))
    print(f"\n(written to {args.out})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
