"""시장 공용 관심종목 원장과 수명주기 전이.

KR/US 실행 계층이 같은 ``watchlist.json`` 스키마를 쓰되 서로의 전략 계층을 import하지 않도록
저장·등록·제거·분류 같은 시장 중립 동작만 커널에 둔다. 후보 선별 정책과 전략 태그 해석은
``trade.strategy.watchlist``가 계속 소유한다.
"""
from __future__ import annotations

import math
import threading
from dataclasses import dataclass, replace
from datetime import date
from pathlib import Path

from stockbot.shared.contracts.watchlist import (
    WATCHLIST_ACTION_REENTRY_WAIT,
    WATCHLIST_ACTION_SETUP_WAIT,
    WATCHLIST_ACTION_STATE_MAX_LEN,
    WATCHLIST_CLASSIFICATION_CORE_ADMISSION,
    WATCHLIST_CLASSIFICATION_MAX_LEN,
    WATCHLIST_LEGACY_CLASSIFICATION_REENTRY,
    WATCHLIST_LEGACY_CLASSIFICATION_SETUP_WAIT,
    WatchlistRegistrationProvenance,
)
from stockbot.shared.utils.atomic_json import read_json_or_none, write_json

__all__ = [
    "BULK_REGISTRATION_PREFIXES",
    "CURATION_WRITE_LOCK",
    "REGISTRATION_SOURCES",
    "WatchlistCurationStore",
    "WatchlistRecord",
    "WatchlistStoreError",
    "add_registration",
    "is_bulk_registration",
    "is_persistent_watchlist_record",
    "prune",
    "remove_registration",
    "set_action_state",
    "set_classification",
    "update_note",
]

CURATION_WRITE_LOCK = threading.Lock()
_WATCHLIST_SCHEMA_VERSION = 1
REGISTRATION_SOURCES = ("auto", "manual")


class WatchlistStoreError(Exception):
    """관심종목 원장이 손상되었거나 지원하지 않는 형식임."""


def is_persistent_watchlist_record(record: WatchlistRecord) -> bool:
    """기업 투자 가설이 붙은 장기 관찰 종목인가.

    이 판정은 stale·개별 매매 셋업 무효화·구정책 정리 같은 **수명주기 자동 제거**만 막는다.
    운영자 직접 제거와 상폐/부도급 기업 가설 붕괴는 별도 명시 경로에서 계속 허용한다.
    """
    return record.classification == WATCHLIST_CLASSIFICATION_CORE_ADMISSION


def _require_date(value: object, field_name: str) -> str:
    value_text = "" if value is None else str(value)
    try:
        date.fromisoformat(value_text)
    except ValueError as exc:
        raise WatchlistStoreError(
            f"{field_name} must be an ISO date, got {value!r}"
        ) from exc
    return value_text


def _require_opt_date(value: object, field_name: str) -> str | None:
    if value is None or value == "":
        return None
    return _require_date(value, field_name)


@dataclass(frozen=True)
class WatchlistRecord:
    """시장 중립 관심종목 큐레이션 레코드."""

    symbol: str
    registered_at: str
    registration_source: str
    registration_reason: str
    last_seen: str
    active: bool = True
    scan_strategy: str | None = None
    capture_price: float | None = None
    removed_at: str | None = None
    removal_reason: str | None = None
    user_note: str | None = None
    # 안정 축: 기업 자체를 왜 계속 관찰하는가. 동적 매매 상태를 넣지 않는다.
    classification: str | None = None
    # 동적 축: 지금 다음에 취할 행동. 포지션/주문 체결 사실의 정본은 아니다.
    action_state: str | None = None
    registration_provenance: WatchlistRegistrationProvenance | None = None

    def __post_init__(self) -> None:
        if not self.symbol:
            raise WatchlistStoreError("symbol required")
        if self.registration_source not in REGISTRATION_SOURCES:
            raise WatchlistStoreError(
                f"{self.symbol}: registration_source must be one of {REGISTRATION_SOURCES}, "
                f"got {self.registration_source!r}"
            )
        _require_date(self.registered_at, "registered_at")
        _require_date(self.last_seen, "last_seen")
        _require_opt_date(self.removed_at, "removed_at")
        if not self.active and self.removed_at is None:
            raise WatchlistStoreError(f"{self.symbol}: inactive record must have removed_at")
        if self.active and self.removed_at is not None:
            raise WatchlistStoreError(f"{self.symbol}: active record must not have removed_at")
        if self.user_note is not None and len(self.user_note) > 1000:
            raise WatchlistStoreError(f"{self.symbol}: user_note exceeds 1000 characters")
        if (
            self.classification is not None
            and len(self.classification) > WATCHLIST_CLASSIFICATION_MAX_LEN
        ):
            raise WatchlistStoreError(
                f"{self.symbol}: classification exceeds "
                f"{WATCHLIST_CLASSIFICATION_MAX_LEN} characters"
            )
        if self.action_state is not None and len(self.action_state) > WATCHLIST_ACTION_STATE_MAX_LEN:
            raise WatchlistStoreError(
                f"{self.symbol}: action_state exceeds "
                f"{WATCHLIST_ACTION_STATE_MAX_LEN} characters"
            )
        if (
            self.registration_provenance is not None
            and self.registration_provenance.symbol != self.symbol
        ):
            raise WatchlistStoreError(
                f"{self.symbol}: registration provenance symbol must match record"
            )

    def to_dict(self) -> dict:
        return {
            "symbol": self.symbol,
            "registered_at": self.registered_at,
            "registration_source": self.registration_source,
            "registration_reason": self.registration_reason,
            "last_seen": self.last_seen,
            "active": self.active,
            "scan_strategy": self.scan_strategy,
            "capture_price": self.capture_price,
            "removed_at": self.removed_at,
            "removal_reason": self.removal_reason,
            "user_note": self.user_note,
            "classification": self.classification,
            "action_state": self.action_state,
            "registration_provenance": (
                self.registration_provenance.to_dict()
                if self.registration_provenance is not None
                else None
            ),
        }

    @classmethod
    def from_dict(cls, data: dict) -> WatchlistRecord:
        if not isinstance(data, dict):
            raise WatchlistStoreError(f"watchlist record is not an object: {data!r}")
        classification = (
            None if data.get("classification") is None else str(data["classification"])
        )
        action_state = None if data.get("action_state") is None else str(data["action_state"])
        # v1 migration: 행동 코드가 기업 가설 축에 있던 레코드는 메모리에서 즉시 두 축으로 분리한다.
        # 파일 version 은 additive v1 을 유지하므로, 다음 정상 save 때 새 형상으로 자연스럽게 영속된다.
        if classification == WATCHLIST_LEGACY_CLASSIFICATION_SETUP_WAIT:
            classification = None
            action_state = action_state or WATCHLIST_ACTION_SETUP_WAIT
        elif classification == WATCHLIST_LEGACY_CLASSIFICATION_REENTRY:
            classification = None
            action_state = action_state or WATCHLIST_ACTION_REENTRY_WAIT
        try:
            return cls(
                symbol=str(data["symbol"]),
                registered_at=str(data["registered_at"]),
                registration_source=str(data["registration_source"]),
                registration_reason=str(data.get("registration_reason", "")),
                last_seen=str(data["last_seen"]),
                active=bool(data["active"]),
                scan_strategy=(
                    None if data.get("scan_strategy") is None else str(data["scan_strategy"])
                ),
                capture_price=(
                    None if data.get("capture_price") is None else float(data["capture_price"])
                ),
                removed_at=(
                    None if data.get("removed_at") is None else str(data["removed_at"])
                ),
                removal_reason=(
                    None
                    if data.get("removal_reason") is None
                    else str(data["removal_reason"])
                ),
                user_note=(None if data.get("user_note") is None else str(data["user_note"])),
                classification=classification,
                action_state=action_state,
                registration_provenance=(
                    None
                    if data.get("registration_provenance") is None
                    else WatchlistRegistrationProvenance.from_dict(
                        data["registration_provenance"]
                    )
                ),
            )
        except (KeyError, TypeError, ValueError) as exc:
            raise WatchlistStoreError(
                f"corrupt watchlist record {data.get('symbol')!r}: {exc}"
            ) from exc


class WatchlistCurationStore:
    """관심종목 큐레이션 맵을 원자적으로 영속하고 로드함."""

    def __init__(self, path: str | Path) -> None:
        self._path = Path(path)

    @property
    def path(self) -> Path:
        return self._path

    def load(self) -> dict[str, WatchlistRecord]:
        try:
            data = read_json_or_none(self._path)
        except (ValueError, TypeError, RecursionError) as exc:
            raise WatchlistStoreError(
                f"watchlist file is not valid JSON ({self._path}): {exc}"
            ) from exc
        except OSError as exc:
            raise WatchlistStoreError(
                f"watchlist file could not be read ({self._path}): {exc}"
            ) from exc
        if data is None:
            return {}
        if not isinstance(data, dict):
            raise WatchlistStoreError(f"watchlist file is not a JSON object: {self._path}")
        version = data.get("version")
        if version != _WATCHLIST_SCHEMA_VERSION:
            raise WatchlistStoreError(
                f"watchlist schema version {version!r} != expected "
                f"{_WATCHLIST_SCHEMA_VERSION} ({self._path}) — refusing to load an "
                "unrecognized watchlist file"
            )
        raw = data.get("records")
        if not isinstance(raw, dict):
            raise WatchlistStoreError(
                f"watchlist 'records' is not an object: {self._path}"
            )
        records: dict[str, WatchlistRecord] = {}
        for symbol, row in raw.items():
            record = WatchlistRecord.from_dict(row)
            if record.symbol != symbol:
                raise WatchlistStoreError(
                    f"watchlist key {symbol!r} != record symbol {record.symbol!r} "
                    "(corrupt store)"
                )
            records[symbol] = record
        return records

    def save(self, records: dict[str, WatchlistRecord]) -> None:
        write_json(
            self._path,
            {
                "version": _WATCHLIST_SCHEMA_VERSION,
                "records": {symbol: record.to_dict() for symbol, record in records.items()},
            },
        )

    def active_symbols(self, records: dict[str, WatchlistRecord]) -> tuple[str, ...]:
        return tuple(symbol for symbol, record in records.items() if record.active)

    def seed_eligible_symbols(
        self, records: dict[str, WatchlistRecord]
    ) -> tuple[str, ...]:
        """스캔 seed 로 **올려도 되는** active 심볼(= 매매 후보가 될 수 있는 것).

        :meth:`active_symbols` 와 분리하는 이유(owner 2026-09-04 "매매 주문이 관심종목 노이즈에서
        발생 안 하게끔 근본 철저하게 분리"): 관심종목 원장은 두 성격이 섞인 곳이다.

        * **선별 등록** — screener/maturation/deep_entry 자격을 통과했거나, 시나리오가 실제로
          등록됐다 미체결로 끝났거나, 사람이 직접 넣은 것. "이 종목을 노린다"는 판단이 들어 있다.
        * **일괄 등록** — 그날 스캔에 잡힌 것을 전량 담아 둔 관측 풀(:data:`BULK_REGISTRATION_PREFIXES`).
          판단이 아니라 **관측 대상**이며, 여기엔 노이즈가 섞여 있는 것이 정상이다.

        스캔 seed 는 "universe 필터에서 탈락했지만 우리가 노리는 종목을 구제한다"는 장치다
        (``scan_orchestrator._prepare_seed_scouts``). 일괄 등록분까지 seed 로 올리면 **등록 정책이
        곧 매매 정책이 되어**, 관심종목을 넓히는 순간 매매 후보가 같이 넓어지고 후보→등록→seed→후보
        피드백까지 생긴다. 그래서 seed 자격은 선별 등록분으로 제한한다.

        관측 용도(시세 폴·외부 컨텍스트·화면)는 :meth:`active_symbols` 를 그대로 쓴다 — 일괄 등록분을
        빼지 않는다. 넓게 지켜보는 것이 애초에 일괄 등록의 목적이기 때문이다.
        """
        return tuple(
            symbol
            for symbol, record in records.items()
            if record.active and not is_bulk_registration(record.registration_reason)
        )


# 일괄(관측 풀) 등록 사유 접두사. 이 사유로 들어온 기록은 관측 대상일 뿐 매매 후보가 아니다.
BULK_REGISTRATION_PREFIXES: tuple[str, ...] = ("us_scan:",)


def is_bulk_registration(reason: object) -> bool:
    """등록 사유가 일괄(관측 풀) 계열인가."""
    return isinstance(reason, str) and reason.startswith(BULK_REGISTRATION_PREFIXES)


def add_registration(
    records: dict[str, WatchlistRecord],
    symbol: str,
    source: str,
    reason: str,
    *,
    on_date: str,
    capture_price: float | None = None,
    scan_strategy: str | None = None,
    classification: str | None = None,
    action_state: str | None = None,
    registration_provenance: WatchlistRegistrationProvenance | None = None,
) -> dict[str, WatchlistRecord]:
    """등록 또는 재활성화. 활성 레코드의 가설·행동·최초 provenance는 보존함."""
    if source not in REGISTRATION_SOURCES:
        raise WatchlistStoreError(
            f"source must be one of {REGISTRATION_SOURCES}, got {source!r}"
        )
    _require_date(on_date, "on_date")
    capture = (
        capture_price
        if capture_price is not None and math.isfinite(capture_price)
        else None
    )
    strategy = scan_strategy if isinstance(scan_strategy, str) and scan_strategy else None
    normalized_classification = (
        classification.strip() if isinstance(classification, str) else None
    )
    normalized_classification = normalized_classification or None
    if (
        normalized_classification is not None
        and len(normalized_classification) > WATCHLIST_CLASSIFICATION_MAX_LEN
    ):
        raise WatchlistStoreError(
            f"{symbol}: classification exceeds {WATCHLIST_CLASSIFICATION_MAX_LEN} characters"
        )
    normalized_action_state = action_state.strip() if isinstance(action_state, str) else None
    normalized_action_state = normalized_action_state or None
    if (
        normalized_action_state is not None
        and len(normalized_action_state) > WATCHLIST_ACTION_STATE_MAX_LEN
    ):
        raise WatchlistStoreError(
            f"{symbol}: action_state exceeds {WATCHLIST_ACTION_STATE_MAX_LEN} characters"
        )
    output = dict(records)
    existing = output.get(symbol)
    if existing is not None and existing.active:
        output[symbol] = replace(
            existing,
            last_seen=on_date,
            capture_price=(
                existing.capture_price if existing.capture_price is not None else capture
            ),
            scan_strategy=(
                existing.scan_strategy if existing.scan_strategy is not None else strategy
            ),
            classification=(
                existing.classification
                if existing.classification is not None
                else normalized_classification
            ),
            action_state=(
                existing.action_state
                if existing.action_state is not None
                else normalized_action_state
            ),
            registration_provenance=(
                existing.registration_provenance
                if existing.registration_provenance is not None
                else registration_provenance
            ),
        )
        return output
    output[symbol] = WatchlistRecord(
        symbol=symbol,
        registered_at=on_date,
        registration_source=source,
        registration_reason=reason,
        last_seen=on_date,
        active=True,
        scan_strategy=strategy,
        capture_price=capture,
        classification=normalized_classification,
        action_state=normalized_action_state,
        registration_provenance=registration_provenance,
    )
    return output


def remove_registration(
    records: dict[str, WatchlistRecord],
    symbol: str,
    reason: str,
    *,
    on_date: str,
) -> dict[str, WatchlistRecord]:
    _require_date(on_date, "on_date")
    output = dict(records)
    existing = output.get(symbol)
    if existing is None or not existing.active:
        return output
    output[symbol] = replace(
        existing, active=False, removed_at=on_date, removal_reason=reason
    )
    return output


def update_note(
    records: dict[str, WatchlistRecord], symbol: str, note: str | None
) -> dict[str, WatchlistRecord]:
    existing = records.get(symbol)
    if existing is None or not existing.active:
        raise WatchlistStoreError(f"{symbol}: active watchlist membership required")
    normalized = note.strip() if isinstance(note, str) else None
    normalized = normalized or None
    if normalized is not None and len(normalized) > 1000:
        raise WatchlistStoreError(f"{symbol}: user_note exceeds 1000 characters")
    return {**records, symbol: replace(existing, user_note=normalized)}


def set_classification(
    records: dict[str, WatchlistRecord], symbol: str, classification: str | None
) -> dict[str, WatchlistRecord]:
    existing = records.get(symbol)
    if existing is None or not existing.active:
        raise WatchlistStoreError(f"{symbol}: active watchlist membership required")
    normalized = classification.strip() if isinstance(classification, str) else None
    normalized = normalized or None
    if normalized is not None and len(normalized) > WATCHLIST_CLASSIFICATION_MAX_LEN:
        raise WatchlistStoreError(
            f"{symbol}: classification exceeds {WATCHLIST_CLASSIFICATION_MAX_LEN} characters"
        )
    return {**records, symbol: replace(existing, classification=normalized)}


def set_action_state(
    records: dict[str, WatchlistRecord], symbol: str, action_state: str | None
) -> dict[str, WatchlistRecord]:
    """활성 관심종목의 현재 행동만 바꾸고 기업 가설은 보존한다."""
    existing = records.get(symbol)
    if existing is None or not existing.active:
        raise WatchlistStoreError(f"{symbol}: active watchlist membership required")
    normalized = action_state.strip() if isinstance(action_state, str) else None
    normalized = normalized or None
    if normalized is not None and len(normalized) > WATCHLIST_ACTION_STATE_MAX_LEN:
        raise WatchlistStoreError(
            f"{symbol}: action_state exceeds {WATCHLIST_ACTION_STATE_MAX_LEN} characters"
        )
    return {**records, symbol: replace(existing, action_state=normalized)}


def prune(
    records: dict[str, WatchlistRecord], retention_days: int, *, on_date: str
) -> dict[str, WatchlistRecord]:
    _require_date(on_date, "on_date")
    today = date.fromisoformat(on_date)
    output: dict[str, WatchlistRecord] = {}
    for symbol, record in records.items():
        if not record.active and record.removed_at is not None:
            elapsed = (today - date.fromisoformat(record.removed_at)).days
            if elapsed >= retention_days:
                continue
        output[symbol] = record
    return output


# ── US 관심종목 원장 위치·판독(2026-10-03 이동: ``analysis.external_context_features`` → 여기) ──
# 데스크 수집 작업(``surface/desk_sections``)이 고래 추적 등록집합을 만들 때 쓰는데, 원래 집은
# 2,800줄짜리 외부 컨텍스트 분석 모듈이라 수집 작업이 그 그래프 전체를 끌고 왔다. 판독 규칙은
# 이 모듈의 ``WatchlistCurationStore`` 그대로이고, 원래 이름은 그 모듈이 재수출한다.


@dataclass(frozen=True)
class UsContextRoots:
    """US 4계층 루트 중 이 층이 읽는 둘(state·observe). 판독 전용 · 쓰기 없음."""

    state_dir: Path
    observe_dir: Path


def us_context_roots(state_dir: str | Path | None) -> UsContextRoots | None:
    """KR state 루트 **옆**의 US 루트(``<data>/us/{state,observe}``). 루트가 없으면 ``None``.

    저장소 규약상 US 4계층은 KR 4계층과 같은 data 루트 아래 ``us/`` 에 있다
    (``data/us/state`` ↔ ``data/state``). tmp 루트(테스트)에서는 파생 경로가 존재하지 않아 US
    소스가 정직 skip 되므로 hermetic 하다.
    """
    if state_dir is None:
        return None
    base = Path(state_dir).parent
    return UsContextRoots(state_dir=base / "us" / "state", observe_dir=base / "us" / "observe")


def read_us_watchlist_symbols(roots: UsContextRoots) -> tuple[list[str], str | None]:
    """US 관심종목 원장의 active 심볼. 판독기는 KR/US 공용 :class:`WatchlistCurationStore`."""
    from stockbot.shared.paths import watchlist_path

    path = watchlist_path(roots.state_dir)
    if not path.exists():
        return [], "NOT_PRESENT: US 관심종목 원장 파일이 없다"
    try:
        store = WatchlistCurationStore(path)
        return list(store.active_symbols(store.load())), None
    except WatchlistStoreError as exc:
        return [], f"UNREADABLE: {type(exc).__name__}: {str(exc)[:120]}"
