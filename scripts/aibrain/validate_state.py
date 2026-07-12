#!/usr/bin/env python3
"""aibrain validate_state — 상태 불변식 강제 검증기 (엔진 S-grade keystone, V3 재배선).

origin: CRYPTO_PROJECT/scripts/aibrain_validate_state.py (engine v0.7.0). 로직 verbatim,
**경로/임팩트만 STOCKBOT_V3로 재배선**(엔진 수정 아님 — 프로젝트별 설치 config). §6.3 자가강제
강화(pytest attestation·forward-evidence·30일 freeze·trial contract)는 별도 backlog AB-0006으로
제안(엔진 T1 자율수정 금지).

선언이 아니라 기계가 강제한다. LOOP boot pre-flight + commit 전 실행. 위반 시 exit≠0.

강제:
  1. backlog 스키마 + 허용값
  2. lock-claim + liveness(lease_until ISO TTL)
  3. verification = max-risk: declared impact + touched_paths/tags 파생 impact(자가태그 우회 차단)
  4. STATUS drift: 전체 (id,status,priority) 블록 비교
  5. meta ledger(events.jsonl): schema + hash chain + loosen/T1 거버넌스
  6. done evidence: 경로 존재 + journal/results에 'AB-id'+'verified' 포함(증거 제조 차단)

사용: python3 scripts/aibrain/validate_state.py [--fix-status] [--quiet]
"""
# ruff: noqa: UP017 — timezone.utc(3.9-safe)를 datetime.UTC(3.11+)로 자동수정 금지(system python3 호환 유지)
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from datetime import datetime, timedelta, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]   # scripts/aibrain/<this> → STOCKBOT_V3
BRAIN = ROOT / "aibrain"
BACKLOG = BRAIN / "state" / "backlog"
LOCK = BRAIN / "state" / "locks" / "project.lock"
STATUS = BRAIN / "state" / "STATUS.md"
EVENTS = BRAIN / "state" / "META_LOG" / "events.jsonl"
TRIALS = BRAIN / "state" / "trials"   # loosen 의 동결 계약 파일(trial contract)

# 누적 침식 감시(AB-0006 c): 30일 윈도 내 loosen 합계가 임계 초과 → freeze(재비준 전 추가 loosen 차단).
# 임계는 tunable(loosening_score 누적 의미). crypto EVOLUTION 문서화만 → V3 기계강제.
_LOOSENING_WINDOW_DAYS = 30
_LOOSENING_FREEZE_THRESHOLD = 5.0
# trial contract(AB-0006 d) 필수 동결 필드: 기간/표본하한/성공·회귀지표/롤백트리거(p-hacking 차단).
_TRIAL_REQUIRED = ("trial_id", "start", "sample_floor", "success_metric", "rollback_trigger")
_TRIAL_ID_RE = re.compile(r"\A[A-Za-z0-9._-]+\Z")   # path-traversal 차단(Codex): 안전 slug만
# ⚠️ 한계(Codex): loosening_score·direction·ts는 자기신고. score 산정표/derived 검증·trial 만료·silent
# 행 편집(전체 hash 재계산) 탐지는 git diff 등 외부 신뢰기록 필요(§6.3 b·향후). 현 freeze=rolling rate
# limit(threshold 넘으면 위반, 활동 노후화 시 자동 해제)이지 hard latch 아님.

# STATUS '현재:' 커서 상한(2026-07-02 AI-OS 감사 CRITICAL②: 커서 무한증식 → CLAUDE.md 미러
# 140KB 컨텍스트 폭주). sync_claude_cursor.py `_CURSOR_CAP_CHARS` 와 동일 값 — 완료 블록은
# docs/phases_archive.md 로 verbatim 이관(커서는 지금/다음만). 초과 = 불변식 위반(강화·strengthen).
_STATUS_CURSOR_CAP_CHARS = 20_000

VALID_STATUS = {"backlog", "designing", "in-progress", "awaiting-approval", "done", "rejected", "deferred"}
VALID_PRIORITY = {"P0", "P1", "P2", "P3"}
VALID_IMPACT = {"revenue", "safety", "code-quality", "infra", "docs", "learning", "execution"}
VALID_CHECK = {"docs-only", "internal-logic", "signal/quant", "risk/safety", "learning-loop", "infra/config", "external/security"}
REQUIRED = ["id", "title", "status", "priority", "impact_scope", "verification_required", "rollback", "approval_required", "touched_paths", "tags"]
# APPROVAL.md STOP 전체 범위 = owner 승인. 파일 기반(불명확X) + action tag. V3 재배선: launchd/plist/engine 추가.
APPROVAL_PATH = re.compile(
    r"\.env|secret|credential|\.key|\.pem|/auth|"                       # 시크릿
    r"requirements\.txt|pyproject\.toml|poetry\.lock|uv\.lock|package.*\.json|"  # deps
    r"aibrain/AUTHORITY\.md|aibrain/engine/|ENGINE_VERSION|"            # 권위/엔진(T1)
    r"scripts/aibrain/(validate_state|manifest)\.py|"                   # 강제기 자신(약화=우회, Codex)
    r"scheduler|webhook|_publish|publish_|crontab|launchd|\.plist|"     # 자동화/publish (V3)
    r"(^|[, /])env/"                                                     # V3 env 디렉터리
)
APPROVAL_TAGS = {"cron", "deps", "external-api", "security", "secret", "deploy",
                 "publish", "data-migration", "destructive", "authority-change", "notify-external"}

# impact → 허용 검증 class (max-risk wins). 교집합 비면 위반. code-quality/docs 무요구.
IMPACT_ACCEPTABLE = {
    "learning": {"learning-loop"},
    "safety": {"risk/safety", "external/security"},
    "execution": {"risk/safety", "external/security"},
    "revenue": {"risk/safety", "learning-loop", "signal/quant", "internal-logic", "external/security"},
    "infra": {"infra/config", "internal-logic", "risk/safety", "learning-loop", "external/security"},
}
# touched_paths/tags 패턴 → 파생 impact (자가태그 낮춤 우회 차단). 정밀(generic 경로 제외). V3 경로.
PATH_IMPACT = [
    # safety: 주문/리스크/합성스톱/거버넌스 강제기. trade/execute=발주 유일 지점+KIS order 스택(transport
    # order-POST 안전계약)·trade/shared/kis=read-only KIS 코어·trade/manage=합성 소프트웨어 스톱
    # (PositionManager)·trade/entry=진입 결정·trade/infra/runtime=order_loop/observe/shadow/supervisor·
    # data/state/=crash-only 권위 영속(포지션·큐 원장)·강제기 자신(validate_state). 경로는 trade/ 4계층
    # (2026-07-12 S7 재설계 후 — 구 engine/·v3_trader/·shared/ 소멸. 경로 현행화 = owner 승인 2026-07-12).
    (re.compile(
        r"trade/(risk|manage|entry|execute)|trade/infra/runtime|trade/shared/kis|"
        r"kis_order_client|order_loop|order_state_machine|order_reconciler|"
        r"protective_order|paper_broker|risk_engine|position_store|supervisor|kill_switch|shadow_lifecycle|"
        r"scripts/aibrain/(validate_state|manifest)|(^|[, ])data/state/"), "safety"),
    (re.compile(
        r"reject_tracker|tag_verdict|verdict_runner|activation_policy|sector_rs|close_strength|"
        r"trade/strategy|trade/shared/quant|trade/learn"), "learning"),
    (re.compile(r"aibrain/engine"), "safety"),   # 엔진 거버넌스 변경 = 고위험
    (re.compile(r"(^|[, /])env/|env_loader|\.env"), "infra"),
]
TAG_IMPACT = {"trading-logic": "safety", "learning-loop": "learning", "governance": "safety"}
META_REQUIRED = ["ts", "change_class", "direction", "loosening_score", "files", "approved_by", "rollback", "prev_hash"]


def _parse_frontmatter(text: str) -> dict:
    m = re.match(r"^---\n(.*?)\n---", text, re.S)
    if not m:
        return {}
    fm: dict = {}
    for line in m.group(1).splitlines():
        if ":" not in line:
            continue
        k, _, v = line.partition(":")
        k, v = k.strip(), v.strip()
        if v.startswith("["):
            end = v.rfind("]")
            inner = v[1:end].strip() if end > 0 else v[1:].strip()
            fm[k] = [x.strip().strip('"').strip("'") for x in inner.split(",") if x.strip()]
        else:
            v = re.sub(r"\s+#.*$", "", v).strip()
            fm[k] = None if v in ("null", "") else v.strip('"').strip("'")
    return fm


def _lock() -> tuple[dict | None, bool]:
    if not LOCK.exists():
        return None, False
    d = {}
    for line in LOCK.read_text().splitlines():
        if ":" in line:
            k, _, v = line.partition(":")
            d[k.strip()] = v.strip()
    try:
        lease = datetime.fromisoformat(d.get("lease_until", "").replace("Z", "+00:00"))
        live = datetime.now(timezone.utc) < lease
    except (ValueError, TypeError):
        live = False
    return d, live


def _derived_impacts(fm: dict) -> set:
    """touched_paths + tags 에서 risk floor 재산출(선언 impact 낮춤 우회 차단)."""
    out: set = set()
    blob = " ".join(fm.get("touched_paths") or [])
    for rx, imp in PATH_IMPACT:
        if rx.search(blob):
            out.add(imp)
    for t in (fm.get("tags") or []):
        if t in TAG_IMPACT:
            out.add(TAG_IMPACT[t])
    return out


def _items() -> dict:
    return {f.name: _parse_frontmatter(f.read_text(encoding="utf-8")) for f in sorted(BACKLOG.glob("AB-*.md"))}


def _rows_from_items(items: dict) -> list[tuple]:
    rows = []
    for fm in items.values():
        if fm.get("status") != "done":
            rows.append((fm.get("id"), fm.get("status"), fm.get("priority")))
    return rows


def _rows_from_status() -> list[tuple]:
    if not STATUS.exists():
        return []
    out, in_sec = [], False
    for line in STATUS.read_text(encoding="utf-8").splitlines():
        if line.startswith("## ") and "backlog 요약" in line:
            in_sec = True
            continue
        if in_sec and line.startswith("## "):
            break
        if in_sec and line.startswith("| AB-"):
            cells = [c.strip() for c in line.split("|")[1:-1]]
            if len(cells) >= 4:
                out.append((cells[0], cells[2], cells[3]))
    return out


def regenerate_status_table(items: dict) -> str:
    active, done = [], []
    for fm in items.values():
        st = fm.get("status", "?")
        if st == "done":
            done.append(fm.get("id", "?"))
        else:
            active.append(f"| {fm.get('id','?')} | {str(fm.get('title',''))[:34]} | {st} | {fm.get('priority','?')} |")
    return "| id | title | status | pri |\n|---|---|---|---|\n" + "\n".join(active) + f"\n\n> done: {', '.join(done)}"


def _fix_status_file(table: str) -> None:
    if not STATUS.exists():
        return
    lines = STATUS.read_text(encoding="utf-8").splitlines()
    out, i = [], 0
    while i < len(lines):
        out.append(lines[i])
        if lines[i].startswith("## ") and "backlog 요약" in lines[i]:
            i += 1
            while i < len(lines) and not lines[i].startswith("## "):
                if lines[i].startswith(">") and "generated" in lines[i]:
                    out.append(lines[i])
                i += 1
            out.append(table)
            if i < len(lines):
                out.append("")
            continue
        i += 1
    STATUS.write_text("\n".join(out) + "\n", encoding="utf-8")


# clean pytest summary: non-zero passed(>=1) ∧ 같은 라인에 failed/error 없음(Codex: "0 passed"·
# "1 failed, 2 passed"·"2 errors, 3 passed"는 실패런이라 attest 불가). 산문 "passed review"도 불충분.
_PYTEST_PASS_RE = re.compile(r"\b[1-9]\d*\s+passed\b")
_PYTEST_FAIL_RE = re.compile(r"\b\d+\s+(failed|error)")


def _evidence_journals(fm: dict, item_id: str) -> list[str]:
    """item_id를 담은 evidence 검증기록(JOURNAL/verdict_reports) 본문 수집. 증거 제조 차단 whitelist.

    (중복 링크는 합치지 않음 — 같은 파일이 두 번 링크되면 두 번 들어갈 수 있으나 검사 결과엔 무영향.)
    """
    out: list[str] = []
    for p in (fm.get("evidence_links") or []):
        # whitelist 현행화(owner 승인 2026-07-12): verdict_reports = 구 shared/ → data/learning/ (S7 D5).
        if not ("state/JOURNAL/" in p or "data/learning/verdict_reports/" in p):
            continue
        fp = ROOT / p
        if not fp.exists():
            continue
        txt = fp.read_text(encoding="utf-8", errors="ignore")
        if item_id in txt:
            out.append(txt)
    return out


def _pytest_summary_ok(txt: str) -> bool:
    """**clean** pytest summary 라인이 있나: 같은 라인에 non-zero passed ∧ failed/error 없음(Codex).

    crypto aibrain은 done-evidence를 'verified' 문자열만 검사(선언≠실행 갭, EVOLUTION 문서화만). V3는
    코드검증 done이면 저널에 실제 통과 런 요약을 기계강제 → "테스트 돌렸다" 자기보고가 아니라 실행 증거 요구.
    line 단위라 산문 "3 failed earlier" 같은 다른 줄은 clean summary 줄 판정에 영향 없음.
    """
    for line in txt.splitlines():
        if _PYTEST_PASS_RE.search(line) and not _PYTEST_FAIL_RE.search(line):
            return True
    return False


def _parse_event_ts(ts: object) -> datetime | None:
    """ISO ts(예: 2026-06-08T00:00:00Z) → aware datetime, 파싱불가 → None."""
    if not isinstance(ts, str):
        return None
    try:
        d = datetime.fromisoformat(ts.replace("Z", "+00:00"))
    except ValueError:
        return None
    return d if d.tzinfo else d.replace(tzinfo=timezone.utc)


def _check_trial_contract(e: dict, n: int) -> list[str]:
    """loosen 이벤트의 trial_id가 가리키는 trial contract 파일 실존 + 필수 동결필드(AB-0006 d)."""
    tid = e.get("trial_id")
    if not tid:
        return []  # trial_id 부재는 거버넌스 체크(loosen→trial_id)가 별도로 잡음
    if not (isinstance(tid, str) and _TRIAL_ID_RE.match(tid)):
        return [f"[meta] L{n}: trial_id {tid!r} 불안전(path-traversal/형식)"]  # 경로조작 차단(Codex)
    tp = TRIALS / f"{tid}.json"
    if not tp.exists():
        return [f"[meta] L{n}: loosen trial_id '{tid}' 의 contract 파일 {tp.name} 없음(동결 미체결)"]
    try:
        tj = json.loads(tp.read_text(encoding="utf-8"))
    except (json.JSONDecodeError, OSError):
        return [f"[meta] L{n}: trial contract {tp.name} JSON/읽기 실패"]
    if not isinstance(tj, dict):
        return [f"[meta] L{n}: trial contract {tp.name} 가 객체 아님"]
    if tj.get("trial_id") != tid:
        # stale/다른 trial 파일 재사용 차단: 파일 내부 trial_id가 참조와 일치해야 함(Codex)
        return [f"[meta] L{n}: trial contract {tp.name} 의 trial_id가 이벤트와 불일치"]
    miss = [k for k in _TRIAL_REQUIRED if k not in tj]
    return [f"[meta] L{n}: trial contract {tp.name} 필수 동결필드 누락 {miss}"] if miss else []


def validate_meta() -> list[str]:
    errs: list[str] = []
    if not EVENTS.exists():
        return ["[meta] events.jsonl 없음"]
    prev = "GENESIS"
    prev_ts: datetime | None = None                   # ledger ts 비감소(append-only) 강제용
    loosen_window: list[tuple[datetime, float]] = []  # (ts, loosening_score) — 30일 freeze 집계용
    for n, line in enumerate(EVENTS.read_text(encoding="utf-8").splitlines(), 1):
        if not line.strip():
            continue
        try:
            e = json.loads(line)
        except json.JSONDecodeError:
            errs.append(f"[meta] L{n}: JSON 실패")
            continue
        for req in META_REQUIRED:
            if req not in e:
                errs.append(f"[meta] L{n}: 필수 '{req}' 없음")
        if not isinstance(e.get("loosening_score"), (int, float)):
            errs.append(f"[meta] L{n}: loosening_score 숫자 아님")
        if str(e.get("change_class", "")).split("/")[0] not in ("T0", "T1", "T2"):
            errs.append(f"[meta] L{n}: change_class '{e.get('change_class')}' invalid")
        if e.get("direction") not in ("strengthen", "loosen"):
            errs.append(f"[meta] L{n}: direction invalid")
        # ledger ts 비감소(append-only) — backdate로 freeze 윈도 우회 차단(Codex HIGH)
        ts_dt = _parse_event_ts(e.get("ts"))
        if ts_dt is not None and prev_ts is not None and ts_dt < prev_ts:
            errs.append(f"[meta] L{n}: ts 역행(backdate 금지, append-only ledger): {e.get('ts')}")
        if ts_dt is not None:
            prev_ts = ts_dt
        # 거버넌스: loosen → reviewer+trial+score>0, T1/T0 → owner 승인
        if e.get("direction") == "loosen":
            if (not e.get("reviewer") or not e.get("trial_id")
                    or not (e.get("loosening_score") or 0) > 0):
                errs.append(f"[meta] L{n}: loosen 인데 reviewer/trial_id/loosening_score 미충족(거버넌스)")
            errs += _check_trial_contract(e, n)   # (d) trial contract 파일 실존+동결필드
            if ts_dt is None:
                # loosen은 ts 파싱불가면 fail-closed(freeze 윈도 silent escape 차단, Codex HIGH)
                errs.append(f"[meta] L{n}: loosen 인데 ts 파싱불가({e.get('ts')!r}) — 윈도 집계 불가 fail-closed")
            elif isinstance(e.get("loosening_score"), (int, float)):
                loosen_window.append((ts_dt, float(e["loosening_score"])))
        cc = str(e.get("change_class", ""))
        if ("T1" in cc or "T0" in cc) and e.get("approved_by") != "owner":
            errs.append(f"[meta] L{n}: T1/T0 변경인데 approved_by != owner")
        if e.get("prev_hash") != prev:
            errs.append(f"[meta] L{n}: hash chain 끊김(prev={e.get('prev_hash')} 기대={prev})")
        prev = hashlib.sha256(json.dumps(e, ensure_ascii=False, sort_keys=True).encode()).hexdigest()[:16]
    # (c) 30일 누적 loosening freeze: 최신 loosen 기준 윈도 합계 초과 → 재비준 전 freeze
    if loosen_window:
        latest = max(ts for ts, _ in loosen_window)
        window = timedelta(days=_LOOSENING_WINDOW_DAYS)   # 정확 경계(Codex LOW): days floor 대신 timedelta
        win_sum = sum(s for ts, s in loosen_window if latest - ts <= window)
        if win_sum > _LOOSENING_FREEZE_THRESHOLD:
            errs.append(
                f"[meta] 30일 loosening 누적 {win_sum} > 임계 {_LOOSENING_FREEZE_THRESHOLD} "
                "— FREEZE: 메타사이클 재비준 전 추가 loosen 금지(누적 침식 차단)"
            )
    return errs


def validate(items: dict) -> list[str]:
    errs: list[str] = []
    lock, live = _lock()
    for name, fm in items.items():
        for req in REQUIRED:
            if req not in fm:
                errs.append(f"[schema] {name}: 필수 '{req}' 없음")
        st = fm.get("status")
        if st not in VALID_STATUS:
            errs.append(f"[schema] {name}: status invalid")
        if fm.get("priority") not in VALID_PRIORITY:
            errs.append(f"[schema] {name}: priority invalid")
        for imp in (fm.get("impact_scope") or []):
            if imp not in VALID_IMPACT:
                errs.append(f"[schema] {name}: impact '{imp}' unknown")
        vchecks = set(fm.get("verification_required") or [])
        for vc in vchecks:
            if vc not in VALID_CHECK:
                errs.append(f"[schema] {name}: check '{vc}' unknown")
        if st == "in-progress":
            if not fm.get("claimed_by") or not fm.get("lease_until"):
                errs.append(f"[lock-claim] {name}: in-progress claim 비어있음")
            elif not live or fm.get("claimed_by") != (lock or {}).get("session_id"):
                errs.append(f"[lock-claim] {name}: claimed_by 가 live lock 과 불일치 → reconcile")
        # verification: declared + derived(touched_paths/tags) 위험 impact 모두 strict 강제.
        eff_impacts = set(fm.get("impact_scope") or []) | _derived_impacts(fm)
        for imp in eff_impacts:
            acc = IMPACT_ACCEPTABLE.get(imp)
            if acc and not (vchecks & acc):
                src = "declared" if imp in (fm.get("impact_scope") or []) else "derived"
                errs.append(f"[verification] {name}: impact '{imp}'({src}) → {sorted(acc)} 중 하나 필요, 현재 {sorted(vchecks)}")
        # APPROVAL 경계 강제: .env/시크릿/cron/deps/engine touch → owner 승인 필수
        appr_req = str(fm.get("approval_required")).lower() == "true"
        tpaths = " ".join(fm.get("touched_paths") or [])
        tagset = set(fm.get("tags") or [])
        on_boundary = bool(APPROVAL_PATH.search(tpaths)) or bool(tagset & APPROVAL_TAGS)
        if on_boundary and not appr_req:
            errs.append(f"[approval] {name}: APPROVAL 경계(.env/시크릿/cron/deps/engine) touch 인데 approval_required=false → 우회")
        if appr_req and st in ("in-progress", "done"):
            iid = fm.get("id", name.replace(".md", ""))
            ok = False
            for p in (fm.get("evidence_links") or []):
                fp = ROOT / p
                if fp.exists():
                    t = fp.read_text(encoding="utf-8", errors="ignore")
                    if iid in t and "approval" in t.lower() and "owner" in t.lower():
                        ok = True
            if not ok:
                errs.append(f"[approval] {name}: approval_required+{st} 인데 evidence 에 'AB-id+approval+owner' 기록 없음")
        # done evidence: 경로 존재 + verified journal (증거 제조 차단)
        if st == "done":
            ev = fm.get("evidence_links") or []
            if not ev:
                errs.append(f"[evidence] {name}: done 인데 evidence_links 없음")
            elif not any((ROOT / p).exists() for p in ev):
                errs.append(f"[evidence] {name}: evidence 경로 실존 0")
            elif vchecks != {"docs-only"}:
                # 코드검증 done(docs-only 외): item_id를 담은 evidence 저널 중 'verified'가 든 것에서
                # **같은 저널에** clean pytest summary(non-zero passed·무 failed/error)까지 요구(AB-0006).
                # (learning-loop도 CHECKS.md상 pytest 요구 → 정합. 측정-only forward-evidence 대안은 §6.3 (b) 잔여.)
                iid = fm.get("id", name.replace(".md", ""))
                verified = [t for t in _evidence_journals(fm, iid) if "verified" in t.lower()]
                if not verified:
                    errs.append(f"[evidence] {name}: non-docs done 인데 'AB-id+verified' 든 journal/results evidence 없음(제조 차단)")
                elif not any(_pytest_summary_ok(t) for t in verified):
                    errs.append(f"[evidence] {name}: 코드검증 done 인데 verified 저널에 clean pytest 결과(non-zero passed·무 failed/error) 없음(실행 attestation 미충족)")
    # STATUS drift: 전체 (id,status,pri) 블록 비교
    if _rows_from_status() != _rows_from_items(items):
        errs.append("[status-drift] STATUS 표(id,status,pri)가 실제와 불일치 → --fix-status")
    errs += _check_status_cursor_cap()
    errs += validate_meta()
    return errs


def _check_status_cursor_cap() -> list[str]:
    """STATUS '현재:' 커서(첫 '## ' 섹션 전까지) 길이 상한 — 완료-history 누적 재발 기계 차단."""
    if not STATUS.exists():
        return []
    lines = STATUS.read_text(encoding="utf-8").splitlines()
    start = next((i for i, ln in enumerate(lines) if ln.startswith("현재:")), None)
    if start is None:
        return []
    body: list[str] = []
    for ln in lines[start:]:
        if ln.startswith("## "):
            break
        body.append(ln)
    n = len("\n".join(body))
    if n > _STATUS_CURSOR_CAP_CHARS:
        return [
            f"[status-cursor-cap] '현재:' 커서 {n:,}자 > 상한 {_STATUS_CURSOR_CAP_CHARS:,}자 "
            "— 완료 블록을 docs/phases_archive.md 로 verbatim 이관(커서는 지금/다음만)"
        ]
    return []


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--fix-status", action="store_true")
    ap.add_argument("--quiet", action="store_true")
    args = ap.parse_args()
    items = _items()
    if args.fix_status:
        _fix_status_file(regenerate_status_table(items))
        print("✅ STATUS.md backlog 표 재생성")
    errs = validate(items)
    if errs:
        print(f"\n❌ aibrain 불변식 위반 {len(errs)}건:")
        for e in errs:
            print(f"  - {e}")
        return 1
    if not args.quiet:
        print(f"✅ aibrain 불변식 OK ({len(items)} items + meta + STATUS + 파생impact/evidence 강제)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
