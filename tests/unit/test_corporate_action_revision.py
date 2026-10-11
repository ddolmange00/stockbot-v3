"""`scripts/ops/deploy/corporate_action_revision.py` — the trial's corporate-action label by content."""
from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "ops" / "deploy" / "corporate_action_revision.py"


def _load():
    spec = importlib.util.spec_from_file_location("corporate_action_revision", _SCRIPT)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _partition(root: Path, rel: str, generation: int, manifest: bytes) -> Path:
    folder = root / rel
    (folder / "_manifests").mkdir(parents=True)
    (folder / "CURRENT").write_text(f"{generation}\n", encoding="utf-8")
    (folder / "_manifests" / f"gen-{generation:010d}.json").write_bytes(manifest)
    return folder


def _lake(root: Path) -> Path:
    lake = root / "lake"
    _partition(lake, "corporate_actions/market=US/period=2026", 13, b'{"files": ["a"]}')
    _partition(lake, "corporate_actions/market=KR/period=2026", 4, b'{"files": ["b"]}')
    _partition(lake, "break_verdicts/market=US/period=2026", 3, b'{"files": ["c"]}')
    _partition(lake, "symbol_master/market=US/period=2026", 10, b'{"files": ["d"]}')
    return lake


def _repo(root: Path, rule: str = "price-policy.2026-10-11.8") -> Path:
    source = root / "repo" / "rust" / "stock-data" / "src" / "adjust" / "view.rs"
    source.parent.mkdir(parents=True)
    source.write_text(f'/// doc\npub const PRICE_POLICY_RULE: &str = "{rule}";\n', encoding="utf-8")
    return root / "repo"


def test_the_label_is_the_release_rule_and_a_digest_of_every_committed_partition(tmp_path):
    module = _load()
    lake, repo = _lake(tmp_path), _repo(tmp_path)
    label = module.revision(lake, repo)
    rule, digest = label.split("|ledger-sha256:")
    assert rule == "price-policy.2026-10-11.8" and len(digest) == 16
    assert module.revision(lake, repo) == label  # read-only and stable
    lines = module.ledger_lines(lake)
    assert [line.split(" ")[0] for line in lines] == [
        "break_verdicts/market=US/period=2026",
        "corporate_actions/market=KR/period=2026",
        "corporate_actions/market=US/period=2026",
        "symbol_master/market=US/period=2026",
    ]


def test_a_new_generation_or_a_new_rule_changes_the_label(tmp_path):
    module = _load()
    lake, repo = _lake(tmp_path), _repo(tmp_path)
    before = module.revision(lake, repo)
    folder = lake / "corporate_actions" / "market=US" / "period=2026"
    (folder / "_manifests" / "gen-0000000014.json").write_bytes(b'{"files": ["a", "e"]}')
    (folder / "CURRENT").write_text("14\n", encoding="utf-8")
    moved = module.revision(lake, repo)
    assert moved != before and moved.startswith("price-policy.2026-10-11.8|")
    (repo / "rust" / "stock-data" / "src" / "adjust" / "view.rs").write_text(
        'pub const PRICE_POLICY_RULE: &str = "price-policy.2026-10-11.9";\n', encoding="utf-8"
    )
    assert module.revision(lake, repo).startswith("price-policy.2026-10-11.9|")


def test_a_generation_without_its_manifest_or_a_missing_rule_is_refused(tmp_path):
    module = _load()
    lake, repo = _lake(tmp_path), _repo(tmp_path)
    (lake / "symbol_master" / "market=US" / "period=2026" / "CURRENT").write_text("11\n", encoding="utf-8")
    with pytest.raises(module.Refused, match="without a manifest"):
        module.revision(lake, repo)
    assert module.main(["--lake-root", str(lake), "--repo", str(repo)]) == module.EXIT_REFUSED
    with pytest.raises(module.Refused, match="cannot read"):
        module.policy_rule(tmp_path / "no-checkout")
    bare = _repo(tmp_path / "bare")
    (bare / "rust" / "stock-data" / "src" / "adjust" / "view.rs").write_text("// no rule\n", encoding="utf-8")
    with pytest.raises(module.Refused, match="expected one PRICE_POLICY_RULE"):
        module.policy_rule(bare)
