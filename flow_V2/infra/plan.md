# Infra — Phase 1 계획

> **소유 SH:** SH-2.1, SH-6. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

단일 Shadow 런타임을 장기간 무인 운영하면서 mode·boot·PID·heartbeat·데이터 상태를 외부에서
검증하고 bounded recovery를 수행한다.

## ✅ 검증된 기준선

- `trade.infra.runner`가 단일 진입점이며 기본 mode는 Shadow다.
- scan/order/observe orchestration, heartbeat, snapshot export 기반이 존재한다.
- STOCKBOT 전용 외부 watchdog은 controlled hard-death 운영 probe까지 완료했다. 전체 품질 게이트와
  장기 안정성 표본은 아직 완료가 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.1 | KIS limiter·앱키 단일 계약 | boot conflict 테스트 |
| SH-6.1 | ✅ active runtime manifest(mode·boot ID·PID·OS 시작시각·expected loops/threads) | atomic round-trip·PID reuse 테스트 통과 |
| SH-6.2 | ✅ 외부 watchdog의 hard-death·hang·scanner HALT 탐지 | 설치본 교체·SIGKILL→71초 새 PID/boot/heartbeat·중복 0 |
| SH-6.3 | ✅ bounded restart와 durable crash-loop breaker | 5회/300초 breaker·새 manifest/OS identity 30초 재검증 |
| SH-6.4 | ✅ durable alert 후 terminal receipt·episode dedup | 복구 incident `ENQUEUED→SENT`·healthy 반복 무증가 |
| SH-6.5 | env/token cache 0600·redaction | 권한·로그 회귀 테스트 |
| SH-6.6 | pytest·ruff·mypy·coverage·문서 링크 게이트 — **KR 경로 AST 경계 홀 봉합(US 쪽 가드의 KR 이식 — 구 §7-2 잔여) 포함** | 현행 source 기준 CI 결과 + 경계 테스트 red→green |

## 가용성 비율 계측 계약 (SH-7.3 지표 6 · 안정성 축, 설계 2026-07-20)

SH-7.3 승격 판정의 "가용성 = (stale≤120s ∧ reconcile 정상 ∧ 주문왕복 한도내) 장중 시간 / 전체
장중 시간 ≥ 99%"의 실계측. **북극성 = 지표가 죽음을 보상하지 않는다.** naive `healthy_ticks/
total_ticks`는 봇이 개장 직후 죽으면 표본이 0이라 비율이 100%로 읽혀 최악의 실패를 **최대 보상**한다.

**분모 먼저(관측파일 아님)**: 확정 KRX 세션표에서 `[actual_open, actual_close)` 초를 만든다. 휴장=
분모 0·rollup 제외 · 반일장=저장된 실제 close(`market_session.py`만으로 15:30 추정 금지 — 반일장
미지원) · 세션표 UNKNOWN=`DENOMINATOR_UNKNOWN`·비율 미생성·PASS 불가. 관측 파일로 분모를 만들면
프로세스 미기동·사망이 다시 보상되므로 금지.

**분자 = 증명된 구간만**: 인접 체크포인트 `rᵢ,rᵢ₊₁`이 (같은 boot_id) ∧ (seq+1) ∧ (wall·monotonic
모두 순증) ∧ (0<Δ≤120s) ∧ (양 endpoint 유효)일 때만 `[rᵢ.at, rᵢ₊₁.at)∩S`를 인정하고, 두 endpoint의
보수적 meet(한쪽이라도 BAD→BAD·그 외 UNKNOWN)이 GOOD인 구간만 available. 나머지(첫 기록 전·마지막
기록 후·다른 boot 사이·Δ>120s·seq 끊김·손상 인접)는 전부 ABSENT=unavailable. rollup=Σavailable/
Σsession(일별 비율 평균 아님).

**tri-state(GOOD 승격 금지가 핵심)**: stale=finite 0≤age≤120 GOOD / >120 BAD / missing·NaN·음수·
future UNKNOWN. reconcile=현재 cycle 완료+blocking/divergence 0 GOOD / mismatch BAD / 미실행·미완료
UNKNOWN. order-rtt=적용주문 telemetry 완전+한도내 GOOD / 초과 BAD / 손상·누락 UNKNOWN. **shadow
무주문 order-rtt**=검증된 attempt=0∧outstanding=0∧telemetry_complete일 때만 N/A-중립(중립원소),
telemetry 부재는 UNKNOWN(가짜 100% 금지). "가용성 99%"와 "주문경로 검증됨"은 별 주장 — rtt_applicable_
seconds 별도 표시.

**구현 상태(2026-07-21)**: `runtime/availability.py`에 명시적 실제 세션 분모와 same-boot·seq+1·
wall+monotonic 순증·bounded-gap 구간 rollup을 구현했다. observe가 stale timestamp, reconcile 완료시각+
blocking/divergence, 검증된 무주문 telemetry를 `<partition.log_dir>`에 영속하고 rollup은 저장된 derived
state를 불신해 raw에서 재계산한다. `ShadowPerfReader`→`promotion_report`도 배선 완료. 세션 권위 파일은
`complete=true`, coverage start/end, coverage 내 모든 날짜의 session/closed 분류, 실제 open/close가 모두
있어야 하며 부재·부분범위·불완전·손상·체크포인트 부재는 INSUFFICIENT다. `write_availability_session.py`가
KIS CTCA0903R 개장일과 operator-confirmed KRX 시간/예외 override를 결합한다. 2026-06-30..07-22 authority는
KRX 규정+KIS 실측으로 생성 완료. **운영 잔여**는 새 코드 재기동, 개장 checkpoint 간격 p95/p99 기반 gap
임계 확정이다.

**영속 목표**: `<partition.log_dir>/availability-YYYY-MM-DD.jsonl`(신규 primitive 0 — `append_dated_jsonl`
+ deny_ledger 스키마 관례). 30s monotonic 주기 + 상태전이 즉시(매 tick 아님·정상 6.5h≈780행). writer=
observe 단일 프로세스(JSONL append 원자성 없음). 실런타임 계산기는 저장 `derived_state` 불신하고
`inputs`에서 재계산. heartbeat JSON은 hang/death 진단용이지 다일 rollup 원장 아님(덮어쓰기·음수 age를
fresh 취급 → 재사용 금지).

**⚠️ 120s 연속성 임계는 미검증 가정 — 실측 후 확정(2026-07-20 추가)**: 위 "Δ≤120s" 는 30s 체크포인트
주기를 전제로 한 값인데, 이 루프의 **실측 틱은 수십 초~수 분**이다(`heartbeat.py:45-53` — 순차 KIS
폴이 N·C 에 선형이라 정상 틱이 checker 180s 임계를 넘겨 오탐을 냈고, 그래서 틱 내부 30s pulse 를
도입한 이력). 즉 체크포인트를 "틱 완료 시"에 찍으면 정상 틱조차 Δ>120s 가 되어 **건강한 시간이
ABSENT 로 깎이는 반대 방향 오류**가 난다. → ①체크포인트는 틱 완료가 아니라 **progress pulse 와 같은
지점**(틱 내부 30s 스로틀)에 실어야 하고 ②120s 는 개장 후 **실측 체크포인트 간격 분포(p95/p99)를
보고 확정**한다. 이것이 이 축을 개장 전에 배선하지 않은 방법론적 이유이기도 하다 — 실 틱 분포를
모르는 상태에서 임계를 박으면 게이트가 정상을 장애로 읽는다(§G 측정 환경 ≠ 실제 로직).

**선결 3건 운영 종결(2026-07-21)**: ①shadow 계측 대상은 counterfactual observe 파티션으로 고정
②reconcile cycle 완료시각과 blocking/divergence 0을 양성 증거로 기록 ③runner가 Shadow supervisor HALT를
영속하고 alert/terminal receipt로 전달. 새 boot는 이전 boot의 availability input을 거부해 첫 reconcile
전 UNKNOWN, 현재 boot reconcile 완료 후만 GOOD으로 승격한다. 잔여는 정규 개장 전체 구간 간격 분포다.

## SH-9.4 — tech-debt 위생 툴 게이트 (S7 청산 · 큐 = `../PLAN.md` SH-9)

- **배선 완료(2026-07-26)**: deep-review `audit` focus 렌즈(differential·variant_analysis·fp_check·
  consumer_wiring·inert_claim)로 위생 감사의 **무의존 부분**을 집행. `.claude/workflows/deep-review.js`.
- **잔여(owner 승인 게이트)**: 툴 기반 인벤토리 = `vulture`(dead-code)·`pip-audit`(의존 취약)·
  `madge`(순환의존). **의존성 설치는 명시 승인 없이 금지**(`.claude/rules/security.md`) — 승인 시
  `scripts/`에 S7 청산 게이트로 배선하고 "dead code 0" 를 선언이 아닌 툴 산출로 집행. aibrain
  `ksimback/tech-debt-skill`(무라이선스 → 레시피만, 코드 재사용 금지).

## P3-C — 토스 조회 데스크 로드 (2026-08-14 설계, 2026-08-14 배선)

상위 큐: [`../PLAN.md`](../PLAN.md) P3-C. 기존 P3-B GET-only holdings 클라이언트를 확장한다.
자동매매·실주문·대시보드 키 주입이 아니다.

### 문제

대표님은 앱을 켤 때 토스 보유가 보이고, 매매 기록과 기간별 수익률·성장·성향 분석을 원한다.
현재는 holdings one-shot과 `[7] 내 계좌` 껍데기만 있다. `stock_desk.py --ensure`는 토스를 부르지
않는다. 공식 명세 1.2.14에는 주·월·년 NAV API가 없다.

### 성공 조건

1. 앱 기동 후 키와 허용 IP가 있으면 `MANUAL_EXTERNAL` lane에 실보유가 뜬다. 없으면 `NOT_WIRED`.
2. 체결된 주문(FILLED·부분체결)이 로컬 원장에 남고 화면에서 날짜순으로 읽힌다.
3. 일 손익은 holdings `dailyProfitLoss`를 쓰고, 주·월·년은 로컬 표본 구간만 계산한다.
4. 주문 POST/DELETE 호출 0. 대시보드 프로세스에 토스 시크릿 0.
5. “왜 샀는지”는 토스가 아니라 데스크 분석·논지·[M] 주석 조인이다. 없으면 UNKNOWN.

### 금지

- `POST /api/v1/orders` · modify · cancel · conditional-orders 전부
- 대시보드/워커에 토스 OAuth 주입
- 입출금을 0으로 채운 가짜 자산곡선
- 시장 테이프 `GET /api/v1/trades`를 내 체결로 표시
- 섀도우 book과 토스 체결을 한 원장에 합산

### 선택지

| 안 | 내용 | 장점 | 단점 |
|---|---|---|---|
| A | 기동 1회 only | 단순 | 장중 토스 매수가 안 보임(대표님 기각) |
| B | 기동 + 최신화 버튼 + 장중 폴러(격리 프로세스) | 키 경계 유지, 장중 감지 | 토스 프로세스 하나 추가 |
| C | 대시보드가 직접 토스 호출 | 구현 짧음 | 키리스 표면 파괴 |

권장: **B**. launchd 상주는 아직 아님. 폴러는 데스크와 수명을 같이 한다.

### C1~C4 작업계약

- **C1** `scripts/sync_toss_positions.py`를 `--ensure` 직후 한 번. 실패는 receipt만. 이어서
  `refresh_stock_desk.py` credential-free 재투영. env 부재는 정상 `NOT_WIRED`.
  화면 현재가·손익은 KIS `quote_poll`이 토스 보유 심볼을 HOLDING으로 폴한 값. 토스 90초는
  수량·평단·현금. `[7] 보유 맞추기`는 수량 동기화.
- **C2** allowlist에 `GET /orders`, `GET /orders/{id}`, `GET /buying-power`만 추가.
  CLOSED는 100건 cursor로 걷고 주문 id 단위 멱등 저장. 화면은 보유 테이블 + 현금 + 체결 목록.
- **C3** 성공 sync마다 일별 요약 표본(`totalPurchaseAmount`·`marketValue`·`profitLoss`·
  `dailyProfitLoss`·`cashBuyingPower`). 성장 곡선은 표본 점. 주/월/년 창은 표본이 그 창을
  덮을 때만 숫자, 아니면 `INSUFFICIENT`.
- **C4** 첫 SWING 연구점수를 매수 영수증에 동결하고, 이후 분석은 현재 점수로만 병기.
  분석/논지가 첫 관측 이전이면 `PLANNED`, 장중 급변은 근거 없이 `IMPULSIVE`로 쓰지 않고
  `UNKNOWN`. 물타기는 INCREASED. LLM은 그 영수증을 문장으로만.

### 완료 조건

프로세스 내부 heartbeat가 아니라 외부 관측으로 생존을 판정하고, 장애 복구가 무한 재시작·중복 작업·
stale 상태 위장을 만들지 않아야 한다. 가용성 비율은 세션표 분모 위에서 증명된 구간만 분자로 세며,
표본 부재를 건강으로 강등하지 않는다.
