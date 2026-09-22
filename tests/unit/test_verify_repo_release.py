"""scripts/verify_repo.py — §1 ReleaseBundle 생산과 §6 PLATFORM-100 판정 기록.

실제 `release_bundle`·`verify_platform_100` 실행 파일은 한 번도 돌리지 않는다.
러너와 도구 경로를 주입해 **무엇을 어떤 순서로 계획했고 그 결과를 어떻게 적는가**만
고정한다. 두 불변식:

1. 두 항목은 §5 여덟 단계에 끼어들지 않고 `overall`·종료 코드를 바꾸지 않는다
   (`stock_runtime::release::verification::VERIFY_REPO_STEPS` 가 id·이름까지 고정,
   §14 는 verify_repo PASS 를 PLATFORM-100 의 입력으로 요구 = 순환 방지).
2. 도구 미빌드·입력 부족(종료 코드 2)은 `NOT_RUN` 이고 절대 `PASS` 가 아니다.
"""

from __future__ import annotations

import json
import re
import subprocess
from dataclasses import replace
from pathlib import Path

import pytest
import scripts.verify_repo as vr

from tests.unit.test_verify_repo import ALL_TOOLS, FakeRunner, make_repo, run_main

BUNDLE_TOOLS = replace(
    ALL_TOOLS, release_bundle="fake-release-bundle", verify_platform_100="fake-verify-100"
)
MANIFEST = json.dumps({"release_bundle_id": "rb-abcdef012345"})
REGISTRY = json.dumps({"schema": "platform_check_registry.v1", "checks": []})


def release_doc(tmp_path: Path) -> dict:
    """`main` 이 보고서 옆에 쓴 형제 문서."""
    return json.loads((tmp_path / "report.release.json").read_text(encoding="utf-8"))


def produced(runner: FakeRunner, repo: Path) -> FakeRunner:
    """`release_bundle` 이 매니페스트를 남긴 것처럼 굴게 만드는 대역."""
    runner.results.setdefault("fake-cargo -vV", (0, "cargo 1.97.1\nhost: x86_64-unknown-linux-gnu\n", ""))
    runner.results.setdefault("fake-verify-100 --bundle", (0, REGISTRY, ""))

    original = runner.run

    def run(argv, cwd, timeout):
        if argv[0] == "fake-release-bundle":
            Path(argv[argv.index("--out") + 1]).write_text(MANIFEST, encoding="utf-8")
            return original(argv, cwd, timeout)
        return original(argv, cwd, timeout)

    runner.run = run  # type: ignore[method-assign]
    return runner


# ── overall 경계 ─────────────────────────────────────────────────────────────


@pytest.mark.parametrize("acceptance_code, acceptance", [(0, vr.PASS), (1, vr.FAIL)])
def test_platform_100_verdict_never_moves_verify_repo_overall(
    tmp_path, acceptance_code, acceptance
):
    """§6 판정이 FAIL 이어도 §5 의 `overall` 과 종료 코드는 그대로다."""
    repo = make_repo(tmp_path)
    runner = produced(FakeRunner(), repo)
    runner.results["fake-verify-100 --release"] = (acceptance_code, "PLATFORM-100", "")
    code, report = run_main(repo, ["--only", "1"], runner, tools=BUNDLE_TOOLS)

    document = release_doc(repo)
    assert document["platform_100"]["acceptance"] == acceptance
    assert document["platform_100"]["status"] == vr.PASS  # 판정 문서를 생성했다는 뜻
    assert document["affects_overall"] is False
    # 단계 2..8 이 --only 로 빠졌으니 NOT_RUN, 종료 코드 2 — 판정과 무관하게 동일하다.
    assert report["overall"] == vr.NOT_RUN
    assert code == 2
    assert [s["id"] for s in report["steps"]] == [1, 2, 3, 4, 5, 6, 7, 8]


def test_release_record_is_a_sibling_document_not_a_ninth_step(tmp_path):
    """보고서 스키마는 `deny_unknown_fields` 라 키를 더할 수 없다 — 형제 파일로 나간다."""
    repo = make_repo(tmp_path)
    _, report = run_main(repo, ["--only", "1"], FakeRunner(), tools=ALL_TOOLS)
    assert set(report) == {
        "schema", "git_commit", "dirty", "started_at", "steps", "overall", "supply_chain",
    }
    assert len(report["steps"]) == len(vr.STEPS) == 8
    document = release_doc(repo)
    assert document["schema"] == "verify_repo_release.v1"
    assert document["verify_repo_report"] == str(repo / "report.json")
    assert document["verify_repo_overall"] == report["overall"]


# ── NOT_RUN ≠ PASS ───────────────────────────────────────────────────────────


def test_unbuilt_tools_are_not_run_and_name_the_build_command(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    code, _ = run_main(repo, ["--only", "1"], runner, tools=ALL_TOOLS)
    document = release_doc(repo)

    assert document["release_bundle"]["status"] == vr.NOT_RUN
    assert document["release_bundle"]["path"] is None
    assert "cargo build -p stock-host --bin release_bundle" in document["release_bundle"]["reason"]
    assert document["platform_100"]["status"] == vr.NOT_RUN
    assert document["platform_100"]["acceptance"] is None
    # 미빌드 도구는 서브프로세스를 하나도 만들지 않는다.
    assert not [call for call in runner.calls if "release" in call or "verify-100" in call]
    assert code == 2


def test_refused_manifest_is_not_run_and_blocks_the_verdict(tmp_path):
    """생산자가 없는 축(`--proto` 등)을 못 받으면 종료 코드 2 = NOT_RUN 이고,
    판정은 입력 부재로 아예 시작하지 않는다."""
    repo = make_repo(tmp_path)
    runner = produced(FakeRunner(), repo)
    runner.results["fake-release-bundle"] = (
        2, "", "release_bundle: schemas.proto_sha256 has no canonical producer",
    )
    run_main(repo, ["--only", "1"], runner, tools=BUNDLE_TOOLS)
    document = release_doc(repo)

    assert document["release_bundle"]["status"] == vr.NOT_RUN
    assert "proto_sha256" in document["release_bundle"]["stderr_tail"]
    assert document["platform_100"]["status"] == vr.NOT_RUN
    assert "입력 부재" in document["platform_100"]["reason"]
    assert document["platform_100"]["report"] is None


def test_missing_host_triple_is_not_run(tmp_path):
    """`target` 의 유일한 생산자는 `cargo -vV` 의 `host:` — 없으면 지어내지 않는다."""
    repo = make_repo(tmp_path)
    runner = produced(FakeRunner(), repo)
    runner.results["fake-cargo -vV"] = (0, "cargo 1.97.1\n", "")
    run_main(repo, ["--only", "1"], runner, tools=BUNDLE_TOOLS)
    document = release_doc(repo)

    assert document["release_bundle"]["status"] == vr.NOT_RUN
    assert "host:" in document["release_bundle"]["reason"]
    assert document["release_bundle"]["path"] is None


def test_dry_run_plans_both_without_executing(tmp_path):
    repo = make_repo(tmp_path)
    runner = FakeRunner()
    run_main(repo, ["--dry-run"], runner, tools=BUNDLE_TOOLS)
    document = release_doc(repo)

    for name in ("release_bundle", "platform_100"):
        assert document[name]["status"] == vr.NOT_RUN
        assert document[name]["reason"] == "--dry-run: 계획만 출력"
    assert "--supply-chain" in document["release_bundle"]["command"]
    # 신규 판정에 `--verify-report` 는 없다: §5 보고서는 판정기의 인자가 아니라
    # 증거 저장소의 객체다(GPT-AUTO-CHECK-0063 P0-1).
    assert "--verify-report" not in document["platform_100"]["command"]
    assert runner.calls == []


# ── 배선 ─────────────────────────────────────────────────────────────────────


def test_operator_axes_pass_through_and_the_report_binds_the_manifest(tmp_path):
    """`--release-arg` 는 그대로 전달되고, 매니페스트는 방금 쓴 보고서에 묶인다."""
    repo = make_repo(tmp_path)
    runner = produced(FakeRunner(), repo)
    runner.results["fake-verify-100 --release"] = (1, "PLATFORM-100 FAIL", "")
    run_main(
        repo,
        # 값이 `-` 로 시작하면 `=` 로 붙인다(argparse 가 옵션으로 읽지 않게).
        ["--only", "1", "--release-arg=--proto", "--release-arg", "rust/a.proto"],
        runner,
        tools=BUNDLE_TOOLS,
    )
    document = release_doc(repo)

    command = document["release_bundle"]["command"]
    assert "--proto rust/a.proto" in command or "--proto\" \"rust/a.proto" in command
    assert str(repo / "report.json") in command  # --supply-chain = 방금 쓴 보고서
    assert document["release_bundle"]["status"] == vr.PASS
    assert document["release_bundle"]["path"] == str(
        repo / "report.release" / "release-bundle.json"
    )

    # 등록부 템플릿 → 판정 순서. 판정은 매니페스트가 선언한 release id 로만 부른다.
    verdict = document["platform_100"]["command"]
    assert "--release rb-abcdef012345" in verdict or "rb-abcdef012345" in verdict
    # 보고서는 인자가 아니라 증거다: 내용 주소로 저장소에 들어가고 명령줄에는 없다.
    assert "--verify-report" not in verdict
    assert str(repo / "report.json") not in verdict
    store = vr.sc.Objects(repo / vr.sc.DIRECTORY)
    assert store.get(vr.sc.digest((repo / "report.json").read_bytes()))
    assert (repo / "report.release" / "registry.json").read_text(encoding="utf-8") == REGISTRY
    assert document["platform_100"]["acceptance"] == vr.FAIL
    assert document["platform_100"]["report"].endswith("platform_acceptance.v1.json")


def test_prior_acceptance_is_the_only_thing_verify_report_is_given(tmp_path):
    """`--verify-report` 는 이전 `platform_acceptance.v1` 재판정 전용이다.
    §5 보고서를 그 자리에 넘기면 바이너리가 `PlatformAcceptanceWire` 로 해독하다
    실패해 판정이 아예 공표되지 않는다(GPT-AUTO-CHECK-0063 P0-1)."""
    repo = make_repo(tmp_path)
    prior = repo / "prior-acceptance.json"
    prior.write_text(
        json.dumps({"release_bundle_id": "rb-abcdef012345", "status": "FAIL", "checks": []}),
        encoding="utf-8",
    )
    runner = produced(FakeRunner(), repo)
    runner.results["fake-verify-100 --release"] = (1, "PLATFORM-100 FAIL", "")
    run_main(
        repo, ["--only", "1", "--prior-acceptance", str(prior)], runner, tools=BUNDLE_TOOLS
    )
    verdict = release_doc(repo)["platform_100"]
    assert "--verify-report" in verdict["command"]
    assert str(prior) in verdict["command"]
    assert verdict["acceptance"] == vr.FAIL

    # 형이 다른 문서는 바이너리를 부르기 전에 NOT_RUN 으로 막는다.
    wrong = repo / "verify-repo-shaped.json"
    wrong.write_text(json.dumps({"schema": "verify_repo.v1", "steps": []}), encoding="utf-8")
    runner = produced(FakeRunner(), repo)
    run_main(
        repo, ["--only", "1", "--prior-acceptance", str(wrong)], runner, tools=BUNDLE_TOOLS
    )
    verdict = release_doc(repo)["platform_100"]
    assert verdict["status"] == vr.NOT_RUN
    assert "platform_acceptance.v1 문서가 아니다" in verdict["reason"]
    assert not [call for call in runner.calls if "--output-dir" in call]


def test_planned_verdict_arguments_are_arguments_the_real_binary_accepts(tmp_path):
    """FakeRunner 는 명령을 해석하지 않으므로 인자 형이 맞는지 알 수 없다. 저장소에
    `verify_platform_100` 이 빌드돼 있으면 그 사용법을 실제로 읽어 계획된 인자를 대조하고,
    미빌드면 그 사실이 `NOT_RUN` 사유로 남는지 단언한다 — 미빌드는 skip 이 아니다."""
    repo = make_repo(tmp_path)
    run_main(repo, ["--dry-run"], FakeRunner(), tools=BUNDLE_TOOLS)
    planned = release_doc(repo)["platform_100"]["command"]
    flags = set(re.findall(r"(?<![\w-])--[a-z0-9-]+", planned))
    assert flags == {"--release", "--bundle", "--registry", "--evidence-root", "--output-dir"}

    tool = vr.ToolPaths.detect(vr.ROOT).verify_platform_100
    if tool is None:
        runner = FakeRunner()
        run_main(repo, ["--only", "1"], runner, tools=ALL_TOOLS)
        verdict = release_doc(repo)["platform_100"]
        assert verdict["status"] == vr.NOT_RUN
        assert "verify_platform_100 미빌드" in verdict["reason"]
        assert verdict["acceptance"] is None
        return
    usage = subprocess.run([tool, "--help"], capture_output=True, text=True, timeout=120)
    assert usage.returncode == 0, usage.stderr
    for flag in flags:
        assert flag in usage.stdout, f"{flag} is not an argument of {tool}"


def test_repeated_runs_replace_the_manifest_but_never_a_published_verdict(tmp_path):
    """매니페스트는 `latest` 수명의 파생물이고, 판정 디렉터리는 실행마다 새로 생긴다."""
    repo = make_repo(tmp_path)
    runner = produced(FakeRunner(), repo)
    runner.results["fake-verify-100 --release"] = (1, "PLATFORM-100 FAIL", "")
    directories = set()
    for _ in range(2):
        run_main(repo, ["--only", "1"], runner, tools=BUNDLE_TOOLS)
        directories.add(release_doc(repo)["platform_100"]["report"])
    assert len(directories) == 2
    assert (repo / "report.release" / "release-bundle.json").read_text(encoding="utf-8") == MANIFEST
