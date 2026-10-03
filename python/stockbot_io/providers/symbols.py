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


def resolve_many(
    symbol_master: str | None,
    market: str,
    pairs: set[tuple[str, str | None]],
    *,
    provider: str,
    at_ns: int,
) -> tuple[dict[tuple[str, str | None], str], list[str]]:
    """(심볼, venue 코드 또는 None) 여러 개를 한 순간에 판정 — venue 마다 한 번(원장 재생 한 번에 여러 심볼).

    반환 = ((심볼, venue) → 영구 id, 판정 못 한 것 ``<심볼>[@<venue>]:<상태>`` 정렬 목록). master 가 없으면 전부
    ``NO_SYMBOL_MASTER``. id 를 지어내지 않는다.
    """
    if not pairs:
        return {}, []
    if not symbol_master:
        return {}, sorted(f"{s}{'@' + v if v else ''}:NO_SYMBOL_MASTER" for s, v in pairs)
    resolved: dict[tuple[str, str | None], str] = {}
    unresolved: list[str] = []
    by_venue: dict[str | None, list[str]] = {}
    for symbol, venue in pairs:
        by_venue.setdefault(venue, []).append(symbol)
    for venue, symbols in sorted(by_venue.items(), key=lambda item: item[0] or ""):
        symbols.sort()
        kwargs: dict = {"provider": provider, "at_ns": at_ns}
        if venue is not None:
            kwargs["venue"] = venue
        verdicts = stockcore.symbol_resolve(symbol_master, market, symbols, **kwargs)
        if len(verdicts) != len(symbols):
            raise RuntimeError("symbol_resolve 가 요청과 다른 개수를 돌려줬다")
        for symbol, verdict in zip(symbols, verdicts, strict=True):
            instrument = verdict.get("instrument_id")
            status = str(verdict.get("status") or "MISSING")
            if status == "RESOLVED" and isinstance(instrument, str):
                if not _CANONICAL[market].fullmatch(instrument):
                    raise ValueError(
                        f"symbol master 가 canonical {market} id 가 아닌 값을 돌려줬다"
                    )
                resolved[(symbol, venue)] = instrument
            else:
                unresolved.append(f"{symbol}{'@' + venue if venue else ''}:{status}")
    return resolved, sorted(unresolved)


__all__ = ["resolve_canonical", "resolve_many"]
