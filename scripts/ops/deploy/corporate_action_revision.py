#!/usr/bin/env python3
"""The Shadow trial's corporate-action revision label, by content (lead 2026-10-11, readiness follow-up ④).

    C:\\stock\\venv-desk\\Scripts\\python.exe scripts\\ops\\deploy\\corporate_action_revision.py
        --lake-root C:\\Users\\ddolm\\orca\\stockbot-v3\\data\\lake\\canonical [--repo <release checkout>]

Prints ``<PRICE_POLICY_RULE>|ledger-sha256:<16 hex>`` for ``deploy.toml`` ``[runner]
corporate_action_revision``, computed read-only right before ``stockctl deploy init``.

Why: the label is a free-form axis of the trial's replay identity (``stock_runtime::replay``: only
non-blank). The trial's lake pins hold the market-data generations a session read (bars, the tape),
never the ledger's (``runner.rs`` ``identity``). So this label is the trial's only record of which
ledger the price-basis view stood on. It stayed ``lake-d1:as-committed-2026-09-26`` while the ledger
and the view's rules moved.

* The rule part is the release's ``stock_data::adjust::PRICE_POLICY_RULE``, read from the checkout
  being installed (``rust/stock-data/src/adjust/view.rs``). The wheel does not expose it, and the view's
  rules are the build's.
* The digest covers every committed partition of the three datasets the view reads:
  ``corporate_actions`` (the ledger), ``break_verdicts`` (the fact-checked breaks) and ``symbol_master``
  (the ticker windows the ledger is reached by). One line per partition,
  ``<dataset>/<partition> gen=<CURRENT> manifest=<sha256 of that generation's manifest bytes>``, sorted,
  then SHA-256. A manifest records its files' hashes, so the label names the content, the same way the
  universe axis is ``instruments-sha256:`` (``deploy.rs``).

Refused rather than guessed: a dataset folder that is missing, a partition whose ``CURRENT`` names a
generation without a manifest, or a release source without the constant (exit 2). Nothing is
written. Judgement authority 0.
"""
from __future__ import annotations

import argparse
import hashlib
import re
import sys
from pathlib import Path

DATASETS = ("corporate_actions", "break_verdicts", "symbol_master")
POLICY_SOURCE = Path("rust") / "stock-data" / "src" / "adjust" / "view.rs"
POLICY_PATTERN = re.compile(r'pub const PRICE_POLICY_RULE: &str = "([^"]+)";')
EXIT_OK, EXIT_REFUSED = 0, 2


class Refused(ValueError):
    """The label cannot be computed from what is on disk."""


def policy_rule(repo: Path) -> str:
    """The release's ``PRICE_POLICY_RULE`` (module doc)."""
    source = repo / POLICY_SOURCE
    try:
        text = source.read_text(encoding="utf-8")
    except OSError as exc:
        raise Refused(f"cannot read {source}: {exc}") from exc
    found = POLICY_PATTERN.findall(text)
    if len(found) != 1:
        raise Refused(f"{source}: expected one PRICE_POLICY_RULE constant, found {len(found)}")
    return found[0]


def ledger_lines(lake_root: Path) -> list[str]:
    """One line per committed partition of :data:`DATASETS`, sorted (module doc)."""
    lines: list[str] = []
    for dataset in DATASETS:
        base = lake_root / dataset
        if not base.is_dir():
            raise Refused(f"no {dataset} dataset under {lake_root}")
        for current in sorted(base.rglob("CURRENT")):
            partition = current.parent
            generation = int(current.read_text(encoding="utf-8").strip())
            manifest = partition / "_manifests" / f"gen-{generation:010d}.json"
            if not manifest.is_file():
                raise Refused(f"{partition}: CURRENT names generation {generation} without a manifest")
            digest = hashlib.sha256(manifest.read_bytes()).hexdigest()
            rel = partition.relative_to(lake_root).as_posix()
            lines.append(f"{rel} gen={generation} manifest={digest}")
    return sorted(lines)


def revision(lake_root: Path, repo: Path) -> str:
    """The label (module doc)."""
    rule = policy_rule(repo)
    digest = hashlib.sha256("\n".join(ledger_lines(lake_root)).encode("utf-8")).hexdigest()
    return f"{rule}|ledger-sha256:{digest[:16]}"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--lake-root", required=True, help="the canonical lake root")
    parser.add_argument(
        "--repo", default=str(Path(__file__).resolve().parents[3]),
        help="the release checkout whose PRICE_POLICY_RULE is installed (default: this repository)",
    )
    args = parser.parse_args(argv)
    try:
        print(revision(Path(args.lake_root), Path(args.repo)))
    except Refused as exc:
        print(f"refused: {exc}", file=sys.stderr)
        return EXIT_REFUSED
    return EXIT_OK


if __name__ == "__main__":
    raise SystemExit(main())
