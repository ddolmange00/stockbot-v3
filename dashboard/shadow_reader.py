"""주식봇 측정(verdict) 리더 — read-only 집계.

reject_tracker forward 측정 리포트(``<verdict_dir>/*eod*.json`` over-filter + ``*tag_verdict*.json``
tag lift)를 **읽기만** 해 `/api/shadow` 로 노출한다(대시보드 재계산 금지 = look-ahead 오염·중복 방지).

O-4(2026-07-19): Gen1 페이퍼 원장 축(``paper_order_log.jsonl`` FIFO 페어링·entry action 조인 —
V2 shadow_analysis 이식분)은 **절제**했다 — 그 로그를 쓰는 생산자가 D6(Gen1 EventLogWriter 폐기)
이후 0 이라 영원히 빈 표를 읽는 死 경로였고, 실손익 표시는 Gen2 ``ShadowPerfReader``
(counterfactual trade_events)가 담당한다. 원문 = git 이력(67a1df7 이전).

모든 경로는 호출자가 주입(env). 파일 부재/손상/구스키마 → 정직 offline(절대 raise/날조 안 함).
"""
from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from trade.shared.quant.cost_model import DEFAULT_KR_COST

SHADOW_DASHBOARD_SCHEMA = "shadow_dashboard.v2"  # v2(O-4): ledger 축 절제(Gen1 死)

_MAX_TAG_ROWS = 40  # tag_verdict 표시 행 상한


# --------------------------------------------------------------------------- #
# 순수 헬퍼 (날조 없음 · 0-나눗셈/NaN 가드)
# --------------------------------------------------------------------------- #
def _float_or_none(v: Any) -> float | None:
    try:
        f = float(v)
    except (TypeError, ValueError):
        return None
    return f if f == f and f not in (float("inf"), float("-inf")) else None


def _int_or_zero(v: Any) -> int:
    try:
        return int(v)
    except (TypeError, ValueError):
        return 0


def _int_or_none(v: Any) -> int | None:
    """정수면 int, 부재/비정수면 None. 리포트 필드 부재를 '0건'으로 날조하지 않음(unknown≠0)."""
    try:
        return int(v)
    except (TypeError, ValueError):
        return None


# --------------------------------------------------------------------------- #
# 비용모델 (net-of-cost 정직성 — verdict/원장이 실제로 쓰는 단일 요율을 그대로 노출)
# --------------------------------------------------------------------------- #
def cost_model_block() -> dict[str, Any]:
    """**forward verdict**(과필터·tag lift)가 net-of-cost를 계산할 때 쓰는 요율(DEFAULT_KR_COST).

    verdict_runner·tag_verdict·multi_horizon이 ``DEFAULT_KR_COST``/``DEFAULT_ROUND_TRIP_PCT``를 단일
    소스로 쓴다. 페이퍼 원장 P&L을 기록하는 ``PaperBroker``의 ``PaperBrokerParams``도 이제 이 인스턴스에서
    기본 요율을 *파생*한다(import로 묶임, Codex 검수 2026-06-08 통합) — 두 경로의 기본 비용 가정이 조용히
    어긋날 수 없다. 그래서 화면이 보여주는 이 요율 = 페이퍼 체결의 기본 비용. (잔여: PaperBroker에 튜닝된
    PaperBrokerParams를 *주입*하면 분기 가능하나 현재 주입 배선 없음 — 켜질 때 이 패널이 주입값을 반영해야.)

    요율 성격이 서로 다르므로 화면도 구분해 노출한다(비용모델 노후화 은폐 금지):
    ``tax_rate_pct`` = **법정 확정치**(2026-01-01 시행 증권거래세 환원) · ``commission_rate_pct``·
    ``slippage_bps`` = **미튜닝 prior**(브로커 실요율·실측 슬리피지로 교정 대상). 수치는 전부
    ``DEFAULT_KR_COST``에서 읽어 렌더한다 — 화면 문구에 요율을 재기입하면 SSOT 와 어긋난다
    (2026-07-20 실사고: 힌트가 0.18% placeholder 라 단언하는데 바로 위 KPI 는 SSOT 0.20% 를
    렌더해 한 화면이 자기를 부정했다)."""
    cm = DEFAULT_KR_COST
    return {
        "commission_rate_pct": cm.commission_rate_pct,  # 양방향(매수+매도) 각 부과, % of notional
        "tax_rate_pct": cm.tax_rate_pct,                # 증권거래세, 매도만, % of notional (법정 확정치)
        "slippage_bps": cm.slippage_bps,               # MARKET 체결 1면당, bps of price
        "round_trip_market_pct": round(cm.round_trip_pct(market_entry=True, market_exit=True), 4),
        "round_trip_limit_pct": round(cm.round_trip_pct(market_entry=False, market_exit=False), 4),
    }


# --------------------------------------------------------------------------- #
# verdict 리포트 로딩 (read-only passthrough — 재계산 금지)
# --------------------------------------------------------------------------- #
def _latest_report(
    verdict_dir: Path, needle: str,
) -> tuple[dict[str, Any] | None, str | None, str]:
    """verdict_dir에서 파일명에 `needle`을 포함하는 *.json 중 최신(mtime) 1개를 parse.

    파일명 날짜 포맷이 이질적(KR_eod_2026-06-05.json vs KR_eod_<sha>_20260605.json)이라
    이름 정렬 대신 mtime으로 최신 선택. 리포트의 자체 label을 함께 노출해 cohort 모호성 제거.

    반환 3번째 = status: ``live``(파싱 OK) · ``offline``(파일 자체가 없음 — 배치 미실행) ·
    ``unreadable``(최신 파일이 있는데 손상/비객체 — 점검 필요). SB-4 티켓: 부재와 손상을 둘 다
    None 으로 축약하면 "리포트가 깨졌다"가 "아직 안 돌았다"로 위장된다(거짓 정상 금지 §3-O②).
    """
    try:
        files = [p for p in verdict_dir.glob("*.json") if needle in p.name and p.is_file()]
        # stat()을 try 안에 둠 — glob 직후 파일 삭제 race(FileNotFoundError=OSError) 방어.
        files.sort(key=lambda p: (p.stat().st_mtime, p.name), reverse=True)
    except OSError:
        return None, None, "offline"
    if not files:
        return None, None, "offline"
    chosen = files[0]
    try:
        with chosen.open(encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError):  # ValueError = JSONDecodeError + UnicodeDecodeError(깨진 UTF-8)
        return None, chosen.name, "unreadable"
    if not isinstance(data, dict):
        return None, chosen.name, "unreadable"
    return data, chosen.name, "live"


_EOD_DATE_RE = re.compile(r"(\d{4})-?(\d{2})-?(\d{2})")


def _eod_date_from_name(name: str) -> str | None:
    """eod 리포트 파일명에서 거래일(YYYY-MM-DD) 추출. eod 리포트엔 날짜 필드가 없어 파일명에서 도출.

    KR_eod_2026-06-05.json / KR_eod_<sha>_20260604.json 둘 다 매칭.
    """
    m = _EOD_DATE_RE.search(name or "")
    return f"{m.group(1)}-{m.group(2)}-{m.group(3)}" if m else None


def eod_series(verdict_dir: Path) -> list[dict[str, Any]]:
    """모든 eod 리포트를 거래일별로 묶어(같은 날 중복은 최신 mtime) 적중률 시계열 산출.

    스캐너의 실측 성과 추이 = 채택 후보 적중률 vs universe 기회율(베이스라인 초과 여부)을
    날짜순으로. 페이퍼 매매 P&L 곡선이 셰이크아웃 전 비어 있는 동안 이게 '성과 그래프'.
    read-only passthrough(재계산 금지).
    """
    try:
        files = [p for p in verdict_dir.glob("*.json") if "eod" in p.name and p.is_file()]
    except OSError:
        return []
    by_date: dict[str, tuple[float, Path]] = {}
    for p in files:
        date = _eod_date_from_name(p.name)
        if date is None:
            continue
        try:
            mt = p.stat().st_mtime
        except OSError:
            continue
        prev = by_date.get(date)
        if prev is None or mt > prev[0]:
            by_date[date] = (mt, p)
    series: list[dict[str, Any]] = []
    for date in sorted(by_date):
        _, p = by_date[date]
        try:
            with p.open(encoding="utf-8") as fh:
                d = json.load(fh)
        except (OSError, ValueError):
            continue
        if not isinstance(d, dict):
            continue
        series.append({
            "date": date,
            "accepted_hit_rate": _float_or_none(d.get("accepted_hit_rate")),
            "universe_opportunity_rate": _float_or_none(d.get("universe_opportunity_rate")),
            "rejected_missed_rate": _float_or_none(d.get("rejected_missed_rate")),
            "total_rejects": _int_or_none(d.get("total_rejects")),
            "missed_rejects": _int_or_none(d.get("missed_rejects")),
        })
    return series


def shape_over_filter(report: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """eod verdict 리포트 → over-filter 요약(필드 선별 passthrough)."""
    per_gate = report.get("per_gate")
    gates = []
    if isinstance(per_gate, list):
        for g in per_gate:
            if not isinstance(g, dict):
                continue
            gates.append({
                "gate": g.get("gate"),
                "is_hard": bool(g.get("is_hard", False)),
                "blocked_count": _int_or_none(g.get("blocked_count")),
                "missed_count": _int_or_none(g.get("missed_count")),
                "good_count": _int_or_none(g.get("good_count")),
                "recoverable_missed_per_100_admitted": _float_or_none(
                    g.get("recoverable_missed_per_100_admitted")
                ),
            })
    baseline_raw = report.get("baseline")
    baseline = None
    if isinstance(baseline_raw, dict):
        baseline = {
            "universe_size": _int_or_none(baseline_raw.get("universe_size")),
            "accepted_count": _int_or_none(baseline_raw.get("accepted_count")),
            "rejected_count": _int_or_none(baseline_raw.get("rejected_count")),
        }
    return {
        "label": report.get("label"),
        "source_file": source_file,
        "report_date": _eod_date_from_name(source_file or ""),
        "total_rejects": _int_or_none(report.get("total_rejects")),
        "missed_rejects": _int_or_none(report.get("missed_rejects")),
        "good_rejects": _int_or_none(report.get("good_rejects")),
        "neutral_rejects": _int_or_none(report.get("neutral_rejects")),
        "unknown_rejects": _int_or_none(report.get("unknown_rejects")),
        "rejected_missed_rate": _float_or_none(report.get("rejected_missed_rate")),
        "universe_opportunity_rate": _float_or_none(report.get("universe_opportunity_rate")),
        "accepted_hit_rate": _float_or_none(report.get("accepted_hit_rate")),
        "per_gate": gates,
        "baseline": baseline,
    }


def shape_tag_verdict(report: dict[str, Any], source_file: str | None) -> dict[str, Any]:
    """tag_verdict 리포트 → tag lift 요약(lift 내림차순)."""
    per_tag = report.get("per_tag")
    tags = []
    if isinstance(per_tag, list):
        for t in per_tag:
            if not isinstance(t, dict):
                continue
            tags.append({
                "tag": t.get("tag"),
                "n": _int_or_none(t.get("n")),
                "hits": _int_or_none(t.get("hits")),
                "hit_rate": _float_or_none(t.get("hit_rate")),
                "lift": _float_or_none(t.get("lift")),
            })
    tags.sort(key=lambda r: (r["lift"] if r["lift"] is not None else -1.0), reverse=True)
    return {
        "label": report.get("label"),
        "source_file": source_file,
        "total_candidates": _int_or_none(report.get("total_candidates")),
        "known": _int_or_none(report.get("known")),
        "overall_hit_rate": _float_or_none(report.get("overall_hit_rate")),
        "candidate_dates": _int_or_zero(report.get("candidate_dates")),
        "git_shas": report.get("git_shas") if isinstance(report.get("git_shas"), list) else [],
        "per_tag": tags[:_MAX_TAG_ROWS],
    }


# --------------------------------------------------------------------------- #
# Reader
# --------------------------------------------------------------------------- #
class ShadowReader:
    """reject_tracker forward 측정(verdict 리포트)을 read-only 로 집계.

    log_dir = 구 Gen1 원장 호환 파라미터(O-4 절제 후 미사용 — app 배선 호환으로 유지).
    verdict_dir = verdict runner 의 리포트 디렉토리(gitignored).
    """

    def __init__(self, log_dir: str | Path, verdict_dir: str | Path) -> None:
        self._log_dir = Path(log_dir)
        self._verdict_dir = Path(verdict_dir)

    def over_filter(self) -> dict[str, Any] | None:
        report, name, _status = _latest_report(self._verdict_dir, "eod")
        return shape_over_filter(report, name) if report is not None else None

    def tag_verdict(self) -> dict[str, Any] | None:
        report, name, _status = _latest_report(self._verdict_dir, "tag_verdict")
        return shape_tag_verdict(report, name) if report is not None else None

    def performance_series(self) -> list[dict[str, Any]]:
        """일별 스캐너 성과 시계열(채택 적중률 vs universe 기회율) — 성과 그래프 소스."""
        return eod_series(self._verdict_dir)

    def state(self) -> dict[str, Any]:
        """대시보드 `/api/shadow` 엔벨로프 — 항상 정직(offline 섹션은 None/빈 표시). v2 = ledger 無.

        data_status: ``live`` / ``offline``(파일 부재 — 배치 미실행) / ``unreadable``(최신 리포트
        손상 — 점검 필요). 부재↔손상 축약 금지(SB-4 티켓). performance_series 는 다파일 집계라
        부분 손상은 행 감소로만 나타난다 — 빈 것은 offline 로 낸다.
        """
        over_report, over_name, over_status = _latest_report(self._verdict_dir, "eod")
        tag_report, tag_name, tag_status = _latest_report(self._verdict_dir, "tag_verdict")
        over = shape_over_filter(over_report, over_name) if over_report is not None else None
        tags = shape_tag_verdict(tag_report, tag_name) if tag_report is not None else None
        series = self.performance_series()
        return {
            "schema_version": SHADOW_DASHBOARD_SCHEMA,
            "over_filter": over,
            "tag_verdict": tags,
            "performance_series": series,
            "cost_model": cost_model_block(),
            "data_status": {
                "over_filter": over_status,
                "tag_verdict": tag_status,
                "performance_series": "live" if series else "offline",
            },
            # unreadable 일 때 어떤 파일이 깨졌는지(부재면 None) — 화면·운영자가 바로 짚게.
            "unreadable_files": {
                "over_filter": over_name if over_status == "unreadable" else None,
                "tag_verdict": tag_name if tag_status == "unreadable" else None,
            },
        }
