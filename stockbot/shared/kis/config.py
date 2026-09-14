"""KIS broker configuration + TR_ID map (S4-6c2 — shadow|live two-mode).

Resolves the immutable connection facts (base URL, credentials, account) and the
KIS transaction-id (TR_ID) table from a loaded Settings object. This is the one
place that maps a logical operation ("buy", "balance") to a KIS TR_ID, so the
rest of the broker never hardcodes those codes.

TWO TRADING MODES (feedback-two-trading-modes / S4 E2): the KIS "paper" mock-account
submission path is RETIRED — an order client can only be built for a PROD (real
account) config, and only when ENABLE_TRADING and CONFIRM_LIVE_TRADING are both set
(see KisOrderClient._assert_can_trade). ``from_settings`` therefore builds BOTH a
paper config (env="paper" — read-only shadow: quotes/balance, NO order client) and a
prod config (env="prod" — live-order-capable, still jammed unless the two flags flip).
A paper config can never build an order client (the gate refuses env!="prod").

⚠️ PROD_TR_IDS PROVENANCE (principle A — NOT live-confirmed): the prod trading TR_IDs
are derived from the paper table by the KIS-documented first-char convention (paper
V-prefix -> prod T-prefix, identical numeric suffix), which the V2 api_catalog confirms
holds for every trading endpoint (e.g. balance VTTC8434R<->TTTC8434R). No real prod order
has been placed, so — exactly like the request/response field shapes in kis_order_client —
these MUST be re-confirmed by a live probe before live ignition (owner-gated). The quote
TR_IDs (FH*) are shared paper/prod (catalog-confirmed).

No secrets are ever logged or put in __repr__-able audit dicts (see redacted()).
"""
from __future__ import annotations

from dataclasses import dataclass

from stockbot.shared.utils.env_loader import KIS_PAPER_URLS, KIS_PROD_URLS, Settings

# KIS paper (모의투자) base hosts — canonical SSOT = env_loader.KIS_PAPER_URLS
# (리터럴 재선언 금지, audit 2026-06-10 MINOR 드리프트 차단). membership 체크만이라 순서 무관.
_PAPER_HOSTS = KIS_PAPER_URLS


class KisConfigError(Exception):
    """Raised when KIS configuration is missing, inconsistent, or non-paper."""


@dataclass(frozen=True)
class TrIds:
    """KIS transaction-id table for one environment.

    Only the read/query ids are needed by 5D-1 (no order submission yet); the
    order ids are included because they are env-specific facts that belong with
    the rest of the table, but the 5D-1 client never sends them.
    """

    price: str          # inquire-price (현재가)
    orderbook: str       # inquire-asking-price (호가)
    balance: str         # inquire-balance (주식잔고)
    daily_chart: str     # inquire-daily-itemchartprice (일봉 OHLCV — ATR/RVOL baseline)
    minute_chart: str    # inquire-time-itemchartprice (분봉 OHLCV — forward verdict / ORB·VWAP)
    daily_minute_chart: str  # inquire-time-dailychartprice (일자지정 분봉 — 과거 세션 심도)
    index_chart: str     # inquire-daily-indexchartprice (지수 일봉 — KOSPI regime / kospi_trend_ok)
    daily_ccld: str      # inquire-daily-ccld (체결/미체결)
    order_buy: str       # order-cash buy
    order_sell: str      # order-cash sell
    order_rvsecncl: str  # order-rvsecncl (정정/취소)


# Paper (모의투자) TR_IDs. Source: V2 KIS api_catalog + KIS docs (mapped by Code
# Mapper from /Users/ljm/STOCKBOT_V2/docs/kis_api_reference/api_catalog.csv).
# Quote TR_IDs (FH*) are shared paper/prod; trading TR_IDs are V-prefixed in paper.
PAPER_TR_IDS = TrIds(
    price="FHKST01010100",
    orderbook="FHKST01010200",
    balance="VTTC8434R",
    daily_chart="FHKST03010100",
    minute_chart="FHKST03010200",
    # 일자지정 분봉. 당일분봉 TR(FHKST03010200)은 최근 거래일 세션만 주므로(공식 명세
    # "전일자 분봉 미제공") 과거 세션 심도는 이 TR 이 유일한 경로다. 2026-08-02 read-only
    # probe 로 라이브 확정(1콜 120행·NEWEST-FIRST·요청일 지정), 2026-08-17 재확인.
    daily_minute_chart="FHKST03010230",
    index_chart="FHKUP03500100",  # 2026-06-03 paper probe 라이브 확정(KOSPI 0001 rt_cd=0)
    daily_ccld="VTTC0081R",
    order_buy="VTTC0802U",
    order_sell="VTTC0801U",
    order_rvsecncl="VTTC0013U",
)


# Prod (실전투자) TR_IDs = paper table with the V->T first-char swap (see module
# docstring PROD_TR_IDS PROVENANCE). Quote ids (FH*) are shared paper/prod so they
# are carried over verbatim; the account/trading ids flip prefix. ⚠️ live-probe
# required before ignition — no real prod order has confirmed these codes.
PROD_TR_IDS = TrIds(
    price=PAPER_TR_IDS.price,
    orderbook=PAPER_TR_IDS.orderbook,
    balance="TTTC8434R",       # inquire-balance (V2 catalog: VTTC8434R<->TTTC8434R, exact pair)
    daily_chart=PAPER_TR_IDS.daily_chart,
    minute_chart=PAPER_TR_IDS.minute_chart,
    daily_minute_chart=PAPER_TR_IDS.daily_minute_chart,
    index_chart=PAPER_TR_IDS.index_chart,
    daily_ccld="TTTC0081R",    # inquire-daily-ccld (official KIS domestic-stock sample)
    order_buy="TTTC0802U",     # order-cash buy (V->T convention)
    order_sell="TTTC0801U",    # order-cash sell (V->T convention)
    order_rvsecncl="TTTC0013U",  # order-rvsecncl (official KIS domestic-stock sample)
)


@dataclass(frozen=True, repr=False)
class KisConfig:
    """Immutable KIS connection facts for one paper run. Holds secrets — never log.

    repr=False + a redacted __repr__ make secret leakage structural, not advisory:
    the default dataclass repr would print app_key/app_secret verbatim, so any
    f-string, logger.exception, assert, or crash traceback that captured a
    KisConfig would write the OAuth credentials to disk. The redacted repr closes
    that vector for every caller without relying on discipline (Risk Reviewer
    MAJOR-1).
    """

    env: str           # "paper" (read-only shadow) | "prod" (live-order-capable)
    base_url: str
    app_key: str
    app_secret: str
    account_no: str    # CANO (8-digit account front)
    account_pd: str    # ACNT_PRDT_CD (product code, e.g. "01")
    tr_ids: TrIds
    enable_trading: bool
    # CONFIRM_LIVE_TRADING == "YES_I_UNDERSTAND" (the second live gate). Defaults False
    # so any construction that forgets it fails CLOSED at the order gate (fail-safe).
    confirm_live: bool = False

    def __repr__(self) -> str:
        return f"KisConfig({self.redacted()})"

    def redacted(self) -> dict[str, object]:
        """Secret-free view safe for audit logs / boot summary."""
        return {
            "env": self.env,
            "base_url": self.base_url,
            "account_no_tail": self.account_no[-2:] if len(self.account_no) >= 2 else "??",
            "account_pd": self.account_pd,
            "enable_trading": self.enable_trading,
            "confirm_live": self.confirm_live,
            "app_key_len": len(self.app_key),
        }


def from_settings(settings: Settings) -> KisConfig:
    """Build a KisConfig from a loaded trader env (paper=shadow read-only | prod=live).

    Assumes TraderEnvGuard.check() has already run (env/url base consistency, and
    prod+ENABLE_TRADING -> CONFIRM_LIVE_TRADING). This resolves the env-specific
    TR_ID table and records the two live gate flags (enable_trading + confirm_live)
    for KisOrderClient's gate. Fail-closed on anything but a clean paper|prod env.

    NOTE: a paper config is read-only (shadow) — building an order client from it is
    structurally refused by the gate (env!="prod"). Only a prod config can trade, and
    only when both flags are set.
    """
    env = settings.get("KIS_ENV", "").strip().lower()
    if env not in ("paper", "prod"):
        raise KisConfigError(
            f"KIS_ENV must be 'paper' (shadow) or 'prod' (live); got {env!r}"
        )

    base_url = settings.get("KIS_BASE_URL", "").rstrip("/")
    allowed_hosts = KIS_PROD_URLS if env == "prod" else _PAPER_HOSTS
    if base_url not in allowed_hosts:
        raise KisConfigError(
            f"KIS_ENV={env} requires a matching {env} base URL; got {base_url!r}"
        )

    try:
        app_key = settings.require("KIS_APP_KEY")
        app_secret = settings.require("KIS_APP_SECRET")
        account_no = settings.require("KIS_ACCOUNT_NO")
    except Exception as exc:  # EnvLoadError — re-raise as config error w/o leaking value
        raise KisConfigError(f"missing required KIS credential: {exc}") from exc

    account_pd = settings.get("KIS_ACCOUNT_PD", "01") or "01"

    # The two live gates (recorded here, enforced by KisOrderClient._assert_can_trade):
    # a paper/shadow run is read-only regardless of these; only a prod config with BOTH
    # flags can build an order client.
    enable_trading = settings.get_bool("ENABLE_TRADING")
    confirm_live = settings.get("CONFIRM_LIVE_TRADING", "") == "YES_I_UNDERSTAND"

    return KisConfig(
        env=env,
        base_url=base_url,
        app_key=app_key,
        app_secret=app_secret,
        account_no=account_no,
        account_pd=account_pd,
        tr_ids=PROD_TR_IDS if env == "prod" else PAPER_TR_IDS,
        enable_trading=enable_trading,
        confirm_live=confirm_live,
    )


@dataclass(frozen=True, repr=False)
class KisQuoteOnlyConfig:
    """Account-less read-only KIS config for live quotes (SCAN-4/6).

    Live KIS quotes (price/orderbook/minute) with NO account — this config has no
    account_no field at all, so balance/order is structurally impossible on a quote
    stack. It carries ONLY what query()/auth/transport
    read (base_url, app_key, app_secret, tr_ids): no account_no, no enable_trading.

    It is structurally usable wherever KisReadOnlyClient.query()/KisTokenManager/
    KisTransport read the config (those touch only base_url/app_key/app_secret/tr_ids).
    The balance methods (which read account_no) are never called on a quote stack and
    would AttributeError loudly if they were — there is no silent account fallback.

    repr=False + a redacted __repr__ keep app_key/app_secret out of logs/tracebacks
    (same secret discipline as KisConfig).
    """

    env: str           # "paper" (SCAN-6) | "prod" (P2-6 trader quote-split, account-less)
    base_url: str
    app_key: str
    app_secret: str
    tr_ids: TrIds

    def __repr__(self) -> str:
        return f"KisQuoteOnlyConfig({self.redacted()})"

    def redacted(self) -> dict[str, object]:
        """Secret-free view safe for audit logs / boot summary."""
        return {
            "env": self.env,
            "base_url": self.base_url,
            "app_key_len": len(self.app_key),
            "quote_only": True,
        }


def from_quote_settings(settings: Settings) -> KisQuoteOnlyConfig:
    """Build an account-less paper quote config. Fail-closed on prod / account / missing.

    Reads KIS_APP_KEY/SECRET + a paper base URL; refuses KIS_ACCOUNT_NO (structural firewall
    below). Reuses PAPER_TR_IDS — the order TR_IDs in that table are
    inert here (no order client, no account to act on); only the quote ids are used.
    """
    env = settings.get("KIS_ENV", "").strip().lower()
    if env != "paper":
        raise KisConfigError(
            f"quote-only KIS config is paper-only; KIS_ENV={env!r} refused"
        )

    # Structural firewall (defense-in-depth): refuse to build a quote
    # config from account-bearing or trading-enabled settings, even for a direct caller that
    # bypassed the process boot guard. The config is already account-less (no account_no field),
    # but rejecting loudly here — rather than silently dropping an account the operator clearly
    # did not intend on a read-only path — keeps the read-only boundary a property of the config
    # builder itself, not only of the entrypoint guard.
    if "KIS_ACCOUNT_NO" in settings:
        raise KisConfigError(
            "quote-only KIS config must not carry KIS_ACCOUNT_NO (CANO unlocks "
            "inquire-balance/order-cash); the scanner path is read-only"
        )
    if settings.get_bool("ENABLE_TRADING"):
        raise KisConfigError(
            "quote-only KIS config must not have ENABLE_TRADING=true (read-only scanner)"
        )

    base_url = settings.get("KIS_BASE_URL", "").rstrip("/")
    if base_url not in _PAPER_HOSTS:
        raise KisConfigError(
            f"KIS_ENV=paper requires a paper base URL; got {base_url!r}"
        )

    try:
        app_key = settings.require("KIS_APP_KEY")
        app_secret = settings.require("KIS_APP_SECRET")
    except Exception as exc:  # EnvLoadError — re-raise w/o leaking the value
        raise KisConfigError(f"missing required KIS credential: {exc}") from exc

    return KisQuoteOnlyConfig(
        env="paper",
        base_url=base_url,
        app_key=app_key,
        app_secret=app_secret,
        tr_ids=PAPER_TR_IDS,
    )


def from_trader_quote_settings(settings: Settings) -> KisQuoteOnlyConfig | None:
    """Optional SECOND quote-only credential for the trader process (P2-6 Option A).

    대표님 결정(2026-06-12): observe/order의 "시세 폴"만 별도 appkey로 분리해 단일 appkey
    rate-limit 합산을 해소한다. 계좌/주문/잔고 콜은 계속 주(paper) 키 — 모의 주문은 모의
    키로만 가능하고, 이 config에는 계좌 필드 자체가 없어(주문·잔고 구조적 불가) 분리가
    안전 방향으로만 작동한다.

    Reads the ``KIS_QUOTE_*`` namespace (deliberately disjoint from ``KIS_*`` so the
    TraderEnvGuard's env/base-URL consistency checks on the MAIN credential are untouched):

    - ``KIS_QUOTE_APP_KEY`` absent/blank -> ``None`` (opt-in seam; caller keeps today's
      single-key behaviour).
    - present -> ``KIS_QUOTE_APP_SECRET``, ``KIS_QUOTE_ENV`` ("paper"|"prod") and
      ``KIS_QUOTE_BASE_URL`` (must match the env's host whitelist) become REQUIRED,
      fail-closed — a half-configured split is an operator error worth a loud boot
      failure, not a silent fallback.

    prod is allowed HERE (unlike :func:`from_quote_settings`) because this config is
    account-less by construction: quote TR_IDs (FH*) are shared paper/prod (see the
    TR table note above); the V-prefixed paper order TR_IDs in the reused table are
    inert on a quote stack (no order client is ever built from this config — building
    one would require account fields this dataclass does not have).
    """
    app_key = settings.get("KIS_QUOTE_APP_KEY", "").strip()
    if not app_key:
        return None  # opt-in seam: split not configured

    # Structural firewall (from_quote_settings 동형, Codex MAJOR-1): the quote namespace is
    # quote-ONLY — an account/trading variable in it means the operator is trying to make the
    # second credential tradable, which this split must never allow. Fail loudly at boot.
    for forbidden in (
        "KIS_QUOTE_ACCOUNT_NO", "KIS_QUOTE_ACCOUNT_PD", "KIS_QUOTE_ENABLE_TRADING",
        # KIS 원문 필드명 변형도 차단(Codex MINOR hardening — 현재 소비자 없으나 명명 혼동 방지)
        "KIS_QUOTE_CANO", "KIS_QUOTE_ACNT_PRDT_CD",
    ):
        if forbidden in settings:
            raise KisConfigError(
                f"the KIS_QUOTE_* namespace is quote-only; {forbidden} must not be set "
                "(the second credential can never carry an account or trading capability)"
            )

    env = settings.get("KIS_QUOTE_ENV", "").strip().lower()
    if env not in ("paper", "prod"):
        raise KisConfigError(
            f"KIS_QUOTE_ENV must be 'paper' or 'prod' when KIS_QUOTE_APP_KEY is set; got {env!r}"
        )

    base_url = settings.get("KIS_QUOTE_BASE_URL", "").rstrip("/")
    allowed = KIS_PROD_URLS if env == "prod" else KIS_PAPER_URLS
    if base_url not in allowed:
        raise KisConfigError(
            f"KIS_QUOTE_ENV={env} requires a matching {env} base URL; got {base_url!r}"
        )

    app_secret = settings.get("KIS_QUOTE_APP_SECRET", "").strip()
    if not app_secret:
        raise KisConfigError(
            "KIS_QUOTE_APP_SECRET is required when KIS_QUOTE_APP_KEY is set"
        )

    return KisQuoteOnlyConfig(
        env=env,
        base_url=base_url,
        app_key=app_key,
        app_secret=app_secret,
        tr_ids=PAPER_TR_IDS,  # quote ids shared paper/prod; order ids inert (no order client here)
    )
