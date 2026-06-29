# b3-④ Attended Paper Shakeout Runbook (P4 / B-1-3)

> 첫 라이브(모의계좌) 주문이 나가는 단계. **반드시 대표님이 지켜보는 attended 운영**.
> 마지막 업데이트: 2026-06-13. 코드 기준: P4 preflight ⓐⓑⓒ + B-1-4 trading-arm + B-1-6① 캘린더 + auth single-flight 반영분.

## ✅ 월요일(2026-06-15) 통합 attended 세션 플랜 — P4 장중-게이트 전부 한 세션에

> **음성경로 PASS(2026-06-09 화 attended)**: 진입 0건으로 게이트 개방/롤백·라이브 indicator wiring·
> regime 차단·naked []·supervisor clean stop 실증. **양성경로(주문→체결→C3 합성스톱 무장→position
> build) 잔여.** ⚠️**"상승장 전제"는 정정됨(2026-06-12 대표님)**: `REGIME_SOFT_PAPER=true`(paper 전용,
> 이미 설정)가 하락장에서 kospi_trend_ok를 non-blocking으로 만들어 **하락장에도 진입 발화** —
> 양성경로 검증에 시장 방향 불요. 게이트 = 장중 + attended + kill-switch 대기 + preflight뿐.

**한 세션에 처리할 P4 잔여(전부 장중-게이트):**
1. **B-1-3 양성경로**: 주문 제출→체결→C3 합성스톱 같은 틱 무장→managed Position 빌드 실증(§2-3).
2. **L3 probe ①**: 체결 안 될 가격의 resting LIMIT 1건 제출 → 15:30 마감 후 **세션수명 관찰**
   (자동소멸 vs carryover — L3 reaper 설계의 결정 입력). HTS/앱에서도 교차 확인.
3. **L3 probe ②**: 그 미체결 LIMIT이 **paper 잔고/조회에서 보이는지**(working-order 가시성 —
   reconcile confirm_cancel 설계의 결정 입력).
4. **B-1-1**: inquire-daily paper 응답 필드 잔여 probe(장중 실데이터).
5. **B-3-2**: 라이브 루프 → dashboard_state 실데이터 검증(점화 중 dashboard.json 관찰).

- **실행일시**: 2026-06-15(월) **10:00 KST attended**(개장 변동성 09:00–09:30 회피). ⚠️launchd order
  잡이 09:00에 이미 자동 기동함(§7) — attended 수동 실행과 **동시 가동 금지**: 수동 점화 전
  `launchctl bootout gui/$(id -u)/com.stockbot.v3.trader.order` 또는 09:00 런 종료 확인.
- **MAX_POSITIONS=2** / account-equity는 라이브 소싱(모의 1억, CLI는 0 유지=ⓐ) / `--max-ticks 20 --interval 5`.
- **B-1-4 arm**(opt-in): env에 `REQUIRE_TRADING_ARM=true`를 켰다면 `--arm-minutes 480` 동반(미설정=현행).
- **candidate**: 당일 08:30 launchd 장전 스캔 산출분.
- **점화 전 안전감사**(의무): ①`/codex-safety` 최종 홀리스틱(점화 직전) ②observe 1회 read-path clean
  ③`alerts.jsonl`·durable store 잔여 0 확인. (P4 preflight ⓐⓑⓒ·B-1-4·boot-storm auth 수정은 완료 상태)
- **점화 절차**: env `MAX_POSITIONS=2`+`ENABLE_TRADING=true`(이미 true=섀도우 설정) → §2 명령 → §3 관찰
  → 사후: launchd 일일 가동을 계속할 거면 ENABLE_TRADING 유지(섀도우-퍼스트), 아니면 false 롤백.

## 0. 목적
`order_loop`을 라이브 indicator(KisIndicatorFeed)로 켜서, KIS **모의투자** 계좌에 실제
주문이 안전하게 나가는지 1일 통제 검증. 안전 아키텍처(이중게이트·합성스톱·naked·MAX_POSITIONS·
kill switch)가 실거래 직전 의도대로 작동함을 증명한다.

## 1. 전제 조건 (실행 전 전부 확인)
- [ ] **장중** (KRX 연속매매 09:00–15:20 KST, 평일). 장외엔 미체결·실시세 없음 = 무의미.
- [ ] `env/trader.paper.env`: `KIS_ENV=paper`, `KIS_BASE_URL=https://openapivts...`(모의), `KIS_ACCOUNT_NO` 모의계좌.
- [ ] **`ENABLE_TRADING=true`로 변경** (현재 false). 이게 주문을 여는 유일 스위치 + `--enable-live-indicators` 둘 다 필요(이중게이트).
- [ ] **(하락장 데이터 수집 시)** `REGIME_SOFT_PAPER=true` 추가 → `kospi_trend_ok`가 하드 게이트에서 soft로 바뀌어 **하락장에도 진입**(soft_unmet에 기록). ⚠️**paper 전용**: `KIS_ENV!=paper`면 `build_observe_runtime`이 부팅 거부(구조적 백스톱). 상승장 검증만 원하면 이 줄 생략(기존 strict 게이팅).
- [ ] 모의계좌 잔고/포지션 **초기화 확인**(이전 셰이크아웃 잔여 없게). 보유분 있으면 boot이 재채택 또는 HALT.
- [ ] `MAX_POSITIONS` env에서 **2로 변경**(기본 5; 2026-06-05 확정). RiskParams/SizingParams 전체가 env 배선됨(P3-1, `b7e4205`) — 미설정 키는 코드 기본값(risk 1%/notional 20%).
- [ ] ⚠️**`--account-equity`는 라이브 우선이라 사실상 무효**(2026-06-11 코드 재확인, order_loop.py:2046-2049): 매 부팅 `get_balance_and_equity()`(A4로 **3-tuple**=holdings/live_equity/live_cash)가 모의계좌 `tot_evlu_amt`를 소싱→`live_equity is not None`이면 CLI 값을 덮어씀. **모의계좌 equity=100,000,000 KRW**(KIS 모의 기본자본, read-only 확인). → sizing 기준=1억, 기본 SizerParams로 1트레이드 리스크 100만·포지션 명목 cap 2천만. CLI는 라이브 equity가 None일 때의 fallback일 뿐(생략 가능).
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
- **kill switch**: `shared/state/kill_switch.json`에 정확히 `{"active": true}` 기록(atomic write 권장) → 매 tick 재독 → 신규진입 즉시 차단(EXIT는 계속 허용 = stranded 방지). ⚠️ 형식이 손상되거나 non-dict(`[]`·`42`·`true`)여도 이제 **fail-safe ACTIVE**로 처리(`76181f0`) — 잘못 써도 안전 방향이지만 정확 형식 권장.
- 프로세스 종료: Ctrl-C(KeyboardInterrupt 전파 → supervisor clean stop). max-ticks 도달 시 자동 clean stop(무재시작).

## 5. 롤백 / 사후
- `ENABLE_TRADING=false`로 되돌림(검증 후 즉시).
- 모의계좌 잔여 포지션: 다음 셰이크아웃 전 정리(또는 boot 재채택 확인).
- `shared/state/`(durable position_store)·`reconciliation_log`·`alerts.jsonl` 검토.

## 6. 알려진 한계 (코드 기준, 셰이크아웃엔 attended로 수용)
- **crash-window**: BUY 제출 직후 crash→restart 시, fill이 잔고에 나타나면 open-buy intent로 bot-owned 분류(합성스톱 재무장 또는 naked 표면화). attended라 관찰 가능.
- **stale open-buy intent**: paper엔 working-order 조회가 없어 죽은 intent를 자동 prune 못 함 → **셰이크아웃 중 수동매매 금지**로 회피. prod는 working-order inquiry로 해결(follow-up).
- **resting-LIMIT vs stale 게이트**: equity-stale/kill 직전 이미 제출된 resting LIMIT은 체결→build를 게이트가 못 막음(선재 잔여, L3 reaper가 공통 fix — 이번 세션의 probe ①②가 그 설계 입력).

## 7. 운영 주기(cadence) 맵 — B-3-3 문서화 (2026-06-13 기준 실측)

| 프로세스 | 트리거 | 주기 | 비고 |
|---|---|---|---|
| trader.observe | launchd 평일 09:00 | base tick **2s**(`--interval 2`), 적응형 폴(ObserveScheduler, `OBSERVE_CANDIDATE_SNAPSHOTS_PER_TICK=8`; 레거시 `OBSERVE_CALLS_PER_TICK` 폴백). with_depth=True(스냅샷당 2콜=price+호가)→spread_ok 평가 | `--max-runtime-sec 23400`(~15:30 종료). 읽기전용·dashboard.json 생산 |
| trader.order | launchd 평일 09:00 | tick **5s**(`--interval 5`), candidate 폴 예산(P2-2, 12스냅샷/틱) | `--max-runtime-sec 23400`. ENABLE_TRADING+--enable-live-indicators 이중게이트 |
| discord scan(장전) | launchd 평일 08:30 | 1회 | candidate 파일 생산 |
| discord scan(intraday) | launchd 평일 10:00/11:30/13:30/14:45 | 4회 | INTRADAY_HOT 재스캔(CandidateReloader가 trader에 라이브 반영) |
| discord scan(measurement) | launchd 평일 16:10 | 1회 | 측정 universe 누적(거래 무관) |
| EOD verdict | launchd 평일 16:00 | 1회 | reject/tag forward verdict |
| heartbeat 체커 | launchd 주기 | — | running인데 >180s stale → 텔레그램 1회/에피소드 |
| KIS 토큰 | 발급 후 24h−10min | 거래일 1회(09:00 cohort) | single-flight flock+공유캐시(`323d0b2`) — 동시부팅 1-POST |
| KOSPI regime | 거래일 1회 캐시 | — | 거래일-인지 stale 판정(B-1-6① 캘린더, prod quote 키) |
| 거래일 캘린더 | 거래일당 base별 1회 | — | CTCA0903R(prod quote 키 전용, paper=None→fallback) |
