"""DK-18 S7 D4 — 보유 포지션 서술 판독 글루(``/api/position_narrative`` · 재계산 0).

조립기(SSOT)는 ``trade/application/position_narrative.py``(D1)이고 **이 모듈은 그 순수 함수에
입력을 먹이기만 한다**. 새 산식·새 원장 판독·네트워크·쓰기는 0이며, 값은 이미 표면/판독층이
해소해 둔 것을 그대로 넘긴다:

==================  ====================================================================
D1 인자             이 글루가 먹이는 값
==================  ====================================================================
``position_row``    KR = 표면 스냅샷 ``positions.rows[]`` (``surface_export._shadow_position_view``)
                    US = ``us_shadow_perf_reader.state()['open_positions'][]`` ·
                    비교군 = 같은 reader 의 ``comparison[<arm>].open_positions[]``
``detail``          같은 행의 ``_position_detail``(``attach_position_details`` 가 스냅샷에 이미 붙임)
``candidate_item``  스냅샷 ``candidates.items[]`` 중 **진입 당시 identity 가 맞는 1건만**
``core_review``     ``portfolio_reader`` ``review.rows[]`` 중 같은 종목 1건
==================  ====================================================================

**후보 identity 게이트가 이 글루의 핵심**이다. 같은 종목이라는 이유로 오늘 스캔이 낸 후보 행을
붙이면 "왜 들어갔나"가 진입 당시 논지가 아니라 오늘 논지로 바뀐다(날조). 그래서 시나리오
식별자·개정판·봉 개정판이 전부 맞을 때만 붙이고, 아니면 **붙이지 않은 사실과 그 사유**를
``inputs.candidate_match`` 로 남긴다(조용히 비우지 않는다 — §3-O⑤).

서술 커버리지(``rows[].coverage`` = 실데이터로 채워진 섹션 수 / 6)는 **조립기가 세어 payload 에
담아 준다**(D1 ``PositionNarrative.coverage``) — 이 글루도 데스크도 다시 세지 않는다(같은 값을 두
경로로 계산하면 화면 안에서 갈린다). 여기서는 그 payload 를 그대로 실어 보내기만 한다.
포트폴리오 카드의 서술 커버리지 분자(``portfolio_reader`` ``narrative_health``)도 같은 값을 쓴다 —
:func:`kr_narrative_coverage` 가 이 모듈의 조립 경로(:func:`append_narrative_row`)를 그대로 태우고
``coverage`` 만 센다(S9-e). 포트폴리오 판독기는 core 리뷰의 **소유자**라 리뷰 행을 인자로 넘겨 준다:
거기서 이 클래스를 부르면 ``review_fn`` → ``portfolio.state()`` → 다시 서술로 도는 재귀가 된다.

권한 = ``ADVISORY_ONLY``. 이 모듈은 주문·편입·요청을 만들지 않고 파일을 쓰지 않는다.
"""
from __future__ import annotations

from collections.abc import Callable
from typing import Any

from stockbot.analysis.position_narrative import (
    PositionNarrativeError,
    build_position_narrative,
)

POSITION_NARRATIVE_API_SCHEMA = "position_narrative_api.v1"
AUTHORITY = "ADVISORY_ONLY"

#: 행이 어느 원장 투영에서 왔는지(fact source 와 같은 규약 — 실명만).
ROW_SOURCE_KR = "surface_snapshot.positions.rows"
ROW_SOURCE_US_MAIN = "us_shadow_perf.open_positions"
ROW_SOURCE_US_ARM = "us_shadow_perf.comparison[<arm>].open_positions"

#: 후보 identity 판정 결과 어휘. ``MATCHED`` 외에는 전부 "붙이지 않았다 + 왜"이며 값 대체는 없다.
CANDIDATE_MATCHED = "MATCHED"
CANDIDATE_NO_ITEMS = "NO_CANDIDATE_ITEM"
CANDIDATE_NO_SCENARIO_IDENTITY = "NO_SCENARIO_IDENTITY"
CANDIDATE_NO_IDENTITY_MATCH = "NO_IDENTITY_MATCH"
CANDIDATE_UNSUPPORTED_MARKET = "UNSUPPORTED_MARKET"

#: core 리뷰 조인 결과 어휘.
REVIEW_MATCHED = "MATCHED"
REVIEW_NO_ROW = "NO_REVIEW_ROW"
REVIEW_UNAVAILABLE = "REVIEW_UNAVAILABLE"
REVIEW_NOT_WIRED = "REVIEW_READER_ABSENT"

_US_CANDIDATE_BLANK_REASON = (
    "미장 행에는 후보 thesis 축이 배선돼 있지 않아 후보를 붙이지 않습니다."
)


def _rows(section: object, key: str) -> list[dict[str, Any]]:
    if not isinstance(section, dict):
        return []
    rows = section.get(key)
    if not isinstance(rows, list):
        return []
    return [row for row in rows if isinstance(row, dict)]


def _str(value: object) -> str | None:
    if not isinstance(value, str):
        return None
    text = value.strip()
    return text or None


def _index_candidates(snapshot: dict[str, Any]) -> dict[str, list[dict[str, Any]]]:
    """``candidates.items[]`` 를 종목별로 묶는다(순서 보존 — 먼저 나온 행이 먼저 대조된다)."""
    index: dict[str, list[dict[str, Any]]] = {}
    for item in _rows(snapshot.get("candidates"), "items"):
        symbol = _str(item.get("symbol"))
        if symbol is None:
            continue
        index.setdefault(symbol, []).append(item)
    return index


def _identity_match(row: dict[str, Any], item: dict[str, Any]) -> bool:
    """진입 당시 후보인가. 판정 축은 D1 ``_candidate_reject_reason`` 과 **같다**(이원화 금지).

    시나리오 식별자 + (있으면) 개정판이 후보의 ``scenario_match_set.outcomes[]`` 에 있어야 하고,
    양쪽에 봉 개정판이 있으면 그것도 같아야 한다.
    """
    scenario_id = _str(row.get("originating_scenario_id"))
    if scenario_id is None:
        return False
    revision = _str(row.get("originating_scenario_revision"))
    match_set = item.get("scenario_match_set")
    outcomes = match_set.get("outcomes") if isinstance(match_set, dict) else None
    if not isinstance(outcomes, list):
        return False
    matched = False
    for outcome in outcomes:
        if not isinstance(outcome, dict):
            continue
        if _str(outcome.get("scenario_id")) != scenario_id:
            continue
        if revision is not None and _str(outcome.get("revision")) != revision:
            continue
        matched = True
        break
    if not matched:
        return False
    row_bar = _str(row.get("bar_revision"))
    item_bar = _str(item.get("bar_revision"))
    return not (row_bar is not None and item_bar is not None and row_bar != item_bar)


def _match_candidate(
    row: dict[str, Any],
    index: dict[str, list[dict[str, Any]]],
    *,
    market: str,
) -> tuple[dict[str, Any] | None, dict[str, Any]]:
    """(채택할 후보 행 | None, 판정 receipt). 값 대체는 어느 분기에서도 하지 않는다."""
    if market != "KR":
        return None, {
            "status": CANDIDATE_UNSUPPORTED_MARKET,
            "candidate_id": None,
            "symbol_item_count": 0,
            "blank_reason": _US_CANDIDATE_BLANK_REASON,
        }
    symbol = _str(row.get("symbol"))
    items = index.get(symbol or "", [])
    if not items:
        return None, {
            "status": CANDIDATE_NO_ITEMS,
            "candidate_id": None,
            "symbol_item_count": 0,
            "blank_reason": (
                "현재 후보 파일에 이 종목 행이 없어 진입 당시 후보 논지를 붙이지 못했습니다 "
                "— 후보 파일은 거래일마다 갈리고 과거 행은 다시 만들지 않습니다."
            ),
        }
    if _str(row.get("originating_scenario_id")) is None:
        return None, {
            "status": CANDIDATE_NO_SCENARIO_IDENTITY,
            "candidate_id": None,
            "symbol_item_count": len(items),
            "blank_reason": (
                "포지션에 원 시나리오 식별자가 없어 후보와 대조할 수 없습니다 — 같은 종목 "
                f"후보 {len(items)}건이 있어도 오늘 값으로 대체하지 않습니다."
            ),
        }
    for item in items:
        if _identity_match(row, item):
            return item, {
                "status": CANDIDATE_MATCHED,
                "candidate_id": _str(item.get("candidate_id")),
                "symbol_item_count": len(items),
                "blank_reason": None,
            }
    return None, {
        "status": CANDIDATE_NO_IDENTITY_MATCH,
        "candidate_id": None,
        "symbol_item_count": len(items),
        "blank_reason": (
            f"같은 종목 후보 {len(items)}건이 있으나 진입 당시 시나리오·봉 개정판과 identity 가 "
            "달라 붙이지 않았습니다 — 오늘 후보 값으로 진입 논지를 대체하지 않습니다."
        ),
    }


def _detail_status(row: dict[str, Any]) -> tuple[dict[str, Any] | None, str]:
    detail = row.get("_position_detail")
    if not isinstance(detail, dict):
        return None, "ABSENT"
    status = _str(detail.get("originating_scenario_status")) or "UNKNOWN"
    return detail, status


def append_narrative_row(
    rows: list[dict[str, Any]],
    skipped: list[dict[str, Any]],
    row: dict[str, Any],
    *,
    market: str,
    row_source: str,
    candidates: dict[str, list[dict[str, Any]]],
    review_rows: dict[str, dict[str, Any]],
    review_status: str,
    review_blank: str | None,
) -> None:
    """보유행 1건 → 서술 payload 를 ``rows`` 에(조립 거부는 사유와 함께 ``skipped`` 에).

    ``PositionNarrativeReader.state`` 와 :func:`kr_narrative_coverage` 가 **같은 이 함수**를 쓴다 —
    후보 identity 게이트·조립기 호출·거부 처리가 한 자리에 있어야 두 소비자가 다른 서술을 보지
    않는다(§7-8③ 소스 이원화 금지). 순수 함수(파일·네트워크·쓰기 0)다.
    """
    symbol = _str(row.get("symbol"))
    detail, detail_status = _detail_status(row)
    candidate, candidate_receipt = _match_candidate(row, candidates, market=market)
    core_review = review_rows.get(symbol or "")
    row_review_status = (
        REVIEW_MATCHED if core_review is not None
        else review_status if review_status != REVIEW_MATCHED else REVIEW_NO_ROW
    )
    try:
        narrative = build_position_narrative(
            row, detail, candidate, core_review, market=market,
        )
    except PositionNarrativeError as exc:
        # 조립 거부는 **숨기지 않는다** — D1 의 날조 가드가 걸렸다는 사실 자체가 화면에 남아야
        # 한다(빈 행으로 조용히 사라지면 다음 세션이 "서술이 없는 포지션"으로 오독한다).
        skipped.append({
            "position_id": _str(row.get("trade_id")),
            "symbol": symbol,
            "market": market,
            "row_source": row_source,
            "reason": f"서술 조립 거부({type(exc).__name__}): {exc}"[:300],
        })
        return
    payload = narrative.to_dict()
    payload["name"] = _str(row.get("name")) or symbol
    payload["ownership"] = _str(row.get("ownership"))
    payload["inputs"] = {
        "row_source": row_source,
        "detail_status": detail_status,
        "candidate_match": candidate_receipt,
        "core_review": {
            "status": row_review_status,
            "blank_reason": (
                review_blank if row_review_status == REVIEW_UNAVAILABLE else None
            ),
        },
    }
    rows.append(payload)


#: 커버리지 분자의 근거 축(포트폴리오 카드가 인용한다). 분자 판정은 조립기 계약을 그대로 쓴다 —
#: ``PositionNarrative.coverage()`` 의 ``filled``(=VALID 섹션 수)와 ``filled_sections`` 뿐이다.
COVERAGE_BASIS = "POSITION_NARRATIVE_VALID_SECTIONS"


def kr_narrative_coverage(
    snapshot: dict[str, Any], review_rows: dict[str, dict[str, Any]] | None = None
) -> dict[str, Any]:
    """국장 보유행의 서술 커버리지 분자(=VALID 섹션을 가진 포지션 수). 재계산·재판정 0.

    ``/api/position_narrative`` 와 **같은 조립 경로**(:func:`append_narrative_row`)를 태우고, 세는
    것은 조립기가 이미 payload 에 담아 준 ``coverage`` 뿐이다 — 포트폴리오 카드가 자기 규칙으로
    "서술이 있다"를 다시 판정하면 같은 보유가 두 화면에서 다르게 세어진다(§7-8③).

    ``review_rows`` = 호출자가 이미 해소한 core 리뷰 행 색인(종목→행). 없으면 붙이지 않고 그 사실이
    행별 ``inputs.core_review`` 에 남는다 — 리뷰를 다시 읽지 않는다(재귀 호출 차단: 포트폴리오
    판독기가 리뷰의 소유자다).

    반환: ``denominator``(국장 보유행 수) · ``narrative_covered``(VALID 섹션 ≥1) ·
    ``entry_rationale_covered``(ENTRY_RATIONALE 섹션이 VALID) · ``rejected``(조립 거부 건수) ·
    ``blank_reason``(분모 0 사유 — 0/0 을 0% 로 강등하지 않는다).
    """
    kr_rows = _rows(snapshot.get("positions"), "rows") if isinstance(snapshot, dict) else []
    rows: list[dict[str, Any]] = []
    skipped: list[dict[str, Any]] = []
    index = _index_candidates(snapshot) if isinstance(snapshot, dict) else {}
    review_rows = review_rows or {}
    for row in kr_rows:
        append_narrative_row(
            rows, skipped, row, market="KR", row_source=ROW_SOURCE_KR,
            candidates=index, review_rows=review_rows,
            review_status=REVIEW_MATCHED if review_rows else REVIEW_NO_ROW,
            review_blank=None,
        )
    covered = 0
    entry_covered = 0
    for payload in rows:
        coverage = payload.get("coverage")
        if not isinstance(coverage, dict):
            continue
        filled = coverage.get("filled")
        if isinstance(filled, int) and filled > 0:
            covered += 1
        sections = coverage.get("filled_sections")
        if isinstance(sections, list) and "ENTRY_RATIONALE" in sections:
            entry_covered += 1
    return {
        "basis": COVERAGE_BASIS,
        "denominator": len(kr_rows),
        "assembled": len(rows),
        "rejected": len(skipped),
        "narrative_covered": covered,
        "entry_rationale_covered": entry_covered,
        "blank_reason": (
            None if kr_rows
            else "국장 봇 섀도우 보유 0건 — 분모가 0 이라 커버리지 비율을 내지 않습니다."
        ),
    }


class PositionNarrativeReader:
    """보유 포지션 → ``position_narrative.v1`` payload 목록(read-only·주문 능력 0).

    ``snapshot_fn`` = 표면 스냅샷 판독기(``SurfaceReader.state``) · ``review_fn`` = core 리뷰 블록
    (``portfolio_reader`` ``state()['review']``)을 돌려주는 콜러블 · ``us_perf_fn`` = 미장 성과
    판독기(``UsShadowPerfReader.state``). 셋 다 **이미 존재하는 판독기**를 주입받는다 — 이 모듈이
    파일을 직접 열면 같은 원장을 두 경로로 읽게 되어 화면 안에서 값이 갈린다(§7-8③).

    ``review_fn`` 은 KR 보유가 1건 이상일 때만 호출한다(자본곡선·목표 원장 판독은 값비싸고,
    보유가 없으면 조인할 대상 자체가 없다).
    """

    def __init__(
        self,
        snapshot_fn: Callable[[], dict[str, Any]],
        review_fn: Callable[[], dict[str, Any] | None] | None = None,
        us_perf_fn: Callable[[], dict[str, Any]] | None = None,
    ) -> None:
        self._snapshot_fn = snapshot_fn
        self._review_fn = review_fn
        self._us_perf_fn = us_perf_fn

    # ------------------------------------------------------------------ public
    def state(self, position_id: str | None = None) -> dict[str, Any]:
        """전 보유(또는 ``position_id`` 1건)의 서술 payload.

        결손은 전부 사유와 함께 실린다: 스냅샷 부재/손상, 후보 미조인, 리뷰 판독 실패, 조립 거부
        (D1 의 날조 가드가 문장을 거부한 경우)까지 각각 다른 자리에 남는다.
        """
        wanted = _str(position_id)
        snapshot = self._snapshot_fn() or {}
        if not isinstance(snapshot, dict):
            snapshot = {}
        data_status = _str(snapshot.get("data_status"))
        candidates = _index_candidates(snapshot)
        kr_rows = _rows(snapshot.get("positions"), "rows")
        review_rows, review_status, review_blank = self._review_index(bool(kr_rows))

        rows: list[dict[str, Any]] = []
        skipped: list[dict[str, Any]] = []
        for row in kr_rows:
            append_narrative_row(
                rows, skipped, row, market="KR", row_source=ROW_SOURCE_KR,
                candidates=candidates, review_rows=review_rows,
                review_status=review_status, review_blank=review_blank,
            )
        us_state, us_blank = self._us_state()
        for row in _rows(us_state, "open_positions"):
            append_narrative_row(
                rows, skipped, row, market="US", row_source=ROW_SOURCE_US_MAIN,
                candidates=candidates, review_rows={},
                review_status=REVIEW_NO_ROW, review_blank=None,
            )
        comparison = us_state.get("comparison") if isinstance(us_state, dict) else None
        if isinstance(comparison, dict):
            for arm in sorted(comparison):
                arm_rows = _rows(comparison.get(arm), "open_positions")
                for raw in arm_rows:
                    # 비교군 각인은 컨테이너 키를 행에 옮겨 적는 것뿐이다(계산 0). D1 이 이 값을
                    # 보고 lane 을 COMPARISON_ARM 으로 잠그며, 본장부 표와 절대 합산되지 않는다.
                    row = dict(raw)
                    row["comparison_arm"] = arm
                    append_narrative_row(
                        rows, skipped, row, market="US",
                        row_source=ROW_SOURCE_US_ARM.replace("<arm>", str(arm)),
                        candidates=candidates, review_rows={},
                        review_status=REVIEW_NO_ROW, review_blank=None,
                    )

        selected = rows
        select_blank: str | None = None
        if wanted is not None:
            selected = [row for row in rows if row.get("position_id") == wanted]
            if not selected:
                select_blank = (
                    f"보유 포지션 {wanted} 을(를) 현재 원장 투영에서 찾지 못했습니다 "
                    "— 청산됐거나 다른 장부의 식별자입니다."
                )
        status = self._status(data_status, selected, wanted is not None)
        return {
            "schema": POSITION_NARRATIVE_API_SCHEMA,
            "status": status,
            "available": bool(selected),
            "authority": AUTHORITY,
            "display_only": True,
            "count": len(selected),
            "total_count": len(rows),
            "rows": selected,
            "skipped": skipped,
            "snapshot": {
                "data_status": data_status,
                "generated_at_utc": snapshot.get("generated_at_utc"),
                "positions_blank_reason": (
                    (snapshot.get("positions") or {}).get("blank_reason")
                    if isinstance(snapshot.get("positions"), dict) else None
                ),
            },
            "core_review": {"status": review_status, "blank_reason": review_blank},
            "us": {"blank_reason": us_blank},
            "blank_reason": select_blank or self._blank_reason(
                status, snapshot, data_status, us_blank,
            ),
        }

    # ------------------------------------------------------------------ internals
    def _review_index(
        self, needed: bool
    ) -> tuple[dict[str, dict[str, Any]], str, str | None]:
        if not needed:
            return {}, REVIEW_NO_ROW, None
        if self._review_fn is None:
            return {}, REVIEW_NOT_WIRED, (
                "core 리뷰 판독기가 주입되지 않아 편입 계획 축을 붙이지 못했습니다."
            )
        try:
            block = self._review_fn()
        except (OSError, ValueError) as exc:
            return {}, REVIEW_UNAVAILABLE, (
                f"core 리뷰 판독 실패({type(exc).__name__}) — 편입 계획 축을 붙이지 못했습니다."
            )[:300]
        if not isinstance(block, dict):
            return {}, REVIEW_UNAVAILABLE, "core 리뷰 블록을 읽지 못했습니다."
        index = {
            symbol: row
            for row in _rows(block, "rows")
            if (symbol := _str(row.get("symbol"))) is not None
        }
        if not index:
            return {}, REVIEW_NO_ROW, _str(block.get("blank_reason"))
        return index, REVIEW_MATCHED, None

    def _us_state(self) -> tuple[dict[str, Any], str | None]:
        if self._us_perf_fn is None:
            return {}, "미장 성과 판독기가 주입되지 않아 미장 보유 서술을 내지 않았습니다."
        try:
            state = self._us_perf_fn()
        except (OSError, ValueError) as exc:
            return {}, f"미장 원장 판독 실패({type(exc).__name__})."[:300]
        if not isinstance(state, dict):
            return {}, "미장 성과 payload 를 읽지 못했습니다."
        return state, _str(state.get("blank_reason"))

    @staticmethod
    def _status(data_status: str | None, rows: list[dict[str, Any]], filtered: bool) -> str:
        if data_status == "broken":
            return "BROKEN"
        if rows:
            return "PRESENT"
        return "NOT_FOUND" if filtered else "MISSING"

    @staticmethod
    def _blank_reason(
        status: str,
        snapshot: dict[str, Any],
        data_status: str | None,
        us_blank: str | None,
    ) -> str | None:
        if status == "PRESENT":
            return None
        if status == "BROKEN":
            return _str(snapshot.get("error")) or "표면 스냅샷 손상 — 보유 서술을 낼 수 없습니다."
        positions = snapshot.get("positions")
        kr_reason = (
            _str(positions.get("blank_reason")) if isinstance(positions, dict) else None
        )
        if data_status is None or data_status == "offline":
            return (
                "표면 스냅샷이 아직 없습니다 — 봇이 한 번 export 하면 보유 서술이 여기에 쌓입니다."
            )
        parts = [
            part for part in (
                kr_reason or "국장 봇 섀도우 보유 0건.",
                us_blank or "미장 본장부 보유 0건.",
            ) if part
        ]
        return " · ".join(parts)


__all__ = [
    "AUTHORITY",
    "COVERAGE_BASIS",
    "POSITION_NARRATIVE_API_SCHEMA",
    "PositionNarrativeReader",
    "append_narrative_row",
    "kr_narrative_coverage",
]
