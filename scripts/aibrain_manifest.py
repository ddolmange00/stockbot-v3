#!/usr/bin/env python3
"""루트 thin wrapper → scripts/aibrain/manifest.py (engine 부트경로 양립).

불변 engine 문서(aibrain/engine/LOOP.md:26)가 부트 pre-flight 경로로
`scripts/aibrain_manifest.py`(언더스코어/루트)를 참조하나, 실로직은 재배선 시
`scripts/aibrain/manifest.py`(subdir)에 있다. engine/* 자율수정 금지(T1)라 doc 경로를
고칠 수 없으므로, 루트에 이 re-export wrapper를 둬 양립시킨다. 실로직 중복 0(위임만).

⚠️ 이 wrapper는 MANIFEST 핀 대상이 아니다(루트 경로, subdir 한정 핀).
"""
from __future__ import annotations

import runpy
from pathlib import Path

_TARGET = Path(__file__).resolve().parent / "aibrain" / "manifest.py"

if __name__ == "__main__":
    runpy.run_path(str(_TARGET), run_name="__main__")
