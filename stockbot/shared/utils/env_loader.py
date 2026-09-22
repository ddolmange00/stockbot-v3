"""Env loader with explicit path — no auto-discovery.

Usage:
    settings = load_env("env/discord.env")
    val = settings.require("DISCORD_TOKEN")
    num = settings.get_int("SCAN_INTERVAL_SEC", 60)

Boot guards:
    SurfaceEnvGuard.check(settings)   — raises if ANY KIS_* key present (keyless surface)
    TraderEnvGuard.check(settings)    — raises if KIS_ENV mismatch or
                                        prod+ENABLE_TRADING without confirm
    reject_legacy_shared_dirs(...)    — raises on any legacy SHARED_* env key (D5 이관)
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


# S7-W2 (D5): 구 ``shared/`` 13디렉토리가 data/ 4계층으로 물리 이관되며 개별 아티팩트 ``SHARED_*`` env
# 키는 폐기됐다. 실 env 파일이 ``SHARED_*`` 를 여전히 pin 하면 물리 이동이 무효화되는 조용한 이원화가
# 되므로(코드는 이제 DATA_* 계층 키만 읽음) — alias 호환층을 두지 않고 **부팅 fail-loud** 로 잡는다.
_LEGACY_SHARED_PREFIX = "SHARED_"


def reject_legacy_shared_dirs(settings: Settings) -> None:
    """구 ``SHARED_*`` 경로 env 키가 하나라도 있으면 부팅 거부(D5 이관 마이그레이션 안내).

    ``shared/`` → ``data/`` 4계층 물리 이관(S7-W2) 후 코드는 ``DATA_STATE_DIR``·``DATA_LEDGER_DIR``·
    ``DATA_LEARNING_DIR``·``DATA_OBSERVE_DIR`` 계층 키만 읽는다. env 가 구 ``SHARED_STATE_DIR`` 등을
    계속 pin 하면 코드가 그 값을 무시해 구 경로가 아니라 신 기본 경로에 쓰는데, 운영자는 구 경로를
    본다 — 조용한 이원화. 실 env 는 비밀 규율상 못 읽으므로 fail-loud 가 유일한 정직 경로다(봇 off·
    재기동은 owner 수동이라 안전). 각 boot guard check 직후에 호출한다.
    """
    found = sorted(k for k in settings if k.startswith(_LEGACY_SHARED_PREFIX))
    if found:
        raise BootGuardError(
            f"legacy SHARED_* env key(s) detected: {found} — shared/ 는 data/ 4계층으로 이관됐다(S7). "
            "env 에서 SHARED_* 를 제거하라. 경로 오버라이드가 필요하면 DATA_ROOT / DATA_STATE_DIR / "
            "DATA_LEDGER_DIR / DATA_LEARNING_DIR / DATA_OBSERVE_DIR 계층 키를 쓴다(개별 아티팩트 키 없음)."
        )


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


def parse_env_text(text: str, *, source: str) -> Settings:
    """Parse explicit dotenv text without opening another path.

    This entry point lets credential-isolated callers validate and read a file from one
    ``O_NOFOLLOW`` descriptor before parsing it. Values are never included in errors.
    """
    if not isinstance(text, str):
        raise EnvLoadError("env content must be text")
    values: dict[str, str] = {}
    for lineno, line in enumerate(text.splitlines(), 1):
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            continue
        if "=" not in stripped:
            raise EnvLoadError(f"{source}:{lineno}: missing '='")
        key, _, raw_val = stripped.partition("=")
        key = key.strip()
        if not key:
            raise EnvLoadError(f"{source}:{lineno}: empty key")
        try:
            values[key] = _parse_env_value(raw_val)
        except ValueError as exc:
            raise EnvLoadError(f"{source}:{lineno}: {exc}") from exc
    return Settings(values, source=source)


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

    try:
        text = path.read_text(encoding="utf-8")
    except UnicodeDecodeError as exc:
        raise EnvLoadError(f"env file is not UTF-8: {path}") from exc
    return parse_env_text(text, source=str(path))


# ---------------------------------------------------------------------------
# Boot guards
# ---------------------------------------------------------------------------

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


class SurfaceEnvGuard:
    """Verifies a keyless OPERATIONAL-SURFACE env holds NO KIS credentials at all (S4-이월 무키 가드).

    The redesigned surfaces (discord bot / dashboard / telegram surface) are pure CONSUMERS of the
    trade core's exported snapshots — they never call KIS, never scan, never order. So they must hold
    ZERO KIS credentials of ANY kind: not the account number, not the app key/secret, and not the
    KIS_QUOTE_* quote-only namespace. Unlike the trade process (which loads env/trade.env with the
    account and — where present — the KIS_QUOTE_* namespace), the surface has no scan capability, so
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
        from stockbot.shared.legacy_retirement import require_legacy_authority
        require_legacy_authority(settings)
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

        # SH-2.1: 주(main) 스택과 시세(quote) 스택이 같은 물리 앱키를 공유하는데 두 rate cap 이
        # 갈리면(예: 주=미설정, 시세=0.5) limiter 는 앱키당 하나라 조용히 first-wins 로 뭉갠다
        # (rate_limiter.shared_limiter 는 콜 빌더 경로라 fail-soft warn). 그 드리프트를 부트에서
        # fail-closed 로 잡는다 — 앱키 하나는 cap 하나만 가질 수 있다. quote-split 이 별도 물리 키
        # (KIS_QUOTE_APP_KEY != KIS_APP_KEY)를 쓰면 서로 다른 limiter 라 애초에 무충돌.
        main_key = settings.get("KIS_APP_KEY", "").strip()
        quote_key = settings.get("KIS_QUOTE_APP_KEY", "").strip()
        if main_key and quote_key and main_key == quote_key:
            # parse_calls_per_sec 로 정규화해 실제 limiter 거동과 일치시킨다(안전 floor·NaN·≤0 →
            # None 처리 공유 — 파싱을 여기서 복제하면 이원화). 함수-로컬 import 로 env_loader 모듈
            # 로드는 stdlib-only 로 유지(utils→kis 모듈-레벨 엣지 회피).
            from stockbot.shared.kis.rate_limiter import parse_calls_per_sec

            main_cap = parse_calls_per_sec(settings.get("KIS_CALLS_PER_SEC"))
            quote_cap = parse_calls_per_sec(settings.get("KIS_QUOTE_CALLS_PER_SEC"))
            if main_cap != quote_cap:
                raise BootGuardError(
                    "v3_trader: KIS_QUOTE_APP_KEY equals KIS_APP_KEY (one physical app key) but "
                    f"KIS_CALLS_PER_SEC and KIS_QUOTE_CALLS_PER_SEC resolve to divergent rate caps "
                    f"({main_cap!r} vs {quote_cap!r}) — an app key holds exactly one cap. Align the "
                    "two caps, or give the quote stack a separate KIS_QUOTE_APP_KEY."
                )
