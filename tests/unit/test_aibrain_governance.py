"""AB-0006 (c)(d): validate_meta 30일 loosening freeze + trial contract 강제.

importlib로 validate_state 로드 후 globals를 tmp aibrain으로 monkeypatch. loosen 이벤트는 hash-chain이
맞아야 validate_meta가 chain-break로 막지 않으므로, validate_meta와 동일한 sha256[:16] 체인을 구성한다.
"""
from __future__ import annotations

import hashlib
import importlib.util
import json
from pathlib import Path

_VALIDATE_PATH = Path(__file__).resolve().parents[2] / "scripts" / "aibrain" / "validate_state.py"


def _load():
    spec = importlib.util.spec_from_file_location("aibrain_vs_gov_test", _VALIDATE_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _scaffold(mod, root: Path) -> Path:
    brain = root / "aibrain"
    for d in ("state/backlog", "state/JOURNAL", "state/META_LOG", "state/locks", "state/trials"):
        (brain / d).mkdir(parents=True, exist_ok=True)
    (brain / "state" / "STATUS.md").write_text("# STATUS\n\n## backlog 요약\n> generated\n\n", "utf-8")
    mod.ROOT, mod.BRAIN = root, brain
    mod.BACKLOG = brain / "state" / "backlog"
    mod.LOCK = brain / "state" / "locks" / "project.lock"
    mod.STATUS = brain / "state" / "STATUS.md"
    mod.EVENTS = brain / "state" / "META_LOG" / "events.jsonl"
    mod.TRIALS = brain / "state" / "trials"
    return brain


def _write_chain(brain: Path, events: list[dict]):
    """validate_meta와 동일한 hash-chain으로 events.jsonl 작성(prev_hash 자동 연결)."""
    prev = "GENESIS"
    lines = []
    for e in events:
        e = {**e, "prev_hash": prev}
        lines.append(json.dumps(e, ensure_ascii=False))
        prev = hashlib.sha256(json.dumps(e, ensure_ascii=False, sort_keys=True).encode()).hexdigest()[:16]
    (brain / "state" / "META_LOG" / "events.jsonl").write_text("\n".join(lines) + "\n", "utf-8")


def _loosen(ts: str, score: float, trial_id: str = "T-001"):
    # T2 loosen so the T1/T0→owner rule doesn't interfere; isolates freeze/trial logic.
    return {
        "ts": ts, "change_class": "T2", "direction": "loosen", "loosening_score": score,
        "files": ["x.py"], "approved_by": "auto", "reviewer": "codex", "trial_id": trial_id,
        "rollback": "revert",
    }


def _write_trial(brain: Path, tid: str, *, complete: bool = True):
    body = {"trial_id": tid, "start": "2026-06-01", "sample_floor": 30,
            "success_metric": "lift>1.2", "rollback_trigger": "lift<1.0"}
    if not complete:
        body.pop("sample_floor")
    (brain / "state" / "trials" / f"{tid}.json").write_text(json.dumps(body), "utf-8")


def _meta_errs(mod):
    return mod.validate_meta()


# ---------------------------------------------------- (d) trial contract


def test_loosen_without_trial_file_fails(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_chain(brain, [_loosen("2026-06-08T00:00:00Z", 1.0, "T-404")])  # no trial file written
    assert any("contract 파일" in e for e in _meta_errs(mod))


def test_loosen_with_complete_trial_passes_trial_check(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001", complete=True)
    _write_chain(brain, [_loosen("2026-06-08T00:00:00Z", 1.0, "T-001")])
    errs = _meta_errs(mod)
    assert not any("contract 파일" in e or "동결필드" in e for e in errs), errs


def test_trial_missing_required_field_fails(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001", complete=False)  # missing sample_floor
    _write_chain(brain, [_loosen("2026-06-08T00:00:00Z", 1.0, "T-001")])
    assert any("동결필드 누락" in e for e in _meta_errs(mod))


# ---------------------------------------------------- (c) 30-day freeze


def test_cumulative_loosening_over_threshold_freezes(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001")
    # 3 loosen events within 30 days summing 6.0 > threshold 5.0 → FREEZE.
    _write_chain(brain, [
        _loosen("2026-06-01T00:00:00Z", 2.0),
        _loosen("2026-06-05T00:00:00Z", 2.0),
        _loosen("2026-06-08T00:00:00Z", 2.0),
    ])
    assert any("FREEZE" in e for e in _meta_errs(mod))


def test_cumulative_under_threshold_no_freeze(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001")
    _write_chain(brain, [
        _loosen("2026-06-01T00:00:00Z", 2.0),
        _loosen("2026-06-08T00:00:00Z", 2.0),
    ])  # sum 4.0 <= 5.0
    assert not any("FREEZE" in e for e in _meta_errs(mod))


def test_old_loosening_outside_window_excluded(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001")
    # an old big loosen (>30d before latest) must NOT count toward the window sum.
    _write_chain(brain, [
        _loosen("2026-01-01T00:00:00Z", 10.0),   # ancient — excluded
        _loosen("2026-06-08T00:00:00Z", 2.0),
    ])
    assert not any("FREEZE" in e for e in _meta_errs(mod))


# ---------------------------------------------------- Codex: ts/path bypass guards


def test_backdated_ts_is_rejected(tmp_path):
    # a later-appended loosen with an EARLIER ts than the prior event → backdate violation.
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001")
    _write_chain(brain, [
        _loosen("2026-06-08T00:00:00Z", 1.0),
        _loosen("2026-06-01T00:00:00Z", 1.0),   # ts goes BACKWARDS → reject
    ])
    assert any("역행" in e for e in _meta_errs(mod))


def test_loosen_unparseable_ts_fail_closed(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_trial(brain, "T-001")
    ev = _loosen("not-a-date", 9.0)
    _write_chain(brain, [ev])
    assert any("ts 파싱불가" in e for e in _meta_errs(mod))


def test_trial_id_path_traversal_rejected(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    _write_chain(brain, [_loosen("2026-06-08T00:00:00Z", 1.0, "../../etc/passwd")])
    assert any("path-traversal" in e or "불안전" in e for e in _meta_errs(mod))


def test_trial_id_mismatch_rejected(tmp_path):
    # trial file exists with all fields but its internal trial_id is a DIFFERENT trial.
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    body = {"trial_id": "T-OTHER", "start": "2026-06-01", "sample_floor": 30,
            "success_metric": "x", "rollback_trigger": "y"}
    (brain / "state" / "trials" / "T-001.json").write_text(json.dumps(body), "utf-8")
    _write_chain(brain, [_loosen("2026-06-08T00:00:00Z", 1.0, "T-001")])
    assert any("불일치" in e for e in _meta_errs(mod))


def test_strengthen_events_do_not_trigger_freeze(tmp_path):
    mod = _load()
    brain = _scaffold(mod, tmp_path)
    strengthen = {
        "ts": "2026-06-08T00:00:00Z", "change_class": "T1", "direction": "strengthen",
        "loosening_score": 0, "files": ["x.py"], "approved_by": "owner",
        "reviewer": "codex", "rollback": "revert",
    }
    _write_chain(brain, [strengthen])
    errs = _meta_errs(mod)
    assert not any("FREEZE" in e for e in errs)
    assert errs == []  # a clean strengthen event has no governance violations
