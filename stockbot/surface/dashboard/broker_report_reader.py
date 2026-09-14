"""증권사 리포트 판독기(read-only) — 워커가 영속한 ``broker_report.v1`` 기록을 화면에 투영.

producer = :mod:`trade.application.broker_report_intake`(분석 워커가 인박스를 드레인).  이 판독기는
디스크만 읽는다(네트워크 0 · KIS 무관 · 원문 PDF 를 서빙하지 않는다 — 원문은 owner 로컬 자산이라
경로만 알려준다).

정직 규약(§3-O⑤): "리포트 0건"과 "기록이 깨졌다"와 "업로드했지만 아직 처리 전"은 서로 다른 상태다.
셋을 하나의 빈 화면으로 뭉개면 사용자는 업로드가 먹혔는지 알 수 없다 — ``status`` 와
``inbox_pending`` 으로 구분해 내려보낸다.
"""
from __future__ import annotations

from pathlib import Path
from typing import Any

from stockbot.shared.contracts.broker_report import (
    UNMATCHED_DIRNAME,
    BrokerReportContractError,
    parse_broker_report,
)
from stockbot.shared.paths import (
    broker_report_symbol_dir,
    broker_reports_dir,
    inbox_reports_dir,
)
from stockbot.shared.utils.atomic_json import JSON_STATE_READ_ERRORS, read_json_or_none


def project_research_item(source: dict[str, Any]) -> dict[str, Any]:
    """Project a document into the license-safe ``research_lounge.v1`` row contract."""
    license_name = str(source.get("license") or "LOCAL_ONLY").upper()
    summary = source.get("summary") if isinstance(source.get("summary"), dict) else None
    row = {
        "title": source.get("title") or source.get("source_file"),
        "source_type": source.get("source_type") or "LOCAL_BROKER_REPORT",
        "publisher": source.get("publisher") or source.get("broker"),
        "published_at": source.get("published_at") or source.get("published_date"),
        "symbols": source.get("symbols") or ([source["symbol"]] if source.get("symbol") else []),
        "themes": source.get("themes") or [],
        "source_url": source.get("source_url"),
        "local_document_id": source.get("local_document_id") or source.get("file_sha256"),
        "excerpt": None if license_name == "LOCAL_ONLY" else source.get("excerpt"),
        "summary": summary.get("thesis") if summary else source.get("summary_text"),
        "key_points": summary.get("key_points") if summary else [],
        "keywords": summary.get("keywords") if summary else [],
        "key_metrics": summary.get("key_metrics") if summary else [],
        "risks": summary.get("risks") if summary else [],
        "target_basis": summary.get("target_basis") if summary else None,
        "summary_model": summary.get("model") if summary else source.get("summary_model"),
        "summary_created_at": (
            summary.get("generated_at") if summary else source.get("summary_created_at")
        ),
        "license": license_name,
    }
    return row


class BrokerReportReader:
    def __init__(self, observe_dir: str | Path, inbox_dir: str | Path) -> None:
        self._observe_dir = Path(observe_dir)
        self._inbox_dir = Path(inbox_dir)

    # ── 내부 ──
    def _load_dir(self, directory: Path) -> tuple[list[dict[str, Any]], list[str]]:
        """디렉토리의 기록 전부 → (행, 손상 사유들). 손상 1건이 나머지를 가리지 않는다."""
        rows: list[dict[str, Any]] = []
        broken: list[str] = []
        if not directory.is_dir():
            return rows, broken
        for path in sorted(directory.glob("*.json")):
            try:
                raw = read_json_or_none(path)
            except JSON_STATE_READ_ERRORS as exc:  # 손상·권한·비UTF8 — 그 1건만 사유로 남긴다
                broken.append(f"{path.name}: 판독 불가({type(exc).__name__})")
                continue
            if raw is None:
                broken.append(f"{path.name}: 파일이 사라졌습니다(드레인 중 이동?)")
                continue
            try:
                report = parse_broker_report(raw)
            except BrokerReportContractError as exc:
                broken.append(f"{path.name}: {exc}"[:200])
                continue
            rows.append(report.to_dict())
        # 최신 리포트가 위로 — 발행일 미상은 등록 시각으로 정렬(값을 지어내지 않는다).
        rows.sort(
            key=lambda row: (
                str(row.get("published_date") or ""),
                str(row.get("registered_at") or ""),
            ),
            reverse=True,
        )
        return rows, broken

    def inbox_pending(self) -> int:
        """인박스에 남아 아직 처리되지 않은 파일 수(워커 미가동/처리 지연이 화면에 보이도록)."""
        reports_dir = inbox_reports_dir(self._inbox_dir)
        if not reports_dir.is_dir():
            return 0
        try:
            return sum(
                1 for item in reports_dir.iterdir()
                if item.is_file() and not item.name.startswith(".")
            )
        except OSError:
            return 0

    # ── 조회 ──
    def for_symbol(self, symbol: str) -> dict[str, Any]:
        """한 종목의 리포트 목록. 종목코드 문법 위반은 사유와 함께 빈 목록(예외 없음)."""
        code = str(symbol or "").strip()
        try:
            directory = broker_report_symbol_dir(self._observe_dir, code)
        except ValueError:
            return {
                "symbol": code, "status": "INVALID", "count": 0, "items": [],
                "blank_reason": "국내 6자리 종목코드가 아닙니다(증권사 리포트는 국장 전용).",
                "broken": [],
            }
        rows, broken = self._load_dir(directory)
        if rows:
            status, reason = "OK", None
        elif broken:
            status, reason = "BROKEN", "리포트 기록을 읽지 못했습니다 — 아래 사유 참조."
        else:
            status, reason = (
                "EMPTY",
                "등록된 리포트 없음 — data/inbox/reports/ 에 PDF 를 넣거나 이 카드에서 업로드하세요.",
            )
        return {
            "symbol": code, "status": status, "count": len(rows), "items": rows,
            "blank_reason": reason, "broken": broken,
        }

    def unmatched(self) -> dict[str, Any]:
        """종목을 특정하지 못한 리포트 목록(사람이 확인할 자리 — 값을 추측해 붙이지 않는다)."""
        rows, broken = self._load_dir(
            broker_reports_dir(self._observe_dir) / UNMATCHED_DIRNAME
        )
        return {
            "status": "OK" if rows else ("BROKEN" if broken else "EMPTY"),
            "count": len(rows), "items": rows, "broken": broken,
        }

    def library(self, limit: int = 30) -> dict[str, Any]:
        """자료실 — **전 종목·전 종류** 문서를 최근 처리순으로(KN-3 묶음 3).

        종목 화면은 "이 종목의 리포트"를 묻지만 자료실은 "내가 넣은 자료 전부"를 묻는다. 그래서
        같은 기록을 종목별 디렉토리 경계 없이 한 줄로 편다(문서 성격 = ``doc_kind`` 로 분류).
        """
        root = broker_reports_dir(self._observe_dir)
        rows: list[dict[str, Any]] = []
        broken: list[str] = []
        if root.is_dir():
            for directory in sorted(root.iterdir()):
                if not directory.is_dir():
                    continue
                found, damaged = self._load_dir(directory)
                rows.extend(found)
                broken.extend(damaged)
        rows.sort(key=lambda row: str(row.get("registered_at") or ""), reverse=True)
        counts = {"COMPANY_REPORT": 0, "STRATEGY_MATERIAL": 0, "UNKNOWN": 0}
        for row in rows:
            kind = str(row.get("doc_kind") or "UNKNOWN")
            counts[kind] = counts.get(kind, 0) + 1
        # ``for_symbol`` 과 같은 3분기(OK/BROKEN/EMPTY + 사유).  파손을 "자료 없음"으로 강등하면
        # owner 는 업로드가 먹혔는지 알 수 없다 — 라운지 투영도 같은 판정을 그대로 받는다.
        if rows:
            status, reason = "OK", None
        elif broken:
            status, reason = (
                "BROKEN",
                "자료 기록을 읽지 못했습니다 — 업로드는 남아 있을 수 있습니다(아래 사유 참조).",
            )
        else:
            status, reason = (
                "EMPTY",
                "등록된 자료가 없습니다 — 아래 업로드 또는 data/inbox/reports/ 에 PDF 를 넣으면 "
                "워커가 읽고 종류(종목 리포트·전략 자료)를 분류합니다.",
            )
        return {
            "status": status,
            "count": len(rows),
            "counts": counts,
            "items": rows[:max(1, limit)],
            "research_lounge": {
                "schema": "research_lounge.v1",
                "status": "OBSERVED" if rows else status,
                "rows": [project_research_item(row) for row in rows[:max(1, limit)]],
                "blank_reason": reason,
            },
            "broken": broken,
            "inbox_pending": self.inbox_pending(),
            "inbox_dir": str(inbox_reports_dir(self._inbox_dir)),
            "blank_reason": reason,
        }

    def snapshot(self, symbol: str | None = None) -> dict[str, Any]:
        """화면 1회 렌더에 필요한 전부 — 종목 목록 + 미매칭 + 처리 대기(요청 1회)."""
        out: dict[str, Any] = {
            "ok": True,
            "inbox_pending": self.inbox_pending(),
            "inbox_dir": str(inbox_reports_dir(self._inbox_dir)),
            "unmatched": self.unmatched(),
        }
        out["symbol_reports"] = self.for_symbol(symbol) if symbol else None
        return out


__all__ = ["BrokerReportReader", "project_research_item"]
