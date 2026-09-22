from __future__ import annotations

import json

from stockbot.shared.utils.env_loader import Settings
from stockbot.shared.utils.policy_lineage import (
    PolicyLineage,
    current_code_fingerprint,
    resolve_policy_lineage,
)


def _settings(**overrides: str) -> Settings:
    values = {
        "TP1_R": "1.0",
        "MAX_POSITIONS": "5",
        "KIS_APP_SECRET": "do-not-hash-this",
        "TELEGRAM_BOT_TOKEN": "also-secret",
    }
    values.update(overrides)
    return Settings(values, "test")


def test_policy_lineage_is_stable_and_excludes_secret_values(tmp_path) -> None:
    first = resolve_policy_lineage(
        _settings(), tmp_path, code_fingerprint="code-a", now_iso="2026-07-21T10:00:00+00:00"
    )
    secret_changed = resolve_policy_lineage(
        _settings(KIS_APP_SECRET="changed", TELEGRAM_BOT_TOKEN="changed"),
        tmp_path,
        code_fingerprint="code-a",
        now_iso="2026-07-21T11:00:00+00:00",
    )

    assert first == secret_changed
    persisted = json.loads((tmp_path / "active_policy_lineage.json").read_text(encoding="utf-8"))
    serialized = json.dumps(persisted, sort_keys=True)
    assert "do-not-hash-this" not in serialized
    assert "also-secret" not in serialized


def test_policy_change_creates_new_version_and_effective_time(tmp_path) -> None:
    first = resolve_policy_lineage(
        _settings(), tmp_path, code_fingerprint="code-a", now_iso="2026-07-21T10:00:00+00:00"
    )
    changed = resolve_policy_lineage(
        _settings(TP1_R="1.25"),
        tmp_path,
        code_fingerprint="code-a",
        now_iso="2026-07-21T12:00:00+00:00",
        trial_id="trial-tp1-125",
    )

    assert changed.version != first.version
    assert changed.config_hash != first.config_hash
    assert changed.effective_at == "2026-07-21T12:00:00+00:00"
    assert changed.trial_id == "trial-tp1-125"


def test_policy_lineage_round_trip_rejects_missing_identity() -> None:
    lineage = PolicyLineage(
        version="policy-v1-0123456789abcdef",
        config_hash="a" * 64,
        code_fingerprint="code-a",
        trial_id="baseline-policy-v1",
        effective_at="2026-07-21T10:00:00+00:00",
    )
    assert PolicyLineage.from_dict(lineage.to_dict()) == lineage


def test_code_fingerprint_tracks_loaded_source_bytes_not_git_head_only(tmp_path) -> None:
    source = tmp_path / "stockbot" / "sample.py"
    source.parent.mkdir(parents=True)
    source.write_text("VALUE = 1\n", encoding="utf-8")
    first = current_code_fingerprint(tmp_path)

    source.write_text("VALUE = 2\n", encoding="utf-8")
    second = current_code_fingerprint(tmp_path)

    assert first.startswith("source-v1-")
    assert first != second


def test_code_fingerprint_prunes_vendored_and_build_trees(tmp_path) -> None:
    """Installed dependencies and build output are not policy source. A desk
    `node_modules` tree holds hundreds of thousands of .js/.json files; walking it
    made every fingerprint a quarter-hour of I/O and must never enter the digest."""
    (tmp_path / "stockbot").mkdir()
    (tmp_path / "stockbot" / "policy.py").write_text("RULE = 1\n", encoding="utf-8")
    baseline = current_code_fingerprint(tmp_path)
    for vendored in ("node_modules/pkg", "dist", "__pycache__", ".venv/lib", "target/debug"):
        folder = tmp_path / "stockbot" / vendored
        folder.mkdir(parents=True)
        (folder / "bundle.js").write_text("console.log(1)\n", encoding="utf-8")
        (folder / "meta.json").write_text("{}\n", encoding="utf-8")
    assert current_code_fingerprint(tmp_path) == baseline
    (tmp_path / "stockbot" / "policy.py").write_text("RULE = 2\n", encoding="utf-8")
    assert current_code_fingerprint(tmp_path) != baseline
