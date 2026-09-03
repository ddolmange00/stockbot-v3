"""krx_session — KRX 인증 세션 주입 + 진단 해상도 + 계정 상태 서킷 브레이커 (2026-09-03 수리).

실사고: 8/30 이후 100% 실패의 정체가 서버 코드 CD007(패스워드 오류수 잠금)이었는데 pykrx 가 코드를
불리언으로 접어 넉 달간 "자격 거부 or 플로우 변경"으로만 보였고, 러너가 슬롯마다 재시도해 잠금을 스스로
연장했다. 여기서 잠그는 것: ①서버 코드·메시지가 예외에 실린다(비밀은 절대 없음) ②계정 상태 코드면
backoff 마커가 써지고 창 안의 재호출은 login_fn 을 호출하지 않는다 ③창 만료·성공 로그인이 마커를 푼다
④전송/비-JSON 오류는 backoff 하지 않는다 ⑤만료 재로그인이 주입 자격증명으로 동작한다.
네트워크 0 — fake pykrx 체인 + login_fn 주입.
"""
from __future__ import annotations

import sys
import types
from datetime import UTC, datetime, timedelta

import pytest
from trade.observe.providers.krx_session import (
    LOGIN_LOCKED,
    LOGIN_OK,
    KrxAuthError,
    authenticate_krx,
)
from trade.shared.paths import krx_auth_lockout_path
from trade.shared.utils.atomic_json import read_json_or_none

_NOW = datetime(2026, 9, 3, 1, 0, tzinfo=UTC)


class _FakeKRXSession:
    """pykrx KRXSession 대역 — dataclass 필드만 흉내(서브클래스가 super().__init__() 호출)."""

    def __init__(self) -> None:
        self.session = _FakeRequestsSession()
        self.login_time = 0.0
        self.expiry_time = 0.0
        self.is_authenticated = False
        self.cookies: dict = {}


class _FakeRequestsSession:
    def __init__(self) -> None:
        self.cookies: list = []

    def close(self) -> None:
        pass


def _install_fake_pykrx(monkeypatch):
    installed: dict = {}
    fake_auth = types.ModuleType("pykrx.website.comm.auth")
    fake_auth.KRXSession = _FakeKRXSession
    fake_auth.set_auth_session = lambda s: installed.__setitem__("auth", s)
    fake_webio = types.ModuleType("pykrx.website.comm.webio")
    fake_webio.set_session = lambda s: installed.__setitem__("webio", s)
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
    # requests.Session 을 서브클래스 refresh 가 새로 만든다 → 무네트워크 대역.
    import requests

    monkeypatch.setattr(requests, "Session", _FakeRequestsSession)
    # 세션 클래스 캐시가 다른 테스트의 fake 를 물고 있지 않도록 비운다.
    from trade.observe.providers import krx_session as mod

    monkeypatch.setattr(mod, "_session_cls_cache", {})
    return installed


def _settings(tmp_path, **extra):
    return {"KRX_ID": "myid", "KRX_PW": "mypw", "DATA_STATE_DIR": str(tmp_path), **extra}


def test_missing_creds_raises_without_stdout(capsys, tmp_path):
    with pytest.raises(KrxAuthError) as ei:
        authenticate_krx({"KRX_ID": "", "KRX_PW": "", "DATA_STATE_DIR": str(tmp_path)})
    assert ei.value.code == ""
    assert capsys.readouterr().out == ""


def test_success_installs_session_and_clears_marker(monkeypatch, capsys, tmp_path):
    installed = _install_fake_pykrx(monkeypatch)
    marker = krx_auth_lockout_path(tmp_path)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_text('{"blocked_until_utc": "2020-01-01T00:00:00+00:00", "code": "CD007"}', encoding="utf-8")
    calls: list = []

    def _login(session, uid, pw):
        calls.append((uid, pw))
        print(f"로그인 ID: {uid}")  # 옛 pykrx 노이즈와 동형 — 캡처돼야 한다
        return LOGIN_OK, ""

    authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW)
    assert calls == [("myid", "mypw")]
    assert installed["auth"] is installed["webio"]
    assert installed["auth"].is_authenticated is True
    assert not marker.exists()  # 만료된 옛 마커는 성공 로그인이 지운다
    assert capsys.readouterr().out == ""


def test_account_state_code_surfaces_and_writes_backoff(monkeypatch, tmp_path):
    _install_fake_pykrx(monkeypatch)
    calls: list = []

    def _login(session, uid, pw):
        calls.append(1)
        return LOGIN_LOCKED, "패스워드 오류수에 의한 잠금"

    with pytest.raises(KrxAuthError) as ei:
        authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW)
    msg = str(ei.value)
    assert ei.value.code == "CD007" and ei.value.attempted is True
    assert "CD007" in msg and "패스워드 오류수에 의한 잠금" in msg
    assert "myid" not in msg and "mypw" not in msg
    doc = read_json_or_none(krx_auth_lockout_path(tmp_path))
    assert doc["code"] == "CD007"
    assert doc["blocked_until_utc"] == (_NOW + timedelta(hours=12)).isoformat()
    assert "myid" not in doc.values() and "mypw" not in str(doc)

    # 창 안 재호출 = 네트워크 시도 0(login_fn 미호출) + attempted=False.
    with pytest.raises(KrxAuthError) as ei2:
        authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW + timedelta(hours=1))
    assert calls == [1]
    assert ei2.value.attempted is False and ei2.value.code == "CD007"
    assert "suppressed" in str(ei2.value)

    # 창 만료 후 = 다시 1회 시도 허용.
    with pytest.raises(KrxAuthError):
        authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW + timedelta(hours=13))
    assert calls == [1, 1]


def test_backoff_hours_env_override(monkeypatch, tmp_path):
    _install_fake_pykrx(monkeypatch)
    with pytest.raises(KrxAuthError):
        authenticate_krx(_settings(tmp_path, KRX_AUTH_LOCK_BACKOFF_HOURS="2"),
                         login_fn=lambda s, u, p: ("CD003", "자격 거부"), now=_NOW)
    doc = read_json_or_none(krx_auth_lockout_path(tmp_path))
    assert doc["blocked_until_utc"] == (_NOW + timedelta(hours=2)).isoformat()


def test_transport_error_does_not_backoff(monkeypatch, tmp_path):
    _install_fake_pykrx(monkeypatch)

    def _login(session, uid, pw):
        raise ConnectionError("boom")

    with pytest.raises(KrxAuthError) as ei:
        authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW)
    assert "transport" in str(ei.value) and ei.value.code == ""
    assert not krx_auth_lockout_path(tmp_path).exists()

    # 비-JSON(플로우 변경 의심) 도 backoff 대상이 아니다 — 코드 없는 KrxAuthError 그대로 전파.
    def _login_nonjson(session, uid, pw):
        raise KrxAuthError("KRX login returned non-JSON (HTTP 200, 0 bytes)", code="")

    with pytest.raises(KrxAuthError) as ei2:
        authenticate_krx(_settings(tmp_path), login_fn=_login_nonjson, now=_NOW)
    assert "non-JSON" in str(ei2.value)
    assert not krx_auth_lockout_path(tmp_path).exists()


def test_corrupt_marker_does_not_block(monkeypatch, tmp_path):
    _install_fake_pykrx(monkeypatch)
    marker = krx_auth_lockout_path(tmp_path)
    marker.parent.mkdir(parents=True, exist_ok=True)
    marker.write_text("{not json", encoding="utf-8")
    calls: list = []
    authenticate_krx(_settings(tmp_path), login_fn=lambda s, u, p: (calls.append(1), (LOGIN_OK, ""))[1],
                     now=_NOW)
    assert calls == [1]


def test_expiry_relogin_uses_injected_credentials(monkeypatch, tmp_path):
    # pykrx get_auth_session 은 만료 시 refresh(os.getenv(...)=None, None) 을 부른다 →
    # 주입 자격증명으로 재로그인해야 한다(옛 구조: 영구 None → 익명 폴백).
    installed = _install_fake_pykrx(monkeypatch)
    calls: list = []

    def _login(session, uid, pw):
        calls.append((uid, pw))
        return LOGIN_OK, ""

    authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW)
    sess = installed["auth"]
    assert sess.refresh(None, None) is True
    assert calls == [("myid", "mypw"), ("myid", "mypw")]


def test_real_pykrx_subclass_instantiates_without_network(monkeypatch, capsys, tmp_path):
    # 실 pykrx KRXSession(dataclass) 위에서 주입 서브클래스가 성립하는지 — fake 가 아니라 실물 계약.
    # pykrx webio 는 import 시 os.getenv 자동로그인 노이즈를 print 한다 → 캡처돼야 한다(네트워크 0:
    # 자격증명 부재로 build_krx_session 이 즉시 None).
    import importlib.util

    if importlib.util.find_spec("pykrx") is None:  # importorskip 은 패키지를 실제 import 해 노이즈를 찍는다
        pytest.skip("pykrx not installed")
    monkeypatch.delenv("KRX_ID", raising=False)
    monkeypatch.delenv("KRX_PW", raising=False)
    from trade.observe.providers import krx_session as mod

    monkeypatch.setattr(mod, "_session_cls_cache", {})
    calls: list = []

    def _login(session, uid, pw):
        calls.append(type(session).__name__)
        return LOGIN_OK, ""

    authenticate_krx(_settings(tmp_path), login_fn=_login, now=_NOW)
    assert calls == ["Session"]  # requests.Session 실물이 refresh 에서 새로 만들어졌다
    from pykrx.website.comm import auth as real_auth

    sess = real_auth.get_auth_session()
    assert sess is not None and sess.is_authenticated is True
    assert sess.is_valid() is True  # 1h 만료 창 안
    assert capsys.readouterr().out == ""
    real_auth.set_auth_session(None)
