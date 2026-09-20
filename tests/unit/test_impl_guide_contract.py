from __future__ import annotations

from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
IMPL = ROOT / "plan" / "impl"

REQUIRED = {
    "README.md": ("IMPLEMENTATION GUIDE", "절대 공통 invariant"),
    "IMP-CODE-RULES.md": ("공통 코드 규칙", "금지 패턴"),
    "IMP-10-CONTRACT.md": ("CONTRACT FREEZE", "Acceptance"),
    "IMP-20-KERNEL.md": ("PURE KERNEL", "Acceptance"),
    "IMP-30-STRATEGY.md": ("STRATEGY PLUG-IN", "Acceptance"),
    "IMP-40-LIFECYCLE.md": ("LIFECYCLE", "Acceptance"),
    "IMP-50-DATA.md": ("DATA PLANE", "Acceptance"),
    "IMP-60-HUMAN-OPS.md": ("HUMAN / OPS", "Acceptance"),
    "IMP-70-VALIDATION.md": ("VALIDATION ENGINE", "Acceptance"),
    "IMP-80-SHADOW.md": ("SHADOW REALISM", "Acceptance"),
    "IMP-90-FAULT-SOAK.md": ("FAULT / RECOVERY", "Acceptance"),
    "IMP-95-100-RELEASE.md": ("PLATFORM-100", "verify_platform_100"),
}

FORBIDDEN_PLACEHOLDERS = (
    "TODO_IMPLEMENT_ME",
    "TBD_IMPLEMENTATION",
    "FILL_THIS_LATER",
)


def test_implementation_guide_files_exist_and_have_required_sections() -> None:
    missing: list[str] = []
    malformed: list[str] = []
    for name, markers in REQUIRED.items():
        path = IMPL / name
        if not path.is_file():
            missing.append(name)
            continue
        text = path.read_text(encoding="utf-8")
        for marker in markers:
            if marker not in text:
                malformed.append(f"{name}: missing {marker!r}")
    assert not missing, f"missing implementation guide files: {missing}"
    assert not malformed, "implementation guide contract drift:\n" + "\n".join(malformed)


def test_implementation_guides_do_not_reintroduce_placeholder_tokens() -> None:
    bad: list[str] = []
    for path in sorted(IMPL.glob("*.md")):
        text = path.read_text(encoding="utf-8")
        for token in FORBIDDEN_PLACEHOLDERS:
            if token in text:
                bad.append(f"{path.name}: {token}")
    assert not bad, "placeholder tokens found:\n" + "\n".join(bad)


def test_root_plan_and_s8_reference_implementation_guides() -> None:
    plan = (ROOT / "PLAN.md").read_text(encoding="utf-8")
    s8 = (ROOT / "plan" / "S8.md").read_text(encoding="utf-8")
    development = (ROOT / "DEVELOPMENT.md").read_text(encoding="utf-8")

    assert "plan/impl/README.md" in plan
    assert "IMP-10-CONTRACT" in s8
    assert "IMP-95-100-RELEASE" in s8
    assert "SPEC_CONFLICT" in development
