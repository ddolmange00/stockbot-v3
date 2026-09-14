"""sync_claude_cursor --check 의 PLAN §1 ↔ STATUS 커서 드리프트 대조.

실측 배경: PLAN.md §1 은 S2-B 를 `**완료 2026-09-15**` 로 표시했는데 STATUS.md '현재:' 커서는
S2-A 에 머물러 있었다(손기록 2곳 이중 유지). --check 가 이 드리프트를 exit 1 로 잡는지 본다.
"""
from __future__ import annotations

import importlib.util
from pathlib import Path

import pytest

_SYNC_PATH = Path(__file__).resolve().parents[2] / "scripts" / "aibrain" / "sync_claude_cursor.py"

_PLAN = """# PLAN — 열린 작업만

## 1. 슬라이스 순서

| # | 슬라이스 | 내용 | 승인 |
|---|---|---|---|
| S1 | 문서 재편 | 루트 6문서 | 승인됨 |
| S2-A | 코드 트리 개편 | **완료 2026-09-15**(`CHANGELOG.md`) | 승인됨 |
| S2-B | US 파이프라인 단계 일치 | **완료 2026-09-15**(`CHANGELOG.md`) | 승인됨 |
| S3 | 전략 배선 | STR 항목 전부 | 감사 후 |

## 2. STR — 전략 배선

- [ ] STR-1 자본 SSOT
"""

_STATUS_TMPL = """# STATUS

## 커서

현재: **[{cursor}]**
가동: 러너 가동 중.
다음: ① 다음 슬라이스.

## backlog 요약
> generated
"""


def _load():
    spec = importlib.util.spec_from_file_location("sync_claude_cursor_test", _SYNC_PATH)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def _scaffold(mod, root: Path, cursor: str) -> None:
    """PLAN/STATUS/CLAUDE 3파일을 tmp 에 깔고 CLAUDE 미러를 STATUS 와 일치시킨다."""
    (root / "PLAN.md").write_text(_PLAN, encoding="utf-8")
    status = root / "STATUS.md"
    status.write_text(_STATUS_TMPL.format(cursor=cursor), encoding="utf-8")
    claude = root / "CLAUDE.md"
    mod.PLAN, mod.STATUS, mod.CLAUDE = root / "PLAN.md", status, claude
    block = mod.render_block(mod.extract_cursor(status.read_text(encoding="utf-8")))
    claude.write_text(f"# CLAUDE\n\n{block}\n", encoding="utf-8")


def test_check_passes_when_cursor_names_latest_done_slice(tmp_path, capsys):
    mod = _load()
    _scaffold(mod, tmp_path, "2026-09-15 KST — S2-B US 파이프라인 단계 일치 완료")

    assert mod.main(["--check"]) == 0
    assert "plan-cursor-drift" not in capsys.readouterr().out


def test_check_fails_when_cursor_lags_behind_plan(tmp_path, capsys):
    mod = _load()
    _scaffold(mod, tmp_path, "2026-09-15 KST — S2-A 코드 트리 개편 완료")

    assert mod.main(["--check"]) == 1
    out = capsys.readouterr().out
    assert "[plan-cursor-drift]" in out
    assert "S2-B" in out


@pytest.mark.parametrize(
    ("plan_text", "expected"),
    [
        (_PLAN, "S2-B"),
        ("# PLAN\n\n## 2. STR\n", None),  # §1 자체가 없으면 검사 생략
        ("# PLAN\n\n## 1. 슬라이스 순서\n\n| S1 | 문서 | 진행 중 | 승인 |\n", None),  # 완료행 0
    ],
)
def test_latest_done_slice(plan_text, expected):
    assert _load().latest_done_slice(plan_text) == expected
