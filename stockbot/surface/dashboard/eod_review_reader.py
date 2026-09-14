"""장마감 회고 브리핑 리더 — ``eod_review`` 산출 read-only 투영 (S12-a2·offline-honest).

소스 = ``data/learning/eod_review/KR_eod_review_<date>.json`` — 워커의 EOD 배치 슬롯
(``scripts/ops/stock_analysis_worker.py`` ``_EOD_REVIEW_BATCH`` → ``scripts/run_eod_review.py`` →
``stockbot.learning.measurement.eod_review_brief.refresh_eod_review_brief``)이 장마감 후 하루 1회 쓰는
로컬 LLM 회고다. 이 리더는 그중 **최신 1개**(파일명 날짜 내림차순)를 직독해 그대로 투영한다
(재계산 0·passthrough — ``CohortReader``·``ImprovementReader`` 와 동형 직독 리더).

이 산출물은 owner 요구(2026-07-22)의 "내가 일일이 확인 못 하는 부분을 14b 가 브리핑" 이었지만,
생산자만 있고 읽는 표면이 없어(launchd plist 조차 없었다) 화면에 한 번도 나온 적이 없다.

정직(날조 금지):
  - **offline**: 브리핑 파일 부재(배치 미실행·러너 미가동) → ``available=False`` + 빈 본문.
  - **broken**: 손상(JSON/IO)·JSON 객체 아님 → ``error`` 로 표기하고 빈 본문(라이브 위장 금지).
  - **표본 부족**: 그날 청산 0건이면 생산자가 본문 없이 ``caveats`` 만 남긴 blank 를 쓴다 —
    그 상태는 broken 이 아니라 ``trade_count=0`` 인 live 이며 ``blank_reason`` 으로 설명한다.
  - 서술은 LLM 산출이므로 ``model``·``generated_at_utc``·``kst_date`` 를 항상 함께 낸다
    (권한 없음 — 표시·보고 전용이고 어떤 판정 축도 이 값을 읽지 않는다).
"""
from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

# 생산자 파일명 계약(eod_review_brief.refresh_eod_review_brief) — 시장 접두 + 거래일.
_FILENAME_RE = re.compile(r"^KR_eod_review_(\d{4}-\d{2}-\d{2})\.json$")
_MAX_ASKS = 6      # 생산자 스키마 상한(_MAX_ASKS)과 같은 값 — 표시도 그 이상 만들지 않는다
_MAX_FIELD = 2000  # 서술 필드 표시 상한(생산자 700자 계약보다 넉넉 — 자르되 잘렸음을 숨기지 않는다)


def _text(raw: Any) -> str:
    return str(raw)[:_MAX_FIELD] if isinstance(raw, str) else ""


def _asks(raw: Any) -> list[dict[str, Any]]:
    """owner 보완 요청 행 passthrough(area/what/evidence/severity). 비-dict 는 버린다."""
    if not isinstance(raw, list):
        return []
    rows: list[dict[str, Any]] = []
    for item in raw[:_MAX_ASKS]:
        if not isinstance(item, dict):
            continue
        severity = item.get("severity")
        rows.append({
            "area": _text(item.get("area")),
            "what": _text(item.get("what")),
            "evidence": _text(item.get("evidence")),
            "severity": float(severity) if isinstance(severity, (int, float)) else None,
        })
    return rows


class EodReviewReader:
    """EOD 회고 브리핑 직독 리더(최신 1건). 부재/손상은 정직 표기하고 절대 raise 하지 않는다."""

    def __init__(self, eod_review_dir: str | Path) -> None:
        self._dir = Path(eod_review_dir)

    def _latest(self) -> Path | None:
        """``KR_eod_review_<date>.json`` 중 거래일 내림차순 1개.

        mtime 이 아니라 **파일명의 거래일**로 고른다 — 과거 날짜 재실행(수동 ``--date``)이 최신
        브리핑을 밀어내면 화면이 하루 뒤로 되감긴다.
        """
        try:
            dated = [
                (match.group(1), path)
                for path in self._dir.glob("KR_eod_review_*.json")
                if path.is_file() and (match := _FILENAME_RE.match(path.name)) is not None
            ]
        except OSError:
            return None
        if not dated:
            return None
        dated.sort(key=lambda row: row[0], reverse=True)
        return dated[0][1]

    def _blank(
        self, *, data_status: str, blank_reason: str | None, error: str | None,
        source_file: str | None,
    ) -> dict[str, Any]:
        return {
            "available": False,
            "data_status": data_status,
            "source_file": source_file,
            "kst_date": None,
            "generated_at_utc": None,
            "model": None,
            "trade_count": None,
            "today_review": "",
            "self_critique": "",
            "owner_asks": [],
            "caveats": "",
            "blank_reason": blank_reason,
            "error": error,
        }

    def state(self) -> dict[str, Any]:
        path = self._latest()
        if path is None:
            return self._blank(
                data_status="offline",
                blank_reason="장마감 회고 없음(정상 — EOD 배치 미실행·러너 미가동).",
                error=None, source_file=None,
            )
        try:
            doc = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            return self._blank(
                data_status="broken", blank_reason=None,
                error=f"회고 브리핑 손상: {exc}"[:300], source_file=path.name,
            )
        if not isinstance(doc, dict):
            return self._blank(
                data_status="broken", blank_reason=None,
                error="회고 브리핑이 JSON 객체가 아님.", source_file=path.name,
            )
        trade_count = doc.get("trade_count")
        trade_count = (
            trade_count if isinstance(trade_count, int) and not isinstance(trade_count, bool)
            else None
        )
        review = _text(doc.get("today_review"))
        return {
            "available": True,
            "data_status": "live",
            "source_file": path.name,
            "kst_date": doc.get("kst_date") if isinstance(doc.get("kst_date"), str) else None,
            "generated_at_utc": (
                doc.get("generated_at_utc")
                if isinstance(doc.get("generated_at_utc"), str) else None
            ),
            "model": doc.get("model") if isinstance(doc.get("model"), str) else None,
            "trade_count": trade_count,
            "today_review": review,
            "self_critique": _text(doc.get("self_critique")),
            "owner_asks": _asks(doc.get("owner_asks")),
            "caveats": _text(doc.get("caveats")),
            # 본문이 빈 것은 손상이 아니라 표본 부족(생산자 계약) — 사유를 그대로 옮긴다.
            "blank_reason": None if review else "청산 표본 부족으로 회고 생략(생산자 honest blank).",
            "error": None,
        }
