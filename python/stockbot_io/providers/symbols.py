"""provider 심볼 → symbol master 영구 id 한 건 판정(이벤트 수집기 공통).

판정은 Rust(`stockcore.symbol_resolve`)가 하고 여기서는 결과 모양만 확인한다. 판정할 수 없으면(마스터 없음 ·
UNKNOWN · AMBIGUOUS) id 를 지어내지 않고 사유를 돌려준다 — 호출자는 행을 만들지 않고 manifest 에 남긴다.
"""

from __future__ import annotations

import re

import stockcore

_CANONICAL = {"KR": re.compile(r"KR-[0-9]{9}"), "US": re.compile(r"US-[0-9]{9}")}


def resolve_canonical(
    symbol_master: str | None, market: str, symbol: str, *, provider: str, at_ns: int
) -> tuple[str | None, str]:
    """``(영구 id, 상태)``. 판정 실패면 ``(None, 상태)`` — 상태 = ``NO_SYMBOL_MASTER`` · master 의 판정 코드."""
    if not symbol_master:
        return None, "NO_SYMBOL_MASTER"
    verdicts = stockcore.symbol_resolve(
        symbol_master, market, [symbol], provider=provider, at_ns=at_ns
    )
    if len(verdicts) != 1:
        return None, "MISSING"
    verdict = verdicts[0]
    status = str(verdict.get("status") or "MISSING")
    if status != "RESOLVED":
        return None, status
    instrument = verdict.get("instrument_id")
    if not isinstance(instrument, str) or not _CANONICAL[market].fullmatch(instrument):
        raise ValueError(f"symbol master 가 canonical {market} id 가 아닌 값을 돌려줬다")
    return instrument, status


__all__ = ["resolve_canonical"]
