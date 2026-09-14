"""US-1 미장 횡단면 펀더멘털 스크린 reader — 스냅샷 + forward 등록부 직독(read-only·재계산 0).

소스 2개(전부 읽기만 한다).

  · ``data/us/observe/core_screen/US_<date>.json`` — ``scripts/run_us_core_screen.py`` 가 만든 그날의
    횡단면 스크린(계약 = ``trade.shared.contracts.core_screen`` · ``market="US"``). 최신 등재일 1건.
  · ``data/us/learning/us_core_screen_forward.json`` — 등재일별 forward 예측 등록과 도래 지평
    정산. 아직 도래하지 않았거나 원장 세션이 부족한 항목은 그 사유를 ``PENDING`` 으로 투영한다.

## 왜 국장 CoreScreenReader 를 재사용하지 않나

국장 reader 는 2층(``core_screen_deep``) 병합과 KR forward 리포트(``trade.learn.measurement``)에
묶여 있다. 미장은 2층이 없으므로 그 구조를 끌어오면 화면이 "국장에는 있는데
미장에는 비어 있는 칸"으로 가득 찬다. 대신 **같은 계약·같은 정직 규약**(부재=MISSING·손상=
UNREADABLE·빈 표 위장 금지)을 공유하고, 축 이름표만 미장 것(``quality``·``momentum_12_1``)을 쓴다.

경계: 이 화면은 **발굴 목록**이다. 편입 요청·주문·쓰기 능력이 없고, ``us_trade`` 를 import 하지
않는다(표면이 소비할 수 있는 범위는 ``trade.shared`` 뿐 — 대시보드 계층 규약).
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.shared.contracts.core_screen import (
    CORE_SCREEN_MISSING,
    CORE_SCREEN_PRESENT,
    MARKET_US,
    CoreScreenRow,
    load_latest_core_screen,
)
from stockbot.shared.paths import us_core_screen_forward_path
from stockbot.shared.utils.atomic_json import read_json_or_none

# 미장 계층 루트(``stockbot/shared/us_paths.py`` 리터럴 미러 — 대시보드는 us_trade 를 import 하지 않는다).
# ``us_shadow_perf_reader`` 의 DEFAULT_US_{LEDGER,STATE}_DIR 과 같은 관례이고, env
# ``US_DATA_OBSERVE_DIR``/``US_DATA_LEARNING_DIR`` 이 producer 와 함께 이 값을 덮는다.
DEFAULT_US_OBSERVE_DIR = "data/us/observe"
DEFAULT_US_LEARNING_DIR = "data/us/learning"

# 화면에 올리는 상위 행 수(스냅샷은 전 종목을 담고 카드는 "지금 볼 것"만 보여준다).
DEFAULT_DISPLAY_ROWS = 20

# producer(``stockbot.learning.us_core_screen_forward``)의 스키마 문자열 미러. 대시보드는 us_trade 를
# import 하지 않으므로 값을 복사하고, 드리프트는 ``tests/unit/test_us_core_screen_reader.py`` 의
# 잠금이 잡는다(us_observe_reader 의 경로 미러와 같은 관례).
US_FORWARD_SCHEMA = "us_core_screen_forward.v1"

# §US-1 판정 계약(결과 확인 전 고정). 화면이 primary 지표를 임의로 고르지 않도록 여기서만 읽는다.
PRIMARY_HORIZON_DAYS = 21
REQUIRED_MONTHLY_OBSERVATIONS = 12


class UsCoreScreenReader:
    """최신 미장 스크린 + forward 등록 상태를 데스크 카드용으로 투영한다(read-only)."""

    def __init__(
        self,
        observe_dir: str | Path,
        learning_dir: str | Path,
        *,
        display_rows: int = DEFAULT_DISPLAY_ROWS,
    ) -> None:
        self._observe_dir = Path(observe_dir)
        self._learning_dir = Path(learning_dir)
        self._display_rows = max(1, display_rows)

    def state(self) -> dict[str, Any]:
        read = load_latest_core_screen(self._observe_dir, market=MARKET_US)
        if read.status != CORE_SCREEN_PRESENT or read.snapshot is None:
            return {
                "available": False,
                "status": read.status,
                "market": MARKET_US,
                "blank_reason": read.error
                or (
                    "미장 스크린 스냅샷이 아직 없습니다 — 분석 워커의 desk-us-facts-bulk 슬롯이 "
                    "SEC 재무를 채운 뒤 scripts/run_us_core_screen.py 가 생성합니다."
                    if read.status == CORE_SCREEN_MISSING
                    else "미장 스크린 스냅샷을 읽을 수 없습니다."
                ),
                "source_file": str(read.path),
                "rows": [],
                "forward": self._forward(),
            }
        snapshot = read.snapshot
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
            "effective_axis_exposure": dict(snapshot.effective_axis_exposure),
            "realized_axis_exposure": dict(snapshot.realized_axis_exposure),
            "family_row_counts": dict(snapshot.family_row_counts),
            "fiscal_vintage_counts": dict(snapshot.fiscal_vintage_counts),
            "fiscal_vintage_summary": self._vintage_summary(snapshot),
            "notes": list(snapshot.notes),
            "universe_count": snapshot.universe_count,
            "ranked_count": snapshot.ranked_count,
            "top_n": snapshot.top_n,
            "display_rows": self._display_rows,
            "excluded_count": len(snapshot.exclusions),
            "exclusion_reason_counts": snapshot.exclusion_reason_counts(),
            "rows": [
                self._project_row(row, rank)
                for rank, row in enumerate(snapshot.rows[: self._display_rows], start=1)
            ],
            "forward": self._forward(snapshot.trading_date),
        }

    @staticmethod
    def _vintage_summary(snapshot: Any) -> list[dict[str, Any]]:
        """재무 기준일 분포(비중 내림차순) — "이 단면에 몇 개 시점이 섞였나"를 한 줄로 읽게 한다."""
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
            "exchange": row.exchange,
            "sector": row.sector,
            "percentile_basis": row.percentile_basis,
            "sector_group_size": row.sector_group_size,
            "composite_score": round(row.composite_score, 1),
            "family_scores": dict(row.family_scores),
            "axis_percentiles": dict(row.axis_percentiles),
            "axis_values": dict(row.axis_values),
            "market_cap_usd": row.market_cap_usd,
            "median_dollar_volume_usd": row.median_dollar_volume_usd,
            "close": row.close,
            "close_date": row.close_date,
            "fiscal_period_end": row.fiscal_period_end,
            "total_equity_asof": row.total_equity_asof,
            "shares_asof": row.shares_asof,
            "months_accumulated": row.months_accumulated,
            "flags": list(row.flags),
            "blank_reasons": list(row.blank_reasons),
        }

    def _forward(self, trading_date: str | None = None) -> dict[str, Any]:
        """forward 등록·정산 요약 — 계약, 이 등재일 지평 상태, 같은 축 코호트 진행률."""
        path = us_core_screen_forward_path(self._learning_dir)
        try:
            raw = read_json_or_none(path)
        except (OSError, ValueError, TypeError) as exc:
            return {
                "available": False,
                "blank_reason": f"forward 등록부 판독 실패: {exc}"[:300],
                "source_file": str(path),
            }
        if not isinstance(raw, dict) or raw.get("schema") != US_FORWARD_SCHEMA:
            return {
                "available": False,
                "blank_reason": (
                    "forward 등록부가 아직 없습니다 — 스크린 생성 시 함께 등록됩니다."
                    if raw is None
                    else "forward 등록부 스키마가 다릅니다(재생성 필요)."
                ),
                "source_file": str(path),
            }
        registrations = raw.get("registrations")
        registrations = registrations if isinstance(registrations, list) else []
        matched = [
            item for item in registrations
            if isinstance(item, dict)
            and (not trading_date or item.get("screen_date") == trading_date)
        ]
        settlement = raw.get("settlement") if isinstance(raw.get("settlement"), dict) else {}
        registration = matched[-1] if matched else None
        cohorts = settlement.get("cohorts")
        cohorts = cohorts if isinstance(cohorts, list) else []
        cohort = next(
            (
                item
                for item in cohorts
                if isinstance(item, dict)
                and isinstance(registration, dict)
                and item.get("contract_hash") == registration.get("contract_hash")
                and item.get("families_present_counts")
                == registration.get("families_present_counts")
                and item.get("momentum_coverage_pct")
                == registration.get("momentum_coverage_pct")
            ),
            None,
        )
        return {
            "available": True,
            "source_file": str(path),
            "generated_at_utc": raw.get("generated_at_utc", ""),
            "contract": raw.get("contract") if isinstance(raw.get("contract"), dict) else {},
            "primary_horizon_days": PRIMARY_HORIZON_DAYS,
            "required_monthly_observations": REQUIRED_MONTHLY_OBSERVATIONS,
            "screen_count": raw.get("screen_count", len(registrations)),
            "measured_cell_count": raw.get("measured_cell_count", 0),
            "pending_cell_count": raw.get("pending_cell_count", 0),
            "settlement_implemented": bool(settlement.get("implemented")),
            # 구 등록부(v1 초기판)가 남아 있으면 재생성 전까지 거짓 정상으로 보이지 않는다.
            "settlement_blank_reason": settlement.get("blank_reason", ""),
            "monthly_observation_count": (
                cohort.get("monthly_observation_count", 0)
                if isinstance(cohort, dict)
                else 0
            ),
            "judgment_status": (
                cohort.get("judgment_status", "PENDING")
                if isinstance(cohort, dict)
                else "PENDING"
            ),
            "cohort": cohort,
            "registered_screen_dates": [
                item.get("screen_date") for item in registrations
                if isinstance(item, dict)
            ],
            "registration": registration,
        }


__all__ = [
    "DEFAULT_DISPLAY_ROWS",
    "DEFAULT_US_LEARNING_DIR",
    "DEFAULT_US_OBSERVE_DIR",
    "PRIMARY_HORIZON_DAYS",
    "REQUIRED_MONTHLY_OBSERVATIONS",
    "US_FORWARD_SCHEMA",
    "UsCoreScreenReader",
]
