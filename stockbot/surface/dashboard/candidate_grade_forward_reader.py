"""S9(d) 후보 등급/역행 태그 forward 정산 reader — 직독·재계산 0·read-only.

소스 = ``data/learning/candidate_grade_forward.json`` (생산자 = 분석 워커 슬롯
``_run_candidate_grade_forward_once`` → ``trade.learn.measurement.candidate_grade_forward``).
``core_screen_reader`` 와 같은 계열이다: 측정 산출물을 **직독**해 화면용으로 투영하고, 판정
계약과 표본 진행도를 함께 낸다 — 봇이 꺼져 있어도 최신 정산이 그대로 렌더된다.

정직 규약(빈 표·0 위장 금지):
  · 파일 부재/손상/스키마 불일치 → ``available=False`` + 사유(``blank_reason``).
  · 계약이 정한 월 독립관측에 못 미치면 ``verdict.status = INSUFFICIENT_SAMPLE`` 과 진행도를
    그대로 낸다 — 부분 표본으로 등급의 방향을 말하지 않는다(가중 0 유지).
  · 지평 미도래는 "측정 없음"이 아니라 **언제 판정되는지**(``pending_reason``)로 투영한다.
  · pooled 집계는 **관측이 겹친다**(같은 종목이 여러 스캔에 반복 등장) — 독립 표본 수가 아니라는
    사실을 ``caveats`` 로 함께 싣는다. 계약의 판정 축은 계속 월 단위 관측(``verdict``)이다.

경계: 이 reader 는 쓰기·주문·요청 능력이 없다. 등급은 랭킹·사이징에 들어가지 않으며(측정 없는
가중 금지) 이 화면도 그 사실을 바꾸지 않는다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.learning.measurement.candidate_grade_forward import (
    CONTROL_SAME_SCAN_PEERS,
    VERDICT_INSUFFICIENT_SAMPLE,
    read_grade_forward_report,
)
from stockbot.learning.measurement.core_screen_forward import (
    BASIS_NEXT_OPEN_TO_CLOSE,
    STATUS_MEASURED,
)
from stockbot.shared.paths import candidate_grade_forward_path

# pooled 집계가 무엇이고 무엇이 아닌지 — 화면이 이 문장을 그대로 읽어야 숫자가 오해되지 않는다.
POOLING_NOTE = (
    "등급별 pooled 값은 스캔별 평균을 표본수(n)로 가중한 것이다. 같은 종목이 여러 스캔에 "
    "반복 등장하므로 pooled n 은 독립 표본 수가 아니며, 계약의 판정 축은 월 단위 독립관측이다."
)
CAVEATS: tuple[str, ...] = (
    POOLING_NOTE,
    "역행 리더 상대수익의 대조군은 **같은 스캔의 태그 없는 후보**다(시장 지수 대비가 아니다) — "
    "스캔을 통과한 또래 대비이지 유니버스 대비가 아니다.",
    "CLOSE_TO_CLOSE 는 신호 자체의 힘을 보는 참고 기준이고, 스캔이 그 종가를 보고 만들어진 "
    "경우 실행 불가능한 가격이다. primary 기준은 계약이 정한 익일(결정 시각 이후 첫) 시가다.",
)


def _finite(value: Any) -> float | None:
    return value if isinstance(value, (int, float)) and not isinstance(value, bool) else None


def _horizon_view(horizon: dict[str, Any], *, basis: str) -> dict[str, Any]:
    """한 지평 투영 — primary 기준 하나만 펼치고 나머지 기준은 rank_ic 로만 남긴다."""
    cohorts = [
        {
            "grade": row.get("grade"),
            "n": row.get("n"),
            "listed": row.get("listed"),
            "mean_return": _finite(row.get("mean_return")),
            "median_return": _finite(row.get("median_return")),
            "hit_rate": _finite(row.get("hit_rate")),
            "dropped": row.get("dropped") or {},
        }
        for row in horizon.get("cohorts") or []
        if row.get("basis") == basis
    ]
    contrasts = [
        {
            "tag": row.get("tag"),
            "control": row.get("control", CONTROL_SAME_SCAN_PEERS),
            "tagged_n": row.get("tagged_n"),
            "tagged_listed": row.get("tagged_listed"),
            "tagged_mean": _finite(row.get("tagged_mean")),
            "peer_n": row.get("peer_n"),
            "peer_mean": _finite(row.get("peer_mean")),
            "relative_mean": _finite(row.get("relative_mean")),
            "relative_median": _finite(row.get("relative_median")),
        }
        for row in horizon.get("tag_contrasts") or []
        if row.get("basis") == basis
    ]
    return {
        "horizon_days": horizon.get("horizon_days"),
        "is_primary": bool(horizon.get("is_primary")),
        "status": horizon.get("status"),
        "measured": horizon.get("status") == STATUS_MEASURED,
        "exit_date": horizon.get("exit_date", ""),
        "pending_reason": horizon.get("pending_reason", ""),
        "rank_ic": horizon.get("rank_ic") or {},
        "primary_rank_ic": _finite((horizon.get("rank_ic") or {}).get(basis)),
        "grades": cohorts,
        "counter_trend": contrasts,
    }


def _scan_view(evaluation: dict[str, Any], *, basis: str) -> dict[str, Any]:
    horizons = [_horizon_view(h, basis=basis) for h in evaluation.get("horizons") or []]
    primary = next((h for h in horizons if h["is_primary"]), None)
    return {
        "trading_date": evaluation.get("trading_date", ""),
        "scan_mode": evaluation.get("scan_mode", ""),
        "decision_at_utc": evaluation.get("decision_at_utc", ""),
        "entry_date": evaluation.get("entry_date", ""),
        "entry_open_date": evaluation.get("entry_open_date", ""),
        "source_file": evaluation.get("source_file", ""),
        "candidate_count": evaluation.get("candidate_count", 0),
        "graded_count": evaluation.get("graded_count", 0),
        "grade_counts": evaluation.get("grade_counts") or {},
        "tag_counts": evaluation.get("tag_counts") or {},
        "blank_reason": evaluation.get("blank_reason", ""),
        "primary": primary,
        "reference": [h for h in horizons if not h["is_primary"]],
    }


def _pooled(scans: list[dict[str, Any]]) -> dict[str, Any]:
    """측정된 primary 지평만 n-가중으로 합친다(중앙값은 합산 불가라 내지 않는다)."""
    grades: dict[str, dict[str, float]] = {}
    tags: dict[str, dict[str, float]] = {}
    ics: list[float] = []
    measured = 0
    for scan in scans:
        primary = scan.get("primary")
        if not primary or not primary.get("measured"):
            continue
        measured += 1
        ic = primary.get("primary_rank_ic")
        if ic is not None:
            ics.append(float(ic))
        for row in primary.get("grades") or []:
            grade, n, mean = row.get("grade"), row.get("n") or 0, row.get("mean_return")
            if not grade or not n or mean is None:
                continue
            bucket = grades.setdefault(grade, {"scans": 0, "n": 0, "weighted": 0.0})
            bucket["scans"] += 1
            bucket["n"] += n
            bucket["weighted"] += float(mean) * n
        for row in primary.get("counter_trend") or []:
            tag = row.get("tag")
            tagged_n, tagged_mean = row.get("tagged_n") or 0, row.get("tagged_mean")
            peer_n, peer_mean = row.get("peer_n") or 0, row.get("peer_mean")
            if not tag or not tagged_n or tagged_mean is None:
                continue
            bucket = tags.setdefault(
                tag,
                {"scans": 0, "tagged_n": 0, "tagged_weighted": 0.0, "peer_n": 0, "peer_weighted": 0.0},
            )
            bucket["scans"] += 1
            bucket["tagged_n"] += tagged_n
            bucket["tagged_weighted"] += float(tagged_mean) * tagged_n
            if peer_n and peer_mean is not None:
                bucket["peer_n"] += peer_n
                bucket["peer_weighted"] += float(peer_mean) * peer_n
    grade_rows = []
    for grade in sorted(grades):
        bucket = grades[grade]
        n = int(bucket["n"])
        grade_rows.append({
            "grade": grade,
            "scans": int(bucket["scans"]),
            "n": n,
            "mean_return": round(bucket["weighted"] / n, 6) if n else None,
        })
    tag_rows = []
    for tag in sorted(tags):
        bucket = tags[tag]
        tagged_n, peer_n = int(bucket["tagged_n"]), int(bucket["peer_n"])
        tagged_mean = bucket["tagged_weighted"] / tagged_n if tagged_n else None
        peer_mean = bucket["peer_weighted"] / peer_n if peer_n else None
        tag_rows.append({
            "tag": tag,
            "control": CONTROL_SAME_SCAN_PEERS,
            "scans": int(bucket["scans"]),
            "tagged_n": tagged_n,
            "tagged_mean": None if tagged_mean is None else round(tagged_mean, 6),
            "peer_n": peer_n,
            "peer_mean": None if peer_mean is None else round(peer_mean, 6),
            "relative_mean": (
                None
                if tagged_mean is None or peer_mean is None
                else round(tagged_mean - peer_mean, 6)
            ),
        })
    return {
        "measured_scans": measured,
        "grades": grade_rows,
        "counter_trend": tag_rows,
        "rank_ic_mean": round(sum(ics) / len(ics), 6) if ics else None,
        "rank_ic_scans": len(ics),
        "pooling_note": POOLING_NOTE,
    }


class CandidateGradeForwardReader:
    """후보 등급/역행 태그 forward 정산을 데스크 카드용으로 투영한다(read-only)."""

    def __init__(self, learning_dir: str | Path, *, recent_scans: int = 10) -> None:
        self._learning_dir = Path(learning_dir)
        self._recent = max(1, recent_scans)

    def state(self) -> dict[str, Any]:
        path = candidate_grade_forward_path(self._learning_dir)
        report = read_grade_forward_report(path)
        if report is None:
            return {
                "available": False,
                "source_file": str(path),
                "blank_reason": (
                    "등급 forward 정산 리포트가 아직 없습니다 — 분석 워커의 정산 슬롯이 "
                    "하루 1회 생성합니다(후보 파일 + 일봉 캐시만 소비·네트워크 0)."
                ),
                "caveats": list(CAVEATS),
            }
        contract = report.get("contract") or {}
        basis = contract.get("basis") or BASIS_NEXT_OPEN_TO_CLOSE
        evaluations = [e for e in (report.get("evaluations") or []) if isinstance(e, dict)]
        graded = [e for e in evaluations if (e.get("graded_count") or 0) > 0]
        scans = [_scan_view(e, basis=basis) for e in graded]
        verdict = report.get("verdict") or {}
        return {
            "available": True,
            "source_file": str(path),
            "generated_at_utc": report.get("generated_at_utc", ""),
            "market": report.get("market", ""),
            "price_source": report.get("price_source", ""),
            "price_basis_counts": report.get("price_basis_counts") or {},
            "calendar_last_date": report.get("calendar_last_date", ""),
            "contract": contract,
            "grade_scores": report.get("grade_scores") or {},
            "control": report.get("control", CONTROL_SAME_SCAN_PEERS),
            "scan_count": report.get("scan_count", 0),
            "graded_scan_count": len(graded),
            "measured_horizon_count": report.get("measured_horizon_count", 0),
            # 표본 미달이면 status = INSUFFICIENT_SAMPLE 과 사유가 그대로 나간다(방향 무결론).
            "verdict": verdict,
            "insufficient_sample": verdict.get("status") == VERDICT_INSUFFICIENT_SAMPLE,
            "aggregate": _pooled(scans),
            "scans": scans[-self._recent:][::-1],
            "skipped": report.get("skipped") or [],
            "caveats": list(CAVEATS),
        }


__all__ = ["CAVEATS", "POOLING_NOTE", "CandidateGradeForwardReader"]
