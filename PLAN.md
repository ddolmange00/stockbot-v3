# PLAN — 열린 작업만 (색인 + 큰 그림 + 사다리 + 슬라이스)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 로. 루트 PLAN 은 상한 16KB이고 **세부는 `plan/<주제>.md` 에 설계 원문 그대로** 둔다(길이 때문에 요약해서 설계를 뭉개지 않는다 — 대표님 2026-09-20). 계획 페이지(`/plan`)는 루트 + `plan/*.md` 를 함께 읽는다. 전략 정본은 `STRATEGY.md`; STR 항목은 그 규칙의 코드 배선이다.
> **종결 규칙(IN-0013)**: 플랫폼 완성 = §0-1 PLATFORM-100 게이트 green 하나뿐. 레인 태그 `[100]` = PLATFORM-100 blocker(범위 `C`=공통 truth / `S04` 등 = 해당 패키지 required capability) · `[R]` = 100 이후 전략·알파 연구(미완성으로 집계 안 함) · `[L]` = live 승격 전용(100 이후 성과 표본·승인만) · `[H]` = S8 H 구 경로 OFF 로 소멸(신 경로 요구는 해당 사다리 acceptance 가 승계). **계획 동결(IN-0020)**: 이후 새 `[100]` blocker 자격 = 불변식 위반 · acceptance 재현 실패 · 안전/브로커/데이터 계약 변경 · 외부 breaking change 넷뿐이고, 그 밖은 `[R]` 또는 plugin(Tier B). 새 설계 인테이크는 기존 ID 의 acceptance 에 병합한다.
> **구현 상세 SSOT**: 사다리 구현 전 반드시 plan/impl/README.md + 해당 IMP-*.md를 읽고, 예시 타입·트랜잭션·상태기계·금지 패턴을 기준으로 구현한다. 정본과 충돌하면 임의 수정 금지, SPEC_CONFLICT 형식으로 멈춘다. plan/impl/은 대시보드 계획 파싱 대상이 아닌 구현 사양 부속이다.

## 0. 큰 그림 (대표님 2026-09-15 · 09-19 · IN-0013 — 완성 = ddol-XM 위에서 섀도우만 돌리며 전략 패키지 튜닝·승격만 반복하는 상태)

모드 Shadow. 커서 = `aibrain/state/STATUS.md`. 계획 페이지 = 대시보드 `/plan`(이 표 + `plan/*.md` 직독). 골격 = `ARCHITECTURE.md` §1-1, 규칙 = `STRATEGY.md`.

| BP | 목표 | 완성 기준 | ID |
|---|---|---|---|
| BP-1 | 전략·시나리오·포지션 관리 = STRATEGY 규칙 그대로(Rust). 스캔 전략 성격이 시나리오에, 관리는 시나리오북 + 시장·공시 입력으로 적응 | 지도 M절 "[계획·미구현]" 0 · 플레이북별 채점→등급→사이징 | STR-1·2·4·10·14·16·19·20·21·22 |
| BP-2 | **Capability readiness**(IN-0013 §3): 활성 패키지 required capability 결손 0 + 공통 truth 결손 0. "모든 연구 데이터 100%" 가 아니다 | Capability Manifest 판정 READY/NOT_READY · optional 결손은 선언된 `unknown_policy` | DAT-0(완료, 완결성 리포트 = 결손 표시 원천), DAT-6·7·9·10·11·12·13·14·17 |
| BP-3 | 데이터 계산 정밀: 지표마다 검산 fixture·look-ahead 감사 | 지표 검산 테스트 전수 통과 | MEA-12·4 |
| BP-4 | 통합 검수 2회(70 전·100 전): 파이프라인·데이터 품질·측정·전략 | S0·S1·S2 결함 0 · `verify_platform_100` green | OPS-7·15·16·17·18·19·20, LIVE-1·2·3·4·5·6·7·10·11·12, MEA-15 |
| BP-5 | 전략 패키지별 백테스트·리플레이·홀드아웃 하네스(= 90 acceptance runner) | Family 1:N Strategy 레지스트리 + Scenario/PM 버전 참조 · net R · 대조군 3종 | S4, S7, MEA-10 |
| BP-6 | 파라미터 민감도: 수치가 바뀔 때 결과 변화를 표로 | 스윕 축 = 단일 배수 함수·좌표 규칙표 | S4, STR-14, STR-6 |
| BP-7 | 이론값 정리: 지표·임계마다 이론값·출처·현행값·측정값 4열(prior 표, STRATEGY §15 [U]) | STRATEGY prior 표 완성 | MEA-12, STR-7 |
| BP-8 | LLM 역할 고정: 공시·뉴스 해석 → 보유 포지션 가중치 + 데스크 해석 표시만, 선정·진입·사이징 관여 0, 환각 금지 | 경계 테스트 통과 · US 비교 arm 삭제 | STR-18 |
| BP-9 | Rust 이관(ARCH §2·§3, IN-0011): 매매 의미론 Rust 단독, Python = provider·연구·semantic, UI = TS/Svelte+Axum | 사다리 10~95 acceptance(IN-0011 §18) · Golden parity | S8, S7, S4 |
| BP-10 | Brain 데이터: 테마 taxonomy·섹터→종목 전파 맵(≈8,500)·Candidate Registry·Human Decision Ledger | Registry·Human Ledger `[100]` · 전파 맵 U14·taxonomy T1 `[R]` | STR-21, MEA-13, DAT-15·17·18 |

### 0-1. 종결 게이트 PLATFORM-100 = SHADOW_COMPLETE + LIVE_READY_DRY (정의 정본 = `ARCHITECTURE.md` §9 · 단계 설계 = `plan/S8.md`)

| 단 | 이름 | 내용 | 슬라이스 |
|---|---|---|---|
| 10 | CONTRACT FREEZE | 도메인·schema·IPC·numeric·저장 계약 잠금(IN-0012 포함) | S8 A ✅ |
| 20 | PURE KERNEL | quant·market_data 수학·structure·달력·틱·비용 Rust + fixture/Python parity | S8 B |
| 30 | STRATEGY PLUG-IN | TOML → IR → spkg.pb 컴파일러·Registry, S04+ACCUMULATE+unseen fixture, Tier A core edit 0(B = plugin ABI, C = platform change) · ActiveSet 원자적 activation/rollback | S8 C = S7 |
| 40 | LIFECYCLE | candidate·scenario·entry·capital·safety·position·execution Rust, KR/US 격리, partial/cancel/UNKNOWN 복구 | S8 D + STR `[100]` |
| 50 | DATA PLANE | provider 정규화 → Arrow/Parquet(atomic commit·schema evolution), PIT/revision, HOT 스트림, Capability·Provider Registry(연속성·source change event), legacy JSON 신규 write 0 | S8 E + DAT `[100]` |
| 60 | HUMAN/OPS | Axum/Svelte read model, Human Ledger, why-not/provenance, supervisor·watchdog·graceful restart, 로컬 권한 경계(Pipe ACL·인증 actor·credential 0) | S8 F + S6 ①② + OPS `[100]` |
| 70 | VALIDATION ENGINE | L1/L2/L3·공유자본 리플레이·홀드아웃·branch replay·Golden Decision Tape·replay hash | S4 + MEA `[100]` |
| 80 | SHADOW REALISM | 라이브 피드 + production-shaped shadow, would-submit/preflight/reconcile 동일 경로, 체결 모델 acceptance(`STRATEGY.md` §11 3 arm), KR/US E2E | S8 G + LIVE dry `[100]` |
| 90 | FAULT/RECOVERY/SOAK | provider down/stale/conflicted·중복·순서 역전·ack 유실·partial·재시작·lease takeover·잠금·재접속·crash·restore replay·burst/backpressure·clock jump + 5일 soak | E2E 골든 매트릭스(ARCH §9-3) + Golden Market Matrix(LIVE-12) |
| 95 | LEGACY RETIRE/DEPLOY FREEZE | 구 Python daemon authority 0·이관 완료·ReleaseBundle(OPS-19)·one-command cold boot/health/shutdown·호스트/DR(OPS-20). **재부팅 뒤 구 daemon 자동 기동 = FAIL** | S8 H |
| 100 | SHADOW_COMPLETE + LIVE_READY_DRY | `verify_platform_100` → `platform_acceptance.v1.json` green(OPS-18): MUST-CLOSE 0 · required capability READY · S0~S2 0 · soak PASS · Tier A 전략 추가 core edit 0 · live write 잠금 + auth/read/preflight/would-submit/reconcile/dry-run 검증 완료 · 승격 = 같은 ReleaseBundle | → 이후 `[L]`·`[R]` 만 |

## 1. 슬라이스 순서

| # | 슬라이스 | 내용 | 승인 |
|---|---|---|---|
| S1 | 문서 재편 + `STRATEGY.md` | **완료 2026-09-14** | 승인 2026-09-14 |
| S2-A | 코드 트리 개편 | **완료 2026-09-15**(잔여 = OPS-14 `[H]`) | 승인 2026-09-14 |
| S2-B | US 파이프라인 단계 일치 | **완료 2026-09-15**(`CHANGELOG.md`). 잔여 = STR-2·DAT-12·LIVE-10 | 승인 2026-09-15 |
| S3-a | 매매 규칙 정합 | **완료 2026-09-15**(`CHANGELOG.md`): STR-3 삭제 · STR-6 · STR-14·4·16 본체(잔여는 각 ID) | 승인 2026-09-15 |
| S3-b | 서킷·안전 | **완료 2026-09-15**(STR-5·15·12·11, `CHANGELOG.md`) | 승인 2026-09-15 |
| S3-d | 채점·LLM 역할 | **완료 2026-09-15**(STR-17·18 본체; 자연어 서술 제거는 S6) | 승인 2026-09-15 |
| S3-c | 자본·일과·회고 + STR-19 | **완료 2026-09-15**(STR-1·13·8·9·10·19 본체, `CHANGELOG.md`; 잔여는 STR-10·19·2) | 승인 2026-09-15 |
| S8 | Rust 이관 A~H(IN-0011) = 사다리 10~95 — 단계 설계 `plan/S8.md` | A 도메인·계약(**완료 09-20**) → B 순수 커널(**완료 09-20**, `rust/stock-data` 21 모듈·golden 479·stockcore +38·parity 40·GPT 감사 0002/0003 반영) → C 전략 Package Runtime(**1차 완료 09-21**: `rust/stock-strategy` 컴파일러 10단·golden 102·fixture S04/ACC(생산자 전 결정론 거부)·reject 42; 2차 ① lowering·② Registry/ActiveSet CAS(VerifiedPackage-only, contract_items 합집합) 완료 09-21 — golden stock-strategy 150·stock-domain 150) → D 라이프사이클 → E 데이터 루프 → F 휴먼 루프 → G 섀도우 패리티 → H 구 경로 OFF(이관표 = ARCH §3). **Shadow 러너(D·E·G 교차) 코드 완료 09-25**: 계획·관리·러너·execd·거래소·호가·장중 tail·`--shadow-config` 배선·정본 S04 컴파일(`plan/S8.md` wave 2~3) — 가동은 운영 단계(일봉 적재·수집기 `--quotes`·패키지 활성화·컷오버) 대표님 승인 뒤. DSL/VM 선행 금지 | 승인 09-20. S7 = A·C, S4 = D 뒤 |
| S7 | 전략 패키지 계약 + 컴파일러(30) | `STRATEGY.md` §3-5 패키지 계약 전체 + 계약 코드 SSOT(`rust/stock-domain`, import-time 가드) + 제한 문법 컴파일러 + Registry(STR-21) + Golden fixture. acceptance = **S04 + ACCUMULATE 같은 계약 5사례** + Plug-and-Play 7 + unseen fixture. HOT 스트림은 하위 분리(E) | = S8 A·C, acceptance 는 D 뒤 |
| S4 | 검증 3층 하네스(70 → 90 acceptance runner 로 재사용) | Family 1:N 레지스트리 + L1 Micro → L2 Weapon(리플레이·홀드아웃) → L3 Portfolio(공유자본) + 버전 축 7 + 대조군 3종 + net R + 스윕 표 + MinBTL/DSR(§11). 현행 Python = G 패리티 기준선, 계산 = Rust → 통합 검수 2차 → 섀도우 튜닝 | S8 D 뒤 |
| S6 | 데스크 — 화면 명세 + v2 시장 맵 캔버스 + LLM 축소 | **진행 중** — 화면 명세 확정 09-23 = `plan/UI.md`(7페이지·서브탭 31·팝업 14 · 서버 Rust `stock-surface` · 화면 Svelte 5 + TS `ui/desk/` · 예산 화면당 300KB·전환 150ms) → 명세 §13 단계 0 완료 09-23(61dc833a·567e6daa: Rust `stock-surface serve` 조회 모델 5 + WS · Svelte 5 셸 · 성능 게이트 실데이터 88/88) → 단계 1(스플래시 + 브리핑 4서브탭) 진행 → … → 9(컷오버). 시장 맵(`ARCHITECTURE.md` §2-c): ① 정적 맵 완료 09-20 `/v2` → ② 실시간·provenance 표면 `[100]` → 테마 계층·끌어놓기 → 전파 간선 → 예측 밴드 → 화면 family 흡수 `[R]`. 자연어 서술 템플릿화(LLM 0)·Ollama 종료 | S8 F(60) · 화면 명세·단계 0 승인 09-23 |
| S5 | 토스 주문 경로 | 브로커 중립 주문표 → dry-run 부분(preflight·would-submit·reconcile, 쓰기 잠금) `[100]` → 토스 주문 API 어댑터 활성 `[L]`. safety 감사·Live 게이트(§6) 전제. production 전환 = 코드 변경이 아니라 config/approval 이벤트 | 대표님 2026-09-14 "실거래 들어갈 때" |

## 2. 주제별 열린 항목 — 세부는 `plan/<주제>.md` (설계 원문·단계 세부 보존)

| 문서 | 범위 | 사다리 | 레인 집계 |
|---|---|---|---|
| `plan/STR.md` | STR — `STRATEGY.md` 규칙의 Rust 배선(D 흡수, Python 수정 0) | 40 | `[100·C]` 10 · `[R]` 1 |
| `plan/DAT.md` | DAT — 공통 truth·활성 패키지 required capability / 연구축 | 50 | `[100·C]` 9 · `[R]` 12 |
| `plan/MEA.md` | MEA — 판단 정확성·리플레이 정직성·Human 원장·승격 거버넌스 / 알파·코호트 탐색 | 70·60 | `[100·C]` 7 · `[R]` 8 |
| `plan/OPS.md` | OPS — kill·SLA/backpressure·보존·운영 완성 목록·검증 진입점·ReleaseBundle·호스트/DR / 구 경로 수리 묶음 | 60·90·95 | `[100·C]` 7 · `[H]` 11 |
| `plan/LIVE.md` | LIVE — dry-run 엔지니어링·Golden Market Matrix(100 전) / 성과 표본·승인(100 후) | 80 | `[100·C]` 10 · `[L]` 2 |
| `plan/S8.md` | S8 A~H 단계별 범위·산출물·acceptance·테스트 | 10~95 | 슬라이스 정본은 §1 |
| `plan/UI.md` | UI — 데스크 화면 명세: 페이지·서브탭·위젯·팝업·조회 모델·성능 예산·단계 0~9 | 60 | 설계 원문(체크박스 없음, 진행은 §1 S6) |

## 7. OWN — 대표님 결정 대기 (각 "내가 못 하는 이유")

(열린 결정 없음 — OWN-1~11 은 `CHANGELOG.md`.)
