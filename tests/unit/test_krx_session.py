"""krx_session — KRX 인증 세션 주입 + pykrx stdout 노이즈/자격증명 억제.

pykrx 는 stdout 으로 (1) webio 모듈 로드 시 os.getenv 자동로그인 실패 노이즈
("KRX_ID 또는 KRX_PW 환경 변수가 설정되지 않았습니다") (2) 로그인 시 로그인 ID 를 print 한다.
authenticate_krx 는 IMPORT 와 login 을 모두 redirect_stdout 으로 감싸 둘 다 삼켜야 한다
(운영 로그 정직성 + security.md 자격증명 비노출). 네트워크 0 — fake pykrx 체인 주입.
"""
from __future__ import annotations

import sys
import types

import pytest

from v3_discord.scanner.datasources.krx_session import KrxAuthError, authenticate_krx


def test_missing_creds_raises_without_stdout(capsys):
    # 자격증명 부재 → KrxAuthError. pykrx import 전 early-return 이라 stdout 누출 0.
    with pytest.raises(KrxAuthError):
        authenticate_krx({"KRX_ID": "", "KRX_PW": ""})
    assert capsys.readouterr().out == ""


def _install_fake_pykrx(monkeypatch, *, on_build):
    """authenticate_krx 의 `from pykrx.website.comm import auth/webio` 가 fake 로 resolve 되도록
    pykrx 패키지 체인을 sys.modules 에 주입. on_build = build_krx_session 동작(세션 반환)."""
    fake_auth = types.ModuleType("pykrx.website.comm.auth")
    fake_auth.build_krx_session = on_build
    fake_auth.set_auth_session = lambda s: None
    fake_webio = types.ModuleType("pykrx.website.comm.webio")
    fake_webio.set_session = lambda s: None
    comm = types.ModuleType("pykrx.website.comm")
    comm.auth = fake_auth
    comm.webio = fake_webio
    for name, mod in [
        ("pykrx", types.ModuleType("pykrx")),
        ("pykrx.website", types.ModuleType("pykrx.website")),
        ("pykrx.website.comm", comm),
        ("pykrx.website.comm.auth", fake_auth),
        ("pykrx.website.comm.webio", fake_webio),
    ]:
        monkeypatch.setitem(sys.modules, name, mod)


def test_authenticate_captures_pykrx_stdout(monkeypatch, capsys):
    # 성공 경로: build_krx_session 이 stdout 으로 로그인 ID 를 출력해도 redirect_stdout 가
    # 전부 캡처 → 자격증명/노이즈가 운영 로그로 단 한 줄도 새지 않는다.
    class _Sess:
        is_authenticated = True

    def _build(login_id, login_pw):
        print(f"로그인 ID: {login_id}")  # pykrx 가 ID 를 stdout 에 출력
        return _Sess()

    _install_fake_pykrx(monkeypatch, on_build=_build)
    authenticate_krx({"KRX_ID": "myid", "KRX_PW": "mypw"})  # 성공 → 예외 없음
    out = capsys.readouterr().out
    assert out == ""  # ID·노이즈 전부 캡처 — stdout 누출 0
    assert "myid" not in out


def test_authenticate_rejects_unauthenticated_session(monkeypatch, capsys):
    # 세션이 is_authenticated=False 면 KrxAuthError(비밀 미포함) + stdout 누출 0.
    class _Sess:
        is_authenticated = False

    _install_fake_pykrx(monkeypatch, on_build=lambda login_id, login_pw: _Sess())
    with pytest.raises(KrxAuthError) as ei:
        authenticate_krx({"KRX_ID": "myid", "KRX_PW": "mypw"})
    assert "myid" not in str(ei.value)
    assert capsys.readouterr().out == ""
