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
    "SCAN_REQUESTS_DIRNAME",
    "SCENARIO_QUEUE_FILENAME",
    "SURFACE_SNAPSHOT_FILENAME",
    "WATCHLIST_REQUESTS_DIRNAME",
    "WATCHLIST_STATE_FILENAME",
    "scan_requests_dir",
    "scenario_queue_path",
    "surface_snapshot_path",
    "watchlist_path",
    "watchlist_requests_dir",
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

# S6-A(D4) 운영표면 export 스냅샷. 러너가 durable 소스(워치리스트·시나리오 큐·포지션/성과·후보)에서
# 주기적으로 1개 JSON 을 export 하고, 운영표면(대시보드/discord/telegram)이 이 파일만 직독한다 — 코어
# 미기동(봇 off)에도 렌더. observe 산출 계층(data/observe/)에 두어 스캔 관측물과 동거(crypto
# crypto_dashboard_state 패턴 = 코어가 주기 스냅샷 1개 export → 웹앱은 그 파일만 read).
SURFACE_SNAPSHOT_FILENAME = "surface_snapshot.json"

# S6-B2 표면→코어 요청 마커 디렉토리(파일 경계). keyless 운영표면(discord)은 KIS 키가 없어 스캔/워치
# 큐레이션을 직접 실행할 수 없다 → 요청을 이 디렉토리에 JSON 마커로 write 하고, 트레이드 러너가
# fail-soft 로 drain 해 집행한다("러너/스캔 실행은 trade 소관"). data/state/ 아래(러너 소유 내부 상태).
WATCHLIST_REQUESTS_DIRNAME = "watchlist_requests"
SCAN_REQUESTS_DIRNAME = "scan_requests"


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


def watchlist_requests_dir(state_dir: str | Path | None = None) -> Path:
    """수동 워치리스트 등록/제거 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / WATCHLIST_REQUESTS_DIRNAME


def scan_requests_dir(state_dir: str | Path | None = None) -> Path:
    """on-demand 라이브 스캔 요청 마커 디렉토리(표면 write → 러너 consume). state_dir 미지정 시 기본."""
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    return root / SCAN_REQUESTS_DIRNAME


def surface_snapshot_path(observe_dir: str | Path | None = None) -> Path:
    """운영표면 export 스냅샷 파일 경로(S6-A/D4).

    ``observe_dir`` 미지정 시 :data:`DATA_OBSERVE_DIR` 기본. 러너는 env 오버라이드된 observe dir을
    넘기고, 테스트는 tmp_path 를 넘겨 격리한다(전역 파일 미접촉·:func:`watchlist_path` 동형).
    """
    root = Path(observe_dir) if observe_dir is not None else Path(DATA_OBSERVE_DIR)
    return root / SURFACE_SNAPSHOT_FILENAME
