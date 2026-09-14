#!/usr/bin/env python3
"""Build a complete KR availability session authority from KIS open-day truth.

The KIS CTCA0903R response classifies open/closed dates but contains no session times. Therefore
standard KRX hours require an explicit operator confirmation and exceptional dates require an
explicit ``--override DATE=OPEN-CLOSE`` sourced from a KRX notice. No market-data observation or
bot uptime is used to manufacture the denominator.
"""
from __future__ import annotations

import argparse
from collections.abc import Mapping
from datetime import UTC, date, datetime, time, timedelta
from pathlib import Path

from stockbot.app.runtime.availability import (
    AvailabilitySession,
    AvailabilitySessionAuthority,
    write_session_authority,
)
from stockbot.markets.kr.calendar.market_session import KST
from stockbot.shared.paths import DATA_LEDGER_DIR
from stockbot.shared.utils.env_loader import Settings, load_env

_HOLIDAY_TR = "CTCA0903R"
_HOLIDAY_PATH = "/uapi/domestic-stock/v1/quotations/chk-holiday"
_ROWS_PER_FETCH = 24


def _dates(start: date, end: date) -> tuple[date, ...]:
    if end < start:
        raise ValueError("coverage_end must be on or after coverage_start")
    return tuple(start + timedelta(days=offset) for offset in range((end - start).days + 1))


def build_session_authority(
    *,
    open_by_date: Mapping[str, bool],
    coverage_start: str,
    coverage_end: str,
    authority: str,
    standard_open: time,
    standard_close: time,
    overrides: Mapping[str, tuple[time, time]],
) -> AvailabilitySessionAuthority:
    """Convert complete KIS date classifications plus KRX hours into UTC intervals."""
    start = date.fromisoformat(coverage_start)
    end = date.fromisoformat(coverage_end)
    expected = _dates(start, end)
    missing = [day.isoformat() for day in expected if day.isoformat() not in open_by_date]
    if missing:
        raise ValueError(f"missing KIS calendar dates: {', '.join(missing)}")
    if not authority.strip():
        raise ValueError("authority must identify the verified KRX/KIS sources")
    if standard_close <= standard_open:
        raise ValueError("standard_close must be after standard_open")

    sessions: list[AvailabilitySession] = []
    closed_dates: list[str] = []
    for day in expected:
        key = day.isoformat()
        is_open = open_by_date[key]
        if not isinstance(is_open, bool):
            raise ValueError(f"open-day classification must be bool: {key}")
        if not is_open:
            closed_dates.append(key)
            continue
        opened_at, closed_at = overrides.get(key, (standard_open, standard_close))
        if closed_at <= opened_at:
            raise ValueError(f"session close must be after open: {key}")
        opened = datetime.combine(day, opened_at, tzinfo=KST).astimezone(UTC)
        closed = datetime.combine(day, closed_at, tzinfo=KST).astimezone(UTC)
        sessions.append(
            AvailabilitySession(
                session_date=key,
                open_at_utc=opened.isoformat(),
                close_at_utc=closed.isoformat(),
            )
        )
    return AvailabilitySessionAuthority(
        authority=authority.strip(),
        complete=True,
        coverage_start=coverage_start,
        coverage_end=coverage_end,
        closed_dates=tuple(closed_dates),
        sessions=tuple(sessions),
    )


def _parse_hhmm(value: str) -> time:
    try:
        return time.fromisoformat(value)
    except ValueError as exc:
        raise argparse.ArgumentTypeError(f"invalid HH:MM time: {value}") from exc


def _parse_override(value: str) -> tuple[str, tuple[time, time]]:
    try:
        day, hours = value.split("=", 1)
        opened, closed = hours.split("-", 1)
        date.fromisoformat(day)
        return day, (_parse_hhmm(opened), _parse_hhmm(closed))
    except (ValueError, argparse.ArgumentTypeError) as exc:
        raise argparse.ArgumentTypeError(
            f"invalid override {value!r}; expected YYYY-MM-DD=HH:MM-HH:MM"
        ) from exc


def _fetch_open_by_date(
    settings: Settings,
    *,
    coverage_start: date,
    coverage_end: date,
) -> dict[str, bool]:
    """Fetch complete KIS CTCA0903R classifications using the quote-only prod namespace."""
    import httpx

    from stockbot.app.runtime.live_boot import build_quote_stack
    from stockbot.shared.kis.client import KisReadOnlyClient

    http = httpx.Client()
    stack = build_quote_stack(settings, http=http)
    if stack is None:
        http.close()
        raise RuntimeError("KIS_QUOTE_* is required for CTCA0903R (paper key is unsupported)")
    client = KisReadOnlyClient(stack.config, stack.token_manager, http)
    out: dict[str, bool] = {}
    cursor = coverage_start
    try:
        while cursor <= coverage_end:
            envelope = client.query(
                tr_id=_HOLIDAY_TR,
                path=_HOLIDAY_PATH,
                params={
                    "BASS_DT": cursor.strftime("%Y%m%d"),
                    "CTX_AREA_NK": "",
                    "CTX_AREA_FK": "",
                },
            )
            rows = envelope.get("output")
            if not isinstance(rows, list):
                raise RuntimeError("KIS holiday response output is not a list")
            for row in rows:
                if not isinstance(row, dict):
                    continue
                raw_date = row.get("bass_dt")
                opened = row.get("opnd_yn")
                if (
                    isinstance(raw_date, str)
                    and len(raw_date) == 8
                    and raw_date.isdigit()
                    and opened in ("Y", "N")
                ):
                    parsed = datetime.strptime(raw_date, "%Y%m%d").date()
                    if coverage_start <= parsed <= coverage_end:
                        out[parsed.isoformat()] = opened == "Y"
            cursor += timedelta(days=_ROWS_PER_FETCH)
    finally:
        http.close()
    expected = {day.isoformat() for day in _dates(coverage_start, coverage_end)}
    missing = sorted(expected - out.keys())
    if missing:
        raise RuntimeError(f"KIS response did not classify dates: {', '.join(missing)}")
    return out


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--env-file", default="env/trade.env")
    parser.add_argument("--coverage-start", required=True)
    parser.add_argument("--coverage-end", required=True)
    parser.add_argument("--authority", required=True)
    parser.add_argument("--standard-open", type=_parse_hhmm, default=time(9, 0))
    parser.add_argument("--standard-close", type=_parse_hhmm, default=time(15, 30))
    parser.add_argument("--override", action="append", type=_parse_override, default=[])
    parser.add_argument(
        "--confirm-standard-hours",
        action="store_true",
        help="Confirm the KRX authority was checked for special hours in the full coverage window",
    )
    parser.add_argument("--output-dir", default=None)
    return parser


def main(argv: list[str] | None = None) -> int:
    args = _parser().parse_args(argv)
    if not args.confirm_standard_hours:
        raise SystemExit(
            "--confirm-standard-hours is required; KIS proves open dates but not session times"
        )
    start = date.fromisoformat(args.coverage_start)
    end = date.fromisoformat(args.coverage_end)
    settings = load_env(args.env_file)
    open_by_date = _fetch_open_by_date(
        settings,
        coverage_start=start,
        coverage_end=end,
    )
    overrides = dict(args.override)
    unknown_overrides = sorted(set(overrides) - set(open_by_date))
    if unknown_overrides:
        raise SystemExit(f"override outside coverage: {', '.join(unknown_overrides)}")
    authority = build_session_authority(
        open_by_date=open_by_date,
        coverage_start=args.coverage_start,
        coverage_end=args.coverage_end,
        authority=args.authority,
        standard_open=args.standard_open,
        standard_close=args.standard_close,
        overrides=overrides,
    )
    ledger_root = settings.get("DATA_LEDGER_DIR", DATA_LEDGER_DIR) or DATA_LEDGER_DIR
    output_dir = Path(args.output_dir or Path(ledger_root) / "counterfactual")
    write_session_authority(output_dir, authority)
    print(
        f"wrote {output_dir.resolve() / 'availability_sessions.json'} "
        f"coverage={authority.coverage_start}..{authority.coverage_end} "
        f"sessions={len(authority.sessions)} closed={len(authority.closed_dates)}"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
