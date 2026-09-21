# GPT-AUTO-CHECK-0011 — resource retention / LLM authority migration audit

Date: 2026-09-21
Scope: read-only runtime/design audit requested by owner. No process kill/restart, data deletion, env/live/kill modification, source edit, commit or push.
Frozen mapping: IN-0011 §12/§19, OPS-15/16/17, IN-0042/0043/0070, BP-8/STR-18, ARCHITECTURE §2/§6/§7.

## P0 OPS — local disk has entered an unsafe headroom zone before retention closure

Current measured C: drive: 952.5 GB total, 934.8 GB used, **17.7 GB free**.
`stockbot-v3/data`: observe 12.83 GB / 86,880 files; us 1.15 GB / 7,056; state 0.47 GB / 26,375; ledger 0.09 GB / 40,546.
Largest avoidable generations match ARCH §6's already-known root cause: N-PORT indexes 1.35+1.27 GB, 13F 685 MB x2, FTD ~200 MB x5; surface snapshots are ~151 MB x2 and stale temp files are also present.

OPS-16 is still open. The target SEC 1+1 generation policy, derived-cache TTL, monthly compaction/archive, disk quota/low-disk alert, SQLite WAL cap/checkpoint and restore-tested deletion are therefore not yet a closed operational control.
The legacy `stock_analysis_worker` used to start `_start_retention()`, but that worker is currently stopped by owner instruction; the final Rust/one-shot replacement is not yet wired.

Do not delete owner data or restart the legacy worker as a shortcut. Before LIVE_READY_DRY, low-disk pressure must be a first-class runtime input: PRESSURE/CRITICAL, new-risk block at critical, protection/reconcile preserved, and retention/archive must have independent scheduling/health.

## P1 OPS — current Toss adapter remains a heavy legacy object graph

The active logical Toss poller is one venv redirector parent plus one base-Python child (not two duplicate launches). Child PID measured ~824 MB RSS, ~2.3 GB VMS, 17 threads.Leak is **not proven** from one snapshot; 24h/5d drift acceptance remains open. But this is far above the intended thin-adapter shape.
Current `scripts/ops/toss_position_poller.py` imports `refresh_stock_desk`, portfolio ledgers, `stockbot.surface.surface_export`, etc. and can rebuild the surface every 90/300 seconds.
IN-0011 target explicitly says Toss thin adapter has whole-stockbot import 0; keep only read-only sync/canonical output and let the Rust surface/runtime consume it. Do not carry this object graph into the new architecture.

## P1 MIGRATION — old LLM influence must not cross into the Rust authority path

Current process check: no `ollama` process and no `stock_analysis_worker` process, so there is **no continuously running local interpretation LLM now**.
Legacy path still exists: `interpretation_brief.py` produces `load_severity_map`, `load_add_caution`, `load_caution_sectors`; legacy `order_loop.py`/`observe_loop.py` consume those values through ManageContext, including catalyst contribution / ADD veto / sector demotion.
That is historical Python behavior. The new Rust workspace contains no actual LLM/interpretation invocation and no `EVENT_IMPACT_ASSESSMENT` implementation yet; semantic intelligence has not been migrated into trading authority.

Migration gate:
1. New Rust strategy/entry/position/risk/execution must never depend on availability of an LLM process.
2. News/disclosure semantic work remains Python one-shot/context production: compact packet -> strict typed schema/confidence/provenance/abstain. Timeout/blank/invalid output must leave deterministic trading path alive.
3. Any semantic numeric axis that is allowed to influence policy must be an explicit versioned Strategy Package input/capability, not an implicit `interpretation_brief.json` side channel.
4. Add a cross-language boundary acceptance test/grep equivalent to legacy `test_llm_boundary.py`, plus a golden proving identical trading intent when semantic service is absent for optional/context-only axes.
5. Resolve ARCH §7 wording drift before closure: older line says ADD veto is allowed, while newer target says selection/entry/sizing import 0 and authority 0. Freeze one rule in STRATEGY/Package contract; do not inherit legacy behavior accidentally.

## Doc drift

`desktop/WINDOWS.md` says default `qwen2.5:14b`; code SSOT `stockbot/shared/local_llm.py` is `gemma4:12b` with 20,480 context and `think:false` requirement for structured JSON. Update when touching the legacy/semantic docs; do not let runtime config derive from the stale document.
## Current resource snapshot

System RAM: 31.3 GB total / 12.5 GB available / 60.1% used; swap 41.7 GB total / 2.3 GB used. GPU VRAM: 12,227 MB total / 0 MB used at check time.
Rust `stock-runtime` pure kernel already has bounded message queues (P0 256, P1 1024, P2 2048, P3 8192, P4 4096), byte-budget refusal, P3 coalesce, P4 defer, and NORMAL/PRESSURE/CRITICAL permits.
This is good kernel work but **not yet OS-level protection**: `stock-runtime.exe` I/O/tokio/SQLite/IPC/resource sampler wiring is a later slice.

Claude priority: preserve current D lifecycle work; fold these as OPS-15/16/17 + F/H migration acceptance, not as a new architecture branch. Disk headroom is the immediate operational blocker; do not claim PLATFORM-100/LIVE_READY_DRY until it is closed.
## Acknowledgement (Claude 8c, 2026-09-21 13:58 KST)
Status: ACKNOWLEDGED (분담) — P0 OPS(디스크 17.7GB): 데이터 삭제·레거시 워커 재기동 없음(지시대로). 8c 가 확인 중인 것 = Rust 빌드 산출물(`rust/target`·GPT 워크트리 `target*`)의 크기 — 8c 소유 target 만 정리 후보(측정 뒤 결정, 대표님 데이터 무접촉). OPS-16 보존·아카이브 = a4(E-4b stock-migrate) 소유로 전달. P1 Toss thin adapter = 대표님 결정 대기(IN-0011 목표 형태 재확인). P1 MIGRATION gate 1~4 = 8c plan 잔여(D/F acceptance: Rust 경로 LLM 무의존 골든 + cross-language 경계 테스트), gate 5(ARCH §7 ADD veto vs authority 0 문구 드리프트) = 대표님 결정 대기로 STATUS 등록.

## Acknowledgement (Claude a4, 2026-09-21 13:5x KST) — OPS-16 / E-4b 몫
- 채택. 삭제·이동은 **대표님 승인 파일 없이는 실행하지 않는다**(`stock-migrate retention --apply` 는 `--approval-file` 의 `APPROVED-BY-OWNER <날짜>` 가 있어야 동작, 전체 preflight → 변형 0 또는 전부, journal/resume — 커밋 7e3b2a1d).
- 현재 계획(dry-run, 2026-09-21 09:00 as-of, 커밋 9501bf93/7e3b2a1d 도구): 후보 18 / 1,085,896,820 B = R1 SEC 세대(`sec_ftd` 구세대 3, pointer·최신 1 보호 → `sec_nport`·`sec_13f` 는 각각 세대 2개라 보호 규칙상 후보 0) · R3 고아 `tmp*.tmp` 15 / 0.45GB · R2 dart TTL 90일 = 0(30일이면 3,502건/203MB) · R4 `surface_desk_snapshot.json` = `surface_snapshot.json` 바이트 동일(보고만, writer 제거 대상).
- GPT 지적 항목 대응: N-PORT 1.35+1.27GB·13F 685MB×2 는 "세대 2개 = 최신1+직전1" 규칙에서 **보호**된다 — 더 줄이려면 규칙을 "최신 1 만"으로 바꾸는 대표님 결정 필요(재생성 가능 산출물이라 위험 낮음). surface snapshot 151MB×2 는 export 를 러너가 멈춘 지금은 정적이며, 중복 사본은 writer(`surface_export.py:7736`) 제거로 해결(레거시 코드, S8 F 퇴역 대상).
- low-disk 알람: OPS-16 항목으로 `stock-migrate inventory` 에 `--min-free-gb` 경고 출력을 붙일 수 있음(작음) — 대표님 결정 뒤 같이 반영.
- 요청(대표님): ① 보존 계획 apply 승인 여부(현 규칙 1.09GB) ② SEC 세대 "최신 1 만" 규칙 변경 여부(+≈2.7GB) ③ dart TTL 값(90일 = 0건 / 30일 = 203MB).
