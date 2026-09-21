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

현재: **[2026-09-20 KST — 설계 종결(S3-c 완료 · 언어·도구·저장·프로세스·이관 확정 = IN-0011 대표님 승인 → 정본 반영·applied). S6 ① 데스크 v2 정적 시장 맵 커밋(`913c166d`) 뒤 설계 마지막 결정 완료. IN-0013 반영으로 PLAN = PLATFORM-100 사다리(10~100)·레인 태그 체계로 재구성. S8 A 도메인·계약 완료(stock-domain 40 계약·141 golden·stockcore 17). **S8 B 순수 커널 구현 완료**(`rust/stock-data` 21 모듈·golden 495(증분 ATR 46×·session_policy 반영)·stockcore 커널 38·Python parity 40·벤치; GPT 0002·0003 반영) + **S8 C 1차 슬라이스 완료 2026-09-21**(`rust/stock-strategy` 컴파일러 10단 + lowering(spkg.pb·manifest·source-bound load_spkg)·golden 131·fixture S04/ACC(생산자 전 결정론 거부)·reject 42·schema 동치; GPT 0004·0005·0007·0008·0009 반영, 0006 PASS). **체크포인트 커밋 `54812cd8`(2026-09-21 07:35, 8c; 대표님 원문 "커밋 필요하면 자유롭게 해" = a4 세션 확인, a4 전체 pytest 실패 0 뒤 집행)**. GPT 감사 IN-0014~0100 = 판정·병합 완료. 매매 코드 무변경, 러너는 구 규칙(합산 NAV·일손실 정지) 그대로]**
가동: 2026-09-21 06:53 실측 — legacy `stockbot.app.runner`·`stock_analysis_worker` **정지**(대표님 직접 지시 06:49 집행) · dashboard(9101)·Toss read-only poller **가동**(GPT-AUTO-CHECK-0010 결정 1: KEEP). live 주문·Toss 주문 API·env·kill 변경 없음. 로그온 자동 기동 `STOCKBOT Desk Boot.lnk`(`stock_desk.py --boot`)는 그대로. DDOL-X M(GPT 세션)은 환경 연구 진행. **디스크(GPT-0011, 13:5x 실측 인용): C: 여유 17.7GB / `data/observe` 12.83GB — 삭제·레거시 워커 재기동 없음, OPS-16 = a4, Rust target 실측 14:07 = 공용 `rust/target` 55G(8c·a4 합의 뒤 `cargo clean`)·GPT 워크트리 target* 12개 삭제 완료(GPT-REPLY-8c-0003, ≈24GB+), a4 pytest basetemp 100개 삭제 → C: 여유 ≈118GiB(GPT 14:3x 실측); 공용 `rust/target` cargo clean 은 보류(여유 30GB 미만 시).**
다음: ① 8c = S8 D ④-a 런타임 커널(커밋 c6225bbb) → GPT 8c-0004(provenance 바인딩)·0017(OrderingKey 단독)·0006(P3 최신값)·0005(체결 신원) 전부 반영 + ④-b `user_version` 마이그레이션 러너(runtime 1→3·execution 1→2·human 1→2) **완료(11:0x, 워크스페이스 회귀 뒤 커밋)** → GPT 8c-0005 HOLD 3건(netting 봉인·lot replay 멱등·`unattributed_filled` 등식) + preflight `PositionTruth` 게이트 **반영·커밋** → GPT-0007(late fill 이중정산) 반영 + IMP-40 §19 E2E lifecycle 골든 14 **완료·커밋** → GPT 8c-0006 HOLD(같은 lot 분할·truth 부재 보호 permit·delta==held 수량 추론·CancelAck 의미) 반영 + 포지션 wire 왕복 **완료·커밋** → 재감사 요청 `CLAUDE-REVIEW-REQUEST-8c-0006` → P1-3 `PositionPin` 정본화 **완료·커밋 7c05d745** → GPT-0008·0009·0010(main)·8c-0007 반영 **완료·커밋**(fill 신원 정본 = `stock_position::fill` 6축·네 원장 공유, allocator order 바인딩, reduce_lot 소유자 게이트, delta==0 identity 반증 거부·named 수렴 정확 notional, SELL fill 은 등록 ExitOrder 에만) → D ④-c 순수 어휘(브로커 부분취소 `observed_cancelled`·`ExitOrderCancelled`, E2E ⑬) **완료·커밋** → GPT-0012·0013·8c-0008 반영(복구 귀속 두 장부·unnamed SELL 증인·restore 상한·FillAllocator wire) **완료·커밋** → 재감사 요청 `CLAUDE-REVIEW-REQUEST-8c-0008` → D 순수 범위 소진(④-c 배선은 실행 파일 = 대표님 결정 ③ `stock-ipc` 뒤) → G/80·70 순수 **완료·커밋**(`FillModel` 3 arm 골든 37 · `DecisionTape`/`ReplayHash`/`ReproCapsule` 골든 47) + GPT-8c-0009(identity 단일 규칙·BUY 대칭·order id 유일·lot order_id)·0019 반영 → Astra(codex) 적대 검수 실행(f82168f4: 11축 무반례 + P1 4건) → P1 4건 + GPT-0016(tape seal 보존식·미봉인 NotComparable) **반영·커밋** → GPT 최종 감사 요청 `CLAUDE-REVIEW-REQUEST-8c-0010`(GPT-0015 규율: Astra+Fable 구현·GPT 최종 감사) → G 순수 2차 **완료·커밋 40d0d17b(16:20)**(`stock-execution::shadow` divergence 4축·사유 원장·ShadowTradeResult 골든 33 · `stock-runtime::trial` TrialSpec 18축·purge/embargo·label 골든 47) → Cargo 프로필(dev/test debug=1·의존성 0) 적용(미커밋, a4 통보 16:3x) → **F/60 순수 완료·커밋 19c177ef+6bfb891a(17:1x)**(`rust/stock-surface` 골든 76 · `stock-runtime::{lifecycle,reaper,alert}` 골든 77; GPT-0020 P0 TrialRegistry 실행 identity 동승) → Astra(40d0d17b) 5건 반영 커밋 b87ca44b → **GPT-8c-0012 반영(17:5x, 커밋)**: P0-1 label 축·P1-2 RNG 축(TrialSpec hash v2, `LabelSpec` 각인, ReplayHash/ReproCapsule `replay_hash.v2`)·P1-3 부분체결 excursion(주문 수명, 시점별 보유 수량) → GPT-0021(stock-surface dispatch TOCTOU·confirm actor 결합·미래 증거) **반영·커밋 afae837e(85)** → 재감사 요청 `CLAUDE-REVIEW-REQUEST-8c-0012` → a4 요청 `arrow.symbol_master` contract_items 등록·IMPLEMENTED **커밋 cb38895f**(maturin 재설치, conformance 81) → G/70 §2 holdout 원장·§3 row availability **완료·커밋 7e1dec20(stock-runtime 269)** → GPT-0018 P0-1 stale 클래스별 fail-safe **커밋 8256a215(stock-surface 98)** → §14·§16·§17 uncertainty/promotion/champion **완료·커밋(stock-runtime 339)** + GPT-0022 P0(row cutoff 권위) 동승 → GPT-8c-0013 = 8c-0012 재감사 **PASS**(조건 등재) → a4 요청 E-5c 계약 3종 등록 **커밋 153ad6a9** → §15 No-Trade memory **완료·커밋(stock-runtime 367, W37)** → §8 capital arbitration **완료·커밋 34671db2(stock-position 202)** → **대표님 지시 GPT-0023(Astra = 실제 구현자)·0024(프론트 = read-only 투영) 적용** → GPT-0019 P0-1 = **Astra 구현**(gpt-6-astra workspace-write, promotion.rs 계보 결속) + Fable 통합 / P1-2 = W38(IN-0088 축) **완료·커밋 1c963fb4(stock-runtime 395)** → GPT-0026 P1 No-Trade candidate↔package 결속 **완료·커밋(W39, stock-runtime 397)** → GPT-0026 P0 `Allocation` 복원 위조 **완료·커밋 d833b2c2(Astra 구현, stock-position 220)** → IN-0052 IPC transport 순수 상태기계 **완료·커밋(Astra 구현, `stock-runtime/src/ipc/`, 골든 37, stock-runtime 434; 코덱스 세션은 최종 보고 전 저메모리 reaper 종료 → lead 트리 검증)** → GPT 재감사 요청 `CLAUDE-REVIEW-REQUEST-8c-0013`(IPC + F/G 최근 반영) → W40 `DivergenceLedger` 영속 표현·`shadow_acceptance` **완료·커밋(stock-execution 421)** → W41 No-Trade 반사실 3종 **완료·커밋(stock-runtime 450)** → W43 `scripts/verify_repo.py` **완료·커밋 c192c180(pytest 28, --only 6,8 PASS)** → GPT-0027 P1-2 ReproCapsule 복원 참조 **커밋 4d7e6769** → GPT-8c-0014(8c-0013 회신: IPC 순수 PASS·Allocation PASS·No-Trade PASS, P0 untouched tuple 결속) **반영·커밋 1fec8396(golden_promotion 62)** → **진행 중(opus): W42 `stock-runtime::release`(IMP-95-100 §1·§3·§6~§9·§10·§11·§14)** → 그 뒤 lib.rs 재노출(DatasetRestore·InputSnapshot)·crate 전체 clippy 재실행 → **순수 사다리 소진**: 남은 것 = `lake_pins.v1` 생산자(TrialRegistry/ReproCapsule → dataset+partition+generation, a4 GC 결합)· 실행 파일(stock-runtime.exe/execd.exe/surface.exe·tokio·SQLite writer·Named Pipe 어댑터)·`stock-ipc` crate 이동·FillAllocator 영속·KIS identity adapter·fault harness·H 레거시 OFF = 대표님 결정 ③(stock-ipc)·①(reaper/전체 pytest) 뒤 Astra+Fable → 잔여 = 실행 파일·IPC(대표님 결정 ③)·Cargo 프로필(a4 합의, 빌드 idle 시 적용) = `stock-runtime.exe`/`stock-execd.exe`(tokio 브리지·IN-0044 설정 배선·러너 lease health 집행·PID 재사용·`Durability::Full`)·IPC 프레임(IN-0052, `stock-ipc` crate 승인 필요)·`FillAllocator` 영속·`unattributed_filled` 등식 복원 결정 ② a4 = S8 E 후속 ③ 이후 기존 데스크/테마 작업. **전체 unit pytest 회귀 미완(reaper 2회, 대표님 지시 없이 재시작 금지)**: targeted pytest 는 전부 통과.
결정 대기: **① 전체 unit pytest 재실행 승인 + `CLAUDE_CODE_DISABLE_BG_SHELL_PRESSURE_REAP=1` 세션 기동 여부**(reaper 2회, 실제 메모리 부족 아님) ② S8 D 계약(8c) — ⓐ `STRATEGY.md` §14 `PENDING_CANCEL`·§1 `EXPIRED` 1줄 정본 개정 ⓑ `execution_semantics` 1.0.0 유지(가정) ⓒ `PENDING_CANCEL → REJECTED` 간선 ⓓ §14 `VIRTUAL_FILL_ALLOCATION[]` 표기를 `pin`(PositionPin) 으로 갱신 ⓔ `HUMAN_SCHEMA_VERSION` 1→2 승격(lease 개명 교정, 외부 핀 0 — 사후 확인) ③ `stock-ipc` crate 신설(IN-0052) ⓕ `human.sql` `human_commands` 에 §3 축 3개(`target`·`expected_revision`·`expires_at_ns`) + stale waiver 기록(`stale_observed`, GPT-0018 P0-1) 추가 = human `user_version` 3 vs `payload_json` 봉투(W29 SPEC_CONFLICT 1, 영속 배선 전 결정 필요). (`OrderRecord.unattributed_filled` 등식 복원은 crate 내부 영속 표현이라 lead 판단으로 집행 — GPT-8c-0005 P0-3.) ⑤ **why_not 어휘 정본**: STRATEGY §11 377행 7종(`WAIT_TRIGGER·WAIT_ACCEPT·DATA_STALE·CAPITAL_DENIED·DEADLINE_MISS·EXECUTION_PENDING·UNRESOLVED_STRUCTURE`) vs IMP-70 §15 8종(`DATA_NOT_READY·FAMILY_MISMATCH·ENTRY_NOT_TRIGGERED·SAFETY_DENY·CAPITAL_DENY·LIQUIDITY_DENY·EXPIRED·COMPETING_OPPORTUNITY`) 충돌 — ⓐ §11 을 §15 로 개정(5단) ⓑ §15 를 §11 로 ⓒ 2축 분리; 결정 전 `no_trade` 는 §15 8종만 수용 ⑥ **`PositionPin.strategy_package_id` 철자 정본**(W39/GPT-0026 P1): 후보 `strategy_id`(현 no_trade 결속 기준) vs 컴파일러 `package_id = package_hash` vs `S04_…@1.0.0` 합성 — 배선 전 결정 필요 ⑦ **IN-0083 실제 RNG 배정**(named portable generator = `rand_chacha` 류 의존 추가 필요 = 의존성 설치 승인 대상; 승인 전 선언 축만 고정) ④ GPT-0011: ⓐ `ARCHITECTURE.md` §7 LLM 문구 드리프트(ADD veto 허용 vs 선정/진입/사이징 authority 0) 한 규칙으로 고정 ⓑ Toss 폴러 thin adapter 재구성(현 824MB RSS·stockbot 전체 import) 착수 승인 ⓒ low-disk(17.7GB) 대응 — 삭제 대상 승인. 그 외 없음 — dashboard+Toss read-only poller 유지 / legacy runner+analysis worker 종료 · lease 30s/5s 반영 완료. 같은 트리에 Claude 세션 2개(8c = B·C·D 경로, a4 = A·E·schema·IN-*).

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
