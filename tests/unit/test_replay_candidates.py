"""SH-8.1 오프라인 검증 하네스(scripts/replay_candidates.py) — 합성 후보 3케이스.

①불변 ②신규차단(entry_unreachable 게이트) ③후보 하나가 replay 중 실패해도 나머지는 계속
처리된다(원칙 H — 예외 삼키지 않고 failures 로 명시 계상). 실제 KIS/파일시스템 원장은 건드리지
않는다(합성 CandidateItem·tmp_path JSON만 사용).
"""
from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

from stockbot.shared.contracts.candidate_schema import (
    SCHEMA_VERSION,
    CandidateFile,
    CandidateItem,
    DataQuality,
    EngineFamilyScores,
    KeyLevels,
)

_SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "replay_candidates.py"


def _load_script():
    spec = importlib.util.spec_from_file_location("replay_candidates", _SCRIPT)
    assert spec is not None and spec.loader is not None
    mod = importlib.util.module_from_spec(spec)
    # dataclass(frozen=True) 정의가 sys.modules[cls.__module__] 를 조회한다(py3.11) — exec 전에
    # 등록해야 ReplayDiff/FileReplayResult 정의가 AttributeError 없이 통과한다.
    sys.modules[spec.name] = mod
    spec.loader.exec_module(mod)
    return mod


def _cand(symbol: str, **kw) -> CandidateItem:
    defaults: dict = {
        "symbol": symbol,
        "rank": 1,
        "context_score": 80.0,
        "intraday_potential_score": 70.0,
        "swing_context_score": 80.0,
        "candidate_types": ("INTRADAY_MOMENTUM",),
        "engine_family_scores": EngineFamilyScores(),
        "allowed_playbooks": (),
        "key_levels": KeyLevels(),
        "activation_required": (),
        "risk_flags": (),
        "engine_votes": (),
    }
    defaults.update(kw)
    return CandidateItem(**defaults)


def _file_dict(items: list[CandidateItem]) -> dict:
    cf = CandidateFile(
        schema_version=SCHEMA_VERSION,
        trading_date="2026-07-21",
        market="KR",
        scan_mode="INTRADAY",
        created_at_utc="2026-07-21T02:00:00+00:00",
        expires_at="2026-07-21T06:00:00+00:00",
        data_quality=DataQuality(status="OK", provider="fake"),
        candidates=tuple(items),
    )
    return cf.to_dict()


def test_unchanged_candidate_is_not_a_diff(tmp_path):
    """archetype 없음(playbook 미배정) + price 없음 → generic 경로 no_setup_no_price.
    저장된 값이 이미 그 사유(entry=None)라면 재실행해도 동일 = 불변."""
    mod = _load_script()
    cand = _cand(
        "A001",
        allowed_playbooks=(),
        key_levels=KeyLevels(),
        scenario_entry=None,
        scenario_stop=None,
        scenario_gap_reason="no_setup_no_price",
        capture_price=None,
        atr_at_scan=None,
    )
    path = tmp_path / "KR_INTRADAY_2026-07-21.json"
    path.write_text(json.dumps(_file_dict([cand])), encoding="utf-8")

    result = mod.replay_file(path)

    assert result.total == 1
    assert result.unchanged == 1
    assert result.diffs == []
    assert result.failures == []


def test_newly_blocked_by_reachability_gate(tmp_path):
    """generic 경로: support=40 이 capture_price=100 대비 -60%(REACH_MAX_FRACTION_OF_PRICE=0.30 밖).
    "저장된" 값(entry=40 유효)은 SH-3.1a 도달성 게이트 도입 전 상태를 흉내낸다 — 현재 HEAD 는
    entry_unreachable 로 좌표 전 None 이어야 한다(신규차단)."""
    mod = _load_script()
    cand = _cand(
        "B002",
        allowed_playbooks=(),
        key_levels=KeyLevels(support=40.0),
        capture_price=100.0,
        atr_at_scan=1.0,
        scenario_entry=40.0,
        scenario_stop=35.0,
        scenario_basis="structure_generic",
        scenario_gap_reason=None,
    )
    path = tmp_path / "KR_INTRADAY_2026-07-21.json"
    path.write_text(json.dumps(_file_dict([cand])), encoding="utf-8")

    result = mod.replay_file(path)

    assert result.total == 1
    assert result.unchanged == 0
    assert len(result.diffs) == 1
    diff = result.diffs[0]
    assert diff.symbol == "B002"
    assert diff.category == "신규차단"
    assert diff.old_entry == 40.0
    assert diff.new_entry is None
    assert diff.new_gap == "entry_unreachable"
    assert result.failures == []


def test_replay_failure_on_one_candidate_is_isolated(tmp_path, monkeypatch):
    """key_levels 결손/다운스트림 오염으로 build_trade_plan 재호출이 실패해도(원칙 H) 그 종목만
    failures 로 명시 계상하고 나머지 후보는 계속 처리된다 — 예외를 삼키거나 전체 replay를
    중단하지 않는다."""
    mod = _load_script()
    good = _cand(
        "C003",
        allowed_playbooks=(),
        key_levels=KeyLevels(),
        scenario_entry=None,
        scenario_stop=None,
        scenario_gap_reason="no_setup_no_price",
        capture_price=None,
        atr_at_scan=None,
    )
    broken = _cand(
        "D004",
        allowed_playbooks=(),
        key_levels=KeyLevels(),
        scenario_entry=None,
        scenario_stop=None,
        scenario_gap_reason="no_setup_no_price",
    )
    path = tmp_path / "KR_INTRADAY_2026-07-21.json"
    path.write_text(json.dumps(_file_dict([good, broken])), encoding="utf-8")

    real_replay_candidate = mod.replay_candidate

    def _flaky(candidate):
        if candidate.symbol == "D004":
            raise AttributeError("key_levels missing downstream field (simulated defect)")
        return real_replay_candidate(candidate)

    monkeypatch.setattr(mod, "replay_candidate", _flaky)

    result = mod.replay_file(path)

    assert result.total == 2
    assert result.unchanged == 1  # C003 만 정상 재현
    assert result.diffs == []
    assert len(result.failures) == 1
    assert result.failures[0][0] == "D004"
    assert "AttributeError" in result.failures[0][1]


def test_main_exit_code_reflects_diffs(tmp_path, monkeypatch, capsys):
    """CLI 계약: 변경 0건 → exit 0, 변경 있음 → exit 1(수동/CI 겸용)."""
    mod = _load_script()
    cand_dir = tmp_path / "candidates"
    cand_dir.mkdir()
    monkeypatch.setattr(mod, "candidates_dir", lambda: cand_dir)
    monkeypatch.setattr(mod, "_REPO", tmp_path)

    unchanged = _cand(
        "A001",
        allowed_playbooks=(),
        key_levels=KeyLevels(),
        scenario_entry=None,
        scenario_stop=None,
        scenario_gap_reason="no_setup_no_price",
        capture_price=None,
        atr_at_scan=None,
    )
    path = cand_dir / "KR_INTRADAY_2026-07-21.json"
    path.write_text(json.dumps(_file_dict([unchanged])), encoding="utf-8")

    rc = mod.main(["2026-07-21"])
    out = capsys.readouterr().out
    assert rc == 0
    assert "불변 1" in out

    blocked = _cand(
        "B002",
        allowed_playbooks=(),
        key_levels=KeyLevels(support=40.0),
        capture_price=100.0,
        atr_at_scan=1.0,
        scenario_entry=40.0,
        scenario_stop=35.0,
        scenario_basis="structure_generic",
        scenario_gap_reason=None,
    )
    path.write_text(json.dumps(_file_dict([unchanged, blocked])), encoding="utf-8")

    rc = mod.main(["2026-07-21"])
    out = capsys.readouterr().out
    assert rc == 1
    assert "신규차단 1" in out
