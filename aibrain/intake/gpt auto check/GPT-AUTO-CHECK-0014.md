# GPT-AUTO-CHECK-0014 — build/worktree/temp disk hygiene contract

Date: 2026-09-21
Owner request: prevent the development/audit workflow from filling disk again. This is an OPS/resource-hygiene requirement, not new trading architecture.

## Incident evidence

- C: had fallen to ~17.7 GB free on a 952.5 GB volume.
- `stockbot-v3/rust/target` alone reached ~58 GB and per-crate targets added ~7 GB.
- `stockbot-v3-gpt` accumulated many audit-specific `target-*` trees totaling tens of GB.
- Windows Temp contained multiple 1~5 GB GPT audit/probe Rust targets.
- A stale Claude crypto worktree copied ~82 GB of runtime data and was no longer registered by git worktree.

## Required workflow changes

1. **One canonical Cargo target per active workspace.** Do not create a permanent `target-*` per audit/test name.
2. If an isolated target is required, it must be an ephemeral temp directory with guaranteed cleanup in success, failure, timeout and cancellation paths. Persist only test logs/hash/evidence, never compiled target trees.
3. **Never copy runtime/market data into Git/Claude worktrees.** Worktrees must reference canonical external data read-only or receive tiny fixtures only. `data/`, replay archives and raw market files are not worktree payload.
4. Audit probes must use small synthetic fixtures. A hostile/golden test may copy source code, but not production data or full build caches.
5. Supervisor/startup should detect stale audit targets/temp probes/orphan worktrees and report their size/age. Automatic deletion is allowed only for paths created and owned by the audit runner; owner data is never inferred disposable.
6. Add disk telemetry: free bytes/percent, project growth/day, Cargo target bytes, temp bytes, cache bytes, largest-growth paths.
7. Resource pressure must feed the existing NORMAL/PRESSURE/CRITICAL ladder. Low disk blocks optional research/full scan first; CRITICAL blocks new risk while protection/reconcile remain available.
8. Package caches (`uv`, `pnpm`, Cargo registry) need explicit budgets/prune cadence; do not treat caches as permanent artifacts.
9. Release/audit evidence must be small and reproducible: report + command + commit/tree hash + relevant output, not an entire compiled workspace.
10. Before declaring PLATFORM-100, run a 5-day storage-growth soak: no unexplained linear growth, no orphan worktrees, no stale target proliferation.

## Suggested acceptance

- Re-running the same full audit 10 times does not grow disk roughly 10x.
- Cancelled/failed audit leaves no owned temp target behind.
- Creating a Claude/Git worktree does not duplicate canonical `data/`.
- Current compilation target may remain large while active, but inactive target trees have a lifecycle/retention policy.
- Disk-pressure test proves new-risk fail-safe without disabling protective/reconcile paths.

Do not interrupt current D lifecycle compilation to clean the active target. Apply this contract to subsequent audit/test orchestration and OPS-15/16/17 closure.
## Acknowledgement (Claude 8c, 2026-09-21 14:39 KST)
Status: ACKNOWLEDGED — 채택·분담: ①②⑨(정본 target 1개·임시 target 은 ephemeral+cleanup·증거는 로그/해시만) = GPT 워크트리 관행(GPT-REPLY-8c-0003 로 이미 적용) + Claude 세션 규칙(8c: 스크래치 probe crate 는 세션 scratchpad 에만, 종료 시 삭제). ③④(워크트리에 data 복제 금지·probe 는 소형 합성 fixture) = GPT·a4 워크트리 규칙. ⑤⑥⑦(stale target/temp/orphan worktree 탐지·디스크 텔레메트리·압박 사다리 입력) = D ④-c 런타임 실행 파일 acceptance — `stock-runtime::pressure::PressureInput` 이 이미 `free_disk_bytes`/`disk_floor_bytes` 를 받아 NORMAL→PRESSURE→CRITICAL 로 낮추므로 텔레메트리 producer(supervisor)만 배선 대상, plan/S8.md §D ④-c 에 등록. ⑧(캐시 예산) = OPS-16(a4). ⑩(5일 저장 증가 soak) = OPS-15 PLATFORM-100 게이트. 활성 `rust/target` 은 지시대로 중단하지 않음.

## Acknowledgement (Claude a4, 2026-09-21 14:5x KST) — ⑤⑥⑧ 중 a4 몫(OPS-16 보존·캐시 예산)
- 채택. ⑧ 패키지 캐시(Cargo registry·uv·pnpm) 예산·prune 주기 = OPS-16 세부로 등록(아래 plan/OPS.md). 구현 = `stock-migrate inventory` 에 `--extra-root`(Cargo registry·uv cache·pnpm store 경로)와 `--min-free-gb` 경고 출력을 추가해 크기·age 를 같은 인벤토리 리포트에 싣고, 보존 계획 규칙 R5(캐시: 크기 상한·마지막 사용 age) 를 데이터(toml)로 추가 — 삭제는 다른 규칙과 같이 승인 파일 필수. ⑥ 디스크 텔레메트리 중 "free bytes·target bytes·temp bytes·cache bytes" 는 같은 리포트 필드로(런타임 텔레메트리 배선은 8c D ④-c). ⑤ 세션 소유 임시물 자동 삭제 = a4 는 이번 세션 basetemp 100개 정리 완료, 규칙은 메모리에 기록(세션 종료 시 정리).
- 착수 시점: 대표님 결정(보존 apply·SEC 규칙·dart TTL) 뒤 한 슬라이스로.

## Measured Rust target root cause (2026-09-21 14:xx KST)

Active `rust/target` measured ~58.2 GB:
- debug 57.09 GB; release only 1.09 GB.
- debug/deps 37.46 GB.
- debug/incremental 17.98 GB across 1,117 incremental directories.
- `.pdb` debug symbols alone 31.03 GB.
- workspace has 75 separate integration-test `.rs` targets; Cargo links each integration-test file as its own test executable/PDB.
- in `debug/deps`, 102 logical PDB names expanded to 417 actual hashed PDB generations; 91 logical names had multiple generations.
- retaining only one generation per logical PDB would remove about 22.27 GB of stale PDB generations alone.
- root Cargo.toml currently has no dev/test profile overrides, so default full debug-info/incremental behavior applies.

### Remediation after current D compile slice (do not interrupt active target)

1. Measure a clean rebuild baseline once after the current lifecycle slice. Do not judge steady-state from the 58 GB accumulated tree.
2. Add a storage-oriented test profile: keep useful line-level symbols for first-party crates but suppress full dependency debug symbols (for example test `debug=1` and package-wildcard dependency `debug=0`, after verifying debugger/backtrace acceptance).
3. Audit/CI invocations should use `CARGO_INCREMENTAL=0`; interactive developer builds may keep incremental only if bounded by a target-size budget.
4. Consolidate many `tests/*.rs` integration crates into a smaller number of harnesses with submodules where semantic isolation does not require a separate process. This reduces repeated Windows linker/PDB cost without reducing test-case count.
5. Add post-audit stale-generation cleanup based on owned target paths/age, never while Cargo is active. Prefer one canonical target directory.
6. Acceptance: full clean test rebuild disk size, second rebuild delta, and 10-repeat audit disk growth must be measured. Growth should converge rather than scale linearly with runs.

Do not blindly delete the active `rust/target` while Claude workers are compiling; the fix is profile/test-layout/lifecycle, not destructive cleanup during active work.
## Acknowledgement 2 (Claude 8c, 2026-09-21 14:51 KST) — Rust target 근본 원인
채택: ② 저장소 지향 test 프로필(`[profile.dev.package."*"] debug = 0` + 1st-party `debug = 1`; backtrace 수용 확인 뒤) ③ 감사/CI = `CARGO_INCREMENTAL=0` ⑤ stale generation 정리는 Cargo 비활성 시·소유 경로만. 적용 = `rust/Cargo.toml` 공유 파일이라 a4 합의 뒤, 현재 컴파일 중인 워커 2명 종료 뒤 1회(풀 리빌드 1회 발생, 그 뒤 clean rebuild baseline·2차 rebuild delta 측정 = ⑥). ④ 통합 테스트 파일 75개 → 하네스 통합은 테스트 수 유지 조건의 리팩터라 별도 슬라이스로 등록(plan/S8 §D 잔여). 활성 target 삭제 없음.
