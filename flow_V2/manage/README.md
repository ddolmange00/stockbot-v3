# manage 계층 — 포지션 관리 엔진 사전 (작동원리 한눈에 보기)

> **이 파일 = "진입 후 포지션을 어떤 원리로 관리하나"의 단일 SSOT.** 상위 인덱스 = [../README.md](../README.md).
> manage 는 **체결된 포지션을 한 틱씩 받아 → 보호 스톱·부분익절·트레일·피라미딩·선제/종가/악재 청산·time-stop
> 을 판정**한다. 전 판정은 **순수 decider**(mutation·broker·feed 무접촉) — 루프가 결과를 집행하고 다음 Position 을
> 재구성하므로 모든 규칙이 feed/broker 없이 단위 테스트된다. red line = **롱 스톱은 올리기만**(raise-only, 손실
> 회피용 확대 절대 금지)이며 이 불변식은 코드에서 정확히 한 지점([stop_manager.py:21](../../trade/manage/stop_manager.py))을
> 통과한다. 코드에 흩어진 docstring 을 한 장으로 통합했다(원문 = 각 행의 `file:line`).
> 갱신 규칙: 관리 규칙/파라미터를 추가·변경하면 그 커밋에서 이 표의 해당 행도 갱신한다(코드가 SSOT·이 문서는 미러).
> 재설계 근거 = ../07_S5_manage_learn/result.md · ../10_alpha_loop/plan.md (C2 chandelier live 파리티) · memory `feedback-pro-trader-dynamic-20260707`.
> **▶ 다음 판(업그레이드 설계) = [plan.md](plan.md)** — 거래량-인지 동적 관리 + 2차진입(휩쏘 판별). 국장 shadow 7건 실측 + 3트랙 자료조사 종합(2026-07-13). 구현 완료분은 이 README 로 흡수·plan 항목 `[x]` 마감.

**규모(실측 2026-07-12): `trade/manage/` 하위 Python 파일 총 12개**(순수 스톱/익절/time 판정 3 · 조율·모델 2 ·
동적 청산 판정 4 · 영속·정체성 2 · 패키지 마커 1). `__init__.py` 는 `PositionManager`·모델·`RiskSizer` re-export 마커.

## 0. 전체 관리 흐름 (진입 후 → 청산)

```
  체결(진입) ──▶ Position(불변 스냅샷·per_share_risk = entry − initial_stop·atr_at_entry/target_at_entry 동결)
                      │
                      │ 매 폴 틱: PositionManager.manage(position, ctx) — 순수 decider, 분기 우선순위 고정(원칙 H)
                      ▼
  ┌─────────────────── position_manager 분기 사다리 (높은 우선순위부터) ───────────────────┐
  │ 1. EXITED                         → HOLD (멱등)                                         │
  │ 2. ¬data_ok ∨ 비유한 price         → HOLD (나쁜 틱에 행동 안 함·상태 불변)                 │
  │ 3. price ≤ current_stop           → FULL_EXIT  (보호 스톱 — 라이브 최상위)                │
  │ 3.4 MFE≥giveback_arm ∧ 반납≥frac   → FULL_EXIT  (M-3 이익보호 giveback)                   │
  │ 3.45 risk_cut(기본 OFF)            → PARTIAL_EXIT (M-9 선제 리스크 축소)                   │
  │ 3.5 INITIAL_RISK ∧ price<TP1 ∧ MFE≥arm → TRAIL   (R2-c pre-TP1 breakeven arm)            │
  │ 4. INITIAL_RISK ∧ price≥TP1        → PARTIAL_EXIT tp1 + 스톱 → breakeven                  │
  │ 5. TP1_LOCKED   ∧ price≥TP2        → PARTIAL_EXIT tp2 + 트레일 개시 → RUNNER               │
  │ 6. RUNNER ∧ 트레일이 스톱을 올림    → TRAIL  (M-2 max(fixed-R, chandelier))                │
  │ 6.5 신고가 ∧ MFE≥pyramid_arm ∧ count<max → ADD (M-4 불타기·총-1R 고정)                     │
  │ 7. 그 외                           → HOLD, 또는 (bars_held 배선 ∧ dead-money) FULL_EXIT time_stop │
  └────────────────────────────────────────────────────────────────────────────────────────┘
                      │
                      │ book-level 시각/이벤트 sweep (position_manager 사다리 밖·shadow_lifecycle seam 소비)
                      ▼
  선제손절(구조이탈+rvol) · 종가확정 이탈(15:20~) · 악재공시 즉시청산(DART) · 단타 EOD 하드컷(15:19)
                      │
                      ▼
  청산 ──▶ 재시작 안전: position_store 가 open Position·open-BUY intent·사다리/피라미드 마커를 원자 영속
           → boot reconcile 로 합성 스톱 재무장(fail-CLOSED — 보유분 절대 조용히 방치 안 함)
```

- **모든 판정 = 순수·SHADOW-우선**: manage 모듈은 broker/order_loop 를 절대 만지지 않는다. 판정은 기록(counterfactual)
  되고, 집행(SELL/BUY leg)은 shadow_lifecycle·order_loop 이 담당(seam 분리). live 는 shadow 와 **같은
  `PositionManager`** 를 재사용하므로 양 경로가 하나의 판정을 공유([position_manager.py:80](../../trade/manage/position_manager.py)).
- **분기 우선순위는 load-bearing**(원칙 H): 스톱·giveback·TP·트레일이 항상 피라미딩·time-stop 을 선점한다(청산 사유가
  있으면 절대 add 안 함). 한 틱에 사다리 한 칸(TP1·TP2 를 동시에 넘는 갭도 TP1 먼저·TP2 다음 틱).
- **선제/종가/악재/EOD 청산(§1-C)은 position_manager 분기 밖의 별도 book sweep**이다 — 시각·이벤트 게이트라 틱-decider
  가 아니라 shadow book 이 폴 시점에 호출. 전부 tri-state honest(데이터 없음 → 절대 발동 안 함).

---

## 1. 파일별 원리 (12파일)

### A. 순수 스톱·익절·time 판정 (수식 SSOT — feed/IO 0) (3파일)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **stop_manager** | raise-only 불변식의 **유일한 집(single home)** — 모든 스톱 변경이 `raise_only(cur, cand)=max(cur, cand)` 를 통과(하락 구조적 불가·감사 가능). `trail_stop`=RUNNER 트레일 `max(fixed-R, high_water−chandelier_mult×atr_entry)` 후 raise-only 클램프(chandelier 항은 fixed-R 보다 항상 같거나 타이트·monotone-up 자동). `arm_breakeven_stop`=pre-TP1 MFE≥arm 시 스톱 상향(전손실 구멍 차단). `pyramid_new_stop`=추가 leg 후 `new_avg−총1R/new_qty`(총손실 ≤ 최초 1R 유지) | Chandelier Exit StockCharts 22/3 표준·research/03 E2 §5-2(트레일 return-to-risk 이견 정직표기 → prior·shadow 조정)·E3 §2-2(피라미딩 총-1R 검증식) | [stop_manager.py:21](../../trade/manage/stop_manager.py) |
| **take_profit_manager** | TP 사다리 순수 수식. `tp_target`=entry+k×R. `tp1_target_price`=T-2 앵커: `anchor="r_multiple"`(기본·byte-불변) 또는 `"structure_target"`→ `min(entry+tp1_r×R, target_at_entry)`(진입 위 구조 목표가 더 가까우면 거기서 익절·항상 R 목표보다 같거나 빠름=보수). `scale_out_qty`=floor(open×fraction)(0주면 caller 홀드·서브-1주 주문 없음) | research/03 E2 §3-1(구조 target 1순위)/§3-4(구조 target 을 R 로 검증) | [take_profit_manager.py:12](../../trade/manage/take_profit_manager.py) |
| **time_stop** | dead-money(죽은 돈) time-stop 순수 decider. INITIAL_RISK 로 stall_bars(기본 5봉) 넘게 머물렀고 MFE 가 min_mfe_r(기본 0.5R) 미달(=한 번도 안 움직임)일 때만 TIME_EXIT — **MFE 게이트가 winner 보호**(움직인 포지션은 어느 분기에서도 HOLD). 계약 위반(non-enum state·음수 bars/MFE)=fail-loud, 데이터 부재=HOLD | Lopez de Prado triple-barrier 수직(시간) 배리어의 라이브 조건부판(순수 calendar cut 은 의도적 미구현=승자 절단 회피)·research flow/09 time_stop_methodology | [time_stop.py:123](../../trade/manage/time_stop.py) |

### B. 조율·데이터 모델 (2파일)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **position_manager** | `(Position 스냅샷 + 한 틱)` → `ManageResult` 매핑 순수 decider(EntryDecider 와 동일 계약·무mutation). 분기 우선순위 1~7(§0 사다리)을 고정 순서로 평가. `_params_for`=전략별 관리 오버라이드(`strategy_id`→`StrategySpec.manage`·미배선=글로벌 기본 byte-identical). shadow·live 가 이 한 인스턴스를 공유 | architecture.md 포지션 관리 원칙·원칙 H(경우의 수 선행 분류·분기 테이블) | [position_manager.py:88](../../trade/manage/position_manager.py) |
| **models** | 상태·틱입력·판정 dataclass. `PositionState`(INITIAL_RISK→TP1_LOCKED→RUNNER→EXITED)·`PositionAction`(HOLD/PARTIAL_EXIT/FULL_EXIT/TIGHTEN_SL/TRAIL/ADD). `ManageParams`=전 관리 노브(env·prior·`__post_init__` fail-loud: arm_r<tp1_r 등 상호 불변식). `chandelier_mult=3.0`·`Position`=불변 스냅샷(계약 `per_share_risk==entry−initial_stop`·`high_water≥entry` 강제·C2 앵커 필드) | reasoned prior(V2 미검증·env 튜닝)·감사 MAJOR 2026-05-29(DANGER 상태 흡수트랩 제거→per-tick HOLD) | [models.py:65](../../trade/manage/models.py) |

### C. 동적 청산 판정 (전문 트레이더 관리 — book sweep·순수) (4파일)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **anticipatory_exit** | 선제 손절(D1): 구조(지지) 레벨을 확정 이탈하면 실제 스톱(레벨−버퍼) 도달 前 미리 청산. **2 core gate AND**: ①지속 이탈(연속 confirm_polls 관측<구조레벨·틱꼬리/stop-hunt 거부) ②rvol≥min(무거래량 표류 제외). oscillation 은 gating 아닌 측정만 | [[feedback-dynamic-entry-exit-20260703]] "무조건 닿을 하락이면 손절"·research S0D-01(조기청산 승자절단 반대증거→2게이트로 whipsaw 거부) | [anticipatory_exit.py:69](../../trade/manage/anticipatory_exit.py) |
| **close_confirm_break** | 종가확정 이탈(M-8): 구조 레벨의 **최종** 이탈을 세션 마감 확정가로 판정(장중 순간 이탈 VI·stop-hunt 배제). 마감 윈도우(prior 15:20~) 이후 마지막 관측가를 종가 근사로 사용. 이탈식은 `limit_reaper.decide_support_lost` 재사용(단일소스·이원화 0). anticipatory(D1)와 병행(replacement 아님) | research/03 E4 §3-④/§6("종가 확인>장중 터치" consensus 강)·조사 A(prior-close producer 부재=관측가 근사 정직표기) | [close_confirm_break.py:79](../../trade/manage/close_confirm_break.py) |
| **news_invalidation** | 보유 종목 악재 공시 즉시청산(M-6): 보유 중 DART 신규 공시가 즉시청산 자격 카테고리(감사거절·횡령·상폐·부도·거래정지·감자·유증) 매칭 시 스톱 도달 대기 없이 전량 청산. 기존 `dart_disclosure.classify_disclosure` 분류 재사용(새 어휘 발명 금지·원칙 A). Naver velocity 는 오탐 위험으로 트리거 제외(관측 라벨만). `NewsDisclosureMonitor`=폴 간격 게이트+fail-soft | 대표님 "포지션 관리 중 뉴스 계속 체크"·research/03 E4 §3-①(한국시장 특화 즉시청산 공시)·tri-state honest(데이터 없음→절대 미발동) | [news_invalidation.py:89](../../trade/manage/news_invalidation.py) |
| **eod_flatten** | 단타 EOD 하드컷(S01-Q2): 단타(intraday) 전략은 오버나이트로 안 넘기고 연속체결 종료 직전(prior 15:19) 강제청산. 대상 전략 구분=`StrategySpec.eod_flatten`. 순수 시각 판정(날짜/휴장 게이트는 호출부) | research S01-01 Q3(KAIS 2022: 마감 동시호가 15:20~30 반전·체결 없이 주문만→15:19 연속유동성 내 청산) | [eod_flatten.py:44](../../trade/manage/eod_flatten.py) |

### D. 영속·정체성 (2파일)

| 파일 | 뭘 하나 (원리) | 자료조사 근거 | file:line |
|---|---|---|---|
| **position_store** | durable RuntimeState + boot-rehydrate. 합성 스톱(KIS 모의는 broker-resident 스톱 없음)은 프로세스와 함께 죽으므로 **재시작이 보호를 재무장**해야 한다 → open Position·operator declared-external·open-BUY intent·피라미드/사다리 leg2 마커를 원자 영속하고 boot 에서 라이브 잔고와 reconcile(**fail-CLOSED**: 보유분 절대 조용히 무시 안 함·손상 store=cold boot 아닌 halt). **C2**: `atr_at_entry`·`target_at_entry` 직렬화([:113](../../trade/manage/position_store.py))·역직렬화([:142](../../trade/manage/position_store.py)·구파일 None 하위호환) — 미영속 시 재시작에 chandelier/구조앵커 파리티 침묵 소실 방지 | KIS 모의 broker-stop 부재 5-way 검증(memory project-b3-3-design-blockers)·C2 safety-audit FIX-FIRST(미영속 적발→roundtrip 테스트) | [position_store.py:88](../../trade/manage/position_store.py) |
| **keys** | 포지션 정체성 = `(symbol, strategy_id)` 복합키 중립 primitive. shadow book 과 live order loop 이 **같은 키 규약**을 쓰되 live 가 shadow 모듈을 import 안 하도록(단방향 의존·프로세스 경계) 경량 승격. 거동 byte-identical(오늘은 symbol 당 1 setup=1:1). 구분자 '\|' 는 KR/US 종목코드·strategy_id 어디에도 없어 무충돌 | S5 F2(공존 배관 substrate·shadow ③-a byte-identical 이동) | [keys.py:19](../../trade/manage/keys.py) |

### E. 패키지 마커 (1파일)

| 파일 | 뭘 하나 (원리) | file:line |
|---|---|---|
| **\_\_init\_\_** | `PositionManager`·관리 모델(`Position`/`ManageParams`/`ManageContext`/`ManageResult`/`PositionAction`/`PositionState`/`PositionError`)·`RiskSizer`(risk 계층) re-export | [\_\_init\_\_.py:1](../../trade/manage/__init__.py) |

---

## 2. 관리 원칙 7조 + 불변식 (architecture.md "포지션 관리 원칙" — owner 2026-07-07 정정 반영)

| # | 원칙 | 코드 집행 지점 |
|---|---|---|
| 1 | 진입 후 **손실 회피 목적 SL 확대 절대 금지** (불변식) | `raise_only`=max 뿐([stop_manager.py:21](../../trade/manage/stop_manager.py))·`Position.__post_init__` current_stop<initial_stop=raise `PositionError`([models.py:305](../../trade/manage/models.py)) |
| 2 | 롱 기준 **SL 은 올릴 수만** 있음 (불변식) | 전 스톱 변경이 `raise_only` 통과(trail·breakeven·pyramid·arm 전부) |
| 3 | SL 폭 넓어지면 **수량 줄임**(1R 리스크 예산 고정) | 피라미딩 총-1R 고정 스톱([stop_manager.py:126](../../trade/manage/stop_manager.py))·M-9 부분 손절([position_manager.py:158](../../trade/manage/position_manager.py)) |
| 4 | 물타기 = **계획된 사다리(사전 2차 진입)만** 허용·충동 물타기 금지·anti-martingale 불변 | 손실 red 포지션 ADD 불가(§0 분기 6.5=신고가 winner 한정·MFE≥pyramid_arm)·add_qty=직전 leg×ratio(ratio∈(0,1)=축소·[models.py:110](../../trade/manage/models.py)) |
| 5 | 불타기(수익 중 증량) 허용 — 계획·리스크 예산 내 | M-4 피라미딩 add-to-winner([position_manager.py:294](../../trade/manage/position_manager.py)·decider 는 제안만·집행은 shadow lifecycle·live no-op) |
| 6 | 손절 기준 = **차트 구조 기반 사전 계획 + 보유 중 동적 수정**(선제 손절·2차 앞당김·SL 내리기 불가) | 구조 스톱 `structure_lo` 동결([models.py:250](../../trade/manage/models.py))·선제손절([anticipatory_exit.py:69](../../trade/manage/anticipatory_exit.py))·종가확정([close_confirm_break.py:79](../../trade/manage/close_confirm_break.py)) |
| 7 | **손실 단타→스윙 전환 금지** · 수익 단타 잔량만 EXTEND/PROMOTE_TO_SWING 가능 | 단타 EOD 하드컷([eod_flatten.py:44](../../trade/manage/eod_flatten.py)·`StrategySpec.eod_flatten` 대상 구분) |

**추가 불변식**: `per_share_risk == entry_price − initial_stop`(체결가로 Position 재구성 강제·pre-fill R 복사=fail-loud
[models.py:297](../../trade/manage/models.py)) · `high_water_price ≥ entry_price`(손상 영속 상태 boot fail-loud
[models.py:310](../../trade/manage/models.py)) · TP 사다리 한 틱 한 칸 · 나쁜 틱(¬data_ok)에 상태 불변(DANGER 흡수트랩
미영속) · time-stop 은 최하위 우선순위(청산 사유 있으면 미발동).

---

## 3. 잔여·미해결 (평일 게이트·후속 트랙 귀속 — alpha_loop plan.md §잔여 승계)

| # | 잔여 | 해소 메커니즘 | 귀속 |
|---|---|---|---|
| 1 | **관리 파라미터 대부분 미검증 prior** — ManageParams 전 노브(tp1_r·chandelier_mult 3.0·giveback·arm·pyramid·time-stop 임계)는 문헌 근거 있으나 KR 실측 전 | shadow cohort net-R forward 로 조정(원칙 G prior-first·auto-tune 금지) | shadow 루프 |
| 2 | **crash-window 앵커 폴백** — C2 atr_at_entry/target_at_entry 는 Position·position_store 에 영속되나 `OpenBuyIntent`(체결 관측 前 크래시)에는 미탑재 → 재무장 시 안전 방향 폴백(chandelier 미평가) | OpenBuyIntent 형제 필드 추가(C2 동일 패턴 1줄) | 후속 슬라이스 |
| 3 | **risk_cut_done 미영속** — M-9 1회-한정 플래그가 position_store 직렬화에 부재(pre-existing 형제)·재시작 시 축소 leg 반복 가능(risk_cut 기본 OFF 라 라이브 무해) | position_store 형제 필드 추가(C2 동일 패턴) | 후속 슬라이스 |
| 4 | **종가확정 관측가 근사** — 스윙 보유 "일봉 종가" 를 다음 거래일 prior-close 로 얻는 소비자 부재 → 마감 윈도우(15:20~) 마지막 관측가로 근사 | 웹소켓/일봉 소급 producer 배선 후 정밀화 | 후속 트랙 |
| 5 | **트레일 tier 분기 부재** — chandelier_mult 를 코스닥 소형주 상향(5x)하려면 market_cap tier 축 필요하나 Position 에 부재 → 일괄 3.0 시작 | shadow 데이터 후 tier 축 추가 조정(새 축 발명 금지) | shadow 루프 |
| 6 | **shadow↔live 관리 tick 오케스트레이션 이원** — 결정핵(PositionManager)은 공유 확인·오케스트레이션은 이원 | 드리프트 가드 pin 테스트 + 완전 수렴 별도 트랙 | S6+/별도 |
| 7 | **live 잔차 캘리브 미실측** — 관리 파라미터의 실주문 IS 잔차 | 소액 실주문 = **owner 승인 게이트**(그 전 환류 닫기 금지) | owner |

> C2 Grok 교차(모델-독립)는 **점화 직전 예약**(raise-only 가 구조 자명·비용 규율·safety-auditor 의견 채택) —
> alpha_loop plan.md §잔여 등재. 관리층 수정은 verdict = `self-reviewed, no cross-model` 유지, order-path 인접
> (사이징·집행) 변경만 점화 체크리스트에서 Grok 일괄 교차.

---

## 부록 — 코드 SSOT 지도

| 층 | 파일 | 역할 |
|---|---|---|
| raise-only 불변식 + 스톱 수식 | [stop_manager.py](../../trade/manage/stop_manager.py) | raise_only·trail(chandelier)·arm_breakeven·pyramid 총-1R |
| 익절 사다리 | [take_profit_manager.py](../../trade/manage/take_profit_manager.py) | tp_target·tp1(structure anchor)·scale_out_qty |
| time-stop | [time_stop.py](../../trade/manage/time_stop.py) | dead-money 순수 decider(MFE 게이트) |
| 틱 조율 decider | [position_manager.py](../../trade/manage/position_manager.py) | 분기 우선순위 1~7·전략별 오버라이드 |
| 상태·모델 | [models.py](../../trade/manage/models.py) | Position·ManageParams·State·Action·Result |
| 선제 청산 | [anticipatory_exit.py](../../trade/manage/anticipatory_exit.py) · [close_confirm_break.py](../../trade/manage/close_confirm_break.py) | 구조이탈 선제·종가확정 이탈 |
| 이벤트 청산 | [news_invalidation.py](../../trade/manage/news_invalidation.py) · [eod_flatten.py](../../trade/manage/eod_flatten.py) | 악재공시 즉시청산·단타 EOD 하드컷 |
| durable 영속 | [position_store.py](../../trade/manage/position_store.py) | RuntimeState·rehydrate·C2 앵커 영속 |
| 정체성 키 | [keys.py](../../trade/manage/keys.py) | (symbol, strategy_id) 복합키 primitive |
| **집행(밖)** | [../../trade/execute/](../../trade/execute/) · shadow_lifecycle | manage 는 판정만·SELL/BUY leg 집행은 execute/shadow (seam 분리) |
