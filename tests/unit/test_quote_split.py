"""P2-6 quote-split — 시세 폴 전용 2번째 앱키 분리 (Option A).

Contract under test:
  - ``from_trader_quote_settings``: KIS_QUOTE_* 네임스페이스 opt-in 파서.
    미설정 → None(분리 OFF). 절반-설정 → KisConfigError(fail-closed).
    prod/paper 각각 해당 호스트 화이트리스트 강제. 반환 config는 계좌 필드가
    아예 없는 KisQuoteOnlyConfig(주문·잔고 구조적 불가).
  - ``build_quote_stack``: 자체 token manager(fingerprint 디스크 캐시)와 자체
    rate limiter(KIS_QUOTE_CALLS_PER_SEC)를 가진 스택. probe_auth=True면 부팅
    시점에 토큰을 발급(총체 실패 = KisAuthError 전파 → 호출부가 단일키 폴백).
  - ``build_observe_runtime(quote_stack=...)``: 스냅샷 피드 + KOSPI regime 피드가
    quote 클라이언트로 가고, 계좌 경로(client)는 주 키 유지. 미주입 = 기존과
    byte-동일(quote_client None, feed가 주 client).
  - ``build_order_runtime(quote_stack=...)``: indicators_factory가 quote 클라이언트를
    받는다(일봉 baseline도 quote-type 트래픽).
"""
from __future__ import annotations

import httpx
import pytest

from stockbot.app.runtime.live_boot import build_live_runtime, build_quote_stack
from stockbot.shared.kis.auth import KisAuthError
from stockbot.shared.kis.config import KisConfigError, from_trader_quote_settings
from stockbot.shared.utils.env_loader import Settings

PAPER_URL = "https://openapivts.koreainvestment.com:29443"
PROD_URL = "https://openapi.koreainvestment.com:9443"
NOW = "2026-06-12T00:00:00+00:00"
ACCT = "12345678"

QUOTE_KEYS = {
    "KIS_QUOTE_ENV": "prod",
    "KIS_QUOTE_BASE_URL": PROD_URL,
    "KIS_QUOTE_APP_KEY": "q" * 36,
    "KIS_QUOTE_APP_SECRET": "x" * 180,
}

# S4 E2: the ORDER runtime is LIVE-only (prod + ENABLE_TRADING + CONFIRM_LIVE_TRADING).
# Order-path tests below pass these MAIN overrides; observe/shadow tests keep the paper default.
_LIVE_MAIN = {
    "KIS_ENV": "prod", "KIS_BASE_URL": PROD_URL,
    "ENABLE_TRADING": "true", "CONFIRM_LIVE_TRADING": "YES_I_UNDERSTAND",
}


def _settings(tmp_path, **overrides):
    base = {
        "KIS_ENV": "paper", "KIS_BASE_URL": PAPER_URL,
        "KIS_APP_KEY": "k" * 36, "KIS_APP_SECRET": "s" * 180,
        "KIS_ACCOUNT_NO": ACCT, "KIS_ACCOUNT_PD": "01", "ENABLE_TRADING": "false",
        "DATA_STATE_DIR": str(tmp_path / "state"),
        "DATA_LEDGER_DIR": str(tmp_path / "logs"),
    }
    base.update(overrides)
    return Settings({k: v for k, v in base.items() if v is not None}, "test")


def _token_transport():
    def handler(request: httpx.Request) -> httpx.Response:
        if request.url.path == "/oauth2/tokenP":
            return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})
        return httpx.Response(404, json={"rt_cd": "1"})  # pragma: no cover

    return httpx.MockTransport(handler)


# --------------------------- config builder ---------------------------


def test_unset_namespace_returns_none(tmp_path):
    """KIS_QUOTE_APP_KEY 부재 = 분리 OFF — None을 돌려 현행 단일키 동작을 보존한다."""
    assert from_trader_quote_settings(_settings(tmp_path)) is None


def test_prod_quote_config_builds(tmp_path):
    cfg = from_trader_quote_settings(_settings(tmp_path, **QUOTE_KEYS))
    assert cfg is not None
    assert cfg.env == "prod"
    assert cfg.base_url == PROD_URL
    # 계좌 필드 자체가 없다(주문·잔고 구조적 불가) — dataclass 정의 기준의 구조 보장.
    assert not hasattr(cfg, "account_no")
    assert not hasattr(cfg, "enable_trading")


def test_paper_quote_config_builds(tmp_path):
    cfg = from_trader_quote_settings(_settings(
        tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "paper", "KIS_QUOTE_BASE_URL": PAPER_URL},
    ))
    assert cfg is not None and cfg.env == "paper"


def test_redacted_carries_no_secrets(tmp_path):
    cfg = from_trader_quote_settings(_settings(tmp_path, **QUOTE_KEYS))
    blob = repr(cfg) + str(cfg.redacted())
    assert "q" * 36 not in blob and "x" * 180 not in blob


@pytest.mark.parametrize("missing", ["KIS_QUOTE_APP_SECRET", "KIS_QUOTE_ENV", "KIS_QUOTE_BASE_URL"])
def test_half_configured_namespace_fails_closed(tmp_path, missing):
    """키가 있는데 ENV/URL/SECRET 누락 = 운영자 실수 → 조용한 폴백이 아니라 부팅 실패."""
    keys = {k: v for k, v in QUOTE_KEYS.items() if k != missing}
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(tmp_path, **keys))


def test_env_url_mismatch_fails_closed(tmp_path):
    # prod env + paper URL
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_BASE_URL": PAPER_URL},
        ))
    # paper env + prod URL
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "paper"},
        ))


def test_bad_env_value_fails_closed(tmp_path):
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, "KIS_QUOTE_ENV": "real"},
        ))


@pytest.mark.parametrize(
    "forbidden", ["KIS_QUOTE_ACCOUNT_NO", "KIS_QUOTE_ACCOUNT_PD", "KIS_QUOTE_ENABLE_TRADING"]
)
def test_account_vars_in_quote_namespace_fail_closed(tmp_path, forbidden):
    """quote 네임스페이스에 계좌/거래 변수 = 2번째 키를 거래 가능하게 만들려는 시도 → 부팅 거부.

    (Codex MAJOR-1: security.md의 '계좌 변수 fail-closed' 서술을 코드로 실현하는 구조 방화벽.)
    """
    with pytest.raises(KisConfigError):
        from_trader_quote_settings(_settings(
            tmp_path, **{**QUOTE_KEYS, forbidden: "12345678"},
        ))


# --------------------------- quote stack ---------------------------


def test_build_quote_stack_none_when_unset(tmp_path):
    with httpx.Client(transport=_token_transport()) as http:
        assert build_quote_stack(_settings(tmp_path), http=http) is None


def test_build_quote_stack_assembles_own_limiter_and_cache(tmp_path):
    s = _settings(tmp_path, **QUOTE_KEYS, KIS_QUOTE_CALLS_PER_SEC="10")
    with httpx.Client(transport=_token_transport()) as http:
        stack = build_quote_stack(s, http=http)
    assert stack is not None
    assert stack.rate_limiter.proactive_cap_enabled  # quote 전용 캡이 주 키와 독립으로 설정됨
    blob = str(stack.redacted())
    assert "q" * 36 not in blob


def test_build_quote_stack_probe_auth_issues_token(tmp_path):
    calls = []

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(request.url.path)
        return httpx.Response(200, json={"access_token": "t", "expires_in": 86400})

    with httpx.Client(transport=httpx.MockTransport(handler)) as http:
        stack = build_quote_stack(_settings(tmp_path, **QUOTE_KEYS), http=http, probe_auth=True)
    assert stack is not None
    assert any("token" in p for p in calls)  # 부팅 시점 발급 실증


def test_build_quote_stack_probe_auth_failure_raises(tmp_path):
    """총체 인증 실패는 KisAuthError로 전파 — 호출부(main)가 단일키 폴백을 결정한다."""

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(403, json={"msg_cd": "EGW00133"})

    with httpx.Client(transport=httpx.MockTransport(handler)) as http, pytest.raises(KisAuthError):
        build_quote_stack(_settings(tmp_path, **QUOTE_KEYS), http=http, probe_auth=True)


# --------------------------- observe/order wiring ---------------------------


def _live_runtime(tmp_path, settings):
    http = httpx.Client(transport=_token_transport())
    return build_live_runtime(settings, now_iso=NOW, nonce="ab12", http=http), http


def test_observe_runtime_without_stack_is_single_key(tmp_path):
    from stockbot.app.runtime.observe_loop import build_observe_runtime

    rt, http = _live_runtime(tmp_path, _settings(tmp_path))
    with http:
        obs = build_observe_runtime(rt)
    assert obs.quote_client is None
    assert obs.quote_rate_limiter is None
    assert obs.feed._client is obs.client  # 기존 단일키 동작 그대로


def test_observe_runtime_routes_feed_through_quote_client(tmp_path):
    from stockbot.app.runtime.observe_loop import build_observe_runtime

    s = _settings(tmp_path, **QUOTE_KEYS)
    rt, http = _live_runtime(tmp_path, s)
    with http:
        stack = build_quote_stack(s, http=rt.http)
        obs = build_observe_runtime(rt, enable_kospi_regime=True, quote_stack=stack)
    assert obs.quote_client is not None
    assert obs.quote_client is not obs.client
    # 스냅샷 피드(콜 볼륨 본체)와 KOSPI 지수 피드 = quote 키
    assert obs.feed._client is obs.quote_client
    assert obs.kospi_regime_feed._client is obs.quote_client
    # 계좌 경로는 주(paper) 키 유지
    assert obs.client.config.env == "paper"
    assert obs.quote_client.config.env == "prod"
    # 카운터/스로틀은 키별 독립
    assert obs.quote_rate_limiter is stack.rate_limiter
    assert obs.quote_rate_limiter is not rt.rate_limiter


def test_order_runtime_indicators_factory_gets_quote_client(tmp_path):
    from stockbot.app.runtime.order_loop import build_order_runtime

    s = _settings(tmp_path, **QUOTE_KEYS, **_LIVE_MAIN)
    rt, http = _live_runtime(tmp_path, s)
    seen = []

    def factory(client):
        seen.append(client)

        class _Null:
            def rvol(self, *a, **k):  # pragma: no cover - shape only
                return None

            def atr(self, *a, **k):  # pragma: no cover - shape only
                return None

        return _Null()

    with http:
        stack = build_quote_stack(s, http=rt.http)
        ort = build_order_runtime(rt, indicators_factory=factory, quote_stack=stack)
    assert seen and seen[0] is ort.observe.quote_client
    # 주문 클라이언트는 여전히 주(prod) 계좌 config로만 구성된다(quote-split 키 불개입).
    assert ort.observe.client.config.env == "prod"


def test_quote_auth_death_degrades_to_none_snapshot_not_crash(tmp_path):
    """장중 quote 키 인증 사망 = 스냅샷 None(fail-soft)이어야 한다 — 루프 크래시 금지.

    (Codex CRITICAL: transport의 토큰 재발급이 query() 안에서 일어나고 KisDataFeed는
    KisApiError만 잡으므로, 래퍼가 KisAuthError를 KisApiError로 강등하지 않으면 비필수
    quote 키의 죽음이 order_tick까지 전파돼 합성스톱 보호 루프를 정지시킨다.)
    """
    from stockbot.app.runtime.observe_loop import AuthFailSoftQuoteClient
    from stockbot.markets.kr.feed.kis_feed import KisDataFeed

    class _DeadAuthClient:
        class _Cfg:
            class _Tr:
                price = "FHKST01010100"
                orderbook = "FHKST01010200"

            tr_ids = _Tr()

        config = _Cfg()

        def query(self, **kw):
            raise KisAuthError("token issuance refused (secret revoked)")

    feed = KisDataFeed(AuthFailSoftQuoteClient(_DeadAuthClient()), with_depth=False)
    assert feed.get_snapshot("005930") is None  # 전파 없이 transient-gap 시멘틱으로 강등


def test_order_client_always_uses_main_paper_config(tmp_path):
    """주문 클라이언트는 quote-split 여부와 무관하게 주(prod) 계좌 config로만 구성된다."""
    from stockbot.app.runtime.order_loop import build_order_runtime

    s = _settings(tmp_path, **QUOTE_KEYS, **_LIVE_MAIN)
    rt, http = _live_runtime(tmp_path, s)
    with http:
        stack = build_quote_stack(s, http=rt.http)
        ort = build_order_runtime(rt, quote_stack=stack)
    assert ort.order_client._config is rt.config  # 주문 경로 = 주 키/계좌, quote config 불개입
    assert ort.order_client._config.env == "prod"


def test_order_runtime_without_stack_factory_gets_main_client(tmp_path):
    from stockbot.app.runtime.order_loop import build_order_runtime

    s = _settings(tmp_path, **_LIVE_MAIN)
    rt, http = _live_runtime(tmp_path, s)
    seen = []

    def factory(client):
        seen.append(client)

        class _Null:
            def rvol(self, *a, **k):  # pragma: no cover - shape only
                return None

            def atr(self, *a, **k):  # pragma: no cover - shape only
                return None

        return _Null()

    with http:
        ort = build_order_runtime(rt, indicators_factory=factory)
    assert seen and seen[0] is ort.observe.client
