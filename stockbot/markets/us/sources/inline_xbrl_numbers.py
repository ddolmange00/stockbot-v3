"""A bounded, explicit subset of the XBRL transformation registry; no guessed formats."""
from __future__ import annotations

import math
import re
from collections.abc import Mapping
from decimal import Decimal, InvalidOperation

_TRANSFORMS = {
    "http://www.xbrl.org/inlineXBRL/transformation/2015-02-26": {"numdotdecimal": "dot", "numcommadecimal": "comma"},
    "http://www.xbrl.org/inlineXBRL/transformation/2020-02-12": {"num-dot-decimal": "dot", "num-comma-decimal": "comma"},
    "http://www.xbrl.org/inlineXBRL/transformation/2022-02-16": {"num-dot-decimal": "dot", "num-comma-decimal": "comma"},
}


def decode_inline_number(raw: str, *, scale: str, sign: str, format_name: str,
                         namespaces: Mapping[str, str], nil: bool = False) -> tuple[float | None, str | None]:
    if nil:
        return None, "NIL_FACT"
    text = re.sub(r"[\t\r\n ]+", " ", raw).strip(" ")
    if format_name:
        prefix, separator, local = format_name.partition(":")
        namespace = namespaces.get(prefix.casefold(), "") if separator else ""
        mode = _TRANSFORMS.get(namespace, {}).get(local) if separator else None
        if mode is None:
            return None, "UNSUPPORTED_TRANSFORMATION"
        if namespace.endswith("/2015-02-26"):
            pattern = (r"[0-9]{1,3}(?:[, \u00a0]?[0-9]{3})*(?:\.[0-9]+)?" if mode == "dot"
                       else r"[0-9]{1,3}(?:[. \u00a0]?[0-9]{3})*(?:,[0-9]+)?")
        else:
            pattern = r"[0-9, \u00a0]*(?:\.[0-9 \u00a0]+)?" if mode == "dot" else r"[0-9. \u00a0]*(?:,[0-9 \u00a0]+)?"
        if not re.fullmatch(pattern, text) or not re.search(r"[0-9]", text):
            return None, "INVALID_TRANSFORMED_NUMBER"
        text = text.replace(" ", "").replace("\u00a0", "")
        text = text.replace(",", "") if mode == "dot" else text.replace(".", "").replace(",", ".")
    elif not re.fullmatch(r"[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)", text):
        return None, "INVALID_DECIMAL_WITHOUT_TRANSFORMATION"
    if not re.fullmatch(r"[+-]?[0-9]{1,4}", scale) or sign not in {"", "-"}:
        return None, "INVALID_SCALE_OR_SIGN"
    try:
        number = Decimal(text).scaleb(int(scale))
        value = float(-number if sign == "-" else number)
    except (InvalidOperation, OverflowError, ValueError):
        return None, "INVALID_OR_OVERFLOW_NUMBER"
    if not math.isfinite(value) or (value == 0 and number != 0):
        return None, "NONFINITE_OR_UNDERFLOW_NUMBER"
    return value, None
