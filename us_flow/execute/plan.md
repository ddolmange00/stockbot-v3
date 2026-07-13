# us_flow/execute — U5 구현계약 (미장 라이브 주문 러너)

> 2026-07-13. research.md(§1~§5 계약) 위에 얹는 **러너 통합** 슬라이스 설계 잠금. owner "완전 미러" 선택.
> 미러 기준 = KR `trade/infra/runtime/order_loop.py`(6725줄) 배선 지도(researcher 2026-07-13, file:line).
> ⚠️ order-path = 추정 금지. 이 문서는 **안전 불변식을 spec**으로 잡는다 — 전략 표면은 US v1 최소.

## §1. 스코프 (owner: 완전 미러 · via-negativa)

KR order_loop 6725줄을 복제하지 않는다. **US v1 라이브 실행에 필요한 안전 불변식을 전부 갖춘 얇은 러너**를
짓는다(§7-6 결과물 최소·§7-9 기술근거 판정). 전부 `prod ∧ ENABLE_TRADING ∧ CONFIRM_LIVE` 게이트 뒤 —
오프라인/shadow(env=paper)에선 주문 클라이언트 **구성조차 불가**(발주 0).

**포함(안전 코어 — 비타협)**: boot rehydrate(귀속불가=HALT fail-closed)·per-tick reconcile-decide-submit·
OSM 배선(rt_cd=0=ACK≠FILL)·ccnl 델타 FILL·submit 예외→UNKNOWN(never assume flat)·churn 가드·
현금/BP 원장(§6-6 hard gate)·daily-loss/DD auto-kill(anchor 분모·durable HWM)·kill_switch fail-safe·
F4 cum 정합·phantom entry 하드닝(P-U4-8).
**US v1 최소(기술근거 판정)**: 롱온리·단일 sleeve·resting LIMIT 진입(사다리 legs 를 지정가로 upfront 제출)·
**합성 stop**(시장가 매도 부재 → 러너가 stop 관통 관측 시 LIMIT/LOC 매도)·target = resting LIMIT 매도.
**제외(선제 추가 금지 — 필요 실증 후)**: pyramid 다양성·불타기·프리/애프터 진입·복수 setup reconcile·
websocket 체결통보(REST ccnl 폴링 단독 — §6-2 "이중화"는 통보 채널 미구축이라 v1 은 폴링+boot reconcile
로 대체, 통보 채널은 후속). 이 대체는 정직 표기(README)하고 U6 점화 체크리스트에 귀속.

## §2. 신설 파일 (2개 + F4 최소 가산)

### 2-A. `us_trade/execute/us_cash_ledger.py` (신설 — §6-6 hard gate)
순수 + durable 현금/BP 원장. shadow 의 고정-equity 장부는 fundable 하지 않은 노출을 기록 가능(P-U4-4).
- 상태: `cash_usd`·`positions{symbol:{qty,avg_price}}`(원장 관점 — 러너 포지션과 별개 SSOT 아님, 원장은
  현금·주식가치만)·`day_anchor{date,equity_usd}`·`peak_equity_usd`.
- `on_buy_fill(symbol,qty,price,cost)`: cash -= qty*price + cost (BP 초과 시 fail-loud — 러너가 발주 전
  BP 체크). `on_sell_fill(symbol,qty,price,cost)`: cash += qty*price - cost.
- `equity(mark_fn)`: cash + Σ qty*mark(symbol). daily-loss 분모 = day_anchor.equity(당일 첫 소싱 동결).
- `roll_day(date, equity)`: 새 거래일이면 anchor 재동결. `update_peak(equity)`: HWM 전진(DD 분모).
- 초기 seed = inquire-balance(TTTS3012R output2)·미도달 시 env `US_LIVE_CASH_SEED_USD`(fail-closed 없으면 HALT).
- durable: atomic write_json(crash-only). 스키마 `us_cash_ledger.v1`.

### 2-B. `us_trade/infra/us_order_runner.py` (신설 — 러너)
KR `run_order_loop`+`order_tick`+`boot_rehydrate_or_halt` 미러(US v1 축소).

**부트** `us_boot_rehydrate_or_halt`:
1. `from_settings(settings)` → prod config. 게이트 미충족(paper/enable off/confirm off) = 러너 **refuse**
   (UsKisOrderClient 구성이 이미 fail-closed — 러너 main 이 명시 로그 후 exit≠0).
2. read client(account-capable prod, ccnl/nccs) + UsKisOrderClient(gated).
3. durable state 로드(us_order_runner.json = working_orders·positions·실현손익; 현금원장 = 별도
   us_cash_ledger.json). corrupt=fail-loud.
4. rehydrate: durable working_orders → OSM 재구성(제출·ack 됐던 주문 = ACKNOWLEDGED 로 재등록·cum 복원) →
   broker 진실(nccs 미체결·잔고 holdings) 대조. **v1 보수 정책(라이브 미점화·안전 우선) = 어떤 불일치든
   HALT**(UsOrderLoopHalt·fail-closed): ①broker nccs 에 있는데 durable 미추적 = 유령 → HALT ②broker 보유
   수량 ≠ durable 포지션(심볼별) = 귀속불가 → HALT. 귀속 성공(durable=broker 완전 일치)만 재입양. KR 의
   clamp/recover(부분 소실 재무장·미반영 체결 apply) 자동 회복은 v1 미구현(§6 잔여 — operator triage 로 대체).

**루프** `run_us_order_loop`(persist·kill·auto-kill 소유):
- 매 틱: `read_active(us_kill_path)` 재읽기 → `us_order_tick(kill_active=...)` → breach 반환이면
  `UsKillSwitch(us_kill_path).activate(reason)`(auto_kill 기본 ON) → `state.persist()`+`ledger.persist()`
  (atomic·crash-only) → 로그. persist 는 **틱 밖 루프 소유**(broker 콜 성공 후 durable 반영). US kill 은
  `us_trade/execute/us_kill_switch.py`(KR `trade/risk/kill_switch` 미러 — boundary 상 trade.risk import
  불가라 미러 신설·시맨틱 충실; KR+US 통합 shared 승격은 §6 잔여).

**틱** `us_order_tick`(순서 = KR 미러):
1. **SYNC/reconcile**: fetch_fills(ccnl) → `apply_fills(osm)` → 수용 전이마다 원장 `on_*_fill` + 포지션
   갱신 + journal emit. fetch_open_orders(nccs) → `reconcile_open_orders(osm)` → 불일치 MARK_UNKNOWN.
   **UNKNOWN resolve(F4)**: reconciler 가 FILL 을 **먼저** 델타 반영(cum 진실 소유) 후, 남은 UNKNOWN 을
   ccnl 진실로 `resolve_from_broker`(아래 F4) — cum 정합 보장.
2. **ASSESS**: balance 로 live_equity 소싱 → `ledger.roll_day`/`update_peak` → daily-loss(anchor 분모)·
   DD(HWM) breach 판정. **파일 미접촉**(계산+플래그만·KR 동형) — 실제 kill 은 루프가.
3. **DECIDE+SUBMIT**(kill inactive ∧ ¬osm.blocks_new_entries ∧ ¬breach ∧ BP 충분): 시나리오 등록
   (shadow 동일 `build_us_scenarios`+거버너 cap) → pending leg 별 `churn.allow`+`mark_submitted` →
   `submit_buy`(지정가) → **성공 후에만** ODNO 키로 OSM create+SUBMIT+ACK(rt_cd=0)·durable working_orders
   기록(ODNO 일원화 — 로컬 임시 id/rekey 없음). **submit 예외 → sentinel UNKNOWN(BLOCKING freeze)·operator
   triage**(never assume flat — KR MAJOR-2). ⚠️ **phantom 창(P-U4-8) 정직화**: KIS 는 client-order-id 를
   echo 하지 않아 submit 성공↔ODNO 기록 사이 크래시를 pre-record 로는 못 닫는다. v1 = **boot HALT(ghost/
   포지션 귀속불가 탐지)로 fail-closed** 처리(자동 회복 아님·operator triage). 결정적-id/sidecar intent 맵
   자동회복 = §6 잔여(U6/probe 귀속).
4. **PROTECT/EXIT**: 오픈 포지션 stop 관통(합성)·target 도달 → `submit_sell`(LIMIT/LOC). 청산은 kill·
   breach 로 게이트하지 않음(EXIT-always 불변식). SELL 예외도 UNKNOWN→reconcile.

## §3. F4 cum 정합 (research §4-b 귀속 — OSM 최소 가산)

현재 `UsOrderStateMachine.apply(RESOLVE)` 는 cum_filled_qty 를 재조정 안 함(reconciler 가 FILL 선반영
전제·의도적). 러너 배선 시 **resolve 직전 cum 정합 프로토콜**을 강제한다:
- 규약: UNKNOWN resolve 는 **항상 `apply_fills` 델타 반영 뒤** 호출(cum = 브로커 진실). 러너 tick step-1
  순서가 이를 보장(reconcile FILL → 그 다음 resolve).
- OSM 가산: `resolve_from_broker(order_id, broker_ccld_qty, target_qty)` 헬퍼(선택) — ccnl 누적으로 cum
  정합 후 FILLED/ACKNOWLEDGED 로 RESOLVE. 미지 order_id·overfill = fail-loud. **기존 apply 시그니처 무변경**
  (가산만·KR 안전코어 무접촉).

## §4. 재사용 (KR 순수 모듈 — 미러 아님)

`trade/risk/kill_switch.py`(`KillSwitch`·`read_active` — 시장중립·US 경로만 주입) · `atomic_json` ·
`TradeEvent`/journal(U4 round-trip 실증) · `us_cost_model.realized_net_usd`(원장 net) · `build_us_scenarios`/
거버너(shadow 동일 시나리오 소스) · `market_trading_date("US")`/`UsTradingCalendar`.

## §5. 검증 (order-path 최상 강도)

- pytest 전체 PASS(baseline 10322) + 신규 러너/원장/F4 테스트 · ruff clean · `test_us_layer_boundary`
  (KR 안전코어 무접촉) · **게이트 fail-closed 테스트**(paper env → 러너 refuse·발주 0).
- 검수: safety-auditor(deep-review order-path 렌즈 다보트·narrow-repro) **완료(2026-07-13)** — S2 3건·
  uncertain 1·S3 4건. 결정론적 버그 **S2-1**(broker 에 살아있는 UNKNOWN 조기 CANCELLED→naked)·**S2-2**
  (청산 churn 키 비대칭→재청산 영구 차단)·**S3-1**(세션 중 유령=로그-only) = ✅ **즉시 수정 + pin 테스트 4**.
  나머지(S2-3·S2-4·S3-2/3/4) = §6 점화 게이트 귀속.
- **Grok 모델-독립 교차**(internal_review §8·order-path 예약): 2026-07-13 소환 시도 → **채널 네트워크 장애
  (proxy error)로 미교차**. Grok 은 원래 §5 "라이브 점화 직전 예약"이라 오프라인 슬라이스 비차단 — 점화
  직전 재시도. verdict = `self-reviewed, no cross-model`(Grok 채널 장애·정직 표기).
- 라이브 점화 = owner 게이트 ⑤(ENABLE_TRADING) + 점화 체크리스트 US판(③) + 실계좌 probe P-U5-1~5(④).

## §6. 잔여 위험 귀속 (전부 계획 등재 — 공지-only 금지)

| 위험 | 해소 | 귀속 |
|---|---|---|
| websocket 체결통보 미구축(§6-2 이중화 반쪽) | REST ccnl 폴링+boot reconcile 로 v1 대체·통보 채널 후속 | U6 점화 체크리스트 / us_flow BACKLOG |
| 실계좌 상태전이 미실측(rt_cd=0→ccnl 지연·부분·LOC·rate·EXCD 불일치) | 실계좌 소액 왕복 probe | P-U5-1~5(④·owner 게이트) |
| 단일 레짐 표본 라이브 사이징 | 레짐 코호트+오버레이 | U6(P-U4-5) |
| 합성 stop 갭 슬리피지(limit 매도 미체결 위험) | 갭 관통 시 LOC/aggressive limit·실측 후 튜닝 | U6 / probe P-U5-3 |
| phantom 창 자동회복 부재(submit 성공↔ODNO 기록 사이 크래시 = boot HALT·operator triage) | 결정적-id 또는 sidecar intent 맵(KIS client-id echo 부재로 heuristic) | U6 / probe P-U5-1 |
| boot clamp/recover 자동회복 부재(부분 소실 재무장·미반영 체결 apply = HALT) | KR rehydrate_plan 동형 버킷화 | U6(라이브 안정화 후) |
| KR+US kill_switch 이원(us 미러 신설) | 시장중립 kill 을 trade.shared 로 통합 승격(KR import 갱신) | 별도 shared 승격 슬라이스(§6 일괄) |
| daily-loss anchor = 당일 첫 소싱 동결 → 러너가 손실 후 mid-day 재기동 시 depressed anchor 로 재-anchor(정상 KR 동형이나 blind) | durable anchor 로 재시작 보존(구현됨)·완전 방어는 세션 시작 balance anchor | U6 점화 체크리스트 |
| **S2-3 합성 stop = marketable-limit·미재가격**(급락 시 구 limit 이 새 bid 위 → 미체결 stuck·다음 틱 has_working_sell skip 으로 재평가 안 됨. KR 은 market-sell 보장) | cancel-replace 재가격/escalation(LOC·aggressive) — 라이브 fill 거동 실측 후 설계(오프라인 검증 불가) | **점화 전 필수**(P-U5-3 probe) |
| **S2-4 boot HALT 완전성 = `excd="NASD"=미국전체` 가정 의존**(research §2-C/E verbatim 근거이나 실측 미확정 — 아니면 NYSE/AMEX 유령·보유 누락→naked 미탐지) | KIS OVRS_EXCG_CD 잔고/미체결 의미 실측·필요 시 거래소별 union 조회 | **점화 전 필수**(P-U5-5 probe) |
| S3-2 gross cap notional-only(커미션 제외)→미세 과커밋(~0.25%) | gross cap 에 커미션 포함(BP 게이트는 이미 포함·buying_power 0 바닥이 실방어) | U6(minor) |
| S3-3 ccnl 초과체결 보고→apply_fills overfill fail-loud→틱 크래시(→restart→boot HALT) | fail-loud=의도(불가능 브로커 상태 halt)·크래시→boot 재reconcile 이 fail-closed 백스톱 | U6(극단 edge·수용) |
| S3-4 비-REGULAR phase 청산 제출 시도(장마감 stale quote→REJECT·churn 창 소모) | 주문 접수 가능 phase 로 exit 제출 게이트(EXIT 결정은 always·제출만 open-market) | U6(minor) |
