"""미장(US) 후보 read-only 리더 — U3 스캐너가 쓴 최신 ``US_*.json``(candidate.v1) 직독.

국장과 달리 미장은 아직 별도 표면 export가 없다. 앱 워커가 PRE/AFTER 슬롯에 자동 생성하는 U3 산출물
(``data/us/observe/candidates/US_<mode>_<date>.json``)이 유일한 durable 소스라 이 리더가 그 파일을
직접 읽는다. US 표면 export 가 생기면(us_flow/plan.md §5 열린 결정) 이 리더는 국장 SurfaceReader
동형으로 스냅샷 직독으로 갈아탄다(라우트 계약은 유지).

원칙: read-only·재계산 0(화이트리스트 투영만)·부재=offline·손상=broken(무raise·무날조).

``engine_votes`` 혼합 축(S11-g): 미장 후보의 vote 원장에는 provenance **dict** 와 태그 **문자열**이
같이 실린다. 이 리더는 둘을 각각 ``votes``(engine/pctile)와 ``tags``(문자열)로 투영한다 — 한쪽을
조용히 버리면 화면이 "태그 없음"으로 보이지만 실제로는 파일에 있는 사실을 못 읽은 것이다.
"""
from __future__ import annotations

from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.contracts.candidate_schema import CandidateSchemaError, parse_candidate_file
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.time_utils import is_expired

# U3 산출 루트(stockbot/shared/us_paths.py US_DATA_OBSERVE_DIR 와 동일 리터럴 — 대시보드는 us_trade 를 import
# 하지 않는다: 표면 소비 허용 범위는 stockbot.shared 뿐이라 값만 미러·env US_DASHBOARD_CANDIDATES_DIR 오버라이드).
DEFAULT_US_CANDIDATES_DIR = "data/us/observe/candidates"

_ITEM_FIELDS_NUMERIC = ("context_score", "intraday_potential_score", "swing_context_score")


def _offline(reason: str | None, error: str | None) -> dict[str, Any]:
    return {
        "available": False,
        "latest_file": None,
        "trading_date": None,
        "observed_trading_date": None,
        "scan_mode": None,
        "created_at_utc": None,
        "age_minutes": None,
        "count": 0,
        "items": [],
        "data_quality": {"status": None, "provider": None, "stale_symbol_count": 0},
        "provenance": {"run_id": None, "generator": None},
        # 깔때기 근거는 파일이 읽히지 않으면 관측 자체가 없다 — 0 이 아니라 미지원으로 남긴다
        # (국장 surface_export 의 doc-None 분기와 동형).
        "scan_run_evidence": None,
        "scan_evidence_status": "UNSUPPORTED",
        "scan_evidence_error": None,
        # W4-P0c 시장 내부지표(파일 레벨 ``provenance.market_context``). 파일을 못 읽으면 관측
        # 자체가 없다 — 0 이 아니라 None 으로 남기고 사유는 위 blank_reason/error 가 말한다.
        "market_context": None,
        # W11-A 8-K 사건유형 축(파일 레벨 ``provenance.sec_8k_event``). 같은 규약 — 부재는 None.
        "sec_8k_event": None,
        "blank_reason": reason,
        "error": error,
        "expired": False,
        "expires_at": None,
    }


class UsObserveReader:
    """최신 US candidate 파일 1개를 whitelist 투영으로 서빙(파일명 정렬 = 최신)."""

    def __init__(self, candidates_dir: str | Path = DEFAULT_US_CANDIDATES_DIR) -> None:
        self._dir = Path(candidates_dir)

    def state(self, *, now: datetime | None = None) -> dict[str, Any]:
        moment = now or datetime.now(tz=UTC)
        try:
            files = sorted(
                (p for p in self._dir.glob("US_*.json") if p.is_file()),
                key=lambda p: p.stat().st_mtime,
                reverse=True,
            )
        except OSError as exc:
            return _offline(None, f"US 후보 디렉토리 접근 실패: {exc}"[:300])
        if not files:
            return _offline("US 후보 파일 없음 — 앱 워커의 PRE/AFTER 자동 스캔 대기.", None)
        latest = files[0]
        try:
            doc = read_json_or_none(latest)
        except (OSError, ValueError) as exc:
            return _offline(None, f"US 후보 파일 손상: {exc}"[:300])
        if not isinstance(doc, dict):
            return _offline(None, "US 후보 파일이 JSON 객체가 아님.")
        try:
            parsed = parse_candidate_file(doc)
        except CandidateSchemaError as exc:
            return _offline(None, f"US 후보 파일 계약 위반: {exc}"[:300])
        if parsed.market != "US":
            return _offline(None, f"US 후보 파일 market 계약 위반: {parsed.market!r}")
        # 파일명은 **관측일**(스캔이 돈 날)이고 payload ``trading_date`` 는 **대상 세션**이다 —
        # CLOSE 는 정규장 뒤 다음 세션용으로 만들어져 둘이 다르다(us_candidate_writer.
        # ``us_target_session_date``). 구 파일은 ``observed_trading_date`` 가 없고 그때는
        # ``trading_date`` 가 곧 관측일이라 폴백한다.
        observed_date = doc.get("observed_trading_date")
        if not isinstance(observed_date, str) or not observed_date.strip():
            observed_date = parsed.trading_date
        expected_name = f"US_{parsed.scan_mode}_{observed_date}.json"
        if latest.name != expected_name:
            return _offline(
                None,
                f"US 후보 파일 identity 불일치: file={latest.name} payload={expected_name}"[:300],
            )
        expired = is_expired(parsed.expires_at, moment)

        raw = doc.get("candidates")
        items: list[dict[str, Any]] = []
        for c in raw if isinstance(raw, list) else []:
            if not isinstance(c, dict):
                continue
            types = c.get("candidate_types")
            votes = c.get("engine_votes")
            levels = c.get("key_levels") if isinstance(c.get("key_levels"), dict) else {}
            vote_rows = votes if isinstance(votes, list) else []
            item: dict[str, Any] = {
                "rank": c.get("rank"),
                "symbol": str(c.get("symbol") or ""),
                "candidate_types": [t for t in types if isinstance(t, str)]
                if isinstance(types, list) else [],
                "capture_price": c.get("capture_price"),
                "prior_high": levels.get("prior_high"),
                "resistance": levels.get("resistance"),
                # ``engine_votes`` 는 **혼합 축**이다: US scout·섹터 RS·잔차 모멘텀은 {engine,
                # family, pctile, raw} dict(근거)로 싣고, 태그 층(S11-g 역행 강도 등)은 KR 과 같은
                # **문자열**로 싣는다. 구 투영은 dict 만 통과시켜 문자열 태그를 조용히 버렸다 —
                # 화면에서 "리더 태그가 안 붙었다"와 "리더 태그를 못 봤다"가 구분되지 않았다.
                "votes": [
                    {"engine": v.get("engine"), "pctile": v.get("pctile")}
                    for v in vote_rows
                    if isinstance(v, dict)
                ],
                # 문자열 태그는 별 축으로(중복 제거·원 순서 보존, 재계산·재해석 0).
                "tags": list(dict.fromkeys(v for v in vote_rows if isinstance(v, str))),
            }
            for f in _ITEM_FIELDS_NUMERIC:
                item[f] = c.get(f)
            # 결정론 등급(S11-g) — 생산자가 각인한 블록을 그대로 통과시킨다(재판정 0).
            # 부재(구 파일) = None 이며 C 로 강등하지 않는다(측정 실패 ≠ 나쁜 후보 — 원칙 D).
            grade = c.get("candidate_grade")
            item["candidate_grade"] = grade if isinstance(grade, dict) else None
            items.append(item)

        dq = doc.get("data_quality") if isinstance(doc.get("data_quality"), dict) else {}
        prov = doc.get("provenance") if isinstance(doc.get("provenance"), dict) else {}
        stale = dq.get("stale_symbols")
        # 스캔 깔때기 근거 — 생산자(us_scan)가 각인한 계약 블록을 재계산 없이 통과시킨다.
        # ``parse_candidate_file`` 이 이미 계약·run_id 정합을 검증했으므로(위반이면 파일 자체가
        # offline) 여기서 남는 경우의 수는 VALID(각인됨) / UNSUPPORTED(구 파일 — 키 부재)뿐이다.
        scan_evidence = (
            parsed.scan_run_evidence.to_dict()
            if parsed.scan_run_evidence is not None else None
        )
        return {
            "available": not expired,
            "latest_file": latest.name,
            # ``trading_date`` = 이 후보가 행동 대상으로 삼는 세션 · ``observed_trading_date`` =
            # 실제 스캔일. CLOSE 는 둘이 다르므로 화면이 "언제 봤나"와 "언제 쓰나"를 구분할 수 있게
            # 둘 다 낸다(둘을 한 칸으로 합치면 금요일 관측이 화요일 스캔으로 읽힌다).
            "trading_date": doc.get("trading_date"),
            "observed_trading_date": observed_date,
            "scan_mode": doc.get("scan_mode"),
            "created_at_utc": doc.get("created_at_utc"),
            "age_minutes": _age_minutes(doc.get("created_at_utc"), now=moment),
            "count": len(items),
            "items": items,
            "data_quality": {
                "status": dq.get("status"),
                "provider": dq.get("provider"),
                "stale_symbol_count": len(stale) if isinstance(stale, list) else 0,
            },
            "provenance": {"run_id": prov.get("run_id"), "generator": prov.get("generator")},
            "scan_run_evidence": scan_evidence,
            "scan_evidence_status": "VALID" if scan_evidence is not None else "UNSUPPORTED",
            "scan_evidence_error": None,
            # W4-P0c 시장 내부지표 — 생산자(us_scan → us_candidate_writer)가 **파일 레벨**
            # provenance 에 각인한 블록을 재계산 없이 통과시킨다(후보 행 축이 아니다: 시장 전체
            # 값이라 모든 행이 같아지고 signal_unit_registry 가 그 태그화를 금지한다).
            # 키가 없는 파일(생산자 미배선·구 파일) = None 이고, 화면은 그 사실을 그대로 말한다.
            "market_context": (
                prov.get("market_context") if isinstance(prov.get("market_context"), dict) else None
            ),
            # W11-A 8-K 사건유형 — 생산자(us_scan → us_candidate_writer)가 **파일 레벨**
            # provenance 에 각인한 블록을 재계산 없이 통과시킨다. 후보 행 축이 아닌 이유는
            # market_context 와 같다: 관측 전용(가중 0)이고 방향 정보가 없어 rank/score 층에
            # 섞이면 안 된다. 키가 없는 파일(슬롯 미가동·구 파일) = None 이고 화면이 그 사실을
            # 그대로 말한다(빈 배열로 위장하지 않는다).
            "sec_8k_event": (
                prov.get("sec_8k_event") if isinstance(prov.get("sec_8k_event"), dict) else None
            ),
            "blank_reason": (
                f"최신 US 후보가 {parsed.expires_at}에 만료됨 — 자동 스캔 갱신 대기."
                if expired
                else None if items else "최신 US 스캔 결과 후보 0건."
            ),
            "error": None,
            "expired": expired,
            "expires_at": parsed.expires_at,
        }


def _age_minutes(created_iso: Any, *, now: datetime | None = None) -> float | None:
    if not isinstance(created_iso, str) or not created_iso:
        return None
    raw = created_iso.strip()
    if raw.endswith("Z"):
        raw = raw[:-1] + "+00:00"
    try:
        dt = datetime.fromisoformat(raw)
    except ValueError:
        return None
    if dt.tzinfo is None:
        dt = dt.replace(tzinfo=UTC)
    return round(((now or datetime.now(tz=UTC)) - dt).total_seconds() / 60.0, 1)
