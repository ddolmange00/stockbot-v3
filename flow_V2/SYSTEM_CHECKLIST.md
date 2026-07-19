# STOCKBOT V3 — 매매 시스템 점검 기준표 (SSOT)

> **목적**: “매매 루프가 설계·배선되어 돌아가는가”를 **항목별 DONE/PARTIAL/MISSING** 으로 판정.  
> **1차 진실 = 코드**. 이 표는 코드 대조 미러 — 큰 변경 시 같은 커밋에서 갱신.  
> **상위 계획** = [`PLAN.md`](PLAN.md) · **흐름** = [`FLOW_MAP.md`](FLOW_MAP.md) · **관리 상세** = [`manage/plan.md`](manage/plan.md).  
> **작성/갱신**: 2026-07-15 (P-RS·#8 trail defer 반영).

---

## 0. 한 줄 판정 (지금)

| 층 | 판정 | 의미 |
|---|---|---|
| **뼈대 (스캔→시나리오→진입전→관리→측정)** | **대체로 DONE** | 오프라인 고가치 배선 대부분 닫힘 |
| **살 (표본·보정·점화)** | **가동 게이트** | 평일 **shadow** 로 데이터 쌓기 → 그다음 라이브 점화 |
| **실자본 라이브** | **잠김** | `ENABLE_TRADING` 기본 OFF · Phase L = owner+Grok+safety |

**대표님 8항목은 필수 골격이 맞다.**  
다만 아래 **§9 안전·프로세스·점화** 를 빼면 “돌아간다” 판정이 불완전하다.

---

## 1. 어휘 정정 (점검 전 혼동 방지)

| 말로 부르는 것 | 코드 실체 (대략) | 비고 |
|---|---|---|
| 스캔 전략 | SCREENER 15 + specialist DETECTED + playbook 11 | “12개”가 아님 |
| 시나리오 북 | `ScenarioTemplate` 가족 (playbook·SCREENER 오버라이드) | N:1 매핑 (전략마다 풀템플릿 복제 안 함) |
| 진입 전략 | playbook 11 (`STRATEGY_REGISTRY` 1:1) | watcher 기하·사이징 권한 |
| 시나리오 큐 | `scenario_queue` pre-position 계획 | **매수 신호 아님(R4)** |
| 불타기 | manage `ADD` / pyramid (진입 후) | 시나리오 템플릿 필드가 아님 |

---

## 2. 8대 기능 점검표

범례: **D**=설계+배선 완료 · **P**=부분(동작하나 게이트/표본/정직 잔여) · **M**=부재·미배선 · **G**=평일/owner/Grok 게이트

### ① 스캔 전략 알고리즘 타당성

| 체크 | 상태 | 증거 위치 | 가동 시 확인 |
|---|---|---|---|
| 유니버스→quality→scout→specialist→enrich→rank | **D** | `scan_orchestrator` · FLOW_MAP §1 | 스캔 슬롯 로그·후보 수 >0 |
| 차트패턴·돌파·리버전·수급 등 엔진 다수 | **D** | `specialists/` · adapters | DETECTED 태그 분포 |
| SCREENER 검색식 층 | **D** | `SCREENER_TAGS` · matrix | primary `scan_strategy` |
| 이론 prior 후 가중 자동 최적화 금지 | **D** | 원칙 G · family_scores 비움 다수 | 과적합 스위치 없음 |
| “이 전략이 수익 난다” 증명 | **P/G** | M-book n=7 · M-harness confound | **shadow n↑** 가 닫음 |
| LIMIT_UP / DAY_SCALP 장중 완성 | **P/G** | BACKLOG B2 | 평일 KIS probe |

**판정 요약 ①**: 알고리즘 **존재·펀넬 배선 = D**. 개별 edge **실측 유의 = G(가동)**.

---

### ② 스캔 → 시나리오 북 매핑 · 동적 계획 생성

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| 스캔 라벨 → playbook grant (matrix) | **D** | `SCAN_ENTRY_MATRIX` | grant 비면 큐 skip |
| playbook → `ScenarioTemplate` (1·2·3/SL/TP 정책) | **D** | `scenario_template.py` ST1~6 | template_id 스탬프 |
| 좌표: entry / stop / target / RR | **D** | `build_trade_plan` · thesis | `scenario_*` 필드 |
| leg2 사다리 정책 | **D** | intake `_resolve_entry2` | leg2 유무 분포 |
| leg3 (3차) | **P** | C4a 구현 · 잔여 점화 | live 표본 |
| 손절 소스 (구조/intraday) | **D/P** | `resolve_stop_source` · S1 | 단타×daily-scale 정합 |
| 익절 정책 (trail / nearest / session) | **D** | `target_policy` | 표시·manage TP 정합 |
| 무효화 계획 (invalidation 라벨) | **D/P** | invalidation · EB-4 | ABORT 사유 분포 |
| 불타기 **계획** (시나리오 단계) | **D** | 시나리오 템플릿 필드 아님 · **진입 후** manage pyramid+conviction | ADD 로그·게이트 |
| SCREENER primary → underlay 기하 | **D** | S5 라벨 정합 | 분열 로그 0 지향 |
| 큐 적재 hard gate (entry+stop) | **D** | `scenario_intake` | `scenario_intake_summary` |
| pre-entry 장중 좌표 재작성 | **D** | P-RS-3 `rewrite_preentry_pass` | stop 상향/ABORT 로그 |

**판정 요약 ②**: **시나리오 동적 생성 뼈대 = D**.  
“12북 1:1”이 아니라 **가족 템플릿 + playbook/스캔 오버라이드**.  
불타기는 **진입 후 관리** 축이 본체.

---

### ③ 진입 전 “조금만 더 vs 선진입” 동적 판단

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| EntryBand IN_BAND / WAIT | **D** | `band_advance` · wait_features | IN_BAND 체류 시간 |
| edge FORCE_FILL | **D** | `force_at_edge` 잠금 | FORCE→TRIGGERED |
| WaitBetter 점수 | **D/P** | EB-3/7 | wait 피처 결측 빈도 |
| do_not_chase 절대가 | **D** | E2 watcher demote | IMMEDIATE→QUEUE |
| YES/WATCH/DISCARD 분기 | **P** | E1 soft 문서+부분 코드 | 의도적 DISCARD TTL |
| activation (rvol/level 등) | **D** | activation_engine | unmet 사유 |
| C1c 2-phase RETEST | **D** | 1a+1b-i+1b-ii · **observe·order 기본 ON** · opt-out only | `scenario_retest_latch` 로그 |
| risk hard block · sizer | **D** | RiskEngine · RiskSizer | BLOCK 사유 |

**판정 요약 ③**: **동적 진입 골격 = D**. 표본으로 보정할 구간 = wait vs force 비율 · chase demote.

---

### ④ 진입 후 동적 포지션 관리

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| 하드 SL · raise-only | **D** 🔒 | `stop_manager.raise_only` | stop 인하 0 |
| BE arm · TP1/TP2 · giveback | **D** | position_manager | 사유 분포 |
| trail + chandelier | **D** | trail_stop | RUNNER trail_raise |
| **#8 trail defer** (ADD 보류) | **D** | `trail_defer.py` | trail_defer 로그 |
| conviction 레버 변조 | **D** | modulate_levers | lean×파라미터 |
| pyramid + conviction 게이트 | **D** | _maybe_pyramid | ADD 횟수 |
| 계획 ladder 2차 + forecast 게이트 | **D/P** | M-U7 | leg2 발화/reap |
| 역신호 청산 | **D** | should_reverse_signal_exit | 패자만 |
| 동적 TP 거리/비율 | **D** | modulate_tp_ladder | TP 발화 위치 |
| P-RS 보유 중 시나리오 재작성 | **D** | rescenario · 이중축 | structure/target 상향 |
| 뉴스/공시 무효 | **D** | news_invalidation | 악재 전량 |
| anticipatory / close_confirm | **P** | shadow 강 · live 일부 | 선제 손절 빈도 |
| 시간손절 | **D** | time_stop | TIME_STOP 비중 (기존 원장 다수) |

**판정 요약 ④**: **동적 manage = 대부분 D**. 실측 원장(n=7)은 TIME_STOP 과다 — **표본 후 보정** 단계.

---

### ⑤ 단타 → 스윙 승격

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| 스타일 스탬프 DAY/SWING | **D** | entry_style_label | Position.style_at_entry |
| 승격 게이트 (MFE·ADD lean·bars) | **D** | should_promote_to_swing | promote 로그 |
| **당일 승격** (min_bars=0) | **D** | promote_min_bars_held=0 | EOD 전 승격 |
| 동족 스윙 strategy 주입 | **D** | resolve_promote_swing_strategy | strategy rekey |
| EOD flatten 면제 | **D** | eod_flatten_enabled(style) | 단타 EOD 스킵 |
| 패턴 기반 strategy 재매핑 (스윙) | **D** | strategy_remap | pattern_strategy_remap |

**판정 요약 ⑤**: **D**. 평일 발화 횟수가 성공 지표.

---

### ⑥ 워치리스트

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| durable store · policy | **D** | `trade/strategy/watchlist.py` | watchlist.json |
| 스캔 시드 curation | **D** | FLOW_MAP · curation | 일일 재합류 |
| Discord `/watch_add` 마커 | **D** | surface_requests | 수동 추가 |
| NO+괜찮음 → watch 유지 모델 | **P** | 설계 일치 · 운영 습관 | 폐기 vs 유지 비율 |

**판정 요약 ⑥**: **인프라 D**. 운영 루프 정착 = G.

---

### ⑦ 매매 복기

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| 체결/이벤트 저널 | **D** | trade_events · journal | 파티션 파일 |
| ClosedTrade · net-R | **D** | closed_trade_builder | n closed |
| exit 사유 분포 | **D** | exit_reason_map · M-book | TIME_STOP 등 |
| MFE/MAE excursions | **D** | low_water · Excursions | 승자 반납 진단 |
| EOD cohort 리포트 | **D** | `run_eod_cohort.py` · launchd | 일자 리포트 |
| daily digest | **D** | `run_daily_digest.py` | 텔레그램/stdout |
| tag/verdict 측정 | **D/P** | reject_tracker · verdict | 표본 의존 |
| 복기 → 파라미터 자동 승격 | **M/의도** | prior-first 수동 보정 | 자동 flip 금지 |

**판정 요약 ⑦**: **측정 폐회로 도구 = D**. “복기 습관”은 운영.

---

### ⑧ 시장 데이터 수집

| 체크 | 상태 | 증거 | 가동 시 확인 |
|---|---|---|---|
| KIS 일봉/분봉/호가/시세 | **D** | kis_* providers · indicator feed | fail-soft 로그 |
| KRX OHLCV · 섹터 · breadth · regime | **D/P** | krx_* · I4 regime | regime 264 warmup |
| DART 공시 | **D** | dart_client · news_invalidation | 악재 폴 |
| 수급/공매도/신용 등 enrich | **P** | provider 다수 · 일부 probe-gated | 태그 커버리지 |
| 프리마켓 분봉 08:xx | **P/G** | stop_at=090000 잔여 | 평일 probe |
| 데이터 품질 게이트 | **D** | CORRUPT/STALE 거부 | enqueue reject |

**판정 요약 ⑧**: **수집 스택 = D/P**. 일부 소스는 평일 실측으로만 활성.

---

## 3. 8항목 외에 반드시 넣을 축

### ⑨ 안전·프로세스 (빼면 안 됨)

| 체크 | 상태 | 확인 |
|---|---|---|
| 발주 4중 게이트 (prod∧ENABLE∧CONFIRM) | **D** 잠김 | env false 유지 |
| kill_switch | **D** | 파일 경로 |
| 발주 유일 지점 execute | **D** | import 경계 테스트 |
| surface 무키 (discord) | **D** | SurfaceEnvGuard |
| naked 포지션 탐지 | **D** | CRITICAL 로그 |
| 시나리오 zone 전 발주 금지 R4 | **D** | record_fire 계약 |

### ⑩ 가동·관측 표면

| 체크 | 상태 | 확인 |
|---|---|---|
| trade 단일 러너 | **D** | `trade.infra.runner` |
| shadow observe_loop | **D** | counterfactual book |
| export → dashboard/discord | **D** | data/observe |
| scenario_intake_summary | **D** | 매 스캔 |

### ⑪ 라이브 점화 (Phase L) — 실자본 전

| 체크 | 상태 |
|---|---|
| safety-auditor order-path | 점화 직전 필수 |
| Grok 교차 실소환 | 점화 직전 필수 |
| TR_ID / rate / regime probe — **발주 TR_ID 구세대 확정(`TTTC0802U` 잔존): 현행 `TTTC0012U` + `EXCG_ID_DVSN_CD` 전송 여부 KIS 문서 대조 후 현행화** | 점화 직전 **필수** |
| owner ENABLE 승인 | 필수 |

---

## 4. “이 정도만 체크하면 되나?” 에 대한 답

**기능 관점 8항 + 안전 ⑨ + 가동 ⑩** 이면 시스템 점검은 충분하다.  
**⑪** 은 “실거래 켤 때만”.

부족한 것만 보완하면:

| 빠지기 쉬운 것 | 왜 |
|---|---|
| 안전 게이트 | 잘 돌아도 사고 1번이면 끝 |
| 측정/복기 자동화 | 데이터만 쌓이고 안 보면 무의미 |
| 점화 vs shadow 구분 | “봇 킴” ≠ “실계좌” |

---

## 5. 가동 1주 점검 루틴 (실무)

매일 (장후 15분):

1. `scenario_intake_summary` — intake_rate · skip 사유  
2. closed n · exit_reason 분포 (TIME_STOP 과다?)  
3. promote / trail_defer / rescenario / pyramid 로그 발화 여부  
4. kill/naked/BLOCK 이상 유무  
5. digest 또는 cohort 리포트 1장  

주 1회:

- 전략별 gross-R (소표본 caveats)  
- 스탑폭 분포 (과대 스탑 재발?)  
- 워치리스트 잔존 vs 폐기  

실자본 전:

- [ ] shadow 기간 납득  
- [ ] safety-auditor  
- [ ] Grok 교차  
- [ ] ENABLE 삼중 게이트 의도적 ON  

---

## 6. 총평 (2026-07-15)

```
설계·배선:  스캔·시나리오·진입전·관리·승격·워치·복기·데이터 = 뼈대 DONE
남는 일:    (1) 평일 shadow 가동으로 살 붙이기
            (2) 선택 오프라인 잔여(C1c enable, M-harness-v2, premarket 활성)
            (3) 라이브 점화는 별 게이트
```

**“완벽하게 매매 시스템이 돌아가게 설계되었나?”**  
→ **루프 골격은 예. 수익 증명·실자본 준비는 아직 shadow 가동이 답.**
