# b3-④ Attended Paper Shakeout Runbook (게이트 0 / B-1-3)

> 첫 라이브(모의계좌) 주문이 나가는 단계. **반드시 대표님이 지켜보는 attended 운영**.
> 마지막 업데이트: 2026-06-02. 코드 기준 커밋: 안전감사 후 MAX_POSITIONS/open_buys 수정 반영분.

## ✅ 확정 실행 카드 (2026-06-05 대표님 승인)
- **실행일시**: 2026-06-08(월) 10:00 KST — **attended**(대표님 관찰 필수). 근거: 개장 변동성(09:00–09:30) 회피 + 오전장 rvol 충분(진입 발화 가능)의 균형점.
- **MAX_POSITIONS**: **2** (env에서 5→2 변경).
- **account-equity**: **라이브 모의계좌 1억 우선**(CLI 5M 무효, §1·§2 참조). 기본 SizerParams로 1트레이드 리스크 100만(1%)·포지션 명목 cap 2천만(20%). 대표님 결정=기본값 수용(모의라 실손0, 안전 아키텍처 검증이 목적).
- **candidate**: 월요일 08:30 launchd 장전 스캔 산출분(전일 후보는 16:00 KST 만료되어 loader가 EXPIRED reject = 정상).
- **점화 전 절차**: ① env `MAX_POSITIONS=2` + `ENABLE_TRADING=true` ② **Codex `/codex-safety` 최종 안전감사**(라이브 점화 전 의무) ③ observe 1회 read-path clean 재확인.
- **사후**: `ENABLE_TRADING=false` 즉시 롤백.

## 0. 목적
`order_loop`을 라이브 indicator(KisIndicatorFeed)로 켜서, KIS **모의투자** 계좌에 실제
주문이 안전하게 나가는지 1일 통제 검증. 안전 아키텍처(이중게이트·합성스톱·naked·MAX_POSITIONS·
kill switch)가 실거래 직전 의도대로 작동함을 증명한다.

## 1. 전제 조건 (실행 전 전부 확인)
- [ ] **장중** (KRX 연속매매 09:00–15:20 KST, 평일). 장외엔 미체결·실시세 없음 = 무의미.
- [ ] `env/trader.paper.env`: `KIS_ENV=paper`, `KIS_BASE_URL=https://openapivts...`(모의), `KIS_ACCOUNT_NO` 모의계좌.
- [ ] **`ENABLE_TRADING=true`로 변경** (현재 false). 이게 주문을 여는 유일 스위치 + `--enable-live-indicators` 둘 다 필요(이중게이트).
- [ ] 모의계좌 잔고/포지션 **초기화 확인**(이전 셰이크아웃 잔여 없게). 보유분 있으면 boot이 재채택 또는 HALT.
- [ ] `MAX_POSITIONS` env에서 **2로 변경**(기본 5; 2026-06-05 확정). ⚠️`MAX_POSITION_SIZE_PCT`/risk_per_trade_pct는 **현재 order_loop이 env-load 안 함**(max_positions만 로드) → `RiskSizer()` 기본값(risk 1%/notional 20%) 사용. 전체 RiskParams env-load는 follow-up.
- [ ] ⚠️**`--account-equity`는 라이브 우선이라 사실상 무효**(2026-06-05 코드 실측, order_loop.py:1706-1709): 매 부팅 `get_balance_and_equity()`가 모의계좌 `tot_evlu_amt`를 소싱해 CLI 값을 덮어씀. **모의계좌 equity=100,000,000 KRW**(KIS 모의 기본자본, read-only 확인). → sizing 기준=1억, 기본 SizerParams로 1트레이드 리스크 100만·포지션 명목 cap 2천만. CLI는 라이브 equity가 None일 때의 fallback일 뿐(생략 가능).
- [ ] **수동 매매 금지**(셰이크아웃 중 같은 모의계좌를 사람이 건드리지 말 것 — stale open-buy intent와 외부보유 충돌 회피, Codex 조건부 HIGH).
- [ ] candidate 파일 존재(`shared/candidates/KR_PREMARKET_<오늘>.json`) — 장전 스캔(launchd 08:30) 산출분. 없으면 진입 후보 0.

## 2. 실행 명령 (timebox 필수)
```bash
cd /Users/ljm/STOCKBOT_V3
ENABLE_TRADING=true 는 env 파일에서 설정(권장) — 아래는 그 상태 가정.
.venv/bin/python -m v3_trader.runtime.order_loop \
    --env-file env/trader.paper.env \
    --enable-live-indicators \
    --max-ticks 20 \
    --interval 5 \
    --account-equity <소액KRW> \
    --log-json
```
- `--max-ticks 20`: **필수**. timebox(약 20×5초≈100초). 생략 시 무한 실행 = 무인 위험.
  ⚠️ supervisor가 crash 시 재시작하면 max-ticks는 "재시작 run당"이라 총 ticks가 늘 수 있음 — 관찰 필수.
- `--enable-live-indicators`: 이게 있어야 rvol/atr가 라이브 → 진입 가능. 없으면 NullIndicatorFeed=구조적 0주문(무의미).

## 3. 관찰 항목 (실행 중)
- `order_boot` 로그: redacted boot 요약(비밀 없음), run_id가 `paper:` stamp.
- 진입: `orders_submitted`, submission action(ENTER_NOW/SMALL), broker ODNO.
- 체결 후: 다음 tick에서 Position이 managed로 빌드 + **합성스톱 무장**(current_stop) 확인.
- `naked_findings` = **항상 비어야** 정상(보유분이 전부 합성스톱 커버). 비지 않으면 즉시 중단.
- MAX_POSITIONS: 동시 보유가 cap 초과 안 하는지(같은 tick 다수 진입 차단 확인).
- MTM: daily_pnl_pct, daily_loss_breached(2% breach 시 추가진입 차단 — auto-flatten은 안 함).
- reconcile_findings: DIVERGED/PRICE_UNAVAILABLE halt 없는지.

## 4. 중단 (abort)
- **kill switch**: `shared/state/kill_switch.json`를 active로 flip → 매 tick 재독 → 신규진입 즉시 차단(EXIT는 계속 허용 = stranded 방지).
- 프로세스 종료: Ctrl-C(KeyboardInterrupt 전파 → supervisor clean stop). max-ticks 도달 시 자동 clean stop(무재시작).

## 5. 롤백 / 사후
- `ENABLE_TRADING=false`로 되돌림(검증 후 즉시).
- 모의계좌 잔여 포지션: 다음 셰이크아웃 전 정리(또는 boot 재채택 확인).
- `shared/state/`(durable position_store)·`reconciliation_log`·`alerts.jsonl` 검토.

## 6. 알려진 한계 (코드 기준, 셰이크아웃엔 attended로 수용)
- **crash-window**: BUY 제출 직후 crash→restart 시, fill이 잔고에 나타나면 open-buy intent로 bot-owned 분류(합성스톱 재무장 또는 naked 표면화). attended라 관찰 가능.
- **stale open-buy intent**: paper엔 working-order 조회가 없어 죽은 intent를 자동 prune 못 함 → **셰이크아웃 중 수동매매 금지**로 회피. prod는 working-order inquiry로 해결(follow-up).
- **daily_loss_limit_pct**: main 경로는 RiskParams 기본(2.0)과 정렬. env 커스텀값은 아직 미로드(전체 RiskParams env-load는 follow-up).
- **launchd 자동화 금지**: 이 셰이크아웃이 통과하기 전엔 order_loop을 launchd로 무인 실행하지 않는다(B-1-4는 그 후, one-shot/timebox 가드 동반).
