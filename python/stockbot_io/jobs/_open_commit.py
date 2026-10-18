"""오픈 데이터 수집 job 의 커밋 경로 — 파티션 하나 = 읽기 → 병합 → CAS 커밋 → gc (DAT-24).

데이터셋마다 병합 규칙만 다르고(이벤트 = 같은 원천 식별의 payload 비교 · 간선 = 내용 비교 · 재무 = 논리 사실의 값 비교 ·
feature = 첫 수신), 읽기·커밋·gc·계보는 같다. 행 dict 의 ``_rev`` 키(그 행을 만든 응답의 계보 한 줄)는 여기서 떼어
파티션 계보로만 옮긴다 — 한 파티션의 generation 계보 = 기존 계보 + 이번에 그 파티션 행을 만든 응답들.
"""

from __future__ import annotations

import hashlib
import json
from collections.abc import Callable, Iterable, Mapping
from dataclasses import dataclass, field
from decimal import Decimal
from pathlib import Path
from typing import Any

import stockcore

from ..manifest import gc_grace_ns_of, run_partition_gc
from ..normalize.events import merge_events
from ..normalize.relations import merge_relations
from .ingest_market_context import MAX_CONFLICT_LINES, commit_features_partition, merge_rows

REV_KEY = "_rev"


@dataclass
class PartitionOutcome:
    dataset: str
    partition: str
    rows: int
    added: list[dict[str, Any]] = field(default_factory=list)
    generation: int | None = None
    #: 커밋한 generation manifest 의 ``committed_at_ns``(lake 실시계). 커밋하지 않았으면(dry-run · 추가 0) None.
    committed_at_ns: int | None = None
    notes: list[str] = field(default_factory=list)
    gc: dict[str, Any] | None = None
    revisions: list[str] = field(default_factory=list)


def lineage_of(rows: Iterable[Mapping[str, Any]]) -> set[str]:
    """행들의 ``_rev`` 집합(행은 건드리지 않는다)."""
    return {str(row[REV_KEY]) for row in rows if row.get(REV_KEY)}


def split_lineage(rows: Iterable[dict[str, Any]]) -> tuple[list[dict[str, Any]], set[str]]:
    """행에서 ``_rev`` 를 **제자리에서** 떼어 (행, 계보) — lake 행 계약에 없는 키는 커밋되지 않는다.

    행 dict 은 수집기가 이번 커밋을 위해 만든 것이라 복사하지 않는다(DAT-24c: TNIC-3 한 해 66만 간선을 복사하면 같은 행이
    메모리에 세 벌 — 첫 실측 피크 2.85 GB).
    """
    out: list[dict[str, Any]] = []
    lineage: set[str] = set()
    for row in rows:
        rev = row.pop(REV_KEY, None)
        if rev:
            lineage.add(str(rev))
        out.append(row)
    return out, lineage


# ── 병합 규칙 ───────────────────────────────────────────────────────────────


def event_notes(reobserved: int, revised: list[str]) -> list[str]:
    notes = []
    if reobserved:
        notes.append(f"재관측 {reobserved}건 — 같은 payload, 첫 수신 유지")
    if revised:
        notes.append(f"정정 revision {len(revised)}건")
    return notes


def merge_event_rows(existing, rows):
    merged = merge_events(existing, rows)
    return merged.snapshot, merged.added, event_notes(merged.reobserved, merged.revised)


def merge_relation_rows(existing, rows):
    merged = merge_relations(existing, rows)
    notes = []
    if merged.reobserved:
        notes.append(f"재관측 간선 {merged.reobserved}건 — 같은 내용, 첫 수신 유지")
    if merged.revised:
        notes.append(f"재진술 revision {merged.revised}건(가중치·attrs·판정 노드가 바뀜)")
    return merged.snapshot, merged.added, notes


FUNDAMENTALS_LOGICAL = (
    "instrument_id",
    "source_id",
    "metric_id",
    "fiscal_start",
    "fiscal_end",
    "fiscal_kind",
    "unit",
)
FUNDAMENTALS_VALUE = ("value_raw", "value_scale", "currency")


def fundamentals_fact_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = 논리 사실 + 제출 + revision 의 해시(`dart_fundamentals.fact_id` 와 같은 모양)."""
    identity = {key: row[key] for key in FUNDAMENTALS_LOGICAL}
    for key in ("source_filing_id", "source_metric_id", "source_revision", "revision"):
        identity[key] = row[key]
    encoded = json.dumps(identity, sort_keys=True, separators=(",", ":"), ensure_ascii=False)
    return f"{row['source_id']}:fact:{hashlib.sha256(encoded.encode('utf-8')).hexdigest()}"


def merge_fundamental_rows(existing, rows):
    """as-filed 이력: 같은 논리 사실의 같은 값 = 재관측(첫 제출 유지), 다른 값 = 다음 revision(나중 제출이 정정).

    이미 더 늦게 공개된 revision 이 있는데 더 이른 제출이 뒤늦게 오면(오래된 분기를 나중에 채움) 쓰지 않고 사유만 —
    revision 순서가 공개 순서와 어긋나면 PIT 재생이 정정 전 값을 정정 뒤 값으로 읽는다.
    """
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in FUNDAMENTALS_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = held = 0
    ordered = sorted(
        rows,
        key=lambda r: (r["available_at_ns"] or 0, r["available_date"] or "", r["source_filing_id"]),
    )
    for source in ordered:
        key = tuple(source[c] for c in FUNDAMENTALS_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        if previous is not None:
            if all(previous[c] == row[c] for c in FUNDAMENTALS_VALUE):
                reobserved += 1
                continue
            if (row["available_at_ns"] or 0) < (previous["available_at_ns"] or 0):
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["fact_id"]
            revised += 1
        row["fact_id"] = fundamentals_fact_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(
        key=lambda r: (
            r["instrument_id"],
            r["fiscal_end"],
            r["metric_id"],
            r["revision"],
            r["fact_id"],
        )
    )
    notes = []
    if reobserved:
        notes.append(f"재관측 사실 {reobserved}건 — 같은 값, 첫 제출 유지")
    if revised:
        notes.append(f"as-filed 정정 revision {revised}건(나중 제출의 다른 값)")
    if held:
        notes.append(f"더 이른 제출이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


def feature_notes(reobserved: int, conflicts: list[str]) -> list[str]:
    notes = []
    if reobserved:
        notes.append(f"재관측 {reobserved}행 — 같은 값, 첫 수신 유지")
    notes.extend(conflicts[:MAX_CONFLICT_LINES])
    if len(conflicts) > MAX_CONFLICT_LINES:
        notes.append(f"충돌 {len(conflicts) - MAX_CONFLICT_LINES}행 더 — 첫 수신 유지")
    return notes


def merge_feature_rows(existing, rows):
    snapshot, added, reobserved, conflicts = merge_rows(existing, rows)
    snapshot.sort(key=lambda r: (r["instrument_id"], r["feature_id"], int(r["ts_ns"])))
    return snapshot, added, feature_notes(reobserved, conflicts)


#: `daily_values` 의 논리 사실 — 같은 원천·시장·티커·세션·지표(`stock_domain::canonical`
#: `daily_value_logical_key`).
DAILY_VALUE_LOGICAL = ("source_id", "market", "instrument_id", "session_date", "metric_id")


def daily_value_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = ``원천:시장:티커:세션:지표:revision`` (`stock_domain::canonical::daily_value_id`)."""
    return (
        f"{row['source_id']}:{row['market']}:{row['instrument_id']}:{row['session_date']}"
        f":{row['metric_id']}:{row['revision']}"
    )


def _daily_value(row: Mapping[str, Any]) -> tuple[Any, ...]:
    """비교하는 값 — 정확한 십진 값(자릿수 표기와 무관)·거래량·기준·통화."""
    return (
        Decimal(int(row["value_raw"])).scaleb(-int(row["value_scale"])),
        row["volume"],
        row["basis"],
        row["currency"],
    )


def merge_daily_value_rows(existing, rows):
    """세션 값: 같은 값 = 재관측(첫 수신 유지), 다른 값 = 다음 revision(나중 수신이 정정, ``supersedes``).

    이미 더 늦게 받은 revision 이 있는데 더 이른 관측이 뒤늦게 오면 쓰지 않고 사유만 남긴다 — 읽는 쪽은 판단 시각까지
    받은 가장 높은 revision 을 읽으므로(`daily_values.rs`), revision 순서가 수신 순서와 어긋나면 정정 전 값을 정정 뒤
    값으로 읽는다. 새 행의 ``revision``·``supersedes``·``value_id`` 는 여기서 정한다.
    """
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in DAILY_VALUE_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = held = 0
    ordered = sorted(
        rows, key=lambda r: (r["available_at_ns"], r["instrument_id"], r["session_date"])
    )
    for source in ordered:
        key = tuple(source[c] for c in DAILY_VALUE_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        row["revision"] = 0
        row["supersedes"] = None
        if previous is not None:
            if _daily_value(previous) == _daily_value(row):
                reobserved += 1
                continue
            if row["available_at_ns"] < previous["available_at_ns"]:
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["value_id"]
            revised += 1
        row["value_id"] = daily_value_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(
        key=lambda r: (r["instrument_id"], r["session_date"], r["metric_id"], r["revision"])
    )
    notes = []
    if reobserved:
        notes.append(f"재관측 세션 값 {reobserved}건 — 같은 값, 첫 수신 유지")
    if revised:
        notes.append(f"정정 revision {revised}건(나중 수신의 다른 값)")
    if held:
        notes.append(f"더 이른 관측이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


INVESTOR_FLOW_LOGICAL = ("source_id", "market", "instrument_id", "session_date")
#: 비교하는 값 칸 — 15군 × (매수·매도 수량, 매수·매도·순매수 금액) + 원천 단위(`stock_domain::canonical::INVESTOR_FLOW_*`).
INVESTOR_FLOW_VALUES = (
    "source_value_unit",
    *(
        f"{group}_{name}"
        for group in (
            "foreign", "foreign_registered", "foreign_unregistered", "individual", "institution",
            "securities", "investment_trust", "private_fund", "bank", "insurance", "merchant_bank",
            "pension", "other_financial", "other_corporation", "other",
        )
        for name in ("buy_qty", "sell_qty", "buy_value", "sell_value", "net_value")
    ),
)


def investor_flow_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = ``원천:시장:티커:세션:revision`` (`stock_domain::canonical::investor_flow_id`)."""
    return (
        f"{row['source_id']}:{row['market']}:{row['instrument_id']}:{row['session_date']}"
        f":{row['revision']}"
    )


def merge_investor_flow_rows(existing, rows):
    """세션 수급: 같은 값 = 재관측(첫 수신 유지 — 정기 수집이 반입분과 같은 값이면 ``BACKFILL`` 행이 남는다), 다른 값 =
    다음 revision(나중 수신, ``supersedes``). 더 이른 관측이 뒤늦게 오면 쓰지 않고 사유만(`merge_daily_value_rows` 와 같은 이유)."""
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in INVESTOR_FLOW_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = held = 0
    ordered = sorted(rows, key=lambda r: (r["available_at_ns"], r["instrument_id"], r["session_date"]))
    for source in ordered:
        key = tuple(source[c] for c in INVESTOR_FLOW_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        row["revision"] = 0
        row["supersedes"] = None
        if previous is not None:
            if all(previous[c] == row[c] for c in INVESTOR_FLOW_VALUES):
                reobserved += 1
                continue
            if row["available_at_ns"] < previous["available_at_ns"]:
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["flow_id"]
            revised += 1
        row["flow_id"] = investor_flow_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(key=lambda r: (r["instrument_id"], r["session_date"], r["revision"]))
    notes = []
    if reobserved:
        notes.append(f"재관측 세션 수급 {reobserved}건 — 같은 값, 첫 수신 유지")
    if revised:
        notes.append(f"정정 revision {revised}건(나중 수신의 다른 값)")
    if held:
        notes.append(f"더 이른 관측이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


#: `volume_profiles` 의 논리 사실 — 시장·티커·세션 하나에 매물대 하나(`stock_domain::canonical`
#: `volume_profile_logical_key`).
VOLUME_PROFILE_LOGICAL = ("market", "instrument_id", "session_date")
#: 봉 원천의 우선순위 — 더 고운 봉이 더 굵은 봉을 정정하고, 그 반대는 하지 않는다.
VOLUME_PROFILE_SOURCE_RANK = {"M5": 0, "M1": 1}


def volume_profile_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = ``시장:티커:세션:r<revision>`` (`stock_domain::canonical::volume_profile_id`)."""
    return f"{row['market']}:{row['instrument_id']}:{row['session_date']}:r{row['revision']}"


def _volume_profile(row: Mapping[str, Any]) -> tuple[Any, ...]:
    """비교하는 값 — 격자·칸·합·봉 수·시각·품질(행 id·시계·계보는 제외)."""
    return (
        row["bar_source"],
        int(row["price_scale"]),
        int(row["bin_width"]),
        int(row["first_bin"]),
        tuple(int(v) for v in row["volumes"]),
        int(row["total_volume"]),
        int(row["session_bars"]),
        int(row["first_bar_ns"]),
        int(row["last_bar_ns"]),
        row["quality"],
    )


def merge_volume_profile_rows(existing, rows):
    """세션 매물대: 같은 값 = 재관측(첫 수신 유지), 다른 값 = 다음 revision(``supersedes``).

    더 굵은 봉(``M5`` 보관본)은 이미 있는 더 고운 봉(``M1``)의 매물대를 정정하지 않는다 — 쓰지 않고 사유만 남긴다.
    더 이른 관측이 더 늦은 revision 뒤에 오는 경우도 `daily_values` 와 같이 쓰지 않는다. 새 행의 ``revision``·
    ``supersedes``·``profile_id`` 는 여기서 정한다.
    """
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in VOLUME_PROFILE_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = coarser = held = 0
    ordered = sorted(rows, key=lambda r: (r["available_at_ns"], r["instrument_id"], r["session_date"]))
    for source in ordered:
        key = tuple(source[c] for c in VOLUME_PROFILE_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        row["revision"] = 0
        row["supersedes"] = None
        if previous is not None:
            if _volume_profile(previous) == _volume_profile(row):
                reobserved += 1
                continue
            if VOLUME_PROFILE_SOURCE_RANK[row["bar_source"]] < VOLUME_PROFILE_SOURCE_RANK[previous["bar_source"]]:
                coarser += 1
                continue
            if row["available_at_ns"] < previous["available_at_ns"]:
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["profile_id"]
            revised += 1
        row["profile_id"] = volume_profile_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(key=lambda r: (r["instrument_id"], r["session_date"], r["revision"]))
    notes = []
    if reobserved:
        notes.append(f"재관측 매물대 {reobserved}건 — 같은 값, 첫 수신 유지")
    if revised:
        notes.append(f"정정 revision {revised}건(나중 수신의 다른 값)")
    if coarser:
        notes.append(f"더 굵은 봉(M5)이 이미 있는 M1 매물대를 정정하려 함 {coarser}건 — 쓰지 않음")
    if held:
        notes.append(f"더 이른 관측이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


#: `session_deltas` 의 논리 사실 — 시장·티커·세션·방법 하나에 거래량 차 하나(`stock_domain::canonical`
#: `session_delta_logical_key`). 근사(``APPROX_BARS``)와 실측(``MEASURED_FLOW``)은 서로 정정하지 않는다.
SESSION_DELTA_LOGICAL = ("market", "instrument_id", "session_date", "method")
#: 비교하는 값 칸 — 행 id·시계·``source_revision`` 을 뺀 전부.
SESSION_DELTA_VALUES = (
    "resolution", "side_source", "buy_volume", "sell_volume", "other_volume", "path_high", "path_low",
    "units", "bars_volume", "first_unit_ns", "last_unit_ns", "rule", "source_id", "quality",
)  # fmt: skip
#: 해상도의 우선순위 — 더 고운 봉이 더 굵은 봉을 정정하고, 그 반대는 하지 않는다(`VOLUME_PROFILE_SOURCE_RANK` 와 같은
#: 규칙). ``S1``(실측)은 방법이 키에 있어 봉 행과 만나지 않는다.
SESSION_DELTA_RESOLUTION_RANK = {"M5": 0, "M1": 1, "S1": 2}


def session_delta_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = ``시장:티커:세션:방법:r<revision>`` (`stock_domain::canonical::session_delta_id`)."""
    return (
        f"{row['market']}:{row['instrument_id']}:{row['session_date']}:{row['method']}"
        f":r{row['revision']}"
    )


def merge_session_delta_rows(existing, rows):
    """세션 거래량 차(CVD): 같은 값 = 재관측(첫 수신 유지), 다른 값 = 다음 revision(``supersedes``).

    근사 행의 더 굵은 봉(``M5`` 보관본)은 이미 있는 더 고운 봉(``M1``)의 행을 정정하지 않는다 — 쓰지 않고 사유만 남긴다.
    더 이른 관측이 더 늦은 revision 뒤에 오는 경우도 `daily_values` 와 같이 쓰지 않는다. 새 행의 ``revision``·
    ``supersedes``·``delta_id`` 는 여기서 정한다(`merge_volume_profile_rows` 와 같은 규칙).
    """
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in SESSION_DELTA_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = coarser = held = 0
    ordered = sorted(rows, key=lambda r: (r["available_at_ns"], r["instrument_id"], r["session_date"]))
    for source in ordered:
        key = tuple(source[c] for c in SESSION_DELTA_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        row["revision"] = 0
        row["supersedes"] = None
        if previous is not None:
            if all(previous[c] == row[c] for c in SESSION_DELTA_VALUES):
                reobserved += 1
                continue
            rank = SESSION_DELTA_RESOLUTION_RANK
            if rank[row["resolution"]] < rank[previous["resolution"]]:
                coarser += 1
                continue
            if row["available_at_ns"] < previous["available_at_ns"]:
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["delta_id"]
            revised += 1
        row["delta_id"] = session_delta_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(key=lambda r: (r["instrument_id"], r["session_date"], r["method"], r["revision"]))
    notes = []
    if reobserved:
        notes.append(f"재관측 세션 거래량 차 {reobserved}건 — 같은 값, 첫 수신 유지")
    if revised:
        notes.append(f"정정 revision {revised}건(나중 수신의 다른 값)")
    if coarser:
        notes.append(f"더 굵은 봉(M5)이 이미 있는 M1 거래량 차를 정정하려 함 {coarser}건 — 쓰지 않음")
    if held:
        notes.append(f"더 이른 관측이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


#: `regular_session_values` 의 논리 사실 — 같은 작성기·시장·티커·세션(`stock_domain::canonical`
#: `regular_session_value_logical_key`).
REGULAR_SESSION_LOGICAL = ("source_id", "market", "instrument_id", "session_date")
#: 비교하는 값 칸 — 다르면 다음 revision(분봉 정정·작성 규칙 판 올림).
REGULAR_SESSION_VALUES = (
    "regular_volume", "regular_value", "value_scale", "derivation", "daily_volume", "parts_gap",
    "regular_minutes", "extended_minutes", "rule",
)


def regular_session_value_id(row: Mapping[str, Any]) -> str:
    """불변 행 id = ``작성기:시장:티커:세션:revision`` (`stock_domain::canonical::regular_session_value_id`)."""
    return (
        f"{row['source_id']}:{row['market']}:{row['instrument_id']}:{row['session_date']}"
        f":{row['revision']}"
    )


def merge_regular_session_value_rows(existing, rows):
    """정규장 하루(커널 거래량): 같은 값 = 재관측(첫 작성 유지), 다른 값 = 다음 revision(나중 작성, ``supersedes``).
    더 이른 작성이 뒤늦게 오면 쓰지 않고 사유만(`merge_daily_value_rows` 와 같은 이유)."""
    merged = [dict(row) for row in existing]
    latest: dict[tuple[Any, ...], dict[str, Any]] = {}
    for row in merged:
        key = tuple(row[c] for c in REGULAR_SESSION_LOGICAL)
        if key not in latest or row["revision"] > latest[key]["revision"]:
            latest[key] = row
    added: list[dict[str, Any]] = []
    reobserved = revised = held = 0
    ordered = sorted(rows, key=lambda r: (r["available_at_ns"], r["instrument_id"], r["session_date"]))
    for source in ordered:
        key = tuple(source[c] for c in REGULAR_SESSION_LOGICAL)
        previous = latest.get(key)
        row = dict(source)
        row["revision"] = 0
        row["supersedes"] = None
        if previous is not None:
            if all(previous[c] == row[c] for c in REGULAR_SESSION_VALUES):
                reobserved += 1
                continue
            if row["available_at_ns"] < previous["available_at_ns"]:
                held += 1
                continue
            row["revision"] = int(previous["revision"]) + 1
            row["supersedes"] = previous["row_id"]
            revised += 1
        row["row_id"] = regular_session_value_id(row)
        merged.append(row)
        added.append(row)
        latest[key] = row
    merged.sort(key=lambda r: (r["instrument_id"], r["session_date"], r["revision"]))
    notes = []
    if reobserved:
        notes.append(f"재관측 정규장 하루 {reobserved}건 — 같은 값, 첫 작성 유지")
    if revised:
        notes.append(f"정정 revision {revised}건(나중 작성의 다른 값)")
    if held:
        notes.append(f"더 이른 작성이 뒤늦게 옴 {held}건 — revision 순서를 지키려 쓰지 않음")
    return merged, added, notes


def merge_sec_fetch_receipt_rows(existing, rows):
    """``sec_fetch_receipts.v1`` (SB-54): a receipt is one read and never restated — the union by
    ``receipt_id``; the same id with other values is a writer defect, refused."""
    held = {row["receipt_id"]: row for row in existing}
    added = []
    for row in rows:
        before = held.get(row["receipt_id"])
        if before is None:
            held[row["receipt_id"]] = row
            added.append(row)
        elif before != row:
            raise ValueError(f"receipt {row['receipt_id']} 가 다른 값으로 다시 왔다")
    snapshot = sorted(held.values(), key=lambda row: row["receipt_id"])
    return snapshot, added, []


MERGES: dict[str, Callable[[list, list], tuple[list, list, list[str]]]] = {
    "events": merge_event_rows,
    "relations": merge_relation_rows,
    "fundamentals": merge_fundamental_rows,
    "features": merge_feature_rows,
    "daily_values": merge_daily_value_rows,
    "investor_flows": merge_investor_flow_rows,
    "volume_profiles": merge_volume_profile_rows,
    "session_deltas": merge_session_delta_rows,
    "regular_session_values": merge_regular_session_value_rows,
    "sec_fetch_receipts": merge_sec_fetch_receipt_rows,
    # A KR day-list receipt is one read too: the same never-restated union.
    "dart_list_receipts": merge_sec_fetch_receipt_rows,
}


#: Datasets whose merge runs in Rust with the read and the commit (`stockcore.rows_snapshot_commit`); the
#: Python rules above are the originals it ports (parity: tests/unit/test_rows_snapshot_commit.py).
#: ``options_chain`` (DESK-1018 §5.6) was born in Rust and has no Python original: one observation per
#: (source, series, session, snapshot), a different value later is the next revision (rows_commit.rs Spec).
RUST_MERGED = frozenset(
    {"relations", "fundamentals", "daily_values", "investor_flows", "volume_profiles", "session_deltas",
     "options_chain", "regular_session_values", "sec_fetch_receipts", "dart_list_receipts"}
)  # fmt: skip


# ── 파티션 하나 ─────────────────────────────────────────────────────────────


def commit_partition(
    lake_root: Path,
    dataset: str,
    partition: str,
    rows: list[dict[str, Any]],
    *,
    writer_id: str,
    dry_run: bool,
    gc_args: Any,
    now_ns: Callable[[], int],
    label: str,
) -> PartitionOutcome:
    """읽기 → 병합 → (dry-run 이 아니면) 커밋 → gc. lake 쪽 실패는 ``RuntimeError``/``ValueError``/``OSError``."""
    clean, lineage = split_lineage(rows)
    outcome = PartitionOutcome(dataset, partition, len(clean), revisions=sorted(lineage))
    if dataset == "features":
        # Read, merge (merge_feature_rows' rule and order) and commit in one Rust call: the committed
        # rows never become Python dicts (lead 46 2026-10-13 memory inventory #3). A dry run plans and
        # validates the next generation without writing.
        done = commit_features_partition(
            lake_root, partition, clean, lineage, writer_id=writer_id, instrument_first=True,
            write=not dry_run,
        )  # fmt: skip
        outcome.added = list(done["added"])
        outcome.notes = feature_notes(int(done["reobserved"]), list(done["conflicts"]))
        if done["commit"] is None:
            return outcome
        return _committed(outcome, done["commit"], lake_root, dataset, partition, gc_args, now_ns, label)
    if dataset in RUST_MERGED:
        # Read, merge (the rule of MERGES[dataset], ported) and commit in one Rust call; only the appended
        # rows come back (stockcore.rows_snapshot_commit, lead 46 2026-10-13 memory inventory #3).
        done = stockcore.rows_snapshot_commit(
            str(lake_root), dataset, partition, clean, sorted(lineage), writer_id=writer_id, write=not dry_run
        )  # fmt: skip
        outcome.added = list(done["added"])
        outcome.notes = list(done["notes"])
        if done["commit"] is None:
            return outcome
        return _committed(outcome, done["commit"], lake_root, dataset, partition, gc_args, now_ns, label)
    if dataset == "events":
        # Read, merge (merge_event_rows' kernel, stock_data::rows_merge::events) and commit in one Rust call;
        # only the appended rows come back (stockcore.merge_snapshot_commit, lead 46 2026-10-13 memory inventory #3).
        done = stockcore.merge_snapshot_commit(
            str(lake_root), dataset, partition, clean, sorted(lineage), rule="events", writer_id=writer_id,
            write=not dry_run,
        )  # fmt: skip
        outcome.added = list(done["added"])
        outcome.notes = event_notes(int(done["reobserved"]), list(done["revised"]))
        if done["commit"] is None:
            return outcome
        return _committed(outcome, done["commit"], lake_root, dataset, partition, gc_args, now_ns, label)
    # Every MERGES dataset is read, merged and committed in Rust above (features · RUST_MERGED · events); the
    # Python rules stay only as the originals the parity tests compare (memory inventory §2 #20, 84 10-15 —
    # no partition is read into dicts here any more).
    raise ValueError(f"{dataset}: no Rust merge path — commit_partition merges only {sorted(MERGES)}")


def _committed(
    outcome: PartitionOutcome,
    result: Mapping[str, Any],
    lake_root: Path,
    dataset: str,
    partition: str,
    gc_args: Any,
    now_ns: Callable[[], int],
    label: str,
) -> PartitionOutcome:
    """A durable commit's generation and clock on ``outcome``, then the partition's gc."""
    outcome.generation = int(result["generation"])
    committed_at = result.get("committed_at_ns")
    outcome.committed_at_ns = int(committed_at) if committed_at is not None else None
    if not getattr(gc_args, "no_gc", False):
        outcome.gc = run_partition_gc(
            lake_root,
            dataset,
            partition,
            label=label,
            grace_ns=gc_grace_ns_of(gc_args.gc_grace_hours),
            now_ns=now_ns(),
            pin_registry=Path(gc_args.pin_registry) if gc_args.pin_registry else None,
            pin_evidence=Path(gc_args.pin_evidence) if gc_args.pin_evidence else None,
            pin_binding_sha256=gc_args.pin_binding_sha256,
            pin_authority_db=Path(gc_args.pin_authority_db) if gc_args.pin_authority_db else None,
        )
    return outcome


__all__ = [
    "DAILY_VALUE_LOGICAL",
    "FUNDAMENTALS_LOGICAL",
    "INVESTOR_FLOW_LOGICAL",
    "INVESTOR_FLOW_VALUES",
    "MERGES",
    "REV_KEY",
    "SESSION_DELTA_LOGICAL",
    "SESSION_DELTA_RESOLUTION_RANK",
    "SESSION_DELTA_VALUES",
    "VOLUME_PROFILE_LOGICAL",
    "PartitionOutcome",
    "commit_partition",
    "daily_value_id",
    "event_notes",
    "fundamentals_fact_id",
    "investor_flow_id",
    "lineage_of",
    "merge_daily_value_rows",
    "merge_event_rows",
    "merge_feature_rows",
    "merge_fundamental_rows",
    "merge_investor_flow_rows",
    "merge_relation_rows",
    "merge_sec_fetch_receipt_rows",
    "merge_session_delta_rows",
    "merge_volume_profile_rows",
    "session_delta_id",
    "split_lineage",
    "volume_profile_id",
]
