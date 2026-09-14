"""US data-root SSOT — ``data/us/`` 4계층 상수 (KR ``stockbot/shared/paths.py``의 미장 자매, U1).

KR paths 모듈은 시장 구분 없이 ``data/{state,ledger,learning,observe}`` 단일 루트를 소유하고,
각 리졸버가 ``state_dir=``/``observe_dir=`` 등 **dir-override 파라미터**를 이미 지원한다.
US 프로세스는 그 리졸버를 재사용하되 아래 상수를 override로 넘겨 ``data/us/`` 아래에 격리
저장한다(KR paths 무접촉 — 이원화가 아니라 루트 파라미터화, us_flow/shared/research.md I절 판정).

env 오버라이드 관례도 KR 동형: 이 모듈은 env를 직접 읽지 않는다. US 러너가
``settings.get(<layer key>, <아래 상수>)`` 로 **계층 루트만** 적용하고, 개별 아티팩트 env 키
신설은 금지(stockbot/shared/paths.py docstring 규율 승계).
"""
from __future__ import annotations

US_DATA_ROOT = "data/us"
US_DATA_STATE_DIR = "data/us/state"        # crash-only 상태(포지션·큐·kill 등 — U4+)
US_DATA_LEDGER_DIR = "data/us/ledger"      # 원장·주문 저널(U5)
US_DATA_LEARNING_DIR = "data/us/learning"  # 측정·cohort·verdict(U4+)
US_DATA_OBSERVE_DIR = "data/us/observe"    # 스캔 산출·후보·export(U3+)
