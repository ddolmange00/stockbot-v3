"""표면 요청 마커 → 코어 집행 (S6-B2).

keyless discord 표면이 남긴 요청 마커(:mod:`trade.infra.surface_requests`)를 트레이드 러너가 fail-soft
로 소비해 집행한다. 현재 = 수동 워치리스트 등록/제거(:class:`WatchlistCurationStore`, source="manual").

레이어: :mod:`trade.strategy.watchlist`(순수 스토어)는 상위(infra)를 import 하지 않으므로, 스토어 +
요청 마커를 엮는 조립은 여기(infra)에 둔다. 러너 스레드에서 주기 호출되며 절대 raise 하지 않는다.
"""
from __future__ import annotations

from pathlib import Path

from trade.infra.surface_requests import consume_requests, write_request
from trade.shared.paths import DATA_STATE_DIR, watchlist_path, watchlist_requests_dir
from trade.shared.utils.logging import get_logger
from trade.shared.utils.time_utils import market_trading_date
from trade.strategy.watchlist import (
    CURATION_WRITE_LOCK,
    WatchlistCurationStore,
    WatchlistRecord,
    WatchlistStoreError,
    add_registration,
    remove_registration,
)

log = get_logger(__name__)

_MANUAL_SOURCE = "manual"
_VALID_ACTIONS = ("add", "remove")


def _apply_one(
    records: dict[str, WatchlistRecord], payload: dict, *, on_date: str
) -> dict[str, WatchlistRecord]:
    """단일 워치 요청 payload 를 records 맵에 적용(새 맵 반환). 형식 오류 = ValueError(소비자가 로그·drop)."""
    action = str(payload.get("action") or "").strip().lower()
    symbol = str(payload.get("symbol") or "").strip()
    reason = str(payload.get("reason") or "").strip()
    if action not in _VALID_ACTIONS:
        raise ValueError(f"unknown action {action!r} (expected one of {_VALID_ACTIONS})")
    if not symbol:
        raise ValueError("symbol required")
    if action == "add":
        return add_registration(
            records, symbol, _MANUAL_SOURCE, reason or "manual (discord)", on_date=on_date
        )
    return remove_registration(records, symbol, reason or "manual removal (discord)", on_date=on_date)


def consume_watchlist_requests(
    state_dir: str | Path | None = None, *, on_date: str | None = None
) -> int:
    """워치 요청 마커를 drain 해 큐레이션 스토어에 수동(manual) 등록/제거 집행. 적용 건수 반환.

    Fail-soft: 스토어가 손상돼 load 가 실패하면 요청을 drain 하지 않고 0 을 반환한다(스토어 복구 후 재시도).
    개별 마커의 형식 오류/적용 실패는 :func:`consume_requests` 가 잡아 로그·drop 한다. never raise.
    save 가 실패하면(드물게 — 디스크 풀 등) 이미 drain 된 유효 요청을 요청 dir 에 재큐잉해 다음 tick 이
    재시도한다(operator 가 ack 받은 요청의 조용한 유실 방지 — add/remove 적용은 멱등이라 재적용 안전).

    전체 load→변형→save 사이클은 :data:`~trade.strategy.watchlist.CURATION_WRITE_LOCK` 안에서 수행 —
    같은 프로세스의 스캔 스레드(스캔 후 자동 큐레이션)와의 lost-update 방지.
    """
    root = Path(state_dir) if state_dir is not None else Path(DATA_STATE_DIR)
    store = WatchlistCurationStore(watchlist_path(root))
    requests_dir = watchlist_requests_dir(root)
    with CURATION_WRITE_LOCK:
        try:
            records = store.load()
        except WatchlistStoreError as exc:
            log.warning("watchlist_intake_store_unloadable", extra={"error": repr(exc)})
            return 0
        trading_date = on_date or market_trading_date("KR")
        working = dict(records)
        drained: list[dict] = []  # 성공 적용된 payload — save 실패 시 재큐잉 대상

        def _handler(payload: dict) -> None:
            nonlocal working
            working = _apply_one(working, payload, on_date=trading_date)
            drained.append(payload)

        applied = consume_requests(requests_dir, _handler)
        if applied and working != records:
            try:
                store.save(working)
            except OSError as exc:  # a side-channel persist failure must not crash the loop
                log.error("watchlist_intake_save_failed", extra={"error": repr(exc)})
                for payload in drained:  # best-effort 재큐잉(다음 tick 재시도) — 실패해도 raise 금지
                    try:
                        write_request(requests_dir, payload)
                    except OSError as requeue_exc:
                        log.error(
                            "watchlist_intake_requeue_failed",
                            extra={"error": repr(requeue_exc), "payload": payload},
                        )
                return 0
            log.info("watchlist_intake_applied", extra={"applied": applied})
        return applied
