"""Post-release cross-asset reaction observation for official macro releases.

Fills the ``reactions``/``reaction_quality`` slots that ``macro_release_analysis.v1`` already
declares but never received a producer for.  For each released event this module reads public
5-minute bars around the release instant and computes the +5m/+30m percentage change of four
pre-declared axes.  Windows and axes are fixed **before** looking at any outcome (measurement
contract, not a tunable signal) and the result feeds display/interpretation only — it never
enters family scores, sizing or order paths.

Honesty contract
----------------
* Baseline = close of the last bar that **completed at or before** the release instant.  A bar
  that spans the release is never the baseline (lookahead) and never a window value before it
  completes.
* ``US2Y`` has no free intraday yield series (probed 2026-08-26: Yahoo ``2YY=F`` returns 0 bars),
  so the axis is the **sign-inverted percentage change of ZT=F (2-year note futures price)** — a
  yield-direction proxy, labelled as such in ``reaction_basis``.  It is not basis points.
* A transient fetch failure skips the event this cycle (retry later).  A structural gap —
  release older than the intraday retention window — is captured once as a terminal row with
  the reason, so the collector does not retry forever and the screen can say why.
* Raw responses are hashed into the capture receipt (append-only PIT store discipline).
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
from datetime import UTC, datetime
from typing import Any
from urllib.parse import quote, urlencode, urlparse

import httpx

from stockbot.shared.contracts.macro_reaction import MACRO_REACTION_AXES

REACTION_POLICY_VERSION = "macro-reaction.v2.measurement_receipt"
REACTION_WINDOWS_MIN: tuple[int, ...] = (5, 30)
_BAR_INTERVAL_SEC = 300
_BASELINE_LOOKBACK_SEC = 45 * 60
_TAIL_MARGIN_SEC = 10 * 60
# Yahoo serves 5m bars for roughly the trailing 60 days; 55 keeps a safety margin so a request
# near the cliff cannot half-succeed.
HISTORY_LIMIT_DAYS = 55
# Per-cycle cap: 4 HTTP calls per event.  A backlog drains over a few 15-minute cycles instead
# of bursting against public endpoints.
MAX_EVENTS_PER_CYCLE = 8

_YAHOO_HOST = "query1.finance.yahoo.com"
_BINANCE_HOST = "fapi.binance.com"
_HOST_ALLOWLIST = frozenset({_YAHOO_HOST, _BINANCE_HOST})
_MAX_RESPONSE_BYTES = 2_000_000

# (axis, venue, symbol, invert_sign, basis label).  Axis names match the interpretation policy
# (``stockbot.analysis.macro_interpretation._reaction_confirmation``): negative US2Y/DXY and
# positive NQ/BTC read as risk-on after an easing surprise.
REACTION_AXES: tuple[tuple[str, str, str, bool, str], ...] = (
    tuple((spec.axis, spec.venue, spec.instrument, spec.sign_multiplier == -1, spec.basis)
          for spec in MACRO_REACTION_AXES)
)

FetchJson = Callable[[str], object]


@dataclass(frozen=True)
class MacroReactionConfig:
    """Injectable HTTP boundary so tests and probes never touch the network."""

    fetch_json: FetchJson | None = None
    timeout_sec: float = 10.0
    max_response_bytes: int = _MAX_RESPONSE_BYTES
    max_events_per_cycle: int = MAX_EVENTS_PER_CYCLE


class _TransientFetchError(RuntimeError):
    """Network/parse failure that should be retried on a later cycle."""


def _default_fetch_json(config: MacroReactionConfig, url: str) -> object:
    parsed = urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in _HOST_ALLOWLIST:
        raise ValueError("macro reaction source URL is not allowlisted")
    with httpx.Client(timeout=config.timeout_sec, follow_redirects=False) as client:
        response = client.get(url, headers={"User-Agent": "stockbot-v3 desk research"})
        response.raise_for_status()
        body = response.content
    if len(body) > config.max_response_bytes:
        raise ValueError("macro reaction response exceeds size cap")
    return json.loads(body)


def _instant(value: object) -> datetime | None:
    text = str(value or "").strip()
    if not text:
        return None
    try:
        parsed = datetime.fromisoformat(text.replace("Z", "+00:00"))
    except ValueError:
        return None
    if parsed.tzinfo is None:
        parsed = parsed.replace(tzinfo=UTC)
    return parsed.astimezone(UTC)


def _finite(value: object) -> float | None:
    if isinstance(value, bool):
        return None
    try:
        number = float(value)  # type: ignore[arg-type]
    except (TypeError, ValueError, OverflowError):
        return None
    return number if number == number and number not in (float("inf"), float("-inf")) else None


def parse_yahoo_chart_closes(payload: object) -> list[tuple[int, float]]:
    """``(bar_start_epoch_sec, close)`` pairs; malformed responses are loud, gaps are skipped."""
    if not isinstance(payload, Mapping):
        raise ValueError("yahoo chart payload must be a mapping")
    chart = payload.get("chart")
    results = chart.get("result") if isinstance(chart, Mapping) else None
    if not isinstance(results, list) or not results or not isinstance(results[0], Mapping):
        error = chart.get("error") if isinstance(chart, Mapping) else None
        raise ValueError(f"yahoo chart result missing: {error!r}")
    result = results[0]
    timestamps = result.get("timestamp")
    indicators = result.get("indicators")
    quotes = indicators.get("quote") if isinstance(indicators, Mapping) else None
    closes = (
        quotes[0].get("close")
        if isinstance(quotes, list) and quotes and isinstance(quotes[0], Mapping)
        else None
    )
    if not isinstance(timestamps, list) or not isinstance(closes, list):
        return []
    out: list[tuple[int, float]] = []
    for ts, close in zip(timestamps, closes, strict=False):
        ts_number = _finite(ts)
        close_number = _finite(close)
        if ts_number is None or close_number is None or close_number <= 0:
            continue
        out.append((int(ts_number), close_number))
    out.sort(key=lambda pair: pair[0])
    return out


def parse_binance_klines(payload: object) -> list[tuple[int, float]]:
    """``(bar_start_epoch_sec, close)`` from ``/fapi/v1/klines`` rows (open-time ms, close idx 4)."""
    if not isinstance(payload, list):
        raise ValueError("binance klines payload must be a list")
    out: list[tuple[int, float]] = []
    for row in payload:
        if not isinstance(row, Sequence) or len(row) < 5:
            continue
        open_ms = _finite(row[0])
        close_number = _finite(row[4])
        if open_ms is None or close_number is None or close_number <= 0:
            continue
        out.append((int(open_ms // 1000), close_number))
    out.sort(key=lambda pair: pair[0])
    return out


def compute_reaction_points(
    bars: Sequence[tuple[int, float]],
    release_epoch: int,
    *,
    windows_min: Sequence[int] = REACTION_WINDOWS_MIN,
    bar_interval_sec: int = _BAR_INTERVAL_SEC,
) -> dict[str, Any] | None:
    """Percentage change at each window versus the last bar completed at/before the release.

    Returns ``None`` when there is no completed pre-release bar.  A window whose bar is absent
    stays ``None`` inside ``points`` instead of borrowing a neighbouring bar.
    """
    baseline: tuple[int, float] | None = None
    for start, close in bars:
        if start + bar_interval_sec <= release_epoch and (
            baseline is None or start > baseline[0]
        ):
            baseline = (start, close)
    if baseline is None or _finite(baseline[1]) is None or baseline[1] <= 0:
        return None
    points: dict[str, float | None] = {}
    point_bar_ends: dict[str, int | None] = {}
    point_closes: dict[str, float | None] = {}
    for minutes in windows_min:
        horizon = release_epoch + minutes * 60
        chosen: tuple[int, float] | None = None
        for start, close in bars:
            end = start + bar_interval_sec
            # +N분 값은 지평을 **커버하는 봉**(지평 직전 interval 안에서 끝나는 봉)만 자격이 있다.
            # 지평까지의 아무 최신 봉이나 고르면 이른 창의 값이 늦은 창의 라벨을 빌린다(A1 수리).
            if horizon - bar_interval_sec < end <= horizon and (
                chosen is None or start > chosen[0]
            ):
                chosen = (start, close)
        points[str(minutes)] = (
            _finite(round((chosen[1] / baseline[1] - 1.0) * 100.0, 4))
            if chosen and _finite(chosen[1]) is not None and chosen[1] > 0 else None
        )
        point_bar_ends[str(minutes)] = (chosen[0] + bar_interval_sec) if chosen else None
        point_closes[str(minutes)] = (
            chosen[1] if chosen and _finite(chosen[1]) is not None and chosen[1] > 0 else None
        )
    return {
        "baseline_close": baseline[1],
        "baseline_bar_end_epoch": baseline[0] + bar_interval_sec,
        "points": points,
        "point_bar_end_epochs": point_bar_ends,
        "point_closes": point_closes,
    }


def _yahoo_url(symbol: str, start_epoch: int, end_epoch: int) -> str:
    query = urlencode({
        "interval": "5m", "period1": start_epoch, "period2": end_epoch,
        "includePrePost": "true",
    })
    return f"https://{_YAHOO_HOST}/v8/finance/chart/{quote(symbol, safe='')}?{query}"


def _binance_url(symbol: str, start_epoch: int, end_epoch: int) -> str:
    query = urlencode({
        "symbol": symbol, "interval": "5m",
        "startTime": start_epoch * 1000, "endTime": end_epoch * 1000, "limit": 500,
    })
    return f"https://{_BINANCE_HOST}/fapi/v1/klines?{query}"


def _axis_bars(
    fetch: FetchJson, venue: str, symbol: str, release_epoch: int
) -> tuple[list[tuple[int, float]], str]:
    start = release_epoch - _BASELINE_LOOKBACK_SEC
    end = release_epoch + max(REACTION_WINDOWS_MIN) * 60 + _TAIL_MARGIN_SEC
    url = _yahoo_url(symbol, start, end) if venue == "YAHOO" else _binance_url(symbol, start, end)
    try:
        payload = fetch(url)
        raw_hash = hashlib.sha256(
            json.dumps(payload, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
        ).hexdigest()
        bars = (
            parse_yahoo_chart_closes(payload) if venue == "YAHOO" else parse_binance_klines(payload)
        )
    except Exception as exc:
        raise _TransientFetchError(f"{venue}:{symbol}: {type(exc).__name__}") from exc
    return bars, raw_hash


def collect_macro_reactions(
    events: Iterable[Mapping[str, Any]],
    now: datetime,
    config: MacroReactionConfig,
) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    """Reaction rows + capture receipts for released events that still lack a reaction capture.

    Selection rules (each is a separate honest outcome, not a silent skip):

    * release + max-window + margin not yet elapsed  -> not selected (still inside the window)
    * release older than ``HISTORY_LIMIT_DAYS``      -> terminal ``UNAVAILABLE_HISTORY`` row
    * any axis transient failure                     -> event skipped this cycle (receipt ERROR)
    """
    fetch = config.fetch_json or (lambda url: _default_fetch_json(config, url))
    cutoff = now.astimezone(UTC) if now.tzinfo is not None else now.replace(tzinfo=UTC)
    captured_at = cutoff.isoformat(timespec="seconds").replace("+00:00", "Z")
    rows: list[dict[str, Any]] = []
    receipts: list[dict[str, Any]] = []
    processed = 0
    for event in events:
        if processed >= max(config.max_events_per_cycle, 0):
            break
        event_id = str(event.get("event_id") or "").strip()
        released = _instant(event.get("released_at_utc"))
        if not event_id or released is None or event.get("actual") is None:
            continue
        if event.get("reaction_captured_at_utc"):
            continue
        window_end = released.timestamp() + max(REACTION_WINDOWS_MIN) * 60 + _TAIL_MARGIN_SEC
        if window_end > cutoff.timestamp():
            continue
        processed += 1
        age_days = (cutoff - released).days
        if age_days > HISTORY_LIMIT_DAYS:
            row = {
                "event_id": event_id,
                "reactions": {},
                "reaction_quality": "UNAVAILABLE_HISTORY",
                "reaction_gaps": {
                    axis: f"5분봉 보존창({HISTORY_LIMIT_DAYS}일) 초과 — 발표 {age_days}일 경과"
                    for axis, *_rest in REACTION_AXES
                },
                "reaction_windows_min": list(REACTION_WINDOWS_MIN),
                "reaction_captured_at_utc": captured_at,
                "reaction_policy_version": REACTION_POLICY_VERSION,
            }
            rows.append(row)
            receipts.append({
                "event_id": event_id,
                "captured_at_utc": captured_at,
                "source_type": "DERIVED",
                "raw_sha256": hashlib.sha256(
                    f"UNAVAILABLE_HISTORY:{event_id}:{captured_at}".encode()
                ).hexdigest(),
            })
            continue
        release_epoch = int(released.timestamp())
        reactions: dict[str, float] = {}
        timeline: dict[str, dict[str, float | None]] = {}
        basis: dict[str, str] = {}
        gaps: dict[str, str] = {}
        provenance: dict[str, dict[str, Any]] = {}
        axis_hashes: list[str] = []
        try:
            for axis, venue, symbol, invert, basis_text in REACTION_AXES:
                bars, raw_hash = _axis_bars(fetch, venue, symbol, release_epoch)
                axis_hashes.append(raw_hash)
                computed = compute_reaction_points(bars, release_epoch)
                if computed is None:
                    # 정상 200 이지만 완결봉이 없는 응답(레이트리밋·일시 무데이터 포함)이다.
                    # 봉 부재를 단정하지 않고 그 사실을 그대로 적는다(A2).
                    gaps[axis] = "응답에 발표 직전 완결 5분봉 없음(빈 페이로드 가능)"
                    continue
                points = {
                    key: (round(-value, 4) if invert and value is not None else value)
                    for key, value in computed["points"].items()
                }
                timeline[axis] = points
                basis[axis] = basis_text
                # 측정 재현 근거(A3): 어느 봉을 기준으로 어느 봉을 읽었는지를 값과 함께 남긴다.
                provenance[axis] = {
                    "baseline_close": computed["baseline_close"],
                    "baseline_bar_end_epoch": computed["baseline_bar_end_epoch"],
                    "point_bar_end_epochs": computed["point_bar_end_epochs"],
                    "point_closes": computed["point_closes"],
                    "measurement": next(spec.to_dict() for spec in MACRO_REACTION_AXES if spec.axis == axis),
                    "raw_sha256": raw_hash,
                }
                headline = points.get(str(max(REACTION_WINDOWS_MIN)))
                if headline is not None:
                    reactions[axis] = headline
                else:
                    gaps[axis] = (
                        "확인 창(+30분) 가격 또는 변화율 유효성 미충족"
                        if computed["point_bar_end_epochs"].get("30") is not None
                        else "확인 창(+30분)을 커버하는 봉 없음"
                    )
        except _TransientFetchError as exc:
            receipts.append({
                "captured_at_utc": captured_at,
                "source": "MACRO_REACTION",
                "status": "ERROR",
                "event_id_skipped": event_id,
                "error_type": str(exc)[:200],
            })
            continue
        if not timeline:
            # 전 축이 빈 페이로드였다 — terminal 캡처로 영구 종결하지 않고 다음 사이클에 재시도한다
            # (A2: 일시 레이트리밋을 "봉 없음"으로 박제하던 경로 폐쇄).
            receipts.append({
                "captured_at_utc": captured_at,
                "source": "MACRO_REACTION",
                "status": "ERROR",
                "event_id_skipped": event_id,
                "error_type": "ALL_AXES_EMPTY_PAYLOAD",
            })
            continue
        quality = (
            "T30M_OBSERVED" if reactions and not gaps
            else "T30M_PARTIAL" if reactions
            else "T30M_MEASUREMENT_INVALID" if any(
                receipt["point_bar_end_epochs"].get("30") is not None for receipt in provenance.values()
            )
            else "T30M_WINDOW_MISSING"   # +5분만 관측 — 확인 창 봉이 어느 축에도 없음
        )
        rows.append({
            "event_id": event_id,
            "reactions": reactions,
            "reaction_timeline": timeline,
            "reaction_basis": basis,
            "reaction_gaps": gaps,
            "reaction_baselines": provenance,
            "reaction_quality": quality,
            "reaction_windows_min": list(REACTION_WINDOWS_MIN),
            "reaction_captured_at_utc": captured_at,
            "reaction_policy_version": REACTION_POLICY_VERSION,
        })
        receipts.append({
            "event_id": event_id,
            "captured_at_utc": captured_at,
            "source_type": "DERIVED",
            "raw_sha256": hashlib.sha256(":".join(axis_hashes).encode()).hexdigest(),
        })
    return rows, receipts


__all__ = [
    "HISTORY_LIMIT_DAYS",
    "MAX_EVENTS_PER_CYCLE",
    "REACTION_AXES",
    "REACTION_POLICY_VERSION",
    "REACTION_WINDOWS_MIN",
    "MacroReactionConfig",
    "collect_macro_reactions",
    "compute_reaction_points",
    "parse_binance_klines",
    "parse_yahoo_chart_closes",
]
