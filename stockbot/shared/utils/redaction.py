"""Secret-safe serialization for logs and diagnostic snapshots; no env reads.

Scope contract (what this module does and does NOT cover):

* A mapping **value** is dropped when its key names a credential. The key itself is
  kept verbatim — an operational field must stay identifiable in the log line.
* Free text (messages, tracebacks, URLs) loses ``name=value`` credential assignments,
  ``Bearer``/``Basic`` headers, Telegram bot paths and URL userinfo.
* The credential vocabulary is matched on the **whole normalized key**, never as a
  substring: ``account_equity_krw``, ``claim_token``, ``decision_token`` and
  ``canonical_path`` are operational values and must survive redaction (a missing
  daily-loss denominator is itself a safety failure).
* :class:`SecretValue` is the opt-in wrapper for a caller that already holds an opaque
  credential inside a diagnostic payload. The KIS credential holders do not produce one:
  ``stockbot.shared.kis.config.KisConfig``/``KisQuoteOnlyConfig`` keep secrets out of
  logs with ``repr=False`` plus their own ``redacted()`` view, and
  ``stockbot.shared.utils.env_loader.Settings`` never renders ``_values``. Anything else
  that holds an unlabeled secret string must wrap it here — heuristics cannot recognize
  an arbitrary opaque string.
"""
from __future__ import annotations

import re
import unicodedata
from collections.abc import Mapping

REDACTED = "[REDACTED]"

# One vocabulary, two spellings: ``_KEY`` matches a normalized mapping key (lowercase
# alphanumerics only), ``_ASSIGNMENT`` matches the same words inside free text where the
# separators are still present. A leading wildcard is allowed only where the credential
# word itself carries the meaning (``KIS_APP_KEY`` -> ``kisappkey``); ``token`` and
# ``account`` require a known qualifier so operational fields are not swallowed.
_SECRETISH = r"(?:secret|password|passwd|passphrase|credentials?|privatekey|authorization|cookie)"
_KEY_QUALIFIER = r"(?:app|api|access|signing|encryption|master|client|consumer|subscription)"
_TOKEN_QUALIFIER = (
    r"(?:access|refresh|bot|auth|bearer|oauth|csrf|session|id|api|app|kis"
    r"|discord|telegram|slack|webhook)"
)

_KEY = re.compile(
    rf"""\A(?:
        [a-z0-9]*{_SECRETISH}[a-z0-9]*
      | [a-z0-9]*{_KEY_QUALIFIER}key
      | token
      | [a-z0-9]*{_TOKEN_QUALIFIER}token
      | (?:kis)?account(?:id|no|number)?
      | cano
    )\Z""",
    re.VERBOSE,
)
_ASSIGNMENT = re.compile(
    rf"""(?ix)
    (
        (?<![\w.-])
        (?:
            [\w.-]*{_SECRETISH}[\w.-]*
          | [\w.-]*{_KEY_QUALIFIER}[_-]?key[\w]*
          | token
          | (?:[\w.-]*[_.-])?{_TOKEN_QUALIFIER}[_-]?token
          | (?:kis[_-]?)?account(?:[_-]?(?:id|no|number))?
          | cano
        )
        \s*[=:]\s*
    )
    (?:"[^"]*"|'[^']*'|[^\s,;&}}]+)
    """
)
_AUTH = re.compile(r"(?i)\b(?:Bearer|Basic)\s+[^\s,;\"']+")
_TELEGRAM = re.compile(r"(?i)(api\.telegram\.org/bot)[^/\s]+")
_URL_USER = re.compile(r"(?i)(https?://)[^/\s@]+@")


class SecretValue:
    """An explicit opaque value; diagnostic repr/str never reveal its content."""

    __slots__ = ("_value",)

    def __init__(self, value: str) -> None:
        self._value = value

    def __repr__(self) -> str:
        return REDACTED

    def __str__(self) -> str:
        return REDACTED


def secret_key(key: str) -> bool:
    """True when *key* names a credential (whole normalized token match)."""
    normalized = re.sub(r"[^a-z0-9]", "", unicodedata.normalize("NFKC", str(key)).lower())
    return _KEY.search(normalized) is not None


# A JSON pair whose value is a string, number, boolean or null; the key is judged with the
# same whole-token vocabulary as a mapping key.
_JSON_PAIR = re.compile(
    r'"([^"\\]{1,64})"(\s*:\s*)("(?:[^"\\]|\\.)*"|-?\d[^\s,}\]]*|true|false|null)'
)


def _redact_json_pair(match: re.Match[str]) -> str:
    key, separator, value = match[1], match[2], match[3]
    if secret_key(key) and value not in ('""', 'null'):
        return f'"{key}"{separator}"{REDACTED}"'
    return match[0]


def redact_text(value: str) -> str:
    # Headers first: the assignment pass would otherwise eat the `Bearer` anchor and leave
    # the token itself in place. JSON-form pairs next, before the free-text assignment pass.
    value = _AUTH.sub(REDACTED, value)
    value = _JSON_PAIR.sub(_redact_json_pair, value)
    value = _ASSIGNMENT.sub(lambda match: match[1] + REDACTED, value)
    value = _TELEGRAM.sub(lambda match: match[1] + REDACTED, value)
    return _URL_USER.sub(lambda match: match[1] + REDACTED + "@", value)


def redact(value: object, *, _depth: int = 0) -> object:
    """Bound nested/cyclic diagnostics; secret values and nested free text are scrubbed.

    Keys are preserved verbatim: redacting a key can collide two distinct entries into
    one and silently drop a diagnostic. A credential named by its key loses its *value*.
    Opaque credential values must be wrapped in SecretValue at their owner — arbitrary
    unlabeled strings cannot be recognized as secrets by heuristics.
    """
    if _depth >= 16 or isinstance(value, SecretValue):
        return REDACTED
    if isinstance(value, Mapping):
        return {
            str(key): REDACTED if secret_key(key) else redact(item, _depth=_depth + 1)
            for key, item in value.items()
        }
    if isinstance(value, (list, tuple)):
        return [redact(item, _depth=_depth + 1) for item in value]
    if isinstance(value, str):
        return redact_text(value)
    if value is None or isinstance(value, (bool, int, float)):
        return value
    return redact_text(str(value))
