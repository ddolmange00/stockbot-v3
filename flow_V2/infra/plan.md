# Infra — Phase 1 계획

> **소유 SH:** SH-2.1, SH-6. 구현 사실은 [README.md](README.md)를 따른다.

## 목표와 경계

단일 Shadow 런타임을 장기간 무인 운영하면서 mode·boot·PID·heartbeat·데이터 상태를 외부에서
검증하고 bounded recovery를 수행한다.

## ✅ 검증된 기준선

- `trade.infra.runner`가 단일 진입점이며 기본 mode는 Shadow다.
- scan/order/observe orchestration, heartbeat, snapshot export 기반이 존재한다.
- STOCKBOT 전용 외부 watchdog과 전체 품질 게이트는 아직 운영 완료가 아니다.

## 열린 작업

| SH-ID | 작업 | 완료 증거 |
|---|---|---|
| SH-2.1 | KIS limiter·앱키 단일 계약 | boot conflict 테스트 |
| SH-6.1 | active runtime manifest(mode·boot ID·PID·expected loops) | atomic round-trip·stale PID 테스트 |
| SH-6.2 | 외부 watchdog의 hard-death·hang 탐지 | 프로세스 kill 재현 |
| SH-6.3 | bounded restart와 crash-loop breaker | 반복 실패 시 중단 테스트 |
| SH-6.4 | durable alert 후 비동기 전송·retry·dedup | sender failure 테스트 |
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

**영속**: `<partition.log_dir>/availability-YYYY-MM-DD.jsonl`(신규 primitive 0 — `append_dated_jsonl`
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

**선결 3건(개장 후 실배선 전 확정 — 추측 금지)**: ①shadow 계측 대상 루프(order heartbeat가 6월 유령
stamp `pid 20257`라 기본 `--loops order,observe`면 즉시 단절 오염) ②"reconcile 정상" 양성 이벤트 정의
(현재 findings만 sink·무기록=정상↔미실행 구분 불가 = 원칙 D honest-blank 소지) ③shadow HALT alert 채널
(`runner.py:514` 반환값 폐기+alert 미전달 → live 대비 관측 비대칭 동시 해소).

## 완료 조건

프로세스 내부 heartbeat가 아니라 외부 관측으로 생존을 판정하고, 장애 복구가 무한 재시작·중복 작업·
stale 상태 위장을 만들지 않아야 한다. 가용성 비율은 세션표 분모 위에서 증명된 구간만 분자로 세며,
표본 부재를 건강으로 강등하지 않는다.
