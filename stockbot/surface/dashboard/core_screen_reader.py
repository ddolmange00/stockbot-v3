"""SC-2/SC-3 core 스크린 reader — 1층·2층 스냅샷 + forward 직독(read-only·무네트워크·재계산 0).

소스 3개(전부 읽기만 한다).

  · ``data/observe/core_screen/<market>_<date>.json`` — 1층(``scripts/run_core_screen.py``)의 그날
    횡단면 스크린. 최신 등재일 1건만 화면에 올린다.
  · ``data/observe/core_screen_deep/<market>_<date>.json`` — 2층(``scripts/run_core_screen_deep.py``)의
    DART 정본 재무 심화. **같은 등재일**의 파일만 병합한다(날짜가 어긋나면 병합하지 않고 사유를 낸다).
  · ``data/learning/core_screen_forward.json`` — 등재일별 forward 판정. **아직 안 도래한 지평은
    ``PENDING``** 이고, 이 reader 는 그것을 "측정 없음"이 아니라 "언제 판정되는지"로 투영한다.

## 두 층을 어떻게 합치나 (SC-3)

행마다 **유효 점수**가 하나 나온다: 2층이 다시 잰 종목은 2층 점수(``score_layer="L2"``), 아직
안 잰 종목은 1층 점수(``L1``) + 1층 태그 그대로. 표는 그 유효 점수로 다시 정렬한다 — 그래야
"연환산 외삽으로 1위였던 종목이 정본 재무로는 몇 위인지"가 화면에서 그대로 드러난다(1층 순위는
행에 ``layer1_rank`` 로 남아 신구가 병기된다).

정직 규약: 스냅샷 부재는 ``MISSING``(아직 한 번도 안 돌렸다) · 손상은 ``UNREADABLE`` 이고, 어느
쪽도 빈 표로 위장하지 않는다. 점수의 축별 분해와 **결측 사유**(``blank_reasons``)를 행에 그대로
싣는다 — E/P 가 왜 비었는지를 화면이 말하지 못하면 사용자는 점수를 오해한다.

경계: 이 화면은 **발굴 목록**이다. 여기서 편입 요청을 만들지 않는다(편입은 종목검색 → 분석 →
편입 버튼 = ``portfolio_admission_jobs`` 경로 하나뿐). reader 는 주문·요청·쓰기 능력이 없다.
2층이 자동 생성한 분석 job 도 이 reader 가 만들지 않는다 — **만들어진 사실을 읽어 보여줄 뿐**이다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.learning.measurement.core_screen_forward import (
    BASIS_CLOSE_TO_CLOSE,
    BASIS_NEXT_OPEN_TO_CLOSE,
    GROUP_CONTROL,
    GROUP_TOP,
    LAYER_1,
    LAYER_2,
    STATUS_MEASURED,
    read_forward_report,
)
from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_MISSING,
    CORE_SCREEN_PRESENT,
    CoreScreenRow,
    load_latest_core_screen,
)
from stockbot.shared.contracts.core_screen_deep import (
    DEEP_MISSING,
    TRIGGER_CREATED,
    CoreScreenDeepRow,
    CoreScreenDeepSnapshot,
    load_core_screen_deep,
)
from stockbot.shared.paths import core_screen_forward_path

# 화면에 올리는 상위 행 수. 스냅샷은 전 종목을 담지만 카드는 "지금 볼 것"만 보여준다.
DEFAULT_DISPLAY_ROWS = 20

# §SC-2 forward 판정 계약(flow_V2/strategy/plan.md — 결과 확인 전 고정). 화면이 primary 지표를
# 임의로 고르지 않도록 여기 한 곳에서만 읽는다. 값이 갈리면 화면과 계약이 다른 말을 하게 된다.
PRIMARY_HORIZON_DAYS = 21
REQUIRED_MONTHLY_OBSERVATIONS = 12


class CoreScreenReader:
    """최신 core 스크린 + forward 측정을 데스크 카드용으로 투영한다(read-only)."""

    def __init__(
        self,
        observe_dir: str | Path,
        learning_dir: str | Path,
        *,
        market: str = "KR",
        display_rows: int = DEFAULT_DISPLAY_ROWS,
    ) -> None:
        self._observe_dir = Path(observe_dir)
        self._learning_dir = Path(learning_dir)
        self._market = market
        self._display_rows = max(1, display_rows)

    def state(self) -> dict[str, Any]:
        read = load_latest_core_screen(self._observe_dir, market=self._market)
        if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
            return {
                "available": False,
                "status": read.status,
                "market": self._market,
                "blank_reason": read.error
                or (
                    "core 스크린 스냅샷이 아직 없습니다 — "
                    ".venv/bin/python scripts/run_core_screen.py 로 생성합니다."
                    if read.status == CORE_SCREEN_MISSING
                    else "core 스크린 스냅샷을 읽을 수 없습니다."
                ),
                "source_file": str(read.path),
                "rows": [],
                "deep": self._deep_state(None),
                "forward": self._forward(None),
            }
        snapshot = read.snapshot
        deep_snapshot, deep_state = self._deep(snapshot.trading_date)
        return {
            "available": True,
            "status": read.status,
            "market": snapshot.market,
            "source_file": str(read.path),
            "trading_date": snapshot.trading_date,
            "generated_at_utc": snapshot.generated_at_utc,
            "price_asof": snapshot.price_asof,
            "value_asof": snapshot.value_asof,
            "sector_asof": snapshot.sector_asof,
            "momentum_window": list(snapshot.momentum_window),
            "weights": dict(snapshot.weights),
            "design_weight_covered": round(snapshot.design_weight_covered, 4),
            "missing_design_axes": list(snapshot.missing_design_axes),
            "notes": list(snapshot.notes),
            "effective_axis_exposure": dict(snapshot.effective_axis_exposure),
            "fiscal_vintage_counts": dict(snapshot.fiscal_vintage_counts),
            "fiscal_vintage_summary": self._vintage_summary(snapshot),
            "universe_count": snapshot.universe_count,
            "ranked_count": snapshot.ranked_count,
            "top_n": snapshot.top_n,
            "display_rows": self._display_rows,
            "exclusion_reason_counts": snapshot.exclusion_reason_counts(),
            "excluded_count": len(snapshot.exclusions),
            "rows": self._merged_rows(snapshot, deep_snapshot),
            "deep": deep_state,
            "forward": self._forward(snapshot.trading_date),
        }

    # ── 2층 병합 ────────────────────────────────────────────────────────────────
    def _deep(
        self, trading_date: str
    ) -> tuple[CoreScreenDeepSnapshot | None, dict[str, Any]]:
        """같은 등재일의 2층 스냅샷 + 그 상태 요약. 날짜가 어긋나면 **병합하지 않는다**.

        어긋난 2층을 그대로 얹으면 어제 재무로 오늘 순위를 바꾸게 된다 — 그 경우 사유를 내고
        1층만 보여준다(조용한 병합 금지).
        """
        read = load_core_screen_deep(self._observe_dir, market=self._market)
        if not read.present or read.snapshot is None:
            return None, self._deep_state(None, read_status=read.status, error=read.error,
                                          path=str(read.path))
        if read.snapshot.trading_date != trading_date:
            return None, self._deep_state(
                None,
                read_status=read.status,
                error=(
                    f"2층 스냅샷 등재일({read.snapshot.trading_date})이 1층({trading_date})과 "
                    "달라 병합하지 않았습니다 — 2층을 다시 실행하면 맞춰집니다."
                ),
                path=str(read.path),
            )
        return read.snapshot, self._deep_state(read.snapshot, path=str(read.path))

    @staticmethod
    def _deep_state(
        snapshot: CoreScreenDeepSnapshot | None,
        *,
        read_status: str = DEEP_MISSING,
        error: str = "",
        path: str = "",
    ) -> dict[str, Any]:
        if snapshot is None:
            return {
                "available": False,
                "status": read_status,
                "blank_reason": error
                or (
                    "2층(DART 정본 재무) 심화가 아직 없습니다 — "
                    ".venv/bin/python scripts/run_core_screen_deep.py 로 생성합니다."
                ),
                "source_file": path,
                "requested_count": 0,
                "ranked_count": 0,
                "triggers": [],
            }
        created = [t for t in snapshot.triggers if t.state == TRIGGER_CREATED]
        return {
            "available": True,
            "status": "PRESENT",
            "source_file": path,
            "trading_date": snapshot.trading_date,
            "generated_at_utc": snapshot.generated_at_utc,
            "weights": dict(snapshot.weights),
            "design_weight_covered": round(snapshot.design_weight_covered, 4),
            "requested_count": len(snapshot.requested_symbols),
            "ranked_count": snapshot.ranked_count,
            "failure_count": len(snapshot.failures),
            "failure_reason_counts": snapshot.failure_reason_counts(),
            "flag_counts": snapshot.flag_counts(),
            "budget_calls_used": snapshot.budget_calls_used,
            "budget_call_cap": snapshot.budget_call_cap,
            "partial": snapshot.partial,
            "partial_reason": snapshot.partial_reason,
            "notes": list(snapshot.notes),
            "triggered_count": len(created),
            "triggers": [trigger.to_dict() for trigger in snapshot.triggers],
        }

    def _merged_rows(
        self, snapshot: Any, deep: CoreScreenDeepSnapshot | None
    ) -> list[dict[str, Any]]:
        """1층 전 행에 2층을 얹어 **유효 점수 내림차순**으로 다시 세운 상위 N.

        2층이 없으면 1층 순서 그대로다(정렬 키가 1층 점수 하나뿐이라 같은 결과가 나온다).
        """
        deep_rows = {row.symbol: row for row in deep.rows} if deep is not None else {}
        ordered = sorted(
            snapshot.rows,
            key=lambda row: (
                -(
                    deep_rows[row.symbol].composite_score
                    if row.symbol in deep_rows
                    else row.composite_score
                ),
                row.symbol,
            ),
        )
        out: list[dict[str, Any]] = []
        for rank, row in enumerate(ordered[: self._display_rows], start=1):
            projected = self._project_row(row, rank)
            deep_row = deep_rows.get(row.symbol)
            if deep_row is not None:
                projected["score_layer"] = LAYER_2
                projected["effective_score"] = round(deep_row.composite_score, 1)
                projected["deep"] = self._project_deep_row(deep_row)
            else:
                projected["score_layer"] = LAYER_1
                projected["effective_score"] = round(row.composite_score, 1)
                projected["deep"] = None
            out.append(projected)
        return out

    @staticmethod
    def _project_deep_row(row: CoreScreenDeepRow) -> dict[str, Any]:
        """2층 행 투영 — **신구 병기**(1층 값과 2층 정본을 같은 dict 에) + 근거."""
        return {
            "composite_score": round(row.composite_score, 1),
            "family_scores": dict(row.family_scores),
            "axis_percentiles": dict(row.axis_percentiles),
            "axis_values": dict(row.axis_values),
            "axis_basis": dict(row.axis_basis),
            "axis_population": dict(row.axis_population),
            "fundamentals": dict(row.fundamentals),
            "provenance": row.provenance.to_dict(),
            "layer1_score": row.layer1_score,
            "layer1_rank": row.layer1_rank,
            "layer1_earnings_yield": row.layer1_earnings_yield,
            "layer1_book_to_price": row.layer1_book_to_price,
            "layer1_sales_yield": row.layer1_sales_yield,
            "controlling_interest_ratio": row.controlling_interest_ratio,
            "asset_growth_pct": row.asset_growth_pct,
            "flags": list(row.flags),
            "blank_reasons": list(row.blank_reasons),
        }

    @staticmethod
    def _vintage_summary(snapshot: Any) -> list[dict[str, Any]]:
        """재무 기준일 분포(비중 내림차순) — "이 단면에 몇 분기가 섞였나"를 한 줄로 읽게 한다."""
        total = sum(snapshot.fiscal_vintage_counts.values())
        if not total:
            return []
        return [
            {"period": period, "count": count, "share_pct": round(count / total * 100.0, 1)}
            for period, count in sorted(
                snapshot.fiscal_vintage_counts.items(), key=lambda kv: (-kv[1], kv[0])
            )
        ]

    @staticmethod
    def _project_row(row: CoreScreenRow, rank: int) -> dict[str, Any]:
        return {
            "rank": rank,
            "symbol": row.symbol,
            "name": row.name,
            "board": row.board,
            "sector": row.sector,
            "sector_code": row.sector_code,
            "percentile_basis": row.percentile_basis,
            "sector_group_size": row.sector_group_size,
            "composite_score": round(row.composite_score, 1),
            "family_scores": dict(row.family_scores),
            "axis_percentiles": dict(row.axis_percentiles),
            "axis_values": dict(row.axis_values),
            "market_cap_100m": row.market_cap_100m,
            "median_turnover_krw": row.median_turnover_krw,
            "close": row.close,
            "close_date": row.close_date,
            "fiscal_period_end": row.fiscal_period_end,
            "months_accumulated": row.months_accumulated,
            "flags": list(row.flags),
            "blank_reasons": list(row.blank_reasons),
        }

    @staticmethod
    def _primary_observed_months(evaluations: list[dict[str, Any]]) -> list[str]:
        """primary 추정량이 실제로 산출된 등재일의 **월 키**(중복 제거·오름차순).

        §SC-2 판정 계약: "겹치는 21일 창은 서로 독립이 아니므로 **월 1개 관측으로 환산**해 센다."
        즉 진행도의 분자는 등재일 수(``screen_count``)가 아니라 **월 수**다 — 한 달에 스크린을 열 번
        돌려도 관측 1개다. 여기서 세는 조건은 세 가지 전부다: ①primary 지평(+21거래일) ②상태가
        MEASURED ③primary 기준(익일시가·1층 전 단면)의 rank-IC 가 실제로 나왔다. ③을 빼면 "측정
        도래했으나 표본이 없어 IC 가 비어 있는 달"까지 진행도로 세어 축적을 과대 보고하게 된다.
        """
        months: set[str] = set()
        for evaluation in evaluations:
            screen_date = evaluation.get("screen_date")
            if not isinstance(screen_date, str) or len(screen_date) < 7:
                continue
            for horizon in evaluation.get("horizons") or []:
                if horizon.get("horizon_days") != PRIMARY_HORIZON_DAYS:
                    continue
                if horizon.get("status") != STATUS_MEASURED:
                    continue
                for section in horizon.get("cross_sections") or []:
                    if (
                        section.get("basis") == BASIS_NEXT_OPEN_TO_CLOSE
                        and section.get("score_layer", LAYER_1) == LAYER_1
                        and section.get("rank_ic") is not None
                    ):
                        months.add(screen_date[:7])
                        break
        return sorted(months)

    def _forward(self, trading_date: str | None) -> dict[str, Any]:
        """forward 리포트 요약 — 판정된 지평의 상위-대조 차이 + 미도래 지평의 사유."""
        path = core_screen_forward_path(self._learning_dir)
        report = read_forward_report(path)
        if report is None:
            return {
                "available": False,
                "blank_reason": (
                    "forward 측정 리포트가 아직 없습니다 — 스크린 실행 시 함께 만들어집니다."
                ),
                "source_file": str(path),
            }
        evaluations = report.get("evaluations") or []
        horizons: list[dict[str, Any]] = []
        for evaluation in evaluations:
            if trading_date and evaluation.get("screen_date") != trading_date:
                continue
            for horizon in evaluation.get("horizons") or []:
                horizons.append(self._project_horizon(horizon))
        matched = [
            evaluation for evaluation in evaluations
            if not trading_date or evaluation.get("screen_date") == trading_date
        ]
        observed_months = self._primary_observed_months(evaluations)
        return {
            "available": True,
            "source_file": str(path),
            "generated_at_utc": report.get("generated_at_utc", ""),
            "screen_count": report.get("screen_count", 0),
            "measured_cell_count": report.get("measured_cell_count", 0),
            "calendar_last_date": report.get("calendar_last_date", ""),
            # §SC-2 판정 계약: 월 독립관측 12개 축적 후에야 방향을 말한다 — 화면이 그 진행도를 본다.
            "primary_horizon_days": PRIMARY_HORIZON_DAYS,
            "primary_basis": BASIS_NEXT_OPEN_TO_CLOSE,
            "required_monthly_observations": REQUIRED_MONTHLY_OBSERVATIONS,
            # 진행도 분자(SC-5) — 등재일 수가 아니라 **월 환산 관측 수**다.
            "observed_monthly_observations": len(observed_months),
            "observed_months": observed_months,
            "cross_section_size": (
                matched[-1].get("cross_section_size", 0) if matched else 0
            ),
            "ineligible_count": (matched[-1].get("ineligible_count", 0) if matched else 0),
            "deep_cross_section_size": (
                matched[-1].get("deep_cross_section_size", 0) if matched else 0
            ),
            "horizons": horizons,
        }

    @staticmethod
    def _project_horizon(horizon: dict[str, Any]) -> dict[str, Any]:
        cells = horizon.get("cells") or []
        sections = horizon.get("cross_sections") or []

        def cell(basis: str, group: str) -> dict[str, Any] | None:
            for item in cells:
                if item.get("basis") == basis and item.get("group") == group:
                    return item
            return None

        def section(basis: str, layer: str = LAYER_1) -> dict[str, Any] | None:
            # 구 리포트(score_layer 필드 도입 전)는 전부 1층이다 — 기본값으로 그렇게 읽는다.
            for item in sections:
                if item.get("basis") == basis and item.get("score_layer", LAYER_1) == layer:
                    return item
            return None

        spreads = horizon.get("spreads") or {}
        days = horizon.get("horizon_days")
        return {
            "horizon_days": days,
            "status": horizon.get("status"),
            "exit_date": horizon.get("exit_date", ""),
            "pending_reason": horizon.get("pending_reason", ""),
            "measured": horizon.get("status") == STATUS_MEASURED,
            # primary(§SC-2 판정 계약) = +21거래일 · 익일시가 기준 · 전 단면 rank-IC.
            "is_primary": days == PRIMARY_HORIZON_DAYS,
            "cross_section_close_to_close": section(BASIS_CLOSE_TO_CLOSE),
            "cross_section_next_open": section(BASIS_NEXT_OPEN_TO_CLOSE),
            # 2층 컬럼(SC-3) — 표본이 1층 상위 N 으로 **범위 제한**돼 있어 1층 IC 와 크기를
            # 직접 비교하지 않는다(화면 문구가 그 사실을 함께 말한다).
            "cross_section_next_open_deep": section(BASIS_NEXT_OPEN_TO_CLOSE, LAYER_2),
            "close_to_close": {
                "top": cell(BASIS_CLOSE_TO_CLOSE, GROUP_TOP),
                "control": cell(BASIS_CLOSE_TO_CLOSE, GROUP_CONTROL),
                "spread": spreads.get(BASIS_CLOSE_TO_CLOSE),
            },
            "next_open_to_close": {
                "top": cell(BASIS_NEXT_OPEN_TO_CLOSE, GROUP_TOP),
                "control": cell(BASIS_NEXT_OPEN_TO_CLOSE, GROUP_CONTROL),
                "spread": spreads.get(BASIS_NEXT_OPEN_TO_CLOSE),
            },
        }


__all__ = [
    "DEFAULT_DISPLAY_ROWS",
    "PRIMARY_HORIZON_DAYS",
    "REQUIRED_MONTHLY_OBSERVATIONS",
    "CoreScreenReader",
]
