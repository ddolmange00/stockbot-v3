"""D5 경로 SSOT 첫 조각 — data/ 4계층 crash-only 루트 + 워치리스트 경로.

신 영속 경로(파일/디렉토리)를 추가할 때는 **여기서만** 정의한다. research §1-4가 확인한 통점 =
"shared/watchlist_thesis" 같은 리터럴이 6개 진입점에 산재해 재발했다는 것. 이 모듈이 그 SSOT다.

env 오버라이드 관례: 이 모듈은 **기본 상대경로 상수 + 조립 함수**만 제공하고, env 오버라이드는
호출자(러너)가 ``settings.get(KEY, DEFAULT_CONST)`` 로 적용한다(measurement dir·SHARED_CANDIDATES_DIR
과 동형). observe/strategy 모듈이 ``os.environ`` 을 직접 읽지 않게 하기 위함(파일-기반 env_loader 규율).
"""
from __future__ import annotations

from pathlib import Path

__all__ = [
    "DATA_LEARNING_DIR",
    "DATA_LEDGER_DIR",
    "DATA_OBSERVE_DIR",
    "DATA_ROOT",
    "DATA_STATE_DIR",
    "SCENARIO_QUEUE_FILENAME",
    "WATCHLIST_STATE_FILENAME",
    "scenario_queue_path",
    "watchlist_path",
]

# data/ 4계층 crash-only 루트 (MASTER §4 D5). 상대경로 기본값 — 절대화는 호출자 cwd/설정 소관.
DATA_ROOT = "data"
DATA_STATE_DIR = "data/state"        # 시나리오 큐·워치리스트·북 (재기동 복구용 내부 영속)
DATA_LEDGER_DIR = "data/ledger"      # 체결·포지션·realized 원장
DATA_LEARNING_DIR = "data/learning"  # thesis·측정·forward 학습 저널
DATA_OBSERVE_DIR = "data/observe"    # 스캔 산출·reject·factor 관측

WATCHLIST_STATE_FILENAME = "watchlist.json"
# 진입 전 시나리오 큐(crash-only 내부 영속). candidate 파일경계(shared/candidates/*.json)를 대체하는
# in-process 큐의 백킹 스토어 — S4 시나리오 큐(trade/entry/scenario_queue.py)가 SSOT. 프로세스 경계가
# 아니라 러너 재기동 복구용 내부 상태이므로 data/state/ 아래.
SCENARIO_QUEUE_FILENAME = "scenario_queue.json"


def scenario_queue_path(state_dir: str | Path | None = None) -> Path:
    """시나리오 큐 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCENARIO_QUEUE_FILENAME


def watchlist_path(state_dir: str | Path | None = None) -> Path:
    """워치리스트 큐레이션 영속 파일 경로.

    ``state_dir`` 미지정 시 :data:`DATA_STATE_DIR` 기본. 러너는 env 오버라이드된 state dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉).
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_STATE_FILENAME
