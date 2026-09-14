"""매매복기 — 토스 체결 원장 × 당시 저장된 계획 근거(후보·시나리오·브리핑)의 순수 판독 조인.

설계 2.21.8: *"매매복기는 단순 손익표가 아니라 계획 준수 여부를 기준으로 코칭한다. 토스 매매내역과
당시 저장된 candidate/scenario/briefing identity 가 연결된 거래만 정밀 평가하고, 연결되지 않은
거래는 `계획 근거 미확인` 으로 분리한다."*

**쓰기 0·네트워크 0.** 이 모듈은 저장된 파일만 읽는다(후보 파일·시나리오 큐·브리핑 디렉토리·
ChartSeries). 조인은 **당시 파일에서 실제 id 를 읽어 각인**하는 exact identity 다 — 심볼이 같아
보인다는 이유로 계획을 만들어내지 않는다.

3분류(모름 ≠ 미계획):

``PLANNED``
    그 체결의 **시장 세션 날짜**에 그 심볼이 후보 파일 또는 시나리오 큐에 실존. ``candidate_id``
    (+ ``scan_run_id``) 또는 ``scenario_id`` 를 그 파일에서 읽어 각인한다.
``UNPLANNED``
    그 날짜의 계획 근거는 실존하는데 그 심볼이 없음 = 화면 문구 `계획 근거 미확인`.
``UNKNOWN``
    그 날짜의 계획 근거 **자체가** 없음(스캔 미가동·산출 미보존·시장 근거 루트 미주입). 근거가
    없는 것을 "계획 없이 샀다"로 강등하지 않는다(§D 데이터 정직성).

세션 날짜는 시장별 거래소 시간대로 만든다 — KR 은 ``Asia/Seoul``, US 는 ``America/New_York``.
후보 파일이 ``<MARKET>_<MODE>_<trading_date>.json`` 으로 **그 시장의 세션 날짜**를 파일명에 담기
때문이다(KST 로 US 체결을 조회하면 22:30 이후 체결이 하루 뒤 파일을 찾아 영구 미스한다).

행동 증거는 **저장된 수치로 검증되는 것만** 낸다(성격 서술 금지 — 설계 2.21.8). 근거 수치를 행에
동봉하고, 근거가 없으면 ``UNSUPPORTED`` 로 남긴다.

포지션 단위의 :func:`trade.application.toss_account_ledger.classify_entry_style` 과는 **다른 축**이다
— 저쪽은 "보유 1건이 분석 이후에 생겼나"(분석 pit 기준), 이쪽은 "체결 1건이 그날 계획 안에
있었나"(후보/시나리오 identity 기준)다.
"""
from __future__ import annotations

from datetime import date, datetime
from decimal import Decimal
from pathlib import Path
from typing import Any
from zoneinfo import ZoneInfo

from stockbot.analysis.chart_series_store import ChartSeriesStore
from stockbot.portfolio.toss_account_ledger import order_stamp, parse_decimal
from stockbot.scenario.scenario_queue import ScenarioQueueStore, ScenarioStoreError
from stockbot.shared.contracts.candidate_schema import (
    CandidateSchemaError,
    parse_candidate_file,
)
from stockbot.shared.contracts.chart_series import ChartSeries, ChartSeriesContractError
from stockbot.shared.paths import candidates_dir, market_briefs_dir, scenario_queue_path
from stockbot.shared.utils.atomic_json import read_json_or_none

SCHEMA_VERSION = "toss_plan_review.v1"

# 추격매수 후보 임계 — 당일 일봉 **시가** 대비 이 비율 이상 위에서 체결된 매수를 후보로 센다.
# 지어낸 값이 아니라 화면에 함께 표기되는 공개 임계이며, 판정에는 항상 근거 수치를 동봉한다.
CHASE_PREMIUM = Decimal("0.03")

_KST = ZoneInfo("Asia/Seoul")
_MARKET_TZ = {"KR": _KST, "US": ZoneInfo("America/New_York")}
# 통화가 시장의 1차 출처다. 심볼 모양 추정(숫자=KR)은 KR 의 영문 포함 코드(예: ``0015N0``)에서
# 틀리므로 쓰지 않는다 — 통화를 못 읽으면 시장 미확정으로 남긴다.
_CURRENCY_MARKET = {"KRW": "KR", "USD": "US"}

_VERDICT_PLANNED = "PLANNED"
_VERDICT_UNPLANNED = "UNPLANNED"
_VERDICT_UNKNOWN = "UNKNOWN"
_VERDICTS = (_VERDICT_PLANNED, _VERDICT_UNPLANNED, _VERDICT_UNKNOWN)

_BEHAVIOR_CHASE = "CHASE_BUY"
_BEHAVIOR_HELD_BELOW_STOP = "HELD_BELOW_STOP"
_BEHAVIORS = (_BEHAVIOR_CHASE, _BEHAVIOR_HELD_BELOW_STOP)


def _order_market(row: dict[str, Any]) -> str | None:
    return _CURRENCY_MARKET.get(str(row.get("currency") or "").strip().upper())


def _session_date(stamp: datetime | None, market: str | None) -> str | None:
    """체결 시각 → 그 시장의 세션 날짜(거래소 시간대 기준)."""
    tz = _MARKET_TZ.get(market or "")
    if stamp is None or tz is None:
        return None
    return stamp.astimezone(tz).date().isoformat()


def _fill_price(row: dict[str, Any]) -> Decimal | None:
    return parse_decimal(row.get("average_filled_price") or row.get("price"))


class _PlanEvidence:
    """세션 날짜별 계획 근거 색인. 실제로 필요한 날짜·심볼만 지연 판독한다.

    한 번의 복기에서 같은 후보 파일·시나리오 큐·일봉을 여러 행이 본다 — 캐시가 없으면 체결 수만큼
    같은 1MB 파일을 다시 읽는다(표면 GET 마다).
    """

    def __init__(
        self,
        *,
        state_dir: str | Path,
        observe_dir: str | Path,
        us_candidates_dir: str | Path | None,
    ) -> None:
        self._kr_candidates = candidates_dir(observe_dir)
        self._us_candidates = None if us_candidates_dir is None else Path(us_candidates_dir)
        self._scenario_path = scenario_queue_path(state_dir)
        self._briefs_root = market_briefs_dir(state_dir)
        self._charts = ChartSeriesStore(observe_dir)
        self._candidate_cache: dict[tuple[str, str], dict[str, Any]] = {}
        self._scenario_cache: dict[str, dict[str, dict[str, Any]]] | None = None
        self._scenario_error: str | None = None
        self._brief_cache: dict[str, bool] = {}
        self._chart_cache: dict[tuple[str, str], ChartSeries | None] = {}
        self.errors: list[str] = []

    # ── 후보 파일 ────────────────────────────────────────────────────────────────
    def candidates(self, market: str, session_date: str) -> dict[str, Any]:
        """``{"root_wired","files","by_symbol"}`` — 그 시장·그 날짜의 후보 색인.

        ``root_wired=False`` 는 근거 루트가 주입되지 않았다는 뜻이고(판정 불가), ``files=()`` 는
        루트는 있는데 그 날짜 산출이 없다는 뜻이다. 둘을 합치면 UNKNOWN 사유가 흐려진다.
        """
        key = (market, session_date)
        cached = self._candidate_cache.get(key)
        if cached is not None:
            return cached
        root = self._kr_candidates if market == "KR" else self._us_candidates
        if root is None:
            resolved: dict[str, Any] = {"root_wired": False, "files": (), "by_symbol": {}}
            self._candidate_cache[key] = resolved
            return resolved
        by_symbol: dict[str, dict[str, Any]] = {}
        files: list[str] = []
        try:
            paths = sorted(root.glob(f"{market}_*_{session_date}.json"))
        except OSError as exc:
            self.errors.append(f"후보 디렉토리 판독 실패({market} {session_date}): {exc}"[:200])
            paths = []
        for path in paths:
            try:
                raw = read_json_or_none(path)
                if not isinstance(raw, dict):
                    raise ValueError("후보 파일이 JSON 객체가 아님")
                candidate_file = parse_candidate_file(raw)
            except (OSError, ValueError, CandidateSchemaError) as exc:
                self.errors.append(f"후보 파일 판독 실패({path.name}): {exc}"[:200])
                continue
            if candidate_file.market != market or candidate_file.trading_date != session_date:
                # 파일명과 본문 identity 가 어긋난 파일은 근거로 쓰지 않는다(내용 우선 판정).
                self.errors.append(
                    f"후보 파일 identity 불일치({path.name}): "
                    f"{candidate_file.market}_{candidate_file.trading_date}"[:200]
                )
                continue
            files.append(path.name)
            for item in candidate_file.candidates:
                evidence = item.candidate_evidence
                if evidence is None or evidence.symbol != item.symbol:
                    continue
                by_symbol.setdefault(item.symbol, {
                    "candidate_id": evidence.candidate_id,
                    "scan_run_id": evidence.scan_run_id,
                    "source_file": path.name,
                    "scan_mode": candidate_file.scan_mode,
                    "selection_rank": evidence.selection_rank,
                })
        resolved = {"root_wired": True, "files": tuple(files), "by_symbol": by_symbol}
        self._candidate_cache[key] = resolved
        return resolved

    # ── 시나리오 큐 ──────────────────────────────────────────────────────────────
    def scenarios(self, session_date: str) -> dict[str, dict[str, Any]]:
        """그 거래일의 ``{symbol: {scenario_id, stop, playbook, state}}``.

        큐는 **비-terminal 레코드만** 보관한다(발화·무효·만료는 evict — ``advance_all``). 따라서
        여기서 안 보이는 것이 "시나리오가 없었다"는 증명은 아니며, 후보 파일이 1차 근거다.
        """
        if self._scenario_cache is None:
            self._scenario_cache = {}
            try:
                records = ScenarioQueueStore(self._scenario_path).active_records()
            except (ScenarioStoreError, OSError, ValueError) as exc:
                self._scenario_error = str(exc)[:200]
                self.errors.append(f"시나리오 큐 판독 실패: {self._scenario_error}")
                records = []
            for record in sorted(
                records, key=lambda r: (str(r.created_at or ""), str(r.scenario_id or ""))
            ):
                trading_date = str(record.trading_date or "")
                if not trading_date:
                    continue
                # 먼저 생성된 계획이 그 날의 계획이다(같은 심볼 복수 시나리오는 최초 1건 각인).
                self._scenario_cache.setdefault(trading_date, {}).setdefault(record.symbol, {
                    "scenario_id": record.scenario_id,
                    "stop": record.stop,
                    "playbook": record.playbook,
                    "state": str(record.state),
                })
        return self._scenario_cache.get(session_date, {})

    # ── 브리핑 존재 ──────────────────────────────────────────────────────────────
    def briefing_present(self, kst_date: str) -> bool:
        """그 KST 날짜에 영속된 브리핑 문서가 하나라도 있는가(존재 사실만 — 본문 판독 아님)."""
        cached = self._brief_cache.get(kst_date)
        if cached is not None:
            return cached
        root = self._briefs_root / kst_date
        try:
            present = root.is_dir() and next(root.glob("**/*.json"), None) is not None
        except OSError as exc:
            self.errors.append(f"브리핑 디렉토리 판독 실패({kst_date}): {exc}"[:200])
            present = False
        self._brief_cache[kst_date] = present
        return present

    # ── 일봉 ─────────────────────────────────────────────────────────────────────
    def daily_series(self, market: str, symbol: str) -> ChartSeries | None:
        key = (market, symbol)
        if key in self._chart_cache:
            return self._chart_cache[key]
        try:
            series = self._charts.load(market, symbol, "1d")
        except (ChartSeriesContractError, OSError, ValueError) as exc:
            self.errors.append(f"일봉 판독 실패({market} {symbol}): {exc}"[:200])
            series = None
        self._chart_cache[key] = series
        return series


def _behavior(code: str, status: str, reason: str, evidence: dict[str, Any]) -> dict[str, Any]:
    """행동 증거 1건. ``code`` 는 내부 어휘 그대로 보존하고 한글 라벨은 화면이 소유한다(설계 2.21.9)."""
    return {"code": code, "status": status, "reason": reason, "evidence": evidence}


def _chase_behavior(
    row: dict[str, Any],
    *,
    market: str | None,
    session_date: str | None,
    evidence: _PlanEvidence,
) -> dict[str, Any]:
    """당일 시가 대비 체결가 프리미엄. 저장된 일봉이 없으면 지어내지 않고 UNSUPPORTED."""
    price = _fill_price(row)
    if market is None or session_date is None or price is None or price <= 0:
        return _behavior(
            _BEHAVIOR_CHASE, "UNSUPPORTED",
            "체결가·세션 날짜를 확정할 수 없어 판정하지 않습니다.", {},
        )
    series = evidence.daily_series(market, str(row.get("symbol") or ""))
    if series is None:
        return _behavior(
            _BEHAVIOR_CHASE, "UNSUPPORTED",
            "저장된 일봉이 없어 당일 시가를 대조할 수 없습니다.",
            {"session_date": session_date},
        )
    bar = next((item for item in series.bars if item.date == session_date), None)
    if bar is None:
        return _behavior(
            _BEHAVIOR_CHASE, "UNSUPPORTED",
            "저장된 일봉에 그 거래일 봉이 없어 당일 시가를 대조할 수 없습니다.",
            {"session_date": session_date, "bar_set_id": series.bar_set_id},
        )
    open_price = parse_decimal(bar.open)
    if open_price is None or open_price <= 0:
        return _behavior(
            _BEHAVIOR_CHASE, "UNSUPPORTED",
            "그 거래일 시가가 유효하지 않아 판정하지 않습니다.",
            {"session_date": session_date, "bar_set_id": series.bar_set_id},
        )
    premium = (price / open_price) - Decimal("1")
    # 판정은 원값으로, 전송값만 6자리로 자른다(임계 경계에서 반올림이 판정을 뒤집지 않게).
    detected = premium >= CHASE_PREMIUM
    return _behavior(
        _BEHAVIOR_CHASE,
        "DETECTED" if detected else "CLEAR",
        (
            "당일 시가보다 높은 값에 매수했습니다." if detected
            else "당일 시가 대비 추격 임계 아래에서 매수했습니다."
        ),
        {
            "session_date": session_date,
            "bar_date": bar.date,
            "bar_set_id": series.bar_set_id,
            "session_open": str(open_price),
            "fill_price": str(price),
            "premium": str(premium.quantize(Decimal("0.000001"))),
            "threshold": str(CHASE_PREMIUM),
        },
    )


def _held_below_stop_behavior(
    row: dict[str, Any],
    *,
    market: str,
    session_date: str,
    stop: Decimal,
    scenario_id: str | None,
    sell_dates: list[str],
    evidence: _PlanEvidence,
) -> dict[str, Any]:
    """계획 손절선 아래 종가가 났는데 그 뒤 매도가 없는 경우. 일봉 없으면 UNSUPPORTED."""
    series = evidence.daily_series(market, str(row.get("symbol") or ""))
    if series is None:
        return _behavior(
            _BEHAVIOR_HELD_BELOW_STOP, "UNSUPPORTED",
            "저장된 일봉이 없어 손절선 이탈을 판정할 수 없습니다.",
            {"stop": str(stop), "scenario_id": scenario_id},
        )
    breach = None
    for bar in series.bars:
        if bar.date < session_date:
            continue
        close = parse_decimal(bar.close)
        if close is not None and close < stop:
            breach = (bar.date, close)
            break
    if breach is None:
        forward = [bar for bar in series.bars if bar.date >= session_date]
        if not forward:
            return _behavior(
                _BEHAVIOR_HELD_BELOW_STOP, "UNSUPPORTED",
                "매수일 이후 저장된 일봉이 없어 손절선 이탈을 판정할 수 없습니다.",
                {"stop": str(stop), "scenario_id": scenario_id, "session_date": session_date},
            )
        return _behavior(
            _BEHAVIOR_HELD_BELOW_STOP, "CLEAR",
            "매수일 이후 손절선 아래 종가가 없습니다.",
            {
                "stop": str(stop), "scenario_id": scenario_id,
                "session_date": session_date, "bar_set_id": series.bar_set_id,
                "checked_bars": len(forward),
            },
        )
    breach_date, breach_close = breach
    sold_after = sorted(day for day in sell_dates if day >= breach_date)
    evidence_payload = {
        "stop": str(stop),
        "scenario_id": scenario_id,
        "session_date": session_date,
        "breach_date": breach_date,
        "breach_close": str(breach_close),
        "bar_set_id": series.bar_set_id,
        "sell_date_after_breach": sold_after[0] if sold_after else None,
    }
    if sold_after:
        return _behavior(
            _BEHAVIOR_HELD_BELOW_STOP, "CLEAR",
            "손절선 아래 종가 이후 매도 체결이 있습니다.", evidence_payload,
        )
    return _behavior(
        _BEHAVIOR_HELD_BELOW_STOP, "DETECTED",
        "손절선 아래 종가 이후 매도 체결이 없습니다.", evidence_payload,
    )


def _sell_dates_by_symbol(fills: list[dict[str, Any]]) -> dict[tuple[str, str], list[str]]:
    index: dict[tuple[str, str], list[str]] = {}
    for row in fills:
        if str(row.get("side") or "").upper() != "SELL":
            continue
        market = _order_market(row)
        day = _session_date(order_stamp(row), market)
        if market is None or day is None:
            continue
        index.setdefault((market, str(row.get("symbol") or "")), []).append(day)
    return index


def _resolve_verdict(
    row: dict[str, Any],
    *,
    market: str | None,
    session_date: str | None,
    evidence: _PlanEvidence,
) -> dict[str, Any]:
    """체결 1건의 3분류 + 각인된 identity. 근거 없음(UNKNOWN)과 근거 있음+미포함(UNPLANNED)을 분리."""
    base: dict[str, Any] = {
        "verdict": _VERDICT_UNKNOWN, "verdict_reason": "",
        "candidate_id": None, "scan_run_id": None, "candidate_source": None,
        "scenario_id": None, "scenario_stop": None, "scenario_playbook": None,
    }
    if market is None:
        base["verdict_reason"] = "통화가 없어 어느 시장의 계획을 대조할지 확정할 수 없습니다."
        return base
    if session_date is None:
        base["verdict_reason"] = "체결 시각이 없어 세션 날짜를 확정할 수 없습니다."
        return base
    symbol = str(row.get("symbol") or "")
    catalog = evidence.candidates(market, session_date)
    hit = catalog["by_symbol"].get(symbol)
    if hit is not None:
        base.update({
            "verdict": _VERDICT_PLANNED,
            "verdict_reason": (
                f"{session_date} 스캔 후보 파일({hit['source_file']})에 실존합니다."
            ),
            "candidate_id": hit["candidate_id"],
            "scan_run_id": hit["scan_run_id"],
            "candidate_source": hit["source_file"],
        })
    scenarios = evidence.scenarios(session_date) if market == "KR" else {}
    plan = scenarios.get(symbol)
    if plan is not None:
        base["scenario_id"] = plan["scenario_id"]
        base["scenario_stop"] = plan["stop"]
        base["scenario_playbook"] = plan["playbook"]
        if base["verdict"] != _VERDICT_PLANNED:
            base["verdict"] = _VERDICT_PLANNED
            base["verdict_reason"] = f"{session_date} 시나리오 큐에 계획이 실존합니다."
    if base["verdict"] == _VERDICT_PLANNED:
        return base
    if not catalog["root_wired"]:
        # 내부 시장 코드를 그대로 남긴다(설계 2.21.9: 저장·API 는 원문 보존, 번역은 화면 몫).
        base["verdict_reason"] = (
            f"{market} 후보 근거 루트가 주입되지 않아 그날 계획을 대조하지 못했습니다."
        )
        return base
    if catalog["files"] or scenarios:
        base["verdict"] = _VERDICT_UNPLANNED
        base["verdict_reason"] = (
            f"{session_date} 계획 근거는 있으나 그 안에 이 종목이 없습니다."
        )
        return base
    base["verdict_reason"] = f"{session_date} 계획 근거 산출 자체가 없습니다."
    return base


def build_plan_review(
    fills: list[dict[str, Any]],
    *,
    state_dir: str | Path,
    observe_dir: str | Path,
    us_candidates_dir: str | Path | None = None,
    as_of: date | None = None,
) -> dict[str, Any]:
    """체결 목록 → 계획 준수 복기(순수 판독·쓰기 0).

    ``fills`` 는 :func:`trade.application.toss_account_ledger.build_order_history_view` 의
    ``periods.all.items`` — 이미 체결분만 걸러진 행이다. 같은 목록을 받아야 화면의 체결 기록과
    복기 행이 1:1 로 맞는다(별도 필터를 두면 두 축의 건수가 갈린다).
    """
    rows_in = [row for row in fills if isinstance(row, dict)]
    evidence = _PlanEvidence(
        state_dir=state_dir, observe_dir=observe_dir, us_candidates_dir=us_candidates_dir,
    )
    sell_index = _sell_dates_by_symbol(rows_in)
    counts = dict.fromkeys(_VERDICTS, 0)
    behavior_detected = dict.fromkeys(_BEHAVIORS, 0)
    behavior_unsupported = dict.fromkeys(_BEHAVIORS, 0)
    rows: list[dict[str, Any]] = []
    for row in rows_in:
        market = _order_market(row)
        stamp = order_stamp(row)
        session_date = _session_date(stamp, market)
        kst_date = None if stamp is None else stamp.astimezone(_KST).date().isoformat()
        side = str(row.get("side") or "").upper()
        symbol = str(row.get("symbol") or "")
        verdict = _resolve_verdict(
            row, market=market, session_date=session_date, evidence=evidence,
        )
        behaviors: list[dict[str, Any]] = []
        if side == "BUY":
            behaviors.append(_chase_behavior(
                row, market=market, session_date=session_date, evidence=evidence,
            ))
            stop = parse_decimal(verdict["scenario_stop"])
            if (
                verdict["verdict"] == _VERDICT_PLANNED
                and stop is not None and stop > 0
                and market is not None and session_date is not None
            ):
                behaviors.append(_held_below_stop_behavior(
                    row, market=market, session_date=session_date, stop=stop,
                    scenario_id=verdict["scenario_id"],
                    sell_dates=sell_index.get((market, symbol), []),
                    evidence=evidence,
                ))
        for item in behaviors:
            if item["status"] == "DETECTED":
                behavior_detected[item["code"]] += 1
            elif item["status"] == "UNSUPPORTED":
                behavior_unsupported[item["code"]] += 1
        counts[verdict["verdict"]] += 1
        rows.append({
            "order_id": row.get("order_id"),
            "symbol": symbol,
            "market": market,
            "side": side or None,
            "ordered_at": row.get("ordered_at"),
            "filled_at": row.get("filled_at"),
            "session_date": session_date,
            "briefing_date": kst_date,
            "briefing_present": (
                False if kst_date is None else evidence.briefing_present(kst_date)
            ),
            "behaviors": behaviors,
            **verdict,
        })
    return {
        "schema_version": SCHEMA_VERSION,
        "as_of": (as_of or datetime.now(_KST).date()).isoformat(),
        "fill_count": len(rows),
        "counts": counts,
        "behavior_counts": behavior_detected,
        "behavior_unsupported": behavior_unsupported,
        # 화면이 임계를 다시 적지 않도록 판정에 쓴 값을 그대로 내보낸다(임계 이원화 차단).
        "thresholds": {_BEHAVIOR_CHASE: str(CHASE_PREMIUM)},
        "briefing_present_count": sum(1 for row in rows if row["briefing_present"]),
        "evidence_errors": tuple(dict.fromkeys(evidence.errors))[:20],
        "blank_reason": None if rows else "복기할 체결이 없습니다.",
        "rows": rows,
    }


__all__ = [
    "CHASE_PREMIUM",
    "SCHEMA_VERSION",
    "build_plan_review",
]
