"""Cboe 지수 히스토리 CSV(VIX 등) · Put/Call 비율 아카이브 → ``MKT:US`` features (DAT-24 US ⑤, 관측 전용 · 가중 0).

원천(키 없음, Cboe 공개 CDN): 지수 = ``https://cdn.cboe.com/api/global/us_indices/daily_prices/<지수>_History.csv``
(``DATE,OPEN,HIGH,LOW,CLOSE`` 또는 ``DATE,<지수>`` 한 칸, 날짜 ``MM/DD/YYYY`` — 2026-10-03 공개 검색 결과의 파일 머리로 확인:
VIX1D·VVIX·PUT). P/C = ``https://cdn.cboe.com/resources/options/volume_and_call_put_ratios/<파일>.csv`` — 앞에 안내 문단이
붙은 CSV(``DATE`` 로 시작하는 줄이 머리). Cboe 표기상 무료 P/C CSV 는 2019-10-04 에서 끝난 **아카이브**다(현재 일별 P/C 는
여기서 나오지 않는다 — 관측 계열은 이력 채움 한 번).

* feature = ``cboe_<지수>_<칸>``(지수, STAT) · ``cboe_pc_<파일>_<칸>``(P/C, 거래량 = QTY · 비율 = STAT). 칸 이름 = 머리 원문을
  소문자·밑줄로(``P/C Ratio`` → ``p_c_ratio``). ``ts_ns`` = 그 날짜 US 정규장 개장 라벨(일봉과 같은 규칙, 거래일 아닌 날 = 사유).
* 가용 시각 = **수신 순간**(CSV 는 행마다 게시 시각을 주지 않는다 — 서버 ``Last-Modified`` 는 파일 전체의 마지막 갱신이라
  옛 행의 게시 시각이 아니다). 그래서 첫 수신이 서고, 이력 채움은 채운 날짜가 가용 시각이다(과거 판단에 쓰이지 않는다).
* 매일 실행은 ``--since-days``(기본 10일) 안의 날짜만 행으로 — 파일은 통째로 오지만 수백 개 월 파티션을 매일 다시 읽지 않게.
  ``--backfill`` = 전 구간.
* 빈 칸·``0``이 아닌 비수치 = MISSING 행. 같은 날짜가 두 번이면 첫 행.
"""

from __future__ import annotations

import csv
import io
from collections.abc import Callable, Iterable
from datetime import UTC, date, datetime, timedelta

from ...normalize.features import market_feature_row
from ...normalize.relations import exact_decimal
from ..base import ProviderError
from ..open_data import Collected, day_of, decimal_text, label_or_skip, token, us_open_ns
from ..public_http import PublicHttp

SOURCE_ID = "cboe"
PROVIDER_VERSION = "1.0.0"
INDEX_URL = "https://cdn.cboe.com/api/global/us_indices/daily_prices/{name}_History.csv"
PC_URL = "https://cdn.cboe.com/resources/options/volume_and_call_put_ratios/{name}.csv"
DEFAULT_INDICES = (
    "VIX",
    "VIX1D",
    "VIX9D",
    "VIX3M",
    "VIX6M",
    "VVIX",
    "SKEW",
    "VXN",
    "RVX",
    "OVX",
    "GVZ",
)
DEFAULT_PC = ("totalpc", "equitypc", "indexpc", "vixpc", "etppc", "pcratioarchive")
DEFAULT_SINCE_DAYS = 10
VOLUME_WORDS = ("call", "put", "total", "volume")


def table(text: str) -> tuple[list[str], list[list[str]]]:
    """안내 문단을 건너뛰고 ``DATE`` 로 시작하는 첫 줄부터 CSV. 머리가 없으면 ProviderError."""
    lines = text.splitlines()
    start = next(
        (i for i, line in enumerate(lines) if line.strip().upper().startswith("DATE")), None
    )
    if start is None:
        raise ProviderError("CSV 에 DATE 머리 줄이 없다")
    reader = csv.reader(io.StringIO("\n".join(lines[start:])))
    rows = list(reader)
    header = [h.strip() for h in rows[0]]
    return header, [r for r in rows[1:] if r and any(c.strip() for c in r)]


class CboeHistorySource:
    def __init__(
        self,
        http: PublicHttp,
        *,
        indices: Iterable[str] = DEFAULT_INDICES,
        pc_files: Iterable[str] = DEFAULT_PC,
        since_days: int | None = DEFAULT_SINCE_DAYS,
        now_ns: Callable[[], int],
    ) -> None:
        self._http = http
        self._indices = [i.strip().upper() for i in indices if i.strip()]
        self._pc = [p.strip().lower() for p in pc_files if p.strip()]
        self._since_days = since_days
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SOURCE_ID, "US")
        today = datetime.fromtimestamp(int(self._now_ns()) / 1e9, UTC).date()
        since = today - timedelta(days=self._since_days) if self._since_days is not None else None
        for name in self._indices:
            self._file(
                out, INDEX_URL.format(name=name), f"cboe_{token(name)}_", since, volume=False
            )
        for name in self._pc:
            self._file(out, PC_URL.format(name=name), f"cboe_pc_{token(name)}_", since, volume=True)
        out.calls = self._http.calls
        return out

    def _file(
        self, out: Collected, url: str, prefix: str, since: date | None, *, volume: bool
    ) -> None:
        fetched = self._http.get(url, allow=(403, 404))
        if fetched.status != 200:
            out.note(f"{prefix}: HTTP {fetched.status} — 그 파일 없음(이름 확인)")
            return
        revision = f"{SOURCE_ID}:{fetched.url_label}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        try:
            header, rows = table((fetched.body or b"").decode("utf-8-sig", errors="replace"))
        except ProviderError as exc:
            out.note(f"{prefix}: {exc}")
            return
        columns = [(index, token(name)) for index, name in enumerate(header) if index > 0 and name]
        seen: set[date] = set()
        built: list[dict] = []
        bad_dates = 0
        for raw in rows:
            day = day_of(raw[0].strip())
            if day is None:
                bad_dates += 1
                continue
            if day in seen or (since is not None and day < since):
                continue
            seen.add(day)
            ts_ns = label_or_skip(out, prefix.rstrip("_"), day, us_open_ns)
            if ts_ns is None:
                continue
            available = max(fetched.received_ns, ts_ns)
            for index, column in columns:
                cell = raw[index] if index < len(raw) else ""
                number = decimal_text(cell)
                is_volume = (
                    volume
                    and any(word in column for word in VOLUME_WORDS)
                    and "ratio" not in column
                )
                if is_volume:
                    exact = exact_decimal(number) if number is not None else None
                    row = market_feature_row(
                        "US",
                        f"{prefix}{column}",
                        ts_ns,
                        available,
                        kind="QTY",
                        raw=exact[0] if exact else None,
                        scale=exact[1] if exact else None,
                        quality=None if exact else "MISSING",
                    )
                else:
                    row = market_feature_row(
                        "US",
                        f"{prefix}{column}",
                        ts_ns,
                        available,
                        kind="STAT",
                        value=float(number) if number is not None else None,
                    )
                row["_rev"] = revision
                built.append(row)
        if bad_dates:
            out.note(f"{prefix}: 날짜로 읽지 못한 줄 {bad_dates}개 — 버림")
        out.add("features", built)


__all__ = [
    "DEFAULT_INDICES",
    "DEFAULT_PC",
    "PROVIDER_VERSION",
    "SOURCE_ID",
    "CboeHistorySource",
    "table",
]
