"""측정 탭 — situation/regimexside/setup/grade cohort EOD 리더 (read-only·offline-honest).

소스 = ``<log_dir>/<mode>/cohort_report_<date>.json`` — ``scripts/run_eod_cohort.py`` 가 장-오프타임에
RunMode 파티션의 trade_events 를 집계해 생산하는 EOD 코호트 스냅샷(생산자 SSOT =
``trade.learn.exit_attribution.cohort_report.build_cohort_report``). 이 리더는 그중 **최신 1개**(mtime 내림차순)
를 직독해 축별(setup·grade·situation·regimexside) net-R 표로 투영한다(재계산 0·passthrough).

surface_export(운영 스냅샷)에 얹지 않고 **직독 리더**로 둔 이유(shadow_perf_reader 패턴):
  - cohort 리포트는 별도 launchd 배치(EOD·봇 export 주기와 독립)가 ledger 파티션에 쓰는 *측정* 산출물이다.
    직독하면 봇이 꺼져 있어도 최신 EOD 리포트가 매 요청마다 렌더된다(운영 스냅샷 export 사이클에 묶이지 않음).
  - 기존 측정 패널(ShadowReader=verdict_dir 직독, ShadowPerfReader=ledger 파티션 직독)과 동형 — 측정 탭에 속한다.

정직(날조 금지):
  - **offline**: cohort 리포트 파일 부재(EOD 미실행) → ``available=False`` + 빈 축(가짜 0 아님).
  - **broken**: 손상(JSON/IO)·구버전 스키마(``version`` != 현행 v2) → ``error`` 로 사문 유실 방지 + 빈 축.
    구버전(v1)은 situation·regimexside 축이 없으므로 라이브 위장하지 않고 broken 으로 정직 표기.
  - **sparse**: 소표본 셀(n < :data:`SITUATION_COHORT_MIN_N`)은 ``sparse``/``sample_note`` 로 표본 부족을
    각인(판정 승격 금지 — 생산자 ``_annotate_sparse`` 와 동일 하한 SSOT).
"""
from __future__ import annotations

import json
import math
from pathlib import Path
from typing import Any

from stockbot.learning.exit_attribution.cohort_report import (
    COHORT_REPORT_VERSION,
    SITUATION_COHORT_MIN_N,
)

# 리포트가 노출하는 코호트 축(생산자 build_cohort_report 의 키) → 화면 라벨. situation_regime 은 표본이
# 가장 희박한 복합축이라 표에서 제외한다. LLM 축은 증분가치 판정의 필수 감사 표면이므로 passthrough 한다.
_AXIS_KEYS: tuple[tuple[str, str], ...] = (
    ("setup", "cohorts"),
    ("grade", "grade_cohorts"),
    ("situation", "situation_cohorts"),
    ("regime_side", "regime_side_cohorts"),
    ("llm_arm", "llm_arm_cohorts"),
    ("llm_lineage", "llm_lineage_cohorts"),
)


def _finite(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if math.isfinite(f) else None


def _project_row(raw: Any) -> dict[str, Any] | None:
    """CohortStats.to_dict → 표시 행(label·n·win_rate·net-R 평균·누적 + sparse 표본부족 각인). 비-dict=skip."""
    if not isinstance(raw, dict):
        return None
    n = raw.get("n")
    n = n if isinstance(n, int) and not isinstance(n, bool) else None
    # sparse: situation/regime 축은 생산자가 sample_insufficient 를 각인(있으면 그대로), setup/grade 축은
    # 미각인이라 동일 하한(SITUATION_COHORT_MIN_N)으로 표시레벨 파생(임계 SSOT 단일).
    flagged = raw.get("sample_insufficient")
    if isinstance(flagged, bool):
        sparse = flagged
    else:
        sparse = n is not None and n < SITUATION_COHORT_MIN_N
    note = raw.get("sample_note")
    if sparse and not (isinstance(note, str) and note):
        note = f"표본 부족(n={n if n is not None else '?'} < {SITUATION_COHORT_MIN_N}) — 판정 보류"
    return {
        "label": str(raw.get("setup_archetype") or "—"),
        "n": n,
        "win_rate": _finite(raw.get("win_rate")),
        "expectancy_r": _finite(raw.get("expectancy_r")),
        "net_r_total": _finite(raw.get("net_r_total")),
        "ranking_key_basis": raw.get("ranking_key_basis"),
        "sparse": sparse,
        "sample_note": note if isinstance(note, str) and note else None,
    }


def _project_axis(doc: dict[str, Any], report_key: str) -> list[dict[str, Any]]:
    raw = doc.get(report_key)
    rows: list[dict[str, Any]] = []
    for r in raw if isinstance(raw, list) else []:
        row = _project_row(r)
        if row is not None:
            rows.append(row)
    return rows


def _summary(doc: dict[str, Any]) -> dict[str, Any]:
    s = doc.get("summary") if isinstance(doc.get("summary"), dict) else {}
    return {
        "total_trades": s.get("total_trades"),
        "closed_trades": s.get("closed_trades"),
        "eligible_trades": s.get("eligible_trades"),
        "cohort_count": s.get("cohort_count"),
    }


def _llm_comparison(doc: dict[str, Any]) -> dict[str, Any]:
    """생산자 비교 판정을 재계산하지 않고 안전한 표시 형상으로만 투영한다."""
    raw = doc.get("llm_comparison")
    if not isinstance(raw, dict):
        return {}
    coverage = raw.get("coverage")
    warnings = raw.get("warnings")
    trial_ids = raw.get("policy_trial_ids")
    return {
        "coverage": dict(coverage) if isinstance(coverage, dict) else {},
        "comparison_ready": raw.get("comparison_ready")
        if isinstance(raw.get("comparison_ready"), bool)
        else False,
        "policy_trial_ids": [str(x) for x in trial_ids]
        if isinstance(trial_ids, list)
        else [],
        "warnings": [str(x) for x in warnings]
        if isinstance(warnings, list)
        else [],
        "note": raw.get("note") if isinstance(raw.get("note"), str) else None,
    }


def _empty_axes() -> dict[str, list[dict[str, Any]]]:
    return {name: [] for name, _ in _AXIS_KEYS}


class CohortReader:
    """EOD cohort 리포트 직독 → 축별 net-R 표. mode 파티션 인지(기본 counterfactual=shadow)."""

    def __init__(self, log_dir: str | Path, *, mode: str = "counterfactual") -> None:
        self._mode = mode
        self._dir = Path(log_dir) / mode

    def _latest(self) -> Path | None:
        """``cohort_report_*.json`` 중 최신(mtime 내림차순) 1개. 부재/디렉토리 접근 실패 → None."""
        try:
            files = [
                p for p in self._dir.glob("cohort_report_*.json") if p.is_file()
            ]
            files.sort(key=lambda p: (p.stat().st_mtime, p.name), reverse=True)
        except OSError:
            return None
        return files[0] if files else None

    def _offline(self) -> dict[str, Any]:
        return {
            "mode": self._mode,
            "available": False,
            "data_status": "offline",
            "source_file": None,
            "asof_session": None,
            "created_at": None,
            "version": None,
            "summary": {},
            "axes": _empty_axes(),
            "llm_comparison": {},
            "blank_reason": "cohort 리포트 없음(정상 — EOD 측정 미실행).",
            "error": None,
        }

    def _broken(self, error: str, *, source_file: str | None) -> dict[str, Any]:
        return {
            "mode": self._mode,
            "available": False,
            "data_status": "broken",
            "source_file": source_file,
            "asof_session": None,
            "created_at": None,
            "version": None,
            "summary": {},
            "axes": _empty_axes(),
            "llm_comparison": {},
            "blank_reason": None,
            "error": error[:300],
        }

    def state(self) -> dict[str, Any]:
        path = self._latest()
        if path is None:
            return self._offline()
        try:
            doc = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            return self._broken(f"cohort 리포트 손상: {exc}", source_file=path.name)
        if not isinstance(doc, dict):
            return self._broken("cohort 리포트가 JSON 객체가 아님.", source_file=path.name)
        version = doc.get("version")
        if version != COHORT_REPORT_VERSION:
            # 구버전(v1)엔 situation·regimexside 축이 없다 → 라이브 위장 대신 broken 정직 표기.
            return self._broken(
                f"cohort 리포트 구버전 스키마(version={version}, 현행 {COHORT_REPORT_VERSION}) "
                "— situation/regimexside 축 부재.",
                source_file=path.name,
            )
        axes = {name: _project_axis(doc, key) for name, key in _AXIS_KEYS}
        return {
            "mode": self._mode,
            "available": True,
            "data_status": "live",
            "source_file": path.name,
            "asof_session": doc.get("asof_session"),
            "created_at": doc.get("created_at"),
            "version": version,
            "summary": _summary(doc),
            "axes": axes,
            "llm_comparison": _llm_comparison(doc),
            "blank_reason": (
                None if any(axes.values()) else "cohort 셀 0건(청산 표본 부족 — EOD 누적 전)."
            ),
            "error": None,
        }
