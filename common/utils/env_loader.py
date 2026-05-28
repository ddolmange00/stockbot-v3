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

from pathlib import Path


class EnvLoadError(RuntimeError):
    pass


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
            raise EnvLoadError(f"{key} must be int, got {raw!r}") from exc

    def get_float(self, key: str, default: float) -> float:
        raw = self._values.get(key)
        if raw is None:
            return default
        try:
            return float(raw)
        except ValueError as exc:
            raise EnvLoadError(f"{key} must be float, got {raw!r}") from exc

    def get_bool(self, key: str, default: bool = False) -> bool:
        raw = self._values.get(key)
        if raw is None:
            return default
        return raw.strip().upper() in ("1", "TRUE", "YES", "ON")

    def has(self, key: str) -> bool:
        return key in self._values

    def __contains__(self, key: str) -> bool:
        return key in self._values

    def keys(self):
        return self._values.keys()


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
                raise EnvLoadError(f"{path}:{lineno}: missing '=' in {stripped!r}")
            key, _, raw_val = stripped.partition("=")
            key = key.strip()
            raw_val = raw_val.strip()
            # strip matching surrounding quotes
            if len(raw_val) >= 2 and raw_val[0] in ('"', "'") and raw_val[0] == raw_val[-1]:
                raw_val = raw_val[1:-1]
            if not key:
                raise EnvLoadError(f"{path}:{lineno}: empty key")
            values[key] = raw_val

    return Settings(values, source=str(path))


# ---------------------------------------------------------------------------
# Boot guards
# ---------------------------------------------------------------------------

_KIS_ORDER_KEYS = frozenset({
    "KIS_APP_KEY",
    "KIS_APP_SECRET",
    "KIS_ACCOUNT_NO",
})

_KIS_PROD_URLS = frozenset({
    "https://openapi.koreainvestment.com:9443",
    "https://openapi.koreainvestment.com",
})

_KIS_PAPER_URLS = frozenset({
    "https://openapivts.koreainvestment.com:29443",
    "https://openapivts.koreainvestment.com",
})


class DiscordEnvGuard:
    """Verifies that a discord env file contains no trading credentials."""

    @staticmethod
    def check(settings: Settings) -> None:
        found = [k for k in _KIS_ORDER_KEYS if k in settings]
        if found:
            raise BootGuardError(
                f"v3_discord: KIS trading key(s) detected in env — "
                f"v3_discord must never hold trading credentials: {found}"
            )
        if settings.get_bool("ENABLE_TRADING"):
            raise BootGuardError(
                "v3_discord: ENABLE_TRADING=true is not allowed in the discord process"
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
