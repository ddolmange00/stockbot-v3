"""KIS broker configuration + TR_ID map (Phase 5D, paper-only).

Resolves the immutable connection facts (base URL, credentials, account) and the
KIS transaction-id (TR_ID) table from a loaded Settings object. This is the one
place that maps a logical operation ("buy", "balance") to a KIS TR_ID, so the
rest of the broker never hardcodes those codes.

FAIL-CLOSED on anything but paper. KIS_ENV=prod is rejected here regardless of
TraderEnvGuard, because live trading is gated to Phase 6 (CLAUDE.md / security
rules). The prod TR_IDs are intentionally NOT enumerated — adding them before a
prod boot path exists would be dead, untested code that could be wired by
accident. Phase 6 extends this module with the prod table behind its own guard.

No secrets are ever logged or put in __repr__-able audit dicts (see redacted()).
"""
from __future__ import annotations

from dataclasses import dataclass

from engine.shared.utils.env_loader import KIS_PAPER_URLS, KIS_PROD_URLS, Settings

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
    index_chart="FHKUP03500100",  # 2026-06-03 paper probe 라이브 확정(KOSPI 0001 rt_cd=0)
    daily_ccld="VTTC8001R",
    order_buy="VTTC0802U",
    order_sell="VTTC0801U",
    order_rvsecncl="VTTC0803U",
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

    env: str           # always "paper" in 5D
    base_url: str
    app_key: str
    app_secret: str
    account_no: str    # CANO (8-digit account front)
    account_pd: str    # ACNT_PRDT_CD (product code, e.g. "01")
    tr_ids: TrIds
    enable_trading: bool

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
            "app_key_len": len(self.app_key),
        }


def from_settings(settings: Settings) -> KisConfig:
    """Build a paper KisConfig from a loaded trader env. Fail-closed on prod/missing.

    Assumes TraderEnvGuard.check() has already run (env/url base consistency);
    this adds the 5D paper-only constraint and resolves the TR_ID table.
    """
    env = settings.get("KIS_ENV", "").strip().lower()
    if env != "paper":
        raise KisConfigError(
            f"5D KIS broker is paper-only; KIS_ENV={env!r} refused (live trading is Phase 6)"
        )

    base_url = settings.get("KIS_BASE_URL", "").rstrip("/")
    if base_url not in _PAPER_HOSTS:
        raise KisConfigError(
            f"KIS_ENV=paper requires a paper base URL; got {base_url!r}"
        )

    try:
        app_key = settings.require("KIS_APP_KEY")
        app_secret = settings.require("KIS_APP_SECRET")
        account_no = settings.require("KIS_ACCOUNT_NO")
    except Exception as exc:  # EnvLoadError — re-raise as config error w/o leaking value
        raise KisConfigError(f"missing required KIS credential: {exc}") from exc

    account_pd = settings.get("KIS_ACCOUNT_PD", "01") or "01"

    # 5D-1 stays read-only even if the env permits trading; the order-submission
    # path is 5D-2 and is gated separately. We record the flag for that gate.
    enable_trading = settings.get_bool("ENABLE_TRADING")

    return KisConfig(
        env="paper",
        base_url=base_url,
        app_key=app_key,
        app_secret=app_secret,
        account_no=account_no,
        account_pd=account_pd,
        tr_ids=PAPER_TR_IDS,
        enable_trading=enable_trading,
    )


@dataclass(frozen=True, repr=False)
class KisQuoteOnlyConfig:
    """Account-less read-only KIS config for live quotes (SCAN-4/6).

    v3_discord scans need live KIS quotes (price/orderbook/minute) but must NEVER
    hold an account — DiscordEnvGuard hard-blocks KIS_ACCOUNT_NO so balance/order is
    structurally impossible. This config carries ONLY what query()/auth/transport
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
    """Build an account-less paper quote config (v3_discord). Fail-closed on prod/missing.

    Reads KIS_APP_KEY/SECRET + a paper base URL; requires NO account (DiscordEnvGuard
    blocks KIS_ACCOUNT_NO). Reuses PAPER_TR_IDS — the order TR_IDs in that table are
    inert here (no order client, no account to act on); only the quote ids are used.
    """
    env = settings.get("KIS_ENV", "").strip().lower()
    if env != "paper":
        raise KisConfigError(
            f"quote-only KIS config is paper-only; KIS_ENV={env!r} refused"
        )

    # Structural firewall (defense-in-depth beyond DiscordEnvGuard): refuse to build a quote
    # config from account-bearing or trading-enabled settings, even for a direct caller that
    # bypassed the process boot guard. The config is already account-less (no account_no field),
    # but rejecting loudly here — rather than silently dropping an account the operator clearly
    # did not intend on a read-only path — keeps the read-only boundary a property of the config
    # builder itself, not only of the entrypoint guard. Mirrors DiscordEnvGuard's checks.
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
