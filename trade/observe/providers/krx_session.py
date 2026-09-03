"""KRX 인증 세션 주입 — pykrx MDC 데이터용 (Phase 1-B P2 · 2026-09-03 진단층 수리).

왜 필요한가: KRX `data.krx.co.kr` MDC 데이터 엔드포인트(`getJsonData.cmd`)가 익명
접근을 차단했다(2026-05-31 probe: 익명 POST → `HTTP 400 'LOGOUT'`). pykrx 의 수급·
공매도·시총·관리종목 함수가 전부 이 엔드포인트를 쓴다 → 로그인 세션이 있어야 데이터가
온다(OHLCV 만 naver 백엔드라 익명 동작).

왜 명시 주입인가: pykrx 는 import 시점에 `os.getenv("KRX_ID")` 로 자동 로그인한다
(webio.py 모듈로드 `build_krx_session()`). 그러나 이 프로젝트의 `load_env` 는
**의도적으로 os.environ 을 건드리지 않는다**(security.md: load_dotenv 금지). 따라서
Settings 에서 읽은 자격증명을 세션 객체에 **명시 주입**한 뒤 pykrx 전역 세션에 설치한다.
→ 자격증명이 os.environ 에 들어가지 않는다(프로젝트 철학 정합).

왜 로그인을 직접 하는가(2026-09-03): pykrx `login_krx` 는 서버 응답 `_error_code` 를 불리언
하나로 접어 버리고 힌트는 stdout print 뿐이다. 이 모듈이 ID 누출 방지로 그 stdout 을 폐기하므로
"credentials rejected or flow changed" 를 넉 달간 구분하지 못했다(실사고: 8/30 이후 100% 실패의
정체가 `CD007 패스워드 오류수에 의한 잠금`이었고, 러너가 슬롯마다 6회 재시도해 잠금을 스스로
연장했다). 그래서 ①로그인 POST 를 이 모듈이 직접 수행해 코드·메시지(비밀 아님)를 예외에 싣고
②계정 상태 코드(잠금·비밀번호 변경 필요·자격 거부 — 재시도로 해결 불가)면 backoff 마커를 써서
창 안의 재인증을 네트워크 시도 없이 즉시 실패시키며 ③pykrx `get_auth_session` 이 1시간 만료 후
`os.getenv` 로만 재로그인하던 결함(이 프로젝트에선 영구 None → 익명 폴백)을 주입 자격증명으로
재로그인하는 세션 서브클래스로 막는다. warmup·엔드포인트·UA 는 pykrx 상수를 그대로 쓴다.

보안: 자격증명·쿠키값은 로그·예외·마커 어디에도 싣지 않는다. pykrx import 시점 stdout 노이즈는
계속 캡처한다.

⚠️ pykrx 의 `pykrx.website.comm.auth` / `webio` 는 internal API(public 아님)다. pykrx
버전 업 시 깨질 수 있어 라이브 검증 대상으로 둔다(원칙 A).
"""
from __future__ import annotations

import contextlib
import io
import time
from collections.abc import Callable
from datetime import UTC, datetime, timedelta
from pathlib import Path
from typing import Any

from trade.shared.paths import krx_auth_lockout_path, resolve_state_dir
from trade.shared.utils.atomic_json import read_json_or_none, write_json
from trade.shared.utils.logging import get_logger

log = get_logger(__name__)

# KRX MDC 로그인 응답 `_error_code`(서버 정의 · 2026-09-03 실측). 이 셋 이외의 비-OK 코드도
# "재시도로는 못 푸는 계정/자격 상태"로 취급해 backoff 한다(전송 오류·비-JSON 은 backoff 대상 아님).
LOGIN_OK = "CD001"
LOGIN_DUPLICATE = "CD011"          # 중복 로그인 → skipDup=Y 로 1회 재전송(pykrx 동일)
LOGIN_LOCKED = "CD007"             # 패스워드 오류수에 의한 잠금(owner 해제 필요)
LOGIN_PW_CHANGE_REQUIRED = "CD010"  # 비밀번호 변경 필요(owner 조치 필요)

# 계정 상태 오류 후 재인증을 막는 기본 창. 잠금은 "틀린 비밀번호 시도 횟수"로 걸리므로 창이 짧으면
# 러너가 하루 수십 회 두드려 잠금을 갱신한다. env KRX_AUTH_LOCK_BACKOFF_HOURS 로 조정.
DEFAULT_LOCK_BACKOFF_HOURS = 12.0
_LOGIN_TIMEOUT_SEC = 15

# login_fn(session, login_id, login_pw) -> (error_code, error_message). 기본 = 실 MDC POST.
LoginFn = Callable[[Any, str, str], tuple[str, str]]


class KrxAuthError(RuntimeError):
    """KRX 로그인 실패 — 계정 상태·전송·pykrx 내부 변경. 메시지에 비밀 미포함.

    ``code`` = 서버 `_error_code`(있으면), ``attempted`` = 이번 호출이 실제 네트워크 로그인을 시도했는가
    (False = backoff 마커로 즉시 차단).
    """

    def __init__(self, message: str, *, code: str = "", attempted: bool = True) -> None:
        super().__init__(message)
        self.code = code
        self.attempted = attempted


def _mdc_login(session: Any, login_id: str, login_pw: str) -> tuple[str, str]:
    """pykrx 와 동일한 3단계(warmup 2 GET → POST) 로그인. 서버 코드·메시지를 그대로 돌려준다.

    비-JSON 응답 = 로그인 플로우 변경/봇 차단 의심 → KrxAuthError(code="") (backoff 대상 아님).
    """
    from pykrx.website.comm import auth as _krxauth

    _krxauth.warmup_krx_session(session)
    payload = {"mbrNm": "", "telNo": "", "di": "", "certType": "", "mbrId": login_id, "pw": login_pw}
    headers = {"User-Agent": _krxauth.USER_AGENT, "Referer": _krxauth.LOGIN_PAGE}

    def _post() -> tuple[str, str]:
        resp = session.post(_krxauth.LOGIN_URL, data=payload, headers=headers, timeout=_LOGIN_TIMEOUT_SEC)
        try:
            data = resp.json()
        except ValueError:
            raise KrxAuthError(
                "KRX login returned non-JSON "
                f"(HTTP {resp.status_code}, {len(resp.content)} bytes) — login flow changed or bot-gated",
                code="",
            ) from None
        if not isinstance(data, dict):
            raise KrxAuthError("KRX login returned unexpected JSON shape", code="")
        return str(data.get("_error_code", "") or ""), str(data.get("_error_message", "") or "")

    code, message = _post()
    if code == LOGIN_DUPLICATE:
        payload["skipDup"] = "Y"
        code, message = _post()
    return code, message


_session_cls_cache: dict[str, type] = {}


def _injected_session_class() -> type:
    """pykrx KRXSession 서브클래스(지연 생성 — pykrx import 는 호출 시점에만)."""
    if "cls" in _session_cls_cache:
        return _session_cls_cache["cls"]
    import requests
    from pykrx.website.comm import auth as _krxauth

    class _InjectedKrxSession(_krxauth.KRXSession):
        """자격증명을 객체에 보유해 만료 재로그인이 os.environ 없이도 동작하는 KRXSession."""

        def __init__(self, login_id: str, login_pw: str, login_fn: LoginFn) -> None:
            super().__init__()
            self._login_id = login_id
            self._login_pw = login_pw
            self._login_fn = login_fn
            self.last_code = ""
            self.last_message = ""

        def refresh(self, login_id: str | None = None, login_pw: str | None = None) -> bool:
            # pykrx get_auth_session 은 os.getenv 값(이 프로젝트에선 None)을 넘긴다 → 주입값으로 대체.
            uid = login_id or self._login_id
            pw = login_pw or self._login_pw
            with contextlib.suppress(Exception):
                self.session.close()
            self.session = requests.Session()
            self.is_authenticated = False
            code, message = self._login_fn(self.session, uid, pw)
            self.last_code, self.last_message = code, message
            if code != LOGIN_OK:
                return False
            self.login_time = time.time()
            self.expiry_time = self.login_time + 3600
            self.is_authenticated = True
            self.cookies = {
                c.name: {"value": c.value, "domain": c.domain, "path": c.path,
                         "secure": c.secure, "expires": c.expires or 0}
                for c in self.session.cookies
            }
            return True

    _session_cls_cache["cls"] = _InjectedKrxSession
    return _InjectedKrxSession


def _lockout_marker(settings: Any) -> Path:
    return krx_auth_lockout_path(resolve_state_dir(settings))


def _read_active_lockout(settings: Any, now: datetime) -> dict[str, Any] | None:
    try:
        doc = read_json_or_none(_lockout_marker(settings))
    except (OSError, ValueError):
        return None  # 손상 마커 = 차단하지 않는다(로그인 시도가 곧 재판정)
    if not isinstance(doc, dict):
        return None
    until = doc.get("blocked_until_utc")
    try:
        until_dt = datetime.fromisoformat(str(until))
    except (TypeError, ValueError):
        return None  # 손상 마커 = 차단하지 않는다(로그인 시도가 곧 재판정)
    if until_dt.tzinfo is None:
        until_dt = until_dt.replace(tzinfo=UTC)
    return doc if now < until_dt else None


def _backoff_hours(settings: Any) -> float:
    raw = settings.get("KRX_AUTH_LOCK_BACKOFF_HOURS", "") or ""
    try:
        hours = float(raw)
    except ValueError:
        return DEFAULT_LOCK_BACKOFF_HOURS
    return hours if hours > 0 else DEFAULT_LOCK_BACKOFF_HOURS


def authenticate_krx(
    settings: Any,
    *,
    login_fn: LoginFn | None = None,
    now: datetime | None = None,
) -> None:
    """Settings 의 KRX_ID/KRX_PW 로 pykrx 전역 KRX 세션을 인증·설치한다.

    성공 시 이후 모든 pykrx KRX MDC 호출(수급/공매도/시총/관리종목)이 authed 세션을 사용하고,
    1시간 만료 후 재로그인도 주입 자격증명으로 동작한다. 실패 시 KrxAuthError(비밀 미포함 —
    ``code`` 에 서버 `_error_code`). 계정 상태 오류(잠금·비밀번호 변경·자격 거부)는 backoff 마커를
    써서 창 안의 재호출을 **네트워크 시도 없이** 즉시 실패시킨다(잠금 자가 연장 방지).

    멱등: 여러 번 호출해도 안전. ``login_fn``/``now`` 는 테스트 주입(무네트워크).
    """
    krx_id = settings.get("KRX_ID")
    krx_pw = settings.get("KRX_PW")
    if not krx_id or not krx_pw:
        raise KrxAuthError(
            "KRX_ID/KRX_PW not set — KRX MDC data (수급/공매도/시총) requires a "
            "data.krx.co.kr login session (anonymous access is gated).",
            code="",
        )
    now_utc = (now or datetime.now(UTC)).astimezone(UTC)

    active = _read_active_lockout(settings, now_utc)
    if active is not None:
        raise KrxAuthError(
            f"KRX login suppressed until {active.get('blocked_until_utc')} — last server code "
            f"{active.get('code')} ({active.get('message')}); owner action required "
            "(data.krx.co.kr 잠금 해제/비밀번호 갱신 후 마커 자동 만료 또는 파일 삭제)",
            code=str(active.get("code") or ""),
            attempted=False,
        )

    # pykrx internal auth API. import 는 함수 안(외부 라이브러리 격리 + 모듈로드 부작용 회피).
    # webio 모듈 로드 시 pykrx 가 os.getenv("KRX_ID") 자동 로그인을 시도하며 stdout 에 가짜 경고를
    # print 한다(우리 load_env 는 os.environ 을 안 건드림) → import 를 stdout 캡처 안에서 수행.
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        from pykrx.website.comm import auth as _krxauth
        from pykrx.website.comm import webio as _webio

    session_cls = _injected_session_class()
    session = session_cls(krx_id, krx_pw, login_fn or _mdc_login)
    try:
        with contextlib.redirect_stdout(buf):
            ok = session.refresh()
    except KrxAuthError:
        raise
    except Exception as exc:  # requests 전송 오류·pykrx 내부 변경 — 재시도로 풀릴 수 있어 backoff 없음
        raise KrxAuthError(f"KRX login transport error: {type(exc).__name__}", code="") from None

    if not ok:
        code, message = session.last_code, session.last_message
        blocked_until = now_utc + timedelta(hours=_backoff_hours(settings))
        write_json(_lockout_marker(settings), {
            "schema": "krx_auth_lockout.v1",
            "code": code,
            "message": message,
            "at_utc": now_utc.isoformat(),
            "blocked_until_utc": blocked_until.isoformat(),
        })
        log.error("krx_mdc_login_rejected", extra={
            "code": code, "server_message": message,
            "blocked_until_utc": blocked_until.isoformat(),
        })
        raise KrxAuthError(
            f"KRX login rejected by account state {code or '?'} ({message or 'no message'}) — "
            f"retries suppressed until {blocked_until.isoformat()}; owner action required",
            code=code,
        )

    marker = _lockout_marker(settings)
    if marker.exists():
        with contextlib.suppress(OSError):
            marker.unlink()
    _krxauth.set_auth_session(session)
    _webio.set_session(session)


__all__ = [
    "DEFAULT_LOCK_BACKOFF_HOURS",
    "LOGIN_LOCKED",
    "LOGIN_OK",
    "LOGIN_PW_CHANGE_REQUIRED",
    "KrxAuthError",
    "authenticate_krx",
]
