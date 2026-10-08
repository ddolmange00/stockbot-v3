"""KIS 예탁원정보(한국예탁결제원 일정) 12종 → `events.v1` (`plan/DAT.md` DAT-24 · 관측 전용).

TR 은 ``HHKDB669100C0`` ~ ``HHKDB669111C0`` (경로 ``/uapi/domestic-stock/v1/ksdinfo/<종류>``) — 경로·파라미터는 KIS 공식
`examples_llm` 사본과 같다(``CTS`` 공백 · ``F_DT``~``T_DT`` · ``SHT_CD`` 공백 = 전 종목, 종류별 추가 인자). 응답 행은
``output1``(없으면 ``output``), 다음 쪽은 응답 헤더 ``tr_cont`` (`KisQuoteClient.get_page`).

**응답 필드 이름은 실호출 전이다** — 그래서 행을 해석하지 않고 원문 그대로 payload 에 싣는다. 쓰는 칸은 종목코드
하나(:data:`SYMBOL_FIELDS` 중 처음 있는 것, 6자리)뿐이고, 없으면 행을 만들지 않고 사유로 센다.

행:

* ``source_id`` = ``kis_ksd`` · ``event_kind`` = ``CORPORATE_SCHEDULE`` · ``source_event_kind`` = ``<TR>:<종류>``.
* ``source_event_id`` = ``<TR>:<행 원문 정규 JSON sha256 앞 32자>`` — 예탁원 행에는 고유 번호가 없다. 같은 행을 다시 받으면
  재관측, 칸 하나라도 바뀌면 **새 사건**으로 남는다(무엇이 무엇을 고쳤는지 원문이 말하지 않으므로 잇지 않는다 —
  소비자가 종목·종류·기준일로 묶는다).
* 시각: 예탁원 게시 시각을 원천이 주지 않는다 → 처음 받은 순간(``EXACT`` = 수신, 첫 수신이 선다).
  ``occurred_at_ns`` = None(기준일·지급일은 날짜뿐이고 미래일 수 있어 payload 원문 칸으로).
* ``instrument_id`` = 종목코드를 symbol master 로 **그 행의 날짜**(:data:`EVENT_DATE_FIELDS` 중 처음 있는 것 — 기준일,
  없으면 권리락일·상장일·지급일)의 KST 하루 끝(수신 시각보다 늦지 않게)에 판정한 영구 id. 그날 판정이 안 되면(상장 전
  사건 — 상장 전 액면분할 등) 수신 시각에 다시 판정한다. 둘 다 안 되면 행 없음 + 사유.
  수신 시각으로만 판정하던 1.1.0 은 과거 창을 받을 때 **그 사이 상장폐지된 회사의 행을 전부 버렸다** — 2026-10-04 실측:
  예탁원 백필 67 단위의 판정 실패 (단위, 종목) 4,709쌍 중 898쌍이 그 단위 기간 안에서는 판정된다(나머지는 master 에 없는
  코드 — 비상장·ETF 등). 그래서 lake 의 예탁원 행 3,617 중 상장폐지 회사(영구 id 가 상폐 이력 쪽) 행은 28뿐이었다
  (DART 는 공시일로 판정해 5,873). 공개 시각(``available_at_ns``)은 그대로 수신 순간이다 — 판정 시각은 식별이지 PIT 가
  아니다.

판단 권한 0.
"""

from __future__ import annotations

import hashlib
import json
import re
import time
from collections.abc import Callable, Mapping
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta, timezone
from typing import Any

from ...normalize.events import canonical_json, event_row
from ..base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from ..kis import KisQuoteClient
from ..symbols import resolve_canonical

PROVIDER_ID = "kis_ksd"
PROVIDER_VERSION = "1.4.0"
EVENT_KIND = "CORPORATE_SCHEDULE"
PATH = "/uapi/domestic-stock/v1/ksdinfo/"
#: (TR, 경로 끝, 종류, 종류별 추가 인자).
SCHEDULES: tuple[tuple[str, str, str, dict[str, str]], ...] = (
    ("HHKDB669100C0", "paidin-capin", "유상증자", {"GB1": "2"}),  # 2 = 기준일별
    ("HHKDB669101C0", "bonus-issue", "무상증자", {}),
    ("HHKDB669102C0", "dividend", "배당", {"GB1": "0", "HIGH_GB": ""}),  # 0 = 배당 전체
    ("HHKDB669103C0", "purreq", "주식매수청구", {}),
    ("HHKDB669104C0", "merger-split", "합병·분할", {}),
    ("HHKDB669105C0", "rev-split", "액면교체", {"MARKET_GB": "0"}),  # 0 = 전체
    ("HHKDB669106C0", "cap-dcrs", "자본감소", {}),
    ("HHKDB669107C0", "list-info", "상장정보", {}),
    ("HHKDB669108C0", "pub-offer", "공모주청약", {}),
    ("HHKDB669109C0", "forfeit", "실권주", {}),
    ("HHKDB669110C0", "mand-deposit", "의무예치", {}),
    ("HHKDB669111C0", "sharehld-meet", "주주총회", {}),
)
ROWS_KEYS = ("output1", "output")
#: 종목코드 칸 후보(앞의 것부터 — 실호출 전).
SYMBOL_FIELDS = ("sht_cd", "stk_cd", "mksc_shrn_iscd", "shrn_iscd", "stck_shrn_iscd")
#: 종목코드를 판정할 그 행의 날짜 칸(앞의 것부터) — 기준일 · 권리락일 · 상장일 · 배당 지급일. 2026-10-03 실 lake 표기:
#: 기준일·권리락일 ``YYYYMMDD``, 상장일 ``YYYY/MM/DD``.
EVENT_DATE_FIELDS = ("record_date", "right_dt", "list_dt", "list_date", "pay_dt")
KST = timezone(timedelta(hours=9))
DEFAULT_BACK_DAYS = 7
DEFAULT_AHEAD_DAYS = 90
DEFAULT_MAX_CALLS = 400
MAX_PAGES_PER_TR = 50
#: 배당 일정의 따로 둔 호출 상한(2026-10-07 리드 승인) — 배당을 먼저 부르고 이 상한을 쓴다. 다른 종류는
#: :data:`DEFAULT_MAX_CALLS`(관측 전용 주주총회 일정이 넘치는 날을 나누느라 400 을 다 써 배당이 밀렸다, 10-07 실행).
DIVIDEND_MAX_CALLS = 150
DIVIDEND_TAIL = "dividend"
#: 하루 창도 한 쪽에 안 드는 배당 일정을 다시 나눠 묻는 배당구분(``GB1``: 0 전체 · 1 결산 · 2 중간 — KIS 공식 예제).
DIVIDEND_GB1_SPLIT = ("1", "2")
#: 그래도 한 쪽을 넘는 날 = 뒤쪽 미수집. 그 날을 계보에 표지로 남긴다(``ksd-truncated:<종류>:<YYYY-MM-DD>``) —
#: 그 날짜(배당 기준일)의 예탁원 행은 전부가 아니다(읽는 쪽이 "완결"로 읽지 않게).
TRUNCATED_MARKER_PREFIX = "ksd-truncated:"
SHAREHOLDER_MEETING_TAIL = "sharehld-meet"
#: 주주총회 일정의 따로 둔 호출 상한(2026-10-08 리드 승인) — 관측 전용인데 하루 창이 자주 넘쳐 나눔에 호출을 가장 많이
#: 쓴다(10-08 실행: 일반 400 을 다 써 10-21 이후 미수집). 다른 10종이 그 뒤에서 굶지 않게 따로 센다.
SHAREHOLDER_MEETING_MAX_CALLS = 400
#: 종류별 따로 둔 상한 — 여기 없는 종류는 일반 상한(:data:`DEFAULT_MAX_CALLS`)을 나눠 쓴다. 어느 상한도 호출자가 준
#: 일반 상한(``--max-calls``)을 넘지 않는다.
OWN_BUDGETS = {
    DIVIDEND_TAIL: DIVIDEND_MAX_CALLS,
    SHAREHOLDER_MEETING_TAIL: SHAREHOLDER_MEETING_MAX_CALLS,
}
#: 호출 예산이 다 되거나 호출이 실패해 받지 못한(또는 일부 쪽만 받은) 창 — 계보 표지
#: (``ksd-unfetched:<종류>:<YYYY-MM-DD>~<YYYY-MM-DD>``): 그 기간의 그 종류 일정은 전부가 아니다. 1.3.0 까지는 사유 문구로만
#: 남아 읽는 쪽이 완결로 읽을 수 있었다(2026-10-08 실행: 주주총회 10-21 이후).
UNFETCHED_MARKER_PREFIX = "ksd-unfetched:"
#: 예산이 끊긴 자리를 다음 실행에 넘기는 커서 파일의 스키마(:meth:`KsdScheduleProvider.next_resume` — 쓰고 읽는 쪽 =
#: `stockbot_io.jobs.ingest_kr_events` ``--cursor``).
CURSOR_SCHEMA = "kis_ksd_cursor.v1"


@dataclass
class NormalizedSchedules:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unresolved_symbols: list[str] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)


def row_digest(row: Mapping[str, Any]) -> str:
    return hashlib.sha256(canonical_json(row).encode("utf-8")).hexdigest()[:32]


def event_day(row: Mapping[str, Any]) -> date | None:
    """그 행의 날짜 — :data:`EVENT_DATE_FIELDS` 중 처음 읽히는 칸(``YYYYMMDD`` · ``YYYY/MM/DD`` · ``YYYY-MM-DD``)."""
    for name in EVENT_DATE_FIELDS:
        digits = re.sub(r"[/-]", "", str(row.get(name) or "").strip())
        if re.fullmatch(r"\d{8}", digits):
            try:
                return date(int(digits[:4]), int(digits[4:6]), int(digits[6:]))
            except ValueError:
                continue
    return None


def event_resolve_ns(row: Mapping[str, Any], received_ns: int) -> int | None:
    """종목코드를 판정할 순간 — 그 행 날짜의 KST 하루 끝(마지막 ns), 수신 시각보다 늦지 않게. 날짜가 없으면 None."""
    day = event_day(row)
    if day is None:
        return None
    end = datetime(day.year, day.month, day.day, tzinfo=KST) + timedelta(days=1)
    return min(int(end.timestamp()) * 1_000_000_000 - 1, received_ns)


def symbol_of(row: Mapping[str, Any]) -> str | None:
    for name in SYMBOL_FIELDS:
        text = str(row.get(name) or "").strip()
        if text:
            # 예탁원 표기가 "A005930" 처럼 앞에 A 가 붙어 올 수 있다(미확인) — 6자리만 받는다.
            text = text[1:] if len(text) == 7 and text[0] == "A" else text
            return text if re.fullmatch(r"[0-9A-Z]{6}", text) else None
    return None


class KsdScheduleProvider:
    """`ProviderAdapter` 구현 — 요청 날짜 앞 ``back_days`` ~ 뒤 ``ahead_days`` 의 12종 일정(전 종목)."""

    provider_id = PROVIDER_ID
    version = PROVIDER_VERSION

    def __init__(
        self,
        client: KisQuoteClient,
        *,
        symbol_master: str | None,
        symbol_provider: str = "kis",
        back_days: int = DEFAULT_BACK_DAYS,
        ahead_days: int = DEFAULT_AHEAD_DAYS,
        budget: CallBudget | None = None,
        now_ns: Callable[[], int] = time.time_ns,
        only: tuple[str, ...] | None = None,
        resume: Mapping[str, date] | None = None,
    ) -> None:
        """``resume`` = 종류 → 지난 실행에서 예산이 끊긴 날(:meth:`next_resume`). 그 종류는 그 날부터 창 끝까지 먼저 받고
        창 앞쪽을 뒤에 받는다 — 같은 순서로 걸으면 매번 같은 자리에서 끊겨 뒤쪽을 영영 못 받는다(2026-10-08 리드 승인)."""
        if back_days < 0 or ahead_days < 0 or back_days + ahead_days > 400:
            raise ProviderError("back_days·ahead_days 는 0 이상, 합 400 이하")
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.back_days = back_days
        self.ahead_days = ahead_days
        self.budget = budget or CallBudget(DEFAULT_MAX_CALLS)
        self._now_ns = now_ns
        self.schedules = [s for s in SCHEDULES if only is None or s[1] in only]
        if only is not None and len(self.schedules) != len(set(only)):
            known = {s[1] for s in SCHEDULES}
            raise ProviderError(f"모르는 예탁원 종류: {sorted(set(only) - known)}")
        self.failures: list[str] = []
        self.splits: list[str] = []
        #: 하루 창도 한 쪽을 넘어 뒤쪽을 못 받은 날 — ``(종류, YYYY-MM-DD, 받은 행 수)``.
        self.truncated: list[tuple[str, str, int]] = []
        #: 예산 소진·호출 실패로 받지 못한(또는 일부 쪽만 받은) 창 — ``(종류, 시작, 끝)``, 걸은 순서대로.
        self.unfetched: list[tuple[str, date, date]] = []
        #: 커서를 읽은 결과(이어 받은 자리 · 창 밖이라 버린 자리).
        self.resume_notes: list[str] = []
        self.resume = dict(resume or {})
        self.own_budgets = {
            tail: CallBudget(min(limit, max(1, self.budget.limit)))
            for tail, limit in OWN_BUDGETS.items()
        }
        self.dividend_budget = self.own_budgets[DIVIDEND_TAIL]
        # 배당 먼저 — 다른 종류가 상한을 먼저 다 쓰지 않게(순서만 바뀐다, 종류별 결과는 같다).
        self.schedules.sort(key=lambda s: s[1] != DIVIDEND_TAIL)

    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != "KR":
            raise ProviderError("예탁원정보는 KR 만 다룬다")
        day = date.fromisoformat(request.date_iso)
        start = day - timedelta(days=self.back_days)
        end = day + timedelta(days=self.ahead_days)
        payloads: list[RawPayload] = []
        self.splits: list[str] = []
        for tr_id, tail, _name, extra in self.schedules:
            for piece_start, piece_end in self._walk(tail, start, end):
                self._window(tr_id, tail, extra, piece_start, piece_end, payloads)
        if self.schedules and not payloads:
            raise ProviderError(f"예탁원정보 모든 종류 실패 — {' · '.join(self.failures)}")
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _walk(self, tail: str, start: date, end: date) -> list[tuple[date, date]]:
        """한 종류의 창을 걷는 순서 — 커서가 창 안이면 ``[커서, 끝]`` 다음 ``[시작, 커서 전날]``, 아니면 ``[시작, 끝]``."""
        at = self.resume.get(tail)
        if at is None or at == start:
            return [(start, end)]
        if not start < at <= end:
            self.resume_notes.append(
                f"{tail}: 커서 {at.isoformat()} 가 창 {start.isoformat()}~{end.isoformat()} 밖 — 창 처음부터"
            )
            return [(start, end)]
        self.resume_notes.append(f"{tail}: 커서 {at.isoformat()} 부터 이어 받고 창 앞쪽은 뒤에")
        return [(at, end), (start, at - timedelta(days=1))]

    def budget_of(self, tail: str) -> CallBudget:
        """그 종류가 쓰는 호출 상한 — 따로 둔 것(:data:`OWN_BUDGETS`)이 없으면 일반 상한."""
        return self.own_budgets.get(tail, self.budget)

    def next_resume(self) -> dict[str, date]:
        """다음 실행의 커서 — 이번에 물은 종류는 걸은 순서로 처음 받지 못한 창의 시작(다 받았으면 없음), 묻지 않은 종류는
        받은 커서 그대로. 잘린 하루(:attr:`truncated`)는 다시 물어도 같은 쪽이 오므로 커서에 넣지 않는다."""
        asked = {tail for _tr, tail, _name, _extra in self.schedules}
        out = {tail: at for tail, at in self.resume.items() if tail not in asked}
        for tail, start, _end in self.unfetched:
            out.setdefault(tail, start)
        return out

    def _window(
        self,
        tr_id: str,
        tail: str,
        extra: Mapping[str, str],
        start: date,
        end: date,
        payloads: list[RawPayload],
    ) -> bool:
        """한 종류·한 창(``F_DT``~``T_DT`` = 기준일 ``record_date`` 범위 — DONE 단위의 행 기준일이 모두 창 안, 2026-10-03
        실 lake 대조). 다음 쪽이 같은 쪽을 되돌리거나(쪽 루프) 쪽 상한을 넘으면 창을 이분해 다시 묻는다.

        2026-10-03 실측: 연속조회(``tr_cont: N`` + 같은 파라미터 — KIS 공식 ``examples_llm`` 과 같은 방식)의 2~50쪽 본문이
        1쪽과 **바이트까지 같았다**(배당·의무예치·주주총회·액면교체, lake 계보의 쪽별 sha256). ``CTS`` 는 공식 예제·문서 모두
        "공란"이고 응답의 연속 키 칸은 문서에 없다 — 그래서 본문 최상위에 ``cts`` 칸이 오면 다음 요청 ``CTS`` 로 싣되(미확인),
        같은 쪽이 돌아오면 그 창은 한 쪽에 안 들어가는 것으로 보고 나눈다. 하루 창도 넘치면 배당은 배당구분(GB1)으로
        한 번 더 나누고, 그래도 넘치면 그 날을 :attr:`truncated` 에 남긴다(뒤쪽 미수집 — 계보 표지). 돌려주는 값 = 그
        창을 다 받았는가."""
        params = {
            "CTS": "",
            "F_DT": start.strftime("%Y%m%d"),
            "T_DT": end.strftime("%Y%m%d"),
            "SHT_CD": "",
            **extra,
        }
        label = f"{params['F_DT']}~{params['T_DT']}"
        if tail == DIVIDEND_TAIL and params.get("GB1", "0") != "0":
            label += f":GB1={params['GB1']}"
        budget = self.budget_of(tail)
        pages: list[RawPayload] = []
        seen_pages: set[str] = set()
        overflow: str | None = None
        for page in range(MAX_PAGES_PER_TR):
            if not budget.take():
                self.failures.append(
                    f"{tr_id}:{tail}: 호출 예산 {budget.limit}회 소진 — {label} {page + 1}쪽부터 미수집"
                )
                self.unfetched.append((tail, start, end))
                payloads.extend(pages)
                return False
            try:
                body, more = self._client.get_page(PATH + tail, tr_id, params, next_page=page > 0)
            except ProviderError as exc:
                self.failures.append(f"{tr_id}:{tail}: 호출 실패({label} {page + 1}쪽) — {exc}")
                self.unfetched.append((tail, start, end))
                payloads.extend(pages)
                return False
            digest = payload_sha256(body)
            if digest in seen_pages:
                overflow = f"{page + 1}쪽이 앞 쪽과 같다(연속조회 루프)"
                break
            seen_pages.add(digest)
            pages.append(
                RawPayload(
                    endpoint=f"{tr_id}:{tail}:{label}:{page + 1}",
                    params=dict(params),
                    body=body,
                    sha256=digest,
                    fetched_at_ns=int(self._now_ns()),
                )
            )
            if not more:
                payloads.extend(pages)
                return True
            cts = _continuation_key(body)
            if cts:
                params = {**params, "CTS": cts}
        else:
            overflow = f"{MAX_PAGES_PER_TR}쪽을 넘는다"
        if end > start:
            middle = start + (end - start) // 2
            self.splits.append(f"{tr_id}:{tail}: {label} {overflow} — 창을 둘로 나눠 다시")
            first = self._window(tr_id, tail, extra, start, middle, payloads)
            second = self._window(tr_id, tail, extra, middle + timedelta(days=1), end, payloads)
            return first and second
        # 하루 창도 한 쪽에 안 든다 — 받은 쪽은 남긴다.
        payloads.extend(pages)
        seen_rows = sum(len(_rows(p.body)) for p in pages[:1])
        if tail == DIVIDEND_TAIL and params.get("GB1", "0") == "0":
            # 배당은 배당구분으로 한 번 더 나눈다 — 둘 다 한 쪽에 들면 그 날은 완결이다.
            parts = {
                gb1: self._window(tr_id, tail, {**extra, "GB1": gb1}, start, end, payloads)
                for gb1 in DIVIDEND_GB1_SPLIT
            }
            self.splits.append(
                f"{tr_id}:{tail}: 하루 창 {label} {overflow} — GB1 나눔 "
                + " · ".join(f"{gb1}={'완결' if ok else '잘림'}" for gb1, ok in parts.items())
            )
            if all(parts.values()):
                return True
            # 나눈 쪽이 잘렸으면 그쪽이 이미 잘림을 남겼다 — 전체 날짜도 잘림으로 남긴다.
        self.truncated.append((tail, start.isoformat(), seen_rows))
        self.failures.append(f"{tr_id}:{tail}: 하루 창 {label} 도 {overflow} — 뒤쪽 미수집")
        return False

    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedSchedules:
        report = NormalizedSchedules(skipped=[*self.resume_notes, *self.failures, *self.splits])
        unfetched = sorted(set(self.unfetched))
        if unfetched:
            report.skipped.insert(
                0,
                "unfetched_windows: "
                + json.dumps(
                    [
                        {"kind": kind, "from": first.isoformat(), "to": last.isoformat()}
                        for kind, first, last in unfetched
                    ],
                    ensure_ascii=False,
                ),
            )
            # 계보 표지 — 그 기간의 그 종류 일정은 전부가 아니다(예산 소진·호출 실패, 읽는 쪽이 완결로 읽지 않게).
            report.source_revisions.extend(
                f"{UNFETCHED_MARKER_PREFIX}{kind}:{first.isoformat()}~{last.isoformat()}"
                for kind, first, last in unfetched
            )
        truncated = sorted(set(self.truncated))
        if truncated:
            report.skipped.insert(
                0,
                "truncated_windows: "
                + json.dumps(
                    [
                        {"kind": kind, "day": day, "rows_seen": rows}
                        for kind, day, rows in truncated
                    ],
                    ensure_ascii=False,
                ),
            )
            # 계보 표지 — 그 날짜의 그 종류 일정은 전부가 아니다(읽는 쪽이 완결로 읽지 않게).
            report.source_revisions.extend(
                f"{TRUNCATED_MARKER_PREFIX}{kind}:{day}" for kind, day, _rows_seen in truncated
            )
        by_tr = {tr_id: (tail, name) for tr_id, tail, name, _extra in SCHEDULES}
        seen: set[str] = set()
        no_symbol = 0
        for payload in raw.payloads:
            tr_id = payload.endpoint.partition(":")[0]
            if tr_id not in by_tr:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
            tail, name = by_tr[tr_id]
            report.source_revisions.append(
                f"{PROVIDER_ID}:{raw.request.date_iso}:{payload.endpoint}:{payload.sha256}"
            )
            for row in _rows(payload.body):
                if not row:
                    continue
                event = f"{tr_id}:{row_digest(row)}"
                if event in seen:
                    continue  # 쪽이 겹쳐 같은 행이 두 번 — 한 사건
                seen.add(event)
                code = symbol_of(row)
                if code is None:
                    no_symbol += 1
                    continue
                instrument = self._resolve(code, row, payload.fetched_at_ns, report)
                if instrument is None:
                    continue
                report.counts[tail] = report.counts.get(tail, 0) + 1
                report.rows.append(
                    event_row(
                        source_id=PROVIDER_ID,
                        source_event_id=event,
                        event_kind=EVENT_KIND,
                        source_event_kind=f"{tr_id}:{tail}",
                        instrument_id=instrument,
                        payload={"type": tail, "type_ko": name, "row": dict(row)},
                        ingested_at_ns=payload.fetched_at_ns,
                        available_at_ns=payload.fetched_at_ns,
                    )
                )
        if no_symbol:
            report.skipped.append(
                f"종목코드 칸({'·'.join(SYMBOL_FIELDS)})이 없거나 6자리가 아닌 행 {no_symbol}개 — 행 없음"
            )
        report.unresolved_symbols = sorted(set(report.unresolved_symbols))
        report.source_revisions = sorted(set(report.source_revisions))
        return report

    def _resolve(
        self, code: str, row: Mapping[str, Any], received_ns: int, report: NormalizedSchedules
    ) -> str | None:
        """그 행의 날짜(:func:`event_resolve_ns`)에 판정, 안 되면 수신 시각에 — 모듈 설명."""
        status = "MISSING"
        for at_ns in dict.fromkeys((event_resolve_ns(row, received_ns), received_ns)):
            if at_ns is None:
                continue
            instrument, status = resolve_canonical(
                self.symbol_master, "KR", code, provider=self.symbol_provider, at_ns=at_ns
            )
            if instrument is not None:
                return instrument
        report.unresolved_symbols.append(f"{code}:{status}")
        return None


def _continuation_key(body: Mapping[str, Any]) -> str | None:
    """본문 최상위의 연속 키 후보(``cts``/``CTS``, 대소문자 무시) — 문서에 없는 칸이라 있을 때만 쓴다."""
    for key, value in body.items():
        if (
            isinstance(key, str)
            and key.lower() == "cts"
            and isinstance(value, str)
            and value.strip()
        ):
            return value.strip()
    return None


def _rows(body: Mapping[str, Any]) -> list[Mapping[str, Any]]:
    for key in ROWS_KEYS:
        block = body.get(key)
        if isinstance(block, Mapping):
            return [block]
        if isinstance(block, list):
            return [row for row in block if isinstance(row, Mapping)]
    return []


__all__ = [
    "CURSOR_SCHEMA",
    "DEFAULT_AHEAD_DAYS",
    "DEFAULT_BACK_DAYS",
    "DEFAULT_MAX_CALLS",
    "EVENT_KIND",
    "PROVIDER_ID",
    "PROVIDER_VERSION",
    "SCHEDULES",
    "SHAREHOLDER_MEETING_MAX_CALLS",
    "SYMBOL_FIELDS",
    "UNFETCHED_MARKER_PREFIX",
    "KsdScheduleProvider",
    "NormalizedSchedules",
    "row_digest",
    "symbol_of",
]
