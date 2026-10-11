"""scripts/verify_repo.py — 단계 판정·집계·보고서 계약 (IMP-95-100-RELEASE §5).

실제 cargo/pytest/pnpm 은 한 번도 돌리지 않는다. 러너와 도구 경로를 주입해
"어떤 명령을 어떤 순서로 계획했고 그 결과를 어떻게 집계하는가"만 고정한다.
핵심 불변식: **NOT_RUN 은 PASS 로 승격되지 않는다**(종료 코드 2).
"""

from __future__ import annotations

import io
import json
import os
import subprocess
import sys
from collections.abc import Mapping, Sequence
from dataclasses import dataclass, field, replace
from pathlib import Path

import pytest
import scripts.verify_repo as vr

from tests.unit.test_supply_chain import REPORTS, SOURCE, make_inputs, write

ALL_TOOLS = vr.ToolPaths(
    python="fake-python",
    ruff="fake-ruff",
    mypy="fake-mypy",
    cargo="fake-cargo",
    pnpm="fake-pnpm",
    cargo_audit="fake-cargo-audit",
    pip_audit="fake-pip-audit",
)
NO_TOOLS = vr.ToolPaths()
AUDIT_CLEAN = json.dumps(REPORTS["pnpm"])

CLEAN_RUST = """
//! Pure kernel module.
//!
//! Forbidden shapes named in docs only: `SystemTime::now()`, `.unwrap()`.

/// Returns a price. Never `price: f64` — doc line, must not trip the scanner.
pub struct Order {
    pub price: Fixed,
    pub qty: Fixed,
    /// Research statistic, f64 is allowed here (IMP-CODE-RULES §3).
    pub score: f64,
}

pub fn build(raw: &str) -> Result<Order, DomainError> {
    let parsed = parse(raw)?;
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_in_strings_do_not_break_depth() {
        let rendered = format!("{} {{", 1);
        assert_eq!(build(&rendered).unwrap().qty, Fixed::ZERO);
        let _ = build("x").expect("test only");
    }
}
"""

DIRTY_RUST = """
use std::time::SystemTime;

pub struct BadFill {
    pub fill_price: f64,
    pub notional: f64,
    pub confidence: f64,
}

pub fn stamp() -> i64 {
    let now = SystemTime::now();
    now.duration_since(UNIX_EPOCH).unwrap().as_nanos() as i64
}
"""


@dataclass
class FakeRunner:
    """명령 문자열의 부분 일치로 결과를 돌려주는 대역 러너."""

    results: dict[str, tuple[int, str, str]] = field(default_factory=dict)
    raises: dict[str, BaseException] = field(default_factory=dict)
    default: tuple[int, str, str] = (0, "", "")
    calls: list[str] = field(default_factory=list)
    requests: list[tuple[list[str], Path, float]] = field(default_factory=list)
    environments: list[dict[str, str]] = field(default_factory=list)

    def run(
        self, argv: Sequence[str], cwd: Path, timeout: float,
        *, env: Mapping[str, str] | None = None,
    ) -> subprocess.CompletedProcess[str]:
        rendered = " ".join(argv)
        self.calls.append(rendered)
        self.requests.append((list(argv), cwd, timeout))
        if env is not None:
            self.environments.append(dict(env))
        for key, exc in self.raises.items():
            if key in rendered:
                raise exc
        for key, value in self.results.items():
            if key in rendered:
                code, out, err = value
                return subprocess.CompletedProcess(list(argv), code, out, err)
        if list(argv) == ["fake-pnpm", "audit", "--json"]:
            return subprocess.CompletedProcess(list(argv), 0, AUDIT_CLEAN, "")
        if list(argv) == ["fake-cargo", "audit", "--json"]:
            return subprocess.CompletedProcess(list(argv), 0, json.dumps(REPORTS["cargo"]), "")
        if argv[0] == "fake-pip-audit":
            return subprocess.CompletedProcess(list(argv), 0, json.dumps(REPORTS["python"]), "")
        if list(argv[:2]) == ["fake-cargo", "metadata"]:
            metadata = {"packages": [{"name": "supply-cargo", "version": "1.0.0",
                                      "source": "registry+https://github.com/rust-lang/crates.io-index",
                                      "manifest_path": str(cwd.parent / "cached/Cargo.toml")}]}
            return subprocess.CompletedProcess(list(argv), 0, json.dumps(metadata), "")
        if list(argv) == ["git", "rev-parse", "HEAD"]:
            return subprocess.CompletedProcess(list(argv), 0, SOURCE["git_commit"], "")
        if list(argv) == ["git", "rev-parse", "HEAD^{tree}"]:
            return subprocess.CompletedProcess(list(argv), 0, SOURCE["git_tree"], "")
        code, out, err = self.default
        return subprocess.CompletedProcess(list(argv), code, out, err)


def make_repo(tmp_path: Path, *, rust_source: str = CLEAN_RUST) -> Path:
    """단계 2·4·5·7·8 이 대상 경로 존재 검사를 통과하는 최소 저장소 모양."""
    src = tmp_path / "rust" / "stock-runtime" / "src"
    src.mkdir(parents=True)
    (src / "lib.rs").write_text(rust_source, encoding="utf-8")
    ui = tmp_path / vr.UI_DIR
    ui.mkdir(parents=True)
    (ui / "package.json").write_text("{}", encoding="utf-8")
    (ui / "pnpm-lock.yaml").write_text("lockfileVersion: '9.0'\n", encoding="utf-8")
    for rel in vr.CONFORMANCE_TESTS:
        target = tmp_path / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text("", encoding="utf-8")
    make_inputs(tmp_path)
    return tmp_path


def run_main(
    tmp_path: Path,
    args: list[str],
    runner: FakeRunner,
    tools: vr.ToolPaths | None = None,
) -> tuple[int, dict]:
    report_path = tmp_path / "report.json"
    code = vr.main(
        [*args, "--report", str(report_path)],
        runner=runner,
        tools=ALL_TOOLS if tools is None else tools,
        root=tmp_path,
    )
    return code, json.loads(report_path.read_text(encoding="utf-8"))


def step(report: dict, step_id: int) -> dict:
    return next(s for s in report["steps"] if s["id"] == step_id)


def complete_audit(repo: Path, runner: FakeRunner) -> vr.ToolPaths:
    inputs = make_inputs(repo)
    paths = {name: str(write(repo, f"tools/fake-{name.replace('_', '-')}", b"test scanner"))
             for name in ("cargo_audit", "pip_audit", "pnpm")}
    for key, value in {
        "fake-cargo metadata": json.dumps(inputs.metadata),
        "fake-cargo audit": json.dumps(REPORTS["cargo"]),
        "fake-pip-audit": json.dumps(REPORTS["python"]),
        "fake-pnpm audit": json.dumps(REPORTS["pnpm"]),
    }.items():
        runner.results.setdefault(key, (0, value, ""))
    return replace(ALL_TOOLS, **paths)


# ── 집계 규칙 ────────────────────────────────────────────────────────────────


def test_combine_precedence_fail_over_not_run_over_pass():
    assert vr.combine([vr.PASS, vr.NOT_RUN, vr.FAIL]) == vr.FAIL
    assert vr.combine([vr.PASS, vr.NOT_RUN]) == vr.NOT_RUN
    assert vr.combine([vr.PASS, vr.PASS]) == vr.PASS
    assert vr.combine([]) == vr.NOT_RUN


def test_exit_codes():
    assert vr.exit_code(vr.PASS) == 0
    assert vr.exit_code(vr.FAIL) == 1
    assert vr.exit_code(vr.NOT_RUN) == 2


@pytest.mark.parametrize("encoding", ["cp949", "ascii"])
@pytest.mark.parametrize("expected_status, expected_code", [(vr.PASS, 0), (vr.FAIL, 1), (vr.NOT_RUN, 2)])
def test_hostile_console_preserves_report_and_exit_codes(
    tmp_path, monkeypatch, encoding, expected_status, expected_code,
):
    repo = make_repo(tmp_path / "report\u2014\U0001f642")
    runner = FakeRunner(results={"git status --porcelain": (0, " M file.py\n", "")})
    args = [] if expected_status == vr.FAIL else ["--allow-dirty"]
    tools = complete_audit(repo, runner)
    if expected_status == vr.NOT_RUN:
        tools = replace(tools, pnpm=None)
    buffer = io.BytesIO()
    with io.TextIOWrapper(buffer, encoding=encoding, errors="strict") as stream:
        with monkeypatch.context() as patch:
            patch.setattr(vr.sys, "stdout", stream)
            code, report = run_main(repo, args, runner, tools=tools)
        stream.flush()
        rendered = buffer.getvalue().decode(encoding)
    assert code == expected_code
    assert report["overall"] == expected_status
    assert f"overall={expected_status}" in rendered
    assert r"\u2014" in rendered
    assert r"\U0001f642" in rendered
    assert "\u2014" in step(report, 1)["reason"]  # JSON retains the original Unicode.


@pytest.mark.parametrize("args, expected_code, destination", [
    (["--help"], 0, "stdout"),
    (["--only", "\U0001f642"], 2, "stderr"),
    (["--unknown-\U0001f642"], 2, "stderr"),
])
def test_hostile_console_handles_argparse(tmp_path, monkeypatch, args, expected_code, destination):
    buffer = io.BytesIO()
    with io.TextIOWrapper(buffer, encoding="cp949", errors="strict") as stream:
        with monkeypatch.context() as patch:
            patch.setattr(vr.sys, destination, stream)
            with pytest.raises(SystemExit) as exc:
                vr.main(args, root=tmp_path)
        stream.flush()
        rendered = buffer.getvalue().decode("cp949")
    assert exc.value.code == expected_code
    assert "usage: verify_repo" in rendered
    assert r"\u2014" in rendered or r"\U0001f642" in rendered


# ── 전 단계 실행 ─────────────────────────────────────────────────────────────


def test_all_pass_exits_zero(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"git status --porcelain": (0, "", "")})
    tools = complete_audit(repo, runner)
    code, report = run_main(repo, [], runner, tools=tools)

    assert [s["status"] for s in report["steps"]] == [vr.PASS] * 8
    assert report["overall"] == vr.PASS
    assert code == 0
    assert report["dirty"] is False


def test_not_run_is_not_promoted_to_pass(tmp_path):
    """도구가 없어 실행 못 한 단계가 있으면 전체는 PASS 가 아니다(종료 코드 2)."""
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"git status --porcelain": (0, "", "")})
    code, report = run_main(repo, [], runner, tools=NO_TOOLS)

    assert step(report, 1)["status"] == vr.PASS  # git 은 PATH 도구가 아니다
    assert step(report, 8)["status"] == vr.PASS  # 정적 검사도 외부 도구가 필요 없다
    for step_id in (2, 3, 4, 5, 6, 7):
        record = step(report, step_id)
        assert record["status"] == vr.NOT_RUN
        assert record["reason"]
    assert "cargo 미발견" in step(report, 2)["reason"]
    assert "mypy 미설치" in step(report, 3)["reason"]
    assert "pnpm 미발견" in step(report, 5)["reason"]
    assert "pip-audit 미설치" in step(report, 7)["reason"]

    assert report["overall"] == vr.NOT_RUN
    assert code == 2


def test_fail_outranks_not_run(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={
            "git status --porcelain": (0, "", ""),
            "fake-ruff check": (1, "E501 line too long", ""),
        }
    )
    code, report = run_main(
        repo, [], runner, tools=vr.ToolPaths(python="fake-python", ruff="fake-ruff")
    )

    assert step(report, 3)["status"] == vr.FAIL
    assert step(report, 2)["status"] == vr.NOT_RUN
    assert report["overall"] == vr.FAIL
    assert code == 1


def test_step_halts_after_first_failure_without_claiming_pass(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={
            "git status --porcelain": (0, "", ""),
            "fake-cargo build": (101, "", "error[E0308]"),
        }
    )
    code, report = run_main(repo, ["--only", "2"], runner)

    record = step(report, 2)
    assert record["status"] == vr.FAIL
    assert "exit 101" in record["reason"]
    assert "앞 명령 FAIL 로 미실행" in record["reason"]
    # build 만 실행되고 test/clippy/fmt 는 계획에만 남는다(모의 주문 기능 test·clippy 4개 포함 8개).
    assert [c for c in runner.calls if "fake-cargo" in c] == [
        "fake-cargo build --workspace --all-targets"
    ]
    assert len(record["command"]) == 8
    assert code == 1


def test_runner_exception_is_recorded_as_fail(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={"git status --porcelain": (0, "", "")},
        raises={
            "fake-cargo build": subprocess.TimeoutExpired(cmd="cargo build", timeout=5400.0)
        },
    )
    code, report = run_main(repo, ["--only", "2"], runner)

    record = step(report, 2)
    assert record["status"] == vr.FAIL
    assert "timeout" in record["reason"]
    assert code == 1


def test_os_error_is_recorded_as_fail(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={"git status --porcelain": (0, "", "")},
        raises={"fake-pnpm run check": FileNotFoundError(2, "No such file")},
    )
    code, report = run_main(repo, ["--only", "5"], runner)

    record = step(report, 5)
    assert record["status"] == vr.FAIL
    assert "실행 실패: FileNotFoundError" in record["reason"]
    assert code == 1


def test_python_stage_runs_full_test_tree(tmp_path, monkeypatch):
    repo = make_repo(tmp_path)
    monkeypatch.setattr(vr, "_basetemp", lambda: tmp_path / "pytest-tmp")
    runner = FakeRunner()
    _, report = run_main(repo, ["--only", "3"], runner)
    argv, cwd, timeout = next(r for r in runner.requests if r[0][1:3] == ["-m", "pytest"])
    assert argv[:4] == ["fake-python", "-m", "pytest", "tests/"]
    assert "tests/unit" not in argv and "tests/unit/" not in argv
    assert cwd == repo
    assert timeout == vr.TIMEOUT_PYTEST
    assert "-m pytest tests/ -q" in step(report, 3)["command"][0]


@pytest.mark.parametrize("stage", ["3", "4"])
@pytest.mark.parametrize("fails", [False, True])
def test_pytest_data_is_isolated_before_collection_and_removed(tmp_path, monkeypatch, stage, fails):
    repo = make_repo(tmp_path)
    monkeypatch.setattr(vr, "_basetemp", lambda: tmp_path / "pytest-tmp")
    production = tmp_path / "production"
    monkeypatch.setenv("DATA_STATE_DIR", str(production))
    runner = FakeRunner(raises={"-m pytest": OSError("fixture failure")} if fails else {})
    _, report = run_main(repo, ["--only", stage], runner)
    assert step(report, int(stage))["status"] == (vr.FAIL if fails else vr.PASS)
    env, = runner.environments
    roots = [Path(env[key]) for key in (
        "DATA_ROOT", "US_DATA_ROOT", "DATA_STATE_DIR", "DATA_LEDGER_DIR",
        "DATA_OBSERVE_DIR", "DATA_LEARNING_DIR", "US_DATA_STATE_DIR",
        "US_DATA_LEDGER_DIR", "US_DATA_OBSERVE_DIR", "US_DATA_LEARNING_DIR",
    )]
    assert all(path.is_relative_to(tmp_path) and not path.exists() for path in roots)
    assert Path(env["DATA_STATE_DIR"]) != production
    assert os.environ["DATA_STATE_DIR"] == str(production)
    assert not production.exists()
    assert not list(tmp_path.glob("vr-*"))
    assert env["PYTHONDONTWRITEBYTECODE"] == "1"


def test_subprocess_runner_passes_the_isolated_environment(tmp_path):
    # 확인 대상은 runner 가 격리 env 를 자식에 넘기는지다 — 자식 인터프리터는 아무것이나 되므로
    # 실행 중인 인터프리터를 쓴다. 저장소 venv 탐지(``ToolPaths.detect``)는 그대로다: venv 가 없는
    # 체크아웃(worktree)에서 verify_repo 의 Python 검사는 NOT_RUN 이고, 다른 인터프리터로 대신하지 않는다.
    python = sys.executable
    env = os.environ.copy()
    env["DATA_STATE_DIR"] = str(tmp_path / "isolated")
    completed = vr.SubprocessRunner().run(
        [python, "-c", "import os; print(os.environ['DATA_STATE_DIR'])"],
        tmp_path, 30, env=env,
    )
    assert completed.returncode == 0
    assert completed.stdout.decode().strip() == env["DATA_STATE_DIR"]


def test_audit_runs_pnpm_in_ui_directory_and_preserves_evidence(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"fake-pnpm audit": (0, AUDIT_CLEAN, "registry audit evidence")})
    _, report = run_main(repo, ["--only", "7"], runner)
    record = step(report, 7)
    assert record["status"] == vr.NOT_RUN
    assert report["supply_chain"]["summary"]["status"] == vr.sc.NOT_VERIFIED
    assert (["fake-pnpm", "audit", "--json"], repo / vr.UI_DIR, vr.TIMEOUT_AUDIT) in runner.requests
    assert "fake-pnpm audit --json" in record["command"]
    assert AUDIT_CLEAN in record["stdout_tail"]
    assert "registry audit evidence" in record["stderr_tail"]


@pytest.mark.parametrize("missing", ["pnpm", "package.json", "pnpm-lock.yaml"])
def test_audit_cannot_pass_without_js_audit(tmp_path, missing):
    repo = make_repo(tmp_path)
    tools = ALL_TOOLS
    if missing == "pnpm":
        tools = replace(tools, pnpm=None)
    else:
        (repo / vr.UI_DIR / missing).unlink()
    runner = FakeRunner()
    code, report = run_main(repo, ["--only", "7"], runner, tools=tools)
    record = step(report, 7)
    assert record["status"] == vr.NOT_RUN
    assert code == 2
    assert missing in record["reason"]
    assert any("audit --json" in command for command in record["command"])
    assert not any("pnpm audit" in command for command in runner.calls)
    assert "fake-cargo audit --json" in runner.calls
    assert any(c.startswith("fake-pip-audit --progress-spinner off") for c in runner.calls)


@pytest.mark.parametrize("returncode, output", [
    (1, '{"error":{"code":"ERR_PNPM_AUDIT_BAD_RESPONSE","message":"registry unavailable"}}'),
    (0, "registry unavailable"),  # Even an ignored registry error is not a scan.
    (0, "{}"),
    (0, AUDIT_CLEAN.replace('"low": 0', '"low": false')),
])
def test_unavailable_js_audit_is_not_run_with_evidence(tmp_path, returncode, output):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"fake-pnpm audit": (returncode, output, "audit unavailable")})
    code, report = run_main(repo, ["--only", "7"], runner)
    record = step(report, 7)
    assert record["status"] == vr.NOT_RUN
    assert code == 2
    assert output in record["stdout_tail"]
    assert "audit unavailable" in record["stderr_tail"]
    assert "JS/TS" in record["reason"]


@pytest.mark.parametrize("error, reason, stdout", [
    (FileNotFoundError(2, "pnpm unavailable"), "실행 실패: FileNotFoundError", ""),
    (subprocess.TimeoutExpired(cmd="pnpm audit --json", timeout=900, output=b"audit started"),
     "timeout 900s 초과", "audit started"),
])
def test_js_audit_launch_failure_or_timeout_is_not_run(tmp_path, error, reason, stdout):
    repo = make_repo(tmp_path)
    runner = FakeRunner(raises={"fake-pnpm audit": error})
    code, report = run_main(repo, ["--only", "7"], runner)
    assert step(report, 7)["status"] == vr.NOT_RUN
    assert "JS/TS" in step(report, 7)["reason"]
    assert reason in step(report, 7)["reason"]
    assert stdout in step(report, 7)["stdout_tail"]
    assert code == 2


@pytest.mark.parametrize("returncode", [0, 1])
def test_js_vulnerabilities_fail_even_in_large_report(tmp_path, returncode):
    repo = make_repo(tmp_path)
    audit_report = json.loads(AUDIT_CLEAN)
    audit_report["metadata"]["vulnerabilities"]["high"] = 1
    audit_report["advisories"] = {"GHSA-test": {
        "severity": "high", "detail": "x" * (vr.TAIL_CHARS + 100)}}
    output = json.dumps(audit_report)
    runner = FakeRunner(results={"fake-pnpm audit": (returncode, output, "")})
    code, report = run_main(repo, ["--only", "7"], runner)
    assert step(report, 7)["status"] == vr.FAIL
    assert "JS/TS 취약점 1건" in step(report, 7)["reason"]
    if returncode:
        assert f"exit {returncode}" in step(report, 7)["reason"]
    assert "fake-pnpm audit --json" in step(report, 7)["command"]
    assert len(step(report, 7)["stdout_tail"]) <= vr.TAIL_CHARS
    assert code == 1


def test_audit_failure_outranks_unavailable_js_audit(tmp_path):
    repo = make_repo(tmp_path)
    report = {"vulnerabilities": {"count": 1, "found": True,
              "list": [{"advisory": {"id": "Rust vulnerability", "severity": "critical"},
                        "package": {"name": "supply-cargo"}}]}}
    runner = FakeRunner(results={"fake-cargo audit": (1, json.dumps(report), "")})
    code, report = run_main(repo, ["--only", "7"], runner, tools=replace(ALL_TOOLS, pnpm=None))
    assert step(report, 7)["status"] == vr.FAIL
    assert "Rust vulnerability" in step(report, 7)["stdout_tail"]
    assert "pnpm 미발견" in step(report, 7)["reason"]
    assert code == 1


# ── --only ───────────────────────────────────────────────────────────────────


def test_only_marks_remaining_steps_not_run(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"git status --porcelain": (0, "", "")})
    code, report = run_main(repo, ["--only", "1,8"], runner)

    assert step(report, 1)["status"] == vr.PASS
    assert step(report, 8)["status"] == vr.PASS
    for step_id in (2, 3, 4, 5, 6, 7):
        record = step(report, step_id)
        assert record["status"] == vr.NOT_RUN
        assert record["reason"] == "[NOT_RUN] (미선택): --only 1,8 로 제외"
        assert record["command"] == ["(미선택)"]
    assert not [c for c in runner.calls if "fake-" in c]
    assert report["overall"] == vr.NOT_RUN
    assert code == 2


def test_only_rejects_unknown_step(tmp_path):
    repo = make_repo(tmp_path)
    with pytest.raises(SystemExit):
        vr.main(["--only", "9"], runner=FakeRunner(), tools=ALL_TOOLS, root=repo)
    with pytest.raises(SystemExit):
        vr.main(["--only", "x"], runner=FakeRunner(), tools=ALL_TOOLS, root=repo)


# ── dirty 정책 ───────────────────────────────────────────────────────────────


def test_dirty_tree_fails_step_one(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"git status --porcelain": (0, " M CLAUDE.md\n", "")})
    code, report = run_main(repo, ["--only", "1"], runner)

    record = step(report, 1)
    assert record["status"] == vr.FAIL
    assert "dirty build 는 promotion 불가" in record["reason"]
    assert report["dirty"] is True
    assert code == 1


def test_allow_dirty_passes_but_still_records_dirty(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(results={"git status --porcelain": (0, " M CLAUDE.md\n", "")})
    code, report = run_main(repo, ["--only", "1", "--allow-dirty"], runner)

    record = step(report, 1)
    assert record["status"] == vr.PASS
    assert "promotion 불가" in record["reason"]
    assert report["dirty"] is True
    # 단계 1 은 PASS 지만 --only 로 빠진 2~8 이 NOT_RUN 이라 전체는 PASS 가 아니다.
    assert report["overall"] == vr.NOT_RUN
    assert code == 2


def test_git_diff_whitespace_error_fails_step_one(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={
            "git status --porcelain": (0, "", ""),
            "git diff --check": (2, "a.py:3: trailing whitespace.", ""),
        }
    )
    code, report = run_main(repo, ["--only", "1"], runner)

    assert step(report, 1)["status"] == vr.FAIL
    assert "trailing whitespace" in step(report, 1)["stdout_tail"]
    assert code == 1


def test_unreadable_git_state_is_not_run_not_pass(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={
            "git rev-parse HEAD": (128, "", "not a git repository"),
            "git status --porcelain": (128, "", "not a git repository"),
        }
    )
    code, report = run_main(repo, ["--only", "1"], runner)

    assert report["git_commit"] is None
    assert report["dirty"] is None
    assert step(report, 1)["status"] == vr.FAIL  # git 명령 자체가 FAIL
    assert "dirty 판정 불가" in step(report, 1)["reason"]
    assert code == 1


# ── 보고서 스키마 ────────────────────────────────────────────────────────────


def test_report_schema_fields(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner(
        results={
            "git rev-parse HEAD": (0, "deadbeef\n", ""),
            "git status --porcelain": (0, "", ""),
        }
    )
    _, report = run_main(repo, [], runner)

    assert set(report) == {
        "schema",
        "git_commit",
        "dirty",
        "started_at",
        "steps",
        "overall",
        "supply_chain",
    }
    assert report["schema"] == "verify_repo.v1"
    assert report["git_commit"] == "deadbeef"
    assert report["started_at"].endswith("+00:00")
    assert [s["id"] for s in report["steps"]] == [1, 2, 3, 4, 5, 6, 7, 8]
    for record in report["steps"]:
        assert set(record) == {
            "id",
            "name",
            "status",
            "duration_s",
            "command",
            "stdout_tail",
            "stderr_tail",
            "reason",
        }
        assert record["status"] in {vr.PASS, vr.FAIL, vr.NOT_RUN}
        assert isinstance(record["duration_s"], float)
        assert isinstance(record["command"], list)
        assert all(isinstance(c, str) for c in record["command"])


def test_report_directory_is_created(tmp_path):
    repo = make_repo(tmp_path)
    target = repo / "data" / "observe" / "nested" / "verify_repo.json"
    code = vr.main(
        ["--only", "8", "--report", str(target)],
        runner=FakeRunner(),
        tools=ALL_TOOLS,
        root=repo,
    )
    assert target.is_file()
    assert code == 2  # 단계 8 만 PASS, 나머지는 NOT_RUN


def test_default_report_path_is_repo_relative(tmp_path):
    repo = make_repo(tmp_path)
    vr.main(["--only", "8"], runner=FakeRunner(), tools=ALL_TOOLS, root=repo)
    assert (repo / vr.DEFAULT_REPORT).is_file()


# ── --dry-run ────────────────────────────────────────────────────────────────


def test_dry_run_executes_nothing_and_reports_plan(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    code, report = run_main(repo, ["--dry-run"], runner)

    assert runner.calls == []
    assert [s["status"] for s in report["steps"]] == [vr.NOT_RUN] * 8
    assert report["overall"] == vr.NOT_RUN
    assert report["git_commit"] is None
    assert report["dirty"] is None
    assert code == 2

    plan_2 = step(report, 2)["command"]
    assert "fake-cargo build --workspace --all-targets" in plan_2
    assert "fake-cargo clippy --workspace --all-targets -- -D warnings" in plan_2
    assert "fake-cargo fmt --all --check" in plan_2
    # The paper order sender's feature-gated tests and lints (LIVE-13): the
    # workspace run never compiles them.
    assert "fake-cargo test -p stock-broker-kis --features order" in plan_2
    assert (
        "fake-cargo test -p stock-host --features kis-paper-order --test paper_execution "
        "--test execd_driver --test shadow_config"
    ) in plan_2
    assert (
        "fake-cargo clippy -p stock-broker-kis --features order --all-targets -- -D warnings"
    ) in plan_2
    assert (
        "fake-cargo clippy -p stock-host --features kis-paper-order --lib --bins -- -D warnings"
    ) in plan_2
    assert any("-m pytest tests/ -q" in c for c in step(report, 3)["command"])
    assert "fake-pnpm audit --json" in step(report, 7)["command"]
    assert any("validate_state.py" in c for c in step(report, 6)["command"])
    assert "--dry-run" in step(report, 8)["reason"]


def test_dry_run_does_not_hide_a_dirty_tree_as_pass(tmp_path):
    repo = make_repo(tmp_path)
    _, report = run_main(repo, ["--dry-run", "--only", "1"], FakeRunner())
    assert step(report, 1)["status"] == vr.NOT_RUN


# ── 단계 8: impl-guide 정적 검사 ─────────────────────────────────────────────


def write_crate(root: Path, crate: str, name: str, body: str) -> Path:
    src = root / crate / "src"
    src.mkdir(parents=True, exist_ok=True)
    path = src / name
    path.write_text(body, encoding="utf-8")
    return path


def test_scan_ignores_doc_comments_and_test_modules(tmp_path):
    write_crate(tmp_path, "stock-runtime", "lib.rs", CLEAN_RUST)
    result = vr.scan_pure_crates(tmp_path, ["stock-runtime"])
    assert result.findings == []
    assert result.allowlisted == []
    assert result.scanned == 1
    assert result.missing == []


def test_scan_detects_clock_float_money_and_unwrap(tmp_path):
    write_crate(tmp_path, "stock-runtime", "bad.rs", DIRTY_RUST)
    findings = vr.scan_pure_crates(tmp_path, ["stock-runtime"]).findings

    rules = sorted(f.rule for f in findings)
    assert rules == ["clock_now", "float_money", "float_money", "panic_unwrap"]
    assert all(f.crate == "stock-runtime" for f in findings)
    assert all(f.path == "stock-runtime/src/bad.rs" for f in findings)
    # `confidence: f64` 는 통계량이라 잡지 않는다(IMP-CODE-RULES §3).
    assert not any("confidence" in f.text for f in findings)


def test_scan_resumes_after_test_module_with_braces_in_strings(tmp_path):
    body = """
#[cfg(test)]
mod tests {
    #[test]
    fn t() {
        let s = "}} { {{";
        let _ = go().unwrap();
    }
}

pub fn after() {
    let v = go().unwrap();
}
"""
    write_crate(tmp_path, "stock-position", "x.rs", body)
    findings = vr.scan_pure_crates(tmp_path, ["stock-position"]).findings
    assert [(f.rule, f.line) for f in findings] == [("panic_unwrap", 12)]


def test_scan_reports_missing_crate_src(tmp_path):
    write_crate(tmp_path, "stock-domain", "lib.rs", "pub fn ok() {}\n")
    result = vr.scan_pure_crates(tmp_path, ["stock-domain", "stock-data"])
    assert result.findings == []
    assert result.scanned == 1
    assert result.missing == ["stock-data"]


def test_float_money_rule_is_scoped_to_order_path_crates(tmp_path):
    """연구 커널·계약 crate 의 통계 f64 는 잡지 않는다(lead 결정 ⓒ, IMP-CODE-RULES §3)."""
    body = "pub struct S {\n    pub notional: f64,\n    pub fill_price: f64,\n}\n"
    for crate in ("stock-data", "stock-domain", "stock-runtime", "stock-execution"):
        write_crate(tmp_path, crate, "s.rs", body)
    result = vr.scan_pure_crates(tmp_path, list(vr.PURE_CRATES))

    hit_crates = sorted({f.crate for f in result.findings})
    assert hit_crates == ["stock-execution", "stock-runtime"]
    assert all(f.rule == "float_money" for f in result.findings)
    assert len(result.findings) == 4  # crate 2 × 필드 2
    assert set(vr.ORDER_PATH_CRATES).isdisjoint({"stock-data", "stock-domain"})


def test_clock_adapter_allowlist_is_reasoned_and_visible(tmp_path):
    """인가된 Clock 어댑터만 예외이고, 예외는 사유와 함께 보고서에 드러난다(lead 결정 ⓓ)."""
    adapter = next(iter(vr.CLOCK_ADAPTERS))
    assert adapter == "stock-domain/src/sqlite.rs"
    crate, _, name = adapter.partition("/src/")
    clock_line = "    let nanos = SystemTime::now();\n"
    write_crate(tmp_path, crate, name, clock_line)
    write_crate(tmp_path, crate, "other.rs", clock_line)

    result = vr.scan_pure_crates(tmp_path, [crate])
    assert [f.path for f in result.findings] == [f"{crate}/src/other.rs"]
    assert [(f.path, reason) for f, reason in result.allowlisted] == [
        (adapter, vr.CLOCK_ADAPTERS[adapter])
    ]
    assert result.allowlist_lines()[0].startswith(f"allowlisted {adapter}:1: [clock_now]")
    assert vr.CLOCK_ADAPTERS[adapter].strip()


def test_blank_allowlist_reason_is_not_an_exception(monkeypatch, tmp_path):
    """사유가 비면 예외로 치지 않는다(fail-closed) — 빈 문자열로 억제 불가."""
    monkeypatch.setitem(vr.CLOCK_ADAPTERS, "stock-runtime/src/c.rs", "   ")
    write_crate(tmp_path, "stock-runtime", "c.rs", "    let n = SystemTime::now();\n")
    result = vr.scan_pure_crates(tmp_path, ["stock-runtime"])
    assert [f.rule for f in result.findings] == ["clock_now"]
    assert result.allowlisted == []


def test_step_eight_fails_and_lists_findings(tmp_path):
    repo = make_repo(tmp_path, rust_source=DIRTY_RUST)
    code, report = run_main(repo, ["--only", "8"], FakeRunner())

    record = step(report, 8)
    assert record["status"] == vr.FAIL
    assert "금지 패턴 4건" in record["reason"]
    assert "clock_now=1" in record["reason"]
    assert "float_money=2" in record["reason"]
    assert "panic_unwrap=1" in record["reason"]
    assert "allowlisted 0" in record["reason"]
    assert "stock-runtime/src/lib.rs:" in record["stdout_tail"]
    assert code == 1


def test_step_eight_not_run_when_rust_tree_absent(tmp_path):
    code, report = run_main(tmp_path, ["--only", "8"], FakeRunner())
    record = step(report, 8)
    assert record["status"] == vr.NOT_RUN
    assert "정적 검사 미실행" in record["reason"]
    assert code == 2


@pytest.mark.parametrize("missing", ["python_lock", "scanner", "third_party_license"])
def test_stage7_missing_authority_cannot_pass(tmp_path, missing):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    tools = complete_audit(repo, runner)
    if missing == "python_lock":
        (repo / vr.sc.LOCKS["python"]).unlink()
    elif missing == "scanner":
        tools = replace(tools, cargo_audit=None)
    else:
        path = repo / "registry/dep/Cargo.toml"
        path.write_text(path.read_text().replace('license="MIT"', ''), encoding="utf-8")
    code, report = run_main(repo, ["--only", "7"], runner, tools=tools)
    assert code == 2
    assert step(report, 7)["status"] == vr.NOT_RUN
    assert report["supply_chain"]["summary"]["status"] == vr.sc.NOT_VERIFIED
    if missing == "python_lock":
        assert not any("fake-pip-audit" in call for call in runner.calls)
        assert not (repo / "uv.lock").exists()


def test_stage7_complete_evidence_and_first_party_no_license_pass(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    tools = complete_audit(repo, runner)
    _, report = run_main(repo, ["--only", "7"], runner, tools=tools)
    assert step(report, 7)["status"] == vr.PASS
    assert report["supply_chain"]["summary"]["status"] == vr.sc.VERIFIED
    store = vr.sc.Objects(repo / vr.sc.DIRECTORY)
    artifact = vr.sc.read_json(store.get(report["supply_chain"]["sha256"]))
    assert vr.sc.summarize(artifact, store) == report["supply_chain"]["summary"]


@pytest.mark.parametrize("critical", [False, True])
def test_stage7_captures_full_raw_stdout_and_binary_stderr(tmp_path, critical):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    tools = complete_audit(repo, runner)
    scan = json.loads(AUDIT_CLEAN)
    if critical:
        scan["metadata"]["vulnerabilities"]["critical"] = 1
        scan["advisories"] = {"CVE-test": {"severity": "critical"}}
    scan["extra"] = "x" * (vr.TAIL_CHARS * 3)
    raw_stdout = (json.dumps(scan, indent=2) + "\r\n").encode()
    raw_stderr = b"start\xff\r\n" + b"z" * (vr.TAIL_CHARS * 3) + b"\r\nend"
    runner.results["fake-pnpm audit"] = (int(critical), raw_stdout, raw_stderr)
    _, report = run_main(repo, ["--only", "7"], runner, tools=tools)
    assert step(report, 7)["status"] == (vr.FAIL if critical else vr.PASS)
    assert report["supply_chain"]["summary"]["status"] == (
        vr.sc.BLOCKED if critical else vr.sc.VERIFIED)
    store = vr.sc.Objects(repo / vr.sc.DIRECTORY)
    artifact = vr.sc.read_json(store.get(report["supply_chain"]["sha256"]))
    captured = vr.sc.read_json(store.get(artifact["scans"]["pnpm"]))
    assert store.get(captured["stdout"]) == raw_stdout
    assert store.get(captured["stderr"]) == raw_stderr
    assert captured["stdout"] == vr.sc.digest(raw_stdout)
    assert captured["stderr"] == vr.sc.digest(raw_stderr)
    assert len(step(report, 7)["stdout_tail"]) <= vr.TAIL_CHARS
    if not critical:
        (store.directory / captured["stderr"]).write_bytes(b"tampered")
        assert vr.sc.summarize(artifact, store)["status"] == vr.sc.NOT_VERIFIED


def test_stage7_display_tail_alone_cannot_authorize_pass():
    outcome = vr.CommandOutcome("pnpm audit", vr.PASS, stdout=AUDIT_CLEAN, returncode=0)
    assert vr._audit_result("pnpm", outcome).status == vr.NOT_RUN
