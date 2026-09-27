"""편입 계획 프리필(QP) — 목표가 후보 칩 조립(read-only · 계산 최소 · 네트워크 0).

owner 2026-08-05: *"포폴 편입도 사람이 목표익절가 정해야 하는거고 흠…"* — 작성 부담을 클릭으로
줄이되 **확정은 사람이 한다**. 그래서 이 모듈이 만드는 것은 값이 아니라 **후보**다: 각 칩은 자기
출처와 as-of 를 달고 오고, 화면은 그것을 입력란에 넣어줄 뿐 제출하지 않는다.

칩 4종(있는 것만 — 없는 소스는 **칩 자체가 없다**. 가짜 후보를 만들지 않는다):
  1. ``CONSENSUS``  분석 정본의 목표주가 컨센서스 평균(증권사 N개사·최신성 창 통과분)
  2. ``BROKER_REPORT`` owner 가 등록한 증권사 리포트의 목표주가(KN-0 — 증권사명·발행일 병기)
  3. ``TECHNICAL``  분석 정본의 기술적 저항(52주 고가·볼린저 상단) — **현재가 위쪽만**
  4. ``REFERENCE``  현재가 기준 단순 배수(+15%/+30%) — "참조" 라벨(근거가 아니라 눈금)

현재가는 QL 폴 값을 우선하고(러너 없이도 최신), 없으면 분석 정본의 가격을 as-of 와 함께 쓴다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.analysis.quote_poll import quotes_snapshot
from stockbot.shared.analysis_lake import stored_analysis_document
from stockbot.shared.contracts.broker_report import parse_broker_report
from stockbot.shared.paths import broker_report_symbol_dir
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none

# 참조 칩 배수 — "근거"가 아니라 눈금이라 라벨로 그렇게 말한다.
_REFERENCE_MULTIPLES = (0.15, 0.30)
_MAX_BROKER_CHIPS = 3


def load_analysis_view(observe_dir: str | Path, symbol: str) -> dict[str, Any] | None:
    """저장된 CompanyAnalysis 의 표시 뷰(full 우선). 부재·손상 = None(사유는 호출자 몫)."""
    try:
        raw = stored_analysis_document(observe_dir, "KR", symbol)
    except (JSON_STATE_READ_ERRORS, ValueError):
        return None
    if not isinstance(raw, dict):
        return None
    view = raw.get("full") or raw.get("quick") or raw
    return view if isinstance(view, dict) else None


def _number(raw: Any) -> float | None:
    if isinstance(raw, bool) or not isinstance(raw, (int, float)):
        return None
    value = float(raw)
    return value if value > 0 else None


def _chip(
    value: float, *, source: str, label: str, asof: str | None = None, note: str | None = None,
) -> dict[str, Any]:
    return {
        "value": round(value), "source": source, "label": label, "asof": asof, "note": note,
    }


def _current_price(
    state_dir: str | Path, analysis: dict[str, Any] | None, symbol: str,
) -> tuple[float | None, str | None, str | None]:
    """(현재가, as-of, 출처). QL 폴 우선 — 러너가 꺼져 있어도 최신 값이 나온다."""
    quotes = quotes_snapshot(state_dir).get("quotes") or {}
    row = quotes.get(f"KR_{symbol.upper()}")
    # 이상치(대역 밖) 시세는 기준으로 쓰지 않는다 — 그 값으로 만든 +15% 후보는 틀린 눈금이다.
    if isinstance(row, dict) and row.get("valid") is False:
        row = None
    if isinstance(row, dict) and _number(row.get("price")) is not None:
        stale = " (지연)" if row.get("stale") else ""
        return float(row["price"]), str(row.get("asof_utc") or ""), f"시세 폴{stale}"
    snapshot = (analysis or {}).get("market_snapshot") or {}
    price = _number(snapshot.get("price"))
    if price is None:
        return None, None, None
    return price, str(snapshot.get("price_as_of") or ""), "분석 정본"


def _consensus_chip(analysis: dict[str, Any] | None) -> dict[str, Any] | None:
    consensus = (analysis or {}).get("consensus") or {}
    average = _number(consensus.get("target_price_avg"))
    if average is None or consensus.get("targets_stale") is True:
        return None   # 낡은 목표가 평균을 "지금의 컨센서스"인 척 내지 않는다(계약 규약 승계)
    firms = consensus.get("target_firm_count") or consensus.get("firm_count")
    return _chip(
        average, source="CONSENSUS",
        label=f"컨센서스 평균({firms}개사)" if firms else "컨센서스 평균",
        asof=str(consensus.get("latest_date") or consensus.get("as_of") or "") or None,
    )


def _broker_chips(observe_dir: str | Path, symbol: str) -> list[dict[str, Any]]:
    """KN-0 리포트의 목표주가 — 리포트가 그렇게 적었다는 **사실**이지 우리 목표가 아니다."""
    try:
        directory = broker_report_symbol_dir(observe_dir, symbol)
    except ValueError:
        return []
    if not directory.is_dir():
        return []
    rows: list[tuple[str, dict[str, Any]]] = []
    for path in sorted(directory.glob("*.json")):
        try:
            raw = read_json_or_none(path)
        except JSON_STATE_READ_ERRORS:
            continue
        if raw is None:
            continue
        try:
            report = parse_broker_report(raw)
        except ValueError:
            continue
        if report.target_price_krw is None:
            continue
        rows.append((report.published_date or report.registered_at[:10], {
            "value": float(report.target_price_krw),
            "broker": report.broker or "증권사 미상",
            "date": report.published_date,
            "file": report.source_file,
        }))
    rows.sort(key=lambda item: item[0], reverse=True)
    return [
        _chip(
            item["value"], source="BROKER_REPORT",
            label=f"{item['broker']} 리포트", asof=item["date"],
            note=f"원문 {item['file']}",
        )
        for _date, item in rows[:_MAX_BROKER_CHIPS]
    ]


def _technical_chips(
    analysis: dict[str, Any] | None, price: float | None,
) -> list[dict[str, Any]]:
    """현재가 **위쪽** 저항만 후보로 낸다 — 아래쪽 레벨은 익절 목표가 될 수 없다."""
    technicals = (analysis or {}).get("technicals") or {}
    asof = str(technicals.get("as_of") or "") or None
    chips: list[dict[str, Any]] = []
    for key, label in (("high_252", "52주 고가"), ("bb_upper", "볼린저 상단")):
        value = _number(technicals.get(key))
        if value is None or (price is not None and value <= price):
            continue
        chips.append(_chip(value, source="TECHNICAL", label=label, asof=asof))
    return chips


def _reference_chips(price: float | None, asof: str | None) -> list[dict[str, Any]]:
    if price is None:
        return []
    return [
        _chip(price * (1 + rate), source="REFERENCE",
              label=f"현재가 +{int(rate * 100)}%", asof=asof, note="참조 눈금(근거 아님)")
        for rate in _REFERENCE_MULTIPLES
    ]


def thesis_prefill(
    symbol: str, *, observe_dir: str | Path, state_dir: str | Path,
) -> dict[str, Any]:
    """편입/재목표 폼용 목표가 후보 묶음. 후보가 0건이어도 **왜 없는지** 말한다."""
    code = str(symbol or "").strip().upper()
    if not code:
        return {"symbol": code, "chips": [], "blank_reason": "symbol required"}
    analysis = load_analysis_view(observe_dir, code)
    price, price_asof, price_source = _current_price(state_dir, analysis, code)
    chips: list[dict[str, Any]] = []
    consensus = _consensus_chip(analysis)
    if consensus is not None:
        chips.append(consensus)
    chips.extend(_broker_chips(observe_dir, code))
    chips.extend(_technical_chips(analysis, price))
    chips.extend(_reference_chips(price, price_asof))
    for chip in chips:
        chip["upside_pct"] = (
            round((chip["value"] / price - 1) * 100, 1) if price else None
        )
    reasons: list[str] = []
    if analysis is None:
        reasons.append("저장된 분석 정본이 없어 컨센서스·기술적 저항 후보를 만들지 못했습니다.")
    elif consensus is None:
        reasons.append("컨센서스 목표가가 없거나 최신성 창 밖입니다(낡은 평균을 내지 않습니다).")
    if price is None:
        reasons.append("현재가를 찾지 못해 참조 배수 후보를 만들지 못했습니다.")
    return {
        "symbol": code,
        "price": price,
        "price_asof": price_asof,
        "price_source": price_source,
        "chips": chips,
        "notes": reasons,
        "blank_reason": (
            None if chips else
            "목표가 후보를 만들 소스가 없습니다 — 분석을 실행하거나 증권사 리포트를 등록하세요."
        ),
    }


__all__ = ["load_analysis_view", "thesis_prefill"]
