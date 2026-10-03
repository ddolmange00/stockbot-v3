"""Regenerate ``disclosure_parity.json`` — the legacy disclosure verdicts that
``stock_strategy::disclosure`` must reproduce.

Run from the repository root with the project interpreter:

    .venv/Scripts/python.exe rust/stock-strategy/tests/fixtures/gen_disclosure_parity.py

Every legacy value comes from calling the real Python function; nothing is
re-implemented here:

* ``classify_disclosure`` — stockbot/markets/kr/signals/dart_disclosure.py
  (default ``DartSeverityParams``: block -70, warn -40, max_age_days 90)
* ``assess_recent_disclosures`` — the same module, with ``as_of``
* ``evaluate_news_invalidation`` — the legacy stockbot/position/news_invalidation.py (deleted in
  STR-25 (C); its verdict is frozen verbatim in ``news_invalidation_reference.py``), with
  the legacy default exit list (nine categories) and with the seven of
  ``STRATEGY.md`` §7-1 ⑤ (``malaise_categories`` narrowed, everything else
  default)

Inputs: ``disclosure_parity_titles.json`` (DART report names the
``acc_inputs.v1`` KR snapshots of 2026-09-28..10-02 held — every one naming a
category keyword or a reversal term and every 20th other one — plus curated
keyword and reversal cases; its ``source`` says so) and the window cases below.
Deterministic: re-running on an unchanged ``stockbot/`` rewrites the same bytes.
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[3]
sys.path.insert(0, str(REPO))
sys.path.insert(0, str(HERE))

from news_invalidation_reference import (  # noqa: E402
    NewsInvalidationParams,
    evaluate_news_invalidation,
)

from stockbot.markets.kr.signals.dart_disclosure import (  # noqa: E402
    DisclosureRecord,
    assess_recent_disclosures,
    classify_disclosure,
)

TITLES = HERE / "disclosure_parity_titles.json"
OUT = HERE / "disclosure_parity.json"

CANON_EXIT = frozenset(
    {
        "audit_rejection",
        "embezzlement",
        "delisting",
        "bankruptcy",
        "trading_halt",
        "capital_reduction",
        "rights_issue",
    }
)

# (name, as_of YYYYMMDD, [(rcept_dt, report_nm)]) — the legacy entry window.
WINDOWS = [
    ("none", "20261005", []),
    ("neutral_only", "20261005", [("20261002", "공정거래자율준수프로그램운영현황(안내공시)")]),
    ("block_yesterday", "20261005", [("20261002", "주요사항보고서(횡령ㆍ배임 혐의발생)")]),
    ("block_same_day", "20261005", [("20261005", "상장폐지사유발생")]),
    ("block_day_90", "20261005", [("20260707", "감사의견거절")]),
    ("block_day_91", "20261005", [("20260706", "감사의견거절")]),
    ("warn_only", "20261005", [("20261002", "주요사항보고서(유상증자결정)")]),
    ("halt_lifted", "20261005", [("20261002", "주권매매거래정지해제")]),
    (
        "warn_and_block",
        "20261005",
        [("20261001", "주요사항보고서(감자결정)"), ("20260915", "주권매매거래정지")],
    ),
    ("future_dated", "20261005", [("20261006", "부도발생")]),
]


def classification(c) -> dict:
    return {
        "category": c.category,
        "severity": c.severity,
        "matched_keyword": c.matched_keyword,
        "block_entry": c.block_entry,
        "warn": c.warn,
        "reversed": c.reversed_polarity,
    }


def main() -> None:
    titles = json.loads(TITLES.read_text(encoding="utf-8"))["titles"]
    legacy_exit = NewsInvalidationParams()
    canon_exit = NewsInvalidationParams(malaise_categories=CANON_EXIT)
    rows = []
    for title in titles:
        c = classify_disclosure(title)
        # One undated filing on its own (an unparsable date is kept, `_within_age`),
        # as the legacy monitor would assess the day.
        assessment = assess_recent_disclosures(
            [DisclosureRecord(report_nm=title)], as_of="20261005"
        )
        rows.append(
            {
                "title": title,
                **classification(c),
                "legacy_exit": evaluate_news_invalidation(assessment, legacy_exit).invalidated,
                "canon_exit": evaluate_news_invalidation(assessment, canon_exit).invalidated,
            }
        )
    windows = []
    for name, as_of, records in WINDOWS:
        assessment = assess_recent_disclosures(
            [DisclosureRecord(report_nm=t, rcept_dt=d) for d, t in records], as_of=as_of
        )
        windows.append(
            {
                "name": name,
                "as_of": as_of,
                "records": [{"rcept_dt": d, "report_nm": t} for d, t in records],
                "block_entry": assessment.block_entry,
                "min_severity": assessment.min_severity,
                "n_filings": assessment.n_filings,
            }
        )
    out = {
        "generator": "rust/stock-strategy/tests/fixtures/gen_disclosure_parity.py",
        "canon_exit": sorted(CANON_EXIT),
        "legacy_exit": sorted(legacy_exit.malaise_categories),
        "titles": rows,
        "windows": windows,
    }
    def compact(value) -> str:
        return json.dumps(value, ensure_ascii=False, separators=(",", ":"))

    # One object per line: the file diffs row by row when the legacy changes.
    lines = ["{"]
    for i, (key, value) in enumerate(out.items()):
        last = i == len(out) - 1
        if isinstance(value, list) and value and isinstance(value[0], dict):
            lines.append(f" {compact(key)}:[")
            lines.extend(
                f"  {compact(item)}{'' if j == len(value) - 1 else ','}"
                for j, item in enumerate(value)
            )
            lines.append(" ]" + ("" if last else ","))
        else:
            lines.append(f" {compact(key)}:{compact(value)}" + ("" if last else ","))
    lines.append("}")
    OUT.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(f"{OUT.name}: {len(rows)} titles, {len(windows)} windows")


if __name__ == "__main__":
    main()
