"""LuxAlgo ``market-trackers-data``(CC0) 일별 덤프 → lake ``events``·``features`` (DAT-24 US ①, 관측 전용 · 가중 0).

원천: GitHub ``LuxAlgo/market-trackers-data`` (CI 가 매일 1차 출처를 정규화해 올리는 공개 덤프, 라이선스 CC0-1.0).
레이아웃(저장소 README·llms.txt, 2026-10-03 실독): ``<exportDir>/<YYYY>/<YYYY-MM-DD>.json`` = **그 UTC 날짜에 수집된 행**의 하루
델타(최근 며칠은 늦게 온 행 때문에 다시 써질 수 있다), 루트 ``manifest.json`` = 데이터셋별 행 수·마지막 수집·``stale``·
``schemaVersion``. 행 모양 = 파이프라인 저장소 ``packages/core/src/schema/*.ts``(zod, schemaVersion 2) — 행마다
``provenance.sourceUrl``(1차 문서 딥링크)·``retrievedAt``·``parser``·``confidence``.

| 묶음 | 디렉터리 | lake | 식별·종목 |
|---|---|---|---|
| ``insider`` | ``insider/transactions`` | events ``INSIDER_TRANSACTION`` | ``id`` · ``ticker`` |
| ``thirteenf`` | ``thirteenf/holdings`` | events ``INSTITUTIONAL_HOLDING`` | ``id`` · ``ticker``(CUSIP 해석, 없으면 미판정) |
| ``congress`` | ``congress/trades`` | events ``CONGRESS_TRADE`` | ``id`` · ``ticker`` |
| ``fed`` | ``fed/communications`` | events ``FED_COMMUNICATION`` (종목 없음 → ``market=GLOBAL``) | ``id`` |
| ``fda`` | ``fda/approvals`` | events ``FDA_APPLICATION`` | ``id@티커`` · ``sponsor.tickers`` 마다 |
| ``trials`` | ``clinical-trials/studies`` | events ``CLINICAL_TRIAL`` | ``id@티커`` · ``sponsor.tickers`` 마다 |
| ``contracts``·``grants`` | ``contracts/awards``·``grants/awards`` | events ``GOV_CONTRACT_AWARD``·``GOV_GRANT_AWARD`` | ``id@티커`` · ``recipient.tickers`` |
| ``lobbying`` | ``lobbying/filings`` | events ``LOBBYING_FILING`` | ``id@티커`` · ``client.tickers`` |
| ``shortvol`` | ``short-volume/daily`` | features 종목 ``us_shvol__<시장>_{short_volume,short_exempt_volume,total_volume}`` (QTY) | ``ticker`` · 거래일 개장 라벨 |
| ``wiki`` | ``wiki/pageviews`` | features 종목 ``us_wiki__<프로젝트>_<문서>_views`` (QTY) | ``tickers`` 마다 · UTC 하루 시작 라벨 |
| ``cot`` | ``cot/legacy-futures`` | features 시장 ``MKT:US`` ``cot_<계약코드>_<칸>`` (QTY) | 보고일 16:00 ET 라벨 |

* payload = 덤프 행 **원문 그대로**(소수는 원문 숫자 표기 문자열 — JSON 수의 직렬화가 언어마다 달라 같은 행이 두 해시가
  되지 않게). 이벤트 판정·호재/악재·점수 없음. ``shortRatio`` 는 원천도 "산술일 뿐"이라 하므로 싣지 않는다(재계산 가능).
* **가용 시각**: 행의 1차 공시 시각은 날짜뿐(``filedAt``·``statusDate``·``date``) → 정확한 순간이 아니다. 우리가 알 수 있었던
  순간 = **덤프 공개 시각**: 그 델타 파일의 마지막 커밋 시각(GitHub commits API) + :data:`PUBLISH_MARGIN_NS`(CI 커밋 → 푸시
  지연의 보수적 여유), 수신 순간을 넘지 않는다. 커밋 시각을 못 얻으면 수신 순간(사유). 원 공시 시각이 정확한 순간으로
  주어지는 행이 생기면 둘 중 늦은 것(:func:`available_of`).
* 종목 판정 = 수집 시작 순간(덤프 티커 = 파이프라인의 현재 큐레이션 맵) · 판정 못 한 행 = 행 없음 + 사유. 백필(``--days``
  큰 값)은 그 사이 티커가 재사용됐을 위험이 있어 manifest 에 남긴다.
* COT 덤프는 2026-09-07 manifest 기준 ``rows 0 · stale`` — 정규화는 갖추되 실제 COT 는 CFTC 직접 원천(``cftc_cot``)이 채운다.
  두 원천은 같은 feature id 를 쓰고(같은 1차 자료), 값이 다르면 첫 수신이 서고 충돌로 남는다.
"""

from __future__ import annotations

import json
from collections.abc import Callable, Iterable, Mapping
from datetime import UTC, date, datetime, timedelta
from typing import Any

from ...normalize.events import event_row
from ...normalize.features import instrument_feature_row, market_feature_row
from ...normalize.relations import exact_decimal
from ..base import ProviderError, as_text
from ..open_data import (
    Collected,
    Pending,
    day_of,
    decimal_text,
    iso_instant_ns,
    label_or_skip,
    token,
    us_close_label_ns,
    us_open_ns,
    utc_day_ns,
)
from ..public_http import Fetched, PublicHttp

SOURCE_ID = "luxalgo_mt"
PROVIDER_VERSION = "1.0.0"
REPO = "LuxAlgo/market-trackers-data"
RAW_BASE = "https://raw." + "githubusercontent.com/" + REPO + "/main/"
COMMITS_API = "https://api.github.com/repos/" + REPO + "/commits"
KNOWN_SCHEMA_VERSION = 2
#: CI 커밋 시각 → 공개(푸시) 사이의 보수적 여유. 일별 덤프라 판단에 쓰기 전 확정 여유보다 작다.
PUBLISH_MARGIN_NS = 15 * 60 * 1_000_000_000
DEFAULT_DAYS = 3
MAX_DAYS = 400
#: 묶음 → (manifest 데이터셋 키, exportDir).
DATASETS: dict[str, tuple[str, str]] = {
    "insider": ("insider-transactions", "insider/transactions"),
    "thirteenf": ("thirteenf-holdings", "thirteenf/holdings"),
    "congress": ("congress-trades", "congress/trades"),
    "fed": ("fed-communications", "fed/communications"),
    "fda": ("fda-approvals", "fda/approvals"),
    "trials": ("clinical-trials", "clinical-trials/studies"),
    "contracts": ("gov-contracts", "contracts/awards"),
    "grants": ("gov-grants", "grants/awards"),
    "lobbying": ("lobbying-filings", "lobbying/filings"),
    "shortvol": ("short-volume", "short-volume/daily"),
    "wiki": ("wiki-pageviews", "wiki/pageviews"),
    "cot": ("cot-reports", "cot/legacy-futures"),
}
EVENT_KINDS = {
    "insider": "INSIDER_TRANSACTION",
    "thirteenf": "INSTITUTIONAL_HOLDING",
    "congress": "CONGRESS_TRADE",
    "fed": "FED_COMMUNICATION",
    "fda": "FDA_APPLICATION",
    "trials": "CLINICAL_TRIAL",
    "contracts": "GOV_CONTRACT_AWARD",
    "grants": "GOV_GRANT_AWARD",
    "lobbying": "LOBBYING_FILING",
}
#: 여러 티커에 걸치는 묶음 — 행의 티커 목록이 있는 자리.
TICKER_LISTS = {
    "fda": ("sponsor", "tickers"),
    "trials": ("sponsor", "tickers"),
    "contracts": ("recipient", "tickers"),
    "grants": ("recipient", "tickers"),
    "lobbying": ("client", "tickers"),
}
SHORT_VOLUME_FIELDS = (
    ("shortVolume", "short_volume"),
    ("shortExemptVolume", "short_exempt_volume"),
    ("totalVolume", "total_volume"),
)
COT_FIELDS = (
    ("openInterest", "open_interest"),
    ("commercialLong", "commercial_long"),
    ("commercialShort", "commercial_short"),
    ("nonCommercialLong", "noncommercial_long"),
    ("nonCommercialShort", "noncommercial_short"),
    ("nonReportableLong", "nonreportable_long"),
    ("nonReportableShort", "nonreportable_short"),
)


def parse_rows(body: bytes) -> list[Mapping[str, Any]]:
    """한 줄 JSON 배열. 소수는 원문 숫자 표기 문자열로(정수·참거짓·null 은 그대로)."""
    try:
        parsed = json.loads(body.decode("utf-8"), parse_float=str)
    except (UnicodeDecodeError, ValueError) as exc:
        raise ProviderError(
            f"market-trackers 델타가 JSON 배열이 아니다 ({type(exc).__name__})"
        ) from None
    if not isinstance(parsed, list):
        raise ProviderError("market-trackers 델타가 배열이 아니다")
    return [row for row in parsed if isinstance(row, Mapping)]


def available_of(published_ns: int, received_ns: int, primary_ns: int | None = None) -> int:
    """덤프 공개(+여유)와 원 공시 중 늦은 것, 수신 순간 이하."""
    candidate = published_ns
    if primary_ns is not None and primary_ns > candidate:
        candidate = primary_ns
    return min(candidate, received_ns)


def window(today: date, days: int) -> list[date]:
    if not 1 <= days <= MAX_DAYS:
        raise ProviderError(f"--days 는 1~{MAX_DAYS}")
    return [today - timedelta(days=offset) for offset in range(days)]


class MarketTrackersSource:
    """덤프 → `Collected`(이벤트·feature 행 또는 판정 대기)."""

    def __init__(
        self,
        http: PublicHttp,
        *,
        datasets: Iterable[str] | None = None,
        days: int = DEFAULT_DAYS,
        now_ns: Callable[[], int],
    ) -> None:
        names = list(datasets) if datasets else list(DATASETS)
        unknown = [n for n in names if n not in DATASETS]
        if unknown:
            raise ProviderError(
                f"모르는 market-trackers 묶음: {unknown} (가능: {', '.join(DATASETS)})"
            )
        self.datasets = names
        self.days = days
        self._http = http
        self._now_ns = now_ns
        self._commit_api_ok = True

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        started = int(self._now_ns())
        today = datetime.fromtimestamp(started / 1e9, UTC).date()
        days = window(today, self.days)
        if self.days > 7:
            out.note(
                f"백필 {self.days}일 — 덤프 티커는 현재 큐레이션 맵이라 그 사이 재사용된 티커는 오늘의 주인에게 붙을 수 있다"
            )
        manifest = self._http.get(RAW_BASE + "manifest.json")
        out.revisions.append(f"{SOURCE_ID}:manifest.json:{manifest.sha256[:16]}")
        self._read_manifest(manifest, out)
        for name in self.datasets:
            _key, export_dir = DATASETS[name]
            for day in days:
                path = f"{export_dir}/{day.year:04d}/{day.isoformat()}.json"
                fetched = self._http.get(RAW_BASE + path, allow=(404,))
                if fetched.status == 404:
                    out.note(f"{name} {day}: 그날 델타 파일 없음(수집 0 또는 미게시)")
                    continue
                revision = f"{SOURCE_ID}:{path}:{fetched.sha256[:16]}"
                out.revisions.append(revision)
                published, basis = self._published(path, fetched)
                if basis != "commit":
                    out.note(f"{name} {day}: 덤프 커밋 시각을 못 얻었다 — 가용 시각 = 수신 순간")
                rows = parse_rows(fetched.body or b"")
                normalize_rows(name, rows, out, published, fetched.received_ns, revision)
        out.calls = self._http.calls
        return out

    def _read_manifest(self, fetched: Fetched, out: Collected) -> None:
        try:
            manifest = json.loads((fetched.body or b"").decode("utf-8"))
        except (UnicodeDecodeError, ValueError):
            raise ProviderError("market-trackers manifest.json 이 JSON 이 아니다") from None
        version = manifest.get("schemaVersion") if isinstance(manifest, Mapping) else None
        if version != KNOWN_SCHEMA_VERSION:
            out.note(
                f"manifest schemaVersion {version!r} ≠ 알려진 {KNOWN_SCHEMA_VERSION} — 행 모양이 바뀌었을 수 있다(필수 칸 없는 행은 사유와 함께 버림)"
            )
        datasets = manifest.get("datasets") if isinstance(manifest, Mapping) else None
        out.note(f"manifest generatedAt={manifest.get('generatedAt')!r}")
        for name in self.datasets:
            entry = datasets.get(DATASETS[name][0]) if isinstance(datasets, Mapping) else None
            if not isinstance(entry, Mapping):
                out.note(f"{name}: manifest 에 데이터셋이 없다")
                continue
            if entry.get("stale"):
                out.note(
                    f"{name}: manifest stale=true (rows={entry.get('rows')}, lastIngestedAt={entry.get('lastIngestedAt')!r})"
                )

    def _published(self, path: str, fetched: Fetched) -> tuple[int, str]:
        """그 파일의 마지막 커밋 시각 + 여유(수신 이하), 못 얻으면 (수신, 'receipt')."""
        if not self._commit_api_ok:
            return fetched.received_ns, "receipt"
        try:
            commits = self._http.get(
                COMMITS_API,
                params={"path": path, "per_page": "1"},
                headers={"Accept": "application/vnd.github+json"},
            )
            parsed = json.loads((commits.body or b"").decode("utf-8"))
            stamp = parsed[0]["commit"]["committer"]["date"]
        except (ProviderError, ValueError, KeyError, IndexError, TypeError, UnicodeDecodeError):
            # 한도(시간당 60)·형식 문제 — 이 실행의 나머지 파일도 수신 순간으로(같은 실패를 되풀이하지 않는다).
            self._commit_api_ok = False
            return fetched.received_ns, "receipt"
        committed = iso_instant_ns(str(stamp))
        if committed is None:
            return fetched.received_ns, "receipt"
        return min(committed + PUBLISH_MARGIN_NS, fetched.received_ns), "commit"


def _ticker(text: Any) -> str | None:
    value = as_text(text).upper()
    return value or None


def _event(
    name: str,
    row: Mapping[str, Any],
    *,
    source_event_id: str,
    source_event_kind: str,
    available: int,
    received: int,
    instrument_id: str | None,
    revision: str,
) -> dict[str, Any]:
    out = event_row(
        source_id=SOURCE_ID,
        source_event_id=source_event_id,
        event_kind=EVENT_KINDS[name],
        source_event_kind=source_event_kind,
        instrument_id=instrument_id,
        payload=row,
        ingested_at_ns=received,
        available_at_ns=available,
        quality="HEALTHY" if not _needs_review(row) else "DEGRADED",
    )
    out["_rev"] = revision
    return out


def _needs_review(row: Mapping[str, Any]) -> bool:
    provenance = row.get("provenance")
    return isinstance(provenance, Mapping) and bool(provenance.get("needsReview"))


def _kind_of(name: str, row: Mapping[str, Any]) -> str:
    def part(key: str) -> str:
        return as_text(row.get(key)) or "-"

    if name == "insider":
        derivative = ":D" if row.get("isDerivative") else ""
        return f"MT:insider:{part('formType')}:{as_text(row.get('code')) or 'HOLDING'}{derivative}"
    if name == "thirteenf":
        return f"MT:13f:{part('shareType')}:{part('putCall')}"
    if name == "congress":
        return f"MT:congress:{part('chamber')}:{part('side')}:{part('assetType')}"
    if name == "fed":
        return f"MT:fed:{part('type')}"
    if name == "fda":
        return f"MT:fda:{part('submissionType')}:{part('submissionStatus')}"
    if name == "trials":
        return f"MT:trial:{part('phase')}:{part('overallStatus')}"
    if name in ("contracts", "grants"):
        return f"MT:{name}:{part('awardType')}"
    return f"MT:lobbying:{part('filingType')}"


def normalize_rows(
    name: str,
    rows: list[Mapping[str, Any]],
    out: Collected,
    published: int,
    received: int,
    revision: str,
) -> None:
    """한 델타 파일의 행 → 이벤트/feature 행(판정 없는 것) 또는 판정 대기."""
    available = available_of(published, received)
    missing_id = no_ticker = 0
    for row in rows:
        row_id = as_text(row.get("id"))
        if not row_id:
            missing_id += 1
            continue
        if name in EVENT_KINDS:
            kind = _kind_of(name, row)
            if name == "fed":
                out.add(
                    "events",
                    [
                        _event(
                            name,
                            row,
                            source_event_id=row_id,
                            source_event_kind=kind,
                            available=available,
                            received=received,
                            instrument_id=None,
                            revision=revision,
                        )
                    ],
                )
                continue
            if name in TICKER_LISTS:
                holder, key = TICKER_LISTS[name]
                block = row.get(holder)
                tickers = block.get(key) if isinstance(block, Mapping) else None
                symbols = sorted({t for t in (_ticker(x) for x in (tickers or [])) if t})
            else:
                symbol = _ticker(row.get("ticker"))
                symbols = [symbol] if symbol else []
            if not symbols:
                no_ticker += 1
                continue
            for symbol in symbols:
                event_id = row_id if name not in TICKER_LISTS else f"{row_id}@{symbol}"

                def make(ids, row=row, event_id=event_id, kind=kind):
                    return [
                        _event(
                            name,
                            row,
                            source_event_id=event_id,
                            source_event_kind=kind,
                            available=available,
                            received=received,
                            instrument_id=ids[0],
                            revision=revision,
                        )
                    ]

                out.pending.append(
                    Pending("events", ((symbol, None),), make, (True,), f"{name}:{event_id}")
                )
        elif name == "shortvol":
            _short_volume(row, out, available, received, revision)
        elif name == "wiki":
            _wiki(row, out, available, received, revision)
        elif name == "cot":
            _cot(row, out, available, received, revision)
    if missing_id:
        out.note(f"{name}: id 없는 행 {missing_id}개 — 버림(식별 없는 사건을 만들지 않는다)")
    if no_ticker:
        out.note(f"{name}: 티커 없는(미해석) 행 {no_ticker}개 — 종목 판정 불가, 행 없음")


def _qty_rows(
    make_row: Callable[..., dict[str, Any]],
    fields: Iterable[tuple[str, str]],
    row: Mapping[str, Any],
    prefix: str,
    ts_ns: int,
    available: int,
    revision: str,
) -> list[dict[str, Any]]:
    out = []
    for source_key, name in fields:
        number = decimal_text(row.get(source_key))
        exact = exact_decimal(number) if number is not None else None
        if number is not None and number < 0:
            exact = None
        built = make_row(
            f"{prefix}{name}",
            ts_ns,
            available,
            kind="QTY",
            raw=exact[0] if exact else None,
            scale=exact[1] if exact else None,
            quality=None if exact else "MISSING",
        )
        built["_rev"] = revision
        out.append(built)
    return out


def _short_volume(row, out: Collected, available: int, received: int, revision: str) -> None:
    day = day_of(row.get("date"))
    symbol = _ticker(row.get("ticker"))
    market = as_text(row.get("market"))
    if day is None or not symbol or not market:
        out.note(f"shortvol: 날짜·티커·시장 없는 행 — 버림 ({as_text(row.get('id'))})")
        return
    ts_ns = label_or_skip(out, f"shortvol {symbol}", day, us_open_ns)
    if ts_ns is None:
        return
    prefix = f"us_shvol__{token(market)}_"

    def make(ids):
        return _qty_rows(
            lambda fid, ts, av, **kw: instrument_feature_row(ids[0], fid, ts, max(av, ts), **kw),
            SHORT_VOLUME_FIELDS,
            row,
            prefix,
            ts_ns,
            available,
            revision,
        )

    out.pending.append(
        Pending("features", ((symbol, None),), make, (True,), f"shortvol:{symbol}:{day}")
    )


def _wiki(row, out: Collected, available: int, received: int, revision: str) -> None:
    day = day_of(row.get("day"))
    project, article = as_text(row.get("project")), as_text(row.get("article"))
    tickers = row.get("tickers")
    if day is None or not project or not article:
        out.note(f"wiki: 날짜·프로젝트·문서 없는 행 — 버림 ({as_text(row.get('id'))})")
        return
    symbols = sorted({t for t in (_ticker(x) for x in (tickers or [])) if t})
    if not symbols:
        return
    ts_ns = utc_day_ns(day)
    try:
        feature = f"us_wiki__{token(project)}_{token(article)}_views"
    except ValueError:
        out.note(f"wiki: 문서 이름을 feature 칸으로 못 옮김 — {article!r}")
        return
    views = row.get("views")
    exact = exact_decimal(views) if isinstance(views, int) and views >= 0 else None
    for symbol in symbols:

        def make(ids, symbol=symbol):
            built = instrument_feature_row(
                ids[0],
                feature,
                ts_ns,
                max(available, ts_ns),
                kind="QTY",
                raw=exact[0] if exact else None,
                scale=exact[1] if exact else None,
                quality=None if exact else "MISSING",
            )
            built["_rev"] = revision
            return [built]

        out.pending.append(
            Pending("features", ((symbol, None),), make, (True,), f"wiki:{symbol}:{day}")
        )


def cot_feature_rows(
    contract_code: str,
    values: Mapping[str, Any],
    fields: Iterable[tuple[str, str]],
    ts_ns: int,
    available: int,
    revision: str,
) -> list[dict[str, Any]]:
    """COT 한 계약·한 주 → ``MKT:US`` 행(``cot_<계약코드>_<칸>``). CFTC 직접 원천(`cftc_cot`)과 공용."""
    prefix = f"cot_{token(contract_code)}_"
    return _qty_rows(
        lambda fid, ts, av, **kw: market_feature_row("US", fid, ts, max(av, ts), **kw),
        fields,
        values,
        prefix,
        ts_ns,
        available,
        revision,
    )


def _cot(row, out: Collected, available: int, received: int, revision: str) -> None:
    day = day_of(row.get("reportDate"))
    code = as_text(row.get("contractCode"))
    if day is None or not code:
        out.note(f"cot: 보고일·계약코드 없는 행 — 버림 ({as_text(row.get('id'))})")
        return
    out.add(
        "features",
        cot_feature_rows(code, row, COT_FIELDS, us_close_label_ns(day), available, revision),
    )


__all__ = [
    "COT_FIELDS",
    "DATASETS",
    "DEFAULT_DAYS",
    "EVENT_KINDS",
    "PROVIDER_VERSION",
    "PUBLISH_MARGIN_NS",
    "SOURCE_ID",
    "MarketTrackersSource",
    "available_of",
    "cot_feature_rows",
    "normalize_rows",
    "parse_rows",
]
