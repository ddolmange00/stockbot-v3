"""자동매매 화면(W13 §2-2) 서버 payload — KR/US **같은 블록 순서**의 read-only 투영.

데스크 자동매매 화면은 지금까지 "봇 상태 배지 + 보유 표 + 관찰 시나리오 표" 3장뿐이었고, 실제로
생산되고 있던 축(``SNAP.auto`` lane 64건·밴드 전이 원장·체결/거부 원장·관리 사다리 상태)은 소비자가
없었다(인벤토리 §3-3). 이 판독기는 그 생산자들을 화면 하나가 읽을 수 있는 **8블록 계약**으로 모은다.

계약(W13 §2-2 순서 = :data:`BLOCK_ORDER`):

  ``status``      운영자 상태 — 러너 생사·진입 스위치·kill·주문 능력·워치독(사유 문자열 포함)
  ``timeline``    오늘 한 일 — 밴드 전이 / 체결(FILL) / 청산(EXIT) / 거부(entry_gate) / rescue
  ``pipeline``    시나리오 lane 스트립(KR = ``SNAP.auto`` 7 lane · US = 밴드 상태 축)
  ``watching``    관찰 시나리오(진입 좌표·밴드·거리%·유효기한)
  ``positions``   보유·관리(스톱 상태·R·MFE)
  ``why_not``     왜 못 샀나(KR = 관찰 이력 · US = 거부 원장 + 미체결 대기 leg)
  ``sleeve_perf`` 슬리브 성과(DAY/SWING/CORE)
  ``core``        CORE 레인(적립·리밸런스 상태)

규율:
  - **재계산 0**: 원장·스냅샷이 각인한 값을 화이트리스트로 투영만 한다. 여기서 손익·R·등급을 새로
    계산하지 않는다(그 권위는 생산자와 기존 성과 판독기가 갖는다).
  - **주입 경계**: 스냅샷·컨트롤·기존 판독기는 전부 호출자(``dashboard/app.py``)가 주입한다.
    ``SurfaceReader`` 소유자는 app.py 하나여야 하고(``tests/unit/test_process_boundary.py``),
    order-path 모듈(``trade.entry.scenario_queue``·``trade.infra.runtime``…)은 import 하지 않는다 —
    원장 스키마는 **키로** 읽는다.
  - **빈칸 금지**: 모든 블록이 ``status`` + ``blank_reason`` 을 갖는다. 0건과 "생산자 없음"과
    "읽다가 깨졌다"는 서로 다른 사실이라 각각 다른 status 로 나간다.
"""
from __future__ import annotations

import json
from collections.abc import Callable, Iterable
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.learning.deny_ledger import (
    DENY_STAGE_ENTRY_GATE,
    DENY_STAGE_RESCUE_STOP,
    DENY_STAGE_RETEST_CONFIRM,
    deny_stage,
)
from stockbot.shared.utils.log_partition import dated_log_filename, dated_log_partition_paths
from stockbot.shared.utils.time_utils import market_trading_date

SCHEMA_VERSION = "auto_desk.v1"

#: 화면 렌더 순서 SSOT(W13 §2-2). 클라이언트는 이 배열대로 블록을 그린다 — 순서를 HTML 이 따로
#: 적어 두면 서버가 블록을 추가할 때 화면이 조용히 그것을 빠뜨린다.
BLOCK_ORDER = (
    "status", "timeline", "pipeline", "watching", "positions",
    "why_not", "sleeve_perf", "core",
)

MARKETS = ("KR", "US")

#: 원장 stem(경로 SSOT = ``stockbot/shared/paths.py`` · US 자매 = ``stockbot/entry/us_entry_band.py``).
#: 값만 미러하는 이유 = 대시보드는 order-path 와 ``us_trade`` 실행 계층을 import 하지 않는다
#: (``stockbot/surface/dashboard/us_shadow_perf_reader.py`` 와 같은 규약). drift 는 테스트가 잠근다.
_BAND_STEM = {"KR": "band_transitions", "US": "us_band_transitions"}
_DENY_STEM = "entry_deny"
_TRADE_EVENTS_STEM = "trade_events"

#: 타임라인 1건의 유형 어휘(화면 아이콘 축).
TIMELINE_KINDS = ("BAND", "FILL", "EXIT", "DENY", "RESCUE", "RETEST_HOLD")
#: 한 요청이 투영하는 타임라인 최대 행(초과분은 ``truncated_count`` 로 정직 표기).
_TIMELINE_LIMIT = 300
#: "오늘 0건" 일 때 거슬러 올라가 마지막 사건을 찾는 최대 파티션 수(stem 당 최근 것부터).
_LAST_EVENT_SCAN_PARTITIONS = 20

#: KR 표면 ``positions.rows`` 화이트리스트에 실리지 **않는** 관리 축과 그 사유. 값을 지어내지 않고
#: 무엇이 왜 없는지 화면이 말하게 한다(생산자 = ``stockbot/infra/surface_export._shadow_position_view``).
_KR_POSITION_UNSUPPORTED_AXES = {
    "trail_source": (
        "스톱이 구조 저점(structure_lo)·본전 arm·트레일 중 어느 근거로 올라갔는지는 원장에 별도 스탬프가 "
        "없다 — structure_lo·daily_atr·breakeven_armed 관측값으로 사후 추정만 가능하다."
    ),
}


def _blank(status: str, reason: str | None, **extra: Any) -> dict[str, Any]:
    """블록 공통 봉투 — status/blank_reason 없이 나가는 블록을 만들지 않는다."""
    return {"status": status, "blank_reason": reason, **extra}


def _finite(value: Any) -> float | None:
    """유한 수치만 float 로 통과(NaN/inf/비수치/bool → None — 화면 계산을 오염시키지 않는다)."""
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    if number != number or number in (float("inf"), float("-inf")):
        return None
    return number


def _iter_jsonl(path: Path) -> tuple[list[dict[str, Any]], int, str | None]:
    """jsonl 한 파일 → (행, malformed 수, 오류). 손상 한 줄이 파일 전체를 죽이지 않는다."""
    rows: list[dict[str, Any]] = []
    malformed = 0
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as exc:
        return [], 0, f"{path.name}: {type(exc).__name__}"
    for line in lines:
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError:
            malformed += 1
            continue
        if isinstance(row, dict):
            rows.append(row)
        else:
            malformed += 1
    return rows, malformed, None


class AutoDeskReader:
    """자동매매 화면 payload 조립기(read-only · 재계산 0 · 주입 경계).

    ``snapshot_fn``/``control_fn`` 은 app.py 가 이미 소유한 판독 경로이고, 나머지 ``*_fn`` 은
    기존 판독기의 ``state()`` 다. 주입되지 않은 축은 **없다고 말한다**(빈 배열로 위장하지 않는다).
    """

    def __init__(
        self,
        *,
        snapshot_fn: Callable[[], dict[str, Any]],
        control_fn: Callable[[], dict[str, Any]],
        ledger_dir: str | Path,
        us_ledger_dir: str | Path,
        mode: str = "counterfactual",
        observation_fn: Callable[[str | None], dict[str, Any]] | None = None,
        us_why_not_fn: Callable[[str | None], dict[str, Any]] | None = None,
        kr_perf_fn: Callable[[], dict[str, Any]] | None = None,
        us_perf_fn: Callable[[], dict[str, Any]] | None = None,
        portfolio_fn: Callable[[], dict[str, Any]] | None = None,
        us_core_status_fn: Callable[[], Any] | None = None,
        watchdog_fn: Callable[[], dict[str, Any] | None] | None = None,
        name_resolver: Any = None,
    ) -> None:
        self._snapshot_fn = snapshot_fn
        self._control_fn = control_fn
        self._mode = mode
        self._dirs = {
            "KR": Path(ledger_dir) / mode,
            "US": Path(us_ledger_dir) / mode,
        }
        self._observation_fn = observation_fn
        self._us_why_not_fn = us_why_not_fn
        self._perf_fn: dict[str, Callable[[], dict[str, Any]] | None] = {
            "KR": kr_perf_fn, "US": us_perf_fn,
        }
        self._portfolio_fn = portfolio_fn
        self._us_core_status_fn = us_core_status_fn
        self._watchdog_fn = watchdog_fn
        self._names = name_resolver

    # ------------------------------------------------------------------ public
    def state(self, market: str = "KR", date: str | None = None) -> dict[str, Any]:
        """한 시장의 8블록 payload. ``date`` 미지정 = 그 시장의 오늘 거래일."""
        upper = str(market or "KR").strip().upper()
        if upper not in MARKETS:
            raise ValueError(f"unknown market: {market!r}")
        snapshot = self._snapshot()
        trading_date = date or market_trading_date(upper)
        return {
            "schema_version": SCHEMA_VERSION,
            "market": upper,
            "mode": self._mode,
            "trading_date": trading_date,
            "generated_at_utc": datetime.now(tz=UTC).isoformat(),
            "snapshot_as_of": snapshot.get("generated_at_utc") or snapshot.get("source_as_of"),
            "block_order": list(BLOCK_ORDER),
            "status": self._status_block(upper, snapshot),
            "timeline": self._timeline_block(upper, trading_date),
            "pipeline": self._pipeline_block(upper, snapshot),
            "watching": self._watching_block(upper, snapshot),
            "positions": self._positions_block(upper, snapshot),
            "why_not": self._why_not_block(upper, date),
            "sleeve_perf": self._sleeve_perf_block(upper),
            "core": self._core_block(upper),
        }

    # ------------------------------------------------------------------ sources
    def _snapshot(self) -> dict[str, Any]:
        try:
            snap = self._snapshot_fn()
        except (OSError, ValueError, TypeError):
            return {}
        return snap if isinstance(snap, dict) else {}

    @staticmethod
    def _section(snapshot: dict[str, Any], name: str) -> dict[str, Any]:
        section = snapshot.get(name)
        return section if isinstance(section, dict) else {}

    def _name_map(self, symbols: Iterable[str]) -> dict[str, str]:
        codes = sorted({s for s in symbols if s})
        if not codes or self._names is None:
            return {}
        try:
            resolved = self._names.name_map(codes)
        except (OSError, ValueError, TypeError):
            return {}
        return resolved if isinstance(resolved, dict) else {}

    # ------------------------------------------------------------------ (1) status
    def _status_block(self, market: str, snapshot: dict[str, Any]) -> dict[str, Any]:
        system = self._section(snapshot, "system")
        control_error: str | None = None
        try:
            control = self._control_fn()
        except (OSError, ValueError, TypeError) as exc:
            control = {}
            control_error = f"컨트롤 상태를 읽지 못했습니다: {type(exc).__name__}"
        if not isinstance(control, dict):
            control, control_error = {}, "컨트롤 상태 형식이 올바르지 않습니다."
        kill = control.get("kill") if isinstance(control.get("kill"), dict) else {}
        pause = control.get("entry_pause") if isinstance(control.get("entry_pause"), dict) else {}
        capability = system.get("order_capability")
        capability = capability if isinstance(capability, dict) else {}
        watchdog = None
        if self._watchdog_fn is not None:
            try:
                watchdog = self._watchdog_fn()
            except (OSError, ValueError, TypeError):
                watchdog = None
        block = _blank(
            "LIVE" if control_error is None else "BROKEN",
            control_error,
            # 러너 생사는 **KR 트레이드 러너 프로세스 하나**의 사실이다. 미장 shadow 도 그 러너와
            # 워커 슬롯이 돌리므로 US 탭이 다른 러너를 보는 것처럼 읽히지 않게 이름을 함께 낸다.
            runner_alive=control.get("runner_alive"),
            runner_process="trade_runner",
            entry_paused=control.get("entry_paused"),
            # 사유는 **활성일 때만** 낸다 — 파일이 과거 사유를 남겨 두므로 OFF 상태에서 그대로
            # 노출하면 "진입 개방 + 일시정지 사유"라는 모순이 화면에 뜬다(surface_export 동방향).
            entry_pause_reason=(pause.get("reason") if control.get("entry_paused") else None),
            kill_active=control.get("kill_active"),
            kill_reason=(kill.get("reason") if control.get("kill_active") else None),
            order_capability=capability.get("status"),
            order_capability_reason=capability.get("reason"),
            mode=system.get("mode"),
            env=system.get("env"),
            loops=system.get("loops") if isinstance(system.get("loops"), dict) else {},
            watchdog=watchdog,
            pending_control_requests=control.get("pending_control_requests") or [],
        )
        if market == "US":
            block["toggle_supported"] = False
            block["toggle_unsupported_reason"] = (
                "미장은 별도 러너 프로세스가 없다 — shadow 평가는 KR 러너·분석 워커 슬롯이 수행하고 "
                "주문 권한은 구조적으로 0이다."
            )
        else:
            block["toggle_supported"] = True
            block["toggle_unsupported_reason"] = None
        return block

    # ------------------------------------------------------------------ (2) timeline
    def _timeline_block(self, market: str, trading_date: str) -> dict[str, Any]:
        directory = self._dirs[market]
        rows: list[dict[str, Any]] = []
        errors: list[str] = []
        malformed = 0
        counts = dict.fromkeys(TIMELINE_KINDS, 0)

        band_rows, band_bad, band_err = self._read_partition(
            directory, _BAND_STEM[market], trading_date
        )
        malformed += band_bad
        if band_err:
            errors.append(band_err)
        rows.extend(self._band_event(row) for row in band_rows)

        deny_rows, deny_bad, deny_err = self._read_partition(directory, _DENY_STEM, trading_date)
        malformed += deny_bad
        if deny_err:
            errors.append(deny_err)
        for row in deny_rows:
            event = self._deny_event(row)
            if event is not None:
                rows.append(event)

        event_rows, ev_bad, ev_err = self._read_partition(
            directory, _TRADE_EVENTS_STEM, trading_date
        )
        malformed += ev_bad
        if ev_err:
            errors.append(ev_err)
        for row in event_rows:
            event = self._trade_event(row)
            if event is not None:
                rows.append(event)

        names = self._name_map(str(row.get("symbol") or "") for row in rows)
        for row in rows:
            row["name"] = names.get(row["symbol"], row["symbol"])
            counts[row["kind"]] = counts.get(row["kind"], 0) + 1
        # 최신 사건이 위(장중에 화면을 열면 방금 일어난 일부터 읽는다).
        rows.sort(
            key=lambda item: (str(item.get("at_utc") or ""), str(item.get("kind") or "")),
            reverse=True,
        )
        truncated = max(0, len(rows) - _TIMELINE_LIMIT)
        last_event = None if rows else self._last_event(market)
        status = "BROKEN" if errors else ("LIVE" if rows else "EMPTY")
        if errors:
            reason: str | None = "원장 일부를 읽지 못했습니다: " + "; ".join(errors[:3])
        elif rows:
            reason = None
        elif last_event is not None:
            reason = (
                f"{trading_date} 사건 0건 — 마지막 사건 {last_event['at_utc']} "
                f"(원장 파티션 {last_event['partition_date'] or '미상'})."
            )
        else:
            reason = (
                f"{trading_date} 사건 0건 — 이 원장에 남은 사건이 아직 없습니다"
                "(러너 미가동 또는 첫 세션)."
            )
        return _blank(
            status, reason,
            rows=rows[:_TIMELINE_LIMIT],
            count=len(rows),
            truncated_count=truncated,
            counts_by_kind=counts,
            malformed_line_count=malformed,
            errors=errors,
            last_event=last_event,
            ledger_dir=str(directory),
        )

    @staticmethod
    def _read_partition(
        directory: Path, stem: str, trading_date: str
    ) -> tuple[list[dict[str, Any]], int, str | None]:
        path = directory / dated_log_filename(stem, trading_date)
        if not path.is_file():
            return [], 0, None
        return _iter_jsonl(path)

    @staticmethod
    def _band_event(row: dict[str, Any]) -> dict[str, Any]:
        return {
            "at_utc": row.get("at_utc"),
            "kind": "BAND",
            "symbol": str(row.get("symbol") or ""),
            "title": f"{row.get('from_state')} → {row.get('to_state')}",
            "reason": row.get("reason"),
            "playbook": row.get("playbook"),
            "detail": {
                "scenario_id": row.get("scenario_id"),
                "mark": _finite(row.get("mark")),
                "entry1": _finite(row.get("entry1")),
                "entry2": _finite(row.get("entry2")),
                "stop": _finite(row.get("stop")),
                # US 원장 고유 축(KR 은 부재 — 없는 키는 None 으로 남고 화면이 그대로 읽는다).
                "intent": row.get("intent"),
                "invalidation_fired": row.get("invalidation_fired"),
                "cooldown_until": row.get("cooldown_until"),
                "style": row.get("style"),
            },
        }

    @staticmethod
    def _deny_event(row: dict[str, Any]) -> dict[str, Any] | None:
        # stage 판정은 원장 SSOT(``stockbot.learning.deny_ledger.deny_stage``)에 위임한다 — 여기서 키를
        # 다시 해석하면 구 행(stage 키 부재 = entry_gate) 규약이 두 곳으로 갈린다.
        stage = deny_stage(row)
        kind = {
            DENY_STAGE_ENTRY_GATE: "DENY",
            DENY_STAGE_RESCUE_STOP: "RESCUE",
            DENY_STAGE_RETEST_CONFIRM: "RETEST_HOLD",
        }.get(stage)
        if kind is None:
            return None
        features = row.get("features") if isinstance(row.get("features"), dict) else {}
        return {
            "at_utc": row.get("at_utc"),
            "kind": kind,
            "symbol": str(row.get("symbol") or ""),
            "title": str(row.get("action") or "BLOCK"),
            "reason": row.get("reason"),
            "playbook": row.get("playbook"),
            "detail": {
                "stage": stage,
                "hard_block": row.get("hard_block"),
                "situation": row.get("situation"),
                "would_trigger": row.get("would_trigger"),
                "features": features,
            },
        }

    @staticmethod
    def _trade_event(row: dict[str, Any]) -> dict[str, Any] | None:
        event_type = str(row.get("event_type") or "")
        if event_type in {"FILL", "PARTIAL_FILL"}:
            kind = "FILL"
        elif event_type in {"TRADE_CLOSED", "EXIT_SIGNAL"}:
            kind = "EXIT"
        else:
            return None
        payload = row.get("payload") if isinstance(row.get("payload"), dict) else {}
        return {
            "at_utc": row.get("at_utc") or row.get("ts"),
            "kind": kind,
            "symbol": str(row.get("symbol") or payload.get("symbol") or ""),
            "title": event_type,
            "reason": payload.get("exit_reason") or payload.get("reason"),
            "playbook": payload.get("playbook") or payload.get("setup_archetype"),
            "detail": {
                "trade_id": row.get("trade_id"),
                "qty": payload.get("closed_qty") or payload.get("qty"),
                "price": (
                    _finite(payload.get("exit_avg_fill_price_krw"))
                    or _finite(payload.get("price"))
                ),
                # US 원장은 net 을 USD 로 싣는다(KR 은 None) — 통화 라벨은 시장이 소유한다.
                "net": _finite(payload.get("net_usd")),
                # KR 실현 손익은 TRADE_CLOSED payload.pnl.realized_net_pnl_krw 에 각인된다
                # (trade_attribution.PnlAttribution) — 통화 혼선을 피해 별도 키로 올린다.
                "net_krw": _finite((payload.get("pnl") or {}).get("realized_net_pnl_krw")
                                   if isinstance(payload.get("pnl"), dict) else None),
                "exit_tier": payload.get("exit_tier"),
            },
        }

    def _last_event(self, market: str) -> dict[str, Any] | None:
        """오늘 0건일 때 "언제가 마지막이었나"를 원장에서 실제로 찾는다(추정 금지)."""
        directory = self._dirs[market]
        best: dict[str, Any] | None = None
        for stem in (_BAND_STEM[market], _DENY_STEM, _TRADE_EVENTS_STEM):
            paths = dated_log_partition_paths(directory, stem)
            for path in reversed(paths[-_LAST_EVENT_SCAN_PARTITIONS:]):
                rows, _bad, _err = _iter_jsonl(path)
                stamps = [
                    stamp for stamp in (
                        str(row.get("at_utc") or row.get("ts") or "") for row in rows
                    ) if stamp
                ]
                if not stamps:
                    continue
                latest = max(stamps)
                if best is None or latest > str(best["at_utc"]):
                    best = {
                        "at_utc": latest,
                        # 파일명의 날짜는 **KST 파티션 키**이지 그 시장의 거래일이 아니다
                        # (US 원장은 15:15 UTC 사건이 KST 익일 파티션에 들어간다) — 이름을
                        # trading_date 로 붙이면 화면이 거래일을 잘못 말한다.
                        "partition_date": (
                            path.stem.split("-", 1)[1] if "-" in path.stem else None
                        ),
                        "stem": stem,
                    }
                break  # 그 stem 의 가장 최근 비어 있지 않은 파티션 하나면 충분하다
        return best

    # ------------------------------------------------------------------ (3) pipeline
    def _pipeline_block(self, market: str, snapshot: dict[str, Any]) -> dict[str, Any]:
        if market == "KR":
            return self._kr_pipeline_block(snapshot)
        # US: 시나리오 평가 큐(scenario_evaluations)는 KR 전용 생산자다. 미장 계획의 상태 축은
        # us_shadow_book 의 밴드 상태이므로 **다른 어휘**로 낸다(같은 lane 이름을 빌려 쓰면 두
        # 시장의 서로 다른 사실이 한 라벨로 합쳐진다).
        pending = self._us_pending_rows()
        if pending["status"] != "LIVE":
            return _blank(
                pending["status"], pending["blank_reason"],
                lane_vocab="US_BAND_STATE", lanes=[], items=[], count=0,
                errors=pending["errors"], source="us_shadow_book.pending",
            )
        lane_counts: dict[str, int] = {}
        for row in pending["rows"]:
            key = str(row.get("band_state") or "UNKNOWN")
            lane_counts[key] = lane_counts.get(key, 0) + 1
        return _blank(
            "LIVE" if pending["rows"] else "EMPTY",
            None if pending["rows"] else "미장 대기 계획 0건 — 스캔 후 계획 등록 대기.",
            lane_vocab="US_BAND_STATE",
            lanes=[
                {"lane": name, "count": count, "status": "SUPPORTED", "missing_capability": None}
                for name, count in sorted(lane_counts.items())
            ],
            items=pending["rows"],
            count=len(pending["rows"]),
            errors=pending["errors"],
            source="us_shadow_book.pending",
        )

    def _kr_pipeline_block(self, snapshot: dict[str, Any]) -> dict[str, Any]:
        auto = self._section(snapshot, "auto")
        lanes_raw = auto.get("lanes") if isinstance(auto.get("lanes"), dict) else {}
        lanes: list[dict[str, Any]] = []
        items: list[dict[str, Any]] = []
        for name, lane in lanes_raw.items():
            lane = lane if isinstance(lane, dict) else {}
            lane_items = lane.get("items") if isinstance(lane.get("items"), list) else []
            lanes.append({
                "lane": name,
                "count": len(lane_items),
                "status": lane.get("status"),
                "missing_capability": lane.get("missing_capability"),
            })
            items.extend(
                self._pipeline_item(row, lane=name) for row in lane_items if isinstance(row, dict)
            )
        names = self._name_map(row["symbol"] for row in items)
        for row in items:
            row["name"] = names.get(row["symbol"], row["symbol"])
        errors = auto.get("errors") if isinstance(auto.get("errors"), list) else []
        status = "BROKEN" if auto.get("status") == "BROKEN" else ("LIVE" if items else "EMPTY")
        return _blank(
            status,
            (auto.get("blank_reason") or None) if not items else None,
            lane_vocab="SCENARIO_EVALUATION_STATE",
            lanes=lanes,
            items=items,
            count=auto.get("count") if isinstance(auto.get("count"), int) else len(items),
            errors=errors,
            source="surface.auto",
        )

    @staticmethod
    def _pipeline_item(row: dict[str, Any], *, lane: str) -> dict[str, Any]:
        band = row.get("entry_band") if isinstance(row.get("entry_band"), list) else []
        return {
            "lane": lane,
            "request_id": row.get("request_id"),
            "symbol": str(row.get("symbol") or ""),
            "state": row.get("state"),
            "playbook": row.get("playbook"),
            "entry_band": band,
            "valid_until": row.get("valid_until"),
            "distance_to_entry_pct": _finite(row.get("distance_to_entry_pct")),
            "current_price": _finite(row.get("current_price")),
            "price_health": row.get("price_health"),
            "price_asof": row.get("price_asof"),
            "supported_scenario_count": row.get("supported_scenario_count"),
            "rejected_scenario_count": row.get("rejected_scenario_count"),
            "position_present": row.get("position_present"),
            "scenario_id": row.get("scenario_id"),
            "scenario_revision": row.get("scenario_revision"),
        }

    def _us_pending_rows(self) -> dict[str, Any]:
        """미장 대기 leg — US why-not 판독기가 이미 읽은 book 을 재사용한다(파일 두 번 읽지 않음)."""
        if self._us_why_not_fn is None:
            return {
                "status": "UNSUPPORTED", "rows": [], "errors": [],
                "blank_reason": "미장 판독기가 주입되지 않았습니다(서버 조립 결함).",
            }
        try:
            state = self._us_why_not_fn(None)
        except (OSError, ValueError, TypeError) as exc:
            return {
                "status": "BROKEN", "rows": [], "errors": [str(exc)[:200]],
                "blank_reason": f"미장 원장 판독 실패: {type(exc).__name__}",
            }
        state = state if isinstance(state, dict) else {}
        if state.get("book_status") not in {"LOADED", None}:
            return {
                "status": "UNSUPPORTED", "rows": [], "errors": [],
                "blank_reason": (
                    state.get("book_blank_reason") or "미장 shadow book 을 읽지 못했습니다."
                ),
            }
        pending = state.get("pending") if isinstance(state.get("pending"), list) else []
        return {"status": "LIVE", "rows": pending, "errors": [], "blank_reason": None}

    # ------------------------------------------------------------------ (4) watching
    def _watching_block(self, market: str, snapshot: dict[str, Any]) -> dict[str, Any]:
        if market == "US":
            pending = self._us_pending_rows()
            rows = pending["rows"]
            return _blank(
                pending["status"] if pending["status"] != "LIVE" else ("LIVE" if rows else "EMPTY"),
                pending["blank_reason"] or (None if rows else "미장 관찰 계획 0건."),
                rows=rows, count=len(rows), entered_count=None, inactive_count=None,
                source="us_shadow_book.pending",
            )
        scenarios = self._section(snapshot, "scenarios")
        watching = scenarios.get("watching") if isinstance(scenarios.get("watching"), list) else []
        by_scenario = self._evaluation_index(snapshot)
        rows: list[dict[str, Any]] = []
        for row in watching:
            if not isinstance(row, dict):
                continue
            key = (str(row.get("scenario_id") or ""), str(row.get("scenario_revision") or ""))
            evaluation = by_scenario.get(key)
            rows.append({
                "symbol": str(row.get("symbol") or ""),
                "scenario_id": row.get("scenario_id"),
                "playbook": row.get("playbook"),
                "archetype": row.get("archetype"),
                "state": row.get("state"),
                "style": row.get("style"),
                "entry1": _finite(row.get("entry1")),
                "entry2": _finite(row.get("entry2")),
                "stop": _finite(row.get("stop")),
                "target": _finite(row.get("target")),
                "zone_lo": _finite(row.get("zone_lo")),
                "zone_hi": _finite(row.get("zone_hi")),
                "expires_at": row.get("expires_at"),
                "current_price": _finite(row.get("current_price")),
                "current_price_stale": row.get("current_price_stale"),
                "entry_distance_pct": _finite(row.get("entry_distance_pct")),
                "leadership_evidence": row.get("leadership_evidence") or [],
                "execution_eligible": row.get("execution_eligible"),
                "execution_ineligible_reason": row.get("execution_ineligible_reason"),
                # 평가 큐 조인 — 없으면 None 이고 그 사실을 join_status 가 말한다("큐에 없다"와
                # "큐 값이 0"은 다른 사실이다).
                "evaluation": evaluation,
                "evaluation_join_status": "JOINED" if evaluation else "NOT_IN_QUEUE",
            })
        names = self._name_map(row["symbol"] for row in rows)
        for row in rows:
            row["name"] = names.get(row["symbol"], row["symbol"])
        lane_reasons = scenarios.get("lane_blank_reasons")
        lane_reason = (
            lane_reasons.get("watching") if isinstance(lane_reasons, dict) else None
        )
        if scenarios.get("error"):
            status, reason = "BROKEN", str(scenarios.get("error"))[:300]
        elif rows:
            status, reason = "LIVE", None
        else:
            status = "EMPTY"
            reason = lane_reason or scenarios.get("blank_reason") or (
                "관찰 중인 시나리오 0건 — 스캔이 후보를 올리면 여기에 좌표가 생깁니다."
            )
        return _blank(
            status, reason,
            rows=rows,
            count=len(rows),
            entered_count=len(scenarios.get("entered") or []),
            inactive_count=scenarios.get("inactive_count"),
            source="surface.scenarios+surface.auto",
        )

    def _evaluation_index(
        self, snapshot: dict[str, Any]
    ) -> dict[tuple[str, str], dict[str, Any]]:
        auto = self._section(snapshot, "auto")
        lanes_raw = auto.get("lanes") if isinstance(auto.get("lanes"), dict) else {}
        index: dict[tuple[str, str], dict[str, Any]] = {}
        for lane_name, lane in lanes_raw.items():
            items = lane.get("items") if isinstance(lane, dict) else None
            for row in items or []:
                if isinstance(row, dict) and row.get("scenario_id"):
                    key = (str(row.get("scenario_id")), str(row.get("scenario_revision") or ""))
                    index[key] = self._pipeline_item(row, lane=lane_name)
        return index

    # ------------------------------------------------------------------ (5) positions
    def _positions_block(self, market: str, snapshot: dict[str, Any]) -> dict[str, Any]:
        if market == "US":
            return self._us_positions_block()
        section = self._section(snapshot, "positions")
        raw_rows = section.get("rows") if isinstance(section.get("rows"), list) else []
        rows: list[dict[str, Any]] = []
        for row in raw_rows:
            if not isinstance(row, dict):
                continue
            rows.append({
                "trade_id": row.get("trade_id"),
                "symbol": str(row.get("symbol") or ""),
                "sleeve": row.get("sleeve"),
                "sleeve_source": row.get("sleeve_source"),
                "strategy_id": row.get("strategy_id"),
                "qty_open": row.get("qty_open"),
                "qty_initial": row.get("qty_initial"),
                "entry_price": (
                    _finite(row.get("actual_avg_entry")) or _finite(row.get("entry_price"))
                ),
                "current_price": _finite(row.get("current_price")),
                "stop": _finite(row.get("active_sl")),
                "initial_stop": _finite(row.get("initial_stop")),
                "per_share_risk": _finite(row.get("per_share_risk")),
                "stop_state": str(row.get("position_state") or "") or None,
                "tp1_done": row.get("tp1_done"),
                # 본전 위 잠금은 플래그가 아니라 스톱·진입가 **관측**이다(날조 금지).
                "stop_above_entry": self._stop_above_entry(row),
                # W13 후속: 표면 화이트리스트에 실린 관리 축(surface_export._shadow_position_view).
                "daily_atr": _finite(row.get("atr_at_entry")),
                "structure_lo": _finite(row.get("structure_lo")),
                # 본전 arm = INITIAL_RISK 상태에서 스톱이 평단 이상(exit_reason_map 규율과 같은 관측).
                "breakeven_armed": (
                    str(row.get("position_state") or "").lower() == "initial_risk"
                    and self._stop_above_entry(row) is True
                ),
                "r_now": _finite(row.get("r_now")),
                "mfe_r": _finite(row.get("mfe_r")),
                "mae_r": _finite(row.get("mae_r")),
                "target_policy": row.get("target_policy"),
                "originating_scenario_id": row.get("originating_scenario_id"),
                "pending_effects": row.get("pending_effects") or [],
            })
        names = self._name_map(row["symbol"] for row in rows)
        for row in rows:
            row["name"] = names.get(row["symbol"], row["symbol"])
        if section.get("error"):
            status, reason = "BROKEN", str(section.get("error"))[:300]
        elif rows:
            status, reason = "LIVE", None
        else:
            status = "EMPTY"
            reason = section.get("blank_reason") or (
                "반사실(shadow) 보유 0건(정상 — 진입 전/청산 완료)."
            )
        return _blank(
            status, reason,
            rows=rows,
            count=len(rows),
            currency="KRW",
            book_source=section.get("book_source"),
            unsupported_axes=dict(_KR_POSITION_UNSUPPORTED_AXES),
            source="surface.positions",
        )

    @staticmethod
    def _stop_above_entry(row: dict[str, Any]) -> bool | None:
        stop = _finite(row.get("active_sl"))
        entry = _finite(row.get("actual_avg_entry")) or _finite(row.get("entry_price"))
        if stop is None or entry is None:
            return None
        return stop >= entry

    def _us_positions_block(self) -> dict[str, Any]:
        if self._perf_fn["US"] is None:
            return _blank(
                "UNSUPPORTED", "미장 성과 판독기가 주입되지 않았습니다(서버 조립 결함).",
                rows=[], count=0, currency="USD", source="us_shadow_book.positions",
            )
        try:
            state = self._perf_fn["US"]()
        except (OSError, ValueError, TypeError) as exc:
            return _blank(
                "BROKEN", f"미장 장부 판독 실패: {type(exc).__name__}: {exc}"[:300],
                rows=[], count=0, currency="USD", source="us_shadow_book.positions",
            )
        state = state if isinstance(state, dict) else {}
        raw_rows = state.get("open_positions")
        raw_rows = raw_rows if isinstance(raw_rows, list) else []
        axes: dict[str, Any] = {}
        if self._us_why_not_fn is not None:
            try:
                managed = self._us_why_not_fn(None)
            except (OSError, ValueError, TypeError):
                managed = {}
            managed = managed if isinstance(managed, dict) else {}
            found = managed.get("position_axes")
            axes = found if isinstance(found, dict) else {}
        merged: list[dict[str, Any]] = []
        for row in raw_rows:
            if not isinstance(row, dict):
                continue
            extra = axes.get(str(row.get("symbol") or ""))
            merged.append({**row, **extra} if isinstance(extra, dict) else dict(row))
        return _blank(
            "LIVE" if merged else "EMPTY",
            None if merged else "미장 shadow 보유 0건 — 진입 전이거나 전량 청산 상태입니다.",
            rows=merged,
            count=len(merged),
            currency=state.get("currency") or "USD",
            book_loaded=state.get("book_loaded"),
            source="us_shadow_book.positions",
        )

    # ------------------------------------------------------------------ (6) why_not
    def _why_not_block(self, market: str, date: str | None) -> dict[str, Any]:
        if market == "US":
            return self._us_why_not_block(date)
        if self._observation_fn is None:
            return _blank(
                "UNSUPPORTED", "관찰 이력 판독기가 주입되지 않았습니다(서버 조립 결함).",
                rows=[], count=0, trading_date=None, available_dates=[], counts_by_reason={},
                source="observation_history",
            )
        try:
            state = self._observation_fn(date)
        except (OSError, ValueError, TypeError) as exc:
            return _blank(
                "BROKEN", f"관찰 이력 판독 실패: {type(exc).__name__}"[:300],
                rows=[], count=0, trading_date=None, available_dates=[], counts_by_reason={},
                source="observation_history",
            )
        state = state if isinstance(state, dict) else {}
        raw = state.get("rows") if isinstance(state.get("rows"), list) else []
        rows = [{
            # KR/US 공통 열(시각·종목·단계·사유·would_trigger)로 정규화한다 — 한 표 렌더 함수가
            # 두 시장을 그린다.
            "at_utc": row.get("last_seen_utc"),
            "symbol": row.get("symbol"),
            "name": row.get("name") or row.get("symbol"),
            "stage": "observe_pass",
            "reason": row.get("reason"),
            "would_trigger": row.get("ever_ready"),
            "passes": row.get("passes"),
            "last_decision": row.get("last_decision"),
            "last_price": row.get("last_price"),
            "low_price": row.get("low_price"),
            "high_price": row.get("high_price"),
        } for row in raw if isinstance(row, dict)]
        counts: dict[str, int] = {}
        for row in rows:
            key = str(row.get("reason") or "—")
            counts[key] = counts.get(key, 0) + 1
        return _blank(
            "LIVE" if rows else "EMPTY",
            None if rows else (
                f"{state.get('trading_date')} 관찰 이력 0건 — 러너 observe 패스가 아직 이 거래일의 "
                "후보를 보지 않았습니다."
            ),
            rows=rows,
            count=len(rows),
            trading_date=state.get("trading_date"),
            available_dates=state.get("available_dates") or [],
            counts_by_reason=counts,
            source="observation_history",
        )

    def _us_why_not_block(self, date: str | None) -> dict[str, Any]:
        if self._us_why_not_fn is None:
            return _blank(
                "UNSUPPORTED", "미장 거부 판독기가 주입되지 않았습니다(서버 조립 결함).",
                rows=[], count=0, trading_date=None, available_dates=[], counts_by_reason={},
                source="us.entry_deny",
            )
        try:
            state = self._us_why_not_fn(date)
        except (OSError, ValueError, TypeError) as exc:
            return _blank(
                "BROKEN", f"미장 거부 원장 판독 실패: {type(exc).__name__}"[:300],
                rows=[], count=0, trading_date=None, available_dates=[], counts_by_reason={},
                source="us.entry_deny",
            )
        state = state if isinstance(state, dict) else {}
        rows = state.get("rows") if isinstance(state.get("rows"), list) else []
        return _blank(
            state.get("status") or ("LIVE" if rows else "EMPTY"),
            state.get("blank_reason"),
            rows=rows,
            count=len(rows),
            trading_date=state.get("trading_date"),
            available_dates=state.get("available_dates") or [],
            counts_by_reason=state.get("counts_by_reason") or {},
            source="us.entry_deny+us_shadow_book.pending",
        )

    # ------------------------------------------------------------------ (7) sleeve_perf
    def _sleeve_perf_block(self, market: str) -> dict[str, Any]:
        fn = self._perf_fn[market]
        if fn is None:
            return _blank(
                "UNSUPPORTED", "성과 판독기가 주입되지 않았습니다(서버 조립 결함).",
                rows=[], source=f"{market.lower()}_shadow_perf.by_sleeve",
            )
        try:
            state = fn()
        except (OSError, ValueError, TypeError) as exc:
            return _blank(
                "BROKEN", f"성과 판독 실패: {type(exc).__name__}"[:300],
                rows=[], source=f"{market.lower()}_shadow_perf.by_sleeve",
            )
        state = state if isinstance(state, dict) else {}
        sleeve = state.get("by_sleeve") if isinstance(state.get("by_sleeve"), dict) else {}
        rows = sleeve.get("rows") if isinstance(sleeve.get("rows"), list) else []
        return _blank(
            "LIVE" if rows else "EMPTY",
            None if rows else "슬리브 성과 표본 0건 — 청산이 쌓이면 DAY/SWING/CORE 행이 생깁니다.",
            rows=rows,
            currency=sleeve.get("currency") or state.get("currency"),
            net_available=sleeve.get("net_available"),
            attribution_basis=sleeve.get("attribution_basis"),
            attribution_note=sleeve.get("attribution_note"),
            coverage=sleeve.get("coverage") or {},
            source=f"{market.lower()}_shadow_perf.by_sleeve",
        )

    # ------------------------------------------------------------------ (8) core
    def _core_block(self, market: str) -> dict[str, Any]:
        if market == "US":
            return self._us_core_block()
        if self._portfolio_fn is None:
            return _blank(
                "UNSUPPORTED", "포트폴리오 판독기가 주입되지 않았습니다(서버 조립 결함).",
                rows=[], alerts=[], source="portfolio.core",
            )
        try:
            state = self._portfolio_fn()
        except (OSError, ValueError, TypeError) as exc:
            return _blank(
                "BROKEN", f"core 장부 판독 실패: {type(exc).__name__}"[:300],
                rows=[], alerts=[], source="portfolio.core",
            )
        core = state.get("core") if isinstance(state, dict) else None
        core = core if isinstance(core, dict) else {}
        rebalance = core.get("rebalance") if isinstance(core.get("rebalance"), dict) else {}
        alerts: list[dict[str, str]] = []
        if rebalance.get("available") is False and rebalance.get("blank_reason"):
            alerts.append({"severity": "INFO", "text": str(rebalance["blank_reason"])})
        alerts.extend({"severity": "INFO", "text": str(note)} for note in core.get("notes") or [])
        rows = core.get("rows") if isinstance(core.get("rows"), list) else []
        if core.get("error"):
            status, reason = "BROKEN", str(core.get("error"))[:300]
        elif rows:
            status, reason = "LIVE", None
        elif core:
            status, reason = "EMPTY", core.get("blank_reason") or "core 적립 체결이 아직 없습니다."
        else:
            status, reason = "UNSUPPORTED", "core 장부 구획이 포트폴리오 판독에 없습니다."
        return _blank(
            status, reason,
            rows=rows,
            currency="KRW",
            position_count=core.get("position_count"),
            market_value_krw=core.get("market_value_krw"),
            unrealized_pnl_krw=core.get("unrealized_pnl_krw"),
            realized_net_krw=core.get("realized_net_krw"),
            fill_count=core.get("fill_count"),
            recent_fills=core.get("recent_fills") or [],
            rebalance=rebalance,
            alerts=alerts,
            source="portfolio.core",
        )

    def _us_core_block(self) -> dict[str, Any]:
        row: dict[str, Any] = {}
        if self._perf_fn["US"] is not None:
            try:
                state = self._perf_fn["US"]()
            except (OSError, ValueError, TypeError):
                state = {}
            sleeve = state.get("by_sleeve") if isinstance(state, dict) else None
            sleeve_rows = sleeve.get("rows") if isinstance(sleeve, dict) else None
            for candidate in sleeve_rows or []:
                if isinstance(candidate, dict) and candidate.get("sleeve") == "CORE":
                    row = candidate
                    break
        status_obj = None
        if self._us_core_status_fn is not None:
            try:
                status_obj = self._us_core_status_fn()
            except (OSError, ValueError, TypeError):
                status_obj = None
        alerts: list[dict[str, str]] = []
        rebalance: dict[str, Any] = {"available": False}
        if status_obj is not None:
            due = bool(getattr(status_obj, "last_rebalance_due", False))
            completed = bool(getattr(status_obj, "last_rebalance_completed", False))
            last_run_date = getattr(status_obj, "last_run_date", None)
            rebalance = {
                "available": last_run_date is not None,
                "last_run_date": last_run_date,
                "last_status": getattr(status_obj, "last_status", None),
                "last_rebalance_month": getattr(status_obj, "last_rebalance_month", None),
                "last_run_at_utc": getattr(status_obj, "last_run_at_utc", None),
                "due": due,
                "completed": completed,
            }
            if last_run_date is None:
                alerts.append({
                    "severity": "INFO",
                    "text": "미장 CORE 리밸런스 영수증이 아직 없습니다 — 월 슬롯이 돌면 생깁니다.",
                })
            elif due and not completed:
                # 영수증이 "예정이었는데 완료가 아니다"라고 말하는 상태 — 화면이 이것을 못 보면
                # 미완의 리밸런스가 조용히 다음 달까지 간다.
                alerts.append({
                    "severity": "WARN",
                    "text": (
                        f"미장 CORE 리밸런스가 미완입니다({last_run_date} · "
                        f"{rebalance['last_status']}) — 다음 슬롯이 재시도합니다."
                    ),
                })
        holdings = row.get("holdings") if isinstance(row.get("holdings"), dict) else {}
        has_data = bool(holdings.get("n") or row.get("n_closed"))
        if has_data:
            status, reason = "LIVE", None
        elif row or status_obj is not None:
            status = "EMPTY"
            reason = (
                row.get("unsupported_reason")
                or row.get("realized_blank_reason")
                or "미장 CORE 레인 체결이 아직 없습니다 — 월 리밸런스 슬롯이 첫 편입을 만듭니다."
            )
        else:
            status = "UNSUPPORTED"
            reason = "미장 CORE 판독기가 주입되지 않았습니다(서버 조립 결함)."
        return _blank(
            status, reason,
            rows=[],
            currency="USD",
            sleeve_row=row,
            holdings=holdings,
            period_return=row.get("period_return") or {},
            turnover=row.get("turnover") or {},
            rebalance=rebalance,
            alerts=alerts,
            source="us_core_status+us_shadow_perf.by_sleeve.CORE",
        )


__all__ = ["BLOCK_ORDER", "MARKETS", "SCHEMA_VERSION", "TIMELINE_KINDS", "AutoDeskReader"]
