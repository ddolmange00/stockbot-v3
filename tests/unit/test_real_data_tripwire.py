"""conftest 실 ``data/`` 트리 변경 tripwire 자체 검증 — 가드가 사라지면 이 테스트가 먼저 죽는다."""

from __future__ import annotations

import sqlite3
from pathlib import Path

import pytest


def test_mutations_under_the_real_data_tree_are_refused(tmp_path, monkeypatch) -> None:
    probe_dir = Path("data/state/__tripwire_probe_dir")
    with pytest.raises(pytest.fail.Exception, match="REAL"):
        probe_dir.mkdir(parents=True, exist_ok=True)
    assert not probe_dir.exists()

    probe_file = Path("data/observe/__tripwire_probe.txt")
    with pytest.raises(pytest.fail.Exception, match="REAL"):
        probe_file.write_text("x", encoding="utf-8")
    assert not probe_file.exists()

    probe_db = Path("data/knowledge/__tripwire_probe.sqlite")
    with pytest.raises(pytest.fail.Exception, match="REAL"):
        sqlite3.connect(probe_db)
    assert not probe_db.exists()

    # The analysis lake is written by Rust, so the store announces the write first.
    from stockbot.analysis.company_analysis_store import CompanyAnalysisStore
    from tests.unit.test_company_analysis import _analysis

    with pytest.raises(pytest.fail.Exception, match="REAL"):
        CompanyAnalysisStore(Path("data/observe")).save(_analysis())

    # 상대 경로는 호출 시점 cwd 기준 — tmp 로 옮기면 같은 상대 경로가 실 트리가 아니다.
    monkeypatch.chdir(tmp_path)
    Path("data/state").mkdir(parents=True)
    Path("data/state/ok.json").write_text("{}", encoding="utf-8")
    assert (tmp_path / "data/state/ok.json").exists()
