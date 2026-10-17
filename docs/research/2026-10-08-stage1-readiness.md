# 스톡봇 데스크 기반 파이프라인 준비도와 보완 권고

작성: 2026-10-08 02:22 KST. 내부 관측: 같은 날 01:59~02:14 KST. 대상: 대표님이 제시한 네 단계 중 **1단계 기반 완결**, 그리고 뒤따르는 연구·섀도우·모의투자의 선행 조건.

이 문서는 코드 검수·읽기 전용 운영 진단·외부 기술 조사 결과다. 구현 완료 보고나 새 작업원장이 아니다. 인수 정본은 [PLAN](../../PLAN.md), [ARCHITECTURE](../../ARCHITECTURE.md), [STRATEGY](../../STRATEGY.md), 기존 `plan/*.md`다. 권고는 기존 ID에 연결하며, 선택 도구를 새 PLATFORM-100 blocker로 추가하지 않는다.

## 1. 결론

**골격은 상당 부분 구현되어 있지만, 1단계 완료를 선언할 실행 증거는 부족하다.** Rust 매매 커널·패키지·실행 원장·PIT lake·조회 서버·데스크를 새로 만들 단계는 지났다. 남은 핵심은 이 부품들을 같은 판본의 재현 가능한 실행으로 연결하고, 데이터·자본·포지션·복구 상태를 실제 생산자의 근거로 관측하는 일이다.

구체적으로는 ① 소스/설치본/DB/패키지의 기준선 일치, ② 필수 데이터 준비도, ③ 사전등록→동일 Rust 의미론의 연구 실행→캡슐→독립 복원, ④ 위험·NAV·포지션·거절 사유 관측, ⑤ 성능·복구·soak 계측이 우선이다. KIS PAPER 코드는 존재하지만 계좌 선언과 실제 모의 서버 계약 인수는 별도로 남았다.

전체를 몇 %라고 표시하지 않는다. 코드 존재, 단위 계약 통과, 실제 가동, 운영 인수, 전략 경제성은 분모와 증거가 다르다. 특히 현재 러너는 의도적으로 정지되어 있고 운영 실행 원장에 진입·체결이 없어, 후보 생성부터 포지션 청산까지 실제 운영에서 완결되었다고 판단할 수 없다.

EmbeddingGemma 2는 **기존 지식 검색기의 비교 교체 후보**다. 번역은 TranslateGemma, 문서 추출은 Docling 등의 별도 역할이다. 새 모델 도입보다 연구의 재현성과 현재 관측 결손을 먼저 닫는 편이 다음 단계의 결과를 신뢰할 수 있게 한다.

## 2. 대표님의 네 단계와 기존 인수 계약

아래 구분은 실행 순서에 대한 권고다. 기존 PLATFORM-100의 정의나 승인 범위를 바꾸지 않는다.

| 단계 | 목적 | 다음 단계로 넘길 결과 | 구분해야 할 인수 |
|---|---|---|---|
| 1. 기반 완결 | 연구·패키지·데스크가 사용할 공통 파이프라인 완성 | 판본 고정, 필수 데이터 판정, 격리된 연구/회계/복원 실행, 실제 생산자의 관측·진단 | 코드와 격리 인수 완료. 실제 5일 soak를 포함하는 PLATFORM-100과 동일하지 않음 |
| 2. 전략 연구와 패키지 수립 | 백테스트·조사로 scan→candidate→scenario→entry→PM 구성 | 사전등록된 실험, 비용 후 L2/L3, 대조군, 잠긴 holdout, 버전별 패키지·입력 핀 | 전략 유효성·경제성. 1단계의 커널 통과로 대체 불가 |
| 3. 섀도우 오픈 | 실제 피드에서 동일 실행 경로와 체결 모델 검증 | KR/US 경계·복구·부하·동일 릴리스 5일 soak·실제 PLATFORM-100 보고 | SHADOW_COMPLETE + LIVE_READY_DRY 정본 게이트 |
| 4. 모의투자 오픈 | 10/12부터 KIS 모의 서버 주문·체결·잔고 관리 | PAPER 선언·격리·서버 계약·UNKNOWN/부분체결/취소 인수, 운영 승인 | LIVE-13의 실돈 0 예외. 실계좌 LIVE 승격과 다름 |

[PLAN §0-1](../../PLAN.md)의 PLATFORM-100에는 실제 섀도우·fault/recovery·5일 soak가 포함된다. 따라서 “1단계 완벽 완료”는 공통 기반의 구현·격리 인수를 빠짐없이 끝낸다는 뜻으로 구체화하고, 운영 인수 증거는 3단계에서 채워야 한다. 1단계만 끝내고 플랫폼 전체가 100이라고 부르면 기존 계약과 충돌한다.

**일정 제약:** [soak 구현](../../rust/stock-runtime/src/soak.rs)의 `FIVE_DAYS_NS`는 연속 120시간이며, 같은 릴리스/부트 증거와 실제 호스트 시계가 필요하다. 10/8에 새로 시작하면 빨라도 10/13이다. 수정·실패로 재인수가 필요하면 더 늦어진다. 과거 sample 수나 fixture 시계로 10/12 이전 PASS를 만들 수 없다.

[LIVE-13](../../plan/LIVE.md)은 대표님의 기존 결정으로 PLATFORM-100 이전 KIS PAPER 전송을 허용한다. 따라서 10/12 PAPER는 별도 안전·서버 계약 게이트로 준비할 수 있으나, 이번 진단 요청을 러너 기동이나 계좌 설정 승인으로 해석하지 않았다. 네 단계를 모두 엄격히 끝낸 뒤 10/12에 시작하려면 현재 120시간 조건과 일정이 맞지 않는다.

## 3. 이미 갖춘 기반과 현재 한계

| 영역 | 코드에서 확인한 기반 | 현재 판정과 남은 근거 |
|---|---|---|
| 커널·소유권 | Rust workspace 19개 crate, 주문 single writer, Python provider/연구/semantic, Svelte 조회 화면 | 구조는 이미 분리됨. 재작성보다 같은 의미론의 연결 인수 필요 |
| 전략 패키지 | 선언·컴파일·Registry/ActiveSet·버전 핀·candidate/scenario/entry/PM 경로 | 현재 S04 1.4.0 SWING_PM_V4의 실제 필수 입력·전체 lifecycle 실행 인수 필요 |
| 데이터 | Arrow/Parquet, atomic publication, generation/revision/PIT, 완료봉·warmup·capability gate | KR 완결성에 결손, US 완결성 보고 미산출. 데이터 존재와 패키지 READY는 다름 |
| 실행·회계 | durable intent, lot ledger, 부분체결·UNKNOWN·reconcile·PAPER adapter | 운영 runner/execd 실행 원장 0건. 전체 경로의 실제 동작 증거 부족 |
| 연구 | Trial/Holdout/Tape/Replay/Capsule 계약·저장 API·Rust golden | 운영 등록은 shadow trial이며 캡슐 0. 사전등록부터 독립 복원까지의 일괄 연구 진입점 인수 부족 |
| 데스크 | 31개 조회 모델, semantic/source 근거, runtime/system/discover/portfolio/review | 위험 예산·당일 손익·NAV 이력 등 backend producer 결손을 명시하고 있음 |
| 운영·성능 | supervisor, Windows OS probe, SLA report, soak acceptance, ReleaseBundle | 과거 SLA FAIL와 NO_PRODUCER 존재. 최신 릴리스의 실제 부하·복구·120h 미인수 |
| PAPER | 격리 모드·전송 원장·POST 재시도 금지·체결 dedup·venue별 READY | 실제 계좌 미선언. 주문 수락/통보/취소/한도 등 모의 서버 실측 미확인 |
| 수집·해석·검색 | 공시 API, HTTP backoff/수신 영수증, semantic fact ID 검증, SQLite FTS5+Qwen dense+RRF | 재사용할 기반 존재. 숫자·문장 충실도, 모델 캐시 판본, 대량 검색 비용은 추가 확인 대상 |

근거: [Rust workspace](../../rust/Cargo.toml), [구조 정본](../../ARCHITECTURE.md), [패키지·검증 계획](../../plan/S8.md), [연구 실행 상세](../../plan/impl/IMP-70-VALIDATION.md), [조회 서버](../../rust/stock-host/src/surface_http/server.rs), [PAPER venue](../../rust/stock-host/src/execution/kis_venue.rs).

### 3.1 실제 설치·가동·원장

| 확인 항목 | 읽기 전용 관측 | 해석 |
|---|---|---|
| 검수 종료 소스 | `e51de9f214e497fe583614f5bd356f051a77ffea` | 감사 중 다른 작업의 기존 변경이 반영됨. 그 변경을 수정·복구하지 않음 |
| 실제 설치 bundle | `C:/stock/etc/deploy.toml`이 지정한 `release-bundle-15768042.json`, `rb-157680424458`, source `1576804244585b34d94f1684d96d917af0b243c5`, dirty=false | 범용 `release-bundle.json`이 아니라 배포 설정이 가리키는 파일을 기준으로 확인. 최신 소스와 설치본 다름 |
| stack health | `/api/v1/stack/health` 503, stockctl NOT_RUNNING/STOPPED | boot 스크립트에 runner 실행 HELD. 의도된 정지이며 새 장애라고 단정하지 않음 |
| 별도 프로세스 | stock-surface, stock-stream, stock-broker-view 실행 확인 | 조회·수집·읽기 전용 broker와 전체 매매 stack 가동은 별개 |
| 조회 health | `/api/v1/health` 200, read_models=31, source=LEGACY_IMPORT | HTTP 가용성은 확인. 모든 필드가 최신 Rust truth라는 뜻은 아님 |
| DB 세대 | runtime 10 / execution 5 / human 3, 현재 코드 정본 17 / 8 / 3 | 구 설치본의 상태. 운영 migration·새 배포 후 reader/writer 정합 인수 필요 |
| 매매 원장 | runtime execution_intents=0, execution_lot_events=0; execd execution_intents=0, execution_would_submits=0 | 실제 진입·가상 체결·포지션 관리 완결 증거로 쓸 수 없음 |
| 연구 원장 | trial_registry=10, trial_lake_pin=226, repro_capsules=0; trial 모두 `shadow:` 계열, holdout 연결 0 | 10개의 완료된 전략 백테스트나 사전등록 OOS 연구를 뜻하지 않음 |
| 기타 원장 | candidate_record=283, decision_run=6, soak_samples=4,235, execution_reconcile=7,039 | 누적 row 수. 후보의 현재 유효성·soak PASS·reconcile 실패 횟수로 해석하지 않음 |
| 모의 계좌 | `/api/v1/runtime/paper-accounts` 200, NOT_DECLARED, accounts=0 | 배포 PAPER 선언과 `paper_account_status.json` 없음. 코드 존재와 계좌 준비를 구분 |

DB는 `sqlite3` URI `mode=ro`로 읽었다. migration이나 배포를 실행하지 않았다. 세대 정본은 [sqlite 계약](../../rust/stock-domain/src/sqlite.rs)에서 확인했다. 조회 필드의 공백은 UI가 점수·추천·계좌 상태를 만들어 채울 문제가 아니다.

### 3.2 데이터 준비도

`data/learning/data_completeness/KR_2026-10-07.json`은 10/7 07:50:00 UTC 생성, 요청 창 5개 세션의 보고다.

| 보고 항목 | 관측 | 주의점 |
|---|---|---|
| primary producer | 14개 중 12개 OK | 전체 전략 입력이 READY라는 뜻은 아님 |
| package D1 | 13,286 / 13,321, 약 99.74% | 보고 창의 검사 셀 분모. 현재 종목 수나 시스템 완성률이 아님 |
| package H1/M15/M30 | 각각 12,006 / 13,286, 약 90.37% | 신규 상장·거래 정지·무거래·원천 누락·시각 오류를 나눠 판정해야 함 |
| package readiness 집계 | GAP 5, NOT_MEASURED 5, OK 0 | runner 파생 W1/ZONES/ACTIVITY/BREAKOUT 등의 실제 판정이 필요 |
| runtime/deployment | runtime 12개 GAP, deployment 2개 GAP | 정지·구 설치본의 영향 포함. 데이터 원천 전체 실패로 확대하지 않음 |
| US completeness | 시스템 조회에 report/file=null, 대상 폴더의 10월 US 보고 없음 | **US 완결성 보고 부재**가 확인됨. US 데이터 자체 부재 주장은 아님 |

현행 [S04 1.4.0 선언](../../strategies/packages/S04_SWING_BREAKOUT/1.4.0/strategy.toml)은 필수 8종 `OHLCV.D1/H1/W1/M15/M30`, `STRUCTURE.ZONES`, `SESSION.ACTIVITY`, `STRUCTURE.BREAKOUT`을 요구한다. D1 warmup 252봉, W1 20봉이며 장중 capability별 staleness도 다르다. 필수 결손은 HOLD_NEW_ENTRY, 선택 `SECTOR_RS.MAP`/`HIDDEN_GEM.GRADE` 결손은 DEGRADE_GRADE다. 이 둘을 같은 데이터 실패로 처리하면 안 된다. [scan gate](../../rust/stock-host/src/composition/scan.rs)

1단계 인수는 단일 비율보다 **시장·전략 버전·종목·세션·필드별 결손 원인과 신규 진입 판정**으로 해야 한다. 휴장·장 종료 전·미확정 봉을 결손처럼 세거나, 오래된 값으로 READY를 만들지 않는다.

### 3.3 성능과 관측

현재 확인한 `C:/stock/state/health/sla.json`은 **10/4 22:41:17 KST의 25개 sample 창**이다. 아래는 최신 소스의 성능 측정이 아니다.

| 지표 | 과거 관측 | 당시 budget / 판정 |
|---|---:|---|
| HOST step p95 / p99 | 20.2422 / 22.7603ms | 10 / 25ms: FAIL / PASS |
| REACTION p95 / p99 | 모두 2.2817s | 1 / 2s: 모두 FAIL |
| RSS / private peak | 721.86 / 777.89MiB | 각각 512MiB: 모두 FAIL |
| WAL | 13,538,416B | 64MiB: PASS |
| POSITION | 관측 없음 | NOT_MEASURED / NO_OBSERVATIONS |
| throughput | 생산자 없음 | NOT_MEASURED / NO_PRODUCER |
| 중복 주문·재시작·고아·reconcile 차이·PM/실행 deadline miss | 6개 축 생산자 없음 | 0 budget이 있어도 NOT_MEASURED |

memory slope/24h drift 항목은 budget 미고정이며 짧은 창의 외삽이다. 실제 24시간 증가나 메모리 누수라고 단정하지 않는다. 반대로 NO_PRODUCER를 무사고 0으로 해석하면 soak 안전 판정이 성립하지 않는다. [계측 구현](../../rust/stock-host/src/observability.rs), [soak acceptance](../../rust/stock-runtime/src/soak.rs), [OPS-15·18](../../plan/OPS.md)

## 4. 1단계에서 먼저 보완할 일

우선순위는 추가 기능의 매력보다 다음 단계의 판단을 망가뜨리는 정도로 정했다. 아래 완료 증거는 기존 인수의 구체화이며 새로운 승격 조건을 발명한 것이 아니다.

### 4.1 판본과 실행 기준선을 일치시킨다

- **근거:** 설치 bundle과 검수 소스가 다르고 DB는 runtime 10/execution 5다. 현재 migration/새 코드의 운영 적용은 읽기 전용 관측으로 입증되지 않는다.
- **보완:** 선택한 source/tree, locks, wheel/binaries/UI, schema, Strategy Package set, lake pins를 한 ReleaseBundle에 묶는다. 운영 적용 전 격리된 구 세대 표본으로 migration·복원·reader/writer 호환을 확인하고 이후 승인된 배포에서 실제 판본을 대조한다.
- **완료 증거:** 동일 bundle을 가리키는 격리 실행·schema/hash 확인·rollback/restore 결과. 웹 화면이 열리는 것만으로 닫지 않는다.
- **기존 항목:** OPS-19·20, S8 95, MEA-11. 전체 운영 데이터를 복제하지 않는다.

### 4.2 필수 데이터가 어떤 패키지에 준비됐는지 판정한다

- **근거:** KR 장중 검사 약 90.37%, 파생 capability 미측정, US 보고 부재. legacy retired producer는 현재 실행 입력과 다르다.
- **보완:** KR/US 정본 유니버스·식별자·거래 달력·완료봉·revision/available_at·warmup을 같은 pin으로 연결한다. 필수/선택, 정상 무거래/원천 결손, stale/unknown/corrupt를 구분하고 첫 gap의 source/세션까지 조회한다.
- **완료 증거:** current package required capability가 선언된 실제 범위에서 READY, 결손 fixture에서는 이유와 신규 진입 차단, 보유 보호 청산은 유지. US 보고도 같은 의미로 생성된다.
- **기존 항목:** DAT·S8 E(50), MEA-12·14, OPS-17. 모든 enrichment나 옛 데이터 섹션의 복구가 선행 조건은 아니다.

### 4.3 사전등록부터 독립 재생까지 하나의 연구 실행으로 연결한다

- **근거:** Trial/Capsule API와 golden은 있다. [runner](../../rust/stock-host/src/composition/runner.rs)의 `record_trials`는 세션 종료 후 shadow trial을 기록하고 `holdout_id=None`이다. 검사한 production host/stock-py 경로에서 자동 `record_capsule` 호출은 확인되지 않았으며 실제 DB도 캡슐 0이다.
- **보완:** 기존 [research 서비스](../../rust/stock-host/src/research.rs)와 Rust L2/L3를 재사용한다. 실행 **전** TrialSpec 등록→동일 kernel/entry/PM/비용·체결 모델→공유자본 원장→성공·실패·무거래 기록→핀/최초 자본/입력 tape/결과 capsule→새 격리 경로 복원까지 한 명령의 결과로 묶는다. 전략 수익률 계산을 Python에 별도로 복제하지 않는다.
- **완료 증거:** 전략 경제성을 주장하지 않는 작은 KR/US fixture에서 candidate→거절/진입→부분체결→PM→청산·회계→fresh restore가 같은 causal/accounting hash를 만든다. 동시에 두 후보가 자본을 요구하면 총 예약·현금 불변식이 유지된다.
- **기존 항목:** S4, MEA-10·11·12·15, [IMP-70 §6·7·12](../../plan/impl/IMP-70-VALIDATION.md). 실제 전략 탐색과 최종 holdout 개봉은 2단계다.

이 경로가 없으면 2단계에서 계산한 좋은 전략이 실제 runtime에서 다른 전략으로 동작할 위험이 있다. kernel golden 통과는 이 합성 경로의 인수를 대신하지 않는다.

### 4.4 자본·포지션·데이터·거절 상태를 backend truth로 보여준다

- **근거:** 실제 runtime 응답은 `risk_budget_used`, `today_realized_pnl`, mark-to-market NAV 이력, 일부 현재 thesis projection과 shadow divergence publication의 producer gap을 명시한다. 기존 lot accounting 자체가 없다는 뜻은 아니다. [runtime](../../rust/stock-host/src/surface_http/runtime.rs), [review](../../rust/stock-host/src/surface_http/runtime/review.rs)
- **보완:** 실제 원장의 비용·예약·익스포저·동결 R·당일 실현/평가 손익·가격 as-of·현재 PM/thesis 상태·거절 funnel을 읽기 모델로 연결한다. 비용 기준 장부와 평가 NAV를 분리하고 현금/종목/계좌/시장 간 합계가 맞는지 확인한다.
- **완료 증거:** 앞 절의 동일 fixture를 데스크가 읽었을 때 intent/부분체결/보호 청산/재시작 이후 수치·이유·출처가 원장과 맞는다. 미측정값은 미측정으로 보인다.
- **기존 항목:** MEA-14, S8 F(60), UI 명세, OPS-17. sleeve 목표·top-up·옛 watchdog·중복 성과 카드 등은 현행 required 계약 여부로 분류한다.

수집 상태에도 보완점이 있다. `/api/v1/system/data`는 28섹션 중 LIVE 14, RETIRED_PRODUCER 11, EMPTY/STALE/UNSUPPORTED 각각 1이었다. 11개 retired를 11개 장애로 세지 않는다. collector에는 10/4 supervisor snapshot의 lifecycle STOPPED와 옛 demand/next_session이 남아 있는 반면 현재 standalone stream은 실행 중이다. [system 조회](../../rust/stock-host/src/surface_http/system_ext.rs)는 해당 subfield를 복사한다. **문서 파싱 성공·snapshot freshness·현재 서비스 역할·데이터 최신성**을 각각 표시해야 한다. 현 UI의 “문서 OK”를 완전한 수집 정상 선언이라고 오해하지 않는다.

### 4.5 0건을 입증할 생산자와 성능 분해를 연결한다

- **근거:** 기존 sampler는 OS/loop 지표를 내지만 6개 안전 counter와 throughput은 NO_PRODUCER다. 과거 SLA 창은 예산을 넘었다.
- **보완:** 기존 execution FSM·reconcile·supervisor·PM deadline에 counter를 연결하고, trace의 수신→decision→intent→execd→체결/장부 구간을 구분한다. scan, HOT burst, 다 lot, pending/partial, lake 교체, UI 동시 조회에서 CPU/queue/allocation/SQLite/serialization 비용을 측정해 가장 큰 확인 병목부터 고친다.
- **완료 증거:** 격리 fault에서 누락 없이 breach를 잡고, 정상 fixture에서도 계측 구간·producer가 확인된 0이 나온다. 기존 SLA 수치는 유지한다. 실제 120h·재부팅·복구 인수는 승인된 운영에서 수행한다.
- **기존 항목:** OPS-15·17·18·20, S8 90. 외부 모델 서버를 상주시켜 경쟁 부하를 늘리는 것은 해결책이 아니다.

### 4.6 10/12 PAPER 준비는 코드와 서버 계약을 나눠 닫는다

- **근거:** [KIS venue](../../rust/stock-host/src/execution/kis_venue.rs)는 PAPER durable PENDING→POST→ODNO, 재시작 UNKNOWN, POST 자동 재시도 0, 체결 dedup·buying-power 우선순위·venue 격리를 구현했다. 실제 배포는 NOT_DECLARED다. 구현 주석에는 모의 서버 응답·취소 확정 수량·ODNO 등의 `[U]`가 남아 있다.
- **보완:** 비밀값을 출력하지 않는 계좌/모드 선언·권한·대회 universe·비용·paper health 기준을 준비한다. 승인된 read-only probe와 모의 서버 시험으로 수락/거절·통보·일별 체결·취소·중복·동일 초 체결·호출 한도·잔고를 대조한다. 최초 실행부터 계좌 원장과 초기 보유를 명확히 한다.
- **완료 증거:** pending 중 재시작은 자동 재주문하지 않으며 UNKNOWN 해소 전 신규 위험이 차단된다. 모의 장애가 Shadow READY를 함께 깨뜨리지 않는다. partial/cancel/reconcile 후 수량·예약·잔고가 맞는다.
- **기존 항목:** LIVE-5·13, OPS-17·19·20. 공식 예제의 prod/paper 키 혼합 설정을 복사하지 않는다. 이번 작업에서는 선언·probe·전송·기동을 실행하지 않았다.

### 4.7 작은 경계 결함도 인수 표본에 넣는다

| 발견/주의점 | 보완 이유와 방법 | 확인 범위 |
|---|---|---|
| US 차트 early close | [chart reader](../../rust/stock-host/src/surface_http/analysis/chart.rs)의 early-close TODO와 표준 16:00 라벨 경로. 13:00 종료일의 13:01~15:59가 REGULAR로 표현될 수 있어 dated calendar를 writer/reader에서 공유해야 함 | reader 코드 검토. 실제 거래가 장외에 집행됐다는 주장은 아님 |
| quote의 사건 시각과 수신 시각 | [quote bridge](../../rust/stock-host/src/composition/quotes.rs)가 market occurred_at을 as-of로 사용. 변화 없는 호가의 오래된 사건 시각과 신선한 REST snapshot을 어떻게 판정할지 계약을 명시해야 함 | 이 감사에서는 실제 거절률을 측정하지 않음. 옛 호가를 새 시각으로 덮거나 freshness 예산을 임의 완화하지 않음 |
| SEC 합산 호출 한도 | [새 SEC client](../../python/stockbot_io/providers/us/sec_client.py)는 instance별 0.12초 pacing. 병렬 process/instance 총량은 별도 문제 | 현재 실제 한도 초과를 입증한 것은 아님. legacy의 shared SEC throttle을 활용해 전체 요청 admission을 연결 |

기존 항목은 DAT-17·OPS-15·17·MEA-12 및 달력/quote 계약이다. 새 서비스나 중복 pacer를 만드는 방향보다 현재 소유권에 연결하는 편이 적절하다.

## 5. 외부 도구 업그레이드의 실제 적용점

공식 문서상 기능과 이 Windows 호스트에서의 효과를 구분한다. 아래 모델·도구는 조사만 했고 설치·다운로드·기동하지 않았다. 조회 당시 메모리 여유는 약 3.5~4GiB였다. 대표님의 기존 LLM 중지 방침을 유지했다.

### 5.1 EmbeddingGemma 2: 새 검색기를 만들기보다 기존 검색기와 비교

이미 [knowledge_index](../../stockbot/analysis/knowledge_index.py)에 SQLite FTS5/BM25 + Qwen3-Embedding-0.6B cosine + RRF 검색이 있다. [knowledge_base](../../stockbot/analysis/knowledge_base.py)는 미래/미등록/변조 자료를 걸러낸 captured corpus와 authority 차이를 유지하고, 캐시 replay에서도 근거 receipt를 요구한다. 이 안전장치는 교체 후에도 유지해야 한다.

읽기 전용 기본 index에서 확인한 캐시는 item 3개, embedding 3개, Qwen 1024차원, HYBRID_RRF였다. 이는 해당 캐시의 크기이며 전체 지식 원문이 세 개뿐이라는 뜻은 아니다. 별도 Atlas library는 94개 항목이었다.

| 비교점 | 기존 Qwen3-Embedding-0.6B | EmbeddingGemma 2 | 적용 판단 |
|---|---|---|---|
| 역할 | 텍스트 검색 embedding | 텍스트·이미지·음성 embedding | 현재는 공시/전략 텍스트 검색만 평가 |
| 텍스트 모델 | 0.6B | text-only 270M, 전체 740M | 경량 후보이나 호스트 RSS/latency 미측정 |
| context / 기본 차원 | 32K / 1024 | 8192 / 768 | EG2는 긴 원문을 source span별 chunk로 다룰 필요 |
| 압축 차원 | MRL 32~1024 | 512/256/128 지원 | 256/512/768에서 품질·시간·캐시 비용 비교 |
| query/document 처리 | query instruction, document 별도 | SearchQuery / Document prompt | 모델명만 바꾸면 맞지 않음. adapter가 필요 |

출처: [Google 발표](https://blog.google/innovation-and-ai/technology/developers-tools/embeddinggemma-2/), [개발 가이드](https://developers.googleblog.com/en/embeddinggemma-2-the-developer-guide/), [EG2 model card](https://ai.google.dev/gemma/docs/embeddinggemma/model_card_2), [Qwen 공식 card](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B). 10/6 출시 사실을 확인했다. Google의 Pixel 11 Pro 양자화 text weight 191MB는 해당 기기의 weight 수치로, 현재 PC의 process RSS나 추론 속도 보장이 아니다.

**먼저 보완할 기존 코드:** 캐시 identity가 `(item_id, model)` 중심이어서 mutable model tag만으로 checkpoint·prompt·pooling·차원·정규화·chunk 판본을 고정하지 못한다. 이 판본들을 fingerprint에 포함하고 서로 다른 벡터 공간을 섞지 않아야 한다. EG2 MRL은 query/document를 같은 차원으로 자른 뒤 다시 정규화한다.

또 `_ensure_embeddings`는 해당 model의 cached vector를 전체 조회하고, `_dense_ranking`은 Python에서 모든 벡터의 내적을 순회한다. 실제 corpus가 작으면 문제가 없지만 확대하면 O(N×d) 비용이다. 먼저 eligible item의 vector 조회·bounded batch·벡터 계산 비용을 계측한다. PIT corpus 선별을 ranking 이전에 유지하며, 미래 자료를 포함한 전체 FTS의 통계가 과거 replay에 섞이지 않게 한다.

**채택 기준:** 한국어/영어 공시·기업명/종목 코드·약어·부정/위험 표현·표/본문 질의 표본에서 BM25 단독, 현재 Qwen hybrid, EG2 hybrid를 같은 eligible corpus로 비교한다. 정답 source span recall@k, 잘못된 출처·미래 자료 포함, p95 latency, peak RSS, 재색인 비용을 함께 본다. recall 향상·자원 개선이 확인될 때만 교체한다. 공식 다국어 benchmark는 한국어 금융 도메인의 정확도나 전략 수익성 증거가 아니다.

LanceDB는 [공식 hybrid/RRF·prefilter 기능](https://docs.lancedb.com/search/hybrid-search)이 있어 대규모 후보지만, 현재 3개 캐시를 이유로 도입할 필요는 없다. 실제 병목이 확인되면 embedded index 후보로 비교한다. Qdrant 등 새 상주 서버 추가도 현 단계의 필수 보완은 아니다.

참고 계산: float32 벡터 100만 개의 원시 값만으로 256d 약 0.95GiB, 512d 1.91GiB, 768d 2.86GiB다. 모델·metadata·검색 index·작업 버퍼는 별도다. 이는 저장량 산술이며 실제 성능 측정이 아니다.

### 5.2 번역: TranslateGemma를 선택적으로 비교

[TranslateGemma 공식 발표](https://blog.google/innovation-and-ai/technology/developers-tools/translategemma/)는 번역용 4B/12B/27B, 55개 언어를 설명한다. EG2는 검색 embedding이므로 번역을 대신하지 않는다. 현재 [semantic LLM](../../stockbot/analysis/semantic/llm.py)의 Gemma 4 경로와 **4B의 선택 문서 batch 번역**을 먼저 비교할 수 있다. 12B/27B 상주는 현재 메모리 여유에서 근거 없이 권하지 않는다.

원문·원 source span을 보존하고 번역문은 파생 설명으로 연결한다. 수치/단위/통화/기간/연결·별도/가이던스/부정/조건부 표현·ticker 불변 검사를 넣고, 의미가 불확실하면 원문과 미확인 상태를 보여준다. [digest](../../stockbot/analysis/semantic/digest.py)의 fact ID 검증은 이미 있지만, 유효 ID가 문장 전체의 사실 충실도를 보장하지는 않는다. 도입 이유는 영문 조사 속도와 이해도이며, 선정·진입·사이징·발주 권한을 모델에 추가하는 것이 아니다.

### 5.3 문서 추출: Docling, 어려운 OCR에는 PaddleOCR 비교

[Docling](https://docling-project.github.io/docling/)은 PDF 읽기 순서·표·OCR 등의 변환을 지원하고, [DoclingDocument](https://docling-project.github.io/docling/concepts/docling_document/)는 계층·표·페이지 위치/provenance를 표현한다. IR PDF·발표 자료·스캔 공시를 **출처가 유지된 검색/해석 단위**로 바꾸는 데 맞는다. 기존 HTML 추출과 함께 형식에 따라 사용한다.

복잡한 한글 표·스캔에서 결과가 부족하면 [PP-StructureV3](https://www.paddleocr.ai/latest/en/version3.x/pipeline_usage/PP-StructureV3.html)의 layout/table/OCR 경로를 대안으로 비교한다. 공식 사용 문서는 Korean 지원 설정을 설명한다. 두 도구를 모두 필수 서비스로 둘 이유는 없다.

원 bytes/SHA/received_at과 페이지·bbox·표 cell의 원문을 남긴다. 네이티브 SEC XBRL/DART XML의 숫자는 구조화 원천이 우선이며 OCR 값이 이를 덮어쓰지 않는다. 행/열 이동·마이너스·소수점·천/백만 단위·주석/연결 구분 실패를 표본으로 검증한다. 코드 라이선스와 내려받을 모델 라이선스는 별도 확인 대상이다. 현재 호스트의 PDF 처리율·RSS는 미측정이다.

### 5.4 데이터 처리: PyArrow 최적화 후 DuckDB 또는 Polars

Parquet는 이미 쓰고 있다. [acc_factor_search](../../scripts/research/acc_factor_search.py)와 [mover_features](../../scripts/research/mover_features.py)에 전체 table→pandas 변환·넓은 panel read가 있어 대량 연구에서 메모리 병목 후보가 된다. 이 감사에서는 병목 시간을 측정하지 않았다.

우선 현재 설치된 PyArrow에서 column projection, row-group/filter, record batch, 중복 read 제거를 적용할 비용을 측정한다. 대량 조인/집계/조건 질의는 [DuckDB Parquet pushdown](https://duckdb.org/docs/stable/data/parquet/overview), 복잡한 feature pipeline은 [Polars lazy 최적화](https://docs.pola.rs/user-guide/lazy/optimizations/)가 비교 후보다. 둘을 동시에 의무 도입하지 않는다.

동일 고정 입력으로 결과 parity·wall time·peak RSS·읽은 bytes를 비교해 선택한다. `CURRENT`나 여러 generation glob을 무작정 읽지 않고 **실험에 등록한 파일 목록·generation pin**을 읽는다. 대상은 Python 연구/오프라인 처리이며 Rust entry·PM·회계 kernel을 옮기지 않는다. 현재 venv에는 PyArrow가 있지만 DuckDB/Polars는 없다.

### 5.5 수집: 새 크롤러보다 공식 구조화 원천과 합산 예산

[SEC API](https://www.sec.gov/search-filings/edgar-application-programming-interfaces)의 submissions/companyfacts와 nightly bulk archive는 초기 backfill에 유리하다. 이후 filing별 증분 수집을 연결한다. 최신 companyfacts의 정정값을 과거 시점의 가용 값처럼 사용하면 안 된다. 원 filing·공시/수신 시각·revision을 함께 보존한다.

[OpenDART](https://opendart.fss.or.kr/intro/main.do)의 원문·주요 공시·재무 구조화 데이터를 우선하고, PDF/뉴스는 해석 enrichment로 더한다. [공통 HTTP provider](../../python/stockbot_io/providers/public_http.py)의 수신 영수증·SHA·429/503 backoff와 [source_fetch](../../stockbot/analysis/semantic/source_fetch.py)의 allowlist/redirect/body 제한을 재사용한다.

[SEC fair access](https://www.sec.gov/about/developer-resources)는 사용자 합산 최대 10req/s와 식별 User-Agent를 요구한다. instance마다 8req/s를 지켜도 여러 worker가 합치면 초과할 수 있다. 이미 있는 shared throttle과 OPS의 provider budget을 연결하는 것이 핵심이다. 신규 모델/수집 도구의 선택 enrichment는 P0 안전·보유 보호·HOT·필수 데이터보다 낮은 자원 우선순위를 갖는다.

## 6. 2단계 전략 연구가 바로 이어지려면

기존 조사 결과는 출발점이지 완성된 전략의 수익성 증명은 아니다.

- [10/4 scan 조사](2026-10-04-scan-setups/results-2026-10-04.md)는 서로 겹치는 20일 forward 창과 소수 decision date다. 독립 표본이나 장기 OOS처럼 읽으면 안 된다.
- [10/6 mover baseline](2026-10-06-mover-baseline/README.md)은 큰 종목-세션 모집단에서 28 ANY setup이 약 79%를 포착하지만, UP50_W1 precision은 약 0.87%로 base rate도 약 0.87%다. 후보 수가 많아도 이 결과만으로 예측력이 높다고 할 수 없다. 실제 S04 grade·entry·PM·청산·비용 후 포트폴리오 연구와 구분한다.
- ACC 독립 경로는 대표님의 10/6 결정으로 제외됐다. 과거 ACC factor 자료는 swing 연구 가설로 활용할 수 있지만 퇴역 경로를 새 운영 요구로 복원하지 않는다. [owner 결정](2026-10-05-owner-decisions.md), [보유 기간 폐지 결정](2026-10-06-owner-decision-no-holding-time.md)

연구는 다음 의미 단위를 분리해 비교하되, 최종 평가는 하나의 연결된 패키지에서 해야 한다.

| 연구 단위 | 확인할 질문 | 필요한 대조/증거 |
|---|---|---|
| scan/universe | 같은 유동성·시장·시점에서 후보 선택이 base rate 대비 정보를 더하는가? | 무조건/랜덤·기본 scan, conditional lift, 후보 수·탈락 이유·구간별 안정성 |
| scenario | 어떤 원천/구조/수급 조건을 기다리고 무엇이 무효화인가? | confirmed_at 이후 정보, 만료·무효화·상충 입력, 원 source와 as-of |
| entry | 같은 후보에서 진입 timing이 비용 후 결과를 개선하는가? | entry-off/대안 timing, 미체결·갭·슬리피지·partial, 동일 입력 tape |
| sizing/capital | 동시 후보와 보유 보호에서 위험·예약이 보존되는가? | L3 공유자본·시장별 계좌, 경쟁 후보·섹터 익스포저·drawdown |
| PM/exit | 같은 진입에서 구조 기반 PM이 순분포를 개선하는가? | PM variant, frozen initial R, 보호 청산, 비용·부분체결; 폐지된 시간 청산/고정 TP를 현행 의미로 사용하지 않음 |
| package | 연결한 결과가 다른 기간/국면에서도 재현되는가? | 모든 시도 원장·실패/무거래 포함, DEV/VALIDATION/FINAL_UNTOUCHED, purge/embargo, capsule·same kernel |

단일 승률이나 최고 Sharpe만으로 고르지 않는다. net R 분포·표본/불확실성·최악 구간·거래 수·자본 점유·유동성·체결 모델 민감도를 함께 보고, 최종 holdout을 본 뒤 수정한 버전에는 그 표본을 다시 untouched라고 부르지 않는다. DSR/MinBTL 등은 기존 [S4·MEA-15](../../plan/MEA.md)의 거버넌스 안에서 사용한다.

다수 실험을 반복하며 좋은 backtest만 고르면 과적합 위험이 커진다는 근거는 [Bailey의 저자 FAQ](https://mathinvestor.org/2014/04/faqs-on-backtest-overfitting/)와 [DSR/PBO 저자 논문 목록](https://www.davidhbailey.com/dhbpapers/)이다. 이번에는 FAQ·논문 서지/초록 수준을 확인했으며 두 논문의 전체 수식이나 구현을 새로 검증하지 않았다.

## 7. 실행 권고 순서와 판단

1. **판본·데이터 기준선을 먼저 고정:** 선택 bundle/schema/package/pins와 KR/US required readiness를 확인한다. 여기서 실패하면 같은 원인 위에 연구를 쌓지 않는다.
2. **작은 연구 수직 실행을 완결:** 사전등록→candidate→entry/partial→PM→회계→capsule→독립 restore. 전략 우위의 증명이 아니라 연구 기반의 합성 인수다.
3. **그 원장을 데스크·계측에 연결:** 위험/예약/NAV/거절/현재 서비스 사실과 6개 안전 counter. 관측 가능한 상태에서 병목을 측정·수정한다.
4. **이 기반 위에서 2단계 연구:** 기존 조사 가설을 현재 S04/PM 의미와 공유자본으로 비교하고 패키지·holdout 증거를 만든다.
5. **10/12 PAPER와 실제 shadow 인수를 별도 추적:** PAPER의 모의 서버 계약·설정·운영 승인을 준비하고, PLATFORM-100의 같은 릴리스 120h·fault/restore 인수는 정본대로 채운다.

선택 업그레이드 중 첫 비교 후보는 EG2 text-only 검색과 PyArrow read 경로 개선이다. 둘 다 현재 코드에 연결할 지점이 분명하다. Docling/번역은 실제 자료 형식과 번역 실패 표본이 쌓이면 효과를 판단할 수 있다. 신규 벡터 서버·상시 대형 모델·두 개 이상의 데이터 엔진 일괄 도입은 현재 근거가 부족하다.

## 8. 출처와 선택 이유

외부 출처는 2026-10-08 KST에 Moli로 실제 본문을 확인한 공식 개발 문서·공식 model card·원저자 자료다. 발표 수치와 이 호스트의 실측은 구분했다. 검색 snippet, captcha 페이지, 무관한 논문, 본문을 읽지 못한 페이지는 증거로 쓰지 않았다.

| 출처 | 확인한 사실 | 이 프로젝트에서 사용하는 이유/한계 |
|---|---|---|
| [EG2 발표](https://blog.google/innovation-and-ai/technology/developers-tools/embeddinggemma-2/) | 10/6 공개, text-only 경로와 modality 분리 | 검색의 경량 비교 후보. 모바일 weight 수치를 PC 성능으로 사용하지 않음 |
| [EG2 개발 가이드](https://developers.googleblog.com/en/embeddinggemma-2-the-developer-guide/) | SearchQuery/Document prompt, MRL, text-only config, Sentence Transformers 지원 버전 | 올바른 adapter/차원/정규화의 근거 |
| [EG2 model card](https://ai.google.dev/gemma/docs/embeddinggemma/model_card_2) | 740M 구성, 768d, 8192 context, Apache 2.0 | 배포 크기·chunk·라이선스 검토. 금융 한국어 품질은 별도 |
| [Qwen3 0.6B 공식 card](https://huggingface.co/Qwen/Qwen3-Embedding-0.6B) | 32K context, 1024d, MRL, query instruction | 현행 baseline과 비교. 최신 모델이라는 이유만으로 교체하지 않음 |
| [TranslateGemma 발표](https://blog.google/innovation-and-ai/technology/developers-tools/translategemma/) | 번역 전용 4B/12B/27B, 55개 언어 | embedding과 번역을 구분. 자체 수치/금융 충실도 인수 필요 |
| [Docling](https://docling-project.github.io/docling/) / [document 구조](https://docling-project.github.io/docling/concepts/docling_document/) | 구조·표·읽기 순서·provenance | source span을 보존하는 PDF ingestion 후보 |
| [PP-StructureV3 사용](https://www.paddleocr.ai/latest/en/version3.x/pipeline_usage/PP-StructureV3.html) / [구조 설명](https://www.paddleocr.ai/latest/en/version3.x/algorithm/PP-StructureV3/PP-StructureV3.html) | layout/table/OCR pipeline, Korean 설정 | 어려운 한글 PDF 표본에서만 대안 비교. vendor 장비 성능을 전용하지 않음 |
| [DuckDB Parquet](https://duckdb.org/docs/stable/data/parquet/overview) | projection/filter pushdown | 큰 연구 질의의 IO/메모리 절감 후보 |
| [Polars lazy](https://docs.pola.rs/user-guide/lazy/optimizations/) | predicate/projection 등의 최적화 | feature 계산의 대안. 현재 pandas 병목은 미측정 |
| [LanceDB hybrid](https://docs.lancedb.com/search/hybrid-search) | FTS+vector/RRF와 metadata prefilter | 기존 검색이 커졌을 때 비교. 현 캐시에 당장 필요하지 않음 |
| [SEC API](https://www.sec.gov/search-filings/edgar-application-programming-interfaces) / [fair access](https://www.sec.gov/about/developer-resources) | 공용 구조화 API·bulk archive·합산 10req/s | 증분/초기 적재와 cross-process 요청 예산의 근거 |
| [OpenDART](https://opendart.fss.or.kr/intro/main.do) | 공시 원문·주요 공시·재무정보 API | OCR/LLM보다 먼저 사용할 국내 구조화 원천 |
| [KIS 공식 저장소](https://github.com/koreainvestment/open-trading-api) | prod/paper 구분, 모의 환경 예제, 모의 REST 한도 주의 | PAPER 계약 대조 출발점. 서버 수락·체결·한도 실측은 별도 |
| [과적합 저자 FAQ](https://mathinvestor.org/2014/04/faqs-on-backtest-overfitting/) / [저자 서지](https://www.davidhbailey.com/dhbpapers/) | 반복 탐색의 과적합 위험, DSR/PBO 연구 | 모든 시도 기록·holdout 관리의 이유. 원문 전체 수식 검증은 이번 범위 밖 |

## 9. 실행한 검증, 미확인 범위, 재료 정리

### 9.1 실제 실행

| 검증 | 명령/범위 | 결과와 한계 |
|---|---|---|
| Python | repo `.venv/Scripts/python.exe -m pytest tests/unit/test_semantic_producers.py tests/unit/test_data_completeness.py -q`, 고유 basetemp | 최초 53 PASS + 1 실패(`stockbot_io` source import 경로). 실패 1건만 `python/`을 sys.path에 명시해 재실행 PASS. 합계 54개 계약 성공, 기존 calendar deprecation warning 4개. 실제 LLM/수집 운영 아님 |
| Rust | `cargo test --offline --locked -p stock-runtime --test golden_holdout --test golden_trial --test golden_tape_replay --test golden_soak_acceptance -j 1` | holdout 22 + trial 58 + tape/replay 53 + soak 3 = 136 PASS. workspace 전체·실제 5일 soak·완성 연구 CLI 인수 아님 |
| UI | `vitest run src/lib/data/runtime.test.ts src/lib/data/semantic.test.ts src/lib/data/marketSession.test.ts --maxWorkers=1 --no-file-parallelism` | 3개 파일 35 PASS. 브라우저 픽셀·전체 화면·모바일·운영 성능 인수 아님 |
| 운영 | 조회 GET, 비밀 없는 선택 config/manifest 필드, process 존재, SQLite mode=ro, 완결성/SLA 원 파일 | 현 상태·출처 확인. runner 시작/중지, migration, 모델 기동, broker probe/주문 없음 |

이번 작업으로 전략 수익성, 새 도구의 Windows 정확도/처리율, 최신 배포의 full-session SLA, 실제 crash/reboot/restore, 최신 ReleaseBundle의 PLATFORM-100 green을 확인했다고 주장하지 않는다. 조사한 설치/상태 경로에서는 최신 acceptance 산출물을 확인하지 못했으며, 저장소 전역의 모든 과거 증거가 없다고 주장하지도 않는다.

### 9.2 변경 가능한 운영 근거의 지문

| 읽은 파일 | SHA-256 |
|---|---|
| `C:/stock/deploy/release-bundle-15768042.json` | `E4552F84F8C5ABC4B4050241817A24A2CFDE4D412C66A21B08E2A8E1F7191514` |
| `C:/stock/state/health/sla.json` | `B0800ADAFF4C3134358520C11164FFDCC950FFACA2C12954571E95E8D3ACDE38` |
| `data/learning/data_completeness/KR_2026-10-07.json` | `FD99D6B027193C5D27E10E5F14E78E4DBC9CE08B641DCC98A3DD0593E54EE161` |

HTTP/DB는 살아 있는 시점 관측이고 전역 일관 snapshot은 아니다. 변경 가능한 운영 자료의 당시 원본 전체를 복제하지 않았다. 비밀·계좌번호·env 전문은 보고에 넣지 않았다.

### 9.3 작업 재료

공유 `rust/target`, venv, node_modules를 재사용했다. 별도 build/worktree, 모델 다운로드, 운영 데이터 전체 사본, 상주 helper는 만들지 않았다. 기존 `US` 미추적 항목과 다른 세션의 변경을 보존했다. 이 보고와 기존 OPS의 보고 링크만 작업 트리에 추가하며 commit/push/배포는 하지 않는다.

검증용으로 만든 아래 Temp 두 경로는 절대 대상·소유 이름·파일 수·reparse 0을 확인했다. 같은 PowerShell에서 LiteralPath 삭제를 요청했으나 **자동 승인 검토가 프로세스 생성 전에 `blocked by policy`로 거절**했다. 우회/재시도 없이 보존했다.

- `C:/Users/ddolm/AppData/Local/Temp/stockbot-stage1-audit-20261008-a91f`: 103 files, 734,344B.
- `C:/Users/ddolm/AppData/Local/Temp/stockbot-stage1-audit-20261008-a91f-probe`: 6 files, 9,175B.

총 보존 109 files / 743,519 logical bytes(약 0.71MiB), **실제 회수 0B**. 정리 미완료는 위 정책 거절에 한정하며, 다른 작업자의 임시물이나 기존 빌드 캐시를 삭제 대상으로 삼지 않았다.
