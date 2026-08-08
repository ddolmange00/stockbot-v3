"""pykrx 소비처 봉쇄 가드 (RD-8.9) — 기계적 전수 스캔.

KRX 공지(2026-06-01)가 비공식 사설 라이브러리 이용을 금지했다. 전부를 한 번에 끊을 수는 없다 —
공매도 **잔고**·일봉/유니버스/RS/팩터/breadth/섹터분류는 아직 KIS 대체가 없다(pyproject 주석에
축별 근거). 그래서 이 테스트는 "0" 이 아니라 **허용목록 동결**을 강제한다: 새 pykrx 소비처가
생기면(또는 이관 완료분이 되살아나면) 즉시 실패한다.

특히 아래 두 축은 RD-8.9 에서 이관을 끝냈으므로 **되돌아오면 안 된다**:
  · 종목명 해소 — dashboard/ticker_names.py · trade/observe/providers/naver_news.py
    → KIS 종목 마스터 캐시(`kis_sector_master.json`)
  · 수급(투자자 순매수) 폴백 — supply provider · board context
    → KIS `FHKST01010900`(종목별) / `FHPTJ04040000`(시장 전체) 단일 소스
"""
from __future__ import annotations

import re
from pathlib import Path

_ROOT = Path(__file__).resolve().parents[2]
_SCAN_DIRS = ("trade", "dashboard", "surface", "us_trade", "scripts", "tests")
_IMPORT_RE = re.compile(r"^\s*(?:from|import)\s+pykrx\b", re.MULTILINE)

# 실제 import 를 가진 파일(저장소 상대 경로) — 이 목록 밖은 전부 위반.
# 각 항목의 존치 근거는 pyproject.toml 의 pykrx 선언 주석에 있다.
_ALLOWED_IMPORTERS = {
    # KIS 대체 미발견 축
    "trade/observe/providers/krx_short_interest.py",     # 공매도 잔고(유일 소스)
    "trade/observe/providers/krx_ohlcv.py",              # 일봉 스냅샷/history(KRX 1차)
    "trade/observe/providers/krx_bar_provider.py",       # universe bars seam
    "trade/observe/providers/krx_universe.py",           # 시총 유니버스
    "trade/observe/providers/krx_factor_provider.py",    # 지수 일봉(팩터 벤치마크)
    "trade/observe/providers/krx_sector.py",             # 섹터 분류 프레임(등락률·시총 포함)
    "trade/observe/providers/krx_session.py",            # 위 경로용 MDC 로그인 세션
    # import 부작용 관리(데이터 호출 아님)
    "trade/infra/runner.py",                             # 메인스레드 선로드(스레드 경합 회피)
    "trade/learn/measurement/reject_tracker/verdict_runner.py",  # stdout 배너 억제 선로드
    "scripts/probe_krx_auth.py",                         # KRX 로그인 수동 probe
}

# 이관 완료 = 파일 안에 pykrx 문자열 자체가 남지 않아야 하는 경로(주석 포함).
_MUST_BE_PYKRX_FREE = (
    "dashboard/ticker_names.py",
    "trade/observe/providers/naver_news.py",
    "trade/observe/providers/kis_supply_short_providers.py",
    "trade/observe/orchestration/live_providers.py",
)


def _python_files() -> list[Path]:
    files: list[Path] = []
    for name in _SCAN_DIRS:
        files.extend(sorted((_ROOT / name).rglob("*.py")))
    return files


def test_pykrx_importers_are_frozen_to_the_documented_allowlist() -> None:
    found = {
        path.relative_to(_ROOT).as_posix()
        for path in _python_files()
        if _IMPORT_RE.search(path.read_text(encoding="utf-8"))
    }

    assert found == _ALLOWED_IMPORTERS, (
        "pykrx import 집합이 바뀌었다(KRX 공지 2026-06-01 비공식 라이브러리 금지). "
        f"신규={sorted(found - _ALLOWED_IMPORTERS)} 사라짐={sorted(_ALLOWED_IMPORTERS - found)}"
    )


def test_dashboard_surface_never_imports_pykrx() -> None:
    """표면(대시보드·디스코드)은 네트워크 데이터 소스를 직접 만지지 않는다 — 스냅샷/캐시 직독만."""
    offenders = [
        path.relative_to(_ROOT).as_posix()
        for path in _python_files()
        if path.parts[len(_ROOT.parts)] in {"dashboard", "surface"}
        and _IMPORT_RE.search(path.read_text(encoding="utf-8"))
    ]

    assert offenders == []


def _executable_source(path: Path) -> str:
    """주석·문자열 리터럴을 뺀 실행 토큰만 이어붙인다(설명문 속 'pykrx' 를 위반으로 세지 않기 위해)."""
    import io
    import tokenize

    kept: list[str] = []
    with path.open("rb") as fh:
        for token in tokenize.tokenize(io.BytesIO(fh.read()).readline):
            if token.type in (tokenize.COMMENT, tokenize.STRING):
                continue
            kept.append(token.string)
    return " ".join(kept)


def test_migrated_paths_have_no_executable_pykrx_reference() -> None:
    """RD-8.9 이관분에는 pykrx 를 **실행하는** 토큰이 없다(설명 주석은 이력이라 허용)."""
    offenders = [
        rel for rel in _MUST_BE_PYKRX_FREE
        if "pykrx" in _executable_source(_ROOT / rel)
    ]

    assert offenders == []


def test_ticker_name_resolution_uses_the_kis_master_cache() -> None:
    """종목명 해소의 단일 소스 = KIS 종목 마스터 캐시(네트워크 0)."""
    live_providers = (_ROOT / "trade/observe/orchestration/live_providers.py").read_text(
        encoding="utf-8"
    )

    assert "build_kis_master_name_fn" in live_providers
    assert "ticker_name_fn=build_kis_master_name_fn(settings)" in live_providers
