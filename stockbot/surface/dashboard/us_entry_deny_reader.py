"""미장(US) "왜 못 샀나" read-only 판독기 — 거부 원장 + 밴드 전이 + 미체결 대기 leg.

국장은 ``dashboard/observation_reader.py`` 가 관찰 패스 누적(왜 그날 못 샀나)을 서빙하는데 미장에는
그 자리에 **아무 소비자도 없었다**(인벤토리 §2 "관찰 이력 US 미배선"·§3-3 ⑤). 생산자는 이미 셋 다
실재한다:

  - ``<us ledger>/<mode>/entry_deny-<date>.jsonl`` — armed limit 이 실제로 touch 됐는데 막힌 건
    (``us_trade/manage/us_entry_deny.py`` · ``entry_deny.v1``). 두 갈래가 산다: ``TOUCH_FILL``
    (kill/이벤트 **보류 게이트**)과 ``FILL_GATE``(사다리 rung 불변식·실현 cost/R·ATR 스톱 하한 =
    **체결 게이트**). 사용자에게 둘은 다른 이야기라(하나는 "지금 사면 안 되는 국면", 하나는
    "이 가격에 사면 계획이 깨진다") 한 라벨로 접지 않는다.
  - ``<us ledger>/<mode>/us_band_transitions-<date>.jsonl`` — 밴드 판정 전이. ``intent`` 가
    ``ABORT``(계획 사망)·``WAIT``(더 좋은 자리 대기)면 그 자체가 "왜 안 샀나"의 1차 증거다
    (``us_trade/entry/us_entry_band.py``).
  - ``<us state>/us_shadow_book.json`` — 아직 살아 있는 대기 leg(``pending``)과 보유 포지션의 관리
    좌표(``positions``).

이 판독기는 셋을 한 화면 계약으로 합치되 **재계산 0**이다. 국장 판독기와 같은 열(시각·종목·단계·
사유·would_trigger)로 정규화해 데스크가 표 렌더 함수 하나로 두 시장을 그린다.

경계(``dashboard/us_shadow_perf_reader.py`` 와 같은 규약): ``us_trade`` 실행 계층을 import 하지
않는다 — 파일명·stem·상태 어휘는 **값 미러**이고 drift 는 테스트가 잠근다. 부재 = offline 정직,
손상 = BROKEN(빈 결과로 위장하지 않는다).
"""
from __future__ import annotations

import json
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.utils.log_partition import dated_log_filename, dated_log_partition_paths

SCHEMA_VERSION = "us_entry_deny_view.v1"

# ── 값 미러(경계상 import 금지 대상의 리터럴) ────────────────────────────────────────
#: ``stockbot/learning/us_entry_deny.py`` ENTRY_DENY_STEM / ENTRY_DENY_SCHEMA.
_DENY_STEM = "entry_deny"
_DENY_SCHEMA = "entry_deny.v1"
#: ``stockbot/entry/us_entry_band.py`` US_BAND_TRANSITION_STEM / SCHEMA / INTENT_*.
_BAND_STEM = "us_band_transitions"
_BAND_SCHEMA = "us_band_transition.v1"
_INTENT_ABORT = "ABORT"
_INTENT_WAIT = "WAIT"
#: ``stockbot/app/us_shadow_runner.py`` US_SHADOW_BOOK_FILENAME.
_BOOK_FILENAME = "us_shadow_book.json"
#: ``stockbot/entry/us_entry_band.py`` US_BAND_STATES(대기 leg 상태 어휘).
US_BAND_STATES = ("WATCH", "IN_BAND", "TRIGGERED", "ABORTED")

#: 왜 못 샀나 1행의 단계(stage) 어휘 — 국장 ``observe_pass`` 와 같은 자리의 US 값.
STAGE_TOUCH_FILL = "touch_fill_denied"
STAGE_FILL_GATE = "fill_gate_denied"
STAGE_BAND_ABORT = "band_abort"
STAGE_BAND_WAIT = "band_wait"

#: 원장 ``features.stage`` → 화면 단계 어휘. 구 코드는 화면 단계를 ``STAGE_TOUCH_FILL`` 로
#: **하드코딩**해, 체결 게이트가 막은 건도 "보류 게이트가 막음"으로 잘못 라벨했다(생산자가 갈래를
#: 나눈 뒤의 소비자 갭). 모르는 갈래는 지어내지 않고 보류 갈래로 접지도 않는다 — 원문을 그대로 낸다.
_DENY_STAGE_LABELS = {
    "TOUCH_FILL": STAGE_TOUCH_FILL,
    "FILL_GATE": STAGE_FILL_GATE,
}

#: 한 요청이 투영하는 최대 행(초과분은 ``truncated_count`` 로 정직 표기).
_ROW_LIMIT = 300


def _finite(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    number = float(value)
    if number != number or number in (float("inf"), float("-inf")):
        return None
    return number


def _read_jsonl(path: Path) -> tuple[list[dict[str, Any]], int, str | None]:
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


class UsEntryDenyReader:
    """US 거부·대기 사유 판독기(read-only · offline-honest · 재계산 0)."""

    def __init__(
        self,
        ledger_dir: str | Path,
        state_dir: str | Path,
        *,
        mode: str = "counterfactual",
    ) -> None:
        self._dir = Path(ledger_dir) / mode
        self._book_path = Path(state_dir) / _BOOK_FILENAME
        self._mode = mode

    # ------------------------------------------------------------------ public
    def state(self, date: str | None = None) -> dict[str, Any]:
        """``date`` 의 거부·대기 사유 + 현재 대기 leg·보유 관리 좌표.

        ``date`` 미지정 = 원장에 **실제로 존재하는 가장 최근 파티션**(미장 거래일은 KST 캘린더와
        어긋나므로 "오늘"을 시계로 단정하지 않는다 — 날짜를 지어내는 것보다 원장이 말하게 한다).
        """
        available = self._available_dates()
        trading_date = date or (available[-1] if available else None)
        rows: list[dict[str, Any]] = []
        errors: list[str] = []
        malformed = 0
        if trading_date is not None:
            deny_rows, deny_bad, deny_err = self._partition(_DENY_STEM, trading_date)
            malformed += deny_bad
            if deny_err:
                errors.append(deny_err)
            rows.extend(
                row for row in (self._deny_row(raw) for raw in deny_rows) if row is not None
            )
            band_rows, band_bad, band_err = self._partition(_BAND_STEM, trading_date)
            malformed += band_bad
            if band_err:
                errors.append(band_err)
            rows.extend(
                row for row in (self._band_row(raw) for raw in band_rows) if row is not None
            )
        rows.sort(key=lambda row: str(row.get("at_utc") or ""), reverse=True)
        counts: dict[str, int] = {}
        for row in rows:
            key = str(row.get("reason") or "—")
            counts[key] = counts.get(key, 0) + 1
        book = self._book()
        if errors:
            status: str = "BROKEN"
            reason: str | None = "US 거부 원장 일부를 읽지 못했습니다: " + "; ".join(errors[:3])
        elif rows:
            status, reason = "LIVE", None
        elif trading_date is None:
            status = "EMPTY"
            reason = (
                "미장 거부·전이 원장이 아직 없습니다 — shadow 러너가 정규장 슬롯을 한 번도 돌지 "
                "않았습니다."
            )
        else:
            status = "EMPTY"
            reason = (
                f"{trading_date} 미장 거부·대기 사유 0건 — 그날 armed 계획이 없었거나 전부 "
                "정상 체결됐습니다."
            )
        return {
            "schema_version": SCHEMA_VERSION,
            "market": "US",
            "mode": self._mode,
            "status": status,
            "blank_reason": reason,
            "generated_at_utc": datetime.now(tz=UTC).isoformat(),
            "trading_date": trading_date,
            "available_dates": available,
            "rows": rows[:_ROW_LIMIT],
            "count": len(rows),
            "truncated_count": max(0, len(rows) - _ROW_LIMIT),
            "counts_by_reason": counts,
            "malformed_line_count": malformed,
            "errors": errors,
            "ledger_dir": str(self._dir),
            **book,
        }

    # ------------------------------------------------------------------ ledger
    def _available_dates(self) -> list[str]:
        """두 원장(거부·전이)의 파티션 날짜 합집합(오름차순)."""
        dates: set[str] = set()
        for stem in (_DENY_STEM, _BAND_STEM):
            for path in dated_log_partition_paths(self._dir, stem):
                if "-" in path.stem:
                    dates.add(path.stem.split("-", 1)[1])
        return sorted(dates)

    def _partition(
        self, stem: str, trading_date: str
    ) -> tuple[list[dict[str, Any]], int, str | None]:
        path = self._dir / dated_log_filename(stem, trading_date)
        if not path.is_file():
            return [], 0, None
        return _read_jsonl(path)

    @staticmethod
    def _deny_row(raw: dict[str, Any]) -> dict[str, Any] | None:
        """``entry_deny.v1`` US 행 → 정규화 행. 계약 밖 행은 통과시키지 않는다(오분류 금지)."""
        features = raw.get("features") if isinstance(raw.get("features"), dict) else {}
        if raw.get("schema_version") != _DENY_SCHEMA or features.get("market") != "US":
            return None
        ledger_stage = str(features.get("stage") or "TOUCH_FILL")
        return {
            "at_utc": raw.get("at_utc"),
            "symbol": raw.get("symbol"),
            "name": raw.get("symbol"),
            "stage": _DENY_STAGE_LABELS.get(ledger_stage, ledger_stage),
            "reason": raw.get("reason"),
            # 이 원장은 정의상 "지정가가 실제로 touch 됐다" = 진입 기회가 있었다는 뜻이다.
            "would_trigger": raw.get("would_trigger"),
            "playbook": raw.get("playbook"),
            "detail": {
                "event_id": raw.get("event_id"),
                "plan_id": features.get("plan_id"),
                "strategy_id": features.get("strategy_id"),
                "leg_index": features.get("leg_index"),
                "limit_price": _finite(features.get("limit_price")),
                "observed_price": _finite(features.get("observed_price")),
                "gate_holds": features.get("gate_holds"),
                "comparison_arm": features.get("comparison_arm"),
                "stage": features.get("stage"),
                # 체결 게이트 갈래의 판정 축·문턱(보류 갈래엔 없다 — 키 부재 = 그 축이 없었다).
                "metric": _finite(features.get("metric")),
                "cap": _finite(features.get("cap")),
            },
        }

    @staticmethod
    def _band_row(raw: dict[str, Any]) -> dict[str, Any] | None:
        """``us_band_transition.v1`` 중 **안 산 이유**를 담은 전이만(ABORT·WAIT)."""
        if raw.get("schema_version") != _BAND_SCHEMA:
            return None
        intent = str(raw.get("intent") or "")
        if intent == _INTENT_ABORT:
            stage = STAGE_BAND_ABORT
        elif intent == _INTENT_WAIT:
            stage = STAGE_BAND_WAIT
        else:
            # IMMEDIATE/ENTER_BAND/WATCH 는 "못 산 이유"가 아니다(타임라인 블록이 소비한다).
            return None
        return {
            "at_utc": raw.get("at_utc"),
            "symbol": raw.get("symbol"),
            "name": raw.get("symbol"),
            "stage": stage,
            "reason": raw.get("reason") or intent,
            # ABORT 는 계획 사망이라 기회가 아니었고, WAIT 는 밴드 안이었으나 더 좋은 자리를
            # 기다린 것이다 — 그 차이를 would_trigger 로 구분한다(합산 금지).
            "would_trigger": intent == _INTENT_WAIT,
            "playbook": raw.get("playbook"),
            "detail": {
                "plan_id": raw.get("scenario_id"),
                "from_state": raw.get("from_state"),
                "to_state": raw.get("to_state"),
                "intent": intent,
                "mark": _finite(raw.get("mark")),
                "entry1": _finite(raw.get("entry1")),
                "entry2": _finite(raw.get("entry2")),
                "stop": _finite(raw.get("stop")),
                "wait_score": _finite(raw.get("wait_score")),
                "wait_ticks": raw.get("wait_ticks"),
                "invalidation_fired": raw.get("invalidation_fired"),
                "invalidation_unsupported": raw.get("invalidation_unsupported"),
                "style": raw.get("style"),
            },
        }

    # ------------------------------------------------------------------ book
    def _book(self) -> dict[str, Any]:
        """대기 leg + 보유 관리 좌표. 부재 = MISSING(대기 0건과 다른 사실), 손상 = UNREADABLE."""
        if not self._book_path.is_file():
            return {
                "book_status": "MISSING",
                "book_blank_reason": (
                    "미장 shadow 장부 파일이 아직 없습니다 — 첫 계획 등록 전이거나 러너 미가동."
                ),
                "pending": [],
                "position_axes": {},
            }
        try:
            raw = json.loads(self._book_path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            return {
                "book_status": "UNREADABLE",
                "book_blank_reason": f"미장 shadow 장부 판독 실패: {type(exc).__name__}",
                "pending": [],
                "position_axes": {},
            }
        if not isinstance(raw, dict):
            return {
                "book_status": "UNREADABLE",
                "book_blank_reason": "미장 shadow 장부가 JSON 객체가 아닙니다.",
                "pending": [],
                "position_axes": {},
            }
        pending_raw = raw.get("pending") if isinstance(raw.get("pending"), list) else []
        pending = [
            self._pending_row(leg) for leg in pending_raw if isinstance(leg, dict)
        ]
        positions = raw.get("positions") if isinstance(raw.get("positions"), dict) else {}
        axes = {
            str(symbol): self._position_axes(entry)
            for symbol, entry in positions.items()
            if isinstance(entry, dict)
        }
        return {
            "book_status": "LOADED",
            "book_blank_reason": None if pending else "미장 대기 leg 0건.",
            "book_schema_version": raw.get("schema_version"),
            "pending": pending,
            "position_axes": axes,
        }

    @staticmethod
    def _pending_row(leg: dict[str, Any]) -> dict[str, Any]:
        return {
            "plan_id": leg.get("plan_id"),
            "symbol": leg.get("symbol"),
            "name": leg.get("symbol"),
            "strategy_id": leg.get("strategy_id"),
            "playbook": leg.get("playbook"),
            "leg_index": leg.get("leg_index"),
            "band_state": leg.get("band_state"),
            "band_wait_ticks": leg.get("band_wait_ticks"),
            "wait_policy": leg.get("wait_policy"),
            "entry_price": _finite(leg.get("price")),
            "band_best": _finite(leg.get("band_best")),
            "qty": leg.get("qty"),
            "plan_stop": _finite(leg.get("plan_stop")),
            "target": _finite(leg.get("target")),
            "trading_date": leg.get("trading_date"),
            "entry_archetype": leg.get("entry_archetype"),
            "trigger_intent": leg.get("trigger_intent"),
            "atr_at_entry": _finite(leg.get("atr_at_entry")),
            "swing_low_at_entry": _finite(leg.get("swing_low_at_entry")),
            "plan_cost_r": _finite(leg.get("plan_cost_r")),
            "plan_stop_atr_floor": _finite(leg.get("plan_stop_atr_floor")),
            "invalidation_token": leg.get("invalidation_token"),
            # 시드 전제에는 있으나 데이터가 없어 **평가하지 못한** 무효화 토큰. 침묵 누락 금지.
            "invalidation_unsupported": leg.get("invalidation_unsupported") or [],
            "seen_above": leg.get("seen_above"),
        }

    @staticmethod
    def _position_axes(entry: dict[str, Any]) -> dict[str, Any]:
        """보유 1건의 **관리 축**(스톱 상태·본전 위 잠금·트레일 근거·ATR·MFE). 재계산 0."""
        avg = _finite(entry.get("avg_price"))
        stop = _finite(entry.get("stop"))
        initial_stop = _finite(entry.get("initial_stop"))
        mfe_price = _finite(entry.get("mfe_price"))
        risk = (avg - initial_stop) if (avg is not None and initial_stop is not None) else None
        return {
            "stop_state": entry.get("state"),
            "stop_usd": stop,
            "initial_stop_usd": initial_stop,
            # 본전 위 잠금 = 스톱이 평단 이상(플래그 날조 아님 · 원장 값 비교).
            "stop_above_entry": (None if (stop is None or avg is None) else stop >= avg),
            "trail_source": (
                "runner_swing_low" if _finite(entry.get("runner_swing_low")) is not None
                else ("swing_low_at_entry"
                      if _finite(entry.get("swing_low_at_entry")) is not None else None)
            ),
            "runner_swing_low": _finite(entry.get("runner_swing_low")),
            "swing_low_at_entry": _finite(entry.get("swing_low_at_entry")),
            "atr_at_entry": _finite(entry.get("atr_at_entry")),
            "mfe_price": mfe_price,
            "mae_price": _finite(entry.get("mae_price")),
            # MFE R = (최고 관측가 - 평단) / (평단 - 최초 스톱). 분모가 0 이하/부재면 None
            # (US 장부는 R 을 각인하지 않아 여기서 그 정의로만 만든다 — 정의는 원장 계약
            # ``UsShadowPosition.per_share_risk`` 와 같다).
            "mfe_r": (
                round((mfe_price - avg) / risk, 3)
                if (mfe_price is not None and avg is not None and risk is not None and risk > 0)
                else None
            ),
            "per_share_risk_usd": risk if (risk is not None and risk > 0) else None,
            "closed_qty_sum": entry.get("closed_qty_sum"),
            "realized_net_usd_sum": _finite(entry.get("realized_net_usd_sum")),
            "last_price_phase": entry.get("last_price_phase"),
            "last_quote_trading_date": entry.get("last_quote_trading_date"),
            "time_stop_sessions": entry.get("time_stop_sessions"),
        }


__all__ = [
    "SCHEMA_VERSION",
    "STAGE_BAND_ABORT",
    "STAGE_BAND_WAIT",
    "STAGE_FILL_GATE",
    "STAGE_TOUCH_FILL",
    "US_BAND_STATES",
    "UsEntryDenyReader",
]
