"""실가동 세션 감사 — 장이 닫힌 뒤 그날의 1차 원장을 읽어 항목별 판정을 남긴다.

**왜 있는가**: DK-18/19 에서 고친 것들(셋업 국면 오발화·승인 평가행 0·봉 무결성·구조 stop·
공매도 잔고·시장 내부지표·러너 생존·체결 basis)의 "실제로 그렇게 됐나"는 지금까지 사람이
원장 파일을 하나씩 열어야 알 수 있었다. 세션이 닫힐 때마다 봇이 그 판정을 스스로 내고 한
파일에 적으면, "세션 데이터 → 결함/기회 판정"의 지연이 사람의 가용 시간에서 워커 주기로
줄어든다. 재발 감사(결함 클래스별 재발 신호를 정의해 사후 자동 점검)의 집행부다.

**계약**
  * 순수 계산 + 경로 주입. 계층 루트를 이 모듈이 해석하지 않는다(호출부가 해소해 넘긴다).
  * ``us_trade`` 를 import 하지 않는다 — 미장 원장은 **JSON 판독만** 한다
    (``tests/unit/test_process_boundary.py`` 의 계층 경계 유지).
  * 읽기 전용. 주문·시나리오·상태 원장을 절대 쓰지 않는다(감사가 대상을 바꾸면 감사가 아니다).
  * 판정은 3값이다 — ``PASS`` / ``FAIL`` / ``INSUFFICIENT``. **모르면 INSUFFICIENT** 이고
    그것을 PASS 로 접지 않는다(원칙 D: 미상을 정상으로 강등 금지). 원장 부재·손상도 사유를
    문자열로 남긴다(조용한 폴백 금지).
  * 휴장일은 항목 판정을 만들지 않고 ``NON_TRADING_SESSION`` 한 줄로 끝낸다(날조 금지).

**임계값의 출처**: 아래 상수는 전부 *관측 기반 prior* 이며 최적값 주장이 아니다. 근거를 각
상수 주석에 적었고, 표본이 쌓이면 그 자리에서 재교정한다.
"""
from __future__ import annotations

import json
import math
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

from stockbot.markets.kr.calendar.market_session import KR_CONTINUOUS_CLOSE, KR_CONTINUOUS_OPEN, KST
from stockbot.markets.us.calendar.us_session import (
    ET,
    US_EARLY_CLOSE,
    US_REGULAR_CLOSE,
    US_REGULAR_OPEN,
)
from stockbot.shared.contracts.bar_integrity import BarIntegrityVerdict

SCHEMA_VERSION = "live_session_audit.v1"

#: 판정 어휘. 화면·워커·테스트가 같은 문자열을 쓴다(리터럴 재선언 금지).
STATUS_PASS = "PASS"
STATUS_FAIL = "FAIL"
STATUS_INSUFFICIENT = "INSUFFICIENT"

#: 휴장 세션의 리포트 상태(항목 0건). 값 어휘는 봇 전역의 honest-blank 관례를 따른다.
SESSION_TRADING = "TRADING"
SESSION_NON_TRADING = "NON_TRADING_SESSION"
#: 캘린더가 그 날짜를 판정하지 못했을 때. 휴장으로 접지도, 개장으로 가정하지도 않는다.
SESSION_CALENDAR_UNKNOWN = "CALENDAR_UNKNOWN"

# ── 임계(전부 관측 기반 prior · 최적값 주장 아님) ──────────────────────────────────────
#: 개장 전 무효화 허용 건수. 0 인 이유는 임계가 아니라 **정의**다 — 09:00 이전에는 체결 가격이
#: 없으므로 계획 좌표를 깨는 판정 자체가 성립하지 않는다(DK-18 ①의 근본).
PREMARKET_ABORT_MAX = 0
#: 거부 사유 편중을 판정하기 시작하는 최소 행수. 소표본에서 사유가 하나로 몰리는 것은 흔하고
#: (한 종목이 몇 틱 연속 같은 사유로 막히면 3~5행), 그것을 결함으로 부르면 거짓 경보가 된다.
DENY_CONCENTRATION_MIN_ROWS = 10
#: 큐↔평가행 join 하한. DK-18 수리 후 실측이 100% 라 그 아래로 내려가면 회귀다. 0.90 은 스캔
#: 직후 등록·평가 사이의 한 틱 경합(평가행이 아직 안 쓰인 시나리오)만 허용하는 여유다.
JOIN_MIN_RATE = 0.90
#: 봉 무결성 결함(COMPLETE 아님) 허용 비율. 2026-09-06 실측 원장은 결함 0 이지만 KR 세션 내부
#: 결번은 정상 종목에도 흔하다는 것이 W3-T4a 의 판정이라 여유를 둔다.
BAR_INTEGRITY_MAX_DEFECT_RATE = 0.20
#: 세션 중 러너 심박(availability 체크포인트) 최대 공백 허용 초. 실측(2026-09-04~06 원장)의
#: 구간 최대 공백은 208s·45s·37s 였고, 워치독의 stale 판정선은 900s 다. 300s = 실측 최악의
#: 1.4배이자 워치독선의 1/3 — "워치독이 깨어나기 전에 먼저 보이는" 자리에 둔다.
HEARTBEAT_MAX_GAP_SEC = 300.0

#: 공매도 잔고 provider 신선도 어휘(생산자 SSOT =
#: ``stockbot.markets.kr.sources.krx_short_balance_inbox`` — 여기서는 판독만 한다).
_SHORT_BALANCE_LIVE = "LIVE"

#: 참여율 분모의 출처 어휘 → 사람 문장(생산자 SSOT = ``stockbot.shared.quant.risk_sizer`` 의
#: ADV_BASIS_* — 여기서는 판독·번역만 한다. 운영 식별자를 화면 문장에 넣지 않는다).
_ADV_BASIS_LABELS = {
    "official": "공식 체결대금",
    "mixed": "공식+근사 혼합",
    "proxy": "종가x거래량 근사",
    "unavailable": "분모 없음",
}

#: 미장 세션 요약 줄의 접두(생산자 = ``stockbot.app.us_shadow_runner`` 의 tick print).
_US_TICK_PREFIX = "[us-shadow] "
#: 미장 체결 게이트 거부 토큰(생산자 SSOT = ``stockbot.execution.us_shadow_book``).
_US_ATR_GATE_TOKEN = "fill_rejected_stop_atr_floor"
_US_COST_GATE_TOKEN = "fill_rejected_realized_cost_r"


# --------------------------------------------------------------------------- #
# 자료구조
# --------------------------------------------------------------------------- #
@dataclass(frozen=True)
class AuditItem:
    """감사 항목 1건. ``value``·``threshold``·``reason`` 은 전부 **사람이 읽는 문장**이다.

    화면이 다시 계산하지 않도록 여기서 완성된 문자열을 만든다(재계산 0 · 표시 계층은 그대로
    싣기만 한다). 운영 식별자(함수명·env 플래그·enum 원문)를 문장에 넣지 않는다.
    """

    id: str
    title: str
    status: str
    value: str
    threshold: str
    reason: str
    source_path: str

    def to_dict(self) -> dict[str, Any]:
        return {
            "id": self.id,
            "title": self.title,
            "status": self.status,
            "value": self.value,
            "threshold": self.threshold,
            "reason": self.reason,
            "source_path": self.source_path,
        }


@dataclass(frozen=True)
class SessionAuditReport:
    """한 시장·한 세션의 감사 결과."""

    market: str
    session_date: str
    generated_at_utc: str
    session_status: str
    items: tuple[AuditItem, ...]

    @property
    def summary(self) -> dict[str, int]:
        counts = {STATUS_PASS: 0, STATUS_FAIL: 0, STATUS_INSUFFICIENT: 0}
        for item in self.items:
            counts[item.status] = counts.get(item.status, 0) + 1
        return counts

    def to_dict(self) -> dict[str, Any]:
        return {
            "schema_version": SCHEMA_VERSION,
            "market": self.market,
            "session_date": self.session_date,
            "generated_at_utc": self.generated_at_utc,
            "session_status": self.session_status,
            "summary": self.summary,
            "items": [item.to_dict() for item in self.items],
        }


# --------------------------------------------------------------------------- #
# 원장 판독(전부 fail-soft — 감사가 원장 손상으로 죽지 않는다)
# --------------------------------------------------------------------------- #
@dataclass(frozen=True)
class _Rows:
    """읽은 jsonl 행 + 판독 사유. ``missing`` 은 "파일이 없다"와 "비었다"를 구분한다."""

    rows: tuple[dict[str, Any], ...]
    missing: bool
    reason: str | None
    path: Path

    @property
    def source(self) -> str:
        return str(self.path)


def _read_jsonl(path: Path) -> _Rows:
    """append-only jsonl 판독. 부재 = missing, 손상 행은 세어서 사유로 남긴다(조용한 드롭 금지)."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return _Rows((), True, "원장 파일이 아직 없습니다.", path)
    except (OSError, UnicodeDecodeError) as exc:
        return _Rows((), False, f"원장을 읽지 못했습니다 — {type(exc).__name__}.", path)
    rows: list[dict[str, Any]] = []
    broken = 0
    for line in text.splitlines():
        stripped = line.strip()
        if not stripped:
            continue
        try:
            parsed = json.loads(stripped)
        except ValueError:
            broken += 1
            continue
        if isinstance(parsed, dict):
            rows.append(parsed)
        else:
            broken += 1
    reason = f"판독 불가 행 {broken}건을 제외했습니다." if broken else None
    return _Rows(tuple(rows), False, reason, path)


def _read_json(path: Path) -> tuple[Any, bool, str | None]:
    """(문서, 부재 여부, 사유). NUL 채움·부분 기록 같은 손상도 사유 문자열로 돌려준다."""
    try:
        text = path.read_text(encoding="utf-8")
    except FileNotFoundError:
        return None, True, "파일이 아직 없습니다."
    except (OSError, UnicodeDecodeError) as exc:
        return None, False, f"파일을 읽지 못했습니다 — {type(exc).__name__}."
    try:
        return json.loads(text), False, None
    except ValueError:
        return None, False, "파일 내용이 손상됐습니다(정상 문서로 읽히지 않습니다)."


def _parse_ts(value: Any) -> datetime | None:
    if not isinstance(value, str) or not value.strip():
        return None
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    return parsed.replace(tzinfo=UTC) if parsed.tzinfo is None else parsed


def _top_counts(counter: dict[str, int], limit: int) -> list[tuple[str, int]]:
    """건수 내림차순·동수는 이름순(결정론). 화면·테스트가 같은 순서를 본다."""
    return sorted(counter.items(), key=lambda kv: (-kv[1], kv[0]))[:limit]


def _fmt_counts(counter: dict[str, int], limit: int = 5) -> str:
    rows = _top_counts(counter, limit)
    return " · ".join(f"{name} {count}건" for name, count in rows) if rows else "없음"


def _max_gap_seconds(
    stamps: list[datetime], *, window_start: datetime, window_end: datetime
) -> float | None:
    """창 안에서 관측이 끊긴 최대 구간(초). 관측 0건이면 None(=판정 불가).

    창 경계도 공백으로 센다 — 개장 직후 30분이 통째로 비었는데 그 뒤가 촘촘하면 "공백 없음"이
    되어 버린다(그 30분이 정확히 진입이 나는 시간이다).
    """
    inside = sorted(ts for ts in stamps if window_start <= ts <= window_end)
    if not inside:
        return None
    gaps = [(inside[0] - window_start).total_seconds()]
    gaps.extend(
        (inside[index + 1] - inside[index]).total_seconds()
        for index in range(len(inside) - 1)
    )
    gaps.append((window_end - inside[-1]).total_seconds())
    return max(gaps)


def _availability_stamps(ledger_partition_dir: Path, days: tuple[date, ...]) -> tuple[list[datetime], list[Path]]:
    """러너 심박 체크포인트 시각(UTC). 파일명은 UTC 날짜 파티션이라 창이 걸친 날을 전부 읽는다."""
    stamps: list[datetime] = []
    paths: list[Path] = []
    for day in days:
        path = ledger_partition_dir / f"availability-{day.isoformat()}.jsonl"
        paths.append(path)
        for row in _read_jsonl(path).rows:
            parsed = _parse_ts(row.get("at_utc"))
            if parsed is not None:
                stamps.append(parsed.astimezone(UTC))
    return stamps, paths


def _dated(base_dir: Path, stem: str, session_date: str) -> Path:
    """일자 파티션 경로(``<stem>-<YYYY-MM-DD>.jsonl``). 규약 SSOT = 로그 파티션 헬퍼."""
    from stockbot.shared.utils.log_partition import dated_log_filename

    return base_dir / dated_log_filename(stem, session_date)


# --------------------------------------------------------------------------- #
# KR 항목
# --------------------------------------------------------------------------- #
def _kr_premarket_abort(
    ledger_partition_dir: Path, session_date: str, *, session_open_utc: datetime
) -> AuditItem:
    """개장 **시각 이전**의 무효화를 센다. 시각(09:00)만 비교하면 같은 파티션에 섞인 다음 세션
    새벽 행(파티션은 기록 시각의 한국 날짜로 라우팅된다)이 오탐으로 잡힌다 — 세션의 개장
    **순간**과 절대 비교한다."""
    path = _dated(ledger_partition_dir, "band_transitions", session_date)
    read = _read_jsonl(path)
    threshold = "개장(09:00) 이전 무효화 0건"
    if read.missing or not read.rows:
        return AuditItem(
            "setup_band_abort_premarket", "개장 전 셋업 무효화",
            STATUS_INSUFFICIENT, "전이 기록 0건", threshold,
            read.reason or "그 세션의 셋업 상태 전이가 한 건도 기록되지 않았습니다.",
            read.source,
        )
    early = 0
    aborted = 0
    reasons: dict[str, int] = {}
    for row in read.rows:
        if str(row.get("to_state") or "") != "ABORTED":
            continue
        aborted += 1
        parsed = _parse_ts(row.get("at_utc"))
        if parsed is not None and parsed.astimezone(UTC) < session_open_utc:
            early += 1
            label = str(row.get("reason") or "사유 미기록")
            reasons[label] = reasons.get(label, 0) + 1
    value = f"개장 전 무효화 {early}건 · 세션 전체 무효화 {aborted}건 · 전이 {len(read.rows)}건"
    if early > PREMARKET_ABORT_MAX:
        return AuditItem(
            "setup_band_abort_premarket", "개장 전 셋업 무효화",
            STATUS_FAIL, value, threshold,
            "체결 가격이 없는 시간대에 계획이 깨졌습니다 — 상위 사유: "
            + _fmt_counts(reasons),
            read.source,
        )
    return AuditItem(
        "setup_band_abort_premarket", "개장 전 셋업 무효화",
        STATUS_PASS, value, threshold,
        "개장 전 시간대에 깨진 계획이 없습니다.", read.source,
    )


def _deny_mix(path: Path, item_id: str, title: str) -> AuditItem:
    """진입 거부 원장의 갈래·사유 분포(KR/US 공용 — 두 원장이 같은 스키마를 쓴다)."""
    read = _read_jsonl(path)
    threshold = (
        f"{DENY_CONCENTRATION_MIN_ROWS}건 이상일 때 한 사유가 전건을 차지하면 결함"
    )
    if read.missing or not read.rows:
        return AuditItem(
            item_id, title, STATUS_INSUFFICIENT, "거부 기록 0건", threshold,
            read.reason
            or "그 세션에 막힌 진입이 한 건도 기록되지 않았습니다(막을 후보가 없었을 수도 있습니다).",
            read.source,
        )
    stages: dict[str, int] = {}
    reasons: dict[str, int] = {}
    for row in read.rows:
        features = row.get("features")
        stage = features.get("stage") if isinstance(features, dict) else None
        stage_label = str(stage) if stage else "진입 게이트"
        stages[stage_label] = stages.get(stage_label, 0) + 1
        reason = str(row.get("reason") or row.get("hard_block") or "사유 미기록")
        reasons[reason] = reasons.get(reason, 0) + 1
    total = len(read.rows)
    top = _top_counts(reasons, 1)[0]
    value = (
        f"거부 {total}건 · 갈래 {_fmt_counts(stages)} · 상위 사유 {_fmt_counts(reasons)}"
    )
    if total >= DENY_CONCENTRATION_MIN_ROWS and top[1] == total:
        return AuditItem(
            item_id, title, STATUS_FAIL, value, threshold,
            f"거부가 전건 한 사유({top[0]})로 몰렸습니다 — 그 축 하나가 진입을 통째로 막고 있습니다.",
            read.source,
        )
    return AuditItem(
        item_id, title, STATUS_PASS, value, threshold,
        "거부 사유가 한 축으로 몰리지 않았습니다.", read.source,
    )


def _kr_queue_join(
    state_dir: Path, ledger_partition_dir: Path, session_date: str
) -> AuditItem:
    """그 세션에 살아 움직인 시나리오가 평가행을 갖고 있는가(DK-18 ②의 재발 신호)."""
    queue_path = state_dir / "scenario_queue.json"
    evaluations_dir = state_dir / "scenario_evaluations"
    threshold = f"평가행 연결률 {JOIN_MIN_RATE:.0%} 이상"
    source = f"{queue_path} · {evaluations_dir}"

    wanted: set[str] = set()
    transitions = _read_jsonl(_dated(ledger_partition_dir, "band_transitions", session_date))
    for row in transitions.rows:
        scenario_id = row.get("scenario_id")
        if isinstance(scenario_id, str) and scenario_id:
            wanted.add(scenario_id)
    doc, missing, read_reason = _read_json(queue_path)
    records = doc.get("records") if isinstance(doc, dict) else None
    if isinstance(records, dict):
        queue_rows: list[Any] = list(records.values())
    elif isinstance(records, list):
        queue_rows = list(records)
    else:
        queue_rows = []
    for record in queue_rows:
        if not isinstance(record, dict):
            continue
        if str(record.get("trading_date") or "") != session_date:
            continue
        scenario_id = record.get("scenario_id")
        if isinstance(scenario_id, str) and scenario_id:
            wanted.add(scenario_id)
    if not wanted:
        reason = (
            read_reason
            if read_reason
            else "그 세션에 등록·전진한 매매 계획이 없어 연결을 잴 대상이 없습니다."
        )
        if missing and not transitions.rows:
            reason = "매매 계획 원장이 아직 없습니다."
        return AuditItem(
            "queue_evaluation_join", "매매 계획 ↔ 평가행 연결",
            STATUS_INSUFFICIENT, "대상 계획 0건", threshold, reason, source,
        )

    evaluated: set[str] = set()
    try:
        files = sorted(evaluations_dir.glob("*.json"))
    except OSError:
        files = []
    for file in files:
        payload, _missing, _reason = _read_json(file)
        if not isinstance(payload, dict):
            continue
        scenario_id = payload.get("scenario_id")
        if isinstance(scenario_id, str) and scenario_id:
            evaluated.add(scenario_id)
    joined = len(wanted & evaluated)
    rate = joined / len(wanted)
    value = f"연결 {joined}/{len(wanted)}건({rate:.0%})"
    if rate < JOIN_MIN_RATE:
        missing_ids = sorted(wanted - evaluated)[:5]
        return AuditItem(
            "queue_evaluation_join", "매매 계획 ↔ 평가행 연결",
            STATUS_FAIL, value, threshold,
            "평가 근거 없이 움직인 계획이 있습니다 — 예: " + ", ".join(missing_ids),
            source,
        )
    return AuditItem(
        "queue_evaluation_join", "매매 계획 ↔ 평가행 연결",
        STATUS_PASS, value, threshold,
        "그 세션 계획이 평가 근거와 이어져 있습니다.", source,
    )


def _kr_bar_integrity(observe_dir: Path, session_date: str) -> AuditItem:
    path = _dated(observe_dir, "bar_integrity_verdicts", session_date)
    read = _read_jsonl(path)
    threshold = f"결함 판정 비율 {BAR_INTEGRITY_MAX_DEFECT_RATE:.0%} 이하"
    if read.missing or not read.rows:
        return AuditItem(
            "bar_integrity_hold", "봉 무결성 판정",
            STATUS_INSUFFICIENT, "판정 0건", threshold,
            read.reason or "그 세션에 봉 무결성 판정이 한 건도 기록되지 않았습니다.",
            read.source,
        )
    verdicts: dict[str, int] = {}
    codes: dict[str, int] = {}
    for row in read.rows:
        verdict = str(row.get("verdict") or BarIntegrityVerdict.UNKNOWN.value)
        verdicts[verdict] = verdicts.get(verdict, 0) + 1
        if verdict == BarIntegrityVerdict.COMPLETE.value:
            continue
        raw_codes = row.get("codes")
        for code in raw_codes if isinstance(raw_codes, list) else ():
            label = str(code)
            codes[label] = codes.get(label, 0) + 1
    total = len(read.rows)
    complete = verdicts.get(BarIntegrityVerdict.COMPLETE.value, 0)
    defect_rate = (total - complete) / total
    value = f"판정 {total}건 · 정상 {complete}건 · 결함 비율 {defect_rate:.1%} · {_fmt_counts(verdicts)}"
    if defect_rate > BAR_INTEGRITY_MAX_DEFECT_RATE:
        return AuditItem(
            "bar_integrity_hold", "봉 무결성 판정",
            STATUS_FAIL, value, threshold,
            "판단 근거로 쓴 시세 시계열에 결함이 많습니다 — 상위 사유: " + _fmt_counts(codes),
            read.source,
        )
    return AuditItem(
        "bar_integrity_hold", "봉 무결성 판정",
        STATUS_PASS, value, threshold,
        "시세 시계열이 기대 구간을 채웠습니다.", read.source,
    )


def _kr_structure_stop(observe_dir: Path, session_date: str) -> AuditItem:
    """돌파 셋업의 손절이 **구조**(베이스 저점)에서 나왔는가(W2-5 의 재발 신호).

    후보 파일의 계획 좌표로 같은 커널을 다시 돌려 provenance 분포를 낸다 — 러너가 실행 시점에
    쓴 것과 **같은 순수 함수·같은 입력**이라 재계산이 다른 값을 만들지 않는다.
    """
    from stockbot.scenario.trade_plan import FLOOR_SOURCE_BASE_LOW, resolve_structure_stop_floor
    from stockbot.shared.contracts.candidate_schema import (
        CandidateSchemaError,
        parse_candidate_file,
    )
    from stockbot.strategies.strategy_spec import (
        STOP_STRUCTURE_BASE_LOW,
        resolve_strategy,
        select_primary_playbook,
    )

    candidates_dir = observe_dir / "candidates"
    threshold = "구조 손절이 필요한 셋업에서 베이스 저점 채택 1건 이상"
    try:
        files = sorted(candidates_dir.glob(f"KR_*_{session_date}.json"))
    except OSError:
        files = []
    source = str(files[-1]) if files else str(candidates_dir)
    if not files:
        return AuditItem(
            "structure_stop_source", "손절 기준 출처",
            STATUS_INSUFFICIENT, "후보 파일 0개", threshold,
            "그 세션의 후보 파일이 아직 없습니다.", source,
        )
    payload, _missing, read_reason = _read_json(files[-1])
    if not isinstance(payload, dict):
        return AuditItem(
            "structure_stop_source", "손절 기준 출처",
            STATUS_INSUFFICIENT, "후보 파일 판독 실패", threshold,
            read_reason or "후보 파일을 정상 문서로 읽지 못했습니다.", source,
        )
    try:
        parsed = parse_candidate_file(payload)
    except (CandidateSchemaError, ValueError) as exc:
        return AuditItem(
            "structure_stop_source", "손절 기준 출처",
            STATUS_INSUFFICIENT, "후보 파일 계약 위반", threshold,
            f"후보 파일이 현재 계약과 맞지 않습니다 — {exc}", source,
        )
    sources: dict[str, int] = {}
    for candidate in parsed.candidates:
        playbook = select_primary_playbook(candidate.allowed_playbooks, style=candidate.style)
        spec = resolve_strategy(playbook) if playbook else None
        if spec is None or spec.stop_structure != STOP_STRUCTURE_BASE_LOW:
            continue
        _floor, floor_source = resolve_structure_stop_floor(
            spec,
            candidate.key_levels,
            entry_anchor=candidate.scenario_entry,
            daily_atr=candidate.atr_at_scan,
        )
        sources[floor_source] = sources.get(floor_source, 0) + 1
    target = sum(sources.values())
    adopted = sources.get(FLOOR_SOURCE_BASE_LOW, 0)
    if target == 0:
        return AuditItem(
            "structure_stop_source", "손절 기준 출처",
            STATUS_INSUFFICIENT, "대상 셋업 0건", threshold,
            "그 세션 후보에 구조 손절을 쓰는 돌파 셋업이 없었습니다.", source,
        )
    value = f"대상 {target}건 · 베이스 저점 채택 {adopted}건 · {_fmt_counts(sources)}"
    if adopted == 0:
        return AuditItem(
            "structure_stop_source", "손절 기준 출처",
            STATUS_FAIL, value, threshold,
            "돌파 셋업이 전건 변동성 폭으로만 손절을 잡았습니다 — 구조 손절이 한 번도 채택되지 않았습니다.",
            source,
        )
    return AuditItem(
        "structure_stop_source", "손절 기준 출처",
        STATUS_PASS, value, threshold,
        "돌파 셋업의 손절이 차트 구조에서 나왔습니다.", source,
    )


def _kr_short_balance(state_dir: Path, observe_dir: Path, session_date: str) -> AuditItem:
    """공매도 순보유잔고 축이 판단에 실제로 닿았는가(원장 신선도 + 그날 후보 태그 발화)."""
    from stockbot.markets.kr.sources.krx_short_balance_inbox import build_short_balance_provider

    threshold = "잔고 원장이 최신이고 그날 후보에 공매도 태그가 붙는다"
    provider = build_short_balance_provider(state_dir)
    try:
        freshness = provider.freshness(session_date)
    except (OSError, ValueError) as exc:
        return AuditItem(
            "short_balance_tag", "공매도 잔고 반영",
            STATUS_INSUFFICIENT, "원장 판독 실패", threshold,
            f"잔고 원장을 읽지 못했습니다 — {type(exc).__name__}.",
            str(state_dir),
        )
    tags = 0
    symbols = 0
    candidates_dir = observe_dir / "candidates"
    try:
        files = sorted(candidates_dir.glob(f"KR_*_{session_date}.json"))
    except OSError:
        files = []
    if files:
        payload, _missing, _reason = _read_json(files[-1])
        items = payload.get("candidates") if isinstance(payload, dict) else None
        for item in items if isinstance(items, list) else ():
            if not isinstance(item, dict):
                continue
            votes = item.get("engine_votes")
            if not isinstance(votes, list):
                continue
            hit = [v for v in votes if isinstance(v, str) and v.startswith("SHORT_")]
            if hit:
                symbols += 1
                tags += len(hit)
    source = str(files[-1]) if files else str(state_dir)
    value = (
        f"잔고 원장 최신 공표일 {freshness.last_published_for or '없음'} "
        f"· 후보 태그 {tags}건({symbols}종목)"
    )
    if freshness.state != _SHORT_BALANCE_LIVE:
        return AuditItem(
            "short_balance_tag", "공매도 잔고 반영",
            STATUS_FAIL, value, threshold,
            freshness.reason or "잔고 원장이 최신이 아니라 이 축은 판단에 쓰이지 않았습니다.",
            source,
        )
    if not files:
        return AuditItem(
            "short_balance_tag", "공매도 잔고 반영",
            STATUS_INSUFFICIENT, value, threshold,
            "잔고 원장은 최신이지만 그 세션 후보 파일이 없어 발화를 세지 못했습니다.", source,
        )
    return AuditItem(
        "short_balance_tag", "공매도 잔고 반영",
        STATUS_PASS, value, threshold,
        "잔고 원장이 최신이라 후보 판정이 이 축을 볼 수 있었습니다.", source,
    )


def _kr_breadth(state_dir: Path, session_date: str) -> AuditItem:
    from stockbot.shared.paths import market_internals_history_path

    path = market_internals_history_path(state_dir)
    threshold = "그 세션의 시장 내부지표 한 줄이 기록된다"
    doc, missing, read_reason = _read_json(path)
    if not isinstance(doc, dict):
        return AuditItem(
            "breadth_internals", "시장 내부지표 생산",
            STATUS_INSUFFICIENT, "원장 없음", threshold,
            read_reason or ("원장이 아직 없습니다." if missing else "원장을 문서로 읽지 못했습니다."),
            str(path),
        )
    sessions = doc.get("sessions")
    row = sessions.get(session_date) if isinstance(sessions, dict) else None
    if not isinstance(row, dict) or not row:
        return AuditItem(
            "breadth_internals", "시장 내부지표 생산",
            STATUS_FAIL, "그 세션 기록 없음", threshold,
            "원장은 있는데 그 세션 줄이 없습니다 — 시장 폭 판단이 그날 근거 없이 돌았습니다.",
            str(path),
        )
    boards = sorted({str(key).split("_", 1)[0] for key in row if "_" in str(key)})
    value = f"지표 {len(row)}개 · 시장 {', '.join(boards) if boards else '미상'}"
    return AuditItem(
        "breadth_internals", "시장 내부지표 생산",
        STATUS_PASS, value, threshold,
        "그 세션의 시장 폭 지표가 기록됐습니다.", str(path),
    )


def _runner_liveness(
    ledger_partition_dir: Path,
    observe_dir: Path,
    *,
    item_id: str,
    title: str,
    window_start: datetime,
    window_end: datetime,
    watchdog_days: tuple[date, ...] | None = None,
) -> AuditItem:
    """세션 창 안에서 러너가 살아 있었는가 — 심박 공백 + 워치독 판정."""
    days = tuple(
        sorted({window_start.astimezone(UTC).date(), window_end.astimezone(UTC).date()})
    )
    stamps, paths = _availability_stamps(ledger_partition_dir, days)
    threshold = f"세션 중 심박 공백 {int(HEARTBEAT_MAX_GAP_SEC)}초 이하"
    watchdog_path = observe_dir / "runner_watchdog.jsonl"
    verdicts: dict[str, int] = {}
    for row in _read_jsonl(watchdog_path).rows:
        parsed = _parse_ts(row.get("at_utc"))
        if parsed is None:
            continue
        if not (window_start <= parsed.astimezone(UTC) <= window_end):
            continue
        label = str(row.get("action") or "판정 미기록")
        verdicts[label] = verdicts.get(label, 0) + 1
    source = " · ".join(str(path) for path in [*paths, watchdog_path])
    gap = _max_gap_seconds(stamps, window_start=window_start, window_end=window_end)
    if gap is None:
        return AuditItem(
            item_id, title, STATUS_FAIL, "세션 중 심박 0건", threshold,
            "장이 열린 시간대에 봇이 살아 있었다는 기록이 하나도 없습니다.", source,
        )
    inside = sum(1 for ts in stamps if window_start <= ts <= window_end)
    value = (
        f"심박 {inside}회 · 최대 공백 {gap:.0f}초"
        + (f" · 감시 판정 {_fmt_counts(verdicts, 3)}" if verdicts else "")
    )
    if gap > HEARTBEAT_MAX_GAP_SEC:
        return AuditItem(
            item_id, title, STATUS_FAIL, value, threshold,
            "장중에 봇이 멈춰 있던 구간이 있습니다 — 그 시간의 진입 기회는 관측되지 않았습니다.",
            source,
        )
    return AuditItem(
        item_id, title, STATUS_PASS, value, threshold,
        "장이 열린 내내 봇이 살아 있었습니다.", source,
    )


def _kr_participation_cap(ledger_partition_dir: Path, session_date: str) -> AuditItem:
    """진입 수량이 그 종목 하루 거래대금을 과점하지 않게 깎였는가 — 그리고 그 근거가 남았는가.

    읽는 것은 그 세션 진입 기록의 유동성 구획(분모·분모의 출처·참여 비율·수량을 줄인 상한)이다.
    구획이 비어 있으면 상한이 계산되지 않았다는 뜻이고(분모를 못 구했거나 스탬프가 끊겼거나),
    비율이 숫자로 남지 않은 진입은 사후에 "얼마나 과점했나"를 확인할 수 없다 — 그래서 '기록
    없음'을 통과로 세지 않는다.
    """
    path = _dated(ledger_partition_dir, "trade_events", session_date)
    read = _read_jsonl(path)
    threshold = "진입마다 참여 비율과 분모 출처가 함께 남는다"
    if read.missing or not read.rows:
        return AuditItem(
            "participation_cap_applied", "주문 크기 유동성 상한",
            STATUS_INSUFFICIENT, "진입 0건", threshold,
            read.reason or "그 세션에 진입이 한 건도 없었습니다.", read.source,
        )
    entries = 0
    stamped = 0
    capped = 0
    unmeasured = 0
    bases: dict[str, int] = {}
    for row in read.rows:
        if str(row.get("event_type") or "") != "ENTRY_SNAPSHOT":
            continue
        entries += 1
        payload = row.get("payload")
        snapshot = payload.get("feature_snapshot") if isinstance(payload, dict) else None
        meta = snapshot.get("entry_meta") if isinstance(snapshot, dict) else None
        liquidity = meta.get("liquidity") if isinstance(meta, dict) else None
        if not isinstance(liquidity, dict):
            continue
        stamped += 1
        basis = str(liquidity.get("adv_basis") or "미기록")
        bases[_ADV_BASIS_LABELS.get(basis, basis)] = (
            bases.get(_ADV_BASIS_LABELS.get(basis, basis), 0) + 1
        )
        pct = liquidity.get("participation_pct")
        if not isinstance(pct, (int, float)) or isinstance(pct, bool) or pct != pct:
            unmeasured += 1  # NaN 은 JSON 왕복에서 null 로도 온다 — 둘 다 "재지 못함"
        if "participation" in str(liquidity.get("capped_by") or ""):
            capped += 1
    if entries == 0:
        return AuditItem(
            "participation_cap_applied", "주문 크기 유동성 상한",
            STATUS_INSUFFICIENT, "진입 0건", threshold,
            "그 세션에 진입이 한 건도 없었습니다.", read.source,
        )
    value = (
        f"진입 {entries}건 · 근거 기록 {stamped}건 · 상한 적용 {capped}건 · "
        f"비율 미측정 {unmeasured}건"
        + (f" · 분모 출처 {_fmt_counts(bases)}" if bases else "")
    )
    if stamped < entries:
        return AuditItem(
            "participation_cap_applied", "주문 크기 유동성 상한",
            STATUS_FAIL, value, threshold,
            "유동성 근거 없이 들어간 진입이 있습니다 — 그 주문이 하루 거래대금을 얼마나 "
            "차지했는지 사후에 확인할 수 없습니다.",
            read.source,
        )
    if unmeasured == entries:
        return AuditItem(
            "participation_cap_applied", "주문 크기 유동성 상한",
            STATUS_FAIL, value, threshold,
            "모든 진입에서 하루 거래대금을 구하지 못해 상한 자체가 적용되지 않았습니다.",
            read.source,
        )
    return AuditItem(
        "participation_cap_applied", "주문 크기 유동성 상한",
        STATUS_PASS, value, threshold,
        "진입마다 하루 거래대금 대비 비율과 그 분모의 출처가 함께 남았습니다.", read.source,
    )


def _kr_fill_events(ledger_partition_dir: Path, session_date: str) -> AuditItem:
    path = _dated(ledger_partition_dir, "trade_events", session_date)
    read = _read_jsonl(path)
    threshold = "체결마다 어떤 체결 모델로 계산했는지가 함께 남는다"
    if read.missing or not read.rows:
        return AuditItem(
            "fill_exit_events", "체결·청산 기록",
            STATUS_INSUFFICIENT, "체결 0건 · 청산 0건", threshold,
            read.reason or "그 세션에 체결도 청산도 없었습니다.", read.source,
        )
    fills = 0
    exits = 0
    stamped = 0
    for row in read.rows:
        event_type = str(row.get("event_type") or "")
        if event_type == "FILL":
            fills += 1
            payload = row.get("payload")
            revision = payload.get("fill_model_revision") if isinstance(payload, dict) else None
            if isinstance(revision, str) and revision.strip():
                stamped += 1
        elif event_type == "EXIT":
            exits += 1
    value = f"체결 {fills}건 · 청산 {exits}건 · 체결 모델 각인 {stamped}/{fills}건"
    if fills == 0:
        return AuditItem(
            "fill_exit_events", "체결·청산 기록",
            STATUS_INSUFFICIENT, value, threshold,
            "그 세션에 체결이 없어 체결 품질을 잴 수 없습니다.", read.source,
        )
    if stamped < fills:
        return AuditItem(
            "fill_exit_events", "체결·청산 기록",
            STATUS_FAIL, value, threshold,
            "체결 모델 각인이 빠진 체결이 있습니다 — 그 체결의 성과는 나중에 재현할 수 없습니다.",
            read.source,
        )
    return AuditItem(
        "fill_exit_events", "체결·청산 기록",
        STATUS_PASS, value, threshold,
        "체결 전건이 계산 근거와 함께 기록됐습니다.", read.source,
    )


# --------------------------------------------------------------------------- #
# US 항목 (us_trade 를 import 하지 않고 JSON·로그 판독만 한다)
# --------------------------------------------------------------------------- #
def _us_plan_registration(
    us_state_dir: Path, us_observe_dir: Path, session_date: str
) -> AuditItem:
    """전일 종가 스캔이 만든 계획이 **다음 정규장에 등록**됐는가(W1-fix 의 재발 신호)."""
    book_path = us_state_dir / "us_shadow_book.json"
    candidates_dir = us_observe_dir / "candidates"
    threshold = "대상 세션 후보 파일이 있으면 그 세션 계획이 1건 이상 등록된다"
    try:
        files = sorted(candidates_dir.glob("US_*.json"))
    except OSError:
        files = []
    matched: Path | None = None
    planned = 0
    for file in reversed(files):
        payload, _missing, _reason = _read_json(file)
        if not isinstance(payload, dict):
            continue
        if str(payload.get("trading_date") or "") != session_date:
            continue
        matched = file
        items = payload.get("candidates")
        planned = len(items) if isinstance(items, list) else 0
        break
    source = f"{matched or candidates_dir} · {book_path}"
    if matched is None:
        return AuditItem(
            "us_plan_registration", "미장 계획 등록",
            STATUS_INSUFFICIENT, "대상 세션 후보 파일 없음", threshold,
            "그 세션을 대상으로 만든 미장 후보 파일이 없습니다.", source,
        )
    doc, missing, read_reason = _read_json(book_path)
    if not isinstance(doc, dict):
        return AuditItem(
            "us_plan_registration", "미장 계획 등록",
            STATUS_INSUFFICIENT, f"후보 {planned}종목 · 장부 판독 실패", threshold,
            read_reason or ("미장 장부가 아직 없습니다." if missing else "미장 장부를 문서로 읽지 못했습니다."),
            source,
        )
    pending = doc.get("pending")
    pending_rows = [row for row in pending if isinstance(row, dict)] if isinstance(pending, list) else []
    registered = sum(1 for row in pending_rows if str(row.get("trading_date") or "") == session_date)
    positions = doc.get("positions")
    entered = 0
    if isinstance(positions, dict):
        entered = sum(
            1
            for row in positions.values()
            if isinstance(row, dict) and str(row.get("entry_trading_date") or "") == session_date
        )
    value = f"후보 {planned}종목 · 대기 계획 {registered}건 · 진입 {entered}건"
    if registered + entered == 0:
        return AuditItem(
            "us_plan_registration", "미장 계획 등록",
            STATUS_FAIL, value, threshold,
            "그 세션 후보는 있는데 계획이 하나도 등록되지 않았습니다 — 스캔과 정규장 사이에서 끊겼습니다.",
            source,
        )
    return AuditItem(
        "us_plan_registration", "미장 계획 등록",
        STATUS_PASS, value, threshold,
        "전일 스캔 후보가 그 세션 계획으로 이어졌습니다.", source,
    )


def _us_session_lines(runner_log_path: Path | None, session_date: str) -> list[str]:
    """그 세션의 미장 러너 요약 줄. 로그 부재·판독 실패는 빈 목록(사유는 호출부가 만든다).

    **레거시 폴백 전용**(DK-19): 체결 게이트 거절은 이제 durable ``entry_deny.v1``
    (stage=``FILL_GATE``)에 남으므로 현행 세션은 원장을 센다. 이 함수는 그 배선 **이전** 세션을
    나중에 감사할 때만 쓰인다 — 그때는 원장 파티션 자체가 없고 증거가 러너 stdout 뿐이다.
    """
    if runner_log_path is None:
        return []
    prefix = f"{_US_TICK_PREFIX}{session_date} "
    try:
        with runner_log_path.open("r", encoding="utf-8", errors="replace") as handle:
            return [line for line in handle if line.startswith(prefix)]
    except (OSError, ValueError):
        return []


def _us_fill_gate_counts(
    us_ledger_partition_dir: Path, runner_log_path: Path | None, session_date: str
) -> tuple[int, int, str]:
    """그 세션 체결 게이트 발동 수 ``(ATR 하한, 실현 cost/R, 출처)``.

    **권위 = durable 원장**(``entry_deny-<date>.jsonl`` · ``features.stage == "FILL_GATE"``).
    구 구현은 러너 stdout 줄의 토큰을 셌는데, 그 로그는 회전·삭제되면 사라져 "그 세션에 몇 번
    막았나"의 증거가 통째로 없어졌다(관측물이 durable 하지 않았던 결함).

    원장 파티션이 **부재**할 때만 러너 로그로 폴백한다 — 그 배선 이전 세션을 뒤늦게 감사하는
    경우이고, 이후 세션은 게이트가 발동했으면 파티션이 반드시 존재한다. 두 출처를 합산하지
    않는다(같은 사건을 두 번 세는 이원화 금지).
    """
    deny_path = _dated(us_ledger_partition_dir, "entry_deny", session_date)
    read = _read_jsonl(deny_path)
    if not read.missing:
        atr = cost = 0
        for row in read.rows:
            features = row.get("features")
            if not isinstance(features, dict) or features.get("stage") != "FILL_GATE":
                continue
            reason = str(row.get("reason") or "")
            if reason == _US_ATR_GATE_TOKEN:
                atr += 1
            elif reason == _US_COST_GATE_TOKEN:
                cost += 1
        return atr, cost, str(deny_path)
    lines = _us_session_lines(runner_log_path, session_date)
    atr = sum(line.count(_US_ATR_GATE_TOKEN) for line in lines)
    cost = sum(line.count(_US_COST_GATE_TOKEN) for line in lines)
    return atr, cost, (f"{runner_log_path}" if runner_log_path else str(deny_path))


def _us_atr_fill_gate(
    us_state_dir: Path,
    us_ledger_partition_dir: Path,
    runner_log_path: Path | None,
    session_date: str,
) -> AuditItem:
    """체결 시점 변동성 하한이 계획에 실제로 걸려 있는가 + 그 세션에 몇 번 막았는가(W2-2)."""
    book_path = us_state_dir / "us_shadow_book.json"
    threshold = "대기 계획에 변동성 손절 하한이 실려 있다"
    doc, missing, read_reason = _read_json(book_path)
    fired, cost_fired, gate_source = _us_fill_gate_counts(
        us_ledger_partition_dir, runner_log_path, session_date,
    )
    source = f"{book_path} · {gate_source}"
    if not isinstance(doc, dict):
        return AuditItem(
            "us_fill_atr_gate", "미장 체결 변동성 게이트",
            STATUS_INSUFFICIENT, f"게이트 발동 {fired}건 · 비용 기준 거절 {cost_fired}건", threshold,
            read_reason or ("미장 장부가 아직 없습니다." if missing else "미장 장부를 문서로 읽지 못했습니다."),
            source,
        )
    pending = doc.get("pending")
    rows = [row for row in pending if isinstance(row, dict)] if isinstance(pending, list) else []
    total = len(rows)
    floored = sum(
        1
        for row in rows
        if isinstance(row.get("plan_stop_atr_floor"), (int, float))
        and not isinstance(row.get("plan_stop_atr_floor"), bool)
        and math.isfinite(float(row["plan_stop_atr_floor"]))
        and float(row["plan_stop_atr_floor"]) > 0.0
    )
    value = (
        f"대기 계획 {total}건 · 하한 적용 {floored}건 · 세션 발동 {fired}건 "
        f"· 비용 기준 거절 {cost_fired}건"
    )
    if total == 0:
        return AuditItem(
            "us_fill_atr_gate", "미장 체결 변동성 게이트",
            STATUS_INSUFFICIENT, value, threshold,
            "대기 중인 계획이 없어 하한 적용 여부를 잴 수 없습니다.", source,
        )
    if floored == 0:
        return AuditItem(
            "us_fill_atr_gate", "미장 체결 변동성 게이트",
            STATUS_FAIL, value, threshold,
            "대기 계획 전건에 변동성 손절 하한이 없습니다 — 손절 바로 위 체결을 막을 장치가 꺼져 있습니다.",
            source,
        )
    return AuditItem(
        "us_fill_atr_gate", "미장 체결 변동성 게이트",
        STATUS_PASS, value, threshold,
        "대기 계획에 변동성 손절 하한이 실려 있습니다.", source,
    )


def _us_core_rebalance(us_ledger_partition_dir: Path, session_date: str) -> AuditItem:
    path = us_ledger_partition_dir / "us_core_status.json"
    threshold = "장투 레인이 그 세션을 평가하고 결과를 남긴다"
    doc, missing, read_reason = _read_json(path)
    if not isinstance(doc, dict):
        return AuditItem(
            "us_core_rebalance", "미장 장투 레인",
            STATUS_INSUFFICIENT, "실행 기록 없음", threshold,
            read_reason or ("실행 기록이 아직 없습니다." if missing else "실행 기록을 문서로 읽지 못했습니다."),
            str(path),
        )
    recorded_date = str(doc.get("trading_date") or "")
    status = str(doc.get("status") or "미상")
    fills = doc.get("fills")
    fill_count = len(fills) if isinstance(fills, list) else 0
    holdings = doc.get("holdings")
    holding_count = len(holdings) if isinstance(holdings, (list, dict)) else 0
    value = (
        f"기록 세션 {recorded_date or '미상'} · 판정 {status} "
        f"· 체결 {fill_count}건 · 보유 {holding_count}종목"
    )
    if recorded_date != session_date:
        return AuditItem(
            "us_core_rebalance", "미장 장투 레인",
            STATUS_FAIL, value, threshold,
            "장투 레인이 그 세션을 평가하지 않았습니다 — 마지막 기록이 다른 날짜입니다.",
            str(path),
        )
    alert = doc.get("alert")
    if isinstance(alert, dict) and alert:
        return AuditItem(
            "us_core_rebalance", "미장 장투 레인",
            STATUS_FAIL, value, threshold,
            "장투 레인이 사람 개입을 기다리는 상태로 멈춰 있습니다 — "
            + str(alert.get("reason") or "사유 미기록"),
            str(path),
        )
    return AuditItem(
        "us_core_rebalance", "미장 장투 레인",
        STATUS_PASS, value, threshold,
        "장투 레인이 그 세션을 평가했습니다.", str(path),
    )


def _us_breadth(us_state_dir: Path, session_date: str) -> AuditItem:
    path = us_state_dir / "us_breadth_daily.json"
    threshold = "그 세션의 미장 내부지표 한 줄과 그 출처가 기록된다"
    doc, missing, read_reason = _read_json(path)
    if not isinstance(doc, dict):
        return AuditItem(
            "us_breadth_provenance", "미장 시장 내부지표",
            STATUS_INSUFFICIENT, "원장 없음", threshold,
            read_reason or ("원장이 아직 없습니다." if missing else "원장을 문서로 읽지 못했습니다."),
            str(path),
        )
    sessions = doc.get("sessions")
    row = None
    if isinstance(sessions, dict):
        for key in (session_date, session_date.replace("-", "")):
            candidate = sessions.get(key)
            if isinstance(candidate, dict) and candidate:
                row = candidate
                break
    if row is None:
        return AuditItem(
            "us_breadth_provenance", "미장 시장 내부지표",
            STATUS_FAIL, "그 세션 기록 없음", threshold,
            "원장은 있는데 그 세션 줄이 없습니다 — 미장 시장 폭 판단이 그날 근거 없이 돌았습니다.",
            str(path),
        )
    provenance = str(row.get("panel_source") or "")
    value = f"지표 {len(row)}개 · 출처 {provenance or '미상'}"
    if not provenance:
        return AuditItem(
            "us_breadth_provenance", "미장 시장 내부지표",
            STATUS_FAIL, value, threshold,
            "그 세션 줄에 어떤 자료로 계산했는지가 없습니다 — 값을 검증할 수 없습니다.",
            str(path),
        )
    return AuditItem(
        "us_breadth_provenance", "미장 시장 내부지표",
        STATUS_PASS, value, threshold,
        "그 세션의 미장 시장 폭 지표가 출처와 함께 기록됐습니다.", str(path),
    )


# --------------------------------------------------------------------------- #
# 진입점
# --------------------------------------------------------------------------- #
def audit_kr_session(
    *,
    session_date: str,
    generated_at_utc: str,
    state_dir: Path,
    observe_dir: Path,
    ledger_partition_dir: Path,
    is_trading_day: bool | None,
) -> SessionAuditReport:
    """국장 한 세션의 감사 리포트.

    ``ledger_partition_dir`` = 이미 해소된 모드 파티션(예: ``data/ledger/counterfactual``) —
    계층 루트를 이 함수가 다시 풀지 않는다(진입 거부 원장 헬퍼와 동형 규약).
    ``is_trading_day`` 가 ``None``(캘린더 미상)이면 감사를 만들지 않는다 — 휴장을 개장으로
    오판해 "기록 0건 = 결함"이라 외치는 것을 구조로 막는다.
    """
    if is_trading_day is not True:
        return SessionAuditReport(
            "KR", session_date, generated_at_utc,
            SESSION_NON_TRADING if is_trading_day is False else SESSION_CALENDAR_UNKNOWN,
            (),
        )
    day = date.fromisoformat(session_date)
    window_start = datetime.combine(day, KR_CONTINUOUS_OPEN, tzinfo=KST).astimezone(UTC)
    window_end = datetime.combine(day, KR_CONTINUOUS_CLOSE, tzinfo=KST).astimezone(UTC)
    items = (
        _kr_premarket_abort(
            ledger_partition_dir, session_date, session_open_utc=window_start
        ),
        _deny_mix(
            _dated(ledger_partition_dir, "entry_deny", session_date),
            "entry_deny_stage_mix", "진입 거부 분포",
        ),
        _kr_queue_join(state_dir, ledger_partition_dir, session_date),
        _kr_bar_integrity(observe_dir, session_date),
        _kr_structure_stop(observe_dir, session_date),
        _kr_short_balance(state_dir, observe_dir, session_date),
        _kr_breadth(state_dir, session_date),
        _runner_liveness(
            ledger_partition_dir, observe_dir,
            item_id="runner_liveness", title="장중 봇 생존",
            window_start=window_start, window_end=window_end,
        ),
        _kr_fill_events(ledger_partition_dir, session_date),
        _kr_participation_cap(ledger_partition_dir, session_date),
    )
    return SessionAuditReport("KR", session_date, generated_at_utc, SESSION_TRADING, items)


def audit_us_session(
    *,
    session_date: str,
    generated_at_utc: str,
    us_state_dir: Path,
    us_observe_dir: Path,
    us_ledger_partition_dir: Path,
    kr_ledger_partition_dir: Path,
    kr_observe_dir: Path,
    runner_log_path: Path | None,
    is_trading_day: bool | None,
    early_close: bool = False,
) -> SessionAuditReport:
    """미장 한 세션의 감사 리포트.

    심박은 **국장 파티션**에서 읽는다 — 미장 반사실 레인은 같은 러너 프로세스의 스레드라
    프로세스 생존 기록이 한 자리(국장 파티션의 availability 체크포인트)에만 있다. 미장 전용
    심박 파일을 새로 만들면 같은 사실의 두 번째 출처가 생긴다.
    """
    if is_trading_day is not True:
        return SessionAuditReport(
            "US", session_date, generated_at_utc,
            SESSION_NON_TRADING if is_trading_day is False else SESSION_CALENDAR_UNKNOWN,
            (),
        )
    day = date.fromisoformat(session_date)
    close_time = US_EARLY_CLOSE if early_close else US_REGULAR_CLOSE
    window_start = datetime.combine(day, US_REGULAR_OPEN, tzinfo=ET).astimezone(UTC)
    window_end = datetime.combine(day, close_time, tzinfo=ET).astimezone(UTC)
    items = (
        _us_plan_registration(us_state_dir, us_observe_dir, session_date),
        _us_atr_fill_gate(
            us_state_dir, us_ledger_partition_dir, runner_log_path, session_date,
        ),
        _us_core_rebalance(us_ledger_partition_dir, session_date),
        _us_breadth(us_state_dir, session_date),
        _deny_mix(
            _dated(us_ledger_partition_dir, "entry_deny", session_date),
            "us_entry_deny_stage_mix", "미장 진입 거부 분포",
        ),
        _runner_liveness(
            kr_ledger_partition_dir, kr_observe_dir,
            item_id="us_runner_regular_exposure", title="미장 정규장 봇 노출",
            window_start=window_start, window_end=window_end,
        ),
    )
    return SessionAuditReport("US", session_date, generated_at_utc, SESSION_TRADING, items)


def previous_us_session(day: date, *, calendar: Any, lookback_days: int = 10) -> date | None:
    """``day`` 직전(당일 포함 안 함)의 미장 거래일. 캘린더가 답을 못 주면 None(날조 금지)."""
    cursor = day - timedelta(days=1)
    for _ in range(lookback_days):
        if calendar.is_trading_day(cursor):
            return cursor
        cursor -= timedelta(days=1)
    return None


__all__ = [
    "BAR_INTEGRITY_MAX_DEFECT_RATE",
    "DENY_CONCENTRATION_MIN_ROWS",
    "HEARTBEAT_MAX_GAP_SEC",
    "JOIN_MIN_RATE",
    "PREMARKET_ABORT_MAX",
    "SCHEMA_VERSION",
    "SESSION_CALENDAR_UNKNOWN",
    "SESSION_NON_TRADING",
    "SESSION_TRADING",
    "STATUS_FAIL",
    "STATUS_INSUFFICIENT",
    "STATUS_PASS",
    "AuditItem",
    "SessionAuditReport",
    "audit_kr_session",
    "audit_us_session",
    "previous_us_session",
]
