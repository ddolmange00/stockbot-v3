"""Global pytest fixtures for STOCKBOT V3.

Isolation rules:
- All file I/O must use tmp_path — never touch shared/candidates/ or shared/state/
- No real env files are loaded; test env is built in-memory or written to tmp_path
- No real KIS API calls in any test
- No real Discord or Telegram connections
"""
from __future__ import annotations

import hashlib
import json
import os
import socket
import sys
import time
from pathlib import Path
from typing import Any
from urllib.parse import urlsplit

import pytest


@pytest.fixture(autouse=True)
def _guard_real_state_token_cache():
    """Fail loudly if a test writes the REAL on-disk KIS token cache (P2-3 isolation).

    The token cache (``data/state/kis_token.<env>.json``) defaults to the real
    data dir in production; a test that issues a token without pointing
    ``DATA_STATE_DIR`` at ``tmp_path`` would silently corrupt it AND mask
    auth-failure tests via a stale cache hit (the exact bug P2-3 wiring first hit).
    This converts that silent pollution into a loud failure naming the offending
    test. Only NEW files are removed/flagged, so a pre-existing real cache (from an
    actual run) is left untouched rather than clobbered by the test session.
    """
    state_dir = Path("data/state")
    pattern = "kis_token.*.json"
    before = set(state_dir.glob(pattern)) if state_dir.exists() else set()
    yield
    after = set(state_dir.glob(pattern)) if state_dir.exists() else set()
    new = sorted(str(p) for p in (after - before))
    for p in new:
        Path(p).unlink(missing_ok=True)
    assert not new, (
        f"test created the REAL KIS token cache {new} — point DATA_STATE_DIR at "
        "tmp_path so the on-disk token cache is isolated (P2-3)"
    )


#: 실 스냅샷 (크기, mtime_ns, 파일 ID) → 그 세대의 sha256. 세대가 안 바뀌면 해시를 다시 계산하지 않는다.
#: 파일 ID(``st_ino`` — Windows 는 NTFS file index)를 신원에 넣는 이유(W10-A 실측 2026-09-05): 같은 크기의
#: 파일을 한 시계 tick 안에 두 번 쓰면 (크기, mtime_ns) 가 충돌해 **옛 digest 를 돌려줬다**(probe 200회 중
#: 116). producer 는 atomic replace 라 세대마다 새 파일 ID 를 받으므로 ID 가 세대를 가른다.
#: 전수 pytest 는 17,000+ 테스트라, 테스트마다 파일을 통째로 읽던 구 구현은 176MB 를 **2회** 읽고
#: 비교 순간 두 바이트열(332MB)을 동시에 상주시켰다(S13 실측). 세대는 실행 중 producer 가 쓸 때만
#: 바뀌므로 해시는 사실상 몇 번만 계산된다.
_REAL_SNAPSHOT_DIGESTS: dict[tuple[int, int, int], str] = {}


def _real_snapshot_fingerprint(path: Path) -> tuple[tuple[int, int, int] | None, str | None]:
    """실 스냅샷의 ``((크기, mtime_ns, 파일 ID), sha256)``. 부재 = ``(None, None)``.

    신원과 내용이 **서로 맞는 쌍**만 돌려준다: 해시 도중 producer 가 파일을 갈아치웠으면(신원이
    달라졌으면) 다시 읽는다. 원자적 replace 중인 Windows 는 잠깐 읽기를 거부할 수 있는데, 그것은
    테스트의 잘못이 아니므로 짧게 재시도한다(구 구현과 같은 예산).
    """
    identity: tuple[int, int, int] | None = None
    digest: str | None = None
    for _ in range(3):
        identity = _real_snapshot_identity(path)
        if identity is None:
            return (None, None)
        cached = _REAL_SNAPSHOT_DIGESTS.get(identity)
        digest = cached if cached is not None else _real_snapshot_digest(path)
        if digest is None:
            return (None, None)
        if _real_snapshot_identity(path) == identity:
            _REAL_SNAPSHOT_DIGESTS[identity] = digest
            return (identity, digest)
    return (identity, digest)  # 경합이 계속됨 = 파일이 실제로 바뀌는 중(비교가 그 사실을 본다)


def _real_snapshot_identity(path: Path) -> tuple[int, int, int] | None:
    for attempt in range(10):
        try:
            stat = path.stat()
        except FileNotFoundError:
            return None
        except PermissionError:
            if attempt == 9:
                raise
            time.sleep(0.01)
            continue
        return (stat.st_size, stat.st_mtime_ns, stat.st_ino)
    return None  # pragma: no cover - loop always returns or raises


def _real_snapshot_digest(path: Path) -> str | None:
    for attempt in range(10):
        digest = hashlib.sha256()
        try:
            with path.open("rb") as handle:
                for chunk in iter(lambda: handle.read(1 << 20), b""):
                    digest.update(chunk)
        except FileNotFoundError:
            return None
        except PermissionError:
            if attempt == 9:
                raise
            time.sleep(0.01)
            continue
        return digest.hexdigest()
    return None  # pragma: no cover - loop always returns or raises


@pytest.fixture(autouse=True)
def _guard_real_surface_snapshot():
    """Fail loudly if a test rewrites the REAL surface snapshot (SC-5 실사고 2026-08-04).

    ``test_runner._env_file`` 이 ``DATA_OBSERVE_DIR`` 를 tmp 로 빼지 않아, 전수 pytest 가
    ``runner.main(--dry-dispatch)`` 경유로 리포의 실제 ``data/observe/surface_snapshot.json``
    을 pytest-tmp state 루트 기준으로 덮어썼다(데스크 관심종목 19건이 0건으로 표시 —
    SC-0 producer_roots 각인이 범인을 특정). 이 tripwire 는 그 클래스 전체를 잠근다:
    어떤 테스트든 실 스냅샷의 **내용**을 바꾸면 그 테스트 이름으로 즉시 실패한다.
    (mtime 이 아니라 내용 비교 — 동일 내용 재기록은 무해하므로 통과. 판정은 sha256 으로 하고
    같은 세대는 캐시가 재계산을 막는다 — 비교 의미는 구 바이트 비교와 동일하다.)
    """
    snap = Path("data/observe/surface_snapshot.json")

    _, before_digest = _real_snapshot_fingerprint(snap)
    yield
    after_identity, after_digest = _real_snapshot_fingerprint(snap)
    if before_digest == after_digest:
        return

    # A real Desk/analysis worker may legitimately replace the snapshot while a long pytest run is
    # in progress.  The snapshot self-identifies its writer.  Only this pytest process writing the
    # canonical destination is a test-isolation violation; an external producer update is not.
    writer_pid = None
    if after_identity is not None:
        try:
            after_doc = json.loads(snap.read_bytes())
        except (OSError, TypeError, ValueError):
            after_doc = None
        if isinstance(after_doc, dict) and isinstance(after_doc.get("producer_roots"), dict):
            writer_pid = after_doc["producer_roots"].get("pid")
    assert isinstance(writer_pid, int) and writer_pid != os.getpid(), (
        "test rewrote the REAL data/observe/surface_snapshot.json — point "
        "DATA_OBSERVE_DIR (and DATA_STATE_DIR/DATA_LEARNING_DIR) at tmp_path; "
        "runner/surface-export 를 부르는 테스트는 4개 data 루트를 전부 격리해야 한다"
    )


#: 저장소 루트에 **정상적으로** 생기는 디렉터리(도구 캐시·러너 PID 자리). 이것들은 테스트 오염이
#: 아니라 실행 부산물이라 아래 tripwire 에서 제외한다.
_ROOT_DIR_ALLOWLIST = frozenset({
    ".pytest_cache", ".ruff_cache", ".mypy_cache", "__pycache__", ".run", "htmlcov",
})


def _repo_root_dirs() -> set[str]:
    root = Path(__file__).resolve().parents[1]
    try:
        return {
            entry.name for entry in root.iterdir()
            if entry.is_dir() and entry.name not in _ROOT_DIR_ALLOWLIST
        }
    except OSError:
        return set()


@pytest.fixture(autouse=True, scope="session")
def _guard_repo_root_pollution():
    """전수 pytest 뒤 저장소 루트에 **새 디렉터리**가 생겨 있으면 세션을 실패시킨다.

    실사고(2026-09-06): 전수 실행 뒤 루트에 ``shared/state/kill_switch.json``(구 경로 레이아웃)이
    생겨 lead 가 두 번 지웠다. 어떤 테스트가 CWD 상대 기본 경로로 상태 파일을 쓰면 그 순간에는
    아무도 실패하지 않고, 며칠 뒤 "왜 이 디렉터리가 있지"만 남는다 — 삭제된 구 경로(``shared/``·
    ``engine/``)가 되살아난 것처럼 보여 다음 사람이 그것을 현행 경로로 오해할 수도 있다.

    파일이 아니라 **디렉터리**만 본다: 실 러너·워커가 같은 저장소에서 도는 개인 데스크라 루트
    파일(로그·probe 산출)은 테스트와 무관하게도 생긴다. 새 루트 디렉터리는 그런 부산물이 아니다.
    범인을 특정하려면 감사 훅으로 생성 시점 스택을 잡는다(``sys.addaudithook`` on ``os.mkdir``).
    """
    before = _repo_root_dirs()
    yield
    new = sorted(_repo_root_dirs() - before)
    assert not new, (
        f"test session created repo-root directories {new} — 상태 경로를 tmp_path 로 주입하라"
        "(CWD 상대 기본값이 저장소 루트에 구 경로 레이아웃을 되살린다)"
    )


@pytest.fixture(autouse=True, scope="session")
def _guard_real_data_file_locks():
    """Fail loudly if a test takes a file lock inside the REAL ``data/`` tree (실사고 2026-08-17).

    ``tests/unit/test_scan_runner.py`` 의 5건이 ``Settings({}, "test")`` 로 ``execute_live_scan`` 을
    불러, 직렬화 락이 ``trade.shared.paths.resolve_state_dir`` 의 **상대** 기본값(``data/state``)을
    타고 실 저장소 ``data/state/.scan_execution.lock`` 으로 떨어졌다. 데스크 워커가 스폰한 진짜
    스캔이 그 락을 쥔 동안 전수 pytest 가 ``RuntimeError: another KR scan is already running`` 으로
    실패했다(코드 결함이 아니라 테스트가 실 저장소 상태에 결합된 것).

    위의 스냅샷 tripwire 는 **사후 바이트 비교**라 이 클래스를 구조적으로 못 잡는다 — 락 획득은
    파일 내용도 mtime 도 바꾸지 않는다. 그래서 획득 시점에 가로채, 락 대상이 실 ``data/`` 아래면
    그 테스트 이름으로 즉시 실패시킨다(스캔 락뿐 아니라 surface_snapshot·토큰캐시·원장 락 등
    같은 계열 전부 — 어느 계층이든 실 원장 락은 테스트 격리 위반이다).

    구현 주: 소비자 12개 모듈이 ``from ... import try_lock_exclusive`` 로 **심볼을 바인딩**하므로
    정의 모듈만 패치하면 이미 import 된 모듈은 원본을 계속 부른다. 세션 시작 시 한 번 정의 모듈 +
    바인딩된 모듈 전부를 교체하고(수집이 끝난 뒤라 그 시점 sys.modules 가 전부 잡힌다), 이후
    새로 import 되는 모듈은 패치된 정의 모듈에서 심볼을 가져간다.
    """
    from stockbot.shared.utils import file_lock as _file_lock

    real_data_root = Path("data").resolve()
    original = _file_lock.try_lock_exclusive

    def _guarded(handle, *, nonblocking: bool = True) -> bool:
        name = getattr(handle, "name", None)
        if isinstance(name, str) and name:
            try:
                target = Path(name).resolve()
            except (OSError, ValueError):
                target = None
            if target is not None and real_data_root in target.parents:
                # pytest.fail 은 BaseException 파생이라 프로덕션의 fail-soft ``except Exception``
                # 이 삼키지 못한다(AssertionError 였다면 조용히 흡수돼 tripwire 가 무력해진다).
                pytest.fail(
                    f"test locked the REAL {target} — point DATA_STATE_DIR/DATA_OBSERVE_DIR/"
                    "DATA_LEARNING_DIR at tmp_path 로 격리하라(실 러너·워커와 락 경합해 "
                    "테스트가 실 저장소 상태에 좌우된다)",
                    pytrace=False,
                )
        return original(handle, nonblocking=nonblocking)

    bound = [
        module
        for module in list(sys.modules.values())
        if getattr(module, "try_lock_exclusive", None) is original
    ]
    for module in bound:
        module.try_lock_exclusive = _guarded
    _file_lock.try_lock_exclusive = _guarded
    yield
    for module in bound:
        module.try_lock_exclusive = original
    _file_lock.try_lock_exclusive = original


@pytest.fixture(autouse=True, scope="session")
def _guard_real_us_ledger_and_state_writes():
    """Fail loudly if a test writes the REAL ``data/us/{ledger,state,observe,learning}`` tree
    (실사고 2026-08-23).

    KR SC-0(위 surface 스냅샷 tripwire) 의 US 쌍둥이다. ``tests/unit/test_us_order_runner.py`` 가
    ``US_DATA_LEDGER_DIR`` 없는 Settings 로 ``us_order_tick`` 을 불러, ``_journal_emit`` 이
    ``us_trade.paths.US_DATA_LEDGER_DIR`` 의 **상대 기본값**(``data/us/ledger``)으로 폴백했다 —
    전수 pytest 를 돌릴 때마다 실 저장소 ``data/us/ledger/live/trade_events-2026-07-13.jsonl`` 에
    합성 체결(AAPL·99.5/99.0·qty 10)이 누적됐다(적발 시점 188행/91KB). 성과 reader 가 그 파티션을
    읽으면 거짓 성과가 만들어진다.

    **왜 바이트 diff 가 아니라 write 가로채기인가**: 실 ``data/us/state`` 는 데스크 워커·US 스캔이
    가동 중에 정상적으로 쓰는 자리다(us_cik_map.json·watchlist.json·scan_markers). KR 스냅샷
    tripwire 는 문서에 박힌 writer pid 로 외부 writer 를 구분하지만 US 원장/상태 파일엔 그 정보가
    없어, 사후 바이트 비교는 **외부 생산자의 정상 write 를 무고한 테스트 실패로** 바꾼다. 그래서
    durable write 의 단일 통로(``atomic_json.write_json`` / ``append_jsonl`` — us_trade 의 원장·
    현금원장·러너 state·kill·shadow book·approval 이 전부 이 둘을 탄다)를 가로채, 대상이 실
    ``data/us/{ledger,state,observe,learning}`` 이면 **쓰기 전에** 그 테스트 이름으로 실패시킨다
    (관측이 아니라 예방).

    루트 확장(safety-auditor S3-6, 2026-08-23): US 4계층 중 원장·상태만 지키면 스캔 산출/후보
    (``data/us/observe``)와 측정·cohort(``data/us/learning``)는 무방비다 — 둘 다 같은 상대 기본값
    폴백(us_trade/paths.py)을 갖고, 후보 파일·성과 집계는 shadow 러너와 데스크 표면이 그대로 읽는
    자리라 오염되면 거짓 후보·거짓 성과가 된다. 신규 테스트는 전부 tmp 주입이라 확장해도 통과해야
    정상이고, 여기서 걸리는 테스트가 있으면 그 테스트가 오염원이다(tmp 주입으로 고친다).

    구현 주: 소비자 모듈들이 ``from ... import write_json`` 으로 심볼을 바인딩하므로 정의 모듈만
    패치하면 이미 import 된 모듈은 원본을 계속 부른다 — 위 ``_guard_real_data_file_locks`` 와 동일하게
    세션 시작 시 바인딩된 모듈 전부를 교체한다. 자체 검증 = ``tests/unit/test_us_order_runner.py::
    test_real_us_ledger_write_is_tripwired``.
    """
    from stockbot.shared.utils import atomic_json as _atomic_json

    guarded_roots = tuple(
        Path(p).resolve()
        for p in (
            "data/us/ledger", "data/us/state", "data/us/observe", "data/us/learning",
        )
    )

    def _refuse_if_real(path) -> None:
        try:
            target = Path(path).resolve()
        except (OSError, ValueError):
            return
        if not any(root == target or root in target.parents for root in guarded_roots):
            return
        # pytest.fail 은 BaseException 파생이라 프로덕션의 fail-soft ``except Exception`` 이
        # 삼키지 못한다(AssertionError 였다면 조용히 흡수돼 tripwire 가 무력해진다).
        pytest.fail(
            f"test wrote the REAL {target} — US_DATA_{{LEDGER,STATE,OBSERVE,LEARNING}}_DIR 를 "
            "tmp_path 로 주입하라(us_order/us_shadow/us_scan 은 키 부재 시 실 저장소 기본값으로 "
            "폴백한다). 실 원장·후보·측정 오염은 성과 reader 와 후보 소비자를 거짓 사실로 오염시킨다",
            pytrace=False,
        )

    original_write_json = _atomic_json.write_json
    original_append_jsonl = _atomic_json.append_jsonl

    def _guarded_write_json(path, data, *, indent: int = 2) -> None:
        _refuse_if_real(path)
        original_write_json(path, data, indent=indent)

    def _guarded_append_jsonl(path, record) -> None:
        _refuse_if_real(path)
        original_append_jsonl(path, record)

    patched: list[tuple[Any, str, Any, Any]] = []
    for name, original, guarded in (
        ("write_json", original_write_json, _guarded_write_json),
        ("append_jsonl", original_append_jsonl, _guarded_append_jsonl),
    ):
        for module in list(sys.modules.values()):
            if getattr(module, name, None) is original:
                setattr(module, name, guarded)
                patched.append((module, name, original, guarded))
    yield
    for module, name, original, _guarded in patched:
        setattr(module, name, original)


@pytest.fixture(autouse=True, scope="session")
def _guard_real_data_tree_mutations():
    """실 ``data/`` 트리 전체(KR·US 4계층·knowledge·inbox)에 대한 **모든 변경**을 audit hook 으로 거부한다.

    위 write_json 가드는 durable JSON 경로만 본다 — sqlite(knowledge index)·``write_text``(NASDAQ
    유니버스 캐시)·``mkdir``(spawn 로그 부모)는 그 사이로 빠졌다. 실측(2026-09-23, 맥 러너의 빈 클론):
    전수 pytest 뒤 ``data/state/kis_*_master.json``·``data/knowledge``·``data/observe`` 가 생겨 있었고,
    Windows 데스크에선 실 ``data/`` 가 이미 있어 어떤 가드에도 안 걸린 채 조용히 덮어썼다(주문 런타임이
    설정된 state 디렉터리를 업종 마스터 캐시에 넘기지 않던 것이 주범).

    ``sys.addaudithook`` 은 open(쓰기 모드)·os.mkdir·os.rename·os.remove·os.rmdir·shutil.rmtree·
    sqlite3.connect 를 프로세스 전역으로 본다(해제 API 가 없고 해제할 이유도 없다). 상대 경로는
    **호출 시점 cwd** 기준이다 — ``monkeypatch.chdir(tmp_path)`` 뒤의 ``data/…`` 는 실 트리가
    아니다. 거부는 ``pytest.fail``(BaseException) 이라 프로덕션 fail-soft ``except Exception`` 이
    삼키지 못한다. 자체 검증 = ``tests/unit/test_real_data_tripwire.py``.
    """
    real_data = os.path.normcase(str((Path(__file__).resolve().parents[1] / "data").resolve()))
    write_flags = os.O_WRONLY | os.O_RDWR | os.O_CREAT | os.O_TRUNC | os.O_APPEND
    mutating = {"os.remove", "os.rmdir", "shutil.rmtree", "sqlite3.connect"}

    def _real(target) -> str | None:
        if target is None or isinstance(target, int):
            return None
        try:
            resolved = os.path.normcase(os.path.abspath(os.fsdecode(target)))
        except (TypeError, ValueError):
            return None
        if resolved == real_data or resolved.startswith(real_data + os.sep):
            return resolved
        return None

    def _fd_relative(fd) -> bool:
        return fd is not None and fd != -1

    def _hook(event: str, args: tuple) -> None:
        # dir_fd 가 붙은 호출(shutil.rmtree 의 fd 기반 삭제 등)은 basename 만 넘어와 cwd 로 해석하면
        # 오탐이다(실측: pytest basetemp 정리의 ``os.rmdir("data", dir_fd=…)``) — fd 상대 경로는 본다고
        # 판정할 수 없으므로 건너뛴다. CPython 은 os.* 이벤트의 기본 dir_fd 를 None 이 아니라 -1 로
        # 싣는다(shutil.rmtree 만 None).
        if event == "open":
            mode, flags = args[1], args[2]
            if mode is None:
                if not (flags & write_flags):
                    return
            elif not any(ch in str(mode) for ch in "wax+"):
                return
            hit = _real(args[0])
        elif event == "os.mkdir":
            if len(args) > 2 and _fd_relative(args[2]):
                return
            hit = _real(args[0])
        elif event in mutating:
            if len(args) > 1 and _fd_relative(args[1]):
                return
            hit = _real(args[0])
        elif event == "os.rename":
            if any(_fd_relative(fd) for fd in args[2:4]):
                return
            hit = _real(args[0]) or _real(args[1])
        elif event == "stockbot.analysis_lake.write":
            # The analysis lake is written by Rust (stockcore), invisible to the events above;
            # ``stockbot.shared.analysis_lake`` raises this one with the lake root first.
            hit = _real(args[0])
        else:
            return
        if hit is not None:
            pytest.fail(
                f"test mutated the REAL data tree ({event} {hit}) — 상태·관측·지식·인박스 경로를 "
                "tmp_path 로 주입하라(CWD 상대 기본값·settings 미주입 호출이 실 저장소 트리로 떨어진다)",
                pytrace=False,
            )

    sys.addaudithook(_hook)
    yield


# ---------------------------------------------------------------------------
# Local-LLM (Ollama) network guard
# ---------------------------------------------------------------------------


class LiveOllamaCallAttempted(BaseException):
    """테스트가 로컬 Ollama 포트로 실제 소켓을 열려 한 순간 터지는 가드 예외.

    ``BaseException`` 파생 이유: LLM 호출부는 전부 fail-soft 로 감싸여 있어
    (``stockbot/analysis/broker_report_intake.py`` 의 ``except Exception`` 등) ``Exception`` 파생이면
    가드가 조용히 삼켜지고 테스트는 "LLM 미가동 경로"로 통과해 범인이 드러나지 않는다. 같은 이유로
    이 파일의 다른 tripwire 들도 ``pytest.fail(pytrace=False)``(BaseException)을 쓴다.
    """


def _ollama_guarded_ports() -> frozenset[int]:
    """가드 대상 포트 = 로컬 LLM 엔드포인트 상수(SSOT)에서 읽은 포트(생성 Ollama · 분류 Ollaya)."""
    from stockbot.shared.local_llm import OLLAMA_CHAT_URL, OLLAMA_EMBED_URL, OLLAYA_DECIDE_URL

    ports = {urlsplit(url).port for url in (OLLAMA_CHAT_URL, OLLAMA_EMBED_URL, OLLAYA_DECIDE_URL)}
    ports.discard(None)
    assert ports, "local_llm 엔드포인트 상수에서 포트를 못 읽었다 — 가드가 침묵 통과한다"
    return frozenset(int(port) for port in ports)


@pytest.fixture(autouse=True, scope="session")
def _guard_live_ollama_calls():
    """테스트가 로컬 Ollama(기본 11434)로 **실제** 소켓을 열면 그 자리에서 실패시킨다.

    실사고(2026-09-16 전수 회귀 배치 2): pytest 프로세스가 11434 에 ESTABLISHED 연결을 열어 8GB
    모델이 적재됐고, 배치가 수 분 지연되며 가용 메모리가 480MB 까지 떨어졌다. 원인은
    ``httpx.post(_OLLAMA_URL, …)`` 를 monkeypatch 하지 않은 테스트다 — 테스트가 로컬 모델 서버라는
    **외부 상태**(가동 여부·적재 모델·응답 지연)에 결합돼, 통과/실패가 환경에 좌우된다.

    대표님 2026-09-16 결정: 매매 판단은 LLM 을 쓰지 않고(STR-18) LLM 은 공시·뉴스 해석 전용이므로
    **테스트가 LLM 을 부를 정당한 이유는 없다.** 그래서 옵트아웃 env 도 두지 않는다 — LLM 호출부는
    호출 지점(``httpx.post``)이나 주입 seam(``chat_fn``/``generate_fn``/``ocr_fn``)을 결정적 응답으로
    바꿔 테스트한다.

    범위는 **해당 포트만**이다: httpx 자체나 소켓 전체를 막으면 로컬 테스트 서버·MockTransport 를
    쓰는 다른 테스트가 함께 죽는다. 동기 httpx 는 ``socket.create_connection``(httpcore
    ``SyncBackend.connect_tcp``)을, 저수준 경로는 ``socket.socket.connect``/``connect_ex`` 를 타므로
    셋 다 가로챈다. 자체 검증 = ``tests/unit/test_llm_boundary.py::
    test_the_test_suite_cannot_open_a_live_ollama_socket``.
    """
    ports = _ollama_guarded_ports()

    def _refuse(address: Any) -> None:
        if not isinstance(address, tuple) or len(address) < 2:
            return
        port = address[1]
        if isinstance(port, int) and port in ports:
            raise LiveOllamaCallAttempted(
                f"test attempted a live Ollama call ({address[0]}:{port}) — 매매는 LLM 을 쓰지 않고 "
                "LLM 은 공시·뉴스 해석 전용이라 테스트가 로컬 모델 서버를 부를 이유가 없다. "
                "호출부(httpx.post) 또는 주입 seam(chat_fn/generate_fn/ocr_fn)을 결정적 응답으로 "
                "대체하라"
            )

    original_connect = socket.socket.connect
    original_connect_ex = socket.socket.connect_ex
    original_create_connection = socket.create_connection

    def _guarded_connect(self, address):
        _refuse(address)
        return original_connect(self, address)

    def _guarded_connect_ex(self, address):
        _refuse(address)
        return original_connect_ex(self, address)

    def _guarded_create_connection(address, *args, **kwargs):
        _refuse(address)
        return original_create_connection(address, *args, **kwargs)

    # ``socket.socket`` 은 ``_socket.socket`` 의 파이썬 서브클래스라 connect/connect_ex 를 자기
    # ``__dict__`` 에 갖지 않는다. 원복은 "원래 자기 것이었나"를 보고 삭제/복원으로 갈린다.
    patched: list[tuple[Any, str, Any, bool]] = []
    for target, name, replacement in (
        (socket.socket, "connect", _guarded_connect),
        (socket.socket, "connect_ex", _guarded_connect_ex),
        (socket, "create_connection", _guarded_create_connection),
    ):
        owned = name in vars(target)
        patched.append((target, name, getattr(target, name), owned))
        setattr(target, name, replacement)
    yield
    for target, name, original, owned in patched:
        if owned:
            setattr(target, name, original)
        else:
            delattr(target, name)


# ---------------------------------------------------------------------------
# KR trading-day calendar isolation (hermetic order-loop integration tests)
# ---------------------------------------------------------------------------

# Modules that exercise KrTradingCalendar's OWN fetch/query path against a stub client
# (they assert ``client.calls`` and real open/closed verdicts), so they MUST keep the real
# ``_fetch_window``. Every other module gets the hermetic no-op below.
_CALENDAR_FETCH_TEST_MODULES = frozenset({"test_holiday_calendar"})


@pytest.fixture(autouse=True)
def _hermetic_kr_trading_calendar(request, monkeypatch):
    """Stop ``KrTradingCalendar`` from calling the KIS holiday endpoint in tests.

    ``build_order_runtime`` unconditionally wires a live ``KrTradingCalendar`` onto the order
    runtime, and the assess phase calls ``is_open_day`` every tick. The KIS holiday TR (CTCA0903R)
    is never mocked in the order-loop integration tests, so that call 404s through the httpx
    ``MockTransport`` and the calendar falls back to honest-``None`` — coupling every one of those
    tests to the real wall clock (the fail memo keys off ``utc_now``) and emitting a warning on each
    test. That made the entry path date/network-dependent and let environment failures mask real
    regressions.

    This neutralises the single network chokepoint (``_fetch_window``) so ``is_open_day`` /
    ``open_days_between`` return ``None`` deterministically — **byte-identical to the production
    honest-None fallback** (an empty ``_open_by_date`` is exactly what the 404 path already leaves)
    — with no network and no clock dependence. Production code is untouched; only the test-time
    fetch is stubbed. Modules that test the calendar's own fetch are excluded.
    """
    if request.module.__name__.rsplit(".", 1)[-1] in _CALENDAR_FETCH_TEST_MODULES:
        return
    from stockbot.shared.kis import holiday_calendar as _holiday_calendar

    monkeypatch.setattr(
        _holiday_calendar.KrTradingCalendar,
        "_fetch_window",
        lambda self, base_yyyymmdd: None,
    )


# ---------------------------------------------------------------------------
# Sample candidate fixture (matches data/observe/candidates/sample_US_PREMARKET_*.json)
# ---------------------------------------------------------------------------

VALID_CANDIDATE_DOC: dict[str, Any] = {
    "schema_version": "candidate.v1",
    "trading_date": "2026-01-15",
    "market": "US",
    "scan_mode": "PREMARKET",
    "created_at_utc": "2026-01-15T12:00:00+00:00",
    "expires_at": "2026-01-15T22:00:00+00:00",
    "data_quality": {
        "status": "OK",
        "provider": "yfinance",
        "stale_symbols": [],
    },
    "candidates": [
        {
            "symbol": "TEST",
            "rank": 1,
            "context_score": 75.0,
            "intraday_potential_score": 70.0,
            "swing_context_score": 65.0,
            "candidate_types": ["SWING_BREAKOUT"],
            "engine_family_scores": {
                "liquidity": 80.0,
                "volume": 75.0,
                "trend": 70.0,
                "level": 72.0,
                "event": 50.0,
                "regime": 60.0,
                "risk": 20.0,
                "playbook": 65.0,
            },
            "allowed_playbooks": ["SWING_BREAKOUT", "SWING_PULLBACK_BUY"],
            "key_levels": {
                "prior_high": 100.0,
                "prior_low": 95.0,
                "support": 96.0,
                "resistance": 105.0,
            },
            "activation_required": ["spread_ok", "rvol_confirm"],
            "risk_flags": [],
            "engine_votes": [],
        }
    ],
}


@pytest.fixture
def valid_candidate_doc() -> dict[str, Any]:
    """Return a deep copy of a valid candidate document."""
    import copy
    return copy.deepcopy(VALID_CANDIDATE_DOC)


@pytest.fixture
def candidate_json_file(tmp_path: Path, valid_candidate_doc: dict[str, Any]) -> Path:
    """Write a valid candidate JSON to a temp file and return the path."""
    p = tmp_path / "candidates" / "US_PREMARKET_2026-01-15.json"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(valid_candidate_doc, indent=2))
    return p


# ---------------------------------------------------------------------------
# Env fixtures
# ---------------------------------------------------------------------------

@pytest.fixture
def discord_env_file(tmp_path: Path) -> Path:
    """Write a minimal valid discord env file."""
    p = tmp_path / "discord.env"
    p.write_text(
        "DISCORD_TOKEN=test-token\n"
        "DISCORD_GUILD_ID=123456\n"
        "SCAN_INTERVAL_SEC=300\n"
        "LOG_LEVEL=DEBUG\n"
    )
    return p


@pytest.fixture
def trader_paper_env_file(tmp_path: Path) -> Path:
    """Write a minimal valid trader paper env file."""
    p = tmp_path / "trader.paper.env"
    p.write_text(
        "KIS_ENV=paper\n"
        "KIS_BASE_URL=https://openapivts.koreainvestment.com:29443\n"
        "KIS_APP_KEY=test-paper-key\n"
        "KIS_APP_SECRET=test-paper-secret\n"
        "KIS_ACCOUNT_NO=test-account\n"
        "ENABLE_TRADING=false\n"
        "TELEGRAM_BOT_TOKEN=test-tg-token\n"
        "TELEGRAM_CHAT_ID=12345\n"
        "LOG_LEVEL=DEBUG\n"
    )
    return p


# ---------------------------------------------------------------------------
# Shared directory isolation
# ---------------------------------------------------------------------------

@pytest.fixture
def isolated_shared_dir(tmp_path: Path) -> Path:
    """Create an isolated shared/ structure under tmp_path."""
    for subdir in ("candidates", "state", "logs", "events"):
        (tmp_path / subdir).mkdir(parents=True, exist_ok=True)
    return tmp_path


@pytest.fixture(autouse=True)
def _isolate_kr_daily_source_config():
    """테스트 격리: KR 일봉 소스 구성(``krx_ohlcv``)은 프로세스 전역이라 매 테스트 후 원복한다.

    DK-18 S8 에서 라이브 조립(``build_kis_daily_provider``)이 부팅 1회 ``configure_daily_source``
    를 설치하게 됐다 — 러너 프로세스에서 KRX Open API 키가 통째로 빠져 breadth·market_context 가
    조용히 결손되던 사고(quant-reviewer S2-1)의 수리다. 그 결과 조립을 태우는 **모든 테스트**가
    전역 구성(키·아카이브 핸들·KIS history seam)을 다음 테스트로 흘린다. "테스트 = 프로세스" 로
    매핑하는 것이 격리 계약이므로 여기서 되돌린다.
    """
    from stockbot.markets.kr.sources import krx_ohlcv as _ohlcv

    previous = _ohlcv.daily_source_config()
    previous_archive = _ohlcv._archive
    yield
    _ohlcv.configure_daily_source(previous)
    _ohlcv._archive = previous_archive


@pytest.fixture(autouse=True)
def _isolate_shared_kis_limiters():
    """F-8 테스트 격리: 앱키 단위 공유 limiter 레지스트리를 테스트마다 비운다.

    레지스트리는 프로세스 전역(module-level)이라, 고정 앱키 문자열("k"*36 등)을 쓰는 테스트들이
    limiter 를 **테스트 경계 너머로 공유**하게 된다 — 한 테스트가 밟은 rate-limit 쿨다운(2s 실
    sleep)이 무관한 다음 테스트의 acquire 를 지연시키는 누출. 프로덕션 의미론(프로세스 수명 공유)은
    테스트에선 "테스트 = 프로세스" 로 매핑하는 것이 격리 계약이다.
    """
    from stockbot.shared.kis import rate_limiter as _rl

    _rl._SHARED_LIMITERS.clear()
    yield
    _rl._SHARED_LIMITERS.clear()
