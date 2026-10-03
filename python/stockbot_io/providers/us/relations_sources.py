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
없으면 수신 순간. 범위(기본) = 파일 안 **마지막 해**만(2026-10 릴리스 실측: TNIC-3 2023 = 670,149줄 · VTNIC 2023 =
1,673,836줄), ``--min-year`` 로 늘림(한 번 읽으며 해마다 임시 파일로 나눈다), ``--resolved-only`` = 판정 노드가 하나라도 있는
간선만. VTNIC 는 해마다 수백만 간선이라 ``--top-k``(기본 50: gvkey1 마다 점수 상위 K, 최소 힙) — 원천 10% 문턱 위에 두는
**우리의 절단**이고 manifest 에 남긴다(0 = 전부). zip 자료 항목 = readme 가 아닌 가장 큰 표 파일(첫 항목이 readme 인 릴리스가
있다) · VTNIC 항목은 **Deflate64**(zip 압축 방식 9 — 표준 ``zipfile``·Windows ``tar.exe`` 모두 못 푼다) → ``inflate64`` 로
흘려 풀고 zip 목록의 크기·CRC 를 맞춘다(:class:`Deflate64Member`).

**Sampoq 10-K 공급망**(``sampoq_sc``, CC BY 4.0 — 출처 표기 "Sampoq — https://www.sampoq.com") — 제출자가 10-K 에 스스로 적은
고객·공급사(언어 모델 추출, 감사 아님 → ``DEGRADED``). Hugging Face 미러 ``SAMPOQ/supply-chain-10k`` 의 가장 최근 월 스냅샷
CSV(파일명 날짜 = 컷). 칸(데이터 카드): ``source_ticker·source_cik·source_name·relation_type(customer|supplier, 제출자 관점)·
related_name·related_ticker(비면 미해석 — 미국 티커가 아닐 수 있다)·filing_date·filing_accession·collected_at``. → ``customer`` =
``CUSTOMER``(제출자가 판다), ``supplier`` = ``SUPPLIER``(제출자가 산다). 가용 시각 = max(``collected_at``, 파일 ``Last-Modified``),
수신 이하.
"""

from __future__ import annotations

import csv
import heapq
import io
import json
import struct
import zipfile
import zlib
from collections.abc import Callable, Iterator, Mapping
from pathlib import Path
from typing import Any, BinaryIO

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
PROVIDER_VERSION = "1.1.0"
DEFAULT_TOP_K = 50


# ── Hoberg-Phillips ─────────────────────────────────────────────────────────


def gvkey_of(text: Any) -> str | None:
    raw = as_text(text)
    if not raw.isdigit():
        return None
    return f"{int(raw):06d}"


#: zip 항목 압축 방식 — 표준 ``zipfile`` 이 푸는 것(저장·Deflate·BZIP2·LZMA)과 Deflate64(9, VTNIC 3.1 GB 항목 실측).
DEFLATE64 = 9
STDLIB_METHODS = frozenset(
    {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED, zipfile.ZIP_BZIP2, zipfile.ZIP_LZMA}
)
READ_CHUNK = 1 << 20
INFLATE64_HINT = (
    "Deflate64(zip 압축 방식 9) 항목 — `inflate64` 패키지가 필요하다"
    "(pyproject optional `open-data`: .venv/Scripts/python.exe -m pip install inflate64==1.0.4)"
)


def hp_member(archive: zipfile.ZipFile) -> zipfile.ZipInfo:
    """자료 항목 = readme 가 아닌 가장 큰 표 파일. 2026-10-03 첫 실행: ``tnic3_data.zip`` 의 첫 항목이 ``Readme_tnic3.txt``
    였고 그 별표 줄을 머리로 읽어 실패했다 — 항목 순서가 아니라 이름·크기로 고른다."""
    candidates = [
        info
        for info in archive.infolist()
        if not info.is_dir()
        and info.filename.lower().endswith((".txt", ".csv", ".tsv", ".dat"))
        and not Path(info.filename).name.lower().startswith("readme")
    ]
    if not candidates:
        raise ProviderError(
            f"zip 안에 자료 파일(.txt/.csv, readme 제외)이 없다: {archive.namelist()[:10]}"
        )
    return max(candidates, key=lambda info: info.file_size)


class Deflate64Member(io.RawIOBase):
    """zip 항목 하나를 Deflate64 로 풀며 읽는 스트림(메모리에 통째로 올리지 않는다).

    표준 ``zipfile`` 은 Deflate64 를 ``NotImplementedError`` 로 거절하고, Windows 기본 ``tar.exe``(bsdtar 3.8.8 ·
    libarchive) 도 "Unsupported ZIP compression method (9: deflation-64-bit)" 로 거절한다(2026-10-03 실측). 그래서 항목의
    local header 뒤 압축 바이트를 ``inflate64.Inflater`` 에 흘리고, 끝에서 zip 중앙 목록의 크기·CRC-32 와 맞춘다(어긋나면
    잘렸거나 깨진 것 — 반쪽 간선을 커밋하지 않는다).
    """

    def __init__(self, path: Path, info: zipfile.ZipInfo) -> None:
        super().__init__()
        try:
            import inflate64
        except ImportError:
            raise ProviderError(INFLATE64_HINT) from None
        if info.flag_bits & 0x1:
            raise ProviderError(f"{info.filename}: 암호화된 zip 항목")
        self._file = open(path, "rb")  # noqa: SIM115 — close() 가 닫는다
        self._file.seek(info.header_offset)
        header = self._file.read(30)
        if len(header) != 30 or header[:4] != b"PK\x03\x04":
            self._file.close()
            raise ProviderError(f"{info.filename}: zip local header 가 아니다")
        name_len, extra_len = struct.unpack("<HH", header[26:30])
        self._file.seek(info.header_offset + 30 + name_len + extra_len)
        self._name = info.filename
        self._left = info.compress_size
        self._expect = (info.file_size, info.CRC)
        self._inflater = inflate64.Inflater()
        self._input = bytearray(READ_CHUNK)
        self._pending = memoryview(b"")
        self._crc = 0
        self._size = 0
        self._done = False

    def readable(self) -> bool:
        return True

    def readinto(self, buffer: Any) -> int:
        while not self._pending and not self._done:
            if self._left > 0:
                view = memoryview(self._input)[: min(READ_CHUNK, self._left)]
                size = self._file.readinto(view)
                if not size:
                    raise ProviderError(f"{self._name}: 압축 자료가 zip 목록보다 짧다(잘린 파일)")
                self._left -= size
                # 같은 bytearray 의 memoryview 로 넘긴다: inflate64 1.0.4 는 넘긴 입력 객체를 놓지 않아(bytes 를 넘기면
                # 압축 바이트만큼 메모리가 는다 — VTNIC 854 MB 압축 = 한 번 읽을 때 +850 MB, 2026-10-03 실측) 새 객체를
                # 만들지 않는다. 입력을 잘못 재사용하면 끝의 CRC 가 잡는다.
                data = self._inflater.inflate(view[:size])
            else:
                data = b""
                self._done = True
            if data:
                self._crc = zlib.crc32(data, self._crc)
                self._size += len(data)
                self._pending = memoryview(data)
            if self._done and (self._size, self._crc & 0xFFFFFFFF) != self._expect:
                raise ProviderError(
                    f"{self._name}: Deflate64 해제 결과(크기 {self._size} · CRC "
                    f"{self._crc & 0xFFFFFFFF:08x})가 zip 목록({self._expect[0]} · "
                    f"{self._expect[1]:08x})과 다르다"
                )
        size = min(len(buffer), len(self._pending))
        buffer[:size] = self._pending[:size]
        self._pending = self._pending[size:]
        return size

    def close(self) -> None:
        if not self.closed:
            self._file.close()
        super().close()


def open_member(path: Path, archive: zipfile.ZipFile, info: zipfile.ZipInfo) -> BinaryIO:
    """항목 하나의 바이트 스트림 — 표준 방식은 ``zipfile``, Deflate64 는 :class:`Deflate64Member`, 그 밖 = 사유."""
    if info.compress_type == DEFLATE64:
        return io.BufferedReader(Deflate64Member(path, info), buffer_size=READ_CHUNK)
    if info.compress_type not in STDLIB_METHODS:
        raise ProviderError(f"{info.filename}: zip 압축 방식 {info.compress_type} 은 풀 수 없다")
    return archive.open(info)


def hp_columns(header: list[str], score_names: tuple[str, ...]) -> tuple[int, int, int, int]:
    names = [h.strip().lower() for h in header]
    try:
        year = names.index("year")
        g1, g2 = names.index("gvkey1"), names.index("gvkey2")
    except ValueError:
        raise ProviderError(f"머리에 year·gvkey1·gvkey2 가 없다: {header[:8]}") from None
    score = next((names.index(n) for n in score_names if n in names), None)
    if score is None:
        raise ProviderError(f"머리에 점수 칸({'/'.join(score_names)})이 없다: {header[:8]}")
    return year, g1, g2, score


class HpTable:
    """자료 항목 한 번 읽기 — 머리(구분자·칸 위치)와 줄 반복. 줄은 bytes 로 다룬다(수억 줄을 문자열로 풀지 않는다)."""

    def __init__(
        self,
        path: Path,
        archive: zipfile.ZipFile,
        info: zipfile.ZipInfo,
        scores: tuple[str, ...],
    ) -> None:
        self.name = info.filename
        self.stream = open_member(path, archive, info)
        header = b""
        while not header.strip():
            header = self.stream.readline()
            if not header:
                self.stream.close()
                raise ProviderError(f"{info.filename}: 빈 파일")
        line = header.strip()
        self.sep: bytes | None = b"\t" if b"\t" in line else b"," if b"," in line else None
        parts = line.split(self.sep) if self.sep else line.split()
        self.cols = hp_columns([p.decode("utf-8", "replace") for p in parts], scores)
        self.width = max(self.cols) + 1

    def split(self, line: bytes) -> list[bytes]:
        return line.split(self.sep) if self.sep else line.split()

    def lines(self) -> Iterator[bytes]:
        """비지 않은 줄(끝 줄바꿈 뗌). 끝까지 읽거나 멈추면 스트림을 닫는다."""
        try:
            for raw in self.stream:
                line = raw.rstrip(b"\r\n")
                if line:
                    yield line
        finally:
            self.stream.close()

    def year_of(self, line: bytes) -> bytes:
        """해 칸만 — 해가 첫 칸이면(두 릴리스 모두) 줄 전체를 쪼개지 않는다."""
        if self.cols[0] == 0:
            return (line.split(self.sep, 1) if self.sep else line.split(None, 1))[0].strip()
        parts = self.split(line)
        return parts[self.cols[0]].strip() if len(parts) > self.cols[0] else b""


def _score_key(text: bytes) -> float:
    try:
        value = float(text)
    except ValueError:
        return float("-inf")
    return value if value == value else float("-inf")


class YearEdges:
    """한 해의 간선. ``top_k`` > 0 이면 gvkey1 마다 점수 상위 K 만 최소 힙으로 든다(동점 = 파일에서 먼저 온 간선) —
    해 전체 간선을 들지 않는다."""

    def __init__(self, year: int, top_k: int) -> None:
        self.year = year
        self.top_k = top_k
        self._by_g1: dict[str, list[tuple[float, int, str, str]]] = {}
        self._seq = 0
        self.self_rows = self.bad = self.cut = 0

    def add(
        self,
        g1_raw: bytes,
        g2_raw: bytes,
        score: bytes,
        ids: Mapping[str, str],
        resolved_only: bool,
    ) -> None:
        g1 = gvkey_of(g1_raw.decode("ascii", "replace"))
        g2 = gvkey_of(g2_raw.decode("ascii", "replace"))
        if g1 is None or g2 is None:
            self.bad += 1
            return
        if g1 == g2:
            self.self_rows += 1
            return
        if resolved_only and g1 not in ids and g2 not in ids:
            return
        self._seq += 1
        item = (_score_key(score), -self._seq, g2, score.decode("ascii", "replace").strip())
        bucket = self._by_g1.setdefault(g1, [])
        if not self.top_k:
            bucket.append(item)
        elif len(bucket) < self.top_k:
            heapq.heappush(bucket, item)
        else:
            heapq.heappushpop(bucket, item)
            self.cut += 1

    def edges(self) -> Iterator[tuple[str, str, str]]:
        for g1, bucket in self._by_g1.items():
            ordered = sorted(bucket, reverse=True) if self.top_k else bucket
            for _key, _seq, g2, score_text in ordered:
                yield g1, g2, score_text


class HobergPhillipsSource:
    """zip 한 번 받아 자료 항목을 흘려 읽는다 — 마지막 해 찾기 한 번(기본) + 간선 한 번. 파일은 해 순서가 아니다(TNIC-3
    2026-10 릴리스 = 1988~2023 이 두 번 이어진 두 덩어리, 실측) → 고른 해가 하나면 그 해만 들고, 여럿(``--min-year``)이면
    한 번 읽으며 해마다 임시 파일(``<cache>/<원천>.<해>.part``)로 나눠 쓴 뒤 해 하나씩 읽어 청크로 넘기고 지운다 — 한 해
    이상을 메모리에 들지 않고 압축 해제도 한 번이다."""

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
        self._top_k = top_k if source_id == "hp_vtnic10" else 0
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
        try:
            info = hp_member(archive)
            out.note(
                f"{self.source_id}: 자료 항목 {info.filename} ({info.file_size:,} B · zip 압축 방식 "
                f"{info.compress_type})"
            )
            if self._min_year is None:
                years = self._years(dest, archive, info, score_names)
                out.note(
                    f"{self.source_id}: 파일의 해 {years[0]}~{years[-1]} · 이번에 싣는 해 {years[-1]}"
                )
                wanted = (years[-1], years[-1])
            else:
                out.note(f"{self.source_id}: {self._min_year} 년부터 싣는다(--min-year)")
                wanted = (self._min_year, None)
        except BaseException:
            archive.close()
            if not self._keep:
                # 읽다 실패한 릴리스(잘림·CRC·해제 불가)를 캐시에 남기지 않는다 — VTNIC 하나가 0.85 GB.
                dest.unlink(missing_ok=True)
            raise
        if self._top_k:
            out.note(
                f"{self.source_id}: gvkey1 마다 점수 상위 {self._top_k} 간선만(우리 절단 — 원천은 10% 문턱 위 전부)"
            )
        out.chunks = self._chunks(
            archive,
            dest,
            info,
            score_names,
            wanted,
            (kind, label, available, fetched.received_ns, revision),
            out,
        )
        return out

    @staticmethod
    def _years(dest: Path, archive: zipfile.ZipFile, info: zipfile.ZipInfo, scores) -> list[int]:
        table = HpTable(dest, archive, info, scores)
        seen: set[bytes] = set()
        for line in table.lines():
            seen.add(table.year_of(line))
        years = sorted(int(y) for y in seen if y.isdigit())
        if not years:
            raise ProviderError(f"{info.filename}: 해가 있는 줄이 없다")
        return years

    def _chunks(self, archive, dest, info, scores, wanted, meta, out):
        first, last = wanted
        spills: dict[int, Any] = {}
        try:
            table = HpTable(dest, archive, info, scores)
            _year_at, g1_at, g2_at, score_at = table.cols
            single = YearEdges(first, self._top_k) if last == first else None
            bad = 0
            for line in table.lines():
                year_text = table.year_of(line)
                if not year_text.isdigit():
                    bad += 1
                    continue
                year = int(year_text)
                if year < first or (last is not None and year > last):
                    continue
                if single is not None:
                    parts = table.split(line)
                    if len(parts) < table.width:
                        bad += 1
                        continue
                    single.add(
                        parts[g1_at], parts[g2_at], parts[score_at], self._ids, self._resolved_only
                    )
                    continue
                spill = spills.get(year)
                if spill is None:
                    spill = open(self._spill_path(year), "wb", buffering=READ_CHUNK)  # noqa: SIM115
                    spills[year] = spill
                spill.write(line + b"\n")
            if bad:
                out.note(f"{self.source_id}: 칸이 모자라거나 해가 숫자가 아닌 줄 {bad}개 — 버림")
            if single is not None:
                yield "relations", self._rows(single, meta, dest, out)
                return
            for handle in spills.values():
                handle.close()
            for year in sorted(spills):
                edges = YearEdges(year, self._top_k)
                with open(self._spill_path(year), "rb") as handle:
                    for raw in handle:
                        parts = table.split(raw.rstrip(b"\r\n"))
                        if len(parts) < table.width:
                            continue
                        edges.add(
                            parts[g1_at],
                            parts[g2_at],
                            parts[score_at],
                            self._ids,
                            self._resolved_only,
                        )
                self._spill_path(year).unlink(missing_ok=True)
                yield "relations", self._rows(edges, meta, dest, out)
        finally:
            for year, handle in spills.items():
                handle.close()
                self._spill_path(year).unlink(missing_ok=True)
            archive.close()
            if not self._keep:
                dest.unlink(missing_ok=True)

    def _spill_path(self, year: int) -> Path:
        return self._cache / f"{self.source_id}.{year}.part"

    def _rows(self, acc: YearEdges, meta, dest: Path, out: Collected) -> list[dict[str, Any]]:
        kind, label, available, received, revision = meta
        rows: list[dict[str, Any]] = []
        period = str(acc.year)  # 한 문자열을 해의 모든 행이 나눠 든다
        attrs = {"release": dest.name}
        for g1, g2, score_text in acc.edges():
            weight = exact_decimal(score_text)
            row = relation_row(
                source_id=self.source_id,
                source_edge_id=f"{acc.year}:{g1}:{g2}",
                relation_kind=kind,
                source_relation_kind=label,
                src_node=f"gvkey:{g1}",
                src_instrument_id=self._ids.get(g1),
                dst_node=f"gvkey:{g2}",
                dst_instrument_id=self._ids.get(g2),
                period=period,
                weight=weight,
                attrs=attrs,
                ingested_at_ns=received,
                available_at_ns=available,
                quality="HEALTHY" if weight else "DEGRADED",
            )
            row["_rev"] = revision
            rows.append(row)
        if acc.self_rows:
            out.note(
                f"{self.source_id} {acc.year}: 자기 자신 줄 {acc.self_rows}개 — 관계가 아니라 버림"
            )
        if acc.bad:
            out.note(f"{self.source_id} {acc.year}: gvkey 가 숫자가 아닌 줄 {acc.bad}개 — 버림")
        if acc.cut:
            out.note(f"{self.source_id} {acc.year}: 상위 {acc.top_k} 밖이라 뺀 간선 {acc.cut}개")
        out.note(f"{self.source_id} {acc.year}: 간선 {len(rows)}")
        return rows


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
    "Deflate64Member",
    "HobergPhillipsSource",
    "HpTable",
    "SampoqSource",
    "YearEdges",
    "gvkey_of",
    "hp_columns",
    "hp_member",
    "latest_sampoq_csv",
    "open_member",
    "read_gvkey_map",
]
