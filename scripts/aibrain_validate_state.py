#!/usr/bin/env python3
"""루트 thin wrapper → scripts/aibrain/validate_state.py (engine 부트경로 양립).

불변 engine 문서(aibrain/engine/LOOP.md:25 · STATE_SCHEMA.md:103)가 부트 pre-flight 경로로
`scripts/aibrain_validate_state.py`(언더스코어/루트)를 참조하나, 실로직은 재배선 시
`scripts/aibrain/validate_state.py`(subdir)에 있다. engine/* 자율수정 금지(T1)라 doc 경로를
고칠 수 없으므로, 루트에 이 re-export wrapper를 둬 양립시킨다. 실로직 중복 0(위임만).

⚠️ 이 wrapper는 MANIFEST 핀 대상이 아니다 — scripts/aibrain/manifest.py:_engine_files()는
   scripts/aibrain/{validate_state,manifest}.py(subdir)만 핀하므로 루트 wrapper 추가가
   `manifest --verify` 부트게이트를 건드리지 않는다.
"""
from __future__ import annotations

import runpy
from pathlib import Path

_TARGET = Path(__file__).resolve().parent / "aibrain" / "validate_state.py"

if __name__ == "__main__":
    # run_name="__main__" → target 의 `if __name__=="__main__": sys.exit(main())` 실행.
    # argparse 는 현재 sys.argv[1:] 를 읽으므로 wrapper 가 받은 인자가 그대로 전달된다.
    runpy.run_path(str(_TARGET), run_name="__main__")
