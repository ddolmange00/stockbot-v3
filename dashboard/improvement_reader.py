"""봇 발전 패널 리더 — improvement_loop promotion 기록 read-only 집계 (P1-4b).

``improvement_loop``이 ``shared/improvement/promotion_record_*.json`` 으로 쓴 promotion 기록(측정→
가중 사이클 산출: DSR/purged-PBO·≥2 disjoint cohort probation을 통과한 시그널 후보)을 최신순으로
읽어 "봇이 forward 측정으로 무엇을 배웠나(무엇이 promotion 후보가 됐나)"를 노출한다.

read-only passthrough — 대시보드는 절대 재계산하지 않는다(improvement_loop이 이미 산출한 기록을 읽기만;
look-ahead·중복측정 방지, shadow_reader의 verdict passthrough와 동형). 파일 부재/손상/구스키마 →
정직 offline(절대 raise/날조 안 함). promotion = "가중됨"이 아니라 "측정 통과한 가중 *후보 증거*"임을
패널이 명시한다(V3 ⑤ measure-then-weight: 가중은 여전히 사람/calibration 결정, 이 루프는 weight를 안 켠다).
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any

IMPROVEMENT_SCHEMA = "improvement.v1"

# promotion 기록 이력 표시 상한(최신 우선). 전체는 디스크에 남고 패널만 자른다.
_MAX_HISTORY = 20


def _as_list(v: Any) -> list:
    return v if isinstance(v, list) else []


def _shape_verdict(v: dict[str, Any]) -> dict[str, Any]:
    """ConfigVerdict.to_dict 패스스루(표시 필드 선별 — config별 promotion 판정 + cohort 통과수)."""
    if not isinstance(v, dict):
        return {}
    return {
        "config_name": v.get("config_name"),
        "promoted": bool(v.get("promoted", False)),
        "n_cohorts_cleared": v.get("n_cohorts_cleared"),
        "n_cohorts_evaluated": v.get("n_cohorts_evaluated"),
        "summary": v.get("summary"),
    }


def shape_record(d: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """promotion_record JSON(이미 PromotionRecord.to_dict 산출물) → 패널 표시 필드 선별 passthrough."""
    return {
        "source_file": source_file,
        "label": d.get("label"),
        "generated_at_utc": d.get("generated_at_utc"),
        "git_sha": d.get("git_sha"),
        "forward_days": d.get("forward_days"),
        "n_cohorts": d.get("n_cohorts"),
        "cohort_dates": _as_list(d.get("cohort_dates")),
        "n_configs_tested": d.get("n_configs_tested"),
        "significant_tags": _as_list(d.get("significant_tags")),
        "promoted": [_shape_verdict(v) for v in _as_list(d.get("promoted"))],
        "not_promoted": [_shape_verdict(v) for v in _as_list(d.get("not_promoted"))],
        "insufficient_evidence": bool(d.get("insufficient_evidence", False)),
        "selection_mode": d.get("selection_mode"),
        "f2_caveat_applies": bool(d.get("f2_caveat_applies", False)),
        "note": d.get("note"),
    }


def shape_record_summary(d: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """이력 행용 축약(헤더 + promotion 건수만)."""
    return {
        "source_file": source_file,
        "label": d.get("label"),
        "generated_at_utc": d.get("generated_at_utc"),
        "git_sha": d.get("git_sha"),
        "n_promoted": len(_as_list(d.get("promoted"))),
        "n_not_promoted": len(_as_list(d.get("not_promoted"))),
        "insufficient_evidence": bool(d.get("insufficient_evidence", False)),
        "selection_mode": d.get("selection_mode"),
    }


class ImprovementReader:
    """``shared/improvement/promotion_record_*.json`` 를 read-only로 집계(최신 = 상세, 나머지 = 이력)."""

    def __init__(self, improvement_dir: str | Path) -> None:
        self._dir = Path(improvement_dir)

    def _records_newest_first(self) -> list[Path]:
        try:
            files = [
                p for p in self._dir.glob("promotion_record_*.json") if p.is_file()
            ]
        except OSError:
            return []
        dated: list[tuple[float, Path]] = []
        for p in files:
            try:
                dated.append((p.stat().st_mtime, p))
            except OSError:
                continue
        dated.sort(key=lambda x: x[0], reverse=True)
        return [p for _, p in dated]

    def _load(self, path: Path) -> dict[str, Any] | None:
        try:
            with path.open(encoding="utf-8") as fh:
                d = json.load(fh)
        except (OSError, ValueError):  # ValueError = JSONDecodeError + UnicodeDecodeError
            return None
        return d if isinstance(d, dict) else None

    def state(self) -> dict[str, Any]:
        """대시보드 ``/api/improvement`` 엔벨로프 — 최신 promotion 기록 상세 + 이력(없으면 offline)."""
        paths = self._records_newest_first()
        latest: dict[str, Any] | None = None
        history: list[dict[str, Any]] = []
        for p in paths[:_MAX_HISTORY]:
            d = self._load(p)
            if d is None:
                continue
            if latest is None:
                latest = shape_record(d, p.name)
            else:
                history.append(shape_record_summary(d, p.name))
        return {
            "schema_version": IMPROVEMENT_SCHEMA,
            "latest": latest,
            "history": history,
            "data_status": "live" if latest is not None else "offline",
        }
