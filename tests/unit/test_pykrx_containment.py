"""KRX MDC 이탈 회귀 락 (DK-18 S8 최종 purge) — 저장소 전수 기계 스캔.

owner 결정(2026-09-03, *"krx 완전히 빼고"*)으로 KRX 비공식 스크래핑 라이브러리(``pykrx``)와 그것이
쓰던 MDC 로그인 세션(``authenticate_krx``/``krx_session``)을 **저장소에서 전부 제거**했다. KRX 계정은
CD007 로 잠겨 되살릴 수도 없고, KRX 공지(2026-06-01)가 비공식 라이브러리 이용 자체를 금지한다.

구 버전(RD-8.9~S8-c)은 "아직 대체 소스가 없는 축"을 **허용목록으로 동결**했다. 이제 허용목록은 없다 —
이 파일은 **0 을 강제**한다: 새 import 나 되살아난 로그인 호출은 즉시 red.

현행 KR 소스(대체 경로 — 되돌아오면 안 되는 이관 결과):
  · 일봉 스냅샷/history·유니버스·캘린더 = KIS(``kis_krx_fallback``·밸류 마스터·지수 일봉) 1차
  · 전시장 일봉 벌크 = KRX **Open API 키 방식**(로그인 아님) → 로컬 봉 아카이브 2차
  · 측정·리플레이 = 로컬 봉 아카이브 단일(``ArchiveBarSource``)
  · 종목명·업종 분류 = KIS 종목 마스터 캐시(무인증 정적 zip)
  · 수급(투자자 순매수) = KIS ``FHKST01010900``/``FHPTJ04040000`` 단일
소스가 사라진 축은 대체하지 않고 사유를 남긴다(섹터 RS 수치축
``SECTOR_RS_NUMERIC_SOURCE_UNAVAILABLE``). 공매도 잔고는 W11-C 에서 **pykrx 가 아닌 경로**로
돌아왔다 — 사람이 MDC 세션으로 받은 CSV 를 읽는 ``krx_short_balance_inbox``(네트워크 0)이므로
이 봉쇄 계약과 무관하다(원장 부재 시 사유 = ``SHORT_INTEREST_UNSUPPORTED``).

**주석/이력 서술은 위반이 아니다.** "구 경로는 pykrx 였다" 같은 문장은 남아야 다음 세션이 같은
조사를 반복하지 않는다. 그래서 두 축으로 나눠 본다: import 는 정규식(0), 호출 토큰은 tokenize 로
주석·문자열을 걷어낸 **실행 토큰**만 본다(0).
"""
from __future__ import annotations

import io
import re
import tokenize
from pathlib import Path

_ROOT = Path(__file__).resolve().parents[2]
_SCAN_DIRS = ("stockbot", "scripts", "tests")
# 이 가드 파일 자체는 금지 토큰을 **검사 대상 이름으로** 들고 있으므로 스캔에서 뺀다.
_SELF = "tests/unit/test_pykrx_containment.py"
_IMPORT_RE = re.compile(r"^\s*(?:from|import)\s+pykrx\b", re.MULTILINE)

# 실행 토큰으로 남으면 안 되는 이름 — 남는 순간 폐기된 MDC 계정 의존 경로가 조용히 되살아난다.
_FORBIDDEN_RUNTIME_TOKENS = ("pykrx", "authenticate_krx", "krx_session", "KrxAuthError")

# 삭제된 모듈·스크립트(되살아나면 red). 파일이 다시 생기는 것 자체가 회귀다.
_DELETED_PATHS = (
    "stockbot/observe/providers/krx_session.py",
    "stockbot/observe/providers/krx_short_interest.py",
    "scripts/probe_krx_auth.py",
    "tests/unit/test_krx_session.py",
)


def _python_files() -> list[Path]:
    files: list[Path] = []
    for name in _SCAN_DIRS:
        files.extend(sorted((_ROOT / name).rglob("*.py")))
    return files


def _executable_source(path: Path) -> str:
    """주석·문자열 리터럴을 뺀 실행 토큰만 이어붙인다(설명문 속 이름을 위반으로 세지 않기 위해)."""
    kept: list[str] = []
    with path.open("rb") as fh:
        for token in tokenize.tokenize(io.BytesIO(fh.read()).readline):
            if token.type in (tokenize.COMMENT, tokenize.STRING):
                continue
            kept.append(token.string)
    return " ".join(kept)


def test_repository_has_zero_pykrx_importers() -> None:
    found = sorted(
        path.relative_to(_ROOT).as_posix()
        for path in _python_files()
        if _IMPORT_RE.search(path.read_text(encoding="utf-8"))
    )

    assert found == [], (
        "pykrx import 가 다시 생겼다(KRX 공지 2026-06-01 비공식 라이브러리 금지 · 계정 CD007 잠금). "
        f"위반={found}"
    )


def test_repository_has_zero_krx_login_runtime_tokens() -> None:
    """저장소 전수에서 MDC 로그인 실행 토큰 0 — 주석의 이력 서술은 통과, 호출은 red."""
    offenders = {
        rel: hits
        for path in _python_files()
        # 이 가드 파일 자체는 제외한다 — 금지 토큰을 **검사 대상 이름으로** 들고 있어야 한다.
        if (rel := path.relative_to(_ROOT).as_posix()) != _SELF
        and (hits := [t for t in _FORBIDDEN_RUNTIME_TOKENS if t in _executable_source(path)])
    }

    assert offenders == {}, f"KRX MDC 로그인 경로가 되살아났다: {offenders}"


def test_deleted_krx_login_modules_stay_deleted() -> None:
    assert [rel for rel in _DELETED_PATHS if (_ROOT / rel).exists()] == []


def test_pyproject_declares_no_pykrx_dependency() -> None:
    """의존성 선언까지 지운다 — 남겨 두면 다음 세션이 '쓸 수 있는 소스'로 읽는다."""
    text = (_ROOT / "pyproject.toml").read_text(encoding="utf-8")

    assert "pykrx" not in text


def test_dashboard_surface_never_import_market_data_libraries() -> None:
    """표면(대시보드·디스코드)은 네트워크 데이터 소스를 직접 만지지 않는다 — 스냅샷/캐시 직독만."""
    offenders = [
        path.relative_to(_ROOT).as_posix()
        for path in _python_files()
        if path.parts[len(_ROOT.parts)] in {"dashboard", "surface"}
        and _IMPORT_RE.search(path.read_text(encoding="utf-8"))
    ]

    assert offenders == []


def test_ticker_name_resolution_uses_the_kis_master_cache() -> None:
    """종목명 해소의 단일 소스 = KIS 종목 마스터 캐시(네트워크 0).

    구 KR 스캔의 뉴스 provider 조립(``live_providers``)은 삭제됐다(STR-25 1-D2). 남은 KR 종목명
    해소 호출부 = 데스크 시장데이터 수집(관심종목 뉴스)이고, 그 빌더는 KIS 마스터 캐시만 읽는다.
    """
    collectors = (_ROOT / "stockbot/markets/kr/sources/desk_collectors.py").read_text(
        encoding="utf-8"
    )
    refresh = (_ROOT / "stockbot/analysis/refresh_desk_market_data.py").read_text(
        encoding="utf-8"
    )

    assert "def build_kis_master_name_fn" in collectors
    assert "kis_sector_master" in collectors
    assert "resolve_name = build_kis_master_name_fn(settings)" in refresh
