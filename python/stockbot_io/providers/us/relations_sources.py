"""공급망·관계 간선 원천 → lake ``relations.v1`` (DAT-24 US ⑦ → DAT-19~21 원천, 관측 전용 · 가중 0).

**Hoberg-Phillips TNIC-3**(``hp_tnic3``) — 10-K 사업 설명 문서 유사도 경쟁 관계, 연 단위(1989~, 학술 공개).
``https://hobergphillips.tuck.dartmouth.edu/idata/tnic3_data.zip``. readme(``Readme_tnic3.txt``, 2026-10-03 실독): 칸 = ``year`` ·
``gvkey1`` · ``gvkey2`` · ``score``(문턱을 넘은 양, 0 근처 = 겨우 넘음), 쌍마다 양방향 두 줄 + 자기 자신 한 줄, ``year`` = Compustat
``datadate`` 의 해(결산 연도, 지연 없음). → ``COMPETITOR`` (src = ``gvkey:<g1>`` → dst = ``gvkey:<g2>``), 자기 줄은 관계가 아니라 버림.

**Fresard-Hoberg-Phillips VTNIC 10%**(``hp_vtnic10``) — BEA 투입산출 어휘로 본 **잠재** 수직 관련성(실제 거래 흐름 아님), 방향 있음.
``https://faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/idata/VertNetwork_10gran.zip``. readme: 행 =
(gvkey1 gvkey2 vertscore, year) = "gvkey1 의 gvkey2 대비 상류 잠재력". → ``OTHER`` + ``source_relation_kind`` =
``VTNIC_UPSTREAM_POTENTIAL`` (관측된 공급 관계가 아니라서 CUSTOMER/SUPPLIER 로 올리지 않는다).

두 HP 원천 공통: 노드 = Compustat **gvkey**(CIK·티커가 아니다) — symbol master 판정은 운영자가 준 크로스워크(``--gvkey-map``
CSV: ``gvkey`` + ``ticker``(선택 ``venue``) 또는 ``cik``)로만 한다(WRDS 등 별도 출처 — 지어내지 않는다). 없으면 노드는 미판정 간선
그대로 남는다(나중에 크로스워크가 오면 판정 노드가 바뀐 재진술 revision). 가용 시각 = zip 의 ``Last-Modified``(릴리스, 수신 이하),
없으면 수신 순간. 범위(기본) = 파일 안 **마지막 해**만(한 해 ≈ 수십만 간선 · 파이썬 피크 ≈ 0.5GB), ``--min-year`` 로 늘림,
``--resolved-only`` = 판정 노드가 하나라도 있는 간선만. VTNIC 는 해마다 수백만 간선이라 ``--top-k``(기본 50: gvkey1 마다 점수
상위 K) — 원천 10% 문턱 위에 두는 **우리의 절단**이고 manifest 에 남긴다(0 = 전부).

**Sampoq 10-K 공급망**(``sampoq_sc``, CC BY 4.0 — 출처 표기 "Sampoq — https://www.sampoq.com") — 제출자가 10-K 에 스스로 적은
고객·공급사(언어 모델 추출, 감사 아님 → ``DEGRADED``). Hugging Face 미러 ``SAMPOQ/supply-chain-10k`` 의 가장 최근 월 스냅샷
CSV(파일명 날짜 = 컷). 칸(데이터 카드): ``source_ticker·source_cik·source_name·relation_type(customer|supplier, 제출자 관점)·
related_name·related_ticker(비면 미해석 — 미국 티커가 아닐 수 있다)·filing_date·filing_accession·collected_at``. → ``customer`` =
``CUSTOMER``(제출자가 판다), ``supplier`` = ``SUPPLIER``(제출자가 산다). 가용 시각 = max(``collected_at``, 파일 ``Last-Modified``),
수신 이하.
"""

from __future__ import annotations

import csv
import io
import json
import zipfile
from collections.abc import Callable, Iterator, Mapping
from pathlib import Path
from typing import Any

from ...normalize.relations import exact_decimal, node, relation_row
from ..base import ProviderError, as_text
from ..open_data import Collected, Pending, day_of, iso_instant_ns
from ..public_http import PublicHttp, published_ns

HP_SOURCES = {
    "hp_tnic3": (
        "https://hobergphillips.tuck.dartmouth.edu/idata/tnic3_data.zip",
        "COMPETITOR",
        "TNIC3",
        ("score",),
    ),
    "hp_vtnic10": (
        "https://faculty.marshall.usc.edu/Gerard-Hoberg/FresardHobergPhillipsDataSite/idata/VertNetwork_10gran.zip",
        "OTHER",
        "VTNIC_UPSTREAM_POTENTIAL",
        ("vertscore", "score"),
    ),
}
SAMPOQ_SOURCE = "sampoq_sc"
SAMPOQ_API = "https://huggingface.co/api/datasets/SAMPOQ/supply-chain-10k"
SAMPOQ_FILE = "https://huggingface.co/datasets/SAMPOQ/supply-chain-10k/resolve/main/{name}"
SAMPOQ_ATTRIBUTION = "Sampoq — https://www.sampoq.com (CC BY 4.0)"
PROVIDER_VERSION = "1.0.0"
DEFAULT_TOP_K = 50


# ── Hoberg-Phillips ─────────────────────────────────────────────────────────


def gvkey_of(text: Any) -> str | None:
    raw = as_text(text)
    if not raw.isdigit():
        return None
    return f"{int(raw):06d}"


def _hp_lines(archive: zipfile.ZipFile) -> Iterator[list[str]]:
    member = next(
        (n for n in archive.namelist() if n.lower().endswith((".txt", ".csv", ".tsv", ".dat"))),
        None,
    )
    if member is None:
        raise ProviderError("zip 안에 자료 파일(.txt/.csv)이 없다")
    with archive.open(member) as raw:
        text = io.TextIOWrapper(raw, encoding="utf-8", errors="replace", newline="")
        for line in text:
            stripped = line.strip()
            if not stripped:
                continue
            if "\t" in stripped:
                yield [c.strip() for c in stripped.split("\t")]
            elif "," in stripped:
                yield [c.strip() for c in stripped.split(",")]
            else:
                yield stripped.split()


def hp_columns(header: list[str], score_names: tuple[str, ...]) -> tuple[int, int, int, int]:
    names = [h.strip().lower() for h in header]
    try:
        year = names.index("year")
        g1, g2 = names.index("gvkey1"), names.index("gvkey2")
    except ValueError:
        raise ProviderError(f"머리에 year·gvkey1·gvkey2 가 없다: {header}") from None
    score = next((names.index(n) for n in score_names if n in names), None)
    if score is None:
        raise ProviderError(f"머리에 점수 칸({'/'.join(score_names)})이 없다: {header}")
    return year, g1, g2, score


class HobergPhillipsSource:
    """zip 한 번 받아 두 번 읽는다(마지막 해 찾기 → 고른 해의 간선). 간선은 해마다 청크로 job 에 넘긴다(통째로 들지 않는다)."""

    def __init__(
        self,
        http: PublicHttp,
        source_id: str,
        *,
        cache_dir: Path,
        gvkey_ids: Mapping[str, str],
        min_year: int | None,
        resolved_only: bool,
        top_k: int,
        keep_cache: bool,
        now_ns: Callable[[], int],
    ) -> None:
        if source_id not in HP_SOURCES:
            raise ProviderError(f"모르는 HP 원천: {source_id}")
        self.source_id = source_id
        self._http = http
        self._cache = cache_dir
        self._ids = gvkey_ids  # gvkey → 영구 id(판정된 것만)
        self._min_year = min_year
        self._resolved_only = resolved_only
        self._top_k = top_k
        self._keep = keep_cache
        self._now_ns = now_ns

    def collect(self) -> Collected:
        url, kind, label, score_names = HP_SOURCES[self.source_id]
        out = Collected(self.source_id, "US")
        dest = self._cache / f"{self.source_id}.zip"
        fetched = self._http.download(url, dest)
        revision = f"{self.source_id}:{dest.name}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        available, basis = published_ns(fetched)
        if basis != "last_modified":
            out.note(f"{self.source_id}: 릴리스 Last-Modified 없음 — 가용 시각 = 수신 순간")
        out.note(f"{self.source_id}: gvkey 크로스워크 판정 노드 {len(self._ids)}개")
        try:
            archive = zipfile.ZipFile(dest)
        except zipfile.BadZipFile:
            dest.unlink(missing_ok=True)
            raise ProviderError(f"{dest.name}: zip 이 아니다") from None
        lines = _hp_lines(archive)
        header = next(lines, None)
        if header is None:
            raise ProviderError(f"{self.source_id}: 빈 파일")
        cols = hp_columns(header, score_names)
        years = sorted(
            {int(r[cols[0]]) for r in lines if len(r) > cols[0] and r[cols[0]].isdigit()}
        )
        if not years:
            raise ProviderError(f"{self.source_id}: 해가 있는 줄이 없다")
        chosen = (
            [y for y in years if y >= self._min_year] if self._min_year is not None else [years[-1]]
        )
        out.note(f"{self.source_id}: 파일의 해 {years[0]}~{years[-1]} · 이번에 싣는 해 {chosen}")
        if self.source_id == "hp_vtnic10" and self._top_k:
            out.note(
                f"{self.source_id}: gvkey1 마다 점수 상위 {self._top_k} 간선만(우리 절단 — 원천은 10% 문턱 위 전부)"
            )
        out.chunks = self._chunks(
            archive,
            dest,
            cols,
            set(chosen),
            kind,
            label,
            available,
            fetched.received_ns,
            revision,
            out,
        )
        return out

    def _chunks(self, archive, dest, cols, chosen, kind, label, available, received, revision, out):
        year_at, g1_at, g2_at, score_at = cols
        try:
            for year in sorted(chosen):
                pairs: dict[str, list[tuple[str, str, Any]]] = {}
                self_rows = bad = 0
                lines = _hp_lines(archive)
                next(lines, None)
                for r in lines:
                    if len(r) <= max(cols) or not r[year_at].isdigit() or int(r[year_at]) != year:
                        continue
                    g1, g2 = gvkey_of(r[g1_at]), gvkey_of(r[g2_at])
                    if g1 is None or g2 is None:
                        bad += 1
                        continue
                    if g1 == g2:
                        self_rows += 1
                        continue
                    if self._resolved_only and g1 not in self._ids and g2 not in self._ids:
                        continue
                    pairs.setdefault(g1, []).append((g2, r[score_at], exact_decimal(r[score_at])))
                rows: list[dict[str, Any]] = []
                for g1, targets in pairs.items():
                    if self.source_id == "hp_vtnic10" and self._top_k:
                        targets = sorted(
                            targets,
                            key=lambda t: (t[2][0] / 10 ** t[2][1]) if t[2] else float("-inf"),
                            reverse=True,
                        )[: self._top_k]
                    for g2, _score_text, weight in targets:
                        row = relation_row(
                            source_id=self.source_id,
                            source_edge_id=f"{year}:{g1}:{g2}",
                            relation_kind=kind,
                            source_relation_kind=label,
                            src_node=f"gvkey:{g1}",
                            src_instrument_id=self._ids.get(g1),
                            dst_node=f"gvkey:{g2}",
                            dst_instrument_id=self._ids.get(g2),
                            period=str(year),
                            weight=weight,
                            attrs={"release": dest.name},
                            ingested_at_ns=received,
                            available_at_ns=available,
                            quality="HEALTHY" if weight else "DEGRADED",
                        )
                        row["_rev"] = revision
                        rows.append(row)
                if self_rows:
                    out.note(
                        f"{self.source_id} {year}: 자기 자신 줄 {self_rows}개 — 관계가 아니라 버림"
                    )
                if bad:
                    out.note(f"{self.source_id} {year}: gvkey 가 숫자가 아닌 줄 {bad}개 — 버림")
                out.note(f"{self.source_id} {year}: 간선 {len(rows)}")
                yield "relations", rows
        finally:
            archive.close()
            if not self._keep:
                dest.unlink(missing_ok=True)


def read_gvkey_map(path: Path) -> list[dict[str, str]]:
    """운영자 크로스워크 CSV — ``gvkey`` 필수 + ``ticker``(선택 ``venue``) 또는 ``cik``. 행을 지어내지 않는다."""
    text = path.read_text(encoding="utf-8-sig")
    reader = csv.DictReader(io.StringIO(text))
    names = {(n or "").strip().lower() for n in reader.fieldnames or []}
    if "gvkey" not in names or not ({"ticker", "cik"} & names):
        raise ProviderError("--gvkey-map 에 gvkey + (ticker 또는 cik) 칸이 필요하다")
    out = []
    for row in reader:
        clean = {(k or "").strip().lower(): as_text(v) for k, v in row.items()}
        gvkey = gvkey_of(clean.get("gvkey"))
        if gvkey:
            out.append(
                {
                    "gvkey": gvkey,
                    "ticker": clean.get("ticker", "").upper(),
                    "venue": clean.get("venue", "").upper(),
                    "cik": clean.get("cik", ""),
                }
            )
    return out


# ── Sampoq ──────────────────────────────────────────────────────────────────


def latest_sampoq_csv(body: Mapping[str, Any]) -> str:
    names = [s.get("rfilename", "") for s in body.get("siblings", []) if isinstance(s, Mapping)]
    snapshots = sorted(
        n for n in names if n.startswith("sampoq-supply-chain-") and n.endswith(".csv")
    )
    if not snapshots:
        raise ProviderError("Sampoq 미러에 sampoq-supply-chain-<날짜>.csv 가 없다")
    return snapshots[-1]


class SampoqSource:
    def __init__(self, http: PublicHttp, *, now_ns: Callable[[], int]) -> None:
        self._http = http
        self._now_ns = now_ns

    def collect(self) -> Collected:
        out = Collected(SAMPOQ_SOURCE, "US")
        listing = self._http.get(SAMPOQ_API)
        try:
            name = latest_sampoq_csv(json.loads((listing.body or b"").decode("utf-8")))
        except (UnicodeDecodeError, ValueError):
            raise ProviderError("Hugging Face 데이터셋 목록이 JSON 이 아니다") from None
        fetched = self._http.get(SAMPOQ_FILE.format(name=name))
        revision = f"{SAMPOQ_SOURCE}:{name}:{fetched.sha256[:16]}"
        out.revisions.append(revision)
        published, basis = published_ns(fetched)
        if basis != "last_modified":
            out.note("sampoq_sc: 스냅샷 Last-Modified 없음 — collected_at 와 수신 순간으로")
        out.note(f"sampoq_sc: 스냅샷 {name} · 출처 표기 = {SAMPOQ_ATTRIBUTION}")
        text = (fetched.body or b"").decode("utf-8-sig", errors="replace")
        reader = csv.DictReader(io.StringIO(text))
        required = {
            "source_cik",
            "relation_type",
            "related_name",
            "filing_date",
            "filing_accession",
        }
        if not required <= {(n or "").strip() for n in reader.fieldnames or []}:
            raise ProviderError(f"Sampoq CSV 칸이 데이터 카드와 다르다: {reader.fieldnames}")
        bad = 0
        for row in reader:
            clean = {k.strip(): as_text(v) for k, v in row.items() if k}
            if not _sampoq_row(clean, out, published, fetched.received_ns, revision):
                bad += 1
        if bad:
            out.note(
                f"sampoq_sc: 필수 칸(관계 종류·CIK·접수번호·날짜·상대 이름)이 빈 행 {bad}개 — 버림"
            )
        out.calls = self._http.calls
        return out


def _sampoq_row(
    row: Mapping[str, str], out: Collected, published: int, received: int, revision: str
) -> bool:
    relation = row.get("relation_type", "").lower()
    kind = {"customer": "CUSTOMER", "supplier": "SUPPLIER"}.get(relation)
    cik = row.get("source_cik", "")
    filed = day_of(row.get("filing_date"))
    accession = row.get("filing_accession", "")
    related = row.get("related_name", "")
    if kind is None or not cik.isdigit() or filed is None or not accession or not related:
        return False
    collected = iso_instant_ns(row.get("collected_at", ""))
    available = min(max(published, collected or 0), received)
    related_ticker = row.get("related_ticker", "").upper()
    src_ticker = row.get("source_ticker", "").upper()
    attrs = {k: v for k, v in row.items() if v}
    attrs["attribution"] = SAMPOQ_ATTRIBUTION
    dst = node("sampoq_ticker", related_ticker) if related_ticker else node("name", related)

    def make(ids, kind=kind, attrs=attrs, dst=dst, filed=filed, available=available):
        built = relation_row(
            source_id=SAMPOQ_SOURCE,
            source_edge_id=f"{accession}:{relation}:{related}",
            relation_kind=kind,
            source_relation_kind=relation,
            src_node=f"cik:{int(cik):010d}",
            src_instrument_id=ids[0],
            dst_node=dst,
            dst_instrument_id=ids[1],
            period=filed.isoformat(),
            attrs=attrs,
            ingested_at_ns=received,
            available_at_ns=available,
            quality="DEGRADED",  # 언어 모델 추출 — 감사되지 않았다(원천 데이터 카드)
        )
        built["_rev"] = revision
        return [built]

    keys = (
        (src_ticker, None) if src_ticker else None,
        (related_ticker, None) if related_ticker.isalpha() else None,
    )
    out.pending.append(Pending("relations", keys, make, (False, False), f"sampoq:{accession}"))
    return True


__all__ = [
    "DEFAULT_TOP_K",
    "HP_SOURCES",
    "PROVIDER_VERSION",
    "SAMPOQ_ATTRIBUTION",
    "SAMPOQ_SOURCE",
    "HobergPhillipsSource",
    "SampoqSource",
    "gvkey_of",
    "hp_columns",
    "latest_sampoq_csv",
    "read_gvkey_map",
]
