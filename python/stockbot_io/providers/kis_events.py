"""KIS 시세 키의 관측 전용 **사건형** 계열 → `events.v1` (`plan/DAT.md` DAT-24, 매매 가중 0).

| provider | 시장 | TR | 사건 | 부르는 단위 |
|---|---|---|---|---|
| ``kis_vi`` | KR | ``FHPST01390000`` 변동성완화장치(VI) 현황 | ``VI_TRIGGER`` | 영업일마다(전 종목, ``tr_cont`` 연속조회 + 잘리면 나눠 묻기) |
| ``kis_us_rights`` | US | ``HHDFS78330900`` 해외주식 권리종합 | ``CORPORATE_RIGHT`` | 종목마다(유니버스 · 기간 = 앞 ``back_days`` ~ 뒤 ``ahead_days``) |

행은 원문 그대로 payload 에 싣는다. 쓰는 칸은 종목코드 하나(VI = :data:`VI_SYMBOL_FIELDS` 중 처음 있는 6자리) 또는 요청한
심볼(권리). 권리 응답 칸은 실호출 전이다.

**VI 칸**(2026-10-04): 2026-10-03 실수집(lake ``events`` ``source=kis_vi`` 142행, 09-28~10-02)의 응답 행 칸 = :data:`VI_ROW_FIELDS`
13개 — 이름은 실관측이다. **뜻은 저장소에 문서가 없다**(``NOT_VERIFIED``) — :func:`vi_fields` 가 원문 옆에 뜻 붙인 칸
(``payload.vi``)을 더하되, 실관측 행으로 맞춰 본 것만 쓴다(142/142): ``vi_kind_code`` 1 = 정적 기준가만 0 아님, 2 = 동적 기준가만,
3 = 둘 다 · 괴리율 = (``vi_prc``/기준가 - 1)×100(0.06%p 안) · 괴리율 부호 = ``vi_prc`` 와 기준가의 대소 · ``vi_cncl_hour`` -
``cntg_vi_hour`` = 121~149초(단일가 2분 + 임의 종료). 방향(``UP``/``DOWN``)은 발동가와 0 아닌 기준가들의 대소가 모두 같고
괴리율 부호와도 맞을 때만, 아니면 None. 원천에 없는 것 — 발동 직전 체결가 · 단일가 체결가 — 은 만들지 않는다
(``not_in_source``). ``occurred_at_ns`` = 영업일 + 발동 시각(KST, 받은 순간 이전일 때만).

**쪽 나누기**(2026-10-04): 같은 실수집이 날짜마다 1쪽(응답 30행)에서 멈췄다 — 응답 헤더 ``tr_cont`` 가 다음 쪽을 말하지
않았고(그 헤더 값은 기록되지 않았다), 정규장 VI 는 0행이었다(받은 행 = 전부 17:31~19:59 애프터마켓). 그래서 한 조회의 마지막
쪽이 :data:`VI_PAGE_ROWS` 행이면 잘린 것으로 보고 :data:`VI_SPLITS` 순서로 입력 칸을 나눠 다시 묻는다(예탁원의 창 이분과 같은
방식 — 기간 인자가 없어 거르는 칸으로 나눈다). 칸 값의 뜻도 저장소 문서가 없어(``FID_MRKT_CLS_CODE`` ``K`` 만 V2 probe ·
``kis_observe`` 프로그램매매의 ``K``/``Q`` 에 보인다) 실행 중에 맞춰 본다: 나눈 결과가 나누기 전과 같은 쪽이면(칸 무시) ·
상승/하락 조각에 반대 방향 행이 있으면 · 나눈 조각들이 모두 끝났는데 합이 나누기 전 행을 다 담지 못하면 그 날짜는
**미완**(:attr:`KisEventsProvider.vi_days`, manifest ``skipped``)이다. 가장 잘게 나눠도 꽉 차면 역시 미완(뒤쪽 미수집).
매 쪽의 응답 헤더 ``tr_cont`` 원문을 계보(``source_revisions``)에 남긴다.

* ``source_event_id`` = ``<TR>:<(요청 날짜·심볼 + 행 원문) 정규 JSON sha256 앞 32자>`` — 원천이 고유 번호를 주지 않는다.
  같은 행을 다시 받으면 재관측, 칸 하나라도 바뀌면 새 사건(무엇이 무엇을 고쳤는지 원문이 말하지 않아 잇지 않는다).
* 시각: 원천이 게시 시각을 주지 않는다 → 처음 받은 순간(``EXACT``). VI 발동 시각·권리 기준일은 payload 의 원문 칸
  (``occurred_at_ns`` = None — 칸 이름을 모르는 채 시각을 지어내지 않는다).
* ``instrument_id`` = symbol master 영구 id — 수집 시작 순간에 판정(권리는 유니버스의 거래소 venue 로). 판정 실패는 행
  없음 + 사유.

판단 권한 0.
"""

from __future__ import annotations

import hashlib
import re
import time
from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass, field
from datetime import date, datetime, timedelta, timezone
from typing import Any

from ..normalize.events import canonical_json, event_row
from .base import CallBudget, ProviderError, RawBatch, RawPayload, RawRequest, payload_sha256
from .kis import KisQuoteClient
from .symbols import resolve_many

VI = ("/uapi/domestic-stock/v1/quotations/inquire-vi-status", "FHPST01390000")
RIGHTS = ("/uapi/overseas-price/v1/quotations/rights-by-ice", "HHDFS78330900")
#: 1.1.0 (2026-10-04) = VI 쪽 나누기 · payload ``vi`` 뜻 칸 · ``occurred_at_ns``.
PROVIDER_VERSION = "1.1.0"
#: VI 응답의 종목코드 칸 후보(앞의 것부터). 2026-10-03 실수집 = ``mksc_shrn_iscd``.
VI_SYMBOL_FIELDS = ("mksc_shrn_iscd", "stck_shrn_iscd", "shrn_iscd")
#: 2026-10-03 실수집 VI 응답 행의 칸 전부(142행 모두 같은 13칸).
VI_ROW_FIELDS = (
    "bsop_date",
    "cntg_vi_hour",
    "hts_kor_isnm",
    "mksc_shrn_iscd",
    "vi_cls_code",
    "vi_cncl_hour",
    "vi_count",
    "vi_dmc_dprt",
    "vi_dmc_stnd_prc",
    "vi_dprt",
    "vi_kind_code",
    "vi_prc",
    "vi_stnd_prc",
)
#: 뜻 붙인 칸의 근거 등급 — 저장소에 응답 문서가 없다.
VI_MAPPING = "NOT_VERIFIED"
#: ``vi_kind_code`` → (정적 기준가 0 아님, 동적 기준가 0 아님) — 실관측 142행의 대응.
VI_KIND_BASES = {"1": (True, False), "2": (False, True), "3": (True, True)}
#: 한 쪽의 VI 행 수 관측치 — 2026-10-03 실수집 5일 모두 1쪽 30행(lake 행 + 미판정 종목). 마지막 쪽이 이만큼이면 잘렸을 수
#: 있다. [U] 실제 상한이 더 크면 덜 잘린 조회를 한 번 더 나눌 뿐(호출 몇 번), 작게 볼 근거는 없다.
VI_PAGE_ROWS = 30
#: 잘린 조회를 나누는 입력 칸과 값, 나누는 순서(뜻 = ``NOT_VERIFIED``, 실행 중 검증 — 모듈 설명).
VI_SPLITS = (
    ("FID_MRKT_CLS_CODE", ("K", "Q")),
    ("FID_DIV_CLS_CODE", ("1", "2")),
    ("FID_RANK_SORT_CLS_CODE", ("1", "2", "3")),
)
#: 상승/하락 조각(``FID_DIV_CLS_CODE``)이 담아야 할 방향.
VI_DIRECTION_OF_DIV = {"1": "UP", "2": "DOWN"}
ROWS_KEYS = ("output", "output1")
MAX_PAGES = 50
#: kis_vi: 날짜 하나 = 나눔 없이 1회, 다 나누면 1 + 2 + 4 + 12 = 19회(+ 연속조회 쪽). 기본 7일 창(평일 ≤ 6) ≈ 최대 114회.
DEFAULT_MAX_CALLS = {"kis_vi": 400, "kis_us_rights": 400}
MAX_CONSECUTIVE_FAILURES = 5
KST = timezone(timedelta(hours=9))


@dataclass
class NormalizedKisEvents:
    rows: list[dict[str, Any]] = field(default_factory=list)
    unresolved_symbols: list[str] = field(default_factory=list)
    skipped: list[str] = field(default_factory=list)
    source_revisions: list[str] = field(default_factory=list)
    counts: dict[str, int] = field(default_factory=dict)


@dataclass
class ViDay:
    """VI 날짜 하나의 수집 결과. ``complete`` = 모든 조각이 한 쪽 상한 아래로 끝났고 검증을 지났다."""

    calls: int = 0
    raw_rows: int = 0
    complete: bool = False
    notes: list[str] = field(default_factory=list)


def row_digest(scope: Mapping[str, Any], row: Mapping[str, Any]) -> str:
    return hashlib.sha256(
        canonical_json({"scope": dict(scope), "row": dict(row)}).encode("utf-8")
    ).hexdigest()[:32]


def _rows(body: Mapping[str, Any]) -> list[Mapping[str, Any]]:
    for key in ROWS_KEYS:
        block = body.get(key)
        if isinstance(block, Mapping):
            return [block] if block else []
        if isinstance(block, list):
            return [row for row in block if isinstance(row, Mapping) and row]
    return []


def _int(text: Any) -> int | None:
    value = str(text if text is not None else "").strip()
    return int(value) if re.fullmatch(r"[0-9]+", value) else None


def _sign(text: Any) -> int | None:
    value = str(text if text is not None else "").strip()
    if not re.fullmatch(r"[-+]?[0-9]+(\.[0-9]+)?", value):
        return None
    if float(value) == 0:
        return 0
    return -1 if value.startswith("-") else 1


def _kst_ns(ymd: Any, hhmmss: Any) -> int | None:
    day, hour = str(ymd or "").strip(), str(hhmmss or "").strip()
    if not (re.fullmatch(r"[0-9]{8}", day) and re.fullmatch(r"[0-9]{6}", hour)):
        return None
    try:
        local = datetime.strptime(day + hour, "%Y%m%d%H%M%S").replace(tzinfo=KST)
    except ValueError:
        return None
    return int(local.timestamp()) * 1_000_000_000


def vi_fields(row: Mapping[str, Any]) -> dict[str, Any]:
    """VI 원문 행 → 뜻 붙인 칸(모듈 설명 "VI 칸"). 원문을 고치지 않고, 맞춰 볼 수 없는 칸은 None."""
    trigger = _int(row.get("vi_prc"))
    static_base = _int(row.get("vi_stnd_prc"))
    dynamic_base = _int(row.get("vi_dmc_stnd_prc"))
    static = None if static_base is None else static_base > 0
    dynamic = None if dynamic_base is None else dynamic_base > 0
    kind_code = str(row.get("vi_kind_code") or "").strip() or None
    kind_consistent = (
        None
        if kind_code is None or static is None or dynamic is None
        else VI_KIND_BASES.get(kind_code) == (static, dynamic)
    )
    # 방향: 0 아닌 기준가마다 발동가가 같은 쪽이고, 그 괴리율 부호가 같은 쪽일 때만.
    signs: set[int | None] = set()
    for base, divergence in (
        (static_base, row.get("vi_dprt")),
        (dynamic_base, row.get("vi_dmc_dprt")),
    ):
        if base is None or base == 0:
            continue
        if trigger is None:
            signs.add(None)
            continue
        by_price = (trigger > base) - (trigger < base)
        signs.add(by_price if _sign(divergence) == by_price else None)
    direction = {frozenset({1}): "UP", frozenset({-1}): "DOWN"}.get(frozenset(signs))
    triggered_at = _kst_ns(row.get("bsop_date"), row.get("cntg_vi_hour"))
    released_at = _kst_ns(row.get("bsop_date"), row.get("vi_cncl_hour"))
    if released_at is not None and (triggered_at is None or released_at < triggered_at):
        released_at = None
    return {
        "mapping": VI_MAPPING,
        "kind_code": kind_code,
        "static": static,
        "dynamic": dynamic,
        "kind_consistent": kind_consistent,
        "trigger_price": trigger,
        "static_base_price": static_base,
        "static_divergence_pct": row.get("vi_dprt"),
        "dynamic_base_price": dynamic_base,
        "dynamic_divergence_pct": row.get("vi_dmc_dprt"),
        "direction": direction,
        "triggered_at_ns": triggered_at,
        "released_at_ns": released_at,
        "count_of_day": _int(row.get("vi_count")),
        "status_code": row.get("vi_cls_code"),
        "not_in_source": ["last_price_before", "single_price_fill"],
    }


def vi_symbol(row: Mapping[str, Any]) -> str | None:
    for name in VI_SYMBOL_FIELDS:
        text = str(row.get(name) or "").strip()
        if text:
            return text if re.fullmatch(r"[0-9A-Z]{6}", text) else None
    return None


class KisEventsProvider:
    """``kis_vi`` · ``kis_us_rights`` — `ProviderAdapter` 구현(``fetch`` → ``normalize_report``)."""

    version = PROVIDER_VERSION

    def __init__(
        self,
        provider_id: str,
        client: KisQuoteClient,
        *,
        symbol_master: str | None,
        symbol_provider: str = "kis",
        budget: CallBudget,
        now_ns: Callable[[], int] = time.time_ns,
        back_days: int = 0,
        ahead_days: int = 90,
        members: Sequence[tuple[str, str]] = (),
        dates: Sequence[date] | None = None,
    ) -> None:
        if provider_id not in DEFAULT_MAX_CALLS:
            raise ProviderError(f"모르는 provider: {provider_id}")
        if back_days < 0 or ahead_days < 0 or back_days + ahead_days > 400:
            raise ProviderError("back_days·ahead_days 는 0 이상, 합 400 이하")
        if provider_id == "kis_us_rights" and not members:
            raise ProviderError("kis_us_rights: 물을 종목(유니버스)이 0")
        self.provider_id = provider_id
        self.market = "KR" if provider_id == "kis_vi" else "US"
        self._client = client
        self.symbol_master = symbol_master
        self.symbol_provider = symbol_provider
        self.budget = budget
        self._now_ns = now_ns
        self.back_days = back_days
        self.ahead_days = ahead_days
        #: (심볼, KIS 거래소 코드 = symbol master venue) — 권리만.
        self.members = list(members)
        #: kis_vi: 물을 날짜(주어지면 ``back_days`` 창 대신 — 재개 가능한 재수집). 주말은 묻지 않는다.
        self.dates = None if dates is None else sorted(set(dates))
        self.failures: list[str] = []
        #: kis_vi: 날짜(ISO)별 수집 결과.
        self.vi_days: dict[str, ViDay] = {}
        self.started_ns = int(now_ns())

    # ── fetch ──────────────────────────────────────────────────────────────
    def fetch(self, request: RawRequest) -> RawBatch:
        if request.market != self.market:
            raise ProviderError(f"{self.provider_id} 는 {self.market} 이다")
        day = date.fromisoformat(request.date_iso)
        payloads: list[RawPayload] = []
        if self.provider_id == "kis_vi":
            targets = (
                self.dates
                if self.dates is not None
                else [day - timedelta(days=back) for back in range(self.back_days, -1, -1)]
            )
            for target in targets:
                if target.weekday() >= 5:
                    continue
                payloads.extend(self._vi_pages(target))
        else:
            start = (day - timedelta(days=self.back_days)).strftime("%Y%m%d")
            end = (day + timedelta(days=self.ahead_days)).strftime("%Y%m%d")
            failures = 0
            for symbol, excd in self.members:
                if not self.budget.take():
                    self.failures.append(
                        f"호출 예산 {self.budget.limit}회 소진 — {symbol} 부터 미수집"
                    )
                    break
                params = {"NCOD": "US", "SYMB": symbol, "ST_YMD": start, "ED_YMD": end}
                try:
                    body = self._client.get(*RIGHTS, params)
                except ProviderError as exc:
                    self.failures.append(f"{symbol}: 호출 실패 — {exc}")
                    failures += 1
                    if failures >= MAX_CONSECUTIVE_FAILURES and not payloads:
                        raise ProviderError(
                            f"{RIGHTS[1]}: 처음 {failures}종목 연속 실패 — {exc}"
                        ) from exc
                    continue
                failures = 0
                payloads.append(
                    RawPayload(
                        f"{RIGHTS[1]}:{symbol}:{excd}",
                        params,
                        body,
                        payload_sha256(body),
                        int(self._now_ns()),
                    )
                )
        if not payloads and self.failures:
            raise ProviderError(
                f"{self.provider_id}: 받은 응답 0 — {' · '.join(self.failures[:5])}"
            )
        return RawBatch(self.provider_id, self.version, request, tuple(payloads))

    def _vi_pages(self, target: date) -> list[RawPayload]:
        """날짜 하나의 VI 응답 전부(모듈 설명 "쪽 나누기"). 결과는 :attr:`vi_days`."""
        params = {
            "FID_DIV_CLS_CODE": "0",
            "FID_COND_SCR_DIV_CODE": "20139",
            "FID_MRKT_CLS_CODE": "0",
            "FID_INPUT_ISCD": "",
            "FID_RANK_SORT_CLS_CODE": "0",
            "FID_INPUT_DATE_1": target.strftime("%Y%m%d"),
            "FID_TRGT_CLS_CODE": "",
            "FID_TRGT_EXLS_CLS_CODE": "",
        }
        day = self.vi_days.setdefault(target.isoformat(), ViDay())
        pages: list[RawPayload] = []
        _digests, complete = self._vi_slice(target, params, 0, "all", day, pages)
        day.complete = complete
        if not complete:
            self.failures.append(f"VI {target}: 미완 — {' · '.join(day.notes[:5])}")
        return pages

    def _vi_slice(
        self,
        target: date,
        params: dict[str, str],
        level: int,
        label: str,
        day: ViDay,
        out: list[RawPayload],
    ) -> tuple[set[str], bool]:
        """조각 하나(연속조회 쪽 전부) → (행 digest 들, 끝났나). 마지막 쪽이 :data:`VI_PAGE_ROWS` 행이면 다음 칸으로
        나눠 다시 묻는다. 입력 칸이 결과를 거르지 않아도(나눈 조각 = 나누기 전) 끝남 판정은 맞다 — 그 칸이 없는 셈이라 호출만
        더 쓴다. 끝남 = 가장 아래 조각들이 모두 한 쪽 상한 아래로 끝나고, 각 층에서 조각들의 합이 나누기 전 행을 다 담을 때."""
        scope = {"date": target.isoformat()}
        expected = VI_DIRECTION_OF_DIV.get(params["FID_DIV_CLS_CODE"])
        digests: set[str] = set()
        seen_pages: set[str] = set()
        last_rows = 0
        more = False
        for page in range(MAX_PAGES):
            if not self.budget.take():
                day.notes.append(
                    f"{label}: 호출 예산 {self.budget.limit}회 소진 — {page + 1}쪽부터 미수집"
                )
                return digests, False
            day.calls += 1
            try:
                body, more = self._client.get_page(*VI, params, next_page=page > 0)
            except ProviderError as exc:
                day.notes.append(f"{label}: 호출 실패({page + 1}쪽) — {exc}")
                return digests, False
            header = getattr(self._client, "last_tr_cont", None)
            sha = payload_sha256(body)
            if sha in seen_pages:
                day.notes.append(f"{label}: {page + 1}쪽이 앞 쪽과 같다(연속조회 루프)")
                more = False
                break
            seen_pages.add(sha)
            rows = _rows(body)
            last_rows = len(rows)
            day.raw_rows += last_rows
            wrong = 0
            for row in rows:
                digests.add(row_digest(scope, row))
                if expected is not None and vi_fields(row)["direction"] not in (None, expected):
                    wrong += 1
            out.append(
                RawPayload(
                    f"{VI[1]}:{target.isoformat()}:{label}:{page + 1}:tr_cont={header or '-'}",
                    dict(params),
                    body,
                    sha,
                    int(self._now_ns()),
                )
            )
            if wrong:
                day.notes.append(
                    f"{label}: {expected} 조각에 반대 방향 행 {wrong}개 — FID_DIV_CLS_CODE 의 뜻이 다르다"
                )
                return digests, False
            if not more:
                break
        else:
            day.notes.append(f"{label}: {MAX_PAGES}쪽을 넘는다")
            last_rows = VI_PAGE_ROWS
        if last_rows < VI_PAGE_ROWS:
            return digests, True
        if level >= len(VI_SPLITS):
            day.notes.append(
                f"{label}: 가장 잘게 나눈 조회도 {last_rows}행(한 쪽 상한) — 뒤쪽 미수집"
            )
            return digests, False
        name, values = VI_SPLITS[level]
        union: set[str] = set()
        complete = True
        for value in values:
            child, done = self._vi_slice(
                target, {**params, name: value}, level + 1, f"{label}.{value}", day, out
            )
            union |= child
            complete = complete and done
        if complete and not digests <= union:
            day.notes.append(
                f"{label}: {name} 로 나눈 조각의 합이 나누기 전 행 {len(digests - union)}개를 담지 못한다"
            )
            complete = False
        return digests | union, complete

    # ── normalize ──────────────────────────────────────────────────────────
    def normalize(self, raw: RawBatch) -> list[dict[str, Any]]:
        return self.normalize_report(raw).rows

    def normalize_report(self, raw: RawBatch) -> NormalizedKisEvents:
        report = NormalizedKisEvents(skipped=list(self.failures))
        candidates: list[tuple[str, str | None, dict[str, Any], str, int, int | None]] = []
        seen: set[str] = set()
        no_symbol = 0
        for payload in raw.payloads:
            tr_id, _, rest = payload.endpoint.partition(":")
            report.source_revisions.append(f"kis:{payload.endpoint}:{payload.sha256[:16]}")
            if tr_id == VI[1]:
                target = rest.split(":")[0]
                for row in _rows(payload.body):
                    symbol = vi_symbol(row)
                    if symbol is None:
                        no_symbol += 1
                        continue
                    event = f"{tr_id}:{row_digest({'date': target}, row)}"
                    if event in seen:
                        continue
                    seen.add(event)
                    fields = vi_fields(row)
                    payload_json = {"date": target, "row": dict(row), "vi": fields}
                    occurred = fields["triggered_at_ns"]
                    if occurred is not None and occurred > payload.fetched_at_ns:
                        occurred = None
                    candidates.append(
                        (symbol, None, payload_json, event, payload.fetched_at_ns, occurred)
                    )
            elif tr_id == RIGHTS[1]:
                symbol, excd = rest.split(":")
                for row in _rows(payload.body):
                    event = f"{tr_id}:{row_digest({'symbol': symbol}, row)}"
                    if event in seen:
                        continue
                    seen.add(event)
                    payload_json = {"symbol": symbol, "excd": excd, "row": dict(row)}
                    candidates.append(
                        (symbol, excd, payload_json, event, payload.fetched_at_ns, None)
                    )
            else:
                raise ValueError(f"모르는 응답: {payload.endpoint}")
        resolved, unresolved = resolve_many(
            self.symbol_master,
            self.market,
            {(s, v) for s, v, _p, _e, _t, _o in candidates},
            provider=self.symbol_provider,
            at_ns=self.started_ns,
        )
        report.unresolved_symbols = unresolved
        kind = "VI_TRIGGER" if self.provider_id == "kis_vi" else "CORPORATE_RIGHT"
        for symbol, venue, payload_json, event, received, occurred in candidates:
            instrument = resolved.get((symbol, venue))
            if instrument is None:
                continue
            report.counts[kind] = report.counts.get(kind, 0) + 1
            report.rows.append(
                event_row(
                    source_id=self.provider_id,
                    source_event_id=event,
                    event_kind=kind,
                    source_event_kind=VI[1] if kind == "VI_TRIGGER" else RIGHTS[1],
                    instrument_id=instrument,
                    payload=payload_json,
                    ingested_at_ns=received,
                    available_at_ns=received,
                    occurred_at_ns=occurred,
                )
            )
        if no_symbol:
            report.skipped.append(
                f"종목코드 칸({'·'.join(VI_SYMBOL_FIELDS)})이 없거나 6자리가 아닌 VI 행 {no_symbol}개 — 행 없음"
            )
        report.source_revisions = sorted(set(report.source_revisions))
        return report


__all__ = [
    "DEFAULT_MAX_CALLS",
    "PROVIDER_VERSION",
    "RIGHTS",
    "VI",
    "VI_MAPPING",
    "VI_PAGE_ROWS",
    "VI_ROW_FIELDS",
    "VI_SPLITS",
    "VI_SYMBOL_FIELDS",
    "KisEventsProvider",
    "NormalizedKisEvents",
    "ViDay",
    "row_digest",
    "vi_fields",
    "vi_symbol",
]
