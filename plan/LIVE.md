# plan/LIVE — 실거래 게이트 (사다리 80 SHADOW REALISM dry-run `[100]` vs 승격 `[L]`)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 = `PLAN.md`. 설계 원문을 길이 때문에 요약하지 않는다.
> 불변: **실주문 0 은 PLATFORM-100 까지 그대로**. IN-0013 §7 — 수익이 확인된 뒤 코딩을 다시 하지 않도록 LIVE 엔지니어링(dry-run·preflight·would-submit·reconcile·권한 모드·부트 가드)은 100 전에 끝내고, 100 이후에는 성과 표본(LIVE-8)과 대표님 승인·micro-live 사이즈(LIVE-9)만 남긴다. production 전환 = 소스 변경이 아니라 config/approval 이벤트. broker write authority = `stock-execd` 하나(ARCH §2).

## 6. LIVE — 실거래 게이트 (전부 통과 + 대표님 명시 승인 전 실주문 0)

- [ ] LIVE-1 `[100·C]` 발주 TR_ID 현행화(`TTTC0802U` → `TTTC0012U` + `EXCG_ID_DVSN_CD`) KIS 문서 대조 — dry-run 어댑터(`stock-execd` KIS 주문 파싱 = Rust, S8 D)에서 would-submit payload 로 검증, 실전송 0. **Rust would-submit 반영 2026-09-25(855d302a)**: 공식 저장소 `koreainvestment/open-trading-api`@b4e62497 대조 = 매수 `TTTC0012U`·매도 `TTTC0011U`·9 필드(`EXCG_ID_DVSN_CD`=KRX·`SLL_TYPE` 매도 01·`CNDT_PRIC` 빈 값). 잔여 `[U]` = KIS 가 이 본문을 받는지(실전송 필요)·order-cash 의 NXT·`ORD_DVSN` 전체 목록·시장가 가격 0·매도 `SLL_TYPE`(공식 매도 예시는 빈 값) · legacy Python 클라이언트는 옛 요청 유지(H 퇴역 대상).
- [ ] LIVE-2 `[100·C]` 두 장부 명목 현금 이중 계산 → 현금 예약(STR-2 계좌 독립으로 구조 해소 여부 확인) · core 집행기 kill_switch 연동(`runtime.sqlite` `capital_reservations`·`kill_switch`).
- [ ] LIVE-10 `[100·C]` `us_order_runner` open-risk 집계 현재 스톱 기준 → 진입 동결 R 통일 · 일손실/DD 임계는 STR-22 표시화에 맞춤 · US kill 경로 cwd 상대 → 절대화(구 러너는 95 에서 폐기, 요구는 `stock-runtime` MarketId::US 공통 엔진으로 승계).
- [ ] LIVE-3 `[100·C]` 집행 권한 모드 5종(`STRATEGY.md` §14 `REPLAY/SHADOW/LIVE_DRY_RUN/LIMITED_LIVE/PRODUCTION_LIVE`, 코드 = `ExecutionMode`)·쓰기 파티션·부트 가드 계약(현재 live/counterfactual 2종). 운영 게이트(무인 안정성·parity)와 전략 게이트(§11 Tier) 분리 승격.
  - 40 D: `stock-execd` 는 `ExecutionMode ≥ LIMITED_LIVE` 이고 `ENABLE_TRADING ∧ CONFIRM_LIVE_TRADING` 이며 approval 이벤트가 `human.sqlite` 에 durable 로 있을 때만 broker submit 경로 진입(`.claude/rules/security.md` 4중 방어 승계).
  - (IN-0059) preflight 폐쇄: submit 직전 account/session/instrument status·호가단위·min/max·buying power·집중도·stale quote 재검증(전략 판단 재실행 아님), deny 는 reason code 로 Decision Tape · 보호 축소/청산과 신규 위험 게이트 분리 · LIVE_DRY_RUN 은 같은 preflight 를 돌리고 submit 부작용만 차단.
- [ ] LIVE-4 `[100·C]` 실잔고·주문가능현금·미체결·체결·취소 조회 + would-submit 영속 + parity + 수동 체결 Human Ledger 귀속(MEA-13). 조회는 KIS/토스 read-only(권한 격리), would-submit 은 `execution.sqlite` 에 `INTENT→PREFLIGHT` 까지만.
  - (IN-0028) settled cash / buying power / unsettled proceeds 를 별도 필드로 저장, 주문가능현금 truth = broker buying power(provenance 각인) · 환전·결제주기·수수료·미결제 현금이 자본·P&L 을 왜곡하지 않게 `CAPITAL_FLOW_EVENT` 와 분리 기록.
  - (IN-0030) would-submit 관측으로 fill/no-fill·partial ratio·latency calibration dataset 생성(체결 모델 보정 원천).
- [ ] LIVE-11 `[100·C]` 가격·브로커 truth 단절 시 보호 정책(S5 전): 신규 진입 금지 + 브로커측 보호주문 검증(stop-market vs market·갭·장외), 복구 후 PM 복원(ARCH §5-9 Capability degradation: `BROKER_ACCOUNT_TRUTH` unknown → 신규 위험노출 BLOCK, 보호 exit·reconcile 유지).
  - (IN-0060) broker-native stop 사용 시 ownership/idempotency/reconcile 을 원장에, app-managed 보호는 quote stale·망단절 fallback 명시 · 재시작 중 기존 broker 보호주문 중복 제출 금지 · cancel→replacement ack 사이 무보호 duration 계측, budget 초과 = FAIL.
- [ ] LIVE-5 `[100·C]` 부분체결·응답유실·중복응답·재시작·unknown fail-closed 실증 · env 전환 preflight·rollback = E2E 골든 매트릭스(ARCH §9-3) 행: duplicate event/order response · lost ack → UNKNOWN_RECOVERY → reconcile · restart during pending order · kill + resting BUY cancel + protective SELL continuity.
  - (IN-0061) orphan 격리: broker-only = ORPHAN_BROKER_STATE, local-only = MISSING_BROKER_STATE, 임의 전략 귀속 금지(management_owner 없음·보호 우선 정책만) · 귀속은 명시 HumanCommand + evidence 로만 · 해소 전 P&L 을 전략 성과에 합산 금지 · 반복 orphan = execution incident.
- [ ] LIVE-6 `[100·C]` live 관리루프 세션 게이트 전면화(Session Engine KRX·NXT·US, ARCH §2-b).
- [ ] LIVE-7 `[100·C]` 포지션 ↔ `originating_scenario_id/revision` 단일 귀속(`PositionPin`, 10 A 완료) · confirmation/block/invalidation/expiry 분리 fail-closed 검증 · lot 당 `management_owner_strategy` 1(`STRATEGY.md` §3-5).
  - (IN-0078) revision 동시성: 동시 revision 생성은 compare-and-swap 로 하나만 commit · pending entry 가 참조한 revision 이 stale 되면 cancel/재평가 정책 명시(stale revision 주문 0) · invalidated scenario revive 금지, 새 기회는 새 discovery_epoch.
- [ ] LIVE-8 `[L]` 사전 고정 기준 통과: Shadow 표본·국면·net 성과·MDD(Tier 2 = `STRATEGY.md` §11, **realistic/stressed 체결 arm 기준**) · 무인운영 안정성(가용성≥99%·heartbeat 단절 0) · live-dry-run parity. 100 이후 전략 튜닝 단계의 산출물.
  - (IN-0030) realistic arm calibration error 임계 미달 = execution model NOT_READY(전략 alpha 문제 아님) — 승격 판정에서 분리.
- [ ] LIVE-9 `[L]` 점화 직전 safety-auditor + 외부 모델 교차 검수 + 최소 시드·종목당 한도·일손실·DD·동시 포지션 확정 + 대표님 승인(approval 이벤트 = config, 코드 변경 0). S5 실주문 어댑터 활성은 이 시점.
- [ ] LIVE-12 `[100·C]` **Golden Market Matrix**(IN-0016, 80·90): KR KRX/NXT/US 각각 pre-open·opening auction·regular·closing auction·after-hours·closed·holiday·early-close 를 Session Engine fixture 로 고정 · US DST 전환·조기폐장, KR 임시휴장(수능 등) calendar revision fixture · VI/거래정지/상하한 lock/호가 공백에서 신규 주문·cancel·보호 exit 동작 명시 · tick size/price band/lot size/fractional 지원 = adapter capability(미지원 order type/TIF 는 compile/preflight 거부) · MARKET/LIMIT/cancel/replace 의 broker 별 semantics·응답 코드·duplicate retry/idempotency Golden fixture · rate limit/429/timeout 재시도가 중복 주문을 만들지 않음 · open position 의 split/dividend/merger/delist/symbol-change 시 수량·평단·현금·`PositionPin`·성과 원장 동시 보정 · 세금/수수료/TAF/환전 비용 schedule = `effective_from`+source 를 가진 versioned contract. 종결 = market-state × order-path 조합에서 unsupported/unknown 을 정상 거래로 처리 0, broker 문서 ↔ dry-run payload/reconcile 일치.
  - (IN-0024) 주문 식별: cancel/replace 는 `replace_chain_id` 로 predecessor chain 과 함께 기록 · '주문 없음' 응답은 조회 범위·지연·세션 경계 확인 전 재발주 근거 금지 · intent→broker order→ack→fill 식별자 체인과 reconcile 우선순위 고정.
  - (IN-0057) TIF: OrderIntent 에 TIF/expiry 명시(미지원 = preflight reject) · 전략 leg 유효창과 broker DAY/GTC 만료 분리 · 세션 종료·auction 전환의 cancel/reissue 는 결정론 정책, cancel ack 전 replacement 금지 · 휴장·조기폐장 만료시각은 calendar revision 으로.
  - (IN-0058) 오류 분류 = RETRYABLE_TRANSPORT/RATE_LIMIT/PERMANENT_REJECT/AUTH/MARKET_STATE/AMBIGUOUS_SUBMIT — AMBIGUOUS_SUBMIT 은 retry 금지·reconcile→UNKNOWN_RECOVERY 우선, PERMANENT_REJECT 자동 재시도 0, AUTH 실패 = 신규 broker action 차단 + 보호주문 reconcile · raw code 와 normalized category 병존, taxonomy version 을 ReleaseBundle 에.
  - (IN-0064) 보호 exit 가 물리적으로 불가능한 상태(HALT·VI·상하한 lock)는 `FAILED_TO_EXECUTE_PROTECTION` 으로 기록하고 가상 체결 생성 0 · reopen auction 의 stale stop 처리는 Runtime Profile 선언.
  - (IN-0029) 비용 모델: order type(MARKET/LIMIT·maker/taker) 별 model branch + live 실차감 ↔ 모델 비용 정기 reconcile 로 cost model drift 측정.
