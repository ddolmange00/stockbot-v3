#!/usr/bin/env python3
"""aibrain manifest — 엔진 파일 무결성 MANIFEST.

SYNC.md가 MANIFEST.sha256 검증을 요구한다. engine/ 각 파일 + 검증기 자신의 sha256을
생성/검증. sync·restore 시 변조·표류 탐지.

사용:
  python3 scripts/aibrain/manifest.py --generate   # MANIFEST 생성(릴리스/설치 시)
  python3 scripts/aibrain/manifest.py --verify      # 현 engine 이 MANIFEST 와 일치하나 (exit≠0 시 불일치)
"""
from __future__ import annotations

import argparse
import hashlib
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]   # scripts/aibrain/<this> → STOCKBOT_V3
ENGINE = ROOT / "aibrain" / "engine"
MANIFEST = ENGINE / "MANIFEST.sha256"


def _hash(p: Path) -> str:
    # Git may materialize tracked text as CRLF on Windows and LF on macOS/Linux.
    # The manifest protects semantic file content, not checkout-specific newline
    # bytes; hashing raw bytes made every protected file look tampered on Windows.
    payload = p.read_bytes().replace(b"\r\n", b"\n").replace(b"\r", b"\n")
    return hashlib.sha256(payload).hexdigest()


def _engine_files() -> list[Path]:
    files = [f for f in ENGINE.glob("*.md") if f.name != "MANIFEST.sha256"]
    # 검증 도구 자체도 무결성 보호(검증기 약화 시 탐지). V3 경로: scripts/aibrain/.
    for t in ("validate_state.py", "manifest.py"):
        tp = ROOT / "scripts" / "aibrain" / t
        if tp.exists():
            files.append(tp)
    return sorted(files, key=lambda p: p.name)


def generate() -> None:
    lines = [f"{_hash(f)}  {f.name}" for f in _engine_files()]
    MANIFEST.write_text("\n".join(lines) + "\n", encoding="utf-8")
    print(f"OK MANIFEST 생성: {len(lines)} engine 파일 -> {MANIFEST}")


def verify() -> int:
    if not MANIFEST.exists():
        print("ERROR MANIFEST.sha256 없음 — --generate 먼저")
        return 1
    expected = {}
    for line in MANIFEST.read_text(encoding="utf-8").splitlines():
        if "  " in line:
            h, name = line.split("  ", 1)
            expected[name.strip()] = h.strip()
    errs = []
    current = {f.name: _hash(f) for f in _engine_files()}
    for name, h in expected.items():
        if name not in current:
            errs.append(f"누락: {name} (MANIFEST 에 있으나 engine 에 없음)")
        elif current[name] != h:
            errs.append(f"변조/표류: {name} (해시 불일치)")
    for name in current:
        if name not in expected:
            errs.append(f"미등록: {name} (engine 에 있으나 MANIFEST 에 없음)")
    if errs:
        print(f"ERROR 엔진 무결성 위반 {len(errs)}건 (sync 표류 가능):")
        for e in errs:
            print(f"  - {e}")
        return 1
    print(f"OK 엔진 무결성 ({len(current)} 파일 MANIFEST 일치)")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--generate", action="store_true")
    ap.add_argument("--verify", action="store_true")
    args = ap.parse_args()
    if args.generate:
        generate()
        return 0
    return verify()


if __name__ == "__main__":
    sys.exit(main())
