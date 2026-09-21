#!/usr/bin/env python3
"""verify_repo — 저장소 단일 검증 진입점 (`plan/impl/IMP-95-100-RELEASE.md` §5 · `plan/OPS.md` OPS-18).

8 단계를 §5 순서대로 실행하고 각 단계를 `PASS` / `FAIL` / `NOT_RUN` 중 하나로 기록한다.

    1 git diff/check + dirty policy      5 UI typecheck/build
    2 Rust build/test/clippy/fmt         6 doc/state validation
    3 Python pytest/ruff/mypy            7 dependency vulnerability scan
    4 schema/proto/DDL conformance       8 impl-guide static checks

**`NOT_RUN` 은 `PASS` 가 아니다.** 도구가 없거나 `--only` 로 빠진 단계는 실행되지 않았다고만 적고
그 상태는 종료 코드(2)와 `overall` 에 그대로 남는다 — §5 금지 목록의 "NOT_RUN 을 PASS 처리".
한 단계 안에서 앞 명령이 FAIL 하면 뒤 명령은 실행하지 않고 `NOT_RUN` 으로 남긴다(단계는 FAIL).

단계 8 은 정책 게이트다. 여기서 걸린 줄은 검사기에 예외를 심어서가 아니라 코드(또는 lead 가
정본으로 고친 규칙)에서 해소한다 — 억제 지시자·예외 목록을 두지 않는 이유.

사용:

    .venv/Scripts/python.exe scripts/verify_repo.py
    .venv/Scripts/python.exe scripts/verify_repo.py --only 1,2,8
    .venv/Scripts/python.exe scripts/verify_repo.py --dry-run
    .venv/Scripts/python.exe scripts/verify_repo.py --allow-dirty --report C:/t/vr.json

종료 코드: `0` = 전 단계 PASS · `1` = FAIL 하나 이상 · `2` = FAIL 없고 NOT_RUN 하나 이상.
(`2` 는 argparse 사용법 오류와도 겹치지만, 그 경우 보고서를 쓰지 않으므로 소비자가 구분한다.)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import TextIO

if __package__:
    from . import supply_chain as sc
else:
    import supply_chain as sc

ROOT = Path(__file__).resolve().parents[1]

SCHEMA = "verify_repo.v1"

PASS = "PASS"
FAIL = "FAIL"
NOT_RUN = "NOT_RUN"

DEFAULT_REPORT = "data/observe/verify_repo.latest.json"

# 보고서 크기 상한 — 로그 전량이 아니라 판정 근거가 되는 꼬리만 남긴다.
TAIL_LINES = 30
TAIL_CHARS = 4000

TIMEOUT_GIT = 120.0
TIMEOUT_CARGO_BUILD = 5400.0
TIMEOUT_CARGO_TEST = 5400.0
TIMEOUT_CARGO_CLIPPY = 5400.0
TIMEOUT_CARGO_FMT = 300.0
TIMEOUT_PYTEST = 3600.0
TIMEOUT_RUFF = 600.0
TIMEOUT_MYPY = 1800.0
TIMEOUT_CONFORMANCE = 1800.0
TIMEOUT_PNPM = 1800.0
TIMEOUT_DOC = 600.0
TIMEOUT_AUDIT = 900.0

# 단계 5 대상 = 데스크 v2 프런트엔드(`package.json` scripts: check = svelte-check, build = vite).
UI_DIR = "stockbot/surface/dashboard/v2"

# 단계 4 대상 = 계약 ↔ 구현 대조 테스트(DEVELOPMENT.md §2 블록).
CONFORMANCE_TESTS = (
    "tests/unit/test_stockcore_conformance.py",
    "tests/unit/test_contract_trace.py",
)

# 단계 8 대상 = 순수 crate(시계·I/O·부동소수 금지 규율이 걸린 계층).
PURE_CRATES = (
    "stock-domain",
    "stock-data",
    "stock-strategy",
    "stock-position",
    "stock-execution",
    "stock-runtime",
    "stock-surface",
)

# `float_money` 적용 범위 = 주문 경로 crate(lead 결정 2026-09-21).
# 연구 커널 `stock-data` 와 계약 crate `stock-domain` 은 제외한다 — 그쪽 f64 는
# `Money`/`i64` 권위값 옆의 통계 형제 필드이고 IMP-CODE-RULES §3 이 허용한다.
ORDER_PATH_CRATES = (
    "stock-strategy",
    "stock-position",
    "stock-execution",
    "stock-runtime",
    "stock-surface",
)

# `clock_now` 예외 = 인가된 Clock 어댑터(lead 결정 2026-09-21). 숨은 억제자가 아니라
# 사유를 달고 보고서 `allowlisted` 목록에 매번 노출되는 명시 목록이며, 사유가 비면
# 예외로 치지 않는다(fail-closed). 새 항목은 lead 결정으로만 추가한다.
CLOCK_ADAPTERS: dict[str, str] = {
    "stock-domain/src/sqlite.rs": (
        "IMP-CODE-RULES §4 Clock abstraction 본체 — 호스트 시계를 읽는 유일 지점"
    ),
}


# ── 명령 실행 ────────────────────────────────────────────────────────────────


@dataclass(frozen=True)
class CommandOutcome:
    """단계를 이루는 한 검사(서브프로세스 1회 또는 로컬 정적 검사 1회)의 결과."""

    command: str
    status: str
    reason: str | None = None
    stdout: str = ""
    stderr: str = ""
    returncode: int | None = None
    raw_stdout: bytes | None = None
    raw_stderr: bytes | None = None


class SubprocessRunner:
    """기본 러너. 테스트는 같은 `run` 시그니처를 가진 대역을 주입한다."""

    def run(
        self, argv: Sequence[str], cwd: Path, timeout: float
    ) -> subprocess.CompletedProcess[bytes]:
        return subprocess.run(
            list(argv),
            cwd=str(cwd),
            capture_output=True,
            timeout=timeout,
            check=False,
        )


def _render(argv: Sequence[str]) -> str:
    """보고서에 남길 사람이 읽는 명령 문자열."""
    if os.name == "nt":
        return subprocess.list2cmdline(list(argv))
    return shlex.join(argv)


def _tail(text: str) -> str:
    if not text:
        return ""
    tail = "\n".join(text.splitlines()[-TAIL_LINES:])
    return tail[-TAIL_CHARS:]


def _decode(stream: str | bytes | None) -> str:
    if stream is None:
        return ""
    if isinstance(stream, bytes):
        return stream.decode("utf-8", errors="replace")
    return stream


def _bytes(stream: str | bytes | None) -> bytes:
    return stream.encode("utf-8") if isinstance(stream, str) else stream or b""


@dataclass(frozen=True)
class ToolPaths:
    """이 호스트에서 실제로 찾은 도구 경로. 없으면 `None` = 해당 검사 NOT_RUN."""

    python: str | None = None
    ruff: str | None = None
    mypy: str | None = None
    cargo: str | None = None
    pnpm: str | None = None
    cargo_audit: str | None = None
    pip_audit: str | None = None

    @classmethod
    def detect(cls, root: Path) -> ToolPaths:
        bin_dir = root / (".venv/Scripts" if os.name == "nt" else ".venv/bin")
        suffix = ".exe" if os.name == "nt" else ""

        def venv_tool(name: str) -> str | None:
            candidate = bin_dir / f"{name}{suffix}"
            return str(candidate) if candidate.is_file() else None

        return cls(
            python=venv_tool("python"),
            ruff=venv_tool("ruff"),
            mypy=venv_tool("mypy"),
            cargo=shutil.which("cargo"),
            pnpm=shutil.which("pnpm.cmd") or shutil.which("pnpm"),
            cargo_audit=shutil.which("cargo-audit"),
            pip_audit=venv_tool("pip-audit") or shutil.which("pip-audit"),
        )


@dataclass
class Context:
    root: Path
    runner: SubprocessRunner
    tools: ToolPaths
    dry_run: bool
    allow_dirty: bool
    git_commit: str | None = None
    dirty: bool | None = None
    _git_meta: list[CommandOutcome] | None = None
    supply_chain: dict | None = None

    def execute(
        self, argv: Sequence[str], *, timeout: float, cwd: Path | None = None,
        full_stdout: bool = False,
    ) -> CommandOutcome:
        """서브프로세스 1회. 예외를 삼키지 않고 FAIL + reason 으로 적는다."""
        rendered = _render(argv)
        if self.dry_run:
            return CommandOutcome(rendered, NOT_RUN, "--dry-run: 계획만 출력")
        work_dir = cwd or self.root
        try:
            completed = self.runner.run(argv, work_dir, timeout)
        except subprocess.TimeoutExpired as exc:
            return CommandOutcome(
                rendered,
                FAIL,
                f"timeout {timeout:.0f}s 초과",
                _decode(exc.stdout) if full_stdout else _tail(_decode(exc.stdout)),
                _decode(exc.stderr) if full_stdout else _tail(_decode(exc.stderr)),
                raw_stdout=_bytes(exc.stdout) if full_stdout else None,
                raw_stderr=_bytes(exc.stderr) if full_stdout else None,
            )
        except OSError as exc:
            return CommandOutcome(rendered, FAIL, f"실행 실패: {type(exc).__name__}: {exc}")
        except Exception as exc:  # 러너 자체 결함도 통과시키지 않는다
            return CommandOutcome(rendered, FAIL, f"러너 예외: {type(exc).__name__}: {exc}")
        stdout = _decode(completed.stdout)
        if not full_stdout:
            stdout = _tail(stdout)
        stderr = _decode(completed.stderr)
        if not full_stdout:
            stderr = _tail(stderr)
        if completed.returncode == 0:
            return CommandOutcome(rendered, PASS, None, stdout, stderr, completed.returncode,
                                  _bytes(completed.stdout) if full_stdout else None,
                                  _bytes(completed.stderr) if full_stdout else None)
        return CommandOutcome(rendered, FAIL, f"exit {completed.returncode}", stdout, stderr,
                              completed.returncode,
                              _bytes(completed.stdout) if full_stdout else None,
                              _bytes(completed.stderr) if full_stdout else None)

    def skipped(self, argv: Sequence[str], reason: str) -> CommandOutcome:
        return CommandOutcome(_render(argv), NOT_RUN, reason)

    def sequence(
        self, planned: Sequence[tuple[Sequence[str], float, Path | None]]
    ) -> list[CommandOutcome]:
        """앞 명령이 FAIL 이면 뒤는 실행하지 않고 NOT_RUN 으로 남긴다."""
        outcomes: list[CommandOutcome] = []
        halted = False
        for argv, timeout, cwd in planned:
            if halted:
                outcomes.append(self.skipped(argv, "앞 명령 FAIL 로 미실행"))
                continue
            outcome = self.execute(argv, timeout=timeout, cwd=cwd)
            outcomes.append(outcome)
            if outcome.status == FAIL:
                halted = True
        return outcomes

    def git_metadata(self) -> list[CommandOutcome]:
        """`git_commit` / `dirty` 헤더 값을 채운다(1회만 실행, 결과 캐시)."""
        if self._git_meta is not None:
            return self._git_meta
        if self.dry_run:
            self._git_meta = [
                self.skipped(["git", "rev-parse", "HEAD"], "--dry-run: 계획만 출력"),
                self.skipped(["git", "status", "--porcelain"], "--dry-run: 계획만 출력"),
            ]
            return self._git_meta
        head = self.execute(["git", "rev-parse", "HEAD"], timeout=TIMEOUT_GIT)
        if head.status == PASS:
            self.git_commit = head.stdout.strip() or None
        status = self.execute(["git", "status", "--porcelain"], timeout=TIMEOUT_GIT)
        if status.status == PASS:
            self.dirty = bool(status.stdout.strip())
        self._git_meta = [head, status]
        return self._git_meta


# ── 단계 8: impl-guide 정적 검사 ─────────────────────────────────────────────


@dataclass(frozen=True)
class StaticRule:
    id: str
    pattern: re.Pattern[str]
    why: str
    # 적용 crate. None = 순수 crate 전체.
    scope: tuple[str, ...] | None = None

    def applies_to(self, crate: str) -> bool:
        return self.scope is None or crate in self.scope


@dataclass(frozen=True)
class StaticFinding:
    crate: str
    path: str
    line: int
    rule: str
    text: str

    def render(self) -> str:
        return f"{self.path}:{self.line}: [{self.rule}] {self.text}"


STATIC_RULES: tuple[StaticRule, ...] = (
    StaticRule(
        "clock_now",
        re.compile(r"\b(?:SystemTime|Instant)::now\s*\("),
        "IMP-CODE-RULES §4·§12 — 결정론 커널은 시계를 직접 읽지 않는다(Clock 이 timestamp 를 넣는다)",
    ),
    StaticRule(
        "panic_unwrap",
        re.compile(r"\.unwrap\(\)|\.expect\("),
        "IMP-CODE-RULES §10 — 테스트 밖 unwrap/expect 금지",
    ),
    StaticRule(
        "float_money",
        re.compile(
            r"\b\w*"
            r"(?:price|qty|quantity|money|notional|cash|fee|amount)"
            r"\w*\s*:\s*(?:Option\s*<\s*)?f64\b",
            re.IGNORECASE,
        ),
        "IMP-CODE-RULES §3·§12 — 주문 경로에서 가격·수량·금액·수수료는 f64 금지(Fixed 정수)",
        ORDER_PATH_CRATES,
    ),
)


def allowlist_reason(finding: StaticFinding) -> str | None:
    """인가된 예외면 사유를, 아니면 `None`. 사유가 비면 예외로 치지 않는다."""
    if finding.rule != "clock_now":
        return None
    reason = CLOCK_ADAPTERS.get(finding.path)
    if reason is None or not reason.strip():
        return None
    return reason

_STRING_LITERAL = re.compile(r'"(?:\\.|[^"\\])*"')
_CHAR_LITERAL = re.compile(r"'(?:\\.|[^'\\])'")


def _code_only(line: str) -> str:
    """문자열·문자 리터럴과 줄 끝 주석을 비운 사본 — 중괄호 깊이와 패턴 오탐을 함께 막는다."""
    without_strings = _CHAR_LITERAL.sub("''", _STRING_LITERAL.sub('""', line))
    comment = without_strings.find("//")
    return without_strings if comment < 0 else without_strings[:comment]


def scan_rust_file(path: Path, crate: str, rel: str) -> list[StaticFinding]:
    """한 `.rs` 파일의 금지 패턴. 주석 줄과 `#[cfg(test)]` 블록은 제외한다.

    제외 근거: doc 주석(`///`·`//!`)은 규칙을 **설명**하는 줄이고(IMP-95-100 §5 지시),
    `#[cfg(test)]` 본문은 IMP-CODE-RULES §10·§11 이 unwrap/expect 를 허용·요구하는 코드다.
    규칙별 적용 crate(`StaticRule.scope`)도 여기서 걸러진다.
    """
    text = path.read_text(encoding="utf-8", errors="replace")
    rules = [rule for rule in STATIC_RULES if rule.applies_to(crate)]
    findings: list[StaticFinding] = []
    depth = 0
    test_depth: int | None = None
    pending_cfg_test = False

    for lineno, raw in enumerate(text.splitlines(), start=1):
        stripped = raw.strip()
        code = _code_only(raw)
        opens = code.count("{")
        closes = code.count("}")
        is_comment = stripped.startswith("//")
        in_test = test_depth is not None

        if not in_test and not is_comment:
            if stripped.startswith("#[cfg(test)]"):
                pending_cfg_test = True
            if pending_cfg_test and opens > 0:
                test_depth = depth  # 블록 진입 — 깊이가 여기로 돌아오면 끝
                pending_cfg_test = False
            elif pending_cfg_test and code.rstrip().endswith(";"):
                pending_cfg_test = False  # `#[cfg(test)] mod tests;` — 본문은 다른 파일
            elif not pending_cfg_test:
                for rule in rules:
                    if rule.pattern.search(code):
                        findings.append(
                            StaticFinding(crate, rel, lineno, rule.id, stripped[:200])
                        )

        depth += opens - closes
        if test_depth is not None and depth <= test_depth:
            test_depth = None

    return findings


@dataclass(frozen=True)
class ScanResult:
    findings: list[StaticFinding]
    allowlisted: list[tuple[StaticFinding, str]]
    scanned: int
    missing: list[str]

    def allowlist_lines(self) -> list[str]:
        return [f"allowlisted {f.render()} — {reason}" for f, reason in self.allowlisted]


def scan_pure_crates(rust_root: Path, crates: Sequence[str] = PURE_CRATES) -> ScanResult:
    """순수 crate `src/` 전수 스캔. 인가된 예외는 findings 가 아니라 allowlisted 로 분리한다."""
    findings: list[StaticFinding] = []
    allowlisted: list[tuple[StaticFinding, str]] = []
    scanned = 0
    missing: list[str] = []
    for crate in crates:
        src = rust_root / crate / "src"
        if not src.is_dir():
            missing.append(crate)
            continue
        for path in sorted(src.rglob("*.rs")):
            scanned += 1
            rel = path.relative_to(rust_root).as_posix()
            for finding in scan_rust_file(path, crate, rel):
                reason = allowlist_reason(finding)
                if reason is None:
                    findings.append(finding)
                else:
                    allowlisted.append((finding, reason))
    return ScanResult(findings, allowlisted, scanned, missing)


# ── 단계 정의 ────────────────────────────────────────────────────────────────


def step_git(ctx: Context) -> list[CommandOutcome]:
    outcomes = list(ctx.git_metadata())
    outcomes.append(ctx.execute(["git", "diff", "--check"], timeout=TIMEOUT_GIT))
    if ctx.dry_run:
        outcomes.append(
            CommandOutcome("dirty policy", NOT_RUN, "--dry-run: 계획만 출력")
        )
        return outcomes
    if ctx.dirty is None:
        outcomes.append(
            CommandOutcome("dirty policy", NOT_RUN, "git 상태를 못 읽어 dirty 판정 불가")
        )
    elif ctx.dirty and not ctx.allow_dirty:
        outcomes.append(
            CommandOutcome(
                "dirty policy",
                FAIL,
                "작업 트리 dirty — dirty build 는 promotion 불가"
                "(IMP-95-100-RELEASE §1). 의도한 검증이면 --allow-dirty",
            )
        )
    elif ctx.dirty:
        outcomes.append(
            CommandOutcome(
                "dirty policy",
                PASS,
                "--allow-dirty: dirty 를 허용했다 — 이 트리의 artifact 는 promotion 불가",
            )
        )
    else:
        outcomes.append(CommandOutcome("dirty policy", PASS, "clean tree"))
    return outcomes


def step_rust(ctx: Context) -> list[CommandOutcome]:
    cargo = ctx.tools.cargo
    rust_dir = ctx.root / "rust"
    planned = (
        (["cargo", "build", "--workspace", "--all-targets"], TIMEOUT_CARGO_BUILD),
        (["cargo", "test", "--workspace", "--all-targets"], TIMEOUT_CARGO_TEST),
        (
            ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
            TIMEOUT_CARGO_CLIPPY,
        ),
        (["cargo", "fmt", "--all", "--check"], TIMEOUT_CARGO_FMT),
    )
    if cargo is None:
        return [ctx.skipped(argv, "cargo 미발견 — Rust 검증 미실행") for argv, _ in planned]
    if not rust_dir.is_dir():
        return [ctx.skipped(argv, f"{rust_dir} 없음") for argv, _ in planned]
    return ctx.sequence([([cargo, *argv[1:]], timeout, rust_dir) for argv, timeout in planned])


def _basetemp() -> Path:
    """Windows MAX_PATH·%TEMP% 함정을 피하는 짧은 pytest basetemp."""
    return Path(tempfile.gettempdir()) / "verify_repo_pt"


def _pytest_argv(python: str, targets: Sequence[str], basetemp: Path) -> list[str]:
    return [
        python,
        "-m",
        "pytest",
        *targets,
        "-q",
        "-p",
        "no:cacheprovider",
        f"--basetemp={basetemp.as_posix()}",
    ]


def step_python(ctx: Context) -> list[CommandOutcome]:
    python = ctx.tools.python
    basetemp = _basetemp()
    pytest_argv = _pytest_argv(python or "python", ["tests/"], basetemp)
    ruff_argv = [ctx.tools.ruff or "ruff", "check", "stockbot/", "tests/", "scripts/"]
    mypy_argv = [ctx.tools.mypy or "mypy", "stockbot"]

    outcomes: list[CommandOutcome] = []
    if python is None:
        outcomes.append(ctx.skipped(pytest_argv, ".venv python 미발견 — pytest 미실행"))
    else:
        temp_reason = _ensure_dir(ctx, basetemp)
        if temp_reason is not None:
            outcomes.append(ctx.skipped(pytest_argv, temp_reason))
        else:
            outcomes.append(ctx.execute(pytest_argv, timeout=TIMEOUT_PYTEST))

    if ctx.tools.ruff is None:
        outcomes.append(ctx.skipped(ruff_argv, "ruff 미설치 — lint 미실행"))
    else:
        outcomes.append(ctx.execute(ruff_argv, timeout=TIMEOUT_RUFF))

    if ctx.tools.mypy is None:
        outcomes.append(ctx.skipped(mypy_argv, "mypy 미설치 — 타입 검사 미실행"))
    else:
        outcomes.append(ctx.execute(mypy_argv, timeout=TIMEOUT_MYPY))
    return outcomes


def _ensure_dir(ctx: Context, path: Path) -> str | None:
    """디렉터리 확보. 실패 사유가 있으면 그 문자열(= NOT_RUN reason)을 돌려준다."""
    if ctx.dry_run:
        return None
    try:
        path.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        return f"basetemp 생성 실패: {type(exc).__name__}: {exc}"
    return None


def step_conformance(ctx: Context) -> list[CommandOutcome]:
    python = ctx.tools.python
    basetemp = _basetemp()
    argv = _pytest_argv(python or "python", CONFORMANCE_TESTS, basetemp)
    if python is None:
        return [ctx.skipped(argv, ".venv python 미발견 — conformance 미실행")]
    missing = [t for t in CONFORMANCE_TESTS if not (ctx.root / t).is_file()]
    if missing:
        return [ctx.skipped(argv, f"테스트 파일 없음: {', '.join(missing)}")]
    reason = _ensure_dir(ctx, basetemp)
    if reason is not None:
        return [ctx.skipped(argv, reason)]
    return [ctx.execute(argv, timeout=TIMEOUT_CONFORMANCE)]


def step_ui(ctx: Context) -> list[CommandOutcome]:
    pnpm = ctx.tools.pnpm
    ui_dir = ctx.root / UI_DIR
    planned = (["pnpm", "run", "check"], ["pnpm", "run", "build"])
    if pnpm is None:
        return [ctx.skipped(argv, "pnpm 미발견 — UI 검증 미실행") for argv in planned]
    if not (ui_dir / "package.json").is_file():
        return [ctx.skipped(argv, f"{UI_DIR}/package.json 없음") for argv in planned]
    return ctx.sequence([([pnpm, *argv[1:]], TIMEOUT_PNPM, ui_dir) for argv in planned])


def step_docs(ctx: Context) -> list[CommandOutcome]:
    python = ctx.tools.python
    planned = (
        ["python", "scripts/aibrain/validate_state.py"],
        ["python", "scripts/aibrain/sync_claude_cursor.py", "--check"],
    )
    if python is None:
        return [ctx.skipped(argv, ".venv python 미발견 — 문서·상태 검증 미실행") for argv in planned]
    return ctx.sequence([([python, *argv[1:]], TIMEOUT_DOC, None) for argv in planned])


def step_audit(ctx: Context) -> list[CommandOutcome]:
    """Run all three audits, retain exact reports, and bind local inventory evidence."""
    outcomes: list[CommandOutcome] = []
    store = sc.Objects(ctx.root / sc.DIRECTORY)
    materials: dict[str, str] = {}
    issues: list[str] = []
    scans: dict[str, str] = {}
    metadata = {}
    try:
        if not ctx.dry_run:
            for path in (*sc.LOCKS.values(), "rust/Cargo.toml", "pyproject.toml",
                         f"{UI_DIR}/package.json", "scripts/verify_repo.py"):
                try:
                    materials[path] = store.put((ctx.root / path).read_bytes())
                except OSError as exc:
                    issues.append(f"{path}: {type(exc).__name__}: {exc.strerror}")
        commands = {
            "cargo": ([ctx.tools.cargo or "cargo", "audit", "--json"],
                      ctx.tools.cargo_audit if ctx.tools.cargo else None, ctx.root / "rust",
                      "cargo-audit 미설치 — Rust 취약점 스캔 미실행"),
            "python": ([ctx.tools.pip_audit or "pip-audit", "--progress-spinner", "off",
                        "--format", "json", "--no-deps", "--disable-pip"],
                       ctx.tools.pip_audit, ctx.root, "pip-audit 미설치 — Python 취약점 스캔 미실행"),
            "pnpm": ([ctx.tools.pnpm or "pnpm", "audit", "--json"],
                     ctx.tools.pnpm, ctx.root / UI_DIR, "pnpm 미발견 — JS/TS 취약점 스캔 미실행"),
        }
        for ecosystem, (argv, tool, cwd, unavailable) in commands.items():
            reason = unavailable if tool is None else None
            if not ctx.dry_run and reason is None:
                required = [sc.LOCKS[ecosystem]]
                if ecosystem == "pnpm":
                    required.append(f"{UI_DIR}/package.json")
                missing = [path for path in required if not (ctx.root / path).is_file()]
                if missing:
                    reason = f"{', '.join(missing)} 없음 — 취약점 스캔 미실행"
                    if ecosystem == "python":
                        reason += " — authoritative Python lock missing; production inventory unpinned"
                elif ecosystem == "python":
                    try:
                        requirements = store.put(sc.python_requirements(ctx.root))
                        argv += ["-r", str(store.directory / requirements)]
                    except (OSError, ValueError, KeyError, TypeError) as exc:
                        reason = f"Python scan input unavailable: {exc}"
            raw = (ctx.skipped(argv, reason) if reason else
                   ctx.execute(argv, timeout=TIMEOUT_AUDIT, cwd=cwd, full_stdout=True))
            outcomes.append(_audit_result(ecosystem, raw))
            if not ctx.dry_run:
                tool_sha = None
                if tool:
                    try:
                        tool_path = Path(tool)
                        if not tool_path.is_absolute():
                            tool_path = ctx.root / tool_path
                        tool_sha = store.put(tool_path.read_bytes())
                    except OSError as exc:
                        issues.append(f"{ecosystem} scanner executable: {type(exc).__name__}: {exc.strerror}")
                command = [Path(argv[0]).name, *[
                    str(Path(arg).relative_to(ctx.root)) if Path(arg).is_absolute()
                    and Path(arg).is_relative_to(ctx.root) else arg for arg in argv[1:]
                ]]
                scans[ecosystem] = store.json({
                    "tool": tool_sha, "command": _render(command), "exit_code": raw.returncode,
                    "input": materials.get(sc.LOCKS[ecosystem]),
                    "stdout": store.put(raw.raw_stdout if raw.raw_stdout is not None else b""),
                    "stderr": store.put(raw.raw_stderr if raw.raw_stderr is not None else b""),
                })
        if ctx.dry_run:
            return outcomes
        if ctx.tools.cargo:
            result = ctx.execute([ctx.tools.cargo, "metadata", "--offline", "--locked",
                                  "--all-features", "--format-version", "1"],
                                 timeout=TIMEOUT_AUDIT, cwd=ctx.root / "rust", full_stdout=True)
            if result.status == PASS:
                try:
                    metadata = sc.read_json(result.raw_stdout or b"")
                except ValueError as exc:
                    issues.append(f"cargo metadata: {exc}")
            else:
                issues.append(f"cargo metadata unavailable: {result.reason}")
        tree = ctx.execute(["git", "rev-parse", "HEAD^{tree}"], timeout=TIMEOUT_GIT)
        ctx.supply_chain = sc.produce(
            ctx.root, store, {"git_commit": ctx.git_commit, "git_tree": tree.stdout.strip()
                             if tree.status == PASS else None, "dirty": ctx.dirty},
            metadata, scans, materials, issues,
        )
        summary = ctx.supply_chain["summary"]
        status = {sc.VERIFIED: PASS, sc.NOT_VERIFIED: NOT_RUN, sc.BLOCKED: FAIL}[summary["status"]]
        outcomes.append(CommandOutcome("supply-chain evidence", status,
                                       json.dumps(ctx.supply_chain, sort_keys=True)))
    except (OSError, ValueError, KeyError, TypeError, AttributeError) as exc:
        outcomes.append(CommandOutcome("supply-chain evidence", NOT_RUN, f"NOT_VERIFIED: {exc}"))
    return outcomes


def _audit_result(ecosystem: str, outcome: CommandOutcome) -> CommandOutcome:
    """Only valid, complete scanner JSON supports PASS/FAIL; outages are NOT_RUN."""
    if outcome.status == NOT_RUN:
        return outcome
    label = {"cargo": "Rust", "python": "Python", "pnpm": "JS/TS"}[ecosystem]
    report = sc.scan_report(ecosystem, outcome.raw_stdout or b"", outcome.returncode)
    status = sc.scan_gate(report)
    reason = outcome.reason
    if status == NOT_RUN:
        reason = f"유효한 {ecosystem} audit 결과 없음 — {label} 취약점 스캔 미완료"
        if outcome.reason:
            reason += f" ({outcome.reason})"
    elif status == FAIL:
        reason = f"{label} 취약점 {report['total']}건"
        if outcome.reason:
            reason += f" ({outcome.reason})"
    return CommandOutcome(outcome.command, status, reason, _tail(outcome.stdout), _tail(outcome.stderr))


def step_static(ctx: Context) -> list[CommandOutcome]:
    label = f"static-scan {'·'.join(PURE_CRATES)} (src/*.rs)"
    if ctx.dry_run:
        return [CommandOutcome(label, NOT_RUN, "--dry-run: 계획만 출력")]
    rust_root = ctx.root / "rust"
    if not rust_root.is_dir():
        return [CommandOutcome(label, NOT_RUN, f"{rust_root} 없음 — 정적 검사 미실행")]
    try:
        result = scan_pure_crates(rust_root)
    except OSError as exc:
        return [CommandOutcome(label, FAIL, f"스캔 실패: {type(exc).__name__}: {exc}")]
    if result.scanned == 0:
        return [CommandOutcome(label, NOT_RUN, "스캔 대상 .rs 파일 0 — 정적 검사 미실행")]

    allowlisted = result.allowlist_lines()
    notes = f"{result.scanned} 파일 스캔 · allowlisted {len(allowlisted)}"
    if result.missing:
        notes += f" · src 없는 crate: {', '.join(result.missing)}"
    if not result.findings:
        return [CommandOutcome(label, PASS, notes, _tail("\n".join(allowlisted)))]

    by_rule: dict[str, int] = {}
    for finding in result.findings:
        by_rule[finding.rule] = by_rule.get(finding.rule, 0) + 1
    summary = ", ".join(f"{rule}={count}" for rule, count in sorted(by_rule.items()))
    why = " / ".join(f"{rule.id}: {rule.why}" for rule in STATIC_RULES if rule.id in by_rule)
    detail = "\n".join([*(f.render() for f in result.findings), *allowlisted])
    return [
        CommandOutcome(
            label,
            FAIL,
            f"금지 패턴 {len(result.findings)}건({summary}) · {notes} · {why}",
            _tail(detail),
        )
    ]


@dataclass(frozen=True)
class StepSpec:
    id: int
    name: str
    run: Callable[[Context], list[CommandOutcome]]


STEPS: tuple[StepSpec, ...] = (
    StepSpec(1, "git diff/check + dirty policy", step_git),
    StepSpec(2, "Rust build/test/clippy/fmt", step_rust),
    StepSpec(3, "Python pytest/ruff/mypy", step_python),
    StepSpec(4, "schema/proto/DDL conformance", step_conformance),
    StepSpec(5, "UI typecheck/build", step_ui),
    StepSpec(6, "doc/state validation", step_docs),
    StepSpec(7, "dependency vulnerability scan", step_audit),
    StepSpec(8, "impl-guide static checks", step_static),
)


# ── 집계·보고서 ──────────────────────────────────────────────────────────────


def combine(statuses: Sequence[str]) -> str:
    """FAIL > NOT_RUN > PASS. 빈 목록은 NOT_RUN(아무것도 실행되지 않았다)."""
    if not statuses:
        return NOT_RUN
    if FAIL in statuses:
        return FAIL
    if NOT_RUN in statuses:
        return NOT_RUN
    return PASS


def exit_code(overall: str) -> int:
    if overall == FAIL:
        return 1
    if overall == NOT_RUN:
        return 2
    return 0


def _step_record(spec: StepSpec, outcomes: Sequence[CommandOutcome], duration: float) -> dict:
    status = combine([o.status for o in outcomes])
    reasons = [
        f"[{o.status}] {o.command}: {o.reason}"
        for o in outcomes
        if o.reason and o.status != PASS
    ]
    if not reasons:
        reasons = [f"{o.command}: {o.reason}" for o in outcomes if o.reason]
    stdout_tail = _tail(
        "\n".join(f"$ {o.command}\n{o.stdout}" for o in outcomes if o.stdout)
    )
    stderr_tail = _tail(
        "\n".join(f"$ {o.command}\n{o.stderr}" for o in outcomes if o.stderr)
    )
    return {
        "id": spec.id,
        "name": spec.name,
        "status": status,
        "duration_s": round(duration, 3),
        "command": [o.command for o in outcomes],
        "stdout_tail": stdout_tail,
        "stderr_tail": stderr_tail,
        "reason": "; ".join(reasons) if reasons else None,
    }


def write_report(path: Path, report: dict) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(path.suffix + ".tmp")
    tmp.write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    os.replace(tmp, path)


def parse_only(raw: str | None) -> set[int] | None:
    if raw is None:
        return None
    selected: set[int] = set()
    valid = {spec.id for spec in STEPS}
    for token in raw.split(","):
        token = token.strip()
        if not token:
            continue
        if not token.isdigit() or int(token) not in valid:
            raise ValueError(f"--only 값이 단계 번호가 아니다: {token!r} (가능: 1..{len(STEPS)})")
        selected.add(int(token))
    if not selected:
        raise ValueError("--only 에 단계 번호가 없다")
    return selected


def run_steps(ctx: Context, selected: set[int] | None) -> list[dict]:
    records: list[dict] = []
    only_label = ",".join(str(i) for i in sorted(selected)) if selected else ""
    for spec in STEPS:
        if selected is not None and spec.id not in selected:
            records.append(
                _step_record(
                    spec,
                    [CommandOutcome("(미선택)", NOT_RUN, f"--only {only_label} 로 제외")],
                    0.0,
                )
            )
            continue
        started = time.monotonic()
        outcomes = spec.run(ctx)
        records.append(_step_record(spec, outcomes, time.monotonic() - started))
    return records


def _write_console(message: str, stream: TextIO) -> None:
    """콘솔에 없는 문자는 보이는 escape로 남긴다. UTF-8 JSON 원문은 바꾸지 않는다."""
    try:
        stream.write(message)
    except UnicodeEncodeError as exc:
        stream.write(message.encode(exc.encoding, errors="backslashreplace").decode(exc.encoding))


class ConsoleArgumentParser(argparse.ArgumentParser):
    def _print_message(self, message: str, file: TextIO | None = None) -> None:
        if message:
            _write_console(message, file if file is not None else sys.stderr)


def main(
    argv: Sequence[str] | None = None,
    *,
    runner: SubprocessRunner | None = None,
    tools: ToolPaths | None = None,
    root: Path | None = None,
) -> int:
    parser = ConsoleArgumentParser(
        prog="verify_repo",
        description="IMP-95-100-RELEASE §5 8단계 검증 — NOT_RUN 은 PASS 가 아니다.",
    )
    parser.add_argument("--only", help="실행할 단계 번호(예: 1,2,8). 나머지는 NOT_RUN 으로 남는다")
    parser.add_argument("--report", default=DEFAULT_REPORT, help=f"보고서 경로(기본 {DEFAULT_REPORT})")
    parser.add_argument("--dry-run", action="store_true", help="명령을 실행하지 않고 계획만 출력")
    parser.add_argument(
        "--allow-dirty",
        action="store_true",
        help="dirty 트리를 단계 1 FAIL 로 보지 않는다(그래도 promotion 불가)",
    )
    args = parser.parse_args(list(argv) if argv is not None else None)

    try:
        selected = parse_only(args.only)
    except ValueError as exc:
        parser.error(str(exc))  # SystemExit(2) 로 끝난다
        return 2

    repo_root = (root or ROOT).resolve()
    ctx = Context(
        root=repo_root,
        runner=runner or SubprocessRunner(),
        tools=tools if tools is not None else ToolPaths.detect(repo_root),
        dry_run=bool(args.dry_run),
        allow_dirty=bool(args.allow_dirty),
    )

    started_at = datetime.now(UTC).isoformat()
    if not ctx.dry_run:
        ctx.git_metadata()  # 헤더(git_commit·dirty)는 단계 1 선택 여부와 무관하게 채운다
    steps = run_steps(ctx, selected)
    overall = combine([step["status"] for step in steps])

    report = {
        "schema": SCHEMA,
        "git_commit": ctx.git_commit,
        "dirty": ctx.dirty,
        "started_at": started_at,
        "steps": steps,
        "overall": overall,
        "supply_chain": ctx.supply_chain,
    }

    report_path = Path(args.report)
    if not report_path.is_absolute():
        report_path = repo_root / report_path
    write_report(report_path, report)

    for step in steps:
        line = f"[{step['status']:<7}] {step['id']} {step['name']} ({step['duration_s']:.1f}s)"
        _write_console(line + "\n", sys.stdout)
        if step["reason"]:
            _write_console(f"          {step['reason']}\n", sys.stdout)
    _write_console(f"overall={overall}  report={report_path}\n", sys.stdout)
    return exit_code(overall)


if __name__ == "__main__":
    sys.exit(main())
