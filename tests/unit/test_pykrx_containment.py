"""pykrx 소비처 봉쇄 가드 (RD-8.9) — 기계적 전수 스캔.

KRX 공지(2026-06-01)가 비공식 사설 라이브러리 이용을 금지했다. 전부를 한 번에 끊을 수는 없다 —
공매도 **잔고**·breadth·섹터분류는 아직 대체 소스가 없다(pyproject 주석에 축별 근거). 그래서
이 테스트는 "0" 이 아니라 **허용목록 동결**을 강제한다: 새 pykrx 소비처가 생기면(또는 이관
완료분이 되살아나면) 즉시 실패한다.

DK-18 S8-b(2026-09-03)로 **일봉 스냅샷/history 축**(``krx_ohlcv``)과 **팩터 지수 벤치마크**
(``krx_factor_provider``)가 목록에서 빠졌다 — 종목 일봉은 KRX Open API(키 방식)+로컬 봉 아카이브,
지수는 로컬 아카이브 ``index_bars`` 로 옮겼고 MDC 로그인도 쓰지 않는다. 되살아나면 실패한다.

DK-18 S8-a(2026-09-03)로 **시총 유니버스**(``krx_universe``)와 **러너 선로드**(``trade/infra/runner``)
도 빠졌다 — 유니버스는 KIS 밸류 마스터 + per-date 일봉 캐시 조인으로, 러너 선로드는 XKRX 로컬
캘린더 워밍으로 대체했다(owner 2026-09-03 "krx 완전히 빼고 … kis 로 대체").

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
    "trade/observe/providers/krx_bar_provider.py",       # universe bars seam(기본 캘린더 fn)
    "trade/observe/providers/krx_sector.py",             # 섹터 분류 프레임(등락률·시총 포함)
    "trade/observe/providers/krx_session.py",            # 위 경로용 MDC 로그인 세션
    "scripts/probe_krx_auth.py",                         # KRX 로그인 수동 probe
    "tests/unit/test_krx_session.py",                    # 로그인 세션 테스트(가짜 모듈 대역)
}

# DK-18 S8-c(2026-09-03): 측정·리플레이 도구는 로컬 봉 아카이브 단일 소스가 됐다. pykrx 도, KRX MDC
# 로그인(`authenticate_krx`)도 **실행 토큰으로** 남으면 안 된다 — 남는 순간 "오프라인 측정"이라는
# 계약이 거짓이 되고, 폐기된 MDC 계정에 의존하는 경로가 조용히 되살아난다.
_ARCHIVE_ONLY_MEASUREMENT_TOOLS = (
    "trade/learn/measurement/historical_replay.py",
    "trade/learn/measurement/reject_tracker/verdict_runner.py",
    "trade/learn/measurement/reject_tracker/tag_verdict.py",
    "trade/learn/measurement/reject_tracker/improvement_loop.py",
    "trade/learn/measurement/reject_tracker/backtest_overfitting_runner.py",
    # S8-d: 같은 아카이브 seam 으로 배선한 오프라인 EV 하네스 2종.
    "trade/learn/measurement/manage_resim_replay.py",
    "trade/learn/measurement/entry_selection_report.py",
)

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


def test_measurement_tools_have_no_pykrx_or_krx_login_token() -> None:
    """측정·리플레이 도구 7종은 아카이브 단일 소스 — pykrx·MDC 로그인 실행 토큰 0(DK-18 S8-c/S8-d).

    문자열 검사가 아니라 **실행 토큰** 검사다: 주석·docstring 의 이력 서술("구 경로는 pykrx 였다")
    은 남겨도 되고, 실제로 부르는 코드만 위반이다.
    """
    offenders = {
        rel: [
            name
            for name in ("pykrx", "authenticate_krx", "krx_session")
            if name in _executable_source(_ROOT / rel)
        ]
        for rel in _ARCHIVE_ONLY_MEASUREMENT_TOOLS
    }

    assert {rel: hits for rel, hits in offenders.items() if hits} == {}


def test_ticker_name_resolution_uses_the_kis_master_cache() -> None:
    """종목명 해소의 단일 소스 = KIS 종목 마스터 캐시(네트워크 0)."""
    live_providers = (_ROOT / "trade/observe/orchestration/live_providers.py").read_text(
        encoding="utf-8"
    )

    assert "build_kis_master_name_fn" in live_providers
    assert "ticker_name_fn=build_kis_master_name_fn(settings)" in live_providers
