"""STR-18 LLM 역할 경계 — 판단·집행 계층에 LLM import 0 (정적 AST 가드).

대표님 2026-09-15 확정: **"LLM 역할은 공시·뉴스 읽고 위험성 판단해서 수치화하는 것뿐, 그 이상
매매 간섭 없음."**

그래서 경계는 "어디서 LLM 을 부르나"가 아니라 **"무엇을 결정하는 코드가 LLM 을 볼 수 있나"** 다.
선정(랭킹·채점)·진입·사이징·시나리오·관리·리스크·집행 계층은 LLM 모듈을 **import 조차 못 한다** —
LLM 산출은 오직 숫자(severity·방향·신뢰도)로 **호출자가 주입**하는 형태로만 그 계층에 들어간다
(현행 예: ``position.models.ManageContext.interpretation_catalyst_severity`` — 값은 caller 가 넣고
position 계층은 LLM 을 모른다).

허용 소비자 목록과 그 판정 근거는 ``stockbot/analysis/README.md`` 의 "LLM 소비자 분류표"가 소유한다.
이 파일은 그 표의 **금지 절반**을 기계로 잠근다.
"""
from __future__ import annotations

import ast
import socket
from pathlib import Path

import httpx
import pytest

_REPO_ROOT = Path(__file__).resolve().parents[2]

# LLM 능력 모듈 — 로컬 모델 클라이언트 + 프롬프트/디코딩 유틸. 접두 매칭이라 하위 모듈도 함께 잠긴다.
_LLM_MODULE_PREFIXES: tuple[str, ...] = (
    "ollama",
    "stockbot.shared.local_llm",
    "stockbot.analysis.llm_prompt_budget",
)

# 매매를 **결정**하는 계층(선정→진입→사이징→시나리오→관리→리스크→집행).
_JUDGEMENT_ROOTS: tuple[Path, ...] = (
    _REPO_ROOT / "stockbot" / "strategies",
    _REPO_ROOT / "stockbot" / "entry",
    _REPO_ROOT / "stockbot" / "scenario",
    _REPO_ROOT / "stockbot" / "position",
    _REPO_ROOT / "stockbot" / "risk",
    _REPO_ROOT / "stockbot" / "execution",
    _REPO_ROOT / "stockbot" / "shared" / "quant",
)


def _package_parts(py: Path) -> list[str]:
    """이 파일이 속한 **패키지**의 점 경로 조각(``stockbot/entry/foo.py`` → ["stockbot","entry"]).

    ``__init__.py`` 도 같다 — 그 모듈의 ``__package__`` 는 자기 디렉터리이므로 상대 import 의
    기준점이 일반 모듈과 동일하다(PEP 328).
    """
    return list(py.relative_to(_REPO_ROOT).with_suffix("").parts)[:-1]


def _scan_imports(tree: ast.AST, package_parts: list[str]) -> list[str]:
    """AST → import 모듈명 — **상대 import 도 절대 경로로 해석**한다.

    구 가드는 ``node.level == 0`` 만 담아 ``from .local_llm import ...`` 같은 상대 import 를
    통째로 흘렸다(같은 패키지 안에서는 상대 표기가 자연스러워 사각지대가 작지 않다). 레벨만큼
    패키지를 거슬러 올라가 절대명으로 만든 뒤 같은 접두 매칭에 태운다.
    """
    mods: list[str] = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            mods.extend(a.name for a in node.names)
        elif isinstance(node, ast.ImportFrom):
            if node.level == 0:
                if node.module:
                    mods.append(node.module)
                continue
            up = node.level - 1
            base = package_parts[: len(package_parts) - up] if up else list(package_parts)
            if not base:
                continue        # 저장소 밖으로 거슬러 올라가는 표기 = 해석 불가(런타임에도 오류)
            resolved = ".".join([*base, node.module]) if node.module else ".".join(base)
            # ``from .x import y`` 는 y 가 모듈일 수도 있어 둘 다 후보로 넣는다(접두 매칭이라 무해).
            mods.append(resolved)
            mods.extend(f"{resolved}.{a.name}" for a in node.names)
    return mods


def _imported_modules(py: Path) -> list[str]:
    """이 파일이 import 하는 모듈명(절대 해석 — :func:`_scan_imports`)."""
    return _scan_imports(
        ast.parse(py.read_text(encoding="utf-8"), filename=str(py)), _package_parts(py)
    )


def _llm_hits(py: Path) -> list[str]:
    return sorted(
        {
            m
            for m in _imported_modules(py)
            if any(m == p or m.startswith(p + ".") for p in _LLM_MODULE_PREFIXES)
        }
    )


def test_judgement_layers_import_no_llm() -> None:
    """선정·진입·사이징·시나리오·관리·리스크·집행 계층 = LLM import 0."""
    offenders: dict[str, list[str]] = {}
    scanned = 0
    for root in _JUDGEMENT_ROOTS:
        assert root.is_dir(), root
        for py in root.rglob("*.py"):
            scanned += 1
            hits = _llm_hits(py)
            if hits:
                offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert scanned > 100, scanned            # 스캔 자체가 비면 가드가 침묵 통과한다
    assert offenders == {}, offenders


def test_the_only_ollama_client_import_lives_in_the_llm_module() -> None:
    """``import ollama`` 는 저장소 전체에서 **0 곳**이다(STR-18 로 discord advisor 삭제).

    로컬 모델 호출이 남아 있는 곳(공시·뉴스 다이제스트 등)은 전부 ``shared.local_llm`` 의 URL 상수
    + httpx 경유라 클라이언트 라이브러리 결합이 없다 — 모델 백엔드를 바꿔도 판단 계층은 물론
    분석 계층도 import 를 고치지 않는다.
    """
    offenders: dict[str, list[str]] = {}
    for py in (_REPO_ROOT / "stockbot").rglob("*.py"):
        hits = [m for m in _imported_modules(py) if m == "ollama" or m.startswith("ollama.")]
        if hits:
            offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert offenders == {}, offenders


def test_candidate_selection_surface_has_no_llm_narration() -> None:
    """후보 선정 표면(discord brief·dashboard reader)에 LLM 서술 생산자가 없다.

    금지 판정 근거 = "선정" — 어떤 종목을 볼지 말하는 화면의 자연어는 사실상 추천이 된다.
    결정론 서술 고도화는 S6 소관이며 그때까지 ``llm_summary`` 는 None 으로 정직 표기된다.
    """
    roots = (
        _REPO_ROOT / "stockbot" / "surface" / "discord",
        _REPO_ROOT / "stockbot" / "surface" / "dashboard",
    )
    offenders: dict[str, list[str]] = {}
    for root in roots:
        for py in root.rglob("*_reader.py"):
            hits = _llm_hits(py)
            if hits:
                offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
        if root.name == "discord":
            for py in root.rglob("*.py"):
                hits = _llm_hits(py)
                if hits:
                    offenders[py.relative_to(_REPO_ROOT).as_posix()] = hits
    assert offenders == {}, offenders


def test_relative_imports_are_resolved_by_the_guard() -> None:
    """가드 자기 검증: 상대 import 도 절대명으로 잡힌다(구 가드의 사각지대).

    구 ``_imported_modules`` 는 ``node.level == 0`` 만 담아 ``from ..shared.local_llm import ...``
    를 통째로 흘렸다 — 판단 계층 안에서 상대 표기를 쓰면 경계가 조용히 열렸다.
    """
    # 가정: stockbot/entry/foo.py (패키지 = stockbot.entry) 안의 상대 표기.
    pkg = ["stockbot", "entry"]
    src = "from ..shared.local_llm import LOCAL_LLM_URL\nfrom . import sibling\n"
    mods = _scan_imports(ast.parse(src), pkg)
    assert "stockbot.shared.local_llm" in mods
    assert "stockbot.entry" in mods            # ``from . import sibling`` 도 해석된다
    hits = sorted(
        m for m in mods
        if any(m == p or m.startswith(p + ".") for p in _LLM_MODULE_PREFIXES)
    )
    assert hits == ["stockbot.shared.local_llm", "stockbot.shared.local_llm.LOCAL_LLM_URL"]


def test_package_parts_maps_a_file_to_its_package() -> None:
    assert _package_parts(_REPO_ROOT / "stockbot" / "entry" / "conviction.py") == [
        "stockbot", "entry",
    ]
    assert _package_parts(_REPO_ROOT / "stockbot" / "entry" / "__init__.py") == [
        "stockbot", "entry",
    ]


def test_manage_context_takes_llm_as_numbers_not_as_a_client() -> None:
    """허용 경로의 형상 확인: 관리 계층은 LLM **수치**를 받고 LLM 을 부르지 않는다."""
    from stockbot.position.models import ManageContext

    fields = set(ManageContext.__dataclass_fields__)
    # 해석 축이 실제로 존재한다(경계가 "LLM 을 아예 못 쓴다"가 아니라 "숫자로만 들어온다"임을 고정).
    assert "interpretation_catalyst_severity" in fields
    assert _llm_hits(_REPO_ROOT / "stockbot" / "position" / "models.py") == []


def test_the_test_suite_cannot_open_a_live_ollama_socket() -> None:
    """테스트 스위트는 로컬 Ollama 포트로 **실제 소켓을 열지 못한다**(가드 자기 검증).

    실사고(2026-09-16 전수 회귀 배치 2): ``classify_doc_kind`` 의 ``generate_fn`` 을 주입하지 않은
    리포트 인박스 테스트 3건이 ``httpx.post(OLLAMA_CHAT_URL, …)`` 를 실제로 쳐서 12B 모델이 적재됐고
    (8GB) 배치가 수 분 지연, 가용 메모리가 480MB 까지 떨어졌다. 대표님 2026-09-16: 매매는 LLM 을
    쓰지 않고(STR-18) LLM 은 공시·뉴스 해석 전용이므로 **테스트가 LLM 을 부를 정당한 이유가 없다** —
    옵트아웃도 두지 않는다.

    가드 = ``tests/conftest.py::_guard_live_ollama_calls``. 이 테스트는 그 가드가 (a) 프로덕션 호출
    형상(동기 httpx)을 막고 (b) 저수준 소켓 경로도 막고 (c) **대상 포트만** 막는다는 세 가지를
    잠근다 — 소켓·httpx 를 통째로 막으면 로컬 테스트 서버·MockTransport 를 쓰는 테스트가 함께 죽는다.
    """
    from stockbot.shared.local_llm import OLLAMA_CHAT_URL
    from tests.conftest import LiveOllamaCallAttempted, _ollama_guarded_ports

    ports = _ollama_guarded_ports()
    assert ports, ports
    port = sorted(ports)[0]

    # (a) 프로덕션 호출 형상 그대로 — 동기 httpx 는 ``socket.create_connection`` 을 탄다.
    with pytest.raises(LiveOllamaCallAttempted, match="live Ollama call"):
        httpx.post(OLLAMA_CHAT_URL, json={"model": "x"}, timeout=0.5)

    # (b) 저수준 경로(``socket.socket.connect``)도 같은 자리에서 막힌다.
    with socket.socket() as raw, pytest.raises(LiveOllamaCallAttempted, match="live Ollama call"):
        raw.connect(("127.0.0.1", port))

    # (c) 대상 포트가 아니면 가드는 원래 동작으로 통과시킨다(실제 연결이 성립한다).
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        other_port = listener.getsockname()[1]
        assert other_port != port
        with socket.create_connection(("127.0.0.1", other_port), timeout=2.0) as client:
            assert client.getpeername()[1] == other_port
