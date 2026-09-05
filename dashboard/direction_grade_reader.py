"""W6-b/W6-g 종목 상대방향 등급 2팔 정산 reader — 직독·재계산 0·read-only.

소스 = ``data/learning/stock_direction_grade_forward.json`` (KR) ·
``data/us/learning/us_stock_direction_grade_forward.json`` (US).
생산자 = 분석 워커 슬롯 ``_run_stock_direction_grade_once`` / ``_run_us_stock_direction_grade_once``
(각각 ``trade.learn.measurement.stock_direction_grade`` ·
``us_trade.learn.measurement.us_stock_direction_grade`` 의 정산 진입점을 하루 1회 돌린다).

두 시장을 **한 reader** 로 내는 이유: 계산이 커널 하나(``trade.shared.quant.direction_grade``)라
피처·정규화·분위·지평·기준가·대조군·표본 하한이 같고, 통화가 붙는 축(유니버스 임계·왕복 비용)만
시장 서브클래스가 갈아 끼운다. 투영을 두 벌로 두면 같은 계약이 화면에서 서로 다른 어휘로 읽힌다.

표시 계약(quant 검수 결론 — 이 reader 가 강제한다):
  · **확률 숫자를 내지 않는다.** 이 축의 산출은 같은 날 횡단면의 상대 순위(Q1~Q5)와 그 순위의
    사후 정산뿐이다. "오를 확률" 류 어휘·값은 리포트에 존재하지도 않는다.
  · ``UNDETECTABLE_AT_THIS_N`` 이면 **진행도(n/최소관측)만** 낸다 — 부분 표본의 IC·수익 평균을
    카드에 올리면 결론처럼 읽힌다.
  · ``PASS``/``FAIL`` 일 때만 두 팔의 실측치(평균·NW t·양수 비율)·꼬리(MDD·최대 연속손실·최악
    관측·왜도)·규모 버킷별 IC·비용 모델을 함께 낸다(평균만 보고 판단하지 않게 항상 동봉).
  · 소급 등록 표본(``BACKFILLED_SNAPSHOT``)은 **판정 상태와 무관하게** 건수와 사유를 낸다 —
    그 수가 곧 진행도의 품질이고, 숨기면 표본이 실제보다 좋아 보인다(생존편향).
  · 파일 부재/손상/스키마 불일치 → ``available=False`` + 사유. 빈 표·0 으로 위장하지 않는다.

경계: 쓰기·주문·요청 능력이 없다. 이 축의 가중은 0 이며(계약이 강제) 이 화면도 그것을 바꾸지 않는다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from trade.learn.measurement.stock_direction_grade import read_report as read_kr_grade_report
from trade.shared.paths import (
    stock_direction_grade_report_path,
    us_stock_direction_grade_report_path,
)
from trade.shared.quant.direction_grade import (
    ARM_NET_EXCESS,
    ARM_RANK_IC,
    MEMBERSHIP_BACKFILLED,
    SIZE_LABELS,
    STATUS_MEASURED,
    STATUS_PENDING,
    VERDICT_UNDETECTABLE,
)

from us_trade.learn.measurement.us_stock_direction_grade import (
    read_report as read_us_grade_report,
)

#: 리포트가 없을 때(= 워커 슬롯 첫 실행 전) 카드가 그대로 읽는 사유. 빈 카드를 만들지 않는다.
BLANK_NO_REPORT = (
    "방향 등급 2팔 정산 리포트가 아직 없습니다 — 분석 워커 슬롯 첫 실행 전입니다"
    "(하루 1회 · 일봉 원장 + 멤버십 스냅샷만 소비 · 네트워크 0 · 주문 0)."
)
#: 파일은 있는데 판독이 안 되는 경우. "아직 안 만들어졌다"와 **다른 사실**이라 사유를 분리한다.
BLANK_UNREADABLE = (
    "리포트 파일은 있으나 판독할 수 없습니다(손상 또는 다른 schema) — "
    "빈 표로 위장하지 않고 사유를 남깁니다."
)
#: 어휘 락. 이 축은 0~1 예보를 산출하지 않는다(리포트에 그런 필드가 없다).
NO_PROBABILITY_NOTE = (
    "이 축은 개별 종목의 상승 확률을 내지 않습니다 — 산출은 같은 날 횡단면의 상대 순위"
    "(Q1~Q5)와 그 순위가 앞으로 값을 했는지의 사후 정산뿐입니다."
)
#: 두 팔을 통과해도 가중은 0 이다(계약 ``weight`` 가 0 이 아니면 생산자가 예외를 던진다).
WEIGHT_NOTE = (
    "이 축의 가중은 0 입니다 — 두 팔을 동시에 통과해도 랭킹·사이징·진입에 자동으로 들어가지 "
    "않습니다(가중 승격은 owner 판정)."
)
#: 표본 미달 구간에서 수치를 비우는 이유. 카드가 "값이 없다"가 아니라 "안 낸다"로 읽혀야 한다.
UNDETECTABLE_NOTE = (
    "표본이 계약 하한 미만이라 어느 방향도 판정하지 않습니다 — 부분 표본의 IC·수익 수치는 "
    "표시하지 않습니다(진행도만)."
)
#: 소급 표본 배지 문구.
MEMBERSHIP_BACKFILLED_NOTE = (
    f"소급 등록분은 {MEMBERSHIP_BACKFILLED} 로 각인됩니다 — 오늘의 상장 목록으로 과거를 되재는 "
    "표본이라 상장폐지 종목이 빠져 있습니다(생존편향)."
)
#: 두 시장을 나란히 읽어도 되는 근거. 어긋나면 같은 카드에 두면 안 된다.
COMPARABLE_AXIS = (
    "동일 커널·동일 피처/정규화/분위·동일 지평·동일 기준가(다음 시가→지평일 종가)·동일 대조군·"
    "동일 표본 하한 — 시장별로 다른 것은 통화 축(유니버스 임계)과 비용 모델뿐입니다."
)

#: ``net_excess`` 팔 detail 중 **커널이 항상 붙이는 고정 키**. 나머지는 시장별 비용 축(cost_detail)
#: 이라 이 여집합이 곧 "이 시장이 실제로 뺀 비용 모델"이다(KR=상수 1키 · US=요율 모델 다키).
#: 근거 = ``trade/shared/quant/direction_grade.py::net_excess_arm`` 의 detail 조립 순서.
_NET_EXCESS_FIXED_KEYS = frozenset({
    "bucket", "control",
    "mean_turnover_fraction", "mean_gross_pct", "mean_net_pct", "mean_control_pct",
    "net_max_drawdown_pct", "net_max_consecutive_negative",
    "net_worst_observation_pct", "net_skew",
})


def _arm_view(arm: dict[str, Any]) -> dict[str, Any]:
    """한 팔의 실측치(패스스루). 단위 변환·재계산 없음 — 표기는 화면 포매터 소관."""
    return {
        "arm": arm.get("arm"),
        "conclusion": arm.get("conclusion"),
        "n_observations": arm.get("n_observations"),
        "required_observations": arm.get("required_observations"),
        "mean": arm.get("mean"),
        "t_iid": arm.get("t_iid"),
        "t_newey_west": arm.get("t_newey_west"),
        "positive_pct": arm.get("positive_pct"),
    }


def _size_bucket_rows(detail: dict[str, Any]) -> list[dict[str, Any]]:
    """규모 버킷별 rank-IC — 계약 라벨 순서(S1..S5)로 고정한다(dict 순서에 기대지 않는다)."""
    by_size = detail.get("by_size_bucket")
    if not isinstance(by_size, dict):
        return []
    rows = []
    for label in SIZE_LABELS:
        row = by_size.get(label)
        if not isinstance(row, dict):
            continue
        rows.append({
            "bucket": label,
            "n_observations": row.get("n_observations"),
            "mean": row.get("mean"),
            "t_newey_west": row.get("t_newey_west"),
        })
    return rows


class DirectionGradeReader:
    """KR/US 방향 등급 2팔 정산을 한 카드로 투영한다(read-only · 쓰기·주문 능력 0)."""

    def __init__(self, learning_dir: str | Path, us_learning_dir: str | Path) -> None:
        self._kr_learning_dir = Path(learning_dir)
        self._us_learning_dir = Path(us_learning_dir)

    def state(self, market: str | None = None) -> dict[str, Any]:
        """``market`` 미지정이면 두 시장, 지정하면 그 시장만(라우트가 어휘를 미리 검증한다)."""
        wanted = market.strip().upper() if isinstance(market, str) and market.strip() else None
        views = [
            self._market_view(
                "KR",
                stock_direction_grade_report_path(self._kr_learning_dir),
                read_kr_grade_report,
            ),
            self._market_view(
                "US",
                us_stock_direction_grade_report_path(self._us_learning_dir),
                read_us_grade_report,
            ),
        ]
        return {
            "requested_market": wanted or "ALL",
            "markets": [v for v in views if wanted is None or v["market"] == wanted],
            "comparable_axis": COMPARABLE_AXIS,
            "no_probability_note": NO_PROBABILITY_NOTE,
            "weight_note": WEIGHT_NOTE,
        }

    @staticmethod
    def _market_view(market: str, path: Path, reader) -> dict[str, Any]:
        report = reader(path)
        if report is None:
            return {
                "market": market,
                "available": False,
                "source_file": str(path),
                "blank_reason": BLANK_UNREADABLE if path.exists() else BLANK_NO_REPORT,
            }
        contract = report.get("contract") or {}
        verdict = report.get("verdict") or {}
        arms = {a.get("arm"): a for a in (report.get("arms") or []) if isinstance(a, dict)}
        observations = [o for o in (report.get("observations") or []) if isinstance(o, dict)]
        measured_dates = sorted(
            str(o.get("observation_date") or "")
            for o in observations
            if o.get("status") == STATUS_MEASURED
        )
        undetectable = verdict.get("status") == VERDICT_UNDETECTABLE
        view: dict[str, Any] = {
            "market": market,
            "available": True,
            "source_file": str(path),
            "generated_at_utc": report.get("generated_at_utc", ""),
            "revision": contract.get("revision", ""),
            "weight": contract.get("weight"),
            "contract": contract,
            "verdict": verdict,
            "undetectable": undetectable,
            "ledger_rows": report.get("ledger_rows", 0),
            "measured_observations": report.get("measured_observations", 0),
            "pending_observations": report.get("pending_observations", 0),
            "first_measured_date": measured_dates[0] if measured_dates else "",
            "last_measured_date": measured_dates[-1] if measured_dates else "",
            # 미도래 관측은 "측정 없음"이 아니라 **언제 판정되는지**로 낸다(수치 0건).
            "pending": [
                {
                    "observation_date": o.get("observation_date"),
                    "pending_reason": o.get("pending_reason"),
                }
                for o in observations
                if o.get("status") == STATUS_PENDING
            ],
            # 소급 표본은 판정 상태와 무관하게 항상 노출한다(숨기면 표본이 좋아 보인다).
            "backfilled_observations": verdict.get("backfilled_observations", 0),
            "membership_basis_note": MEMBERSHIP_BACKFILLED_NOTE,
        }
        if undetectable:
            view["undetectable_note"] = UNDETECTABLE_NOTE
            return view
        rank_ic = arms.get(ARM_RANK_IC) or {}
        net_excess = arms.get(ARM_NET_EXCESS) or {}
        rank_ic_detail = rank_ic.get("detail") or {}
        net_detail = net_excess.get("detail") or {}
        view["rank_ic"] = _arm_view(rank_ic) if rank_ic else None
        view["net_excess"] = _arm_view(net_excess) if net_excess else None
        view["rank_ic_by_size"] = _size_bucket_rows(rank_ic_detail)
        view["net_excess_basis"] = {
            "bucket": net_detail.get("bucket"),
            "control": net_detail.get("control"),
            "mean_turnover_fraction": net_detail.get("mean_turnover_fraction"),
            "mean_gross_pct": net_detail.get("mean_gross_pct"),
            "mean_net_pct": net_detail.get("mean_net_pct"),
            "mean_control_pct": net_detail.get("mean_control_pct"),
        }
        # 평균만 보고 판단하지 않게 꼬리를 항상 동봉한다(생산자가 표본 크기와 무관하게 싣는 값).
        view["tail"] = {
            "net_max_drawdown_pct": net_detail.get("net_max_drawdown_pct"),
            "net_max_consecutive_negative": net_detail.get("net_max_consecutive_negative"),
            "net_worst_observation_pct": net_detail.get("net_worst_observation_pct"),
            "net_skew": net_detail.get("net_skew"),
        }
        view["cost_model"] = {
            key: value for key, value in sorted(net_detail.items())
            if key not in _NET_EXCESS_FIXED_KEYS
        }
        return view


__all__ = [
    "BLANK_NO_REPORT",
    "BLANK_UNREADABLE",
    "COMPARABLE_AXIS",
    "MEMBERSHIP_BACKFILLED_NOTE",
    "NO_PROBABILITY_NOTE",
    "UNDETECTABLE_NOTE",
    "WEIGHT_NOTE",
    "DirectionGradeReader",
]
