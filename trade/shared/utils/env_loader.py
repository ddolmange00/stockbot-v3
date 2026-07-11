"""Env loader with explicit path — no auto-discovery.

Usage:
    settings = load_env("env/discord.env")
    val = settings.require("DISCORD_TOKEN")
    num = settings.get_int("SCAN_INTERVAL_SEC", 60)

Boot guards:
    DiscordEnvGuard.check(settings)   — raises if KIS keys present
    TraderEnvGuard.check(settings)    — raises if KIS_ENV mismatch or
                                        prod+ENABLE_TRADING without confirm
"""
from __future__ import annotations

import re
from pathlib import Path


class EnvLoadError(RuntimeError):
    pass


# An inline comment in an unquoted value = whitespace followed by '#' (dotenv
# convention; V2 used python-dotenv, so its env files carry inline comments).
# A '#' with no preceding whitespace (e.g. inside a token) is NOT a comment.
_INLINE_COMMENT = re.compile(r"\s#")

# Recognized boolean tokens (case-insensitive). A present-but-unrecognized value
# is a fail-closed error, not a silent False — the trading firewall reads bools.
_TRUE_TOKENS = frozenset({"1", "TRUE", "YES", "ON"})
_FALSE_TOKENS = frozenset({"0", "FALSE", "NO", "OFF"})


def _parse_env_value(raw_val: str) -> str:
    """Parse the right-hand side of a KEY=VALUE env line. Raises ValueError on a
    malformed value (caller adds line context; the value itself is NOT echoed).

    - Surrounding single/double quotes → value is taken verbatim from inside the
      matching quote pair; only whitespace or an inline comment may follow the
      close quote (anything else is malformed → ValueError). A '#' inside the
      quotes is preserved. An unmatched opening quote → ValueError (fail loud, do
      NOT silently recover a corrupted value the boot guard then misreads).
    - Unquoted → a trailing inline comment (whitespace + '#') is stripped; a '#'
      with no preceding whitespace stays (secrets may legitimately contain '#').

    Matches python-dotenv for the formats V3 actually uses (inline comments, hash-in-quotes,
    flush-hash, unquoted JSON, url-with-colon, empty, equals-inside). ONE deliberate divergence
    (Codex 종합감사 MINOR): a backslash-ESCAPED quote inside a double-quoted value (e.g.
    `K="a\"b"`) is NOT unescaped — the first inner quote ends the value and the remainder raises
    "unexpected text after closing quote". This is fail-LOUD, not silent-corrupt, and acceptable:
    no V3 secret/token/credential value (KIS/DART/Discord/Telegram/KRX = alphanumeric/base64/hex)
    legitimately embeds an escaped quote. (Add char-by-char escape handling only if a JSON-in-env
    value is ever needed.)
    """
    raw_val = raw_val.strip()
    if raw_val and raw_val[0] in ('"', "'"):
        quote = raw_val[0]
        close = raw_val.find(quote, 1)
        if close == -1:
            raise ValueError("unmatched opening quote in value")
        suffix = raw_val[close + 1 :]
        stripped_suffix = suffix.strip()
        # after the close quote, only whitespace or a whitespace-introduced inline
        # comment may follow (consistent with the unquoted ' #' rule); '#' flush
        # against the quote or any other trailing text is malformed.
        if stripped_suffix and not (suffix[0].isspace() and stripped_suffix.startswith("#")):
            raise ValueError("unexpected text after closing quote")
        return raw_val[1:close]   # inside matching quotes, verbatim
    m = _INLINE_COMMENT.search(raw_val)
    if m is not None:
        raw_val = raw_val[: m.start()]
    return raw_val.strip()


class BootGuardError(RuntimeError):
    pass


class Settings:
    """Thin wrapper around a parsed env dict."""

    def __init__(self, values: dict[str, str], source: str) -> None:
        self._values = values
        self.source = source

    def require(self, key: str) -> str:
        v = self._values.get(key)
        if v is None:
            raise EnvLoadError(f"required env var {key!r} not found in {self.source}")
        return v

    def get(self, key: str, default: str | None = None) -> str | None:
        return self._values.get(key, default)

    def get_int(self, key: str, default: int) -> int:
        raw = self._values.get(key)
        if raw is None:
            return default
        try:
            return int(raw)
        except ValueError as exc:
            raise EnvLoadError(f"{key} must be int") from exc   # no value echo

    def get_float(self, key: str, default: float) -> float:
        raw = self._values.get(key)
        if raw is None:
            return default
        try:
            return float(raw)
        except ValueError as exc:
            raise EnvLoadError(f"{key} must be float") from exc   # no value echo

    def get_bool(self, key: str, default: bool = False) -> bool:
        raw = self._values.get(key)
        if raw is None:
            return default
        token = raw.strip().upper()
        if token == "":
            return default
        if token in _TRUE_TOKENS:
            return True
        if token in _FALSE_TOKENS:
            return False
        # Present but unrecognized → fail closed (do NOT silently treat a typo'd
        # ENABLE_TRADING as False and defeat the boot guard). Value not echoed
        # (uniform "never print an env value" rule).
        raise EnvLoadError(f"{key} must be a boolean (true/false)")

    def has(self, key: str) -> bool:
        return key in self._values

    def __contains__(self, key: str) -> bool:
        return key in self._values

    def keys(self):
        return self._values.keys()

    def __iter__(self):
        return iter(self._values)


def load_env(env_file: str | Path) -> Settings:
    """Parse an env file from the given explicit path.

    Does NOT call load_dotenv() or inspect os.environ.
    Each non-blank, non-comment line must be KEY=VALUE.
    Values may be optionally quoted with single or double quotes.

    Raises EnvLoadError if the file is missing or malformed.
    """
    path = Path(env_file)
    if not path.exists():
        raise EnvLoadError(f"env file not found: {path}")

    values: dict[str, str] = {}
    with path.open(encoding="utf-8") as fh:
        for lineno, line in enumerate(fh, 1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                continue
            if "=" not in stripped:
                raise EnvLoadError(f"{path}:{lineno}: missing '='")   # no value echo
            key, _, raw_val = stripped.partition("=")
            key = key.strip()
            if not key:
                raise EnvLoadError(f"{path}:{lineno}: empty key")
            try:
                values[key] = _parse_env_value(raw_val)
            except ValueError as exc:
                # line context only — never echo the (possibly secret) value
                raise EnvLoadError(f"{path}:{lineno}: {exc}") from exc

    return Settings(values, source=str(path))


# ---------------------------------------------------------------------------
# Boot guards
# ---------------------------------------------------------------------------

# Keys that turn the discord (scanner) process from quotes-only into something that
# can read balances or place orders. The scanner uses a READ-ONLY KIS app key for
# live KR quotes (Phase 1-B), so KIS_APP_KEY / KIS_APP_SECRET are no longer blocked.
# KIS_ACCOUNT_NO (CANO) is the structural firewall: inquire-balance and order-cash
# both require an account number, so a quote key with no CANO injected is incapable
# of touching money — that is what stays hard-blocked.
_DISCORD_FORBIDDEN_KIS_KEYS = frozenset({
    "KIS_ACCOUNT_NO",
})

# The keyless operational-surface guard rejects the WHOLE KIS namespace by prefix (SurfaceEnvGuard):
# a decoupled surface consumes only exported snapshots and needs no KIS env at all.
_SURFACE_KIS_PREFIX = "KIS_"

_KIS_PROD_URLS = frozenset({
    "https://openapi.koreainvestment.com:9443",
    "https://openapi.koreainvestment.com",
})

_KIS_PAPER_URLS = frozenset({
    "https://openapivts.koreainvestment.com:29443",
    "https://openapivts.koreainvestment.com",
})

# 공개 alias — KIS paper host의 canonical SSOT(audit 2026-06-10 MINOR: engine/shared/kis/config.py가
# 같은 호스트를 리터럴 재선언 = 드리프트 경로). 소비처는 이걸 import한다.
KIS_PAPER_URLS = _KIS_PAPER_URLS
# P2-6: prod host도 공개 alias — quote-only(계좌 없는 시세 전용) prod config 빌더가 화이트리스트로
# 사용한다. prod "주문" 경로는 여전히 Phase 6 게이트(이 alias는 read-only quote 검증용일 뿐).
KIS_PROD_URLS = _KIS_PROD_URLS


class DiscordEnvGuard:
    """Verifies a discord env grants quotes-only KIS access, never trading.

    Relaxed in Phase 1-B: the scanner needs a read-only KIS app key
    (KIS_APP_KEY / KIS_APP_SECRET) for live KR quotes, so those are now permitted.
    What stays hard-blocked is anything that turns a quote key into an
    order/balance key — KIS_ACCOUNT_NO (CANO unlocks inquire-balance and
    order-cash) and ENABLE_TRADING=true. With no account number injected the
    credentials are structurally incapable of placing an order or reading a
    balance, so the relaxation does not give the scanner trading power. DART /
    BOK / Naver / other analysis keys were never blocked and are unaffected.
    """

    @staticmethod
    def check(settings: Settings) -> None:
        found = [k for k in _DISCORD_FORBIDDEN_KIS_KEYS if k in settings]
        if found:
            raise BootGuardError(
                f"v3_discord: account-scoped KIS key(s) detected — the scanner is "
                f"quotes-only and must never hold an account number (CANO unlocks "
                f"inquire-balance / order-cash): {found}"
            )
        if settings.get_bool("ENABLE_TRADING"):
            raise BootGuardError(
                "v3_discord: ENABLE_TRADING=true is not allowed in the discord process"
            )


class SurfaceEnvGuard:
    """Verifies a keyless OPERATIONAL-SURFACE env holds NO KIS credentials at all (S4-이월 무키 가드).

    The redesigned surfaces (discord bot / dashboard / telegram surface) are pure CONSUMERS of the
    trade core's exported snapshots — they never call KIS, never scan, never order. So they must hold
    ZERO KIS credentials of ANY kind: not the account number, not the app key/secret, and not the
    KIS_QUOTE_* quote-only namespace. This is STRICTER than DiscordEnvGuard (which permitted a
    read-only quote key for the old in-process scanner): here the surface has no scan capability, so
    any KIS_* env is a misconfiguration and boot fail-closes on it (fail-loud, never silent).

    Any settings key with the ``KIS_`` prefix trips the guard (covers KIS_APP_KEY / KIS_APP_SECRET /
    KIS_ACCOUNT_NO / KIS_QUOTE_* / KIS_ENV / KIS_BASE_URL — the whole namespace). ENABLE_TRADING=true
    is also rejected (belt-and-suspenders; a surface can never be order-capable).
    """

    @staticmethod
    def check(settings: Settings) -> None:
        found = sorted(k for k in settings if k.startswith(_SURFACE_KIS_PREFIX))
        if found:
            raise BootGuardError(
                f"operational surface: KIS credential(s) detected — the surface is KEYLESS "
                f"(export-snapshot consumer only) and must hold NO KIS_* env whatsoever: {found}"
            )
        if settings.get_bool("ENABLE_TRADING"):
            raise BootGuardError(
                "operational surface: ENABLE_TRADING=true is not allowed in a keyless surface process"
            )


class TraderEnvGuard:
    """Verifies trader env consistency before boot."""

    @staticmethod
    def check(settings: Settings) -> None:
        kis_env = settings.get("KIS_ENV", "").strip().upper()
        if kis_env not in ("PAPER", "PROD"):
            raise BootGuardError(
                f"v3_trader: KIS_ENV must be 'paper' or 'prod', got {kis_env!r}"
            )

        base_url = settings.get("KIS_BASE_URL", "").rstrip("/")

        if kis_env == "PROD":
            if base_url and base_url not in _KIS_PROD_URLS:
                raise BootGuardError(
                    f"v3_trader: KIS_ENV=prod but KIS_BASE_URL looks like paper: {base_url!r}"
                )
            enable_trading = settings.get_bool("ENABLE_TRADING")
            if enable_trading:
                confirm = settings.get("CONFIRM_LIVE_TRADING", "")
                if confirm != "YES_I_UNDERSTAND":
                    raise BootGuardError(
                        "v3_trader: ENABLE_TRADING=true with KIS_ENV=prod requires "
                        "CONFIRM_LIVE_TRADING=YES_I_UNDERSTAND"
                    )

        if kis_env == "PAPER" and base_url and base_url not in _KIS_PAPER_URLS and base_url in _KIS_PROD_URLS:
            raise BootGuardError(
                f"v3_trader: KIS_ENV=paper but KIS_BASE_URL looks like prod: {base_url!r}"
            )
