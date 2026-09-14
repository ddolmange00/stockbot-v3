# PLAN — 열린 작업만

> 규칙: 열린 항목만 둔다. 닫히면 줄을 지우고 `CHANGELOG.md` 로 옮긴다. 상한 16KB. 우선순위는 이 파일 하나로만 읽는다.
> 전략 규칙의 정본은 `STRATEGY.md`. 여기의 STR 항목은 그 규칙을 코드에 배선하는 작업이다.

## 0. 큰 그림 (대표님 2026-09-15 확정 — 완성 = 섀도우만 돌리며 전략 튜닝만 하면 되는 상태)

모드 Shadow. 현재 커서 = `aibrain/state/STATUS.md`. 계획 페이지 = 대시보드 `/plan`(`stockbotplan.html`, 이 표를 직독).

| BP | 목표 | 완성 기준 | 관련 ID |
|---|---|---|---|
| BP-1 | 전략·시나리오·포지션 관리 = STRATEGY 규칙 그대로. 스캔 전략 성격이 시나리오에, 관리는 시나리오북 + 시장·공시 입력으로 적응 | 지도 M절 "[계획·미구현]" 0 · 플레이북별 채점→등급→사이징 | S3-a·b·c·d, STR-3~18 |
| BP-2 | 데이터 수집 완결: 플레이북×지표 요구 입력 전축 생산자·신선도·채움률 100% | 완결성 리포트 결손 0 | DAT-0~12 |
| BP-3 | 데이터 계산 정밀: 지표마다 검산 fixture·look-ahead 감사 | 지표 검산 테스트 전수 통과 | MEA-12, MEA-4 |
| BP-4 | 통합 검수 2회(S4 전·섀도우 전환 전): 파이프라인·데이터 품질·측정·전략 | S0·S1·S2 결함 0 | OPS-9~14, LIVE-1~10 |
| BP-5 | 패밀리(스캔 전략+시나리오+관리 세트)별 백테스트 하네스 | 패밀리 레지스트리 1:1:1 · 리플레이 · 홀드아웃 | S4, MEA-10 |
| BP-6 | 파라미터 민감도: 수치가 바뀔 때 결과 변화를 표로 | 스윕 축 = 단일 배수 함수·좌표 규칙표 | S4, STR-14, STR-6 |
| BP-7 | 이론값 정리: 지표·임계마다 이론값·출처·현행값·측정값 4열(prior 표, STRATEGY §15 [U] 10건) | STRATEGY prior 표 완성 | MEA-12, STR-7 |
| BP-8 | LLM 역할 고정: 공시·뉴스 해석 → 보유 포지션 가중치 + 데스크 해석 표시만, 선정·진입·사이징 관여 0, 환각 금지 | 경계 테스트 통과 · US 비교 arm 삭제 | STR-18 |

## 1. 슬라이스 순서

| # | 슬라이스 | 내용 | 승인 |
|---|---|---|---|
| S1 | 문서 재편 + `STRATEGY.md` | **완료 2026-09-14** | 승인 2026-09-14 |
| S2-A | 코드 트리 개편 | **완료 2026-09-15**(잔여 = OPS-14) | 승인 2026-09-14 |
| S2-B | US 파이프라인 단계 일치 | **완료 2026-09-15**(관리 위임·단일 NAV 게이트·kill 교차·21:00 러너 슬롯). 잔여 = STR-2·DAT-12·LIVE-10 | 승인 2026-09-15 |
| S3-a | 매매 규칙 정합 | **진행 중 2026-09-15**: STR-3 단타 삭제 · STR-14 단일 최종배수 · STR-4 스타터+사다리 · STR-6 시나리오 완전성 · STR-16 거래일 TTL/60일 상한 | 승인 2026-09-15 |
| S3-b | 서킷·안전 | STR-5·15·12·11 (safety-auditor 필수) | 승인 2026-09-15 |
| S3-d | 채점·LLM 역할 | STR-17 플레이북별 채점기 · STR-18 LLM 역할 고정(US 비교 arm 삭제) | 승인 2026-09-15 |
| S3-c | 자본·일과·회고 | STR-1·2잔여·13·8·9·10 | 승인 2026-09-15 |
| DAT/MEA | 데이터 완결·검산 | DAT-0 완결성 감사 · MEA-12 지표 검산 → 통합 검수 1차 | S3 후 |
| S4 | 패밀리 백테스트 하네스 | 이벤트 리플레이(구 SB-6) + 패밀리 레지스트리(플레이북→템플릿→관리 프로파일 1:1:1) + 패밀리별 리플레이·홀드아웃 + 대조군 3종 + 가설별 net R + **파라미터 스윕 민감도 표** + MinBTL/DSR → 통합 검수 2차 → 섀도우 튜닝 모드 | S3·DAT 후 |
| S5 | 토스 주문 경로 | 브로커 중립 주문표 → 토스 주문 API 어댑터. safety 감사·Live 게이트(§6) 전제 | 대표님 2026-09-14: "나중에 실거래 들어갈 때" — S4 섀도우 성과 확인 후 착수. 그 전까지 봇은 주문표만 생성 |

## 2. STR — 전략 배선 (`STRATEGY.md` 규칙 → 코드)

- [ ] STR-1 자본 SSOT 를 토스 실계좌(예수금+보유, 원화 환산 통합 NAV)로 전환. 입금 사건 `CAPITAL_DEPOSIT` 원장·감지 규칙. (구 DK-5ⓑ·S7 owner 결정 "월 적립 원장" 승계)
- [ ] STR-2 단일 장부: CORE 별도 원장·3슬리브 예산·`SLEEVE_CAPITAL_BUCKET` 을 지평 태그(`SWING`/`ACCUMULATE`)로 통합. KR:US 7:3 목표 배분 + 밴드. (구 W7 US CORE·KP-5 적립 가속 대체)
  - 잔여(S2-B 후): KR 섀도우 게이트가 US 노출·손익을 포함하도록 역방향 배선 · US 사이징 분모(고정 USD)를 합산 NAV 비례로(승인 identity 검토 후).
- [ ] STR-3 단타 폐기: DAY 슬리브·`DAY_SCALP_VOLATILITY`·`CLOSE_BET_WHIPLASH`·INTRADAY 플레이북·`eod_flatten` 경로 제거. 당일 청산은 스윙 관리 규칙 3경우(무효화·목표·본절)로만.
- [ ] STR-4 스타터 + 사다리: 확신 등급 상위 즉시 스타터, 시나리오 자리에서 본 물량. leg2/3 을 resting LIMIT 로 일치(현행 터치 후 MARKET), 피라미딩 arm 시 미체결 leg 회수, `pyramid_add_unwired` legacy 경로 정리, R 분모 parity(구 SH-4.3·SH-4.3-net-denom).
- [ ] STR-5 서킷 경고화: `cumulative_drawdown_limit_pct` 차단 → 경고 + 사이징 0.5× + 회고 의제. 일손실 초과 시 live `AUTO_KILL_ON_BREACH` 자동 트립(수동 리셋) → 당일 진입 정지 + 다음 거래일 자동 해제. would-halt 텔레그램 fan-out(구 SH-4.2c·⑥ owner 정책).
- [ ] STR-14 단일 최종배수 함수: rr·market_band·dd·streak 곱수를 `context_multipliers` 체인에 통합하고 스타터·leg·피라미딩·ACCUMULATE 트랜치 전 경로가 그 함수 하나를 거치게 한다(codex S0).
- [ ] STR-15 kill·일손실 발동 시 미체결 BUY(resting LIMIT·사다리 leg) 전량 취소 + 취소 확인 전 상태 전이 금지 · 시세 stale 5/15/30분 단계 보호(`STRATEGY.md` §8)(codex S0).
- [ ] STR-16 거래일 기준 큐 TTL(5거래일) · SWING 60거래일 보유 상한 hard exit · 진입 거래일 영속(codex S1).
- [ ] STR-13 일과표 재배치: KR 장전 07:00 주 스캔 + 08:30 catch-up(현행 06:30·08:00), 장중 3슬롯은 시나리오 갱신·rescue 전용, US 21:00 KST 고정, 일요일 10:00 회고, 월 첫 일요일 판정 창(`STRATEGY.md` §12).
- [ ] STR-6 시나리오 완전성: 11 플레이북 stop_source 배선(ATR-floor 단일 대체 해소)·사건 기반 YES/WATCH/DISCARD(구 SH-3.1·SH-3.2).
- [ ] STR-7 진입 밴드 재교정: BREAKOUT 3.0%·RECLAIM 1.5%·PULLBACK 1.0% prior 를 실측 표본으로(구 entry/plan 밴드 항목).
- [ ] STR-8 주간 회고 배치(일요일): 손실 3분류·가설별 net R·규칙 준수율·다음 주 관심종목 → 텔레그램 + 데스크 시스템 화면. 일일 복기 3축(구 SH-8.3) 흡수.
- [ ] STR-9 보유 종목 이벤트 캘린더: 배당락·관리종목·거래정지 일 1회 영속 producer + 데스크 카드(구 KP-4.5⑤).
- [ ] STR-10 보유 종목 실적발표일 강제 재평가 트리거 + ACCUMULATE `next_review_at`(90일)·`hard_review_at`(12개월) 영속·주간 회고 강제 의제(구 KP-5 잔여, codex S1).
- [ ] STR-11 shadow/live parity 잔여 1건: loose 사다리 조립 실패 시 shadow PULLBACK_LIMIT 복원 vs live no_submit(구 SH-3.5).
- [ ] STR-12 체결 defer 상태머신이 상·하한가 lock 계약과 일치하는지 대조(구 SH-4.1a).
- [ ] STR-17 플레이북별 채점기: 7 플레이북 각각 자기 신호로 점수(돌파 = 레벨 강도·RVOL·거리, 눌림 = 스윙 확정·되돌림 깊이·거래량 수축 …) → 등급 A/B/C → §5-3 곱수. 채점 규칙은 플레이북 스펙 필드(좌표 규칙표와 같은 자리). 현행 공통 `context_score`·빈 family 8축 대체. US 동일 축.
- [ ] STR-18 LLM 역할 고정(2026-09-15): 입력 = 봇이 읽는 원문(공시·뉴스) 그대로, 출력 = 스키마 검증된 severity·방향·신뢰도, 소비자 = `ManageContext` 해석 축 + 데스크 해설 카드. 선정·진입·사이징 경로 LLM import 0 경계 테스트. US `UsShadowComparisonRuntime` LLM 비교 arm 삭제.

## 3. DAT — 데이터 (가설이 있는 것만)

- [ ] DAT-0 데이터 완결성 감사("미완성 0"): 플레이북×지표 요구 입력표(`docs/research/2026-09-15-s2b/r5·r6`)를 코드로 두고 축마다 생산자·신선도·채움률 자동 리포트(데스크·`/api/plan`). 채움률 <100% 축은 전부 DAT ID. HIDDEN_GEM 4조건의 재무 데이터 생산자 부재 포함.
- [ ] DAT-1 외국인·기관 순매수의 **종목 단면** 예측력 자체 검증(외부 문헌 부재). 통과 전 가중 0(구 AB-0002·S12-c).
- [ ] DAT-2 섹터 RS 수치축: **대표님 2026-09-15 방식** = 종목→섹터 사전 매칭 후 섹터별 구성종목 수익률 평균(KRX 지수 불요, 일변화율 추적). UI 드릴다운은 파이프라인 확정 뒤. 대조용 소스 = 아카이브 index_bars·KIS `FHPUP02140000`.
- [ ] DAT-3 KIS 신용잔고 일별추이 provider(구 RD-8.11①). 반대매매 압력 가설. 나머지 4종(ETF NAV·배당일정·체결강도·우선주 괴리)은 STR-9 배당일정만 취함.
- [ ] DAT-4 MOTIE/관세청 수출 → 섹터 지수 선행 상관 백테스트(release-date PIT). 통과 전 보조 배점만(구 SH-9.3).
- [ ] DAT-5 공매도 금지 4구간(2008-10~2009-05·2011-08~2011-11·2020-03~2021-05·2023-11~2025-03) 레짐 단절 표기를 측정 산출물에 명시(구 SH-5.6).
- [ ] DAT-6 KR 일봉 백필 잔여 34세션(381/415, KRX 서버측 장애 재시도)(구 SC-1①).
- [ ] DAT-7 SC-2 잔여: raw_factors momentum 3키 부활·스냅샷 1.7MB/일 retention 등록.
- [ ] DAT-8 US SU-6b β 축(무료: surprise 이력·peer 밸류·sector 상대). 외부 호출 대표님 승인 2026-09-14.
- [ ] DAT-9 KIS 벌크 다중종목 시세 구분 검증(구 SH-2.5).
- [ ] DAT-10 데이터 신선도 임계 실분포 보정·live 경로(구 SH-2.4).
- [ ] DAT-11 DART 공시 `available_at`: 접수 시각 없는 당일 공시를 00:00 으로 stamp 하는 룩어헤드 수리 → `available_at ≤ decision_at` 필터, 시각 없으면 다음 세션부터(codex S0).
- [ ] DAT-12 US 섀도우 진입 시점 spread·RVOL 입력 부재 → `RiskEngine` 전체 체인(spread·liquidity 게이트)을 US 에 적용 못 함(S2-B 는 `portfolio_gates` 4판정식만). US 후보 파일에 결정 시점 spread/RVOL 을 싣는 생산자 필요.

## 4. MEA — 측정

- [ ] MEA-1 conviction A등급 도달률 실측(구 SH-3.0c).
- [ ] MEA-2 강등·loose 사유 디스크 영속(구 SH-3.0d).
- [ ] MEA-3 슬리피지 분해 영속(구 SH-5.2ⓐ).
- [ ] MEA-4 ASOF 태그 무한 카디널리티 → provenance 필드 이관(구 F3, quant).
- [ ] MEA-5 tag_edge 데스크 카드(구 W8 잔여).
- [ ] MEA-6 S7 잔여: narrative_coverage 분자·등급/영수증 표면 투영·정산기·COUNTER_TREND signal_unit_registry 등록.
- [ ] MEA-7 DK-16 이벤트 창 forward 성과 비교(다이얼 조정은 측정 후).
- [ ] MEA-8 DK-17 국면 판정 정산기(+5/+21 세션)·US SPY 축.
- [ ] MEA-9 S11 US 역행 강도 발화 분포·`min_symbols/min_down_days` 적정성.
- [ ] MEA-10 SB-4 MAJOR 4: replay 산출 라이브 덮어쓰기 가드·resim n=0 위장·"LIVE funnel" 라벨 정직화·`/api/shadow` 소비자 0. S4 선행.
- [ ] MEA-11 DK-8 잔여: shadow deny 원장 스탬프·us_shadow_book 무배선·order 사다리 스탬프 누락·번들 2-writer TOCTOU.
- [ ] MEA-12 지표 검산(대표님 2026-09-15): 지표마다 기준값 fixture(수작업 계산·문헌 예제)로 단위 테스트 + look-ahead 감사(완료봉·as_of)를 quant-reviewer 가 1회 전수. 결과 = STRATEGY prior 표(BP-7) 의 "현행값" 열.

## 5. OPS — 운영·표면

- [ ] OPS-1 실가동 잔여: typed verdict·정책 계보 지문 vs 장중 하한 변경·fixed 모드 재판독·match-set 동결 어휘·US perf reader 팔 파티션 대조·이벤트 창 코호트 카드·KR why-not 참여율 표시.
- [ ] OPS-2 S2 관측 배선 ②~⑤: US approval/scenario gaps 출력·비교장부 손익·job submit 실패 사유·`candidate_file_expired` 노이즈.
- [ ] OPS-3 SH-10.5 잔여: 테스트 기준일 이동·operator 마커 TTL·bars_held 과소계상·close-confirm 스킵 마커·자본곡선 장외 기록·KIS 휴장 달력 prod 실작동.
- [ ] OPS-4 DK-1/2/3/7 실가동 확인: 즉시 드레인·실 job 렌더·분석 심도 6회·실 Ollama 스키마 통과율·PromptBudgetExceeded 빈도·toss 폴러 주말 판정·sessionChip.
- [ ] OPS-5 S10 잔여: `_PremarketPlanPublisher` 연속 실패 통지·salt 원천 보류(by_id 8,843).
- [ ] OPS-6 소형 수리 묶음: 체결/미체결 목록 UX 라벨·`improvement_loop.py` 도움말 죽은 경로·SB-4 티켓 5건(unreadable↔offline·created_at KST·shared/improvement 경로·broker qty 0·`_pfFetch r.ok`)·KP-4.1 미장 축 blank_reason·`test_surface_export.py:3592` stub basis·`UsShadowPerfReader` blank_reason·`/api/improvement` 미소비.
- [ ] OPS-7 kill 파일 경로 split-brain 봉쇄(`DATA_STATE_DIR`/`DASHBOARD_STATE_DIR` 절대경로 또는 `KILL_SWITCH_PATH`).
- [ ] OPS-8 KP-4.1 코스피/코스닥 TR 지수 ISCD probe(네트워크·owner 게이트).
- [ ] OPS-9 코드 주석·테스트 docstring·desk.html 주석의 구 경로(`trade/`·`us_trade/`·`flow_V2/`) 포인터 제거 — OPS-14 와 함께.
- [ ] OPS-11 시한폭탄 테스트: `test_aaii_sentiment::test_axis_keeps_its_state_and_reason_at_the_tightest_prompt_rung` 이 실시간 날짜에 의존해 실패 — fixture 고정.
- [ ] OPS-12 데스크 경고 코드 어휘 드리프트: 생산자 `SCENARIO_FROM_EARLIER_BARS` 가 화면 어휘에 없음(`test_desk_producer_wiring`) — 화면 어휘 갱신.
- [ ] OPS-13 US shadow 테스트 실원장 폴백: `test_us_shadow_book`·`test_us_shadow_runner_comparison`·`test_us_trader_advisor` 의 run_tick 계열이 `US_DATA_*_DIR` 미주입으로 실 `data/us/ledger` 에 쓰려다 conftest 가드에 걸림(43건). tmp 주입 경로 수리.
- [ ] OPS-14 S2-A 후속: SPLIT_LATER 19파일 분리(`surface_export` 의 app 참조·`core_rebalance` 러너 루프·재수출 `__init__`), 역행 간선(106건/28쌍) 목록화 후 `test_layer_boundary` 확장, 주석·docstring 구 경로 포인터 제거(OPS-9 통합).
- [ ] OPS-10 낡은 docstring 수리(`shared/contracts/candidate_schema` 등 구 계약 서술) — OPS-14 와 함께.

## 6. LIVE — 실거래 게이트 (전부 통과 + 대표님 명시 승인 전 실주문 0)

- [ ] LIVE-1 발주 TR_ID 현행화(`TTTC0802U` → `TTTC0012U` + `EXCG_ID_DVSN_CD`) KIS 문서 대조.
- [ ] LIVE-2 두 장부 명목 현금 이중 계산 → 현금 예약(STR-2 로 구조 해소 여부 확인) · core 집행기 kill_switch 연동.
- [ ] LIVE-10 US 실주문 러너(`us_order_runner`)의 open-risk 집계가 현재 스톱 기준(섀도우는 S2-B 에서 진입 동결 R 로 통일) · 일손실/DD 임계 3%/10% 를 `RiskParams` SSOT(2%/8%)로 정렬 · US kill 경로가 cwd 상대(`book.path.parent`) → 절대화.
- [ ] LIVE-3 `shadow / live_dry_run / live` 모드·쓰기 파티션·부트 가드 계약(현재 live/counterfactual 2종).
- [ ] LIVE-4 실잔고·주문가능현금·미체결·체결·취소 조회 + would-submit intent 영속 + shadow parity(입력·수량·가격·거절 사유).
- [ ] LIVE-5 부분체결·응답유실·중복응답·재시작·unknown fail-closed 실증 · env 전환 preflight·rollback.
- [ ] LIVE-6 live 관리루프 세션 게이트 전면화.
- [ ] LIVE-7 포지션 ↔ `originating_scenario_id/revision` 단일 귀속 · confirmation/block/invalidation/expiry 분리 fail-closed 검증.
- [ ] LIVE-8 사전 고정 기준 통과: Shadow 표본·국면·net 성과·MDD(Tier 2 계약 = CI 하한>0·Sharpe≥0.4·MDD k≤1.2·편중≤40%·DSR 0.95·PBO 0.20) · 무인운영 안정성(가용성≥99%·heartbeat 단절 0) · live-dry-run parity.
- [ ] LIVE-9 점화 직전 safety-auditor + 외부 모델 교차 검수 + 최소 시드·종목당 한도·일손실·DD·동시 포지션 확정 + 대표님 승인.

## 7. OWN — 대표님 결정 대기 (각 "내가 못 하는 이유")

(열린 결정 없음 — OWN-1~8 결정 기록은 `CHANGELOG.md`. OWN-4·5 는 2026-09-15 BP-8/STR-18 로 종결.)
