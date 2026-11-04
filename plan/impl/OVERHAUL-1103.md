# OVERHAUL-1103 — 발견된 문제 전부 해결 뒤 설치

> 정민님 2026-11-03 06:1x: "지금 발견된 모든 문제들 전부 해결해. … 매매내역 판단해서 전부 싹 뜯어고치고 과거 병신코드는 새거로 제대로 고친 후에 설치 시작해 그전까진 절대 설치하지마라. … 시나리오도 … 셋업 판단도 … 여러가지 지표 판정도 … 논문이나 보고서, 그런거 대조하면서 정교하게 설계해 … 승인이니 뭐니 그런거 묻지말고 … 국장 매매 조져도 좋으니까 설치는 진짜 그거 다 끝나고 … 수익 극대화 할 수 있도록. 미션이다."
>
> 범위: 이 문서가 11-03 개편의 결함 원장·설계·설치 게이트를 소유한다. 이전 설치 계획(DESK-1101-RUN R-1~R-12)은 커밋된 채 이 개편과 함께 한 번에 설치한다.
> 권한: 설치(게이트 통과 뒤)·커밋은 위 지시로 승인. 그대로인 안전선: 실주문·live·킬 해제·비밀·push/PR·원본 데이터(`data/inbox`·원장) 삭제 없음, 러너 가동 중 Windows cargo 없음(맥 검증).

## 1. 결함 원장 (측정 근거 포함)

> **정정 (07:0x, 코드 지도 `research/entry_arch_map.md`):** O-1~O-4 의 손절 로트는 거의 모두 10-26~28 에 진입한 **옛 규칙** 로트다. 10-28·29 에 이미 바뀐 것: 셋업 패키지 스타터 끔(`plan.rs` `takes_starter`), 돌파 직전 지정가(E = 피벗 − 1 ATR), X 여유 ≥ 1 ATR, 모든 진입 분할(`size_entry_half`, b498432c4 — 다섯 패키지 모두 `SWING_INVALIDATION_LADDER_V2`: 첫 매수 2 · 다리 1 · 1), 다리 없는 로트의 본전 공허 참(`legs_done`) 수정. **10-29 설치(18:33) 뒤 진입한 로트 9개: 다리 있음 6 · 다리 체결 3 · 손절 0(모두 보유 중).** 11-03 새벽 미장 손절(PNTG·PR·TALO·NOG)은 10-27~28 진입분이다. 아래 O-1~O-4 는 옛 규칙의 기록으로 남기고, 현 규칙의 같은 문제는 측정(§2-2)으로 본다.

| id | 증상 | 근거 | 원인 | 조치 |
|---|---|---|---|---|
| O-1 | (옛 규칙) 손절 집중 — 10-27 이후 청산 31(진입 미체결 만료 10 제외) 중 손절 29 · 익절 2 | `scripts/research/overhaul_1103/timeline.py` (러너 lot_note·open_orders 추출본) | O-2·O-3 · 10-28/29 전 규칙 | 10-28/29 수정됨 · 현 규칙 = §2-2 M 측정 |
| O-2 | (옛 규칙) 분할 진입 없음 — 손절 로트 29 중 23 이 사다리 단계 0 | 같은 스크립트 · `position_state` | 10-29 전에는 신호로 산 로트에 다리 없음 | 10-29 `size_entry_half` 로 수정됨(현 9 로트 중 6 다리) |
| O-3 | (옛 규칙) 돌파(S04) 장 초반 몰림 — 10-20 이후 S04 진입 25 중 21 이 개장 30분 안, 손절 폭 중앙 4.55 % | lot_note ENTRY(avg·stop) | 10-21~28 `Rule::Brk`(장중 피벗 이상 → ⌊E×1.03⌋ 주문, 갭 상승 시가 체결) | 10-28 돌파 직전 지정가로 바뀜 · 남은 추격 경로(PB-BRK-PB 스캔 초안) = §2-2 확인 |
| O-4 | (옛 규칙) 본전 언저리 손절 — 5/29 로트 | STOP_RAISE | 10-29 전 빠른 본전 행(b1s_true·b8be·b8s·V4 v3) | 현 규칙: 1차 익절 뒤 본전(b2be) — §2-2 확인 |
| O-5 | 017890 — 55일 신고가 돌파(진입 16,420)를 지지 눌림 11,150(−32 %)으로 바꾸고 이름은 PB_PULL, 대기 조건은 BREAKOUT_WAIT 그대로 | `factory/v2.rs:666-700` `SCENARIO_BREAKOUT_TO_SUPPORT` · candidate_day `coordinates.support` | 손절 폭 상한 초과 → 지지 전환(10-13 §19 ⑥) — 11-03 "넓은 손절은 기록·1R 수량" 결정 뒤 전제가 사라짐, 거리 제한 없음 | 전환 삭제 |
| O-6 | 국장 AI 선정 08:14 < KRX 일봉 08:15 — 화~금 직전 세션 하루가 빠진 그림으로 판단, 08:15~08:31 주 스캔이 만든 후보는 AI 판정 없음(10-29 8건 · 10-30 3건) | `STOCK AI select KR morning` 08:14 · `STOCK Ingest D1 KR morning` 08:15 · KR D1 첫 적재 10-27~10-30 모두 다음 날 08:15 · 오늘 AI 묶음 4종목 `Q-ASOF 2026-10-30` | 일봉 원천(KRX Open API)이 다음 날 아침 | D-C |
| O-7 | (해결 근거) 저녁 국장 일봉 가능 — 정규장 M1 + 시간외 M1(bars_ext)로 만든 일봉이 KRX 공식과 종가 100 % · 고저 99.9~100 % · 시가 99.8~99.9 % 일치(10-27~10-30, 약 2,645종목), 거래량 ±1 % 96.3 %(10-30) | `scripts/research/overhaul_1103/m1_vs_d1.py` | M1·bars_ext 는 당일 20:05~20:25 적재 | D-C |
| O-8 | 보유 종목 익절 매도가 시세 STALE 로 거부 — 138040 11-02 `EXIT_BAND_REJECT_TAKE_PROFIT` 12회 `MARKET_QUALITY_NOT_HEALTHY` | stack.20261102-171537.log | 보유 종목의 실시간 시세 끊김(10-28 같은 유형) | 조사 중 |
| O-9 | AI 비용 누수 — 오늘 다시 쓰기 3/3 이 '1주'를 주식 수로 읽은 검사기 오탐, 11-02 최다는 목록 문장 수 초과, 병렬 8 호출이 캐시를 각자 새로 씀(읽기 0), 출력이 비용의 약 2/3 | ai_selection check_json · usage 행 | 형식 실패 · 캐시 순서 | D-D |
| O-10 | AI 입력·답에 분할 계획 없음 — 묶음은 E·X·H 한 줄씩, 답 양식은 진입 칸 하나, 셋업별 판단법(플레이북) 없음 | `report/bundle` · `config/ai_selection/candidate_review.md` | 설계 누락 | D-D |
| O-11 | 차트 '추세 전환(CHoCH)' 깃발 — 지지 띠가 안 깨져도 내부(짧은) 고저점만 깨지면 '추세 전환↓' | `ui/desk/.../chartEvents.ts:202` · `stock-data/src/structure/market_structure.rs` (관측 전용, 매매 입력 아님) | 내부 판정까지 '추세 전환' 이름 | D-E |
| O-12 | 카드 줄이 거의 상수 — 국장 SMA200 0 이 81 %, 공시 촉매 0 이 97 %, 반전 카드 투매 거래량 0 이 73 %; D3·E4 를 눌림 표로 채점 | 11-03 C/D 복기 | 정의 | D-E |
| O-13 | Sonnet PM 단계가 빈 종목 이름 → 순위 없음(최종 후보는 유지) | 11-03 05:40 비교 `PM_NOT_FINAL_DROPPED` | 답 검증 | D-D |

## 2. 설계 (연구·코드 지도 반영 — 진행 중)

### 2-0. 연구 결론 (작업 폴더 `research/*.md`, 등급 P1 = 동료심사·1차 자료)

- **손절·사다리 (`scale_in_stops.md`)**: 경로 규칙(손절·분할·트레일)은 수익률 계열상관이 있을 때만 값을 만든다(Kaminski & Lo 2014, P1). 개별주는 1주~1개월 반전·3~12개월 모멘텀(Jegadeesh 1990, Lehmann 1990, P1) → 눌림은 촘촘한 손절이 손해, 돌파는 모멘텀형. 걸어둔 지정가는 불리할 때 체결된다(Linnainmaa 2010, Handa & Schwartz 1996, P1). 현행 S12 1단계(H1 확정 저점 → 본절 + 30bp)는 진입 몇 시간 안에 켜져 E 아래 다리를 모두 손절 아래로 만든다 — "한 번 사고 본절 손절"의 기계적 경로.
- **지지·패턴 (`support_patterns.md`)**: 지지 예측력은 작고 짧다(Osler 2000: 무작위 대비 +4~6 %p, 약 1주; 강도 등급 무의미). 되돌림은 돌파가 위 평균 8 %(4~10 %)에서 시작(Bulkowski). BOS/CHoCH 학술 검증 0건, 내부 깊이는 눌림에서 하락 쪽으로 기계적으로 치우침. 이진 SMA200 은 연속 MA21/MA200 이 있으면 설명력 0(AKS). 거래량 줄(투매·고갈·돌파)은 문헌 부호 충돌·고갈 근거 0건.

### 2-1. 이번 설치에 넣는 것 (현 코드의 측정된 결함)

| 규칙 | 새 값 | 근거 |
|---|---|---|
| 지지 밴드 진입 선택 | (최신가와 상한선 중 낮은 값) 아래 **3 D1 ATR 안의 가장 가까운** 밴드 → 상한 맞음 → 강도. 밖의 밴드는 손절·무효 참조만 | NEXT_SUPPORT 52행 진입 중앙 −11.9 %·최저 −38.9 % · Osler 2000 · Bulkowski (D_max 3 = 사전값, M1 에서 1.5/2/3/4 비교) |
| 돌파 → 지지 전환(§19 ⑥) | 삭제 — 돌파는 돌파로 두고 넓은 손절은 기록·1R 수량(11-03 결정) · 그 경로에서 BRK→BRK-PB 단계 이동 누락도 함께 | 감사: 10행 9후보 진입 중앙 −22.6 % · 11-03 정민님 |
| RET 손절 폭 상한 | 상한 넘으면 X 를 E×(1−b)로 좁히던 것 → 셋업 X 그대로, 기록 | 감사(v2.rs:576-585) · 11-03 결정 |
| 지지 시나리오 대기 이름 | 패키지 대기 이름(BREAKOUT_WAIT) 대신 지지 시나리오의 것 | 감사: 돌파 감지기 + PB_PULL + BREAKOUT_WAIT 38행 |
| 반사실 측정 팔 | 8 % STOP_TOO_WIDE 절단 → 기록 | 감사(counterfactual.rs:1226) |
| 보유 종목 익절·분할 추가가 VI 조회 지연으로 막힘(O-8) | 사전 검사 8: 위험을 줄이는 매도는 STALE 로 거부하지 않고 기록(검사 13 신선 시세는 그대로) · VI 조회는 보유·주문 중 종목 먼저 | `research/stale_exit.md` — 138040 익절 7.5분 지연, 096530·096770 다리 보류 |
| 아침 순서·AI 비용·차트 이름 | O-6 · O-9 · O-11 (커밋됨) | §1 |

카드 '모름 = 0.5'는 정민님 10-26 결정("모르는 건 중립")이라 결함이 아니다. 결정 시각에 구조적으로 알 수 없는 줄(베이스 3줄·M5 회복 강도·진입 피벗 거리·시간대 거래량)이 0.5 상수가 되는 문제는 재계산(`scripts/research/overhaul_1103/card_recompute.py`, 저장 점수 재현 95 %) 결과 빼면 KR B→A 11·B→C 21(649 중), US B→A 8·B→C 87(1,146 중, 돌파 B→C 55) — 진입 관문이 5~8 % 움직이는데 성과 근거가 없어 M-f 로 측정한다(후보 기록이 10-26 부터 7세션뿐 → card_day 가 쌓인 뒤).

확인(10-29 설치 뒤 진입 9 로트): 진입 주문은 모두 시나리오 E 의 지정가(GCT 58.67 = E, OXY 62.14 = E) — 추격 경로(M-e) 미관측. 096530 은 223주 + 다리 116주 체결(lot_note 의 '1주 진입' 문구는 다른 기록). 121600 은 1차 익절 뒤 본전 무장 → 구조 상향(이익 보전, 정상).

### 2-2. 측정으로 사전 등록 (오늘 규칙으로 넣지 않음 — 조사 스스로 '가설'로 표시, 현 규칙 손절 0/9)

| id | 가설 | 판정 기준 | 근거 |
|---|---|---|---|
| M-a | 계획 열림(다리 살아 있음) 동안 손절 고정, 눌림 사다리 로트의 H1 저점 → 본절 끔 | 같은 로트 재생: 고정안 순 R − 현행 > 0, 95 % 하한 > 0, 재생 150 이상 | scale_in §1.4 |
| M-b | 다리 간격 ≥ 1.0 ATR · 최대 2 · 가장 깊은 다리 ≥ X + 0.5 ATR | 다리별 순 R · 다리 체결 시 손절 확률 | scale_in §1.2 |
| M-c | 돌파 3단(P 지정가 1/3 · 종가 확정 C · 되시험 회복 R) · X = 수축 저점, 피벗 아래 [1.0, 2.5] ATR · H = X − 1 ATR | breakout_entry §4 변형 8개 | breakout_entry |
| M-d | 1차 익절이 돌파 직전 로트에서 피벗 띠에 걸려 돌파 지점에서 1/3 매도 + 본전 | 10-29 뒤 로트의 TP1·STOP_RAISE 기록 | entry_arch_map §7 (미확인) |
| M-e | 돌파 확정 뒤 PB-BRK-PB 를 스캔이 먼저 발화하면 ⌊(E+½ATR)×1.03⌋ 추격 지정가 | 10-29 뒤 CAPITAL_DECISION limit > E 이고 resting_pass 표지 없음 | entry_arch_map §4 (미확인) |
| M-f | 카드 줄 재설계(구조적 모름 줄 제거, E4·D3 를 반전 표로, SMA200 → MA21/MA200 순위, 거래량 줄 가중 0, 공시 → 반전 조건 변수) | 줄별 IC·커버리지·FDR(card_day) · 등급 이동 = card_recompute.py | support §4 M4–M6 · 감사 §4 |

- **D-A 진입 · D-B 손절 관리:** 분할·돌파 직전 지정가·X 여유는 10-28/29 에 이미 들어갔다(정정 참고). 남은 기하·손절 상향 변경은 §2-2 M-a~M-e 측정 뒤. 근거 = `research/breakout_entry.md`, `research/scale_in_stops.md`(작업 폴더), 코드 지도 = `research/entry_arch_map.md`.
- **D-C 저녁 국장 선정(P1-6):** 20:30 M1+bars_ext 로 임시 일봉(다음 날 08:15 KRX 공식이 덮음) → 저녁 연쇄(셋업 사실·검색식 입력·유니버스·등급) → 러너 주 스캔 → 21:30 AI. 아침은 시장 판독·밤사이 공시만. 적재 규칙 주의: `scripts/ops/ingest_daily.py` 는 그날 행이 있으면 건너뛰므로 임시 일봉은 KRX 적재를 막지 않게 따로 표시.
- **D-D AI:** 분할 계획 묶음 줄 · 셋업별 플레이북(캐시되는 지시문) · 답 양식 문장 수 상한 · 검사기 '1주' 오탐 · 첫 호출로 캐시 데운 뒤 병렬 · PM 답 검증.
- **D-E 판정:** CHoCH 내부 판정 이름 · 카드 상수 줄 정리 — 근거 = `research/support_patterns.md`, `research/factory_card_audit.md`.

## 3. 설치 게이트 (모두 통과해야 설치)

1. 맥 전체 시험 — 알려진 실패 41 외 0.
2. 10-27~11-02 로트를 새 규칙으로 재생 — 분할·손절이 설계대로 나오는지.
3. 새 바이너리 `ai-select --dry-run`(오늘 국장 후보) — 분할 줄 있음, 국장 뉴스 줄 없음.
4. `register-g4-tasks.ps1` dry run — 작업 시각 변경 확인.
5. 저녁 임시 일봉 검증 5세션째(11-02, 08:15 뒤).
6. 설치 창: 단계 c 조건(국장 15:40~08:00 · 미장 09:00~16:30 ET 밖) — 오늘 15:40~약 20:30 또는 내일 06:30~08:00.

## 4. 진행 기록

- 06:13 설치 대기 중단(요청 파일 없음, 마지막 설치 20261102i 유지).
- 06:1x AI 설정 Sonnet high · 11-03 한도 $15 · 지시문 두 줄(47f106a96) — 설치 없이 실행 때 읽힘.
- 06:2x 조사 3건(돌파 진입 · 분할·손절 · 지지·패턴) · 코드 지도 2건(진입·사다리·손절 / 공장 규칙·카드 줄) 병렬 시작.
- 07:0x 정정(옛 규칙 로트) · 측정 등록 M-a~M-f · 카드 재계산(관문 5~8 % 이동 → M-f).
- 07:2x 지시문 플레이북(765590d8b, 국장 2종목 시험 첫 답 통과 $0.133).
- 07:3x 작업자 결과: 공장(wk/ovh-a a15bec5f7 — 전환 삭제·지지 3 ATR 가장 가까운 것·RET 셋업 X·지지 대기 이름 SUPPORT_WAIT·반사실 팔 기록, 맥 통과) → wk/overhaul-1103 병합 30811cfe1. 시세 끊김(wk/ovh-d c98f96b25·22da62076·af2c20e64 — 사전 검사 8: STALE 에서 위험 증가 주문만 거부·줄이는 매도는 경고 통과, VI 조회 보호 종목 먼저·15초 예산; 맥 통과) → 안전 감사 중.
- 주의: 본 작업 트리(설정 직독) 병합은 오늘 08:30 이후 — 국장 마감 08:44 설정이 설치 전 러너(08:30 일괄)와 섞이면 오늘 AI 판정이 반영되지 않는다.
- 08:2x 국장 AI 08:14(Sonnet high + 플레이북): 58 검수 · 최종 53·관심 2·제외 3·누락 0 · $7.10(후보당 $0.116) · 다시 쓰기 4/58 · 556 s · 속도 제한 0. 오늘 한도 $22·동시 10(68cd82690).
- 08:3x 개편 브랜치 → wk/desk1101-p0 병합 7f4f467fd(설치 HEAD 후보). 맥 전체: stock-host 2,987 통과·41 알려진 실패, 그 밖 크레이트 5,603 통과·0, 화면 1,421 통과.
- **설치가 오늘 못 되면 내일 08:14 전에 설정의 국장 마감 08:44 → 08:25 로 되돌린다**(옛 러너는 08:30 일괄 — 08:44 까지 도는 AI 판정이 반영되지 않음).
- 09:2x 데스크 가져오기 틱(P0-9, 작업자 ovh-e 6커밋): 달력 목록 = 소속만 열린 인덱스로 · 열린 레인 인덱스 조건 · 종료 후보 보관(rowid 진행, 트리거 불변식) · 센서스 kind 선두 · 압축 틱 밖 스레드. 맥 release 벤치(후보 5만): 달력 목록 136 → 22 ms, 종료 후보 48 → 30(보관분 2) ms. 독립 검수: 소속·정렬·ETag 동일 확인, 지적 2건 수정(e82d48472 — 압축 전 요청이 q10 을 서버 스레드에서 돌리던 것 → 그 요청만 빠른 품질 · 사라진 종료 행 = 결함 표지). manage.rs 주석(감사 3번) 692d8fffa. 병합 41b806d1c.
- 주의(09:2x 실측): 본 작업 트리 Rust 파일이 바뀌면(편집·병합) 이 세션의 rust-analyzer 가 Windows 에서 `cargo check --workspace` 를 돌린다(rustc 2개 각 ~3.4 GB, 커밋 90.5 %, 러너 3.0 → 2.1 GB). 장중 본 트리 Rust 변경 금지 — 작업 폴더에서 고치고 병합은 장 마감 뒤.
- 10:1x M-a/M-b 범위 조사(조사자, 읽기 전용): **M-a 는 이미 현행** — H1 저점→본절 행 삭제(ff7baef90)·띠 상향은 `legs_filled OR first_part_sold` 에 묶임(b6e708762), 연구 노트의 '현행'은 플레이북 로트에 안 도는 V4 격자 기준. 두 팔이 갈리는 곳은 다리 살아 있는 채 1R 전 TP1 · b5_pb 불타기뿐 → 측정 가능한 형태는 연구 §4 M1(옛 손절 상향 20건 'H 그대로' 재생, n < 150). 다리 위치는 시나리오 E·X·H 로 13/13 호가까지 재현(ladder_geom.py). M-b: E−X 중앙 1.0 ATR 이라 적용하면 다리 남는 로트 KR 23 %·US 29 %(대부분 단일 진입). 설치 뒤 로트 13개 모두 보유 중·청산 0 — 재현할 청산 없음. 작업 폴더 research/replay/.
- **O-14 (10:2x, 매매 기록에서 발견) 장 시작 직후 걸어두기형 진입이 전날 종가로 판정·추격 지정가로 나감** — 039200 S10 스프링(AI 최종): 09:00:18 스캔이 직전 세션 마지막 분봉 종가 35,400(X 35,250 위)로 걸어두기 규칙을 발화(이 종목은 소켓 밖이라 그날 체결가 없음), 걸어두기 경로가 자리 받은 후보의 스캔 발화를 그대로 통과시켜(`resting.rs` `drafted.contains → continue`) 플래너가 셋업 추격 한도 E×1.015 = 37,700 으로 가격 → 시장가처럼 34,396 에 139주, **X 아래 2.4 %**. 같은 아침 161890(+0.95 %)·081660(+1.38 %)·443060(+1.46 %, 4번 재전송·42 중 3 체결)도 E 위 추격 지정가. 10-21 이후 진입 52 중 X 아래 체결은 이 1건.
  - 수정 2a2a66cf5(wk/ovh-f): 커널 — 장중엔 그 세션 체결가·봉만 최신 가격, 첫 가격 전엔 모든 규칙 미정(장 전 동작 그대로, 시험 고정) · 걸어두기 경로 — 자리 받은 후보의 스캔 발화도 장전 갭 검사·장중 세션 가격 > X·지정가 E(`RESTING_DRAFT`), 경로 자신의 장중 초안도 세션 가격 > X(`CANDIDATE_RESTING_SESSION_PRICE_PENDING`·`_BELOW_X`, 다음 틱 재판정).
  - `PLAYBOOK_ENTRY_RULE` 은 안 올림: 등록 패키지 지문에 들어가 부팅 때 `packages.rs:1508` 이 재현 불일치로 거부(10-28 같은 파일 변경도 그대로 둠) → **결정 필요: 규칙 판본 상수 변경 = 패키지 재등록 허용 또는 패키지 판본 올림**.
  - 미확인: 08:30 장전 묶음이 이 4종목을 왜 안 걸었는지(걸어두기 보고가 스택 로그에 없음) · 443060 4번 재전송.
  - 정민님 판단 거리: (a) Sonnet 이 039200 을 '부분 동의·진입 36,000 으로 낮춤' 조건으로 최종 판정했는데 그 조정이 검사기에서 무효(X 여유 0.42 ATR) → 원래 E 로 매수 — 조정이 무효면 최종을 관심으로 낮출지 (b) 반전형 E 가 시세 위면 '걸어두기'가 곧 시가 매수(X~E 사이 어디서나) — 10-21 결정대로 둠.
- **O-15 (10:5x) 장전 걸어두기 주문이 10-26 이후 한 번도 나가지 않음** — 매수 주문 63건의 첫 실행 시각이 전부 정규장 시작 이후(국장 09:00 이후, 미장 09:30 ET 이후), 장전 0건. 10-21 '시나리오대로 장전에 지정가 걸어두기'·10-28 미장 장전 일괄이 운영에서 동작한 적 없음 → 대신 09:00 직후 스캔 경로로 들어가 O-14 결함을 만남. 걸어두기 보고(`TickReport::resting`)는 어디에도 기록·노출되지 않음(관측 결함). 원인 조사 중(조사자, 14:00 마감).
- 443060 4번 재전송 = O-14 와 같은 원인: 추격 지정가(E 위)라 '체결가가 지정가 위면 거둠'(w3r, `manage.rs:603`)이 걸리고 다음 틱 재발화 — 4회, 마지막은 3주 체결 뒤 거둠. 수정(지정가 E)이면 추격 진입이 아니라 해당 없음.
- NXT 장전가 = KRX 시가 갭 예측(정민님 10:4x 질문, 보유 16종목·5일·43건 실측): NXT 08:45 전 마지막 가격 대 시가 갭 상관 0.85·방향 일치 88 %·오차 0.57 %p(08:50 까지면 0.89·0.44 %p), 시가 −2 % 이상 갭 2건 모두 08:45 에 NXT −1 % 이상. 지금 NXT 분봉은 보유·걸린 주문 종목만 수집(`nxt.rs` held_due), 진입 갭 검사는 KRX 예상체결가 08:54:30~ 만. 설계: 자리 받은 국장 후보도 NXT 장전 수집 → 08:33 AI 묶음에 장전 등락 · 08:45 일괄에서 NXT ≤ X 면 안 걸음 · 표본 커지면 재측정. 스크립트 research/nxt_gap/.
- 확인 시험: 진입 수정 2a2a66cf5 + 시험 갱신 a9011230f — 맥 stock-data·stock-reasons·stock-features 통과, stock-host 알려진 41 외 0, clippy 통과; 워크스페이스 나머지·독립 검수 진행 중.
- **O-15 원인 확정(11:2x, 조사자 — 국장 11-03 실측 + 코드)**: 걸어두기 경로는 스캔의 '대기 결정' 기록(`PreviewSource`, 메모리)이 있어야 초안을 만드는데, 장전 창 전에 스캔이 이전 종가로 **발화**하면 그 기록이 지워짐(`scan.rs` 발화 결정 = 삭제). 국장 08:15 일봉 도착 때 84건 발화 → 계좌 읽기 STALE 로 방치 → `TRIGGER_UNPLANNED` 로 대기 복귀(기록 없음) · 창 안(08:17~09:00)엔 그 종목 시세가 없어 새 대기 결정 없음 → `resting_draft` 전부 `NO_WAITING_DECISION` → `pass.skipped`(기록 안 됨). 미장은 18:36 재기동 때 같은 모양(추정, 강함). 틱은 장전에도 10 s 마다 돌았음(실측 — 틱 미실행 가설 기각).
  - 수정 9ceba14e8: 발화 결정도 기록을 남김(후보가 닫힐 때만 지움) · 걸어두기 보고(시장별 자리·초안·건너뜀 코드별 수와 예시 3개·no_preview·unseated·등급 제외)를 틱 로그에 **바뀔 때만** 남김. 재현 시험 작성 중(작업자, 수정 전 실패·수정 후 통과 확인까지).
  - 남긴 것: 브로커 읽기가 틱 시작보다 나중이면 '낡음'으로 보는 음수 나이(`execution.rs` `fresh_at`, 46 s 틱에서 23 s 새 읽기가 STALE) — 이번엔 발화를 막는 쪽(안전)이라 기록만 · 초안 실패 후보도 자리를 차지(이제 기록으로 보임).
- 검수 반영(7838470d3·2ea536e40): 자리 판정 밖 후보도 V2 걸어두기형이면 지정가 E(플래너) · 미장 시작 경계(끝 시각 찍힌 프리마켓 분봉 제외) · 수신 끊긴 낡은 시세는 오늘 가격 아님 · 무효선 없어도 오늘 가격 확인. 맥: stock-host 알려진 41 외 0, 워크스페이스 나머지 5,604 통과.
- 데스크 3건 완료(wk/ovh-g, 6커밋): 수익 곡선 누르고 끌기·호버로 그날 날짜·평가액·변동(개설 기준)을 머리에 · 차트 셋업은 체결 뒤 손절 터치나 무효선 종가 이탈이면 '무효 날짜·사유'(규칙 chart-setups.2026-11-03.1, 서버 판정), 끝난 셋업 선은 기본으로 안 그림. 맥 vitest 1,432·surface_analysis 54 통과. 설치 뒤 보관된 셋업 행은 새 규칙으로 처음 열 때 다시 판정(첫 열기 지연 1회). 남은 구멍: 국장 저녁 맨 뒤 봉(정규장 거래량 없는 봉) 제외로 그 봉 손절은 다음 아침까지 '진입'으로 보임.
- 데스크 후보 장부의 관문 판정이 전부 빈 이유(11-03 국장 81행 `gate_verdict` NULL): 결함 아님 — 배포 설정 `C:\stock\etc\deploy.toml` `runner.gate_preview_every_s = 0`(10-12 '틱 259 ms > 250 ms 규칙, Shadow 시작 때 끄고 실측 뒤 켬' 뒤 그대로). 08:15 틱이 46 s 까지 걸리는 지금은 켜지 않음 — 진입 실패 사유는 새 걸어두기 보고 줄(O-15)로 봄. 켤지는 tick.preview 실측 뒤.
- 정민님 11:4x 요청 3건(데스크): ① 관계망 탭 없애고 시장 지도에서 종목 누르면 그 자리에서 관계망으로 '이어 붙이기'(시안 3개 중 A 선택 — 아티팩트 LA3NnFnVnNQMRNyKeDLnSW, 디자인 원장 기록) — 흐름 지도 wk/ovh-i · 트리맵 wk/ovh-k(칸 → 원), 맥 vitest 1,441~1,446·svelte-check 0·빌드 통과, 화면 캡처는 설치 뒤 ② 매도 내역에서 평단 위 매도가 '손절'로 뜸 → 원인: 주문 목적(`PROTECTIVE_STOP` = 손절)으로 이름 붙임 → 서버가 실현손익(비용 차감)으로 익절(> +0.5 %) · 본절(±0.5 %) · 손절(< −0.5 %) 판정, 화면은 결과 먼저·목적은 보조, 승률도 같은 기준(작업자 wk/ovh-j).
- **D10 NXT 장전가 구현 설계(다음 회차)**: ① 수집기 — NXT 분봉 대상(`nxt.rs` `held_due` = 보유·걸린 주문)에 국장 장전 창 [08:00, 08:50) 동안 '자리 받은 걸어두기 후보'를 더함(러너 HOT 수요에 새 사유 또는 `EntryNearCandidate` + 장전 표지, 호출 한도 `NXT_CALLS_PER_MINUTE` 60 안 — 좌석 수 ≤ 업종 수 × 3) ② 러너 — `extended_tape` 열린 추정에 NXT 장전 마지막 분(08:45 전, 거래 분 수·거래량 하한)을 출처로 추가해 08:45 일괄의 `open_gap_hold` 가 08:55 전에도 판정(KRX 예상체결가 08:54:30~ 는 그대로 우선) ③ AI 묶음(08:33) — 후보별 'NXT 장전 등락 · 거래 분 수' 칸(KIS 시세라 약관 문제 없음) ④ 측정 — 걸지 않은 후보의 그날 결과를 반사실로 기록해 1~2주 뒤 갭 기준 재판정. 근거: NXT 08:45 대 시가 갭 상관 0.85 · 방향 88 % · 오차 0.57 %p(보유 16종목·43건, research/nxt_gap/).
  #### 세부 (11-03 밤, wk/ovh-t — 정민님 18:xx '켜 … 진짜 트레이더처럼 시장·종목·차트·데이터를 읽고 판단' · 리드 측정 뒤 단순화)
  **리드 측정(`research/gap1103/RESULTS.md`, 상승추세 갭다운 KR 53,728 · US 174,401건, 날짜 군집 신뢰구간, `cost.rs` 비용)**: X < P < E 에서 E 지정가로 시가 매수(A) = 1차를 다음 칸 L2 로 옮김(B) — 비용 전 모든 칸(시장 전체·종목 고유, 0.3~3 ATR, 국장·미장)에서 같음. B 가 비용 뒤 '이기는' 것은 거래 횟수가 38~41 % 라서뿐 · 국장 지수발 갭은 첫날 A 우세(+0.041R [+0.007, +0.074]) · 건너뛰기(C) 근거 없음. P ≤ X 는 시가 매수가 손해(KR −0.05~−0.13R, US −0.27~−0.42R) → 걸지 않음, 개장 전 취소 가치 건당 ~+0.03R(KR)·+0.09R(US), 예측 오차 영향 미미(뒤집힘 8 %, ~0R). L2 가 X 에 있으면 그 체결의 51 %(KR)·47 %(US)가 같은 날 X 아래 마감 — 사자마자 무효.
  → **만든 것 = 판정은 둘뿐**(REANCHOR_L2 · SKIP · 규칙표는 만들지 않음): P ≤ X 면 안 걺, 그 밖은 계획대로 E. 사다리 바닥(X + 0.5 ATR)은 10-29 결정(X~H 사이 실제 지지 다리, 못 들어간 다리는 1차로)을 뒤집으므로 별도 브랜치 `wk/ovh-t-floor` — 리드가 다리 위치별(X 위·X~H·X + 0.5 ATR 이상) 측정 뒤 결정.
  | 부분 | file | 내용 |
  |---|---|---|
  | 판정 | `rust/stock-host/src/composition/runner/resting/pre_open.rs` `decide` | 신선한 P(나이 ≤ `OPEN_ESTIMATE_MAX_AGE_NS` 3분) 로 `P ≥ E` = `CANDIDATE_PREOPEN_AS_PLANNED`, `X < P < E` = `CANDIDATE_PREOPEN_BELOW_E`(E 지정가 — 시가 단일가에 ≈P 체결), `P ≤ X` = `LADDER_ENTRY_OPEN_GAP_BELOW_X`, 없음·낡음·X 없음·눈금 다름 = `CANDIDATE_PREOPEN_NOT_JUDGED`(이전처럼 E) |
  | 언제 | `runner/resting.rs` `resting_pass` | 일괄 창(국장 08:45, 미장 08:25 ET)부터 개장까지 매 틱. 08:55/09:25 전 보류는 다음 틱 재판정(KRX 예상가가 풀 수 있음), 갭 확인 창 안 보류는 그 세션 것(`pass_seen`). 낡은 동안은 같은 세션·개정의 마지막 신선 판정을 이어 씀(`carried`, 국장 NXT 마지막 분 08:49 ~ KRX 08:54:30 사이). 이미 걸린 주문 회수는 기존 시계 w3g(갭 확인 창) 그대로. 스캔 트리거로 온 자리 후보도 같은 판정 |
  | 기록 | 틱 줄 `RestingLine.pre_open`(`shadow_config.rs`, 바뀔 때만) · 초안 capital 연결 notes | 후보·단계(BATCH/GAP_CHECK)·판정·P(원값·눈금)·출처(`NXT_PRE_MINUTE`/`KRX_EXPECTED`/`US_PRE_MINUTE`)·기준 시각·거래량·E·X·전일 종가·갭 bp·갭 ATR(천분율)·시장 갭(자리+보유 종목의 신선 갭 중앙값, 5종목 이상)·종목 수·밤사이 공시(DART/8-K 폴링, 전 세션 마감 뒤 처음 안 것)·carried. 실측 재측정용 |
  | 장전가 | `extended_tape.rs` `open_estimate` · `nxt_pre` · `NxtFloor` | 국장: KRX 응답이 하나라도 있으면 그것(이전과 같음), 없으면 NXT 장전 마지막 체결 분 종가(거래 분 ≥ 3·거래량 ≥ 1,000주 — 미만이면 추정 없음). 08:55 엔 NXT 가 낡아 w3g 동작 불변 |
  | 수집 | `hot_demand.v1` `pre_open_seats`(`hot_demand.rs`) → 수집기 `TapeTarget::pre_open_due` | 러너가 자리 후보를 국장 08:00·미장 08:00 ET 부터 개장까지 명시(세션 안에서는 늘기만). 보유 레인 `held_targets`(국장 08:00~08:50 NXT 장전 분봉), 창 안 NXT·예상체결가 폴링(`nxt::due_targets`: 보유·주문 먼저, 그다음 자리 후보, 분당 60콜 안), 미장 프리마켓은 매 주기(보유 다음). 확장 장부 `refresh` 대상 = 보유 ∪ 자리 후보 |
  | 설정 | `runner.pre_open = { enabled, nxt_min_minutes, nxt_min_volume }`(`deploy.rs` → `shadow_config.rs` `PreOpenDecl`) | 없으면 켜짐·3분·1,000주. `false` = 갭 확인(D6)만 |
  | AI 묶음 | `report/select/facts.rs` `nxt_pre_items` | 국장 후보 `TRD-NXT-PRE-CHG`(마지막 체결 분 종가 대 전일 종가 %) · `-MIN`(체결 있는 분 수) · `-VOL`(주), `bars_nxt` 직독(KIS 시세). 없으면 사유 있는 누락 줄. `FACTS_REVISION` .2 |
  **사다리 바닥 결정(리드 11-03 밤, 측정 research/gap1103/legs/RESULTS.md — 상승추세 눌림 대용 표본 KR·US, 체결일 묶음 CI, 사전등록 = 5일·청산까지 둘 다 CI 가 0 제외)**: X 다리 자체 가치 ≈ 0(빼도 KR +0.003~0.006R · US +0.006R), 차이는 1R 고정에서 다리 몫을 E 로 옮기는 효과 — US (c) X+0.5 ATR 바닥·E 로 합침 +0.012~0.019R(실재·작음, 계획 기대값의 ≈20 %), KR 차이 없음(반기마다 부호 뒤집힘). 1 ATR 바닥 경우(KR 83 %·US 70 %) (c) = 다리 없이 E 한 번 = 정민님 3차 진입 방식과 충돌 → **10-29 규칙 유지(바닥 없음), wk/ovh-t-floor 병합 안 함**. US 단일 진입 여부는 정민님께 수치와 함께 보고. 실제 로트 검증 불가(10-25 뒤 닫힌 로트 32 중 다리 체결 6).
  **시험**: `pre_open.rs` 단위 5(P≥E·X<P<E·P≤X 일괄/확인·낡음/없음/X 없음·미장 눈금·시장 갭 중앙값) · `extended_tape` NXT 추정·바닥·KRX 대체 · `nxt` 보유 먼저 순서 · `held_lane` 자리 후보 대상 · `hot_demand` 왕복·집합 변화 · 노트가 capital 연결 숫자로 기록됨.
  **안 한 것**: KOSPI200 야간선물은 러너가 읽지 않음(데스크 수집기 스냅숏 소관) — 시장 갭은 자리+보유 종목 단면 중앙값으로 대신하고 그렇게 기록. 걸린 주문을 08:45~08:55 NXT 로 회수하지는 않음(w3g 08:55 KRX 로 회수 — 측정상 예측 오차 영향 ~0R).
- **O-16 (13:1x, 정민님 '한미사이언스 익절가에서 왜 안 팔았냐' → '증권사를 따라가야지 · 근본원인 찾아서 해결해')**: 오류. 008930 로트 37주 대 증권사 176주(평가 772만 원 = 176 × 약 43,900). 10-30 다리 161주 체결 중 22주만 개별 체결, 139주는 일별 주문 조회로만 와서 `blended_avg` 가 앞 22주 원가를 못 정해 답을 거부 → 로트 37주 고정, 139주는 로트 밖(손절선 없음) → 수량 불일치를 '자본행위 의심'으로 보고 10-30부터 손절·익절·기한 청산 보류(오늘 1,828회). 11:33 TP1 45,650 도달(고가 46,150) 판정 · 12:17 일부 익절 매도가 `TRUTH_NOT_FRESH` 로 막혀 매도 0건. 같은 계열 10-23 215200(182 대 184). 지금 어긋난 로트는 008930 하나(전 보유 대조).
  - 근본: 증권사 답이 정확한 원가로 장부에 안 맞으면 답을 통째로 버리는 구조(`manage.rs` 진실 계산의 `return Ok(None)` 갈래 여럿). efa7ab9c9 는 한 갈래만 막음. 근본 수정(작업자 wk/ovh-l): 그 종목 보유가 이 로트만의 것이면 증권사 수량·평단을 그대로 따르고(원가 출처 표시 · 로트 메모 · 상향 보고), 공유 보유면 지금처럼 두되 크게 알리고 로트 자체 보호는 계속, 불일치가 이어지면 `LOT_BROKER_QTY_DIVERGED`. 설치 뒤 008930 이 176주로 맞춰지는지 확인, 아니면 정정(정민님 '증권사를 따라가야지' = 승인).
- **설치 계획 변경(정민님 지시 '발견 문제 전부 고친 뒤 설치')**: 15:40 → 저녁. O-14 와 데스크 3건(수익 차트 머리 날짜·눌러 과거 기록·무효 셋업 표시 — 작업자 ovh-g, 17:30 마감) 맥 통과·병합 뒤, 19:00 전 시작 목표(늦으면 내일 06:30; 그때 08:14 전 러너가 안 떠 있으면 국장 마감 08:25 로 되돌림).
- 남은 것(설치 뒤): M-a/M-b 재생(장 마감 뒤 — 장중 큰 패널은 러너 메모리 위험) · P0-9 수락(설치 뒤 serve 로그 파트별 p50/p95, `runtime_read_ms`·`publish_ms` 노트) · 요청 경로 미해결(read_cache `sum(row_version)` 전체 훑기, exec_facts 정렬, 계좌별 realized·fill_ledger 재계산, runtime_auto_us·atlas_lake·poll·sweep).

## 5. 작업자 wk/ovh-r (11-03 저녁 — 리드 지시 1~5, 6 은 wk/ovh-t 로 이관)

#### 세부 — R-1 068270 `EXT_ATR_UNKNOWN`
- 실측(읽기 전용): 열린 30 로트 중 `atr_at_entry` 없는 것은 068270 하나(`position_state` sidecar `judge.machines.pm.values.atr_at_entry = null`, `entry_structure_lo` 도 없음). 출처는 10-21 모의 입양 도구(`paper_adopt.rs` `EntryOpening { atr: None }`, `HUMAN_MANUAL@1.0.0:CMD-adopt_0000028937`) — 데이터·워밍업·수정주가·시간외 테이프 문제가 아니다. 그 뒤 아무 경로도 채우지 않는다.
- 결과: 연장 기계 `e1`(`ext_low_present AND NOT atr_at_entry_known`)이 이탈 행(e2·e3·e4)보다 먼저 잡혀 NXT 프리·애프터 관측마다 보류 — 11-02 35회 · 11-03 33회(`stack.*.log` escalations). 무해한 기록이 아니라 **시간외 이탈 판정 공백**(e4 `BreachedUnorderable`·다음 정규장 재판정이 한 번도 돌지 않음) — `manage_hold_record` 068270 `EXT_ATR_UNKNOWN` 12,786행(10-22~). 더 큰 효과는 **손절 상향 막힘**: 10-29 09:15 구조 본전 상향(184,000 → 186,100, 가격 189,700)이 `PM_RAISE_HELD_NO_ROOM` "the lot has no D1 ATR at entry" 로 보류(`effect.rs raise_without_room`) — 그 뒤 손절은 10-21 그대로 184,000. 같은 값이 익절 창(`take_profit.rs tp_window`)·초점 띠·프로필에서도 비어 있었다.
- 변형: 러너 진입 경로도 진입 순간 뷰의 ATR 이 actionable 이 아니면(`entry_atr` `None`) ATR 없이 열린다 — 오늘 0건. 이쪽은 설계된 대체 동작(익절은 터치 규칙, 고정 R 트레일)이고 시험 2개가 그것을 고정한다(`tests/runner.rs` `a_persons_take_profit_rests_while_the_bid_touches_its_line…`, `a_management_cancel_of_a_live_lot_is_counted_on_the_live_link` — 첫 판(모든 ATR 없는 로트)에서 맥이 둘 다 깨뜨려 확인). 그래서 채우기는 **입양 도구가 연 로트만**(진입 결정의 시장 사실이 전부 `paper_adopt::ADOPT_FACT_PREFIX` = `adopt:` — 뷰 없이 열린 로트).
- 수정: 러너가 프로세스마다 한 번, 입양 로트 중 진입 ATR 없는 것(`ManageRuntime::lots_without_entry_atr`)에 `FEATURE.atr_14` 와 같은 함수(`wilder_atr(D1, 14)`)를 일봉 사실이 읽는 레인(`derive::daily_lane`, 가격 기준 적용)에서 **진입 거래일 전 세션까지만** 잘라 계산 → `ManageRuntime::fill_entry_atr` 가 손절 단위로 올림(`open_entry` 와 같음)해 얼리고 `PM_ENTRY_ATR_FILLED` 기록(manage_hold_record) 한 번. 이미 있으면 덮지 않음, 0 이하·봉 부족(15개 미만)·레인 없음은 얼리지 않고 틱 줄 `entry_atr_unfilled` 에 이유(추정값·0 금지). 손절은 안 움직인다 — 읽는 곳은 모두 상향·기록(trail·reducer 는 손절을 내리지 않음). 관리 단계(⑤) 직전이라 그 틱의 시간외 관측부터 판정. 새 영속 필드 없음(시도 기록은 프로세스 메모리). `paper_adopt` 는 주석만.
- 시험: `tests/manage.rs` `a_lot_without_an_entry_atr_judges_its_extended_breach_once_the_atr_is_frozen`(채우기 전 e1 보류 → 채운 뒤 같은 저가가 애프터마켓 보호 매도, 0 은 거부, 덮어쓰기 없음, 29.01 → 30, 뷰로 연 로트는 목록에 없음), `tests/paper_adopt.rs`(실제 입양 도구가 연 068270 38주가 목록에 2026-10-21 로 나옴), `runner/entry_atr.rs` 단위 2(진입일 이후 봉 미사용 · 봉 부족).
- 설치 뒤 확인: 첫 틱에 068270 `PM_ENTRY_ATR_FILLED`(10-20 까지 14일 ATR), 그 뒤 `EXT_ATR_UNKNOWN` 0.

#### 세부 — R-2 음수 나이 브로커 읽기
- 실측: 11-03 로그에 `BROKER_READ_STALE: balance read -N ms ago` 357줄(00:00 17 · 02:23 13 · 04:03 16 · 05:52 68 · 12:54 63 · 16:29~ 180), `BROKER_CASH_EXPIRED: observed at X … now Y` 에서 X > Y 4줄(예: 16:35 observed 1793691317438848300 > now 1793691317018935400).
- 원인: 러너 틱이 시작 시각(`now`)에 판단하는데, 판단하는 읽기는 execd 가 보낸 최신 하나(`HostService::broker_cash`)다 — 틱 중 펌프(`MidTick`, 일봉·파생 drain 사이)로 시작 뒤에 받은 읽기가 들어온다. `BrokerReadStatus::fresh_at`·`usable_at` 는 `at ≤ now` 를 요구하므로 새 읽기가 '낡음'이 되고, `capital_view` 의 같은 판정이 그 계좌의 `fresh_instruments` 를 비워(→ 재량 매도·익절 `TRUTH_NOT_FRESH`) 버린다. O-15 08:15 84건 방치도 같은 길.
- 수정: 계좌 읽기 3곳(④·④½·④¾ 재읽기)이 직전 단계 마감의 시계 표본(`stage_mark` 가 이제 표본을 돌려줌 — 시계 호출 추가 없음)과 틱 시각 중 늦은 것(`reads_instant`)에서 브로커 읽기만 판정: `paper_cash`·`HostService::capital_view_at`(새 메서드, `capital_view` 는 그대로 위임)·④¾ 의 `broker_restatements`. 일손실·예약·나머지는 틱 시각 그대로. 그 표본보다도 뒤인 읽기는 시계 역순 → fresh 아님, 문구 `received N ms after the judging instant (clock order)`(음수 나이·0 clamp·허용폭 없음). 고정 시계 시험(스크립트 시계)은 동작 불변.
- 같이 본 것(소유 밖 → 리드): 17:39 KR-PAPER-1 의 STALE 은 나이가 아니라 `ok=false`("the latest attempt failed") — 읽기 실패 사유가 어디에도 기록되지 않는다(`stock-broker-kis` `AccountCache::orders_failed`/`balance_failed` 문자열이 상태 줄에 없음).
- 시험: `runner.rs` `broker_reads_instant` 단위 2.

#### 세부 — R-5a P3-5 로그(`stack.log` < 1 MB/h)
- 실측: 11-03 16:50~17:50 `stack.log` 약 22 MB/h, 그중 `PAPER_VENUE_STATUS` 2,096줄 20.3 MB(줄당 9.7 KB, KR 1,616 · US 484). 11-01 고침(시각 필드 제거) 뒤에도 `degraded` 문장 안의 나이("balance read 25010 ms ago")가 매 단계 바뀌어 매번 새 줄이었다. 나이를 빼면 같은 시간 KR 88 · US 12줄 0.55 MB — 그 대부분은 30 초 읽기 주기마다 STALE↔HEALTHY 가 뒤집히며 보유 12종목 전체를 다시 쓴 것.
- 수정(`shadow_config.rs PaperVenueLog`): 동일성 비교에서 `<숫자> ms` 를 하나로 봄, 그리고 보유(수량·평단)가 그 계좌 직전 줄과 같으면 그 줄은 보유 목록을 빼고 `holdings_as_before: <개수>` — 뒤집힘 줄은 약 1 KB. 상태 파일은 그대로 매 읽기. 예상: 이 줄 ≈ 0.1 MB/h.
- 남는 것(소유 밖): `stock_stream` INFO(초 끝 호가·분봉 파이프라인) ≈ 1.1 MB/h — 장 열린 동안(NXT 애프터 포함)의 값, 둘 다 닫힌 시간 실측은 설치 뒤.
- 시험: `tests/shadow_config.rs` `a_paper_status_line_reads_no_age_and_restates_no_unchanged_holding`.

#### 세부 — R-3 관문 미리보기(`gate_preview_every_s = 0`)
- 실측 불가를 먼저 적는다: 10-12 이후 꺼져 있어 `sla.json` stages 에 `tick.preview` 관측 0, 남은 로그에도 없음. 근거는 `deploy.toml:55` 주석(릴리스 최악 259 ms > 250 ms 규칙)과 오늘 크기뿐 — 기다리는 후보 3,140(`candidate_record` SCENARIO_READY·WATCH·ARMED, 11-03 18:4x), 틱 `loop.runner_tick` p95 1.54 s · 최대 42.9 s(08:15, 미리보기와 무관).
- 비용 구조(코드): 한 실행 = 기다리는 후보 전부를 계좌별로 줄 세움(정렬 비교마다 키 문자열 2개 복제) → 최대 128 쌍 판정(쌍마다 그 종목 뷰를 공통 진실에서 다시 읽기 + 스캔 준비도 + 관문 0–5) → 3,140 전부의 판정을 일지에 다시 적음(쌍마다 상세 JSON 생성). 128 상한은 있었지만 **시간 상한이 없어** 뷰 읽기가 느린 때(08:15 일봉 도착) 길이가 정해지지 않았다.
- 수정: ① 실행당 벽시계 예산 `PREVIEW_BUDGET` 50 ms(첫 `PREVIEW_MIN_PER_RUN` 8 쌍은 예산과 무관) — 우선순위(미판정 먼저, 그다음 오래된 것) 순서대로 판정하다 예산이 지나면 멈추고, 나머지는 직전 판정을 이월하거나 `QUEUED` 로 다음 실행 맨 앞. ② 정렬 키는 쌍마다 한 번. ③ 일지 기록은 그 슬롯의 코드가 이미 적힌 것과 같거나 기록 행이 없으면 상세 JSON 을 만들지 않음(`DayBook::gate_settled`, `note_gate` 와 같은 판정). 판정 내용·순서·결정 불변(`the_gate_preview_never_changes_a_decision` 유지).
- **켤 값: `C:\stock\etc\deploy.toml` `[runner] gate_preview_every_s = 15`**(모듈 기본) — 15 초마다 최대 ≈50 ms + 고정분(3천 쌍 이월·일지 비교, 수 ms 추정). 켠 뒤 `sla.json` `tick.preview` p95/최대로 재판정(설치 뒤 리드). 이 작업자는 배포 설정을 바꾸지 않았다.

#### 세부 — R-4 국장 저녁 셋업의 마지막 일봉 공백 (코드 변경 없음 — 생산자 결함 아님, 리드 결정)
- 실측: lake `bars/market=KR/tf=D1/period=2026-11` CURRENT = 49, 11-03 08:15 커밋, 2,699행 = 11-02 한 세션뿐 — 11-03 일봉은 내일 08:15(`STOCK Ingest D1 KR morning`, KRX Open API) 전엔 없다. 정규장 거래량(`regular_session_values`)은 그날 저녁 20:24 에 이미 적힌다(`data/state/logs/kr_regular_session_values/KR-2026-11-02.log` "저녁 쓰기 — 2026-11-02 분봉만" 2,648행 11:24Z) — 일봉보다 반나절 앞선다.
- 경로: 데스크 일봉 = lake D1 커밋 봉 + 그 뒤 분봉으로 만든 '진행 중 일봉'(`chart.rs` forming_daily — 규칙상 어떤 오버레이·셋업에도 안 들어감) → 저녁 셋업은 D−1 까지만 판정된다. 러너의 `STRUCTURE.SETUPS` 도 같은 lake D1 이라 저녁엔 D−1 까지(러너·스캔이 일봉 커밋 전에 먼저 내보내는 순서 문제 아님 — 저녁엔 커밋될 일봉 자체가 없다).
- 그래서 고칠 곳은 원천 일정: D-C(20:30 분봉+시간외로 임시 일봉, 다음 날 KRX 가 덮음). 이미 만든 미병합 브랜치가 있다 — `kr-evening-d1`(10-28, 기준 대비 11커밋: "the KR D1 of record is KIS's, taken the evening of the session; the KR evening chain", 6ba86b7ba "KIS 가 오늘로 내주는 세션은 받지 않음 — 정규장+시간외 봉"). 원천 기록 변경이라 리드·정민님 결정, 이 작업자는 손대지 않음.
- **정정(11-03 19:2x)**: 앞서 적은 "진행 중 일봉이 `excluded_tail` 에 `REGULAR_VOLUME_UNKNOWN` 1개로 세어진다"는 코드를 잘못 읽은 것 — 요청·응답으로 본 적 없다. `chart.rs completed_overlays_on` 이 완료되지 않은 봉(진행 중 일봉)을 셋업 입력(`kernel_input`) 전에 거르고 커널 거래량도 같이 거르므로 그 봉은 셋업에 들어가지 않고 `excluded_tail` 도 0 이다(데이터 작업자 재현 불가와 일치). 남는 것은 `setups.rs` 모듈 주석의 "정규장 거래량은 다음 날 아침 lake 에 온다" 한 줄이 저녁 쓰기(20:24) 이후 사실과 다르다는 문서 문제뿐.

#### 세부 — R-5b P3-4 부팅 · HOST_STEP (측정 — 코드 변경 없음)
- 오늘 16:37 설치 부팅(`stack.log` SHADOW_BOOT_STAGE, process 182.0 s 에 recovered): daily_backfill 33.6(11-02 56.4 → e111cde20 기대치 31 s 와 맞음) · derivation 13.8 · sources 1.6 · restore 5.8(references 4.9 = 별도 스레드 lake_inputs 54.2 s 를 기다린 몫, 11-01 18.7 s — 원인은 백필과 같은 디스크를 동시에 읽은 경합으로 추정(미검증), 겹쳐 돌아 실제 손실은 4.9 s) · **today_seed 104.0**(drain 65.6 + apply 34.0, 입력 144,498 · drain 15,642 회 · 뷰 381,032) · intraday_seed 21.1. 첫 표시 패스 `DISPLAY_PASS_SLOW nav` 47.4 s.
- 판정: 장전 부팅(오늘 입력 없음)은 ≈ 78 s + 첫 틱 → 120 s 목표 안. **장중·장후 부팅은 today_seed 로 목표 초과**(오늘 182 s) — 그날 입력을 초 단위로 다시 흘리며 초마다 진실 drain(뷰 만들기 + 파생)을 돈다(`seed_today`/`seed_drain`). 줄이는 길(제안, 미구현): drain 을 초 대신 완료 봉 경계(분)마다 — 파생이 봉 단위라 같아야 하지만 시각 의존 파생(가용 시각·신선도)의 동치 증명이 먼저(시험 `seed` 동치 1 vs N), 이번 시한 안에 검증까지 못 해 손대지 않음.
- HOST_STEP: `sla.json` `tick.plan.holds_clone` p95 0.013 ms(Arc 공유 뒤 — 끝남), `loop.host_step` p95 54.5 ms · 최대 176 ms(예산 10 ms) — 남은 것은 holds_clone 이 아니라 `host.step → readiness` 의 보드 전체 신선도 순회(11-01 세부 그대로). 마감 색인 제안 유지, 미구현.
- P3-5 남은 몫(소유 밖): 장 열린 동안 `stock_stream` INFO(커밋마다 `bars committed` · `end-of-second books committed`) ≈ 1.1 MB/h. 두 시장 다 닫힌 때 예상 ≈ 0.5 MB/h(PAPER ≈ 0.1 · EXECD_SUMMARY 0.11 · OPEN_CENSUS 0.11 · SLOW_STEP 0.06 · stream 심장박동·gc 0.14) — 설치 뒤 주말에 실측.

## 6. 작업자 wk/ovh-r2 (11-03 저녁 — 리드 2차 지시: KIS 계좌 뒤집힘 → P3-4 재생)

#### 세부 — R2-1 모의 국장 계좌 STALE↔HEALTHY (원인 기록 · 막힌 것 · 남은 원인)
- 실측(`stack.*.log` PAPER_VENUE_STATUS, 11-02 17:15 ~ 11-03 17:40): KR-PAPER-1 STALE 구간 90 — **읽기 실패 55**(`reads.ok=false`: 09:05–12:17 몇 분마다 6–19 s, 16:41–16:55 설치 직후 22회, 17:15·17:24·17:32·17:39) · **나이만 35**(실패 없이 잔고·미체결 답이 30 s 를 넘김). 실패 사유는 어디에도 없었다 — KIS 클라이언트는 `AccountCache::balance_failed`/`orders_failed` 에 오류 문장을 들고 있지만 상태 줄·로그로 나가지 않았다. 실패 구간은 토큰 재발급(16:55:06, 같은 토큰 · 만료 11-04 16:42:45 = 16:42:45 첫 발급)과 겹친 16:53–16:55 뭉치 말고는 원인을 기록으로 가를 수 없다(속도 제한·5xx·타임아웃 모두 클라이언트가 2회 재시도한 뒤 실패로 남는 종류).
- 나이만 STALE 35 의 모양: 정시(13:00 · 14:00 · 15:00, 15–127 s — 매시 정각 알림 웹소켓 세션 종료 → '체결 통보 끊김: 일별 주문 행 대기' 와 같이), 그리고 정규장 중 5분 격자 근처(13:05 · 13:10 · 13:15 · 13:20 · 13:25 · 14:15 · 14:20 · 14:30 · 14:35 · 15:15 · 15:20 · 15:25, 5–35 s). 그 시각 KR 주문은 드물어(13–16시 9건) 주문 선점으로는 설명되지 않는다 — 브로커 응답 지연인지 조회 대기열 적체인지는 아래 새 기록으로 가린다.
- **14:00 의 127 s(가장 큰 것) = 미장 날짜 넘김이 국장 장중에 execd 를 2분 세움**: `SHADOW_VENUE_ROLLOVER` US 11-02→11-03(05:00Z) 때 `ShadowExecd::roll` 이 모든 시장의 장(adapter·feed)을 새로 만들고 첫 스텝이 장부를 다시 앉힌다 — `SHADOW_SLOW_STEP execd_venue` 119.3 s · 126.7 s(종이·라이브 두 execd). 그 2분 동안 execd 는 주문·대사·**보호 매도까지 아무것도 보내지 못한다**(국장 정규장 14:00). 그 스텝의 상태는 2분 전 `now` 로 캐시를 읽어(`AccountCache::as_of` — 답이 모두 그 뒤라 '없음') 'never' 로 찍혔다. 설치 직후 첫 스텝(16:39–16:41)도 117 s. **고치지 않음**(execd 장 재구성·재착석 — 소유·시한 밖, 상태 동치 증명 필요): 제안 = 넘어가는 시장의 장만 바꾸고 다른 시장의 adapter·feed·착석 상태는 그대로 옮김.
- 오늘 막힌 것(기록 대조): ① 신규 진입 — 사전검사 거부 1건(12:16:47 112610 BUY `BROKER_READ_STALE`, 그 시각 실패 구간) · 러너가 KR 계좌 NOT_READY 로 계획하지 않은 틱 줄 426(그중 08:15 무렵 음수 나이는 R-2 로 고침) — 진입은 다음 틱에 다시 판단(지연, 소실 아님). ② 익절 — 008930 TP1 부분 익절이 `TRUTH_NOT_FRESH` 로 4번 보류(11:45:11 · 12:17:17 = 읽기 실패 구간, 13:01:15 = 정시 나이 구간, 14:00:27 = 넘김 정지) — 재량·축소 매도는 진실이 낡으면 기다린다는 설계(manage 표) 그대로, O-16 의 "12:17 익절 막힘"도 기록상 4번 모두 이 STALE 구간과 겹친다(수량 불일치만으로는 보류가 연속이어야 함). ③ 보호 매도 — 사전검사 매도 거부 0, `manage_hold_record` 보호 원인 보류 0: **STALE 은 보호 청산을 막지 않았다**. 단 14:00 넘김 정지 2분은 execd 전체가 멈춰 보호 매도도 그동안 나갈 수 없다(위).
- 수정(기록): KIS 워커가 계좌 갱신의 시작·끝 시각을 캐시에 남기고(`refresh_started_ns`/`refresh_done_ns`), 모의 계좌 상태 줄(`kis_venue status` → PAPER_VENUE_STATUS · 상태 파일)이 ① 실패한 조회와 클라이언트 고정 문구 `BROKER_READ_FAILED: the balance read failed N ms ago: VTTC8434R: HTTP 500 rt_cd=1 msg_cd=EGW00201 msg=…`(키·토큰·계좌번호 없음 — `KisError` 표시는 TR·상태·코드·자릿수 가린 메시지뿐) ② STALE 인 동안 `BROKER_READ_STALE: the account refresh last began N ms ago, last finished M ms ago` 를 적는다 — 오래전에 시작해 안 끝났으면 브로커 지연, 끝난 뒤 새로 시작이 없으면 대기열이 길을 막은 것. 나이는 로그 변화 판정에서 하나로 읽혀(P3-5) 줄 수가 늘지 않는다. 판정·검사·막는 규칙은 안 바꿈.
- 남은 일: 설치 뒤 첫 실패·나이 구간의 이 두 줄로 원인 확정 → 그때 고침(재시도 간격·대기열 순서·토큰 처리 중 해당하는 것).

#### 세부 — R2-3 P3-4 부팅 재생(today_seed) — 측정·설계만, 코드 없음
- 오늘 16:37 부팅의 `today_seed` 104.0 s(`SHADOW_SEED_DONE`): drain 65.6 s = 15,642회(받은 시각 1초마다 한 번) × 뷰 381,032(회당 ≈24, 뷰당 ≈0.17 ms: `observe_view` · `ensure_session_inputs` · `derivation.on_view_on`) + apply 34.0 s = 입력 144,498(차선 테이프 전부, 개당 ≈0.24 ms; 그 밖 테이프는 종목별 최신 1행만 — 264,948행은 건너뜀). 장전 부팅은 0 에 가깝고, 장중·장후 설치 부팅만 이 값을 낸다.
- 줄이는 두 길과 막는 것: ① drain 을 1초 대신 완료 1분마다 — 봉(M1/M5/M15) 완료 시점은 모두 거치므로 봉 기반 파생은 같아야 하지만, 초 단위 뷰가 바꾸는 러너 상태(`observe_view` 의 시장 사건·호가 표지, 세션 입력)와 뷰 시각에 기대는 파생(가용 시각·신선도·시간대 RVOL)이 같은지 증명해야 한다. 추정 효과 drain 65 → 20–25 s(뷰 수 약 1/3, 미측정). ② apply 를 종목별 병렬 — 공통 진실의 입력 번호·순서가 결정에 들어가 순서 무관 증명이 먼저.
- 상태 동치 시험이 아직 없어서 건너뛰지 않았다(리드 조건). 시험 설계: 같은 하루치 기록 테이프(KR 3종목 × 정규장 S1·M1 + 파생 대상)로 `seed_today` 를 1초 drain 과 1분 drain 으로 각각 돌린 뒤 ⓐ 공통 진실의 차선별 최신 표본·품질·관측 시각 ⓑ 파생 사실 전체(키·값·가용 시각) ⓒ 봉 저장소 digest ⓓ 첫 결정 틱의 `commit_digest` 가 같은지 비교. ⓐⓑ 를 읽을 공개 digest 가 `RuntimeComposition` 에 없어 그것부터 필요하다(테스트 전용 접근자).
- 함께 볼 것: 14:00 미장 날짜 넘김 정지(119–127 s, R2-1) · 설치 직후 첫 execd 스텝 117 s 가 러너 재생보다 보호 매도에 더 직접적이다 — 같은 '새로 앉히기' 비용이라 execd 쪽 개선이 우선이라고 본다.

## 7. 작업자 wk/ovh-r3 (11-03 밤 — 리드 3차 지시: 시장 날짜 넘김이 다른 시장 execd 를 세우는 안전 결함)

#### 세부 — R3 한 시장의 날짜 넘김은 그 시장의 장만 바꾼다
- 증거(`C:\stock\logs\stack.log`): 11-03 05:00:00Z(14:00 KST, 국장 정규장) `SHADOW_VENUE_ROLLOVER` US 11-02 → 11-03 직후 `SHADOW_SLOW_STEP execd_venue` **119,296 ms**(종이 execd, 05:01:58Z) · **126,715 ms**(라이브 execd, 05:02:06Z). KR 모의 계좌 상태는 14:00:00.109 'never/MISSING' → 14:02:07 HEALTHY. 같은 넘김의 국장 자정 쪽은 11-02 15:00Z **10.8 s · 11.1 s**, 10-30 15:00Z **20.4 s · 23.6 s** — 새로 만든 다른 시장 장이 그날 테이프를 처음부터 다시 흘린 양에 비례.
- 원인(`shadow_config.rs ShadowExecd::roll`): 넘어가는 시장 하나 때문에 `config.driver(&sessions)` 로 **모든 시장의 장(adapter·feed)을 새로 만들고** 종이·라이브 장을 새 드라이버로 옮겼다. 새 드라이버의 첫 스텝은 재시작과 같다(`driver.rs` "Restart"): 모든 시장 feed 가 세션 시작부터 테이프를 다시 만들고(14:00 의 KR = 09:00 부터 5시간치), 모든 Shadow 주문을 다시 앉혔다. 그 한 스텝 동안 execd 루프는 아무 주문도 — 보호 매도 포함 — 보내지 못한다.
- 수정: `ExecdDriver::replace_venue(adapter, feed, accounts)` — 넘어가는 시장의 장만 새 세션의 것으로 갈아 끼운다. 새 장은 같은 계좌를 열고(계좌 집합이 다르면 거부, 옛 장 유지), kill 출처를 받고, 그 시장 테이프로 가는 모든 쌍(Shadow·종이·라이브 계좌)의 종목을 새 feed 에 등록하고, 다음 스텝에 **그 장의 주문만** 다시 앉힌다(앉힘 표지를 드라이버 하나에서 장마다로: `Venue::seated`). 다른 시장 장의 장부·테이프·앉힘, 종이·라이브 장의 자리와 앉힘, 쌍·수요·세션·주문 표·kill 출처는 그대로 — 옮기지 않는다. `roll` 은 새 장을 먼저 다 만든 뒤에만 바꾼다(만들다 실패하면 옛 장이 그대로 일함). 넘어가는 시장 자신의 새 테이프는 그 시장 자정 무렵이라 비어 있어 즉시 끝난다 — 재구성을 증분으로 바꿀 조각은 남지 않았다.
- 바꾸지 않은 것: 주문 검사·중복 주문 방지·kill·보호 청산 규칙, 넘김 보류(그 시장 옛 세션 주문이 아직 일하면 `Rollover::Held`), 종이·라이브 장의 브로커 서비스(재시작 없음, 원래도 옮겨만 갔음).
- 시험(`tests/execd_driver.rs` `a_markets_next_session_replaces_its_venue_alone`): KR 체결 로트 + KR 대기 매수 + US 장이 있는 드라이버에서 US 장 교체 → KR 장의 예약 쌍·계좌 장부·주문 제출 시각·arms·feed 등록·종목별 마지막 점·테이프 digest·읽은 파티션 세대가 교체 전과 같음 → 다음 스텝은 KR 주문을 다시 앉히지 않고(`restored_orders` 0) 그 사이 생긴 초만 내보내며(≤ 6봉, 재구성이면 24) 그 사이 커밋된 KR 보호 매도(MARKET)를 그 스텝에 보냄 → 매도 체결 뒤, KR 대기 매수가 아직 일하는 동안 **다음 세션 KR 장으로의 교체는 거부**되고(옛 장 상태 그대로) → 대기 매수를 취소해 KR 주문이 모두 끝난 뒤 다음 세션(끝 시각 +1일) KR 장으로 교체 → 새 KR 장이 자기 테이프를 만들고 끝난 KR 주문 3건(체결 2 · 취소 1)을 기록된 체결로 다시 앉혀 계좌 장부(현금·주식·로트)와 예약 쌍이 교체 전과 같음, US 장 상태는 그대로 → 다른 계좌 집합의 교체는 거부되고 옛 장 유지. 맥 ovhr3-1/3-2: execd_driver 104 · shadow_config 33(세션 하나씩 · 두 시장 따로 넘김 · kill 출처 유지 · 종이 장 유지 · 라이브 역할 넘김 3854행) 통과, clippy 통과.
- 스텝 시간: 하루치 테이프 픽스처로 벽시계를 재지는 않았다. 증명은 구조다 — 다른 시장 장은 객체째 남고(상태 동일), 교체 뒤 스텝은 그 시장 주문을 다시 앉히지 않으며(0) 새로 알려진 초만 내보낸다(6 대 재구성 24). 남는 비용은 넘어가는 시장 자신의 새 장뿐이고, 그 시장 자정에는 새 세션 테이프가 비어 있다.
- 안전 감사(11-03 밤) 반영 — `wk/ovh-r3` 후속 커밋:
  - 전제를 코드로: `replace_venue` 는 옛 장 장부에 끝나지 않은 주문(일하는 중 · UNKNOWN_RECOVERY 포함, `ShadowExecutionAdapter::open_orders`)이 있으면 거부하고 옛 장을 둔다(`roll` 의 Held 와 이중).
  - 앉히기 거부의 격리(이전부터 있던 결함, 이제 장중 넘김마다 노출): `restore_order` 거부가 틱 전체를 실패시키고 매 틱 반복해 모든 시장 송신(보호 매도 포함)을 막던 것 → 그 장만 앉지 않은 채 남고(그 장의 의도는 대기열에 남김 — 온전하지 않은 장부로 거부하지 않음, 그 쌍의 진실은 안 냄), `VENUE_SEAT_REFUSED` 를 장·원인마다 한 번 틱 결함에 적고, 5 s 부터 두 배씩 5 분까지 기다렸다 재시도. 다른 장과 종이·라이브 장은 평소대로 앉히고 대사하고 보낸다.
  - 장 만들기 실패의 재시도 간격: `roll` 이 다음 세션 장을 못 만들면(달력·feed·교체 거부) 옛 장이 계속 일하고, 같은 시장은 5 s 부터 두 배씩 5 분까지 기다렸다 다시 만든다(매 루프 재시도 없음).
  - 시험 추가: `tests/execd_driver.rs` `a_replaced_venue_reads_the_kill_source`(교체된 장에서 kill 된 계좌의 새 매수가 `KILL_ENGAGED` 로 거부 — kill 넘김을 빼면 실패), `a_venue_that_cannot_be_seated_waits_alone_and_the_paper_venue_sells`(제출 시각이 다른 장으로 앉히기 거부 → 틱은 계속 · 결함 한 번 · Shadow 의도는 INTENT 로 대기 · 옆 종이 장의 보호 매도는 나감 · 재시도에 같은 결함 반복 없음 · 맞는 장으로 바꾸면 앉고 보냄), `tests/shadow_config.rs` `rolling_one_market_leaves_the_other_markets_venue_as_it_was`(KR+US execd 가 KR 장중 한 번 돈 뒤 뉴욕 자정 넘김 → KR 계좌 장부·마지막 점·테이프 digest·읽은 세대가 같고, 다음 스텝은 다시 앉힘 0 · KR 봉 재방출 0 — 전체 재구성으로 되돌리면 실패).
- `isolate` 는 같은 계좌에 다시 불려도 같은 결과(사유 덮어쓰기는 '일하는 주문'일 때만).

## 8. 작업자 wk/ovh-earn (11-03 밤 — 리드 지시: 실적 발표 일정이 진입 경로에 없음)

#### 세부 — O-17 실적 발표 전 신규 진입 보류 (SHOP)
- 사건(정민님 11-03 21:3x "오늘 실적발표 있는 종목 어제 들어가서 지금 -20퍼 … 예상해서 들어가거나 아니라면 미루거나"): SHOP(US-PAPER-1) — 11-02 09:44 ET 장중 후보(11-01 밤 AI 일괄 뒤라 AI 판정 없음 → `AI_FALLBACK_RULE` 로 규칙 진입), 카드 B · 종목 A, 11-02 12:47 ET 30주 @157.10, 손절 137.02. 11-03 장전 발표, 장전가 131.10(전일 대비 −15 %, 손절 아래).
- 원인(확인): 앞으로의 실적 일정은 모이고 있었다 — US Finnhub `/calendar/earnings`(`finnhub-pass`, 분석 lake provider cache `kind=calendar`; SHOP 은 10-19 이후 모든 읽기에 `2026-11-03 bmo · EPS 0.4684 · 매출 3.82B`), KR `kr_earnings_calendar.v2`(정기보고서 패턴·기한) · `events.v1 dart_ir`(IR 공시: 147행 중 실적 목적 64). 그런데 진입 경로(러너 · AI 묶음 · 종목 등급)는 지난 실적(성장 · 서프라이즈)만 읽었고, 미국 일정의 유일한 소비자는 `finnhub-earnings` 재읽기 계획이었다. `EARNINGS_DATE_MISSING` 은 등록만 돼 있었다.
- 측정(리드 11-03 밤 — T4 계획 US 35,904 · KR 4,363, 2025-10~2026-10, US 8-K 2.02 이력 · KR DART 잠정실적 접수일): 같은 체결일 평균 차 ≈ 0(−0.032R [−0.145, +0.080]) — 건너뛰는 값이 거의 없다. 그러나 −1R 이하로 끝난 계획이 k=1/2 세션에서 18.6–18.7 % 대 실적 없음 7.3 %(2.5배), 반응 시가가 살아 있는 손절을 뚫고 열린 경우 8.6–13.3 %(−0.94…−1.38R). KR 은 반응일에 살아 있던 223 로트 중 손절 관통 0 → 관문 없음(기록 · 표시). 반응 부호를 가르는 공개 예측자 없음(모든 칸 P(up) 0.50–0.54) → AI 예외는 기본 꺼짐, 판단은 기록만. 보유 로트 매도 규칙 없음(US 청산−보유 +0.027R [−0.000, +0.055], KR 2R 쿠션 넘어 청산 −0.355R). 발표 뒤(PEAD) 진입: 측정상 없음.
- 생산자 `earnings_events.v1`(`stock_strategy::playbook::earnings`, `desk_collect::earnings_events` — desk-collect 축 `earnings_events`, 5분, 입력 세대(provider cache 버킷 · dart_ir 파티션 `CURRENT`, 정기보고서 달력 실행, KST 날짜)가 움직일 때만 다시 만듦, `data/state/earnings_events/{US,KR}.json` 원자 쓰기). 새 예약 작업 없음(desk-collect 가 이미 `--analysis-root` 로 돈다 — `kr_earnings_calendar.json` 11-03 09:05 갱신 확인).
  - US: 종목별 최신 달력 읽기의 그날 이후 일정(날짜 · `bmo/amc/dmh` → BMO/AMC/DURING · EPS/매출 컨센서스 · 회계 분기), 저장된 모든 읽기의 그 일정 컨센서스(개정 추이, 최대 8), 최신 `/stock/earnings` 4분기(실제 · 컨센서스 · 서프라이즈 %). 읽기가 10일보다 오래면 stale.
  - KR: 실적 목적 IR 공시의 IR 일자 · 시각(KST 09:00 전 BMO · 15:30 전 DURING · 그 뒤 AMC · 없음 UNKNOWN, 정정 공시가 원 공시를 대체) → 그다음 정기보고서 패턴/기한을 `estimated`(반응일이 아님 — 관문에 쓰지 않음). 잠정실적 공시 패턴은 넣지 않음(아래).
  - 원천이 없거나 못 읽으면 `sources` 에 `MISSING`/`UNREADABLE` 과 이유를 적고 파일은 쓴다 — 읽는 쪽은 "실적 없음"이 아니라 왜 모르는지를 본다.
- 창(`reaction_sessions` · `ahead`): 반응 세션 = BMO/DURING 은 그날(휴장이면 다음 거래일), AMC 는 다음 거래일, UNKNOWN 은 둘 다. 결정 세션(`session_of`) = 0 으로 셀 때 1…`window_sessions`(기본 2: 오늘 장후 · 다음 세션 전부 · 그다음 세션 장전) 또는 오늘 장중이면 창 안. 반응 세션이 0 이하로 지나면 관문이 풀린다(후보는 살아 있고 다음 판단에서 다시 본다 — "미루거나"). 거래일은 러너의 거래소 달력(`TradingDayVerdict`), 달력 밖 날짜는 평일. 30일 넘게 남은 일정은 세지 않는다(창 밖, 틱 비용).
- 관문(새 진입만): `g19c8` `GATE_EARNINGS_AHEAD{date,hour,source}` — 시장이 관문 대상(US 기본 켬, KR 기본 끔)이고 발표일이 정해진 다음 일정이 창 안이면 거부(CAPITAL_DENY, `WATCH_GRADE_NOT_ADMITTED` 로 관찰 목록 유지). AI 예외가 꺼져 있으면(기본) AI 판정과 관계없이 거부하고 AI 의 `earnings_view` 를 사유 문장에 적는다(측정용). 예외가 켜지면 FINAL + 반응 UP + 확신 MID 이상만 진입, 그 밖의 FINAL 은 `g19c9` `AI_EARNINGS_DEFER`. 모르는 날짜 · stale 에 창 안 일정 없음 · 추정일만은 거부하지 않고 자본 링크에 `earnings_date_missing__<CAUSE>`(실적 없음이 아님), 창 밖 다음 일정은 `earnings_next_sessions`, 관문 끈 시장의 창 안은 `earnings_in_window_ungated`. 오래된 읽기가 창 안 날짜를 말하면 그 날짜로 거부한다(가장 나은 날짜, 좁히기만 — 지시의 'stale → 거부 안 함'은 창 안 일정이 없는 stale 로 읽음). 카드 없는 초안(PB-EVT 등)도 같은 관문. 걸어두기 패스는 그런 후보에 자리를 주지 않는다(틱 줄 `earnings_held`). 보유 로트의 관리 · 손절 · 보호 청산 · 다리는 읽지 않는다(`request.rs` 가 추가 매수 요청에서 두 술어를 거짓으로 답함).
- AI(`report/select`): 후보 묶음에 실적 구획(`ERN-NEXT` 일자·시점·출처·분기 · `ERN-DAYS` · `ERN-SESSIONS` · `ERN-WINDOW` 창 안/밖/모름 · `ERN-EPS-EST` · `ERN-REV-EST` · `ERN-EPS-REVISION`/`ERN-REV-REVISION` 저장 읽기 사이 변화 % · `ERN-Q1..4-SURPRISE` · KR 추정이면 `ERN-EST`), 모르는 날짜는 읽지 못한 입력 줄. 답 양식에 `earnings_view {expect BEAT|INLINE|MISS|UNSURE|NO_EVENT, reaction UP|FLAT|DOWN|UNSURE|NO_EVENT, confidence LOW|MID|HIGH, reasons, event_date}`(필수 칸, 창 밖은 NO_EVENT). 창 안이면 검사기가 ERN- 근거를 단 판단을 요구(`EARNINGS_VIEW_MISSING`/`EARNINGS_VIEW_UNSOURCED` → 한 번 다시 쓰기, 그래도 틀리면 판단만 버리고 검수는 유지). 러너 파일 행(`ai_selection.v1` `earnings_view`, 없으면 생략 — 옛 파일 그대로 읽힘)에 기록. 지시문(`candidate_review.md`)에 한국어 규칙 추가. 묶음 판 `ai-facts.2026-11-04.3`, 검사기 `ai-selection-checker.2026-11-04.2`(재검수 키가 바뀜).
- 보유: 러너가 틱마다 열린 로트의 5세션 안 일정을 계산해 `SHADOW_RUNNER_TICK` 줄에 `LOT_EARNINGS_AHEAD{date,hour}` 를 로트·일정마다 한 번(`RunnerLogMemo`). `lot_note` 표의 kind CHECK 가 ENTRY/EXIT/STOP_RAISE 뿐이라(새 kind = runtime.sqlite 표 재구성) 표에는 넣지 않았다. 데스크 보유 이벤트(`ui.runtime_holding_events.v1`)의 실적 축: US 는 earnings_events.v1 의 다음 확정 일정(시점 · 출처 · 컨센서스 · `days_ahead` · 7일 안 `ahead_flag`)과 `earnings_today`, KR 은 IR 일자가 있으면 정기보고서 추정 대신 그 날짜.
- 캘린더(정민님 11-03 '내 종목 + 실적만'에 '11.03 일정 없음'): 미국 실적 행이 시장 전체 14일 Finnhub 순서의 앞 40행(`us_market_brief` `EARNINGS_CALENDAR_LIMIT`)이라 보유 종목이 잘렸다. 이제 목록 구성원(보유 · 후보 · 관찰 · 관심)의 실적 행은 earnings_events.v1 에서 — US 는 확정 일정(시점 · 출처 · 컨센서스), KR 은 IR 일자가 정기보고서 추정을 대신(한 종목 한 행). 브리프의 시장 전체 US 행은 US 파일을 못 읽을 때만(한 빌드 한 원천). 브리프 자체의 '다가오는 시장 실적' 40행은 그대로.
- 설정: `runner.earnings` = `{window_sessions 2, us_gate true, kr_gate false, ai_exception false}`(deploy.toml → `deploy init` → shadow_config, 없으면 기본값; window 0..=10).
- 사유 코드: `gate` 소유 `GATE_EARNINGS_AHEAD`(args date · hour · source), `AI_EARNINGS_DEFER`(name_exempt — AI 판정 철자). 데스크 사전 `reasons.v1.json` 재생성. 판정표 `g19c8`/`g19c9` + 술어 `entry_earnings_ahead`/`entry_ai_earnings_defer`. `PLAYBOOK_ENTRY_RULE` 손대지 않음.
- 시험(맥): `stock-strategy` `earnings`(창: 오늘 장전 지남 · 오늘 장중/장후 · 다음 세션 전부 · 그다음 장전만 · 금요일 장후 → 월요일 · 토요일 날짜; SHOP 11-02 거부 → 11-03 해제; AI 예외 끔=FINAL+UP 도 거부, 켬=UP+MID 진입 · UP+LOW/UNSURE/보기 없음 보류 · 판정 없음 거부; KR 미관문 = 진입+기록; 창 밖 · 모름 · stale · 추정만 = 진입; KR IR 시각 → 시점), `stock-host --lib earnings_events`(SHOP 읽기 2회 → 개정 · 4분기; KR IR 일자 우선 · 정정 대체 · 기한 estimated; 원천 없음 → MISSING 을 적고 읽는 쪽은 `EARNINGS_SOURCE_NOT_READ`), `tests/plan.rs` `an_earnings_event_in_the_window_defers_a_new_entry`(판정 없음 거부 · FINAL+UP 예외 끔 거부 · 예외 켬 진입/UNSURE `AI_EARNINGS_DEFER` · 창 밖/모름/미관문 진입과 자본 링크 기록), `report::select` `an_earnings_view_is_required_in_the_window_and_dropped_when_it_fails`, `tests/surface_briefing.rs` `a_member_with_an_announced_earnings_event_is_a_calendar_row_on_its_date`, `desk_projection::holdings` `a_us_holding_shows_its_next_announced_earnings`, 보유 이벤트 골든 3개 재생성.
- 하지 않은 것(04:00 마감): ① KR 잠정실적 공시 패턴(직전 같은 분기 잠정실적 접수일로 추정) — KR 관문이 꺼져 있어 진입에 영향 없음. ② 위험 표지(최근 4번 반응 중 −1 ATR 이하 횟수 → P(갭 ≤ −1.5 ATR) 10.5/16.8/20.8/23.7 %) — 과거 반응일(US 8-K 2.02 일자)과 그날 시가 · ATR 을 묶음/보유 축에 읽어 올 경로가 아직 없음. ③ P1-9 측정에서 창 안 판정 분리 집계 — 판단은 `ai_selection.v1` 행에 기록되므로 나중에 묶을 수 있음. ④ 이미 걸린 지정가의 시계 철회 — 창 판정은 세션 단위라 같은 세션 안에서는 파일이 장중에 바뀔 때만 달라지고, 걸어두기는 DAY 지정가라 다음 세션 배치에서 다시 판단됨(새 주문 경로 없음). ⑤ 자본 순위의 보유 몫(`hold_request`, 미리보기 카드)은 실적을 읽지 않아 창 안 후보가 현금 순위를 잡을 수 있음(주문은 관문이 막음). ⑥ 시장 판독 지시문의 '이번 주 S/A 실적' 줄. ⑦ 미국 클래스 주식 표기(BRK.B ↔ BRK/B) 대조 없음.
- 지시와 다른 점(리드 확인 필요): 일정 읽기가 오래됐어도(stale) 그 읽기가 창 안 날짜를 말하면 거부한다 — 지시는 'stale → 거부 안 함'이지만 그 날짜가 가장 나은 날짜이고 좁히기만 하므로 창 안 일정이 없는 stale 만 `earnings_date_missing__EARNINGS_SOURCE_STALE` 로 통과시킨다. `EARNINGS_DATE_MISSING` 은 데스크 사유가 아니라 자본 링크 태그 · AI 묶음의 읽지 못한 입력 줄로 남긴다. 걸어두기형 후보가 실적으로 자리를 못 받으면 데스크 장부에는 `GATE_EARNINGS_AHEAD` 가 아니라 `CANDIDATE_RESTING_UNSEATED`(AI 자리 거름과 같은 모양)로 보이고 이유는 틱 줄 `earnings_held` 에 있다.
- 보호 청산 시험: 지시 목록의 '오늘 밤 실적이 있는 보유 로트의 보호 청산이 나감'은 러너 수준 시험으로 넣지 않았다 — 러너 리그의 `data_state` 가 프로세스 공용 임시 폴더(`<temp>/state`)로 풀려 병렬 시험이 서로의 파일을 읽는다. 보장은 구조다: 관문은 `below_threshold`(새 진입)에만 있고, 보유 관리 · 청산 경로는 `Sources::earnings` 를 읽지 않으며, `request.rs` 가 추가 매수 요청에서 두 술어를 거짓으로 답한다.
- 설치 뒤 첫 확인: ① desk-collect 첫 실행 뒤 `data/state/earnings_events/{US,KR}.json` 생성(US 종목 수 · `sources` OK). ② 08:14 국장 AI 배치 — 답 양식에 필수 객체(enum 셋)를 더했으므로 `AI_API_ERROR`(스키마 400) · `AI_CHECK_FAILED` 가 몰리면 양식 문제: 한 줄 대처 = `earnings_view` 를 `required` 에서 뺀다. ③ 미장 배치에서 창 안 실적 후보가 자리를 못 받고(틱 줄 `earnings_held`) 장중 발화가 `GATE_EARNINGS_AHEAD` 로 거부되는지, 보유 로트(AIG · CVS · ELF · ARW · OUT · OXY)의 `LOT_EARNINGS_AHEAD` 가 틱 줄과 데스크 보유 이벤트에 한 번씩 보이는지.
- 알림 센터(`surface_http/runtime/alert_feed.rs` ② `EARNINGS_D1`, 보유 일정 축을 그대로 읽음): KR 패턴 행에 더해 모든 시장의 확정 일정 행(`estimated = false`) — 미장 보유 종목도 발표 전날 · 당일 알림. 미장 공백(`US_EARNINGS_SOURCE`)은 US 파일을 못 읽을 때만. 골든 `alert_feed_us.json` 재생성. 데스크 용어집 `entry_earnings_ahead` · `entry_ai_earnings_defer` · `US_EARNINGS_SOURCE`. P1-9 측정(`stock-analysis ai_measure`): 실적 판단이 있는 판정을 HEAD `earnings_in_window`(`<등급> expect=… reaction=… conf=…`)로 따로 센다.
### 측정 기록 11-03 밤 (정민님 요청: 알파스퀘어 신호 · 실적 · 갭 · 다리) — 결과 폴더 = 스크래치패드 research/gap1103/
- 알파스퀘어 5신호(정의: TRIX(12,9) 교차 · TRIX 0선 · 이격도 SMA60 95↑/105↓ · 볼린저(20,2) 하단 재진입 · Stoch Fast(14,3) 교차, 공식 블로그·화면): 단독(다음날 시가, 비용 차감, 랜덤 진입 대비) 볼린저만 양(KR +2.31 % [+1.36, +3.26] · US +1.04 % [+0.49, +1.59]), 이격도 US 약함, TRIX 둘·Stoch 버림. 알파스퀘어 '종목별 수익률 1위 전략'(43전략 × 600봉 사후 선택)은 워크포워드에서 표본 안 +56 %/+38 % → 다음 60봉 −2.7 %/−0.4 %, 고정 규칙 하나보다 못함 = 사후 선택 편향.
- 볼린저를 우리 셋업으로(시험 T: 배포 기하 X′=min(X,E−1ATR) · H=X′−1ATR · V2 2:1:1 · 계획당 순 R): KR 청산까지 −0.049 [−0.091, −0.006] · US 5일 −0.064 [−0.092, −0.036], 상승추세 조건도 같음, 기존 셋업과 54–65 % 겹치고 안 겹친 몫도 0 이하 → **넣지 않음**. 단독 우위는 손절 없이 상단 밴드까지 40–45봉 보유에서 나옴(다른 청산 모델 — 넓은 손절·밴드 청산 전략은 별도 연구 후보).
- 이격도>105 · TRIX>0(KR 양)은 추세 강도의 재표현 — 상승추세·63일 상대강도·52주 고점 근접도 통제 시 0. 52주 고점 근접도가 KR +0.73 [+0.49, +0.96] · US +0.46 [+0.21, +0.71](단위당)로 남음 = P 카드 high52w_nearness 줄(카드 점수 측정 strat1104b 에서 가중 판단).

### 측정 기록 11-04 새벽 (오염 정리 뒤 — 결과 폴더 = 스크래치패드 research/strat1104a·strat1104b·gap1103)
- **재생 자료 오염**: setup_events(scan-setups.2026-10-18.8)는 스캔 시점(11-01) 기업행위를 소급한 조정 가격, lake canonical D1 은 무조정 — 둘을 섞은 연구 재생(legs_sim·q12·preentry replay)이 분할 전 행에서 R 최대 +470. 영향 261종목(US 207 · KR 54, 예 BKNG 25:1 04-06). 거르개 = 기록 종가가 lake 와 0.2 % 넘게 다른 행 제외. 실가동 노출 오늘 없음(러너 일봉·시나리오는 같은 조정 기준, 보유 로트는 권리락일 재조정) — 남은 틈: 체결 전 후보의 시나리오가 권리락일에 다시 안 만들어짐 → O-21.
- 오염 정리 뒤 바뀐 판정: US 기준선 d5 +0.054 → −0.030 · KR 박스 하단 제외 근거 사라짐(CI 0 포함 — 정민님 승인했던 제외 취소) · US 깊은 다리 (b)(c) 이득 사라짐(10-29 규칙 유지 그대로) · US C8 청산까지 양 사라짐 · KR D3 음 그대로(거르개 진행).
- 실적(US): −1R 이하 비중 18.5–18.7 % vs 7.3 %, 갭 관통 8.6–13.4 %(−0.94…−1.38R) 그대로, 평균은 이벤트 앞이 더 높음(k 0–2 +0.044R [−0.010, +0.097], k 1–5 +0.058R [+0.002, +0.115]) → 정민님 11-04 00:2x "막지 않고 표시·기록만": 관문 코드는 두고 기본 꺼짐. 보유 규칙 그대로.
- 선정력(현 기하): US PB_BRK·PB_BRK_PB · KR E1/E2/E4 모두 시험 T 불합격, 기준선(T4 눌림)도 불합격(d5 US −0.030 · KR −0.029) — 계열끼리 가르지 못함. TP1 이 돌파 직전 로트에서 피벗에 걸림(US 99.8 % · KR 100 %)이나 옮겨도 효과 없음(US +0.015 n.s.). E 가 전일 종가 위: 재생 차이 없음 → pre_open 전향 측정.
- 카드 줄: 합성 IC ≈ 0(KR +0.014 · US +0.024). 죽은 줄 = 구조적 UNKNOWN 82–100 %(base_* · m5_reclaim · rvol_tod · rs_3m_vs_sector · vwap) + 거의 상수(zone_evidence · adverse_clear · catalyst_filing · next_resistance_r). pullback_volume_ratio 는 카드와 반대 방향(마른 눌림이 더 나쁨, 두 시장·두 반기). 남는 신호 = 52주 고점 근접도(KR +0.73 · US +0.46 단위당) · US 이격도(60)>105(추세 통제 후 청산까지 +0.069 [+0.032, +0.106]). → 카드 재설계(죽은 줄 제거 · 반대 줄 뒤집기/0 · 근접도·US 이격도 가중)는 사전등록 + 워크포워드 뒤.
- 지지·저항 강도: 띠 터치 KR 107,692 · US 392,612 — 강도 십분위 차이 없음(US 반대), 배포 문턱 4.159 는 지지 띠 70–77 % 가 이미 넘음, 0.5 ATR 병합도 개선 없음. FVG 를 다리·TP1 근거로: 불합격. C8 순위 상향: KR 조건부(홀드아웃 CI 0 포함), US 불합격.
## 8. 작업자 wk/ovh-ai (11-03 밤 — 리드 지시: 미장 AI 선정 마감 초과)

#### 세부 — O-19 AI 선정이 마감 안에 다 못 봄 (미장 11-03: 71 중 39 검수 · 32 `AI_TIMEOUT` · PM 실패)
- **실측(읽기 전용 `data/state/ai_selection.sqlite` — 묶음 `stored_at_us` = 묶음 끝, review_id 시각 = 호출 시작, `decided_at_us` = 끝, `check.seconds`)**: 미장 11-03 22:06:00~22:27:36 KST(마감 22:20). 시장 판독 62.8 s 동안 묶음 0(코드: 판독을 기다린 뒤에야 후보 작업을 띄움). 첫 묶음 끝 +173 s(차가운 3개 동시), 그 뒤 묶음 끝 간격 평균 16.0 s · 중앙 5.7 s → **슬롯 3개 기준 종목당 ≈48 s**. 묶음 끝 → 호출 시작 대기 평균 0.0 s(최대 0.1) · 호출 평균 39.3 s(중앙 35.2 · 최대 68.9, 리뷰당 1.08 호출) · 동시 호출 평균 2.33 · 최대 5 / 10 → **처리량 3.6/분 = 묶음 3 ÷ 48 s(3.75/분), 호출 쪽 한계(10 ÷ 39 s ≈ 15/분)의 1/4 — 묶음이 병목**. 32건은 모두 시작 직후(t≈0) 마감 검사를 통과한 뒤 묶음 대기열에 서 있다가 마감 7.5분 뒤(마지막 묶음 +1,296 s)까지 묶음을 다 만들고 나서 호출 단계에서 거부됐다(`AI_DEADLINE_PASSED`). 11-02 01:15 미장(조립 p2/p3 전)도 시작 간격 15.6 s — 조립은 원인이 아니다.
- 국장 11-03 08:14(동시 8): 58 검수 376 s = 9.2/분, 호출 평균 48.0 s · 동시 평균 7.40 / 최대 8 → **호출 쪽 한계**(묶음 ≤ 17 s, 시작 간격 5.8 s). 시장 판독 104.6 s, 전체 556 s. 지금 국장은 08:33 시작 · 08:44 마감 = 660 s 창이라 여유 ≈1.7분.
- PM 단계 호출 12.9~26.4 s(5회, 최종 53개가 가장 김). 시장 판독은 9번 모두 다시 쓰기(호출 2회) 62.8~127.1 s — 첫 답 검사 실패 원인은 이번에 보지 않음(남은 일).
- 원인(코드): 묶음의 회사 사실(`bundle::build_assembling` → `DocMode::Assembling`)이 종목마다 1단 스냅샷을 통째로 새로 디코드(`Snapshot::load` — 데스크 10-11 실측 US 디코드 570 MB · KR 110 MB). 3개 동시 = 그 디코드 3개(최대 상주 ≈1.7 GB 추정, 미측정). 종목별 고유 비용이 아니라 같은 디코드의 반복이다. 48 s 중 디코드 몫은 따로 재지 못함(Windows 실행 파일 실행은 허용 밖) — 아래 기록이 11-04 실행에서 처음 잰다.
- **고친 것**:
  | 부분 | file | 내용 |
  |---|---|---|
  | 스냅샷 공유 | `report/bundle/sources.rs` `DocMode::shares_snapshot` | AI 읽기(조립)도 프로세스 공유 캐시(`UniverseCache`, 데스크와 같은 길) — 한 실행에 한 번 디코드, 세대가 바뀌면 새로. 리포트 작업자(캐시 없음)는 그대로. 데스크 insight 도 데스크가 이미 들고 있는 스냅샷을 씀 |
  | 판독과 묶음 겹치기 | `report/select/facts.rs` `with_market_read` · `mod.rs` | 묶음은 시장 판독 없이 시작부터 만들고, 판독 호출이 끝나면 그 항목을 덧붙임 — 판독과 같이 만든 묶음과 글자·해시까지 같음(시험). 저장된 검수가 있는 후보는 판독을 기다려 국면으로 재사용 판정(11-02 규칙 그대로) |
  | 순서 | `mod.rs` `standing` · `review_order` | 러너 `hot_demand.v1.json`: ① 걸어두기 자리(`pre_open_seats` — 러너 `resting_rank` 의 결과: 1.5 ATR 안 먼저 · 표준 순서 · 업종 상한, KR 08:00 / US 08:00 ET 부터) ② 진입선이 종가에서 1.5 ATR 안(`distance_atr_milli` ≤ `RESTING_REACH_ATR_MILLI`, 러너 `hot_set::atr_milli`) ③ 나머지, 각 묶음 안은 행 순서(S→A→B·점수). 묶음 자리를 이 순서로 하나씩 받고(선착순 세마포어) 호출 자리는 묶음이 끝난 순서 → 잘리면 끝쪽이 잘림. 파일 없음·못 읽음은 `AI_ORDER.read` 에 사유, 행 순서로 |
  | 동시 묶음·메모리 문 | `mod.rs` `BundleGate` · `config/ai_selection.v1.json` `bundles_at_once` 6 | 3개(`BUNDLES_FLOOR` — 11-03 에 종목마다 통디코드로 돌고도 버틴 수)까지는 문 없이, 그 위는 프로세스 상주(working set) < 리포트 작업자 상한(`company_report.v1.json` `worker.rss_cap_mb` 600) + 공유 스냅샷(캐시 census `bytes`, 한 번만 셈)일 때만 — 디코드 뒤 working set 이 안 내려와도 11-03 보다 느려지지 않음. 기다린 수 기록 |
  | PM 몫·마감 | `mod.rs` `bundle_admits` · `call_admits` · `settle_reviews` · `rank_late`, `pm_reserve_s` 90 | 마감 − 90 s(= 컷오프)부터 새 첫 호출 없음, 묶음은 "이번 실행 평균 묶음 + 호출"이 컷오프 안에 못 끝나면 안 만듦(호출 평균 전엔 45 s). PM 은 컷오프에 그때까지 온 판정으로 시작, 이미 나간 호출은 마감까지 받아 그 최종은 PM 순위 뒤에(세션의 저장된 PM 강등은 이어받음, 올리지 않음). 마감까지 안 온 이름 = `AI_TIMEOUT` `UNFINISHED` |
  | 기록 | `AI_REVIEWED`·`AI_REUSED`·`AI_MISSING` · `check.timing` · `AI_SELECT_DONE.schedule` | 리뷰마다 `bundle_wait_ms`·`bundle_ms`·`read_wait_ms`·`queue_ms`·`call_ms`·`tier`·`late`, 누락은 멈춘 단계 `stage`(`BEFORE_BUNDLE`·`BUNDLE`·`BEFORE_CALL`·`CALL`·`CHECK`·`STORE`·`UNFINISHED`). 끝에 묶음·호출 n/평균/최대, 상주·최대 상주·private MB, 공유 스냅샷 MB, 문 대기 수, 컷오프 도달·늦은 판정 수, 순서 집계 |
- **기대 처리량(추정, 측정 아님)**: 호출 상한 10 ÷ 39~48 s ≈ 12.5~15/분(첫 호출은 캐시 데우기로 혼자). 미장 71: 공유 뒤 남는 묶음 비용이 10 s 면 판독 63 s 동안 묶음 ≈37개가 끝나 있고 호출 쪽이 한계 → 끝 ≈6.7분(컷오프 12.5분). 공유가 효과 없어 48 s 그대로여도 동시 6이면 7.5/분 → 끝 ≈10.5분. 국장 58: 판독 105~127 s 안에 묶음 대부분, 호출 쪽 한계로 끝 ≈7.8분(컷오프 9.5분) — 국장은 호출 동시 수가 다음 한계.
- **안 한 것과 이유**: 실행 밖 미리 만들기(07:30 ET·저녁 묶음 저장 → 재사용 키) — 측정이 종목별 고유 비용이 아니라 공유 가능한 디코드 반복을 가리키고, 07:30 묶음은 07:30~08:06 프리마켓 8-K·실적 발표(SHOP 11-03, O-17 의 창)를 놓쳐 신선도 패치 목록이 커진다 → 실행 안에서 판독과 겹치기로 대신. 그래서 '시나리오 판본이 미리 만든 묶음을 무효화' 시험은 없다(묶음은 언제나 실행 안에서 그때의 행으로 만든다; 검수 재사용은 판본이 바뀌어도 같은 키 — 11-01 규칙 그대로). 종목별 `ReferenceBook` 새로 읽기·`read_series` — 11-04 `bundle_ms` 가 공유 뒤에도 ≥ 20 s 면 다음 대상. `parallel_calls` 상향 — API 속도 제한 실측 없이 안 바꿈.
- **시험**(`report::select`): `the_review_order_is_the_runners_seats_then_reach_then_the_rest` · `the_runners_hot_demand_says_its_seats_and_reach`(다른 시장·보유 로트·1.5 ATR 밖·거리 없음 제외, 파일 없음 사유) · `a_build_or_a_call_that_cannot_end_in_time_does_not_start`(컷오프 08:18:30 EST, 평균 추정) · `the_memory_gate_holds_a_build_only_over_the_ceiling_past_the_floor` · `the_pm_pass_starts_at_the_cutoff_and_a_late_final_ranks_after`(컷오프에 PM 2개로 시작 · 늦은 최종 3위 · 저장 강등 이어받음 · 안 온 이름 `AI_TIMEOUT`) · `the_facts_are_built_in_the_review_order_and_none_past_the_cutoff`(슬롯 1개로 C·A·B 순서, 판독 전 호출 0, 보낸 묶음에 `MR-REGIME`, 컷오프 뒤 묶음 0) · `facts::the_market_read_laid_on_after_is_the_facts_built_with_it` · `config::the_scheduling_keys_default_when_absent` · `sources::the_ai_read_shares_the_stage1_snapshot` · 기존 `a_second_batch_of_the_same_key_makes_no_call`(새 서명).
- 맥 `ovhai-1`·`ovhai-2`(5811b081f): `stock-host --lib report::` 104 통과(새 시험 9 + 바뀐 1 포함, 이름 확인) · `surface_http::runtime::ai_` 23 통과 · `report::select::tests` 15 를 3번 반복 모두 통과(시각 의존 시험 둘 포함) · clippy 의 이 파일들(`report/select`·`bundle/sources`) 진단 0 · rustfmt 통과. Windows 실행 파일 미검증(설치 뒤 첫 실행이 첫 실측).
- 설정 키 두 개는 선택(없으면 6 · 90) — 설치 전 바이너리가 본 트리 설정을 직독해도 그대로 읽힌다(모르는 키 무시).
- 설치 뒤 확인(11-04 22:06 미장): `AI_SELECT_DONE.schedule` 의 `bundle.mean_ms`(공유 효과)·`rss_peak_mb`·`snapshot_held_mb`·`rss_gate_waits`, `AI_ORDER.seated`, 누락 0 또는 끝쪽 `REST` 만.
## 8. 작업자 wk/ovh-r5 (11-03 밤 — 리드 지시: 기동 뒤 미리보기 없는 대기 후보)

#### 세부 — O-20 재기동 뒤 '미리보기 없음' 대기 후보는 장전 걸어두기에 못 든다
- 증거(`C:\stock\logs\stack.log` `SHADOW_RUNNER_TICK` `resting`, 16:37 기동 뒤 첫 미장 장전 일괄 22:25 KST): `{"market":"US","resting":20→19,"planned":8,"drafted":18→2→0,"no_preview":9,"stock_graded_out":116,"ai_graded_out":0→28}` — 대기 후보 9개가 미리보기가 없어 자리 판정조차 안 됐다. **9개가 어느 후보인지는 기록으로 가릴 수 없다**: 걸어두기 줄은 `no_preview` 수만 남기고(사례 없음), 등급 미달 주차는 메모리에만 있으며, `candidate_day` 는 A·B 등급 카드만 적고, 러너의 `candidate_lists` 는 아무 곳에도 게시되지 않는다. 그래서 이번 수정에 사유·사례 기록을 같이 넣었다.
- 원인(`runner.rs`): 미리보기(`list_previews`)·순위 기초(`rank_basis`)는 그 종목의 **기동 뒤 첫 전달된 화면**의 미리보기 사실(`note_list_views`: 국면·폭·층·합류 4개)이 있어야 계산된다. 기동 화면(Boot step 6)은 열린 후보가 있는 종목을 일부러 빼고(재기동이 같은 결정을 다시 내리지 않게), 후속 화면(follow-up)은 `OBSERVING` 후보만 받으며, 부팅 재생(`seed_today`)의 화면은 버려진다. 그래서 대기(`SCENARIO_READY`) 후보의 종목은 **새 사실(봉·체결·일봉)이 와야** 미리보기를 얻는다. 오늘 밤 미장 11-02 일봉은 20:20 KST 에 들어왔지만 universe 2,470 중 1,115 종목분뿐(`SHADOW_DAILY_FEED` gen 37)이었고, 장전 체결이 없는 종목은 그 뒤에도 화면이 없었다.
- 국장 08:45 일괄도 같은 틈이 있다. 오늘(11-03) 08:45 일괄은 이 기록을 남기기 전 바이너리라 확인할 수 없다(`resting` 줄은 16:37 설치부터). 저녁에 기동하면 다음 날 08:15 KRX 일봉이 화면을 실어 오므로 대부분 메워지지만, 그날 일봉이 없는 종목, 그리고 **08:15~08:45 사이에 기동하면 국장 전 종목**이 미리보기 없이 일괄을 맞는다. 미장은 20:20~22:25 사이 기동이 같다.
- 수정(`Runner::fill_list_view_facts`, `refresh_list_previews` 첫머리): 대기 후보가 있는데 미리보기 사실이 없는 종목은 공통 진실의 그 시각 화면(`composition.view` — 기동 화면·관문 미리보기와 같은 읽기)으로 사실을 채운다. 미리보기·순위 기초에만 쓰고 스캔의 진입 단계에는 주지 않는다(기동 화면 원칙 유지). 뒤에 전달된 화면이 오면 그것으로 바뀐다. 미리보기의 의미(카드 함수·키·입력)는 그대로다 — 끊김 없이 돈 러너가 들고 있던 마지막 화면 사실 대신 지금 사실을 쓴다. 화면을 못 읽으면 `LISTS_PREVIEW_VIEW_UNREADABLE`(이유와 함께, 다음 갱신 때 재시도).
- 기록: 걸어두기 줄에 `no_preview_why`(코드별 수와 사례 3개) — 패키지 판본이 활성 아님(`LISTS_PACKAGE_VERSION_NOT_ACTIVE`), 점수 공급 거절(`LISTS_PREVIEW_SUPPLY_REFUSED`), 화면 못 읽음(`LISTS_PREVIEW_VIEW_UNREADABLE`), 아직 계산 안 됨(`LISTS_PREVIEW_NOT_COMPUTED`). 사유 등록: `lists.toml` `LISTS_PREVIEW_VIEW_UNREADABLE`.
- 시험: `tests/runner_setups.rs` `a_restarted_runner_rests_a_seated_candidate_with_no_new_tape`(C4 쌍을 E 에 건 뒤 장 마감으로 끝내고, 저녁에 러너를 다시 띄우고, 그 종목 체결 없이 다음 날 08:45 일괄 → `no_preview` 0, E 에 다시 건다). **한계**: 이 픽스처의 일봉 피드는 기동 뒤 첫 틱에 그달 D1 행을 다시 실어(맥 ovhr5-1 실측: 첫 틱 `views` 38) 종목 화면이 온다 — 실가동 국장과 같은 모양이라 회귀 방지는 되지만, 미장 모양(기동한 달 파티션에 그 종목 행이 없고 체결도 없음)은 이 픽스처로 만들 수 없어 채우기 경로 자체를 가르는 시험은 아니다. 처음엔 '화면 0' 전제를 단언에 넣었다가 맥에서 깨져 확인됨. `shadow_config.rs` 단위 `the_resting_line_names_why_a_candidate_had_no_preview`(코드별 묶음·사례 3·빈 경우 키 없음). '데이터가 정말 없는' 후보를 러너 단계 시험으로 만드는 픽스처는 없다 — 화면 읽기 실패는 방어 경로라 줄 단위 시험만 있다.

#### 세부 — O-21 체결 전 후보의 시나리오는 기업 행위(권리락·분할 기준일)를 지나도 옛 가격 기준
- 근거(조사자, 읽기 전용 — `scratchpad/research/strat1104a/basis/` `mismatch_symbols.csv` 261종목 · `live_check.csv` 848행): 후보의 E·X·H 는 만들 때 레인의 가격으로 얼고, 기업 행위가 레인을 새 기준으로 바꿔도 다시 만들거나 닫지 않는다(`discovery/scenario.rs` 는 D1 정정 `s4` 만 재구성). 보유 로트는 LIVE-12 가 장부를 새 기준으로 옮긴다. 큰 분할은 우연히 막히지만(D10 장전 시가 ≤ X 판정, KRX 가격제한폭 — 미확인), 0.8~0.95 계수(무상·유상증자)나 장전 예상가가 없는 미장 종목은 시장보다 훨씬 위에 옛 기준 매수 지정가가 걸릴 수 있다. 11-03 밤 `live_check.csv` 에서 E 가 직전 일봉 종가보다 15 % 넘게 높은 미장 후보는 4건(TER +15.7 % · APPS +17.6 % ×2 · NSSC +22.2 %) — 그것이 기업 행위 때문인지는 미확인(이번 수정의 시험 대상이 아니다).
- 수정(`runner/basis_moved.rs`, 결정 틱마다 스캔·걸어두기 일괄보다 먼저): 열린 체결 전 후보(`WATCH`·`ARMED`·`TRIGGERED`·`ORDER_PENDING`)마다 그 종목의 가격 기준을 바꾸는 기업 행위(`corporate_actions.v1` 원장 — 가격 기준 책이 읽는 그것, `PriceBasisBook::basis_moves`: 분할·병합·무상증자·무상감자·유상증자·인적분할, 현금 배당 제외)를 본다. 기준일이 시나리오를 만든 거래일(준비 시각의 시장 현지 날짜) 뒤이고 오늘까지 시작됐으면:
  - 대기 진입 주문이 걸린 후보(`ORDER_PENDING`): 관리가 그 주문을 거두고(`LADDER_ENTRY_BASIS_MOVED`, `ManageRuntime::withdraw_basis_moved`) 후보를 닫는다 — 손절선 도달 때 대기 진입을 거두는 기존 경로와 같은 움직임. 보유가 있는 로트는 건드리지 않는다(LIVE-12 몫). 매도 없음.
  - 그 밖: 바로 닫는다 — `STRUCTURE_LOST`, 닫기 코드 `SCENARIO_BASIS_MOVED`, 근거 `ca:<종류>:<기준일>:<가격 계수>`. 스타터 로트의 계획 다리는 지워지고 아무것도 팔지 않는다(`THESIS_INVALIDATED` 가 아닌 까닭: 행위가 논지를 반박한 게 아니라 숫자를 무효로 만들었다).
- 다시 만들지 않고 닫는 까닭: 시나리오의 선뿐 아니라 셋업 감지 자체가 옛 레인에서 읽혔다. 새 기준 레인의 다음 화면에서 발견이 새 후보를 처음부터 만든다 — 같은 공장으로 다시 만드는 것과 결과가 같고, 뜻이 분명하다.
- 비용: 종목별 행위 목록은 시장별 가격 기준 도장(`PriceBasisBook::stamp` — 원장 다시 읽기·새로 알려진 행)이 바뀔 때만 다시 계산(`Runner::basis_moves`), 틱마다는 비교뿐. 원장이 그 종목에서 안 읽히면 닫지 않고 `CORPORATE_ACTIONS_NOT_READ`(도장마다 한 번).
- 등록: `scenario.toml` `SCENARIO_BASIS_MOVED`, `ladder.toml` `LADDER_ENTRY_BASIS_MOVED`(`CancelReason::EntryBasisMoved`).
- 시험: `tests/runner_setups.rs` `an_unfilled_candidate_closes_when_its_price_basis_moves` — C4 쌍을 09-22 에 E 로 걸고 마감으로 끝낸 뒤 그날 저녁 09-23 기준일 행위를 원장에 커밋: 5:1 분할 · 0.9 무상증자(10:9) → 09-23 첫 틱에 `STRUCTURE_LOST` + `close_code:SCENARIO_BASIS_MOVED` + `ca:<종류>:` 근거, 08:45 일괄은 아무것도 걸지 않음 / 행위 없음 → 후보 그대로, 다시 건다. `runner/basis_moved.rs` 단위(시나리오 날짜 뒤·오늘까지만).
- 남은 것: 대기 진입을 거둔 뒤 취소 확인이 오면 관리가 `Released` 를 내는데, 그때 후보는 이미 닫혀 `scan.release_order` 가 거부를 하나 남긴다 — 손절선 경로(`withdraw_invalidated_entry`)에도 있는 기존 동작이고 주문·보호에는 영향 없음(이번에 고치지 않음).

## 8. 작업자 wk/ovh-acct (11-04 새벽 — 리드 지시: 미장 수익 탭 10-30 급락)

#### 세부 — O-22 미장 모의 마감 기록이 토요일 정산 전 주문가능현금으로 낮게 적힘 (10-30 −7.4 % → 11-02 +6.8 %)
- 증상(정민님 11-04 04:4x 화면): 수익 탭 · 모의투자 · 미장 · 이번 달 "총평가 변동 +5,774.02 USD (+6.33 % · 10-30 → 지금)", 곡선은 10-30 에 깊게 꺼짐. 증권사 대회 화면은 그날 +0.22 %.
- 증거(읽기 전용 `C:\stock\state\runtime.sqlite` · `paper-execd\execution.sqlite`): `account_day` US-PAPER-1 10-30 = 91,211.65(현금 30,018.19, 읽은 때 10-30T22:50:15Z = 토 07:50 KST) · 10-29 98,520.67(현금 12,351.28) · 11-02 97,396.48(현금 14,330.64). 10-30 체결(`kis-paper:20261030:*`, execd `fills` 와 로트 사건이 같은 값): 매도 35,845.20 · 매수 10,765.20 · 수수료표 수수료 117.3458(매도 90.4327 + 매수 26.9131) → 흐름상 현금 37,313.9342, 기록 현금은 7,295.7442 모자람. 보유 평가 61,193.46 은 그대로.
- 원인: US 행은 `composition/lot_notes.rs` `composed_us_day`(source "US 합산") = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수. 모의 해외에는 달러 총평가가 없어 우리가 더한다. KIS 의 토요일 정산은 금요일 매도 대금 일부를 다음 영업일까지 주문가능현금에서 뺀다 — 07:45 KST 정산 대기(10-28 수정)는 만료 매수 보류만 잡고 이 몫은 못 잡았다. 같은 종류가 수요일에도 작게 있었다: 10-27 정정 현금 10,962.63 + 10-28 흐름 1,306.0844 = 12,268.71 인데 10-28 행 11,949.00(−319.71), 다음 날 행에서 돌아옴(10-29 흐름 75.284 대비 +327.00).
- KIS 필드로 적을 수 있나: `VTRP6504R` `output3` 에 `ustl_sll_amt_smtl`(미결제매도금액합계)·`ustl_buy_amt_smtl` 가 있고 이미 `account_totals` 로 실려 오지만, 그 블록은 원화 단위·통화 혼합(11-04 04:55 KST `paper_venue_status.json` 실측: `evlu_amt_smtl_amt` 111,919,835 · `frcr_use_psbl_amt` 0.00 · `ustl_*` 0)이고 미결제가 있던 날의 값이 기록된 적이 없어 달러 금액으로 쓸 근거가 없다. `output2` USD 행 `frcr_sll_amt_smtl` 도 파싱은 되지만 러너로 오지 않고 관측값이 없다. → 당일 흐름으로 계산하고 산식을 source 에 적었다.
- **고친 것**:
  | 부분 | file | 내용 |
  |---|---|---|
  | 미정산 매도대금 | `execution.rs` `BrokerBalanceFacts::unsettled_proceeds` · `kis_venue.rs` `us_unsettled_proceeds` | 거래일 시작 주문가능현금(`note_day_open_cash`) + 오늘 매도 − 매수(`ft_ccld_amt3`) − 수수료표 수수료(`us_flow_cash`, 미체결 보류와 같은 산식을 공유) − 주문가능현금 − 걸린 매수 보류. 0 아래로 내리지 않고(증권사 값이 흐름보다 크면 증권사 값 — 수수료표 과다·배당·전날 대금 도착) 오늘 매도액을 넘지 않음(매도 대금만 미정산일 수 있음). 매도 없는 날 0(시작 현금 불필요). 매도가 있는데 그 날짜 시작 현금이 없으면(execd 가 첫 주문 뒤 기동) `None`. 전송 변경 판정(`cash_due`)에 포함. 한 관측에 계좌 캐시 한 번만 복제(헬퍼가 참조를 받음) |
  | 마감 행 | `lot_notes.rs` `composed_us_day` · `us_day_basis` | 총평가 = Σ평가금액 + 주문가능현금 + 미체결매수 + 미정산 매도대금, 현금 = 뒤 셋, 주문가능현금은 증권사 값 그대로. 미정산이 `None` 이면 행 없음 + `BROKER_TOTAL_NOT_STATED`("정산 상태를 세우지 못함") — 정산을 확인 못 한 마감을 확정 기록으로 남기지 않는다(데스크는 그 세션을 기존대로 체결 복원값으로 보임). source(≤128자) = "US 합산 — 총평가 = VTTS3012R Σ평가금액 + VTTS3007R 주문가능현금 + VTTS3035R 미체결매수 + 미정산 매도대금(거래일 시작 현금+매도−매수−수수료표−주문가능−미체결) · 현금 = 뒤 셋" |
- **10-30 정정 기록(정민님 11-04 04:5x KST 승인 "정정 기록 추가") — 아래 값은 O-22b 에서 증권사 정산값 98,173.55 로 바뀜(흐름 추정이었음)** `scripts/ops/deploy/account-day-restatements.v1.json` 두 번째 항목, 축척 4:
  - 원래(가드) = 실행 행 그대로: 총 912,116,500 · 현금 300,181,900 · 주문가능 300,181,900.
  - 보유 = 912,116,500 − 300,181,900 = 611,934,600(61,193.46).
  - 정정 현금 = 10-29 마감 현금 123,512,800 + 매도 358,452,000 − 매수 107,652,000 − 수수료 1,173,458 = 373,139,342(37,313.9342) — 미정산 72,957,442(7,295.7442).
  - 정정 총평가 = 611,934,600 + 373,139,342 = 985,073,942(98,507.3942). 주문가능은 증권사 읽은 값 300,181,900 그대로 — 10-27 항목(주문가능 = 현금, 정산 뒤 실제로 읽힌 값)과 다르게 둔 것: 10-30 은 정산 뒤 읽은 주문가능이 30,018.19 였고 미정산 몫은 주문가능이 아니므로(고친 생산자가 쓰는 모양과 같음, 생산자는 주문 행 평균가 × 수량으로 수수료를 내 체결별 장부 수수료 117.3458 과 반올림만큼 다를 수 있음). 리드가 10-27 방식(주문가능 = 현금)을 원하면 JSON 한 줄 + 시험 단언 둘.
  - 교차 확인(O-22b 에서 정정: 기록이 있었음 — `execution_restatements` CASH #768): 11-02 정산 뒤·거래 전 현금을 적은 기록(로그·상태)은 남아 있지 않다(stack 로그 11-03 부터, execd 시작 현금은 메모리). 대신 11-02 마감으로: 정정 현금 37,313.9342 + 11-02 흐름(매도 13,209.675 − 매수 36,556.55 − 수수료 124.7773 = −23,471.6523) = 13,842.28 vs 기록 14,330.64 → 차 +488.36(증권사가 더 큼, 원인 미확인 — 배당·수수료표 차 가능). 정정 없이 이으면 차 +7,784.10. 10-27 정정에서 11-02 까지 네 세션 누적 차 +495.64.
  - 설치 적용: 단계 o.6 `stockctl paper restate-day`(파일은 릴리스 바이트와 같아야 함 — git diff 가드), 한 트랜잭션. 10-27 은 이미 같은 정정이 있어 `UNCHANGED`, 10-30 은 `RESTATED #1`. 한 항목이라도 가드가 다르면 전체 거절(경고, 아무것도 안 씀). 실행 DB 10-30 행이 가드와 같음 확인.
- 데스크 "이번 달" 기준(코드 확인 + 시험): `pnl.rs` `period_from` → `Series::before(11-01)` = 11-01 전 마지막 세션 점 = 10-30(미장 달력에 10-31·11-01 없음). 점은 `restated_point` 로 최신 정정값을 씀 → 설치 뒤 11월 시작 = 98,507.3942, 10-30 일 변동 −13.2758(급락 사라짐), 11-02 변동 −1,110.9142. 일선·월 묶음(10월 끝)도 같은 값.
- 변형 검사(`account_day` 전 행, 하루 > 3 % 움직임이 다음 세션에 되돌아간 것): **US 10-30 하나**(−7.419 % → +6.781 %). 3 % 아래 같은 종류: US 10-28(−1.46 % → +1.73 %, 그중 −319.71 이 현금 틈 0.33 %p). KR-PAPER-1 은 최대 |변동| 1.95 %(11-03), 되돌림 없음 — KR 행은 증권사 총평가(`VTTC8434R` `tot_evlu_amt`, 결제 전 금액 포함)를 그대로 적어 이 틈이 없다(`stated_day`, 우리가 더하지 않음).
- 시험: `lot_notes` `a_us_day_counts_the_sale_proceeds_the_orderable_cash_does_not_yet`(10-30 실제 값 → 98,507.3942) · 빠진 조각 표에 미정산 추가 · basis 문자열. `tests/kis_venue_us.rs` `friday_sales_read_on_saturday_state_the_proceeds_not_yet_orderable`(토요일 07:50 KST 읽기: 주문가능 + 미정산 = 흐름 현금, 매도액 상한, 걸린 매수가 틈을 가져가면 0) · `a_weekday_whose_sales_are_orderable_states_none_unsettled_and_no_opening_states_no_figure`(평일 0, 시작 현금 없으면 `None`) · `a_buy_heavy_day_states_none_unsettled_and_a_day_without_a_sale_needs_no_opening`. `tests/paper_restate_day.rs` 두 항목 · 10-27 정정 뒤 설치(10-27 `UNCHANGED`, 10-30 만 추가) · 각 가드 거절 · 파일 산식. `tests/surface_runtime_pnl.rs` `the_month_runs_from_the_last_close_before_it_and_takes_its_correction`.
- 맥 결과(`ovhacct-1`·`ovhacct-2`, cbf5675fb): `--lib composition::lot_notes` 8 통과(새 1 포함) · `--test kis_venue_us` 18(새 3) · `--test paper_restate_day` 4(새 1, 바뀐 3) · `--test surface_runtime_pnl` 8(새 1) · `--test paper_execution` 106 · `--test execd_driver` 34 · `--lib execution::` 50 · `--test day_records` 6 · `--test runner_seam` 36 — 모두 통과. `--tests --no-run` 전 시험 빌드 통과(바꾼 struct 리터럴 열 곳). clippy 의 바꾼 파일 진단 0. rustfmt: 내 줄 5곳 고침(cd274a07f, 맥 `ovhacct-3` 에서 차이 0 · lot_notes 8 · kis_venue_us 18 · paper_restate_day 4 재통과), `execution.rs:1538` `fresh` 는 기존 차이(내 변경 아님). Windows 실행 파일 미검증.
- 설치 뒤 확인: 11-05 07:45 KST 이후 US 11-04 행 `source` 에 '미정산 매도대금'과 `BROKER_TOTAL_NOT_STATED` 없음 · 11-07(토) 07:50 KST US 11-06 행이 매도가 있으면 `cash − orderable` > 0 이고 다음 세션과 뒤집히지 않음 · 그 읽기 때 `paper_venue_status.json` `account_totals.ustl_sll_amt_smtl` 값을 적어 KIS 필드 대체 여부를 판정 · 수익 탭 이번 달 = 10-30 정정값 98,507.3942 부터.
- 남은 것: ① 데스크 '지금' US 총평가(`broker_book`·`paper.rs` `us_total_eval`)는 이 몫을 더하지 않는다 — 토요일 13:00 KST(뉴욕 날짜 넘김) 뒤엔 그날 흐름이 없어 이 산식으로도 못 메움(주말 계좌 카드가 월요일 정산까지 낮게 보일 수 있음). ② execd 시작 현금은 메모리 — 장중 execd 재기동 뒤 매도가 있으면 그 세션 행 없음(정직하게 비움). ③ 11-02 +488.36 차의 원인. ④ `ustl_sll_amt_smtl` 의 통화·의미는 미결제가 있는 날 실측 한 번이면 확정 가능(다음 금요일 → 토요일 07:50 읽기).

#### 세부 — O-22b 리드 2차(11-04 05:3x): 세 틈 닫기 — 그 과정에서 위 O-22 의 정정 값과 설계를 바꿈
- **새 증거(읽기 전용 `runtime.sqlite` `execution_restatements` kind `CASH` — 러너가 원장 현금을 증권사 `VTTS3007R` 주문가능현금으로 맞춘 기록, after = 그때 증권사 값)**: 10-31 04:59:20 30,018.19(금요일 장 마감) → 토요일 아침 변화 없음(07:47 행 그대로) → **11-02(월) 07:28:01 36,980.09**(+6,961.90, 월요일 거래 23:30 KST 전) · 11-03(화) 07:29:10 14,330.64(+5,775.34) · 10-30(금) 07:47:21 12,351.28(+3,333.72) · 10-29(목) 07:36:32 11,949.00(−326.33). → KIS 모의 해외의 KST 아침 일괄은 **평일에만** 돌고 그 앞 세션을 정산한다. 토요일엔 정산이 없어 금요일분은 월요일에 들어온다. "11-02 거래 전 정산 현금" 기록이 실제로 있었다(O-22 는 못 찾았다고 적음 — 정정).
- **+488.36 의 정체**: 위 값으로 세션마다 (정산 뒤 현금 − 전날 정산 뒤 현금 − execd 체결 흐름·수수료표 수수료)를 내면 10-28 −319.71 · 10-29 +327.00 · 10-30 −333.84 · 11-02 +822.20(누적 +495.64). O-22 의 +488.36 = 10-30 −333.84 + 11-02 +822.20. 즉 **흐름 추정과 KIS 정산의 차이**이지 장부 결함이 아니다. 확인한 것: 증권사 보유 18종목의 수량·평단이 러너 장부와 모두 같음(빠진 체결 없음 · `paper_venue_status.json` vs `open_positions`), 그 사이 지급일인 배당(lake `corporate_actions` — CVS 11-02 · GFL 10-30 · NOG 10-30)은 권리일에 보유하지 않음, 수수료표(4세션 354.04)만으로는 495.64 를 못 채움(KIS 가 0 을 받아도 141.60 남음), 11-02 행은 11-03 07:29 정산값과 같음, 계좌는 달러 그대로(환율 아님). 세션별 차의 원인(KIS 의 체결별 정산 시점·수수료)은 KIS 주문 행이 저장되지 않아 더 가르지 못함. → 같은 함수에서 고친 것: **마감 행은 추정을 쓰지 않고 정산 일괄 뒤 증권사 값을 읽는다**(아래 ①), 추정은 정산 전 화면 값에만(잠정 표시).
- **고친 것**:
  | 부분 | file | 내용 |
  |---|---|---|
  | ① 정산 바닥 | `lot_notes.rs` `us_settle_floor_ns` · `runner.rs` `day_row_session` | 마감 뒤 첫 **KST 평일** 07:45(금요일 → 월요일). 뉴욕 날짜에 세션이 없는 읽기(월 07:45 KST = 뉴욕 일요일)는 마지막 완료 세션의 행으로. 금요일 행 = 월요일 정산 뒤 증권사 값(보유 + 주문가능현금), 추정 없음 |
  | ② 공유 합 | `execution.rs` `UsComposedTotal::of` · `UsTotalGap` | Σ평가금액 + 주문가능현금 + 걸린 매수 보류 + 미정산 현금 — 러너 마감 행(`composed_us_day`)과 데스크 '지금' 총평가(`paper.rs` `us_total_eval`, 계좌 카드 · 손익 · 합산 NAV · 주문 미리보기)가 같은 함수. 데스크는 집행기 기록을 같은 struct 로 읽어 부른다(두 번째 식 없음). 빠진 조각은 이름으로, 부분합 없음 |
  | ③ 미정산 현금 | `kis_venue.rs` `us_unsettled_cash`(필드 `unsettled_proceeds` → `unsettled_cash`) | 정산 바닥이 아직 앞인 세션들 — 그중 가장 이른 것의 시작 주문가능현금 + 각 세션 흐름(오늘은 지금 행으로) − 주문가능현금 − 보유 보류, 0 아래 없음, **상한 없음**(만료 매수 보류도 계좌 현금). 모든 바닥이 지나면 0(증권사 값이 정산값). 오늘 행이 있는데 오늘 시작 현금 기록이 없으면 `None` → 데스크 총평가 비움 + 사유("미정산 현금 없음 …"), 마감 행은 바닥 뒤라 영향 없음 |
  | ④ 재기동 유지 | `kis_venue.rs` `DayCash` · `keep_day_cash` · `ShadowExecd::keeping_paper_day_cash` · `local.rs` | 거래일별 {시작 주문가능현금, 그날 흐름 현금}을 execd 상태 폴더 `paper_day_cash.<계좌>.json`(`paper_day_cash.v1`, 최근 10 거래일)에 바뀔 때만 통째로 씀(임시 파일 → 이름 바꾸기), 기동 때 읽음. 못 읽거나 다른 계좌 파일이면 stderr `PAPER_DAY_CASH_FILE_FAULT` 한 번, 메모리 값으로 계속. execution.sqlite 표가 아닌 까닭: 세대(10) 올리기 = 이관·동결 DDL·골든·설치 세대 가드가 같은 날 설치에 걸림 — 계정당 한 줄짜리 상태라 파일로 충분 |
  | ⑤ 잠정 표시 | `broker_book.rs` `UnsettledUsClose::reason` · `words` | 기록 안 된 세션의 마감 뒤 그 뉴욕 날짜 읽기, 그리고 바닥 전의 뒤 날짜 읽기(주말)도 잠정. 문구: 매도 대금·만료 매수 보류가 아직 주문가능현금에 없어 세션 흐름으로 메운 값, 금요일분은 월요일 |
- **10-30 정정 기록을 증권사 정산값으로 바꿈(설치 전, 리드 확인 필요)**: 원래(가드) 그대로 · 정정 현금 = 주문가능 = **369,800,900**(월 07:28:01 정산값 36,980.09) · 정정 총평가 = 611,934,600 + 369,800,900 = **981,735,500(98,173.55)**. O-22 의 98,507.3942(수수료표 흐름 추정)보다 333.84 낮다. 10-27 항목과 같은 모양(정산 뒤 실제로 읽힌 주문가능 = 현금) — 고친 생산자가 월요일에 쓸 값과 같다. 데스크: 10-30 일 변동 −347.12(−0.35 %), 11-02 변동 −777.07, 11월 시작 98,173.55.
- 시험: `lot_notes` `a_friday_session_is_read_after_mondays_batch`(토 07:50 · 07:56 · 14:00 KST 읽기 → 행 없음, 월 07:45 → 5분 뒤 98,173.55) · 바닥 시험에 금→월 · basis 문자열 · 빠진 조각 '미정산 현금'. `runner` `day_row_session_tests`(토 07:50 KST = 금, 월 07:50 = 뉴욕 일요일 → 금, 화 07:50 → 월). `tests/kis_venue_us.rs` `friday_flows_read_on_saturday_state_the_cash_not_yet_orderable`(상한 없음 · 걸린 매수가 틈을 가져감) · `a_weekday_session_is_unsettled_only_until_its_batch_and_no_opening_states_no_figure`(목 세션: 금 05:59 KST 틈 1,000.00, 07:50 KST 0, 증권사가 흐름보다 크면 0, 시작 현금 없으면 `None`) · `a_buy_heavy_session_states_none_unsettled_and_buys_without_an_opening_state_no_figure` · **`a_restarted_execd_keeps_the_sessions_opening_and_flows`**(금요일 시작·흐름이 파일에 남고, 토요일 오후 새 execd 가 그 파일로 금요일 미정산 현금을 냄, 월 07:46 KST 0). `paper.rs` `the_us_total_adds_an_unsettled_sessions_cash_and_names_it_missing`(98,507.3942 = 61,193.46 + 30,018.19 + 7,295.7442 · 빠지면 사유) · 기존 US 총평가 시험(자릿수 = 주문가능현금 축척 4). `paper_restate_day` · `surface_runtime_pnl` 숫자 갱신.
- 맥 결과(`ovhacct-5`~`7`, 31d789561): `--lib composition::` 158 · `--lib surface_http::runtime::` 159(2 ignored, 기존) · `--test kis_venue_us` 19(새·바뀐 4) · `--test paper_restate_day` 4 · `--test surface_runtime_pnl` 8 · `--test paper_execution` 106 · `--test execd_driver` 34 · `--test day_records` 6 · `--test runner_seam` 36 · `--lib execution::` 50 — 모두 통과. `cargo build --lib --tests` 통과(경고는 기존 시험의 unused import 4). clippy 의 바꾼 파일·줄 진단 0. rustfmt: 바꾼 줄 차이 0(남은 `runner.rs` 2202·18453~ · `resting.rs` · `local.rs` 1767·3878 · `execution.rs` `fresh` 는 기존). 첫 실행에서 재기동 시험 자료 오류(토요일 주문가능현금이 금요일 흐름보다 커서 틈 0) → 20,000.00 으로 고침(5712e271f). Windows 실행 파일 미검증 — 설치 뒤 확인: 11-05 07:45 KST US 11-04 행, 11-07(토) 계좌 카드 총평가가 잠정 + 금요일 흐름 포함, 11-09(월) 07:45 KST 이후 11-06 행 = 정산 뒤 증권사 값, execd 상태 폴더에 `paper_day_cash.US-PAPER-1.json`.
- 남은 것: KIS 정산과 흐름 추정의 세션별 차(±수백 달러) — 정산 전 잠정 화면 값에만 남는다. 평일 휴장(한국 공휴일)에 일괄이 도는지는 미관측(돌지 않으면 그날 07:45 읽기는 정산 전 — 기존과 같은 위험). 위 O-22 의 '남은 것 ①②④'는 이 절로 닫힘(①은 같은 합 + 주말 잠정, ②는 파일 유지, ④ `ustl_*` 는 행에 더는 필요 없음).
## 8. 작업자 wk/ovh-strat (11-03 밤 — 정민님 23:0x 전략 감사 결정 1·2)

#### 세부 — O-18 국장 D3 거르개(S09) 사전등록 검증 — 통과 (코드 전에 기록)
- 결정(정민님 11-03 23:0x, 전략 감사 `strataudit1103/REPORT.md` 1번): D3 는 유지하되 국장 D3 신규 진입은 **3년 고점 대비 −54 % 초과 하락 또는 영업이익 적자**면 막는다. 둘 중 모르는 다리는 실패로 세지 않는다(모름 ≠ 적자). 거르개 정의 = SB-16 사전등록(`docs/research/2026-10-12-d3-filter-forward/PREREGISTRATION.md` §0·v1.1): `dd756 = T 종가 / 직전 756 완료 세션 최고 종가 − 1 ≤ −0.543` **또는** `T 이전 공개된 최신 회계연도 연간 영업이익 ≤ 0`(연결 우선 · 같은 해 안 가장 늦은 공개 · 같은 공시의 원천 행 채움) — 하나라도 참이면 적중, 둘 다 알고 둘 다 거짓이면 통과, 그 밖은 판정 불가(거르지 않음). 그 문서 §4 의 '게이트로 쓸지는 정민님이 정한다' 를 이번 결정이 정했다(전방 검증 SB-17 은 그대로 계속).
- 사전등록한 합격 기준(정민님 원문, 결과 전): 재생 KR D3(배포 기하 X′=min(X,E−1ATR), H=X′−1ATR, V2 2:1:1, cost.rs 비용, 계획당 순 R, 체결일 군집 95 % CI)에서 **걸러지는 부분집합의 청산까지 CI < 0** 그리고 **남는 D3 의 평균 ≥ 0 이거나 유의하게 < 0 이 아님**.
- 입력: 재생 계획 = 감사 하네스(`gap1103/legs/legs_sim.py`, setup_events scan-setups.2026-10-18.8, 2025-10-23~2026-10-29 사건, T4 PULL/SUPPORT/RETEST 만, 자연 V2 팔 n), **정리판**(조정 11-03 23:0x: 스캔 종가가 lake D1 종가와 0.2 % 넘게 다른 행 제외 — `strat1104a` engine·t_clean 개정 A, KR D3 24행 제외). 거르개 깃발 = 맥 계산(`ovhstrat/d3check.py`): lake KR D1 현 세대 2016-01~ 사본에서 ±30 % 가격제한 밖 종가 이동을 기업행위로 보고 이전 봉을 그날 시가/전일 종가로 맞춘 종가(조정 뷰 대용 — S1 F06 대비 적중 깃발 일치 0.9932, D3 종목 S1 lane-day 194,414행; 같은 D3 계획 604행 0.9967; 보정 없는 원 종가도 같은 판정), 연간 영업이익 = 분석 lake `fundamental_periods` KR gen-33, 공개일 ≤ T(적재 시각 컷 없음 — 백필 행이라 공개일 기준, S1·F1 과 같음; S1 F18 대비 일치 0.9992). 계수(정리 전 1,531계획): dd756 알려짐 1,392 · 영업이익 알려짐 1,466 · 깊은 낙폭 451 · 적자 316 · **적중 606 · 통과 783 · 판정 불가 142**.
- 결과(정리판, 청산까지 = 60세션 창 완전한 계획만 / d5):

| 부분집합 | 청산까지 | d5 |
|---|---|---|
| D3 전체 | −0.093 [−0.171, −0.015] n871/179일 | −0.084 [−0.132, −0.036] n1,507 |
| **적중(걸러짐)** | **−0.174 [−0.270, −0.078] n297/132일** | −0.081 [−0.141, −0.020] n583 |
| **남는 D3(통과+판정 불가)** | **−0.051 [−0.143, +0.040] n574/166일** | −0.087 [−0.139, −0.035] n924 |
| 그중 통과 | −0.066 [−0.157, +0.025] n497 | −0.088 [−0.141, −0.034] |
| 그중 판정 불가 | +0.048 [−0.200, +0.296] n77 | −0.082 [−0.191, +0.026] |
| 적중 중 깊은 낙폭 / 적자 | −0.157 [−0.271, −0.042] / −0.212 [−0.318, −0.106] | −0.061 / −0.110 |
| 적중 전반(~04-29) / 후반 | −0.095 [−0.227, +0.036] / −0.275 [−0.413, −0.137] | −0.050 / −0.093 |
| 남는 D3 전반 / 후반 | +0.122 [−0.028, +0.272] / **−0.195 [−0.294, −0.097]** | +0.002 / −0.122 |

- **판정: 통과** — 적중 청산까지 CI 상한 −0.078 < 0, 남는 D3 는 평균 −0.051 이지만 CI 가 0 을 포함(평균 ≥ 0 은 못 넘고 '유의하게 < 0 아님' 쪽으로 통과). 정리 전(오염 행 포함) 하네스도 같은 판정(적중 −0.225 [−0.317, −0.132] n320, 남는 −0.053 [−0.144, +0.039] n575).
- 숨기지 않을 것: ① 거르개는 **청산까지에서만** 가른다 — d5 는 적중 −0.081 대 남는 −0.087 로 차이 없음. ② 남는 D3 도 후반기(04-30~) −0.195 로 유의 음수, d5 전체 −0.087 유의 음수 — 거르개는 최악을 떼낼 뿐 남은 D3 를 양수로 만들지 않는다(D3 유지는 정민님 결정). ③ 검증 깃발은 대용 조정 종가로 계산했고, 운영은 SB-16 생산자의 `scrin_select__d3f_hit`(법인행위 뷰, 10-08 단면 대조 dd756 2,052/2,052 차 0)를 읽는다. ④ 재생 모집단 한계(띠 이력 없음 — 스윙 저점 대용, 카드·AI·섹터 자리 없음, KR 우선주 일부 빠짐)는 감사 보고서 그대로. ⑤ 탐색 이력: 경계 −0.543·영업이익 ≤ 0 은 S1(10-12)에서 결과를 보고 고른 값이고 10-12 이후 바꾸지 않았다. 이번 재생(2025-10~)은 S1 VAL 구간(2024-10~2026-10-08)과 대부분 겹친다 — 깨끗한 홀드아웃이 아니다. 홀드아웃은 SB-17 전방 검증(10-13~)과 설치 뒤 실가동 기록.
- 2번(국장 D1_BOX_BOTTOM 제외)은 같은 정리판에서 KR 박스 바닥 d5 −0.084 [−0.179, +0.011] · 청산까지 −0.121 [−0.255, +0.013] 둘 다 0 을 포함해 **구현하지 않는다**(조정 지시 11-03 23:0x — 정민님께는 리드가 보고).
- **구현(11-04, wk/ovh-strat → wk/ovh-next 위 wk/ovh-strat2)**: 패키지 키 `[entry] d3_filter_markets`(proto `Entry.d3_filter_markets` — 없으면 바이트 없음·JSON 생략이라 발행된 판의 해시 불변, 지문 기록 새 줄 1개만). **S09 1.10.0** = 1.9.0 + `d3_filter_markets = ["KR"]`(그 밖 같음, PM 축 같음 → 우선순위 4행 이월, `PLAYBOOK_ENTRY_RULE` 불변). 러너는 국장 종목마다 선정 실행(`scrin_select`)의 거르개를 직전 완료 세션 → 그 전 세션 순으로 읽어 카드에 싣고(아침 체인이 전 세션을 판정하므로), 계획기는 AI 관문과 실적 관문(O-17 g19c8·g19c9) 뒤 **g19c10 `GATE_D3_FILTER_HIT`**(CAPITAL_DENY 정책 행, 관찰 표지 `WATCH_D3_FILTER_HIT`)로 적중만 거부한다. 판정 불가·실행 없음·다른 쌍·미선언 판·다른 시장은 그대로 진입하고, 진입한 D3 자본 링크에 `d3_filter_clear`/`_undecided`/`_unknown`/`_unread` 를 남긴다. 장전 일괄은 적중에 자리를 주지 않는다(`RestingPass.d3_filtered_out`, 틱 줄 수). 보유 로트의 관리·다리는 읽지 않는다. 심판 표 `gate.2026-11-04.1`. 설치: `$PackageSet`·첫 시간 점검 = S09 1.10.0, 1.9.0 은 자기 로트로 NO_NEW 유지(package-set.ps1 순서: 멤버 먼저 → `1.9.0=NO_NEW 1.10.0=ACTIVE … 1.5.0=NO_NEW`, 보류 판을 ACTIVE 앞에 쓰면 초안이 거부 — 시험으로 고정).
- 남은 불확실성: 자리 거르개와 세션 폴백 규칙은 러너 수준 시험이 없다(계획기 경로·심판 행·등록부만 시험). 데스크 후보 장부는 거르개 사유를 따로 보이지 않는다(관찰 상태로만). 설치 뒤 확인: 틱 줄 `d3_filtered_out`, 거부 행 `GATE_D3_FILTER_HIT`, 진입 자본 링크 `d3_filter_*`.

## 8. 작업자 wk/ovh-pre (11-04 오전 — 리드 지시: 미장 모의 주문 0건 · `adapter preflight observation unavailable`)

#### O-30 preflight 관측 부재
- 증상(실가동 기록, 읽기 전용 — `C:\stock\logs\stack.2026110[34]-*.log`·`stack.log` · `C:\stock\state\paper-execd\execution.sqlite?mode=ro`): 11-03 23:30–11-04 06:00 US-PAPER-1 제출 0건, 미장 7개 의도 전부 06:00:00 `REJECTED`(SESSION_CLOSED). 증권사 연결은 밤새 ENABLED·HEALTHY.
- **지시문 정정**: 같은 사유로 *거부된* 미장 의도는 둘뿐 — APPS 진입(22:25–23:30, 35,857회)과 LXP 악재 공시 보호 청산(23:30–05:59, 145,088회). GCT·OMCL 보호 손절(의도 04:57·05:01 생성)·SHOP 평단 손절(05:35)·GCT 2차 다리·CHYM 진입은 한 번도 거부되지 않았다 — **매 틱 뒤로 밀렸다(deferred)**. 20261103b 는 이 경로의 코드 회귀가 아니다(`git diff 66ccc5e7 c6103908 -- rust/stock-host/src/execution/` = 문서 주석뿐). 11-02 가 정상이었던 것은 맨 앞에 막히는 주문이 없었기 때문이다(LXP 청산 의도는 11-03 23:30:00 생성).
- 증상 → 원인 경로:

| 단계 | file:line | 확인 명령 | 출력 한 줄 |
|---|---|---|---|
| ① 거부 목록 | stack 로그 `SHADOW_EXECD_TICK.report.refused` | `o30/ref.py`(스크래치) | US 거부 = APPS 35,857 · LXP 145,088 뿐, GCT·OMCL·SHOP 0 |
| ② 큐 막힘 | `driver.rs` 틱 루프 `paper_sends += 1`(수정 전, drive **전**에 셈) · `MAX_PAPER_SENDS_PER_TICK = 1` | `o30/hol.py stack.20261104-030825.log` | 16,103 틱 전부 `queued 4 · drives 1 · submissions 0 · deferred 3 · refused [LXP]`; 손절 생성 뒤(`stack.20261104-054157.log`·`stack.log`) `queued 5–7 · deferred 4–6 · refused [LXP]` 19,879 틱 |
| ③ 순위 | `driver.rs` `ranked`(이미 몰고 본 의도 `known` 먼저, 안정 정렬로 위험 감소 먼저) | 코드 | 몰아 본 LXP 가 매 틱 1순위 — 뒤에 생긴 GCT·OMCL 손절은 한 번도 몰리지 않아 영영 `new` 쪽 |
| ④ 거부 생성 | `chain.rs` 906·2378 `.map_err(\|_\| Contract("adapter preflight observation unavailable"))` | `grep` | 어댑터 오류 문구를 버림 |
| ⑤ 원래 오류 | `kis_venue.rs` `PaperPreflight::preflight` → `shadow_adapter.rs` `market_inputs` → `snapshot_at` | 코드(매도라 킬 경로는 Ok — `kill_source.rs` `for_order`) | `market_snapshot: no observation at or before <now> for LXP` |
| ⑥ 테이프 생산 | `market_feed.rs` `admit` → `observe_market` ← lake `bars/market=US/tf=S1`(소켓 체결 `HDFSCNT0` 만) | `o30/s1.py` | 11-03 S1 478종목 475,790행 · **LXP 0행** · GCT 4,311 · OMCL 3,601 · SHOP 19,309 · APPS 8,583(23:30:00부터) |
| ⑦ 수집 범위 | lake `stream_coverage/market=US` · `bars_rest/market=US/tf=M1` | `o30/cov2.py`·`cov3.py`·`lxp.py` | LXP 는 `HDFSCNT0`+`HDFSASP0` 둘 다 구독(11-02·11-03 20:10~06:32)인데 체결 0, REST 분봉도 0행(두 날 모두) |
| ⑧ 국장 같은 막힘 | 같은 틱 루프 | `o30/hol2.py buy:006280 stack.log` | 11-04 08:45–09:00:28 2,805 틱 `queued 4 · drives 1 · deferred 3`(execd 06:58 재기동 뒤 오늘 날짜 테이프만 → 개장 전 점 없음) |

- Root Cause: (1) **증폭기 — 하나가 전부를 멈춤**: 틱당 보내기 1자리를 drive 전에 세어, 증권사에 묻지도 않고 거부된 drive 가 자리를 먹음 → 1순위의 관측 불가 주문 하나가 모든 모의·실계좌 보내기를 세션 끝까지 막음(AGENTS §2 위반: 신규 진입 차단 아닌 보호 청산 하나가 다른 보호 청산 셋을 막음). (2) **보호 청산 영구 거부**: 증권사 주문 preflight 가 테이프 점을 필수로 요구 — 점이 없으면 시장 상태를 `MISSING` 으로조차 말하지 않아, 사전 점검이 정해 둔 보호 청산 예외(검사 8 `PROTECTIVE_OVERRIDE`·검사 13 `QUOTE_ABSENT`)에 닿지 못함. (3) **관측성**: 체인이 원인 문구를 버려 14만 번 같은 문장만 남음.
- 상류: LXP 는 소켓 구독 중인데 KIS 실시간 체결이 한 건도 오지 않았고(11-02·11-03), **일봉도 10-30 이 마지막**이다(`bars/market=US/tf=D1/period=2026-11` 11-02 8,942행·11-03 5,536행 중 LXP 0, GCT·OMCL·SHOP 은 있음 — `o30/lxpd2.py`). 10월 내내 $61 근처 하루 변동폭 0.1 %대 = 인수 차익 모양 → **거래 종료(상장폐지 추정, 미확인)**. 그러면 거래소 청산은 체결될 수 없고, 수정 뒤에는 `MISSING` 시장으로 증권사에 보내져 증권사 답(거부 등)이 기록에 드러난다. 보유 처리(현금 정산 여부)는 운영자 확인 몫.
- **고친 것**:

| 부분 | file | 내용 |
|---|---|---|
| 보내기 자리 | `driver.rs` 틱 루프 · `chain.rs` `broker_calls`(제출·취소 3곳에서 셈) · `HostService::broker_calls` | 자리는 증권사에 실제로 물은 drive 만 씀. preflight·거래처 거부·취소 재시도 대기(1 s→)로 아무것도 안 보낸 drive 는 다음 주문에 자리를 넘김. 증권사 대기 상한(틱당 1회)은 그대로 |
| 원인 문구 | `chain.rs` `observe`·`take_unobserved` · `execution.rs` `PREFLIGHT_UNOBSERVED` · `driver.rs` `refused_drive` | 거부 = `PREFLIGHT_UNOBSERVED: <어댑터 문구>`(예: `market_snapshot: no observation at or before … for LXP; and the feed holds no book of it`). 의도는 그대로 남아 다음 틱 재시도(종결 거부로 바꾸지 않음) |
| 정당한 관측 원천 | `shadow_adapter.rs` `Unpointed`·`unpointed_inputs`·`session_answer`·`note_session_phase` · `market_feed.rs` `advance`(달력 국면 기록) · `kis_venue.rs`·`toss_venue.rs` 호출부 | 점이 없는 증권사 주문: 피드가 읽은 그 종목의 최신 호가(`quotes`, 소켓·REST)를 시장 상태·호가로, 세션은 달력 국면(+개장 전 창·연장 창 규칙 그대로) — `paper_one_name` 선례. 호가도 없고 보호 청산이면 시장 = `MISSING`·사건 시각 0 → 검사 8 이 `PROTECTIVE_OVERRIDE`+`OPERATOR_ESCALATION` 으로만 통과, 검사 13 은 `QUOTE_ABSENT`. 수량·로트·호가 단위·가격대·포지션 진실·세션(장 마감이면 거부) 검사는 그대로. 섀도 거래처 자체 주문은 테이프 필수 유지(체결 모형이 테이프로 가격). 실계좌 신규 위험은 테이프 필수 유지 |
| 즉시 드러냄 ① 운영자 | `driver.rs` `note_unobserved` · `UNOBSERVED_ESCALATE_AFTER_NS`(60 s) | 위험을 늘리지 않는 주문이 관측 부재로 1분 넘게 연속 거부되면 원인 문구째 거래처 `manual_intervention` → `PAPER_VENUE_STATUS`·`execd.paper_manual_intervention` 알림. 신규 진입은 알림 없이 대기(개장 직전 매일 울리지 않게) |
| 즉시 드러냄 ② 상태 화면·알림(리드 추가 지시) | `driver.rs` `Held`·`hold`·`exits_held`·`EXITS_HELD_AFTER_NS`(60 s)·`EXIT_DEFERRED` · `service.rs` `ExitsHeld`·`note_exits_held` · `local.rs` · `observability.rs` `execd_exits_held`·`EXECD_EXITS_HELD` · `surface_http/runtime.rs` · `ui/desk` `runtime.ts`·`status.ts` `serviceFacts`·`heldWhy`·`StatusTab.svelte` | 위험 감소 증권사 주문(보호 청산·손절·익절)이 거부 또는 뒤로 밀림으로 1분 넘게 못 나가면: 틱 보고·집행기 health 문서 `exits_held{count, since_unix_ns, reason, instruments}` → 러너가 `execd.exits_held` 알림(증거 `exits_held:<n>:since=<ns>:<사유 코드>`) → 데스크 시스템 › 상태 맨 앞 "보호 청산·손절 N건이 X분째 못 나감 (시세 관측 없음 — …/다른 주문에 보내기 차례를 뺏김) · 종목" (안전 점검 통과여도). 값이 없으면 칸 없음 — 기존 골든 불변 |

- 수정 전/후(같은 재현): `tests/execd_driver.rs` `a_paper_order_with_no_tape_point_holds_no_other_send` — 테이프 없는 종목의 모의 주문이 1순위, 테이프 있는 종목 주문이 2순위인 한 틱. 수정 전 코드 경로 = 1순위가 자리를 먹어 보낸 수 0(LXP 밤과 같은 모양, 실로그 ②) / 수정 후 = 보낸 수 1, 2순위 `ACK`, 1순위 `INTENT` + `PREFLIGHT_UNOBSERVED: market_snapshot: no observation … holds no book`. 단위: `shadow_adapter` `unpointed_tests` 3개(점 없음 → 국면 없음·섀도·호가 없음 거부 문구 / 호가 있음 → 호가가 시장·호가 / 호가 없음 + 보호 청산 → `MISSING`·사건 0·세션은 국면대로·장 마감이면 닫힘 / `MISSING` 이 확대 단계 너머).
- 변종(variant-analysis):

| 패턴 | 단계 | 일치 | 진짜 | 아님 |
|---|---|---|---|---|
| 틱 보내기 자리를 drive 전에 셈 | 0 | `driver.rs` 틱 루프 1곳 | 1 | 0 |
| 증권사에 안 묻고 자리 먹는 drive 종류 | 1 | preflight 관측 부재 · preflight 거부(종결) · 거래처 `admit_planned` 거부 · payload 불가 · would-submit 거부 · 취소 재시도 대기(1 s→, 거절마다 늘어남) 중 `PENDING_CANCEL` | 6(전부 이번 수정으로 해소) | 0 |
| 어댑터 `Err` 문구를 `map_err(\|_\|)` 로 버림(`chain.rs`) | 0→1 | preflight 2곳 · `adapter payload build failed`(섀도 would-submit) 1곳 | 2 고침 · 1 남김(섀도 전용, 증권사 경로 아님) | `simulate`·`cancel` 은 문구 유지(아님) |
| 테이프 점 없음 → 증권사 주문 거부 | 1 | 모의 KR·US(`PaperPreflight`) · 실계좌(`LivePreflight`) · 섀도 자체 | 모의·실계좌 위험 감소 고침, 섀도·실계좌 신규 위험은 의도대로 유지 | — |

  | 실가동 사례 | 경로 | 판정 |
  |---|---|---|
  | US LXP 악재 청산 145,088회 | 모의 · 보호 청산 · 점·호가 없음 | 고침: `MISSING` 으로 나감(+운영자 알림) |
  | US GCT·OMCL 손절 · SHOP 평단 손절 · GCT 다리 · CHYM | 모의 · 자리 굶음 | 고침: 자리 |
  | US APPS 개장 전 진입(22:25–23:30) | 모의 · 신규 · 점 없음 | 대기는 같음(호가 있으면 호가로 판정), 뒤 주문을 더는 안 막음 |
  | KR 006280 개장 전 진입 2,805회(11-04) · 뒤 3건 15분 지연 | 모의 · 재기동 뒤 점 없음 | 고침: 자리 · 호가 있으면 개장 전 창에 걸림(FIX-1021 A3 의도) |
  | KR 081660·443060 진입(11-03 09:01, 2 s·13 s) | 모의 · 자기 주문으로 등록된 종목의 첫 체결 전 | 호가로 판정 |
  | KR 259960 사다리 2차(11-03 14:03–14:09, 307회, 혼자 큐) | 모의 · 신규 | **원인 미확정** — 문구 유실(이번 수정 뒤로는 드러남). 같은 시간 킬 판독 실패 0 |

- 검색하지 않은 범위: `stock-host` 밖 크레이트, Python·데스크, 섀도 거래처의 would-submit 경로(문구 1곳 남김), 실계좌(LIVE_OFF) 실가동, 데스크 미장 현재가 10-30 일봉 대체(별건 — 미장 `quotes` 는 밤새 커밋됐고(수집기 heartbeat `quote_rows_committed` 247,780, 03:08 KST) 지금 폴더가 없는 것은 그 뒤 정리, 원인 미확인).
- 남은 위험: ① LXP 가 정말 상장폐지인지 미확인 — 맞다면 오늘 밤 청산은 증권사 거부로 끝나고 재발행 간격마다 다시 거부된다(조용한 반복이 아니라 증권사 답이 남음). 점 없는 보유 종목은 호가가 없으면 `MISSING` 시장으로 나간다(설계된 보호 예외, 슬리피지 위험은 그대로). ② 호가 대체는 그 종목 `quotes` 가 있어야 — 미장은 보유 종목만 `HDFSASP0` 라 진입 후보는 첫 체결까지 대기(뒤 주문은 안 막음). ③ 개장 전 진입이 호가로 개장 전 창에 걸릴 수 있음 — KR 08:30–09:00, **US 는 프리마켓 시작(04:00 ET = 18:00 KST, `extended_hours.rs` `pre_open_window` 의 US `hours.pre_open`)부터 정규장 개장까지**(FIX-1021 A3 의도대로지만 지금까지는 첫 체결 뒤에 나갔음 — 진입 시점 변화. US 호가는 지금 보유 종목만 `HDFSASP0` 라 사실상 보유 종목의 추가 다리에 해당, 안전 감사 (1)). ④ 알림 1분 문턱은 측정값이 아니라 판단(첫 체결 지연 수 초 관측). ⑤ `MISSING` 통과는 목적 `PROTECTIVE_EXIT`(악재 청산·보호 손절·킬 청산)만 — SHOP 평단 손절은 목적 `EXIT` 라 호가 대체만 받고, 호가도 없으면 검사 8 이 `MISSING` 에서 거부(관문의 보호 예외 밖)해 재시도 + 1분 뒤 운영자 알림·상태 화면에 뜬다.
- **안전 감사 후속(리드 11-04 11:0x, f504099a4 는 그대로 — 새 커밋)**:

| 감사 | file | 내용 |
|---|---|---|
| (4) 거부 drive 가 작동 중 주문 확인을 밀어냄 | `driver.rs` 틱 루프 끝 | `progress_queue` 는 자기 `MAX_DRIVES_PER_TICK` 을 따로 씀 — 앞의 16 개가 증권사 전 거부여도 작동 중 주문 확인은 그 틱에 함(틱당 최악 drive 수 16 → 32, 그중 증권사 보내기는 여전히 1). 시험 `refused_drives_do_not_take_the_working_orders_polls` |
| (6) KIS 운영자 줄이 봉인 때만 지워짐 | `kis_venue.rs` `withdraw_escalation` · `driver.rs` `drive_paper` | 관측 부재(`PREFLIGHT_UNOBSERVED: …`)로 올린 줄만, 그 주문이 관측 부재로 거부되지 않은 drive(보냄·다른 사유) 때 내림. 다른 사유의 줄은 그대로 |
| (5) Toss 실계좌 줄이 재기동까지 `LIVE_ENABLE` 을 막음 | `toss_venue.rs` `withdraw_escalation`(기존 `resolve`) · `driver.rs` `drive_live_venue` | 같은 규칙으로 내림. 모의 쪽 줄(`KisPaperVenue::manual`)·`execd.exits_held`·`execd.paper_manual_intervention` 은 Toss `LiveOnBlocker`(관리 줄·미해결 주문·틈만 읽음)에 닿지 않음 — 코드 확인(`toss_venue.rs` 블로커 목록) |
| (1) 시점 변화 | 위 남은 위험 ③ | US 프리마켓 창 포함으로 적음 |

- 맥 결과 1(`o30-a`, f504099a4): `--lib execution::` 53 통과(새 3) · `--test execd_driver` 107 통과(새 1) · clippy(`--lib --tests`) 고친 파일 경고 0 · **수정 전 재현**: 같은 시험을 부모 1b67ac476 의 `src` 로 → `FAILED` `left: 0 right: 1`, 보고 `refused [paper-one "adapter preflight observation unavailable"] · deferred 1 · submissions 0`(LXP 밤과 같은 모양). rustfmt 지적은 새 시험 줄 → 15de78c59 에서 맞춤(`market_feed.rs` 2024 · `extended_hours.rs` 는 원래 줄).
- 맥 결과 2: `o30-b` 는 대기열에서 취소하고 `o30-c`(아래 O-30b 와 함께, 15de78c59·970d58dcc·8eb541926)로 합침 — 결과는 O-30b 절 끝.
- 설치 뒤 확인: 미장 23:30 뒤 `SHADOW_EXECD_TICK` 에 `deferred` 가 `submissions` 없이 연속되지 않을 것 · 거부 사유가 `PREFLIGHT_UNOBSERVED: …` 형태 · LXP 보유가 남아 있고 청산 의도가 다시 나면 `PROTECTIVE_OVERRIDE`·`OPERATOR_ESCALATION` 경고와 함께 `ACK` · `paper_venue_status.json` `manual_intervention` 에 1분 넘은 위험 감소 주문만.

#### O-30b 현금 합병 종결을 악재 청산으로 판 것 (리드 11-04 후속: LXP = 브룩필드·CPP 인수, 주당 $61.20 전액 현금, 11-02 종결·상폐)
- 원인(읽기 전용 lake `events/market=US/source=sec_edgar`, LXP = `US-000003372`): 11-02 21:37Z 8-K `2.01,3.01,3.03,5.01,5.02,5.03,7.01,8.01,9.01`, 폴의 3.01 본문 판별 `DELISTING_CASH_OUT`(근거 `merger`·`in cash`·`without interest`) → 커널 `classify_8k` 가 `delisting_merger`(심각도 −80, ⑤ 청산 목록) → `ManageRuntime::on_disclosure` → `ExitRequested{PROTECTIVE}` 원인 `ADVERSE_DISCLOSURE`. 리드 08(10-14) 설계는 "곧 현금이 될 주식은 들고 있을 이유가 없다"였지만 3.01 현금 상폐 8-K 는 **종결·상폐 때** 나와 팔 주식이 이미 없다(일봉 10-30 이 마지막).
- **고친 것**(f504099a4 는 건드리지 않음 — 새 커밋 8eb541926):

| 부분 | file | 내용 |
|---|---|---|
| 분류 | `stock-strategy/src/disclosure.rs` `CORPORATE_ACTION_CASH_OUT`·`item_category`·`Classification::freezes` | US 3.01 `DELISTING_CASH_OUT` = `corporate_action_cash_out`, 심각도 `MERGER_BLOCK_SEVERITY`(−72: 신규 금지, 3.03 감자 −50 보다 앞서 1차 분류) · 청산·축소 목록 밖 · 불타기 동결. KR 공개매수 상폐 `delisting_merger` 는 그대로 |
| 로트 | 기존 `PositionEvent::BrokerRestated`(FIX-1025 A10) | 청산 없음 → 주문 반복 없음(시세도 없어 손절도 안 걸림). 증권사가 서로 다른 두 답에서 보유 0 을 말하면 로트 = 증권사 값으로 닫힘, 현금은 증권사 주문가능현금으로 재진술 |
| 대가 | `python/…/sec_listing_notice.py` `cash_per_share` · `reading` | 현금 상폐 판별에 본문의 주당 대가(`right to receive … $44.00 per share`, `at a price of $48.00 per share in cash`)를 `item_301.cash_per_share` 로 — 숫자가 하나일 때만, 액면가는 제외 |
| 화면 말 | `ui/desk/src/lib/glossary.ts` `disclosureCategory` · `stock-analysis` KR 표 | "현금 합병 — 상장폐지, 증권사 정산 대기" |
| 명세 | `STRATEGY.md` §7-1c ⑤ · US 8-K 표 3.01 | US 현금 합병 상폐 = 신규 금지 + 동결, 청산 없음 |

- 시험: `golden_disclosure` 표에 LXP 실제 항목 줄(`2.01,3.01,3.03,5.01,…`) → `corporate_action_cash_out`·막음·청산 아님·동결 · `runner_inputs` `an_8k_3_01_title_carries_the_reading_of_its_text`(청산·축소 아님) · Python `test_a_cash_out_states_the_cash_a_share_is_paid_and_never_a_par_value`(FARO 44.00 · Tourmaline 48.00 · 액면가·두 숫자 = 없음) — Windows 개발 venv `tests/unit/test_sec_listing_notice.py` 15 통과.
- 같은 유형 전수(읽기 전용, 보유 = `runtime.sqlite` `open_positions` KR 13·US 18, 후보 = `hot_demand.v1.json` KR 524·US 1,582, 2026 lake 공시): US 보유 **LXP 하나**(완료). US 후보 CBZ(8-K 2.01·3.01 현금 상폐 11-02) · RAMP(같음 11-03) = 완료 현금 합병 — 신규 금지(전후 모두 막음) · SUPN(2.01·5.01 → 3.01 `DELISTING_CONVERSION` 11-03) = 주식 전환, 신규 금지. KR 보유 0건, KR 후보 030190(합병·분할) · 035720 · 107640(회사합병결정 — 존속 법인 쪽, 현금 지급 아님). **진행 중(미종결) 현금 합병**은 이 자료로 못 가린다: 8-K 1.01 은 기록만이고 본문을 안 읽음, 합병 위임장(DEFM14A)·공개매수(SC TO-T) 서식은 lake 에 없음 — LXP 도 07-20 1.01(합병 계약) 뒤 10-27 에 S04 돌파로 **샀다**(대가에 묶인 주식, 위로 막힘). 보유 US 1.01 은 ARW·WOR(2.03 동반 = 차입 계약)뿐.
- 남은 것: ① 화면 금액: 데스크 공시 목록(`surface_http/analysis/overview.rs` `kernel_text`)은 US 를 `form:items` 로만 읽어 3.01 판별·대가를 싣지 않는다 — "$61.20" 표시는 그 줄에 `item_301` 을 싣는 일이 남음. LXP 의 저장된 이벤트에는 대가가 없다(폴이 이미 읽음 — 다시 읽기는 자료 작업, 승인 필요). ② 로트 손익: 증권사 재진술로 닫힌 로트에는 매도 체결이 없어 $61.20 이 로트 청산가로 남지 않는다(계좌 현금은 증권사 값). ③ 진행 중 현금 합병 종목의 신규 진입 차단(위)은 범위 밖 — 1.01 본문 판별 또는 DEFM14A 수집이 필요.
- 맥 결과(`o30-c`): (진행 중)
