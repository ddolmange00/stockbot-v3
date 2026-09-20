"""계획 페이지(`/plan`)가 읽는 `plan.v1` 판독기 — PLAN·STATUS·CHANGELOG 직독(read-only).

대표님 2026-09-15: 계획 페이지는 큰 계획 → 세부 → 완성 목표 → 현재 위치를 한 화면에 보여준다.
**계획 내용을 이 모듈이나 템플릿에 복제하지 않는다** — SSOT 는 세 파일뿐이고 여기서는 파싱만 한다.

  * `PLAN.md` §0 표 = 큰 그림 BP-1~n(목표·완성 기준·관련 ID) · §1 표 = 슬라이스 순서
    · §2~§7 체크박스 = 열린 항목(STR/DAT/MEA/OPS/LIVE/OWN)
  * `aibrain/state/STATUS.md` `## 커서` = 현재·가동·다음·결정 대기 (마크다운 원문 그대로)
  * `CHANGELOG.md` 최근 절 = 완료 기록(날짜·제목). BP 의 관련 ID 가 PLAN 에 없고 CHANGELOG 에
    있으면 그 항목은 done 으로 센다(닫힌 항목은 PLAN 에서 지워지는 규칙 때문).
  * `templates/atlas.html` 의 h2 = 지도 목차(계획 항목에서 구조 설명으로 건너가는 링크)
  * (선택) `data/learning/data_completeness/KR_<date>.json` = DAT-0 완결성 리포트. 그 리포트가
    있으면 **DAT-0 을 관련 ID 로 가진 BP**(= 데이터 수집 완결)의 `progress` 에 `data_gaps`
    보조 필드를 additive 로 싣는다 — 체크박스 개수만으로는 "요구 입력 축이 몇 개 비었나"를
    알 수 없기 때문이다(표기 ≠ 상태). 리포트 부재면 필드를 만들지 않는다(0 위장 금지).

정직성 규칙: 파일 부재·절 부재·표 파싱 0건·관련 ID 미발견은 전부 ``errors`` 에 싣는다. 빈 배열로
강등해 "열린 작업 없음"처럼 보이게 하지 않는다.

캐시 = 60초 TTL + 소스 파일 mtime 지문. 파일이 바뀌면 TTL 을 기다리지 않고 즉시 재파싱한다.
"""
from __future__ import annotations

import re
import subprocess
import time
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from stockbot.shared.paths import DATA_LEARNING_DIR, data_completeness_dir
from stockbot.shared.utils.atomic_json import read_json_or_none
from stockbot.shared.utils.process_probe import run_without_console

SCHEMA_VERSION = "plan.v1"
_TTL_SECONDS = 60.0

PLAN_REL = "PLAN.md"
STATUS_REL = "aibrain/state/STATUS.md"
CHANGELOG_REL = "CHANGELOG.md"

#: STATUS `## 커서` 의 줄 머리 → 응답 키. 마크다운 본문은 손대지 않고 그대로 싣는다.
_CURSOR_LABELS: tuple[tuple[str, str], ...] = (
    ("현재:", "now"),
    ("가동:", "running"),
    ("다음:", "next"),
    ("결정 대기:", "decisions"),
)

#: PLAN §2~§7 의 섹션 토큰 순서(표시 순서 = PLAN 본문 순서).
_SECTION_ORDER: tuple[str, ...] = ("STR", "DAT", "MEA", "OPS", "LIVE", "OWN")

_RECENT_DONE_LIMIT = 5

#: `progress.data_gaps` 를 붙일 BP 판별 키 — 이 ID 를 관련 ID 로 가진 BP 가 "데이터 수집 완결"이다.
#: BP 번호를 하드코딩하지 않는 이유 = PLAN §0 표가 재번호되면 조용히 어긋나기 때문이다.
_DATA_COMPLETENESS_ANCHOR_ID = "DAT-0"

#: 계획 페이지가 읽는 완결성 리포트의 시장. KR/US 는 축 수·결손이 전혀 다른 별 리포트라
#: 파일 목록을 시장으로 좁히지 않으면 `[-1]` 이 날짜에 따라 두 시장을 오간다.
_DATA_COMPLETENESS_MARKET = "KR"

# ── 파싱 정규식 ────────────────────────────────────────────────────────────────────
_HEADING_RE = re.compile(r"^##\s+(?P<num>\d+)\.\s+(?P<rest>.+?)\s*$")
_SECTION_TOKEN_RE = re.compile(r"^(?P<token>[A-Z]{2,})\b")
_CHECKBOX_RE = re.compile(
    r"^-\s\[(?P<mark>[ xX])\]\s+(?P<id>[A-Z]{2,}-\d+[a-z]?)\s+(?P<title>.+?)\s*$"
)
#: 체크박스 항목 아래 들여쓴 불릿 = 그 항목의 세부 작업(잔여·분기). 2칸 이상 들여쓰기만 받는다.
_SUBITEM_RE = re.compile(r"^\s{2,}-\s+(?P<text>\S.*?)\s*$")
_BP_ROW_RE = re.compile(r"^\|\s*(?P<id>BP-\d+)\s*\|")
_SLICE_ROW_RE = re.compile(r"^\|\s*(?P<id>[A-Za-z0-9/\-]+)\s*\|")
_CHANGELOG_SECTION_RE = re.compile(
    # 구분자 = em dash(U+2014, 현행 표기) · en dash(U+2013) · 하이픈 중 무엇이든 받는다.
    r"^##\s+(?P<date>\d{4}-\d{2}-\d{2})\s*(?:[\u2014\u2013-]\s*(?P<title>.*))?$"
)
_ATLAS_H2_RE = re.compile(
    r"<h2[^>]*\sid=\"(?P<id>[^\"]+)\"[^>]*>(?P<title>.*?)</h2>", re.DOTALL
)
_TAG_RE = re.compile(r"<[^>]+>")

#: 관련 ID 표기 전개 — 숫자 범위(`STR-3~18`)·문자 열거(`S3-a·b·c·d`)·단일(`MEA-12`)·슬라이스(`S4`).
#: 순서가 곧 우선순위다(왼쪽부터 비겹침 매칭).
_ID_TOKEN_RE = re.compile(
    r"(?P<range>(?P<rprefix>[A-Z]{2,}|S\d+)-(?P<rstart>\d+)~(?P<rend>\d+))"
    r"|(?P<letters>(?P<lprefix>S\d+)-(?P<lfirst>[A-Za-z])(?P<lrest>(?:·[A-Za-z])+))"
    r"|(?P<numlist>(?P<nprefix>[A-Z]{2,})-(?P<nfirst>\d+)(?P<nrest>(?:·\d+)+))"
    r"|(?P<single>(?:[A-Z]{2,})-\d+[a-z]?|S\d+-[A-Za-z])"
    r"|(?P<slice>S\d+)(?![\w\-])"
)


def expand_related_ids(cell: str) -> list[str]:
    """PLAN §0 `관련 ID` 칸 문자열을 개별 ID 목록으로 전개한다(중복 제거·등장 순서 유지).

    `STR-3~18` → STR-3 … STR-18 · `S3-a·b·c·d` → S3-a·S3-b·S3-c·S3-d · `DAT-6·7·9` → DAT-6·DAT-7·DAT-9 · `S4` → S4.
    ID 표기가 하나도 없으면 빈 목록을 돌려준다(호출자가 errors 에 싣는다).
    """
    out: list[str] = []

    def push(value: str) -> None:
        if value not in out:
            out.append(value)

    for m in _ID_TOKEN_RE.finditer(cell):
        if m.group("range"):
            start, end = int(m.group("rstart")), int(m.group("rend"))
            step = 1 if end >= start else -1
            for n in range(start, end + step, step):
                push(f"{m.group('rprefix')}-{n}")
        elif m.group("letters"):
            prefix = m.group("lprefix")
            push(f"{prefix}-{m.group('lfirst')}")
            for suffix in m.group("lrest").split("·"):
                if suffix:
                    push(f"{prefix}-{suffix}")
        elif m.group("numlist"):
            prefix = m.group("nprefix")
            push(f"{prefix}-{m.group('nfirst')}")
            for suffix in m.group("nrest").split("·"):
                if suffix:
                    push(f"{prefix}-{suffix}")
        elif m.group("single"):
            push(m.group("single"))
        else:
            push(m.group("slice"))
    return out


def _table_cells(line: str) -> list[str]:
    """마크다운 표 한 줄 → 칸 목록(양끝 파이프 제거·각 칸 trim)."""
    body = line.strip()
    if body.startswith("|"):
        body = body[1:]
    if body.endswith("|"):
        body = body[:-1]
    return [cell.strip() for cell in body.split("|")]


def _status_from_note(note: str) -> str:
    """슬라이스 `내용` 칸의 굵은 표기로 상태 판정(PLAN 규칙: `**완료` / `**진행 중`)."""
    if "**완료" in note:
        return "done"
    if "**진행 중" in note:
        return "in_progress"
    return "open"


PLAN_TOPICS_REL = "plan"
#: 루트 `PLAN.md` 는 색인·큰 그림·사다리·슬라이스, 세부 열린 항목은 `plan/<주제>.md`(설계 원문 보존, 대표님 2026-09-20).
#: 주제 문서는 §0/§1 표 없이 `## N. TOKEN` 절 + 체크박스만 가지므로 `require_tables=False` 로 읽는다.


def parse_plan(text: str, *, require_tables: bool = True) -> dict[str, Any]:
    """PLAN.md(또는 `plan/*.md` 주제 문서) 전문 → `{"big_picture": [...], "slices": [...], "open_items": {...}, "errors": [...]}`.

    ``require_tables=False`` = 주제 문서: §0 큰 그림·§1 슬라이스 표가 없어도 오류가 아니고 체크박스 0건도
    호출자가 병합 뒤 판정한다.

    `big_picture` 항목의 `related_ids` 는 전개된 ID 목록이고, 항목 해소(제목·상태)는
    :func:`PlanReader._resolve` 가 슬라이스·열린 항목·CHANGELOG 를 대조해 채운다.
    """
    errors: list[str] = []
    big_picture: list[dict[str, Any]] = []
    slices: list[dict[str, Any]] = []
    open_items: dict[str, list[dict[str, Any]]] = {}

    section_token: str | None = None
    in_big_picture = False
    in_slices = False

    for raw in text.splitlines():
        heading = _HEADING_RE.match(raw)
        if heading:
            num = heading.group("num")
            rest = heading.group("rest")
            in_big_picture = num == "0"
            in_slices = num == "1"
            token_match = _SECTION_TOKEN_RE.match(rest)
            section_token = token_match.group("token") if token_match else None
            if section_token in _SECTION_ORDER:
                open_items.setdefault(section_token, [])
            continue
        if raw.startswith("#"):
            # §0/§1 이 아닌 다른 제목 계층에 들어가면 표 수집을 끊는다.
            in_big_picture = in_slices = False
            continue

        if in_big_picture:
            row = _BP_ROW_RE.match(raw)
            if row:
                cells = _table_cells(raw)
                if len(cells) < 4:
                    errors.append(f"PLAN §0 표 칸 부족({len(cells)}): {raw.strip()[:120]}")
                    continue
                related_raw = cells[3]
                related = expand_related_ids(related_raw)
                if not related:
                    errors.append(
                        f"PLAN §0 {cells[0]} 관련 ID 파싱 0건 (원문: {related_raw!r})"
                    )
                big_picture.append({
                    "id": cells[0],
                    "goal": cells[1],
                    "done_when": cells[2],
                    "related_raw": related_raw,
                    "related_ids": related,
                })
            continue

        if in_slices:
            if not raw.lstrip().startswith("|"):
                continue
            cells = _table_cells(raw)
            row = _SLICE_ROW_RE.match(raw)
            if not row or cells[0] in ("#", "") or set(cells[0]) <= {"-", ":"}:
                continue  # 헤더·구분선
            if len(cells) < 4:
                errors.append(f"PLAN §1 표 칸 부족({len(cells)}): {raw.strip()[:120]}")
                continue
            slices.append({
                "id": cells[0],
                "title": cells[1],
                "status": _status_from_note(cells[2]),
                "note": cells[2],
                "approval": cells[3],
            })
            continue

        item = _CHECKBOX_RE.match(raw)
        if item:
            if section_token not in _SECTION_ORDER:
                errors.append(
                    f"PLAN 체크박스 {item.group('id')} 가 알려진 절(STR/DAT/MEA/OPS/LIVE/OWN) 밖에 있음"
                )
                continue
            open_items.setdefault(section_token, []).append({
                "id": item.group("id"),
                "title": item.group("title"),
                "status": "done" if item.group("mark") in ("x", "X") else "open",
                "section": section_token,
                "substeps": [],
            })
            continue

        # 항목 아래 들여쓴 불릿 = 그 항목의 세부(예: `  - 잔여(S2-B 후): …`).
        # 화면의 계획 계층 3단(큰 그림 → 항목 → 세부)이 이 줄을 쓴다. 본문을 그대로 싣는다.
        sub = _SUBITEM_RE.match(raw)
        if sub and section_token in _SECTION_ORDER and open_items.get(section_token):
            open_items[section_token][-1]["substeps"].append(sub.group("text"))

    if require_tables:
        if not big_picture:
            errors.append("PLAN §0 큰 그림 표를 찾지 못함(`| BP-n |` 행 0건)")
        if not slices:
            errors.append("PLAN §1 슬라이스 표를 찾지 못함")
        if not any(open_items.values()):
            errors.append("PLAN §2~§7 체크박스 항목 0건")

    ordered = {token: open_items[token] for token in _SECTION_ORDER if token in open_items}
    ordered.update({k: v for k, v in open_items.items() if k not in ordered})
    return {
        "big_picture": big_picture,
        "slices": slices,
        "open_items": ordered,
        "errors": errors,
    }


def merge_plan_topics(plan: dict[str, Any], topics: list[tuple[str, str]]) -> dict[str, Any]:
    """루트 PLAN 판독 결과에 `plan/*.md` 주제 문서의 체크박스 항목을 절(STR/DAT/…)별로 이어 붙인다.

    ``topics`` = ``[(상대경로, 본문), ...]``(경로순). 같은 ID 가 두 문서에 있으면 오류로 싣는다(조용히 덮어쓰지 않는다).
    루트 + 주제 문서를 합쳐도 체크박스가 0건이면 그때 오류다.
    """
    merged: dict[str, list[dict[str, Any]]] = {k: list(v) for k, v in plan["open_items"].items()}
    # 루트 단독 판독의 "체크박스 0건" 은 주제 문서를 합친 뒤에만 판정한다(아래에서 다시 검사).
    errors = [e for e in plan["errors"] if e != "PLAN §2~§7 체크박스 항목 0건"]
    seen: dict[str, str] = {
        row["id"]: PLAN_REL for rows in merged.values() for row in rows
    }
    for rel, text in topics:
        parsed = parse_plan(text, require_tables=False)
        errors.extend(f"{rel}: {err}" for err in parsed["errors"])
        for token, rows in parsed["open_items"].items():
            for row in rows:
                if row["id"] in seen:
                    errors.append(f"{rel}: {row['id']} 가 {seen[row['id']]} 에도 있음(중복 ID)")
                    continue
                seen[row["id"]] = rel
                merged.setdefault(token, []).append({**row, "source": rel})
    if not any(merged.values()):
        errors.append("PLAN §2~§7 + plan/*.md 체크박스 항목 0건")
    ordered = {token: merged[token] for token in _SECTION_ORDER if token in merged}
    ordered.update({k: v for k, v in merged.items() if k not in ordered})
    return {**plan, "open_items": ordered, "errors": errors}


def parse_status_cursor(text: str) -> dict[str, Any]:
    """STATUS.md → `{"cursor": {...}, "errors": [...]}`. 값은 마크다운 원문 그대로 싣는다."""
    cursor: dict[str, str | None] = {"now": None, "running": None, "next": None, "decisions": None}
    errors: list[str] = []
    in_cursor = False
    for raw in text.splitlines():
        stripped = raw.strip()
        if stripped.startswith("##"):
            in_cursor = stripped.startswith("## 커서")
            continue
        if not in_cursor or not stripped:
            continue
        for label, key in _CURSOR_LABELS:
            if stripped.startswith(label):
                cursor[key] = stripped[len(label):].strip()
                break
    if not any(cursor.values()):
        errors.append("STATUS.md `## 커서` 절에서 현재/가동/다음/결정 대기 줄을 찾지 못함")
    else:
        missing = [label for label, key in _CURSOR_LABELS if not cursor[key]]
        if missing:
            errors.append("STATUS.md 커서 줄 누락: " + " ".join(missing))
    return {"cursor": cursor, "errors": errors}


def parse_changelog(text: str, *, limit: int = _RECENT_DONE_LIMIT) -> dict[str, Any]:
    """CHANGELOG.md → 최근 절 `limit` 개(`{"date","title"}`) + 본문에 등장하는 ID 집합."""
    recent: list[dict[str, str]] = []
    errors: list[str] = []
    for raw in text.splitlines():
        m = _CHANGELOG_SECTION_RE.match(raw.strip())
        if m and len(recent) < limit:
            recent.append({"date": m.group("date"), "title": (m.group("title") or "").strip()})
    if not recent:
        errors.append("CHANGELOG.md 에서 `## YYYY-MM-DD — 제목` 절을 찾지 못함")
    return {"recent_done": recent, "errors": errors}


def changelog_id_lines(text: str) -> dict[str, str]:
    """CHANGELOG 본문에 등장하는 계획 ID → 그 ID 가 처음 나온 줄(완료 근거 표시용).

    PLAN 에서 닫힌 항목은 지워지므로, BP 의 관련 ID 가 PLAN 에 없고 여기 있으면 done 으로 센다.
    """
    found: dict[str, str] = {}
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        for m in re.finditer(r"\b(?:[A-Z]{2,}-\d+[a-z]?|S\d+-[A-Za-z])\b", line):
            found.setdefault(m.group(0), line)
    return found


CODE_ROOT_REL = "stockbot"

# 코드 파일 → 정답지 11단 귀속. 첫 매치가 이긴다(긴 접두어를 먼저 둔다).
# 대표님 2026-09-15: "모든 코드 파일들이 정답지랑 연결되게, 하나도 빠짐없이."
# 어느 단계에도 고유하게 속하지 않는 기반 코드는 버리지 않고 `common` 으로 분류한다 —
# 미분류를 숨기지 않기 위해서다(화면이 `common` 을 따로 센다).
CODE_STAGE_RULES: tuple[tuple[str, str], ...] = (
    ("stockbot/app/scan/", "scan"),
    ("stockbot/app/runtime/", "execution"),
    ("stockbot/app/", "brief"),
    ("stockbot/market_data/", "collect"),
    ("stockbot/markets/kr/gates/", "scan"),
    ("stockbot/markets/kr/signals/", "scan"),
    ("stockbot/markets/kr/analysis/", "score"),
    ("stockbot/markets/us/analysis/", "score"),
    ("stockbot/markets/", "collect"),
    ("stockbot/integrations/", "collect"),
    ("stockbot/shared/kis/", "collect"),
    ("stockbot/structure/", "scan"),
    ("stockbot/strategies/", "score"),
    ("stockbot/scenario/", "scenario"),
    ("stockbot/entry/", "entry"),
    ("stockbot/shared/quant/", "sizing"),
    ("stockbot/position/", "manage"),
    ("stockbot/risk/", "risk"),
    ("stockbot/portfolio/", "risk"),
    ("stockbot/execution/", "execution"),
    ("stockbot/learning/", "review"),
    ("stockbot/analysis/", "review"),
    ("stockbot/surface/", "brief"),
    ("stockbot/shared/", "common"),
    ("stockbot/", "common"),
)


def stage_of_code(rel_path: str) -> str:
    """코드 파일 상대경로 → 정답지 단계 id. 규칙에 안 걸리면 ``common``."""
    for prefix, stage in CODE_STAGE_RULES:
        if rel_path.startswith(prefix):
            return stage
    return "common"


def scan_code_inventory(root: Path) -> dict[str, Any]:
    """`stockbot/**/*.py` 전수 + 단계 귀속. 화면이 "코드 ↔ 정답지" 연결 누락을 계산한다.

    파일 내용은 읽지 않는다(크기만 stat). 정직성: 루트 부재·스캔 실패는 ``errors`` 로 올린다.
    """
    errors: list[str] = []
    base = root / CODE_ROOT_REL
    if not base.is_dir():
        return {"code_inventory": {"root": CODE_ROOT_REL, "files": [], "counts": {}}, "errors": [
            f"코드 루트 없음: {base}"
        ]}

    files: list[dict[str, Any]] = []
    counts: dict[str, int] = {}
    try:
        for path in sorted(base.rglob("*.py")):
            if "__pycache__" in path.parts:
                continue
            rel = path.relative_to(root).as_posix()
            stage = stage_of_code(rel)
            try:
                size = path.stat().st_size
            except OSError:
                size = -1
                errors.append(f"코드 파일 stat 실패: {rel}")
            files.append({"p": rel, "b": size, "s": stage})
            counts[stage] = counts.get(stage, 0) + 1
    except OSError as exc:
        errors.append(f"코드 인벤토리 스캔 실패: {type(exc).__name__}: {exc}")

    if not files:
        errors.append(f"{CODE_ROOT_REL} 아래 .py 파일을 찾지 못함")
    return {"code_inventory": {"root": CODE_ROOT_REL, "files": files, "counts": counts},
            "errors": errors}


def parse_atlas_sections(html: str) -> dict[str, Any]:
    """atlas.html → `[{"id","title","url"}]` 전수(h2 의 id·제목). 태그·공백은 정리한다."""
    sections: list[dict[str, str]] = []
    errors: list[str] = []
    for m in _ATLAS_H2_RE.finditer(html):
        title = _TAG_RE.sub("", m.group("title"))
        title = re.sub(r"\s+", " ", title).strip()
        sections.append({"id": m.group("id"), "title": title, "url": f"/atlas#{m.group('id')}"})
    if not sections:
        errors.append("atlas.html 에서 id 가 있는 <h2> 를 찾지 못함")
    return {"atlas_sections": sections, "errors": errors}


def _read_text(path: Path, label: str, errors: list[str]) -> str | None:
    try:
        return path.read_text(encoding="utf-8")
    except FileNotFoundError:
        errors.append(f"{label} 없음: {path}")
    except OSError as exc:
        errors.append(f"{label} 읽기 실패: {type(exc).__name__}: {exc}")
    return None


class PlanReader:
    """`/api/plan` 의 `plan.v1` 조립기 — PLAN·STATUS·CHANGELOG·atlas.html 직독(쓰기 0).

    ``root`` = 저장소 루트(문서 3종 기준). ``atlas_template`` 은 대시보드 패키지의 템플릿 경로라
    루트와 독립이다(기본값 = 이 패키지의 ``templates/atlas.html``).
    """

    def __init__(
        self,
        root: str | Path,
        *,
        atlas_template: str | Path | None = None,
        learning_dir: str | Path = DATA_LEARNING_DIR,
        ttl_seconds: float = _TTL_SECONDS,
    ) -> None:
        self._root = Path(root).resolve()
        self._learning_dir = Path(learning_dir)
        self._atlas = (
            Path(atlas_template) if atlas_template is not None
            else Path(__file__).parent / "templates" / "atlas.html"
        )
        self._ttl = ttl_seconds
        self._cache: dict[str, Any] | None = None
        self._cache_at: float = -1.0
        self._cache_fingerprint: tuple[tuple[str, int, float], ...] | None = None

    # ------------------------------------------------------------------ public
    def report(self) -> dict[str, Any]:
        """60초 TTL 캐시. 소스 파일 mtime·크기가 바뀌면 TTL 안이어도 즉시 재파싱한다."""
        now = time.monotonic()
        fingerprint = self._fingerprint()
        if (
            self._cache is not None
            and fingerprint == self._cache_fingerprint
            and (now - self._cache_at) < self._ttl
        ):
            return self._cache
        data = self._build()
        self._cache = data
        self._cache_at = now
        self._cache_fingerprint = fingerprint
        return data

    # ------------------------------------------------------------------ internals
    def _sources(self) -> tuple[Path, Path, Path, Path]:
        return (
            self._root / PLAN_REL,
            self._root / STATUS_REL,
            self._root / CHANGELOG_REL,
            self._atlas,
        )

    def _topic_paths(self) -> list[Path]:
        """`plan/*.md` 를 경로순으로. 디렉터리가 없으면 빈 목록(주제 문서는 선택)."""
        topics = self._root / PLAN_TOPICS_REL
        if not topics.is_dir():
            return []
        return sorted(path for path in topics.glob("*.md") if path.is_file())

    def _fingerprint(self) -> tuple[tuple[str, int, float], ...]:
        out: list[tuple[str, int, float]] = []
        for path in (*self._sources(), *self._topic_paths()):
            try:
                st = path.stat()
            except OSError:
                out.append((str(path), -1, -1.0))
            else:
                out.append((str(path), st.st_size, st.st_mtime))
        return tuple(out)

    def _build(self) -> dict[str, Any]:
        errors: list[str] = []
        plan_path, status_path, changelog_path, atlas_path = self._sources()

        plan_text = _read_text(plan_path, PLAN_REL, errors)
        plan = (
            parse_plan(plan_text) if plan_text is not None
            else {"big_picture": [], "slices": [], "open_items": {}, "errors": []}
        )
        topics: list[tuple[str, str]] = []
        for path in self._topic_paths():
            rel = path.relative_to(self._root).as_posix()
            text = _read_text(path, rel, errors)
            if text is not None:
                topics.append((rel, text))
        plan = merge_plan_topics(plan, topics)
        errors.extend(plan["errors"])

        status_text = _read_text(status_path, STATUS_REL, errors)
        status = (
            parse_status_cursor(status_text) if status_text is not None
            else {"cursor": {"now": None, "running": None, "next": None, "decisions": None},
                  "errors": []}
        )
        errors.extend(status["errors"])

        changelog_text = _read_text(changelog_path, CHANGELOG_REL, errors)
        changelog = (
            parse_changelog(changelog_text) if changelog_text is not None
            else {"recent_done": [], "errors": []}
        )
        errors.extend(changelog["errors"])
        changelog_ids = changelog_id_lines(changelog_text) if changelog_text is not None else {}

        atlas_html = _read_text(atlas_path, "atlas.html", errors)
        atlas = (
            parse_atlas_sections(atlas_html) if atlas_html is not None
            else {"atlas_sections": [], "errors": []}
        )
        errors.extend(atlas["errors"])

        inventory = scan_code_inventory(self._root)
        errors.extend(inventory["errors"])

        index = self._index(plan)
        gaps = self._data_gaps(errors)
        big_picture = [
            self._big_picture_entry(bp, index, changelog_ids, errors, gaps)
            for bp in plan["big_picture"]
        ]

        open_count = sum(
            1 for rows in plan["open_items"].values() for row in rows if row["status"] == "open"
        )
        return {
            "schema_version": SCHEMA_VERSION,
            "generated_at_utc": datetime.now(UTC).isoformat(),
            "source_commit": self._source_commit(errors),
            "cursor": status["cursor"],
            "big_picture": big_picture,
            "slices": plan["slices"],
            "open_items": plan["open_items"],
            "recent_done": changelog["recent_done"],
            "atlas_sections": atlas["atlas_sections"],
            "code_inventory": inventory["code_inventory"],
            "totals": {"open": open_count, "done_recent": len(changelog["recent_done"])},
            "errors": errors,
        }

    @staticmethod
    def _index(plan: dict[str, Any]) -> dict[str, dict[str, Any]]:
        """ID → 항목(열린 항목 우선, 그 다음 슬라이스). 같은 ID 가 겹치면 PLAN 본문 항목을 쓴다."""
        index: dict[str, dict[str, Any]] = {}
        for row in plan["slices"]:
            index[row["id"]] = {
                "id": row["id"], "title": row["title"],
                "status": row["status"], "section": "SLICE",
            }
        for section, rows in plan["open_items"].items():
            for row in rows:
                index[row["id"]] = {
                    "id": row["id"], "title": row["title"],
                    "status": row["status"], "section": section,
                }
        return index

    @staticmethod
    def _big_picture_entry(
        bp: dict[str, Any],
        index: dict[str, dict[str, Any]],
        changelog_ids: dict[str, str],
        errors: list[str],
        data_gaps: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        items: list[dict[str, Any]] = []
        missing: list[str] = []
        for ident in bp["related_ids"]:
            hit = index.get(ident)
            if hit is not None:
                items.append(dict(hit))
                continue
            line = changelog_ids.get(ident)
            if line is not None:
                # PLAN 에서 닫힌 항목은 지워진다 — CHANGELOG 근거로 done 으로 센다.
                items.append({
                    "id": ident, "title": line[:240],
                    "status": "done", "section": "CHANGELOG",
                })
                continue
            missing.append(ident)
            errors.append(
                f"{bp['id']} 관련 ID {ident} 를 PLAN·CHANGELOG 에서 찾지 못함(진행률 분모 제외)"
            )
        done = sum(1 for row in items if row["status"] == "done")
        progress: dict[str, Any] = {"done": done, "total": len(items)}
        # 데이터 수집 완결 BP 는 체크박스 개수가 아니라 **요구 입력 축 결손 수**가 진짜 진행률이다.
        # 리포트가 있을 때만 additive 로 싣는다(없으면 필드 자체를 만들지 않는다 — 0 위장 금지).
        if data_gaps is not None and _DATA_COMPLETENESS_ANCHOR_ID in bp["related_ids"]:
            progress["data_gaps"] = data_gaps
        return {
            "id": bp["id"],
            "goal": bp["goal"],
            "done_when": bp["done_when"],
            "related_raw": bp["related_raw"],
            "related_ids": bp["related_ids"],
            "missing_ids": missing,
            "progress": progress,
            "items": items,
        }

    def _data_gaps(self, errors: list[str]) -> dict[str, Any] | None:
        """최신 **KR** DAT-0 완결성 리포트 → 결손 요약 + `actionable`.

        `actionable` = `absent_data + partial_fill + stale` — 지금 데이터를 채워서 줄일 수 있는
        결손이다. `absent_producer`(생산자 구현)·`absent_imprint`(각인 신설)는 별 작업이라
        진행률 분자에서 뺀다(진행률이 손댈 수 없는 항목 때문에 영원히 안 움직이지 않게).

        리포트 자체가 없으면 ``None``(필드 미생성). 있는데 못 읽으면 ``errors`` 에 싣는다 —
        읽기 실패를 "결손 0" 으로 강등하지 않는다.
        """
        root = data_completeness_dir(self._learning_dir)
        try:
            files = sorted(root.glob(f"{_DATA_COMPLETENESS_MARKET}_*.json"))
        except OSError as exc:
            errors.append(f"완결성 리포트 디렉터리 읽기 실패: {type(exc).__name__}: {exc}")
            return None
        if not files:
            return None
        body = read_json_or_none(files[-1])
        if not isinstance(body, dict):
            errors.append(f"완결성 리포트 {files[-1].name} 판독 실패")
            return None
        summary = body.get("summary")
        if not isinstance(summary, dict):
            errors.append(f"완결성 리포트 {files[-1].name} summary 부재")
            return None
        window = body.get("window")
        return {
            "source": files[-1].name,
            "market": body.get("market"),
            "generated_at_utc": body.get("generated_at_utc"),
            "sessions_observed": (
                window.get("sessions_observed") if isinstance(window, dict) else None
            ),
            "total_axes": summary.get("total_axes"),
            "gaps": summary.get("gaps"),
            "actionable": summary.get("actionable"),
            "by_reason": summary.get("by_reason"),
        }

    def _source_commit(self, errors: list[str]) -> str | None:
        try:
            res = run_without_console(
                ["git", "rev-parse", "--short", "HEAD"],
                cwd=self._root, capture_output=True, text=True, timeout=5.0, check=False,
            )
        except (OSError, subprocess.SubprocessError) as exc:
            errors.append(f"git rev-parse 실패: {type(exc).__name__}: {exc}")
            return None
        commit = (res.stdout or "").strip()
        if res.returncode != 0 or not commit:
            errors.append(
                "git rev-parse --short HEAD 가 커밋을 내지 않음"
                f"(exit={res.returncode}, stderr={(res.stderr or '').strip()[:120]})"
            )
            return None
        return commit
