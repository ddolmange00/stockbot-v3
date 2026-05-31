"""KRX 인증 세션 주입 — pykrx MDC 데이터용 (Phase 1-B P2).

왜 필요한가: KRX `data.krx.co.kr` MDC 데이터 엔드포인트(`getJsonData.cmd`)가 익명
접근을 차단했다(2026-05-31 probe: 익명 POST → `HTTP 400 'LOGOUT'`). pykrx 의 수급·
공매도·시총·관리종목 함수가 전부 이 엔드포인트를 쓴다 → 로그인 세션이 있어야 데이터가
온다(OHLCV 만 naver 백엔드라 익명 동작).

왜 명시 주입인가: pykrx 는 import 시점에 `os.getenv("KRX_ID")` 로 자동 로그인한다
(webio.py 모듈로드 `build_krx_session()`). 그러나 이 프로젝트의 `load_env` 는
**의도적으로 os.environ 을 건드리지 않는다**(security.md: load_dotenv 금지). 따라서
pykrx 의 env 자동로그인을 쓸 수 없고, Settings 에서 읽은 자격증명을
`build_krx_session(login_id, login_pw)` 로 **명시 주입**한 뒤 전역 세션에 설치한다.
→ 자격증명이 os.environ 에 들어가지 않는다(프로젝트 철학 정합).

보안: pykrx `build_krx_session` 은 stdout 으로 로그인 ID 를 print 한다(`로그인 ID: ...`).
이 모듈은 로그인 동안 stdout 을 캡처해 **자격증명이 로그/콘솔로 새지 않게** 한다. 실패
시에도 캡처 버퍼(ID 포함 가능)를 예외에 싣지 않는다(security.md 비밀 출력 금지).

⚠️ pykrx 의 `pykrx.website.comm.auth` / `webio` 는 internal API(public 아님)다. pykrx
버전 업 시 깨질 수 있어 라이브 검증 대상으로 둔다(원칙 A).
"""
from __future__ import annotations

import contextlib
import io

from common.utils.env_loader import Settings


class KrxAuthError(RuntimeError):
    """KRX 로그인 실패 — 자격증명·네트워크·pykrx 내부 변경. 메시지에 비밀 미포함."""


def authenticate_krx(settings: Settings) -> None:
    """Settings 의 KRX_ID/KRX_PW 로 pykrx 전역 KRX 세션을 인증·설치한다.

    성공 시 이후 모든 pykrx KRX MDC 호출(수급/공매도/시총/관리종목)이 authed 세션을
    사용한다. 실패 시 KrxAuthError(비밀 미포함). 자격증명 부재도 KrxAuthError.

    멱등: 여러 번 호출해도 안전(매번 새 세션 설치). 호출자는 부팅 1회 호출이 정상.
    """
    krx_id = settings.get("KRX_ID")
    krx_pw = settings.get("KRX_PW")
    if not krx_id or not krx_pw:
        raise KrxAuthError(
            "KRX_ID/KRX_PW not set — KRX MDC data (수급/공매도/시총) requires a "
            "data.krx.co.kr login session (anonymous access is gated)."
        )

    # pykrx internal auth API. import 는 함수 안(외부 라이브러리 격리 + 모듈로드 부작용 회피).
    from pykrx.website.comm import auth as _krxauth
    from pykrx.website.comm import webio as _webio

    # 로그인 — pykrx 가 stdout 에 로그인 ID 를 출력하므로 캡처(자격증명 미누출).
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf):
            session = _krxauth.build_krx_session(login_id=krx_id, login_pw=krx_pw)
    except Exception as exc:  # pykrx 내부 변경/네트워크 — 비밀 미포함 메시지로 정규화
        raise KrxAuthError(f"KRX login raised in pykrx auth: {type(exc).__name__}") from None

    if session is None or not getattr(session, "is_authenticated", False):
        # buf 에는 ID 가 있을 수 있어 예외에 싣지 않는다.
        raise KrxAuthError(
            "KRX login failed (credentials rejected or KRX login flow changed). "
            "Verify the data.krx.co.kr account is active."
        )

    _krxauth.set_auth_session(session)
    _webio.set_session(session)


__all__ = ["KrxAuthError", "authenticate_krx"]
