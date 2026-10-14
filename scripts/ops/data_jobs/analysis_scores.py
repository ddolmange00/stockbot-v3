#!/usr/bin/env python3
"""지평 점수 · 슬리브 · 지표 평가 · 재무 비교의 Parquet 저장 생산자.

    python scripts/ops/data_jobs/analysis_scores.py [--markets KR,US] [--data-root data] [--force]

왜: legacy `/api/stock/analysis` 는 요청 때마다 Python 으로 두 블록을 계산해 붙였다
(`stockbot/analysis/analyze_symbol.py::build_full_analysis_view`):

* ``horizon_decision_scores`` = `stockbot.analysis.horizon_scoring.build_horizon_decision_scores(
  analysis, decision_cutoff=analysis.pit_cutoff)` — 단타·스윙·중장기 세 지평의 독립 연구 점수
  (합산 없음, authority ``RESEARCH_ONLY_THEORY_PRIOR_NOT_EXECUTION``).
* ``investment_sleeves`` = `stockbot.strategies.ranking.investment_sleeves.classify_investment_sleeves(
  analysis, decision_cutoff=analysis.pit_cutoff)` — 관찰 전용(``WATCH_ONLY``) 분류, 관측 신호
  ``observed_signals`` · 반대 근거 ``counter_evidence`` · 빠진 능력 ``missing_capabilities``.
* ``metric_evaluations`` = `stockbot.analysis.metric_evaluations.evaluate(analysis, peers)` — 핵심 수치(PER·PBR·
  ROA·마진·부채 …)의 같은 섹터 동료 대비 백분위·위치·판정과 자기 연간 이력 대비(`metric_evaluations.v1`, 규칙
  판본 ``rule_version``). 동료 = 같은 시장의 모든 저장 정본이라 한 번에 모두 읽어 요약한 뒤 종목마다 판정한다.
  데스크 종목분석 요약의 "좋은가 나쁜가"는 이 블록만 옮긴다(화면이 판정을 만들지 않는다).
* ``financial_comparison`` = 전체 재무 입력의 네 회계분기·TTM·동일 기간 현금전환 연구 계산.
  원입력과 별도 정책 지문을 보존하며 점수 공식·가중치·매매 자격은 바꾸지 않는다.

Rust 표면은 계산하지 않는다(§19) — 그래서 **같은 함수, 같은 인자**(`context` 없음, 기준 시각 = 분석
``pit_cutoff``)로 계산한 결과를 저장한다. 계산 함수는 순수(시계·네트워크·쓰기 0)이고
퇴역·울타리 모듈에 기대지 않는다.

출력 = 분석 lake ``<data-root>/lake/analysis/analysis_scores``(`analysis_scores.v1`, 종목당 1행 — 문서
``company_analysis_scores.v1`` 원문, 현재 조회는 교체하되 이전/신규 문서를 같은 열 구조의
``analysis_scores_history`` Parquet에 먼저 불변 보존) — 입력 판본(``analysis_id`` · ``revision`` · ``pit_cutoff`` · 정본 파일 sha256)과 공식 판본(두 모듈
소스 sha256)을 같이 싣는다. 입력 정본은 분석 lake(``<data-root>/lake/analysis/analysis_deep``, 종목마다 현재
분석)의 문서를 **1단 위에 겹친 것**이다(``stockcore.analysis_merged`` = Rust ``read::merge_deep`` — 데스크가 보이는
바로 그 문서, 리드 6e 2026-10-14: 밸류에이션 수치의 생산자는 1단 하나라 PER·PBR 판정·슬리브·지평 점수도 1단
밸류에이션으로 계산한다. 1단에 없는 종목은 밸류에이션 없는 문서). 그래서 점수 문서의 ``analysis_id`` 는 겹친 문서의
것(1단이 더 새 가격·재무를 대면 ``<심층>+universe:…``)이고, ``file_sha256`` 은 **저장된 심층 문서 바이트**의 sha256
(데스크 ``_source_document_sha256`` 과 같은 지문 — 재무 비교가 원문을 확인한다), ``document_sha256`` 은 채점한 겹친
문서의 sha256 이다. 판본이 둘 다 같고 두 지문과 판정 블록 요약(``metric_evaluations.digest`` — 동료 값이 바뀌면
달라진다)도 같으면 다시 쓰지 않는다(멱등). 정본이나 그 종목의 1단 행을 읽지 못하면 그 종목만
건너뛰고 사유를 로그에 남긴다(종료 3).

권장 일정: 분석 정본이 갱신되는 주기를 따라 30분마다(두 시장 공통 — 파일이 바뀐 종목만 계산).

입력 열쇠(메모리 인벤토리 #7 1단계, 2026-10-14): 판정은 같은 시장 정본 **전부**에 기대므로(동료 백분위) 바뀐 종목만
다시 계산하면 결과가 달라질 수 있다. 대신 시장마다 입력 열쇠 = 분석 lake ``analysis_deep`` 버킷마다 커밋 세대 +
1단 스냅숏 열쇠(날짜·세대, ``stockcore.analysis_stage1_key``) + 공식 판본 둘을 ``<data-root>/state/analysis_scores/<M>.batch_key.json`` 에 남기고, 다음 배치의 열쇠가 같으면
그 시장을 읽지 않고 건너뛴다(같은 입력 → 같은 문서). 열쇠는 문서를 읽기 **전에** 잡는다 — 실행 중에 쓰인 정본은
세대를 바꿔 다음 배치가 다시 계산한다. 직전 배치의 실패 수는 열쇠와 함께 남겨 건너뛸 때도 종료 3을 유지한다.
``--force`` 는 열쇠를 보지 않는다.

버킷 읽기(메모리 인벤토리 #8, 2026-10-14): 배치는 시장 정본을 한꺼번에 들지 않는다. 분석 lake 의 종목 버킷
(``analysis_lake.deep_buckets()``, 점수 문서도 같은 버킷)을 하나씩 두 번 걷는다 — 1차는 버킷마다 1단 위에 겹친 정본을
읽어 판정용 요약(동료)만 남기고, 2차는 버킷마다 다시 읽어 그 버킷의 저장 점수 문서와 견주어 채점하고 그 버킷을
커밋한다. 동료는 같은 시장 정본 전부의 요약이라 판정은 한 번에 읽은 것과 같다(``evaluate`` 는 표본의 순서에 기대지
않는다 — 그래도 종목 순으로 둔다). 손에 드는 문서는 한 버킷치다. 두 패스의 모든 겹치기는 같은 1단 스냅숏이어야
한다: 입력 열쇠의 1단 열쇠(열쇠가 없으면 첫 버킷의 것)와 다르면 그 시장은 이번 배치에서 실패로 세고 열쇠를 남기지
않는다(이미 커밋한 버킷은 그대로, 다음 배치가 새 1단으로 다시 계산). 1차와 2차 사이에 쓰인 정본은 2차에서 새 문서로
채점되고, 그 동료들은 옛 요약으로 판정된다 — 세대가 바뀌었으니 다음 배치가 다시 계산한다(한 번에 읽을 때 버킷 사이에
쓰인 정본과 같은 수렴 규칙). 쓰기는 버킷마다 한 번이라 중간 버킷의 쓰기가 실패하면 앞 버킷들은 이미 커밋돼 있다
(버킷마다 원자적 · 다음 실행은 멱등) — 종료 코드는 그대로 쓰기 실패.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sys
from datetime import UTC, datetime
from pathlib import Path
from typing import Any, NamedTuple

sys.path.insert(0, str(Path(__file__).resolve().parent))
import _refdata as rd

JOB = "analysis_scores"
SCHEMA = "company_analysis_scores.v1"
FORMULA_FILES = (
    rd.REPO / "stockbot" / "analysis" / "horizon_scoring.py",
    rd.REPO / "stockbot" / "analysis" / "filing_intelligence.py",
    rd.REPO / "stockbot" / "strategies" / "ranking" / "investment_sleeves.py",
    rd.REPO / "stockbot" / "analysis" / "metric_evaluations.py",
)
FORMULA = {
    "horizon_decision_scores": "stockbot.analysis.horizon_scoring.build_horizon_decision_scores(analysis, decision_cutoff=pit_cutoff)",
    "investment_sleeves": "stockbot.strategies.ranking.investment_sleeves.classify_investment_sleeves(analysis, decision_cutoff=pit_cutoff)",
    "metric_evaluations": "stockbot.analysis.metric_evaluations.evaluate(analysis, peers=같은 시장 저장 정본 전부)",
    "same_as": "stockbot.analysis.analyze_symbol.build_full_analysis_view — legacy /api/stock/analysis 가 요청 때 계산하던 것과 같은 함수·인자(context 없음)",
}


def financial_comparison_revision() -> str:
    """The research calculation has its own policy fingerprint; score weights stay unchanged."""
    path = rd.REPO / "stockbot" / "analysis" / "financial_comparison.py"
    return hashlib.sha256(path.read_bytes()).hexdigest()


def formula_revision() -> str:
    digest = hashlib.sha256()
    for path in FORMULA_FILES:
        digest.update(path.name.encode())
        digest.update(path.read_bytes())
    return digest.hexdigest()[:16]


def evaluate_metrics(raw: bytes, peers: list[Any] | None = None) -> dict[str, Any]:
    """정본 바이트 → 판정 블록. ``peers`` = 같은 시장 정본 요약(`metric_evaluations.summarize`) — None 이면 이
    정본 하나만(동료 비교는 표본 부족 사유로 NOT_READY)."""
    from stockbot.analysis.metric_evaluations import evaluate, summarize

    doc = json.loads(raw.decode("utf-8"))
    return evaluate(doc, peers if peers is not None else [summarize(doc)])


def score_document(
    raw: bytes,
    now: datetime,
    revision: str,
    evaluations: dict[str, Any] | None = None,
    *,
    source_sha256: str | None = None,
) -> dict[str, Any]:
    """정본 바이트 → 저장 문서. 계약 위반은 `CompanyAnalysisContractError`(호출자가 사유로).

    ``evaluations`` = 이미 계산한 판정 블록(없으면 이 정본 하나로 계산). ``source_sha256`` = 저장된 심층
    문서 바이트의 sha256(``raw`` 가 1단 위에 겹친 문서일 때 — 없으면 ``raw`` 자신의 것)."""
    from stockbot.analysis.financial_comparison import build_financial_comparison
    from stockbot.analysis.horizon_scoring import build_horizon_decision_scores
    from stockbot.shared.contracts.company_analysis import parse_company_analysis
    from stockbot.strategies.ranking.investment_sleeves import classify_investment_sleeves

    analysis = parse_company_analysis(json.loads(raw.decode("utf-8")))
    cutoff = analysis.pit_cutoff
    return {
        "schema": SCHEMA,
        "market": analysis.identity.market,
        "symbol": analysis.identity.symbol,
        "generated_at_utc": rd.utc_iso(now),
        "analysis": {
            "analysis_id": analysis.analysis_id,
            "revision": analysis.revision,
            "evidence_set_id": analysis.evidence.evidence_set_id,
            "pit_cutoff": cutoff,
            "file_sha256": source_sha256 or hashlib.sha256(raw).hexdigest(),
            "document_sha256": hashlib.sha256(raw).hexdigest(),
        },
        "decision_cutoff": cutoff,
        "formula": FORMULA,
        "formula_revision": revision,
        "financial_comparison_revision": financial_comparison_revision(),
        "financial_comparison": build_financial_comparison(analysis),
        "horizon_decision_scores": build_horizon_decision_scores(analysis, decision_cutoff=cutoff),
        "investment_sleeves": [
            item.to_dict() for item in classify_investment_sleeves(analysis, decision_cutoff=cutoff)
        ],
        "metric_evaluations": evaluations if evaluations is not None else evaluate_metrics(raw),
    }


class Stored(NamedTuple):
    """저장 정본 하나(모듈 설명 '입력 정본')."""

    #: ``<M>_<S>.json`` — 출력 이름.
    name: str
    #: 채점하는 문서 = 1단 위에 겹친 문서 바이트. ``None`` = 그 종목의 1단 행을 읽지 못함(``why``).
    raw: bytes | None
    #: 저장된 심층 문서 바이트의 sha256(점수 문서 ``file_sha256``).
    source_sha256: str
    #: ``raw`` 가 없는 사유.
    why: str | None = None


def merged_analyses(lake: Path, market: str, texts: list[tuple[str, str]]) -> tuple[str | None, list[Stored]]:
    """``texts`` = ``(종목, 저장 원문)`` 을 1단 위에 겹친 :class:`Stored` 들과 그때 쓴 1단 열쇠."""
    from stockbot.shared import analysis_lake

    sha = {symbol: hashlib.sha256(text.encode("utf-8")).hexdigest() for symbol, text in texts}
    used, rows = analysis_lake.merged_texts(lake, market, texts)
    return used, [
        Stored(f"{market}_{symbol}.json", None if text is None else text.encode("utf-8"), sha[symbol], why)
        for symbol, text, why in rows
    ]


def stored_analyses(data_root: Path, market: str) -> list[Stored]:
    """분석 lake 에 저장된 그 시장 종목마다 현재 분석을 1단 위에 겹친 것(종목 순)."""
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    lake = analysis_lake_dir(data_root / "observe")
    return merged_analyses(lake, market, analysis_lake.deep_texts(lake, market))[1]


def summary_of(raw: bytes | None) -> Any | None:
    """정본 하나의 판정용 요약 — JSON 객체가 아니거나 문서가 없으면 ``None``."""
    from stockbot.analysis.metric_evaluations import summarize

    if raw is None:
        return None
    try:
        doc = json.loads(raw.decode("utf-8"))
    except ValueError:
        return None
    return summarize(doc) if isinstance(doc, dict) else None


def market_peers(items: list[Stored]) -> list[Any]:
    """같은 시장 정본 전부의 판정용 요약(JSON 이 아니거나 겹치지 못한 문서는 비교군에서 빠진다 — 그 종목 자신의
    실패는 본 루프가 사유로 남긴다)."""
    return [summary for summary in (summary_of(item.raw) for item in items) if summary is not None]


class StageMoved(RuntimeError):
    """1단이 배치가 시장을 읽는 동안 새 스냅숏을 커밋했다(모듈 설명 '버킷 읽기')."""


#: 입력 열쇠가 없는 배치 — 첫 버킷의 1단 열쇠를 기준으로 삼는다.
_FIRST = object()


def same_stage1(expected: Any, used: str | None) -> str | None:
    """이 배치의 1단 열쇠 — ``expected`` 가 :data:`_FIRST` 면 ``used``, 아니면 ``used`` 가 같아야 한다."""
    if expected is _FIRST:
        return used
    if used != expected:
        raise StageMoved(f"1단 스냅숏이 읽는 동안 바뀜({expected} → {used})")
    return expected


def merged_bucket(lake: Path, market: str, bucket: int) -> tuple[str | None, list[Stored]]:
    """한 버킷에 저장된 정본을 1단 위에 겹친 :class:`Stored` 들(종목 순)과 그때 쓴 1단 열쇠."""
    from stockbot.shared import analysis_lake

    return merged_analyses(lake, market, analysis_lake.deep_texts(lake, market, bucket=bucket))


def bucket_summaries(lake: Path, market: str, expected: Any) -> tuple[str | None, dict[str, Any | None]]:
    """시장 정본을 버킷 하나씩 걸어 판정용 요약만 남긴다 — ``(1단 열쇠, {종목: 요약, 겹치지 못했거나 JSON 객체가
    아니면 None})``. ``expected`` 는 :func:`same_stage1` 의 기준(:data:`_FIRST` = 첫 버킷의 것), 1단이 바뀌면
    :class:`StageMoved`."""
    from stockbot.shared import analysis_lake

    stage1: Any = expected
    held: dict[str, Any | None] = {}
    for bucket in range(analysis_lake.deep_buckets()):
        used, items = merged_bucket(lake, market, bucket)
        stage1 = same_stage1(stage1, used)
        for item in items:
            held[item.name.removeprefix(f"{market}_").removesuffix(".json")] = summary_of(item.raw)
    return (None if stage1 is _FIRST else stage1), held


def ordered_peers(held: dict[str, Any | None]) -> list[Any]:
    """요약들을 종목 순 동료로 — 요약이 없는 정본은 비교군에서 빠진다(:func:`market_peers` 와 같이)."""
    return [held[symbol] for symbol in sorted(held) if held[symbol] is not None]


def bucket_peers(lake: Path, market: str, expected: Any) -> tuple[str | None, list[Any]]:
    """1차 패스: ``(1단 열쇠, 시장 동료 요약(종목 순))`` — :func:`market_peers` ( :func:`stored_analyses` ) 와 같은 동료를
    버킷 하나씩 읽어서(:func:`bucket_summaries`)."""
    stage1, held = bucket_summaries(lake, market, expected)
    return stage1, ordered_peers(held)


class PeerCache:
    """같은 시장 저장 정본의 판정용 요약(동료)을 프로세스 안에 둔다 — 요청형 분석 감시 루프(``analysis_requests.py``)가
    요청마다 시장 전체를 다시 읽고 요약하지 않게(2026-10-11 실측: US 649건 읽기 2.0 s + 요약 3.1 s, KR 798건 1.3 s).
    정본 문서는 들지 않는다(메모리 인벤토리 #8): 전체 읽기는 버킷 하나씩 걸어 요약만 남기고(:func:`bucket_summaries`),
    채점할 종목의 문서는 :func:`score_symbols` 가 그 종목만 읽는다.

    키 = 분석 lake ``analysis_deep`` 의 그 시장 파티션(버킷)마다 커밋 세대와 1단 스냅숏 열쇠. 세대가 하나라도 바뀌면(이
    프로세스가 방금 쓴 종목이든 30분 배치가 쓴 것이든) 앞서 읽은 시각보다 :data:`SINCE_MARGIN_NS` 앞부터 쓰인 정본만
    다시 읽어 그 요약을 바꾼다(``written_since`` — 경계를 넉넉히 잡아 한 번 더 읽는 쪽으로 틀린다). 돌려주는 동료는
    전체를 새로 읽은 것(:func:`stored_analyses` + :func:`market_peers`)과 같다. 정본이 lake 에서 빠지는 경로는 없다 —
    세대가 줄면(lake 를 다시 만든 경우) 전체를 다시 읽는다. 정본은 1단 위에 겹친 것이라 1단 스냅숏 열쇠가 바뀌면(새
    1단 실행) 모든 종목이 바뀐다 — 전체를 다시 읽는다(걷는 동안 1단이 또 바뀌면 한 번 더 걷는다).
    """

    #: 증분 다시 읽기를 앞서 읽은 시각보다 이만큼 앞부터(쓰기 시각 도장과 커밋 사이 지연을 덮는다).
    SINCE_MARGIN_NS = 600 * 1_000_000_000

    def __init__(self) -> None:
        self._held: dict[tuple[str, str], dict[str, Any]] = {}
        #: 전체 읽기 · 증분 읽기 횟수(진단·시험).
        self.full_reads = 0
        self.partial_reads = 0

    @staticmethod
    def _generations(lake: Path, market: str) -> tuple[tuple[str, int | None], ...]:
        import stockcore

        root = lake / "analysis_deep" / f"market={market}"
        names = sorted(p.name for p in root.iterdir() if p.is_dir() and p.name.startswith("bucket=")) if root.is_dir() else []
        return tuple(
            (name, stockcore.lake_current_generation(str(lake), "analysis_deep", f"market={market}/{name}"))
            for name in names
        )

    def peers(self, data_root: Path, market: str) -> tuple[str | None, list[Any]]:
        """``(1단 열쇠, 동료)`` — :func:`market_peers` ( :func:`stored_analyses` ) 와 같은 동료를, 바뀐 정본만 다시 읽어서."""
        import time

        from stockbot.shared import analysis_lake
        from stockbot.shared.paths import analysis_lake_dir

        lake = analysis_lake_dir(data_root / "observe")
        slot = (str(lake), market)
        key = self._generations(lake, market)
        stage1 = analysis_lake.stage1_key(lake, market)
        started = time.time_ns()
        held = self._held.get(slot)

        def read_all() -> dict[str, Any]:
            try:
                used, entries = bucket_summaries(lake, market, _FIRST)
            except StageMoved:  # stage 1 committed during the walk: walk once more
                used, entries = bucket_summaries(lake, market, _FIRST)
            self.full_reads += 1
            return {"key": key, "stage1": used, "read_ns": started, "entries": entries}

        now_at = dict(key)
        # A partition gone or a generation that went back: the lake was rebuilt — read it all. A new
        # stage-1 snapshot changes every merged document — read it all.
        rebuilt = held is not None and (held["stage1"] != stage1 or any(
            name not in now_at or (now_at[name] or 0) < (generation or 0) for name, generation in held["key"]
        ))
        if held is None or rebuilt:
            held = read_all()
        elif held["key"] != key:
            since = datetime.fromtimestamp((held["read_ns"] - self.SINCE_MARGIN_NS) / 1e9, tz=UTC)
            used, items = merged_analyses(
                lake, market, analysis_lake.deep_texts(lake, market, written_since=since)
            )
            if used != held["stage1"]:  # stage 1 moved between the key and the merge
                held = read_all()
            else:
                held["entries"].update(
                    {item.name.removeprefix(f"{market}_").removesuffix(".json"): summary_of(item.raw) for item in items}
                )
                held["key"] = key
                held["read_ns"] = started
                self.partial_reads += 1
        self._held[slot] = held
        return held["stage1"], ordered_peers(held["entries"])


#: The process's peer cache (the request watch loop scores one instrument per request).
PEERS = PeerCache()


class ScoreStore:
    """그 시장의 저장된 점수 문서(분석 lake ``analysis_scores``)와 이번 실행이 쓸 문서 — 쓰기는
    :meth:`flush` 한 번(버킷마다 커밋 1회). ``bucket`` = 그 버킷의 문서만(배치의 2차 패스), ``symbols`` = 그 종목들의
    문서만(요청형 채점)."""

    def __init__(
        self, data_root: Path, market: str, *, bucket: int | None = None, symbols: list[str] | None = None
    ) -> None:
        from stockbot.shared.analysis_lake import score_documents
        from stockbot.shared.paths import analysis_lake_dir

        self.market = market
        self.lake = analysis_lake_dir(data_root / "observe")
        self.stored = score_documents(self.lake, market, bucket=bucket, symbols=symbols)
        self.pending: list[str] = []

    def old(self, name: str) -> dict[str, Any] | None:
        text = self.stored.get(name.removeprefix(f"{self.market}_").removesuffix(".json"))
        try:
            doc = json.loads(text) if text is not None else None
        except ValueError:
            return None
        return doc if isinstance(doc, dict) else None

    def add(self, document: dict[str, Any]) -> None:
        from stockbot.shared.utils.atomic_json import json_document_text

        self.pending.append(json_document_text(document))

    def flush(self) -> None:
        """쓸 문서를 저장한다. 거부(계약 위반)도 쓰기 실패로 올린다."""
        if not self.pending:
            return
        from stockbot.shared.analysis_lake import store_score_documents

        report = store_score_documents(self.lake, self.market, self.pending, writer=JOB)
        if report["refused"]:
            raise RuntimeError(f"analysis lake refused {report['refused'][0]}")
        self.pending = []


def batch_key(data_root: Path, market: str, revision: str) -> dict[str, Any]:
    """이 시장 배치의 입력 열쇠(모듈 설명 '입력 열쇠') — ``analysis_deep`` 버킷마다 커밋 세대, 1단 스냅숏
    열쇠와 공식 판본 둘."""
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    lake = analysis_lake_dir(data_root / "observe")
    return {
        "deep_generations": [[name, generation] for name, generation in PeerCache._generations(lake, market)],
        "stage1": analysis_lake.stage1_key(lake, market),
        "formula_revision": revision,
        "financial_comparison_revision": financial_comparison_revision(),
    }


def batch_key_path(data_root: Path, market: str) -> Path:
    return data_root / "state" / JOB / f"{market}.batch_key.json"


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="지평 점수·슬리브 신호 저장(분석 정본마다)")
    parser.add_argument("--markets", default="KR,US")
    parser.add_argument("--data-root", default=str(rd.default_data_root()))
    parser.add_argument("--force", action="store_true", help="판본이 같아도 다시 계산")
    return parser


def main(argv: list[str] | None = None, *, now: datetime | None = None) -> int:
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    args = build_parser().parse_args(argv)
    data_root = Path(args.data_root)
    moment = now or datetime.now(UTC)
    markets = [m.strip().upper() for m in args.markets.split(",") if m.strip()]
    log = rd.JobLog(data_root, JOB, "ALL" if len(markets) > 1 else markets[0], moment)
    revision = formula_revision()
    written = skipped = failed = 0
    for market in markets:
        # The key is read before the documents: a write during the run changes it for the next batch.
        key: dict[str, Any] | None = None
        try:
            key = batch_key(data_root, market, revision)
        except Exception as exc:  # the key only saves work: without it, compute
            log(f"{market} 입력 열쇠를 읽지 못함 — 전체 계산 ({type(exc).__name__}: {str(exc)[:120]})")
        held = rd.read_json(batch_key_path(data_root, market)) if key is not None else None
        if key is not None and not args.force and isinstance(held, dict) and held.get("key") == key:
            kept = int(held.get("failed") or 0)
            log(f"{market} 입력 변화 없음 — 건너뜀 (직전 배치 {held.get('written_at_utc')}, 그때 실패 {kept})")
            failed += kept
            continue
        lake = analysis_lake_dir(data_root / "observe")
        # Pass 1 (module doc '버킷 읽기'): the market's peers, one bucket's documents at a time.
        try:
            stage1, peers = bucket_peers(lake, market, key["stage1"] if key is not None else _FIRST)
        except StageMoved as exc:
            log(f"{market} {exc} — 다음 배치에서 다시 계산")
            failed += 1
            continue
        except RuntimeError as exc:
            log(f"{market} 분석 lake 읽기 실패 — {type(exc).__name__}: {str(exc)[:200]}")
            failed += 1
            continue
        # Pass 2: each bucket again, scored against the whole market's peers and committed.
        market_failed = 0
        broken: str | None = None
        for bucket in range(analysis_lake.deep_buckets()):
            try:
                used, items = merged_bucket(lake, market, bucket)
                same_stage1(stage1, used)
                store = ScoreStore(data_root, market, bucket=bucket)
            except StageMoved as exc:
                broken = f"{exc} — 다음 배치에서 다시 계산"
                break
            except RuntimeError as exc:
                broken = f"분석 lake 읽기 실패 — {type(exc).__name__}: {str(exc)[:200]}"
                break
            for item in items:
                outcome = score_one(item, store, peers, revision, moment, force=args.force, log=log)
                written += outcome == "written"
                skipped += outcome == "skipped"
                market_failed += outcome == "failed"
            try:
                store.flush()
            except Exception as exc:
                log(f"{market} 점수 쓰기 실패 — {type(exc).__name__}: {str(exc)[:200]}")
                return rd.EXIT_WRITE
        failed += market_failed
        if broken is not None:
            # The key stays unwritten: the next batch recomputes the market.
            log(f"{market} {broken}")
            failed += 1
            continue
        if key is not None:
            path = batch_key_path(data_root, market)
            path.parent.mkdir(parents=True, exist_ok=True)
            rd.write_json(path, {"key": key, "written_at_utc": rd.utc_iso(moment), "failed": market_failed})
    log(f"done 새로 씀 {written} · 그대로 {skipped} · 실패 {failed} · 공식 판본 {revision}")
    return rd.EXIT_PARTIAL if failed else rd.EXIT_OK


def score_one(
    item: Stored,
    store: ScoreStore,
    peers: list[Any],
    revision: str,
    moment: datetime,
    *,
    force: bool,
    log: Any,
) -> str:
    """정본 하나 → 저장할 문서 하나(``store`` 에 쌓고 쓰기는 호출자의 ``flush``). ``written`` ·
    ``skipped``(판본·두 지문·판정 요약이 같음) · ``failed``(사유는 로그)."""
    name, raw = item.name, item.raw
    if raw is None:
        log(f"{name} 1단 위에 겹치지 못함 — {item.why}")
        return "failed"
    sha = hashlib.sha256(raw).hexdigest()
    old = store.old(name)
    try:
        evaluations = evaluate_metrics(raw, peers)
    except Exception as exc:
        log(f"{name} 판정 불가 — {type(exc).__name__}: {str(exc)[:160]}")
        return "failed"
    if (
        not force
        and isinstance(old, dict)
        and old.get("formula_revision") == revision
        and old.get("financial_comparison_revision") == financial_comparison_revision()
        and isinstance(old.get("financial_comparison"), dict)
        and (old.get("analysis") or {}).get("file_sha256") == item.source_sha256
        and (old.get("analysis") or {}).get("document_sha256") == sha
        and (old.get("metric_evaluations") or {}).get("digest") == evaluations["digest"]
    ):
        return "skipped"
    try:
        document = score_document(raw, moment, revision, evaluations, source_sha256=item.source_sha256)
    except Exception as exc:
        log(f"{name} 계산 불가 — {type(exc).__name__}: {str(exc)[:160]}")
        return "failed"
    if f"{document['market']}_{document['symbol']}.json" != name:
        log(f"{name} 정본 신원({document['market']}/{document['symbol']})이 저장 종목과 다름 — 건너뜀")
        return "failed"
    store.add(document)
    return "written"


def score_symbols(
    data_root: Path, market: str, symbols: list[str], *, now: datetime, log: Any
) -> dict[str, str]:
    """``symbols`` 의 정본만 다시 계산한다(요청형 분석 직후 — ``analysis_requests.py``). 동료 비교군은
    배치와 같이 같은 시장 저장 정본 전부의 요약이다(판정이 배치와 갈리지 않게) — 프로세스의 :data:`PEERS` 에서, 바뀐
    정본만 다시 읽어. 채점할 문서와 그 저장 점수 문서는 그 종목들 것만 읽는다(메모리 인벤토리 #8). 동료와 같은 1단
    스냅숏이어야 한다 — 동료를 읽은 뒤 1단이 바뀌었으면 동료를 다시 읽고, 그 사이 또 바뀌면 :class:`StageMoved`.
    종목마다 결과(``score_one``)."""
    from stockbot.shared import analysis_lake
    from stockbot.shared.paths import analysis_lake_dir

    lake = analysis_lake_dir(data_root / "observe")

    def documents() -> tuple[str | None, list[Stored]]:
        return merged_analyses(lake, market, analysis_lake.deep_texts(lake, market, symbols=symbols))

    stage1, peers = PEERS.peers(data_root, market)
    used, items = documents()
    if used != stage1:
        # Stage 1 committed after the peers were read: the cache sees the new key and reads them again.
        stage1, peers = PEERS.peers(data_root, market)
        used, items = documents()
        same_stage1(stage1, used)
    store = ScoreStore(data_root, market, symbols=symbols)
    by_name = {item.name: item for item in items}
    revision = formula_revision()
    outcome: dict[str, str] = {}
    for symbol in symbols:
        name = f"{market}_{symbol}.json"
        item = by_name.get(name)
        if item is None:
            log(f"{name} 정본 없음 — 점수 계산 건너뜀")
            outcome[symbol] = "failed"
            continue
        outcome[symbol] = score_one(item, store, peers, revision, now, force=False, log=log)
    try:
        store.flush()
    except Exception as exc:
        log(f"{market} 점수 쓰기 실패 — {type(exc).__name__}: {str(exc)[:200]}")
        outcome = {s: "write_error" if o == "written" else o for s, o in outcome.items()}
    return outcome


if __name__ == "__main__":
    raise SystemExit(main())
