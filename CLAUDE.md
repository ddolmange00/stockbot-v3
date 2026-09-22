# STOCKBOT V3 — Claude 프로젝트 지침

> 마지막 재기준: 2026-07-19. 코드·문서의 현재 경로를 직접 확인한 뒤 작업한다.

## 0. 기본 규율

공통 에이전트 계약은 `AGENTS.md`가 우선하며, 이 파일은 Claude 전용 세부 규칙을 추가한다.

- 호칭은 **대표님**으로 통일한다.
- 대표님 의견도 자동 동의하지 않고 코드·런타임·테스트 근거로 판단한다.
- 경로·식별자·구현 여부를 추정하지 않는다. `rg`와 실제 파일을 확인한다.
- 오류는 발생 환경과 호출 흐름을 추적해 근본 원인을 해결한다.
- 기존 dirty worktree와 다른 작업자의 변경을 보존한다.
- 실주문, prod 점화, env/비밀 수정, kill 해제, launchd 활성화는 대표님 명시 승인 없이는 수행하지 않는다.

상세 규칙:

- 원칙: `.claude/rules/principles.md`
- 아키텍처: `.claude/rules/architecture.md`
- 작업 흐름: `.claude/rules/workflow.md`
- 보안·실거래: `.claude/rules/security.md`
- 검수: `.claude/rules/internal_review.md`
- 서브에이전트: `.claude/agents/README.md`

## 1. 현행 문서 권위

```text
README.md          무엇인가 · 실행 · 상태 · 명령어
ARCHITECTURE.md    파이프라인 · 프로세스 · 경계 · 데이터 계층 (코드 미러)
STRATEGY.md        매매 전략 정본 — 전략 연구 5단 절차로만 개정
DEVELOPMENT.md     작업 규칙 · 검증 명령 · 문서 규칙
PLAN.md + plan/*.md  열린 작업만 (루트 = 큰 그림·종결 게이트·슬라이스·색인 / plan/<주제>.md = STR/DAT/MEA/OPS/LIVE 세부·S8 단계 설계)
CHANGELOG.md       완료·폐기 한 줄 기록
<package>/README.md  현재 구현 사실만
```

- 현재 실행 커서: `aibrain/state/STATUS.md`(지금·다음만) → 이 파일 §2 에 자동 미러.
- 역사는 git 이력이 담당한다. 문서에 "구 경로"·"예전에는" 서술을 남기지 않는다.
- 위 7종 밖에 계획·설계·체크리스트 파일을 만들지 않는다(`.claude/rules/workflow.md` §2).

## 2. 현재 단계

> 아래 블록은 `aibrain/state/STATUS.md`에서 자동 생성된다. 직접 편집하지 않는다.

<!-- AIBRAIN-CURSOR:BEGIN -->
<!-- 자동 생성: scripts/aibrain/sync_claude_cursor.py (STATUS.md 미러). 손으로 수정 금지. -->

현재: **[2026-09-23 KST — S6 ① 데스크 v2 정적 시장 맵(913c166d) 이후 S8 코드 보완 2차 배치 완료(대표님 '나머지 전부 승인', 목표 = 흠없는 고수익 시스템·실시간 정확 데이터·매매 판단 자료) HEAD = b544b469. GPT 재감사 종결: 0057·0061(이전) · 0058/0059 P0-1 외부 SNTP 시계 건강(41af5f25) · 0059 P0-2 우회(762522b1) · 0059 P1 롤백 7단 증거 결속(b544b469) · 0062 lake-pin 3건(633e949e) · 0063 P0-1 verify_report 타입(b544b469)·P0-2 6→7 복원 원자성(4d72a7f5) · 0064 PASS. Shadow 러너 슬라이스 착수: S-5 `ShadowExecutionAdapter` 3 arm(e1e605a2) · S-1 `BarStore`·S-2 `LakeReplaySource`(edfafd64). 승인 결정 집행: pyo3 0.29.2(b9788069, cargo audit 취약점 0) · uv.lock(8c0f8354) · scan_gate 권고=FAIL · `stock-surface 바이너리` + proto/package_set 트리 유도 축(39111507) · mypy 1,625→1,251(2c8e4c07) · Toss 폴러 thin 분리 + **실프로세스 교체 완료 06:54**(03af4000) · 프로세스 골든 머신 전역 mutex(c90681f4). 스키마 세대 = runtime 8·execution 4·human 3. 워크스페이스 회귀: cargo test 실패 0 · clippy -D warnings 0 · fmt clean · verify_repo 4·6·8 PASS, 7 = 스캐너 3종 clean(supply-chain 요약 NOT_VERIFIED). 전체 pytest = 100% 도달·실패 마크 0, 요약 줄 대기(프로세스 종료 지연)]**
가동: 2026-09-23 06:55 실측 — legacy `stockbot.app.runner`·`stock_analysis_worker` **정지 유지** · dashboard(9101) 가동 · **Toss thin 폴러(54MB)+무키 소비자(52MB) 가동**(구 폴러 정지, GET 200, 스냅샷 06:55:53, 소비자 마커 APPLIED) · Rust `stock-runtime.exe`/`stock-execd.exe`/`stockctl`(+ 신설 stock-surface 바이너리) **미기동(컷오버 미집행; 배포 매니페스트 + 관리자 1회 `stockctl legacy-attest` 필요)** · live 주문·Toss 주문 API·env·kill 변경 없음. 워크트리 잔존 = `wt_fault_soak`·`wt_ui_original_migrate`·`.claude/worktrees` 2·`stockbot-v3-gpt`. 임시물 `C:\pt\_pt_*`·스크래치 `clean1`(재귀 삭제 금지 규칙으로 잔존).
다음: **Shadow 러너 3차 배치**(설계 확정, 권장 순서) ① S-3 표현식 VM(`stock-strategy/src/eval/`, 최소 연산자 집합, L) ② S-4 Candidate/Scenario/Entry + why_not 8종 생산자(`stock-position/src/entry.rs`·`composition/scan.rs`, L; STRATEGY §11 어휘를 IMP-70 §15 로 5단 개정 동반) ③ S-6 계획 생산자+자본 중재 → `submit_execution_plan` ④ S-7 관리 tick + Protect→ExitOrder ⑤ S-8 DecisionTape 생산자 ⑥ S-9 SLA POSITION/REACTION + trial 등록 ⑦ S-10 fault 프로세스 주입 ⑧ `local.rs` 배선(BarStore·LakeReplaySource 주입점 = `local.rs:390/514`) ⑨ 3 arm `ShadowTradeResult` durable 표현 ⑩ `bars.v2` ingest 열(DELIVERY_REPLAY 정본) · 잔여 결정 대기 ⓐ~ⓔ 반영 · UI 는 보류.
결정 대기: **2차 배치가 남긴 결정 5건** ⓐ `bars.v1` 에 행 단위 `ingested_at_ns` 없음 → replay 엔진 시계 = 세대 커밋 시각(coarse, `IngestClock::GenerationCommit` 로 명시) — `bars.v2` 열 추가 vs 배달 저널 vs 현행 고정(권장 = `bars.v2`) ⓑ 3 arm `ShadowTradeResult` 영속 표현(현재 REALISTIC 헤드라인만 `OrderEvent` 로 영속, IDEAL/STRESSED 는 재시작 소실) — execd DDL 신설 = execution 세대 5(권장 = 승인) ⓒ `config_schema_hash` 정본 부재(IN-0044 스키마가 코드 상수 `runtime-config.v2` 뿐) — `CONFIG_SCHEMA` 코드 유래 축 승격(권장) vs 운영자 입력 유지 ⓓ `stockctl` 이 `stock-surface 바이너리` 를 감독하지 않음(services = runtime·execd) — 감독 편입 시점 ⓔ Toss 원장 `actor="toss-poller"` 문자열(실주체 = 소비자) 정정 = 원장 스키마 변경 승인. **해소(2026-09-23 2차)**: pyo3 승격·uv.lock·scan_gate·stock-surface bin·proto/package_set 정본·mypy 상위 5·Toss thin+교체·프로세스 골든 레이스(머신 mutex)·IN-0038 상수 실측은 provider outage 재현(IMP-90 §13) 전까지 `[U]` 유지. (이월 결정 그대로) (2026-09-22 대표님 결정 7건 반영) ① 레거시 import 가드 범위 = **승인**(RETIRED/FENCED 분할 유지) ② 컷오버 = 강제 없이 순서대로 검증·절차로 고정 → `rust/stock-host/README.md` Cutover runbook(0~7단계, 각 단계 게이트/증명 명령) ③ SLA 예산 = 벤치마크 실측 후 고정(`C:\pt\bench_sla` 격리 플랫폼 10분 idle 실측 → `SlaBudget::v1` 수치, 라이브 부하 벤치는 시장 시간 별도) ④ 브로커 관측 계약 = `ObservationScope{ALL_ORDERS,OPEN_ORDERS,PARTIAL}` 로 상황별 정확 판정(e531f36f) ⑤ Task Scheduler = **저장소 직접 열거로 자동 관측 구현(1f47ebd5)**, 수동 `schtasks /query` 는 개발 증거일 뿐 — 단 ⓐ 결정 필요 ⑥ `CLAUDE_CODE_DISABLE_BG_SHELL_PRESSURE_REAP=1` = 세션 한정(전역 settings 금지). 필요한 이유: reaper 는 idle 백그라운드 셸을 메모리 압박 시 죽이는데 이 머신은 auto_trade(1.7GB)·dashboard(1GB)·poller(0.7GB)·crypto desk(1.1GB) 상주로 여유 5~6GB 라 전체 pytest(40분)·cargo workspace 회귀가 반복 반납됨(이번 세션 2회). 셸에서 설정 불가 → 대표님이 세션 기동 시 `set CLAUDE_CODE_DISABLE_BG_SHELL_PRESSURE_REAP=1 && claude` ⑦ UI 워크트리 `wt_ui_original_migrate` = 차이 분석 완료(루트와 파일 충돌 0 · 데스크 정본 후보 3벌 공존: desk_next Svelte 이식/V108 생성 HTML/프로토타입 · 루트에 없는 API 2개) → 권장 = 3덩이(desk.html CSS 26줄·읽기모델 2 라우트·v2 캔버스 개선)만 채택, 정본 결정 전 나머지 보존 — **최종 병합 결정 대기**, 결정·완성 뒤 정리. 남은 결정: ⓐ 데스크 정본(desk.html 개선 / desk_next / V108) ⓑ `IMP-50` 파티션 예시(`period=` vs `date=`) 정본. **이월 결정(2026-09-21 커서에서 승계, 미결)**: (① pytest 재실행 = 2026-09-22 완료) ② S8 D 계약(8c) — ⓐ `STRATEGY.md` §14 `PENDING_CANCEL`·§1 `EXPIRED` 1줄 정본 개정 ⓑ `execution_semantics` 1.0.0 유지(가정) ⓒ `PENDING_CANCEL → REJECTED` 간선 ⓓ §14 `VIRTUAL_FILL_ALLOCATION[]` 표기를 `pin`(PositionPin) 으로 갱신 ⓔ `HUMAN_SCHEMA_VERSION` 1→2 승격(lease 개명 교정, 외부 핀 0 — 사후 확인) ③ `stock-ipc` crate 신설(IN-0052) ⓕ `human.sql` `human_commands` 에 §3 축 3개(`target`·`expected_revision`·`expires_at_ns`) + stale waiver 기록(`stale_observed`, GPT-0018 P0-1) 추가 = human `user_version` 3 vs `payload_json` 봉투(W29 SPEC_CONFLICT 1, 영속 배선 전 결정 필요). (`OrderRecord.unattributed_filled` 등식 복원은 crate 내부 영속 표현이라 lead 판단으로 집행 — GPT-8c-0005 P0-3.) ⑤ **why_not 어휘 정본**: STRATEGY §11 377행 7종(`WAIT_TRIGGER·WAIT_ACCEPT·DATA_STALE·CAPITAL_DENIED·DEADLINE_MISS·EXECUTION_PENDING·UNRESOLVED_STRUCTURE`) vs IMP-70 §15 8종(`DATA_NOT_READY·FAMILY_MISMATCH·ENTRY_NOT_TRIGGERED·SAFETY_DENY·CAPITAL_DENY·LIQUIDITY_DENY·EXPIRED·COMPETING_OPPORTUNITY`) 충돌 — ⓐ §11 을 §15 로 개정(5단) ⓑ §15 를 §11 로 ⓒ 2축 분리; 결정 전 `no_trade` 는 §15 8종만 수용 ⑥ **`PositionPin.strategy_package_id` 철자 정본**(W39/GPT-0026 P1): 후보 `strategy_id`(현 no_trade 결속 기준) vs 컴파일러 `package_id = package_hash` vs `S04_…@1.0.0` 합성 — 배선 전 결정 필요 ⑦ **IN-0083 실제 RNG 배정**(named portable generator = `rand_chacha` 류 의존 추가 필요 = 의존성 설치 승인 대상; 승인 전 선언 축만 고정) ④ GPT-0011: ⓐ `ARCHITECTURE.md` §7 LLM 문구 드리프트(ADD veto 허용 vs 선정/진입/사이징 authority 0) 한 규칙으로 고정 ⓑ Toss 폴러 thin adapter 재구성(현 824MB RSS·stockbot 전체 import) 착수 승인 ⓒ low-disk(17.7GB) 대응 — 삭제 대상 승인. 그 외 없음 — dashboard+Toss read-only poller 유지 / legacy runner+analysis worker 종료 · lease 30s/5s 반영 완료. 같은 트리에 Claude 세션 2개(8c = B·C·D 경로, a4 = A·E·schema·IN-*). **GPT-0056 UI 배선 GO 조건**: P0-1~7 Resolution + P1 종결/NOT_MEASURED 명시 + workspace test/clippy/fmt/Python 게이트 + clean verify_repo; 그 전에는 정적 UI(고정 픽스처)만.

## backlog 요약
> generated by `scripts/aibrain/validate_state.py --fix-status`
| id | title | status | pri |
|---|---|---|---|
| AB-0002 | KR 미시구조·수급 신호 후보 | backlog | P2 |
| AB-0003 | 청산·리스크 거버너 완성 | backlog | P1 |
| AB-0004 | DART·ECOS 외부 데이터 후보 | rejected | P2 |
| AB-0005 | Discord 운영·분석 표면 | rejected | P3 |
| AB-0006 | aibrain forward-evidence 강제 고도화 | rejected | P2 |
| AB-0007 | Discord 채널 환경 구성 | rejected | P3 |

> done: AB-0001, AB-0008, AB-0009

## 승인 대기

- 실주문·live 점화·토스 주문 API 구현(S5)·runner 재기동·env·kill 해제는 각각 대표님 별도 승인 대상(`PLAN.md` §6·§7).
<!-- AIBRAIN-CURSOR:END -->

## 3. 현행 코드 경계

- 현행 코드: `stockbot/` 단일 패키지(폴더 순서 = 매매 흐름 순서). 목표 형태(대표님 2026-09-20, IN-0011): `rust/`·`python/`·`ui/desk/`·`strategies/` 언어별 패키지 — `ARCHITECTURE.md` §3 이관표 기준, 구 경로는 S8 acceptance 통과 후 retire
- 시장별 세부: `stockbot/markets/kr`, `stockbot/markets/us`(+ `us_*` 모듈)
- 운영 표면: `stockbot/surface/{dashboard,discord,telegram}`(무키)
- 영속 데이터: `data/{state,ledger,learning,observe}`
- 테스트: `tests/`
- 운영/검증 스크립트: `scripts/`

삭제된 `trade/`, `us_trade/`, `dashboard/`, `surface/`(→ `stockbot/`), `engine/`, `v3_trader/`, `v3_discord/`, `out_discord/`,
`out_telegram/`, 구 `shared/`, 구 `flow/` 경로를 현재 구현 대상으로 사용하지 않는다. 코드 주석이나 역사 문서에서 발견하면 현재 경로를 직접 추적한다.

`.claude/worktrees/`는 별도 Git 작업트리다. 현재 루트 작업의 권위·검색·참조 대상에서 제외한다.
그 안의 파일은 해당 작업트리 담당 작업에서만 읽거나 수정하며 루트의 최신 지침으로 사용하지 않는다.

## 4. 현재 제품 순서

1. Shadow 자동매매 완성
2. 증권사급 Dashboard
3. Telegram 모바일 관제
4. Live 환경 무발주 검증
5. Discord 외부 사용자 표면
6. Micro-live
7. 검증 기반 증액

일부 코드가 있다는 이유로 뒤 Phase를 앞당기지 않는다. 실거래 승격은 `PLAN.md` §6 LIVE 게이트 전부 통과와
대표님 승인으로만 한다. 슬라이스 순서는 `PLAN.md` §1.

## 5. 검증과 완료 선언

- 저장소 Python: `.venv/bin/python` 3.11 이상. 시스템 `/usr/bin/python3`를 테스트 기준으로 쓰지 않는다.
- 코드 변경: 영향 테스트 + ruff + import/경계 검사. 고위험이면 해당 감사 에이전트를 추가한다.
- 문서 변경: 링크, 삭제 문서 참조, 권위 드리프트, `git diff --check`를 확인한다.
- 실행하지 않은 검증은 통과했다고 말하지 않는다.
- 실제 runtime composition, 테스트 wiring, 정적 registry, 문서 의도를 구분해 보고한다.

기본 명령:

```bash
.venv/bin/python -m pytest tests/ -q
.venv/bin/ruff check stockbot/ tests/ scripts/
python3 scripts/aibrain/validate_state.py
python3 scripts/aibrain/sync_claude_cursor.py --check
```

## 6. 세션 종료

- 현재 커서가 바뀐 경우 `aibrain/state/STATUS.md` 한 곳만 갱신하고 cursor sync를 실행한다.
- 열린 작업은 `PLAN.md`, 전략은 `STRATEGY.md`, 구조는 `ARCHITECTURE.md`, 구현 사실은 패키지 README에 반영한다.
- 닫힌 항목은 `PLAN.md` 에서 지우고 `CHANGELOG.md` 에 한 줄 적는다.
- 대표님 요청 없이 커밋·push·PR·실행환경 활성화를 하지 않는다.
