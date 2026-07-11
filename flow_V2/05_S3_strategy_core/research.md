# S3 research — 전략 결정핵 (2026-07-11)

> opus researcher 2트랙(A: 내부 지형 전수 / B: 매트릭스·눌림목 재료) → Fable lead 설계 판정. 전 항목 file:line
> 실열람 근거(트랙 보고 원문은 세션 산출 — 본 문서가 박제 SSOT).

## §1. 확정 사실 (설계를 바꾸는 것)

1. **정합 매트릭스는 이미 암묵 존재하되 playbook에 키잉**: strategy_spec(9 spec: archetype·trigger_chain·
   stop_source)→watcher `_PLAYBOOK_SPEC` 파생 체인이 실재 — S04/05/08=BREAKOUT·S02=RECLAIM(vwap)·
   S03/06/07=PULLBACK. **"일률 지지선 대기"는 반증됨.** 통점 d의 실체 = ①어댑터 하드코딩 stamp(16 엔진
   SWING_BREAKOUT 등) ②대다수 엔진 vote-only `[]`(playbook 미부착 → 상위 후보 빈칸) ③랭커 cross-vote
   grant 2종 — **playbook 부여 3계층 + 5중 SSOT 동기 편집 강제**(어댑터·registry emits·catalog·strategy_spec·
   firewall pin — catalog docstring 자인).
2. **1차 라벨(스캔 전략) 전용 필드 부재**: provenance 3원천(SCREENER_* 5종[engine_votes에 평면 누적]·
   candidate_type 8종·specialist DETECTED 태그)이 뒤섞여 있고 primary 스캔 전략 필드 없음.
3. **2차 라벨 재료**: Archetype 3종(BREAKOUT/RECLAIM/PULLBACK — 수평 레벨만) × TriggerIntent 4종. "추세선
   (빗각) 대기"는 대응 archetype·좌표 생산 모두 부재. "리테스트"는 watcher chase-강등 상태로 존재(라벨
   미표면). "반등 확인"은 스캐너 게이트(CRR·REVERSAL_CONFIRMED)로 존재.
4. **Signal(A2) 지형**: 산출 컨테이너는 이미 SpecialistVote 단일 — 이질성은 필드 사용(playbook stamp/vote
   태그/raw_factors/family_scores{}). 최대 난제 = 크기(conviction magnitude) 원천 부재(family_scores 빈 dict).
5. **regime 중복**: kospi_regime(ma20·임계 임의·**실소비 = conviction.py:242 진입 감쇠**) vs quant/
   market_regime(5-factor+Wilder ADX·문헌 표준·raw 동결·소비 전부 deferred/util).
6. **theme 대장주**: theme_cluster는 순수 substrate(소비 0)·클러스터 멤버십만(순위 없음)·입력(symbol_keywords)
   을 아무도 안 채움(뉴스 키워드 provider 부재 = 데이터 게이트). sector_rs=섹터 단위 이진. RS_LEADER=전체
   횡단면 1-99.
7. **시나리오 all-None 6케이스**(trade_plan) — 상위 N 보장 로직 없음. `derive_scenario` price 전달 여부 미확인
   (구현 시 실측).
8. **눌림목(A1) 4요소 전부 신설 확정**: 단일봉 +15% 게이트(money_surge는 green만·bull_flag는 15봉 누적이라
   상이)·급등고점 앵커(-8/-15/-30/-55 버킷 — pullback.py는 52주고 앵커)·단기 MA 3/5/15/20 emit(primitive는
   재사용)·"첫 투매" 판정(유사물 0). 재사용 = VOLUME_MONEY_SURGE(임계 재보정)·RS_LEADER·CRR 게이트(Tier-3).
9. 미확정값 prior: 거래대금 급증(현행 ₩100억∧5배 = 코드 실재 prior)·장대양봉 +15%(donsan)·손절=장대양봉
   저점(donsan). 외부 블로그 값들은 단일출처 미검증. 첫투매 판정·분할 비율·intraday 신호 = prior 부재 →
   보수 정의 v0 + shadow 보정.

## §2. lead 설계 판정 (D3-1 ~ D3-8)

| # | 판정 | 근거 |
|---|---|---|
| D3-1 | **2단 라벨 스키마 신설**: candidate에 `scan_strategy`(1차·primary)+`scan_strategies`(전체)+`entry_strategy`(2차) 필드. 1차 도출 우선순위 = ①SCREENER_* cohort(검색식 최명시) ②specialist DETECTED 대표(catalog 매핑) ③candidate_type fallback | owner 표시 계약·§1-2 갭 |
| D3-2 | **매트릭스 단일 SSOT**: `trade/strategy/matrix.py` — `scan_strategy → {허용 진입 archetype 집합, 레벨 TF, 대기 방식(TriggerIntent), 무효화(stop_source), fallback archetype}`. 트랙B 초안 표를 시드로(현행 배선 verbatim 승계 + 스캔전략 키 승격). 어댑터 stamp·registry emits·랭커 grant를 매트릭스 lookup으로 교체(5중→1). 기존 계약 테스트(catalog·firewall)는 매트릭스 검증으로 승계 | §1-1 |
| D3-3 | **2차 라벨 enum**: SUPPORT_WAIT·BREAKOUT_WAIT·VWAP_RECLAIM_WAIT·RETEST_WAIT(watcher 강등 상태 표면화)·REVERSAL_CONFIRM_WAIT·IMMEDIATE(LOOSE). **TRENDLINE_WAIT는 enum 예약만**(빗각 좌표 생산이 levels에 없음 — 데이터 선결·잔여 귀속) | §1-3 |
| D3-4 | **regime canonical = market_regime**(문헌 표준·raw 동결·측정 가능) — kospi_regime 폐기, conviction.py:242 진입 감쇠 소비를 market_regime 3-state로 재배선(**판정 동등성 확인 후 교체·order-path 인접이라 검수 강도 상향**), board별 feed 인프라 승계 | §1-5 |
| D3-5 | **Signal(A2) = 계약 도입, 임의 상수 0**: conviction[-1,1]+thesis+abstain+date-as-of 인터페이스를 부착 어댑터로 — 크기는 기존 횡단면 정규화(rank pct) 산출을 [-1,1] 재스케일(새 conviction prior 상수 도입 금지 — 크기 원천이 없는 엔진은 abstain=0. prior-first는 "근거 있는 이론값"이지 날조 아님) | §1-4 |
| D3-6 | **시나리오 보장**: 매트릭스가 scan_strategy별 fallback archetype 지정 + generic price 경로 상위 N 강제. all-None 6케이스별 처리 분기표(원칙 H). 신고가 target None은 honest 유지(표시상 "트레일 모드" 라벨) | §1-7 |
| D3-7 | **PULLBACK_MOMENTUM_LEADER 신설**: 신 archetype 만들지 않고 **기존 PULLBACK archetype 재사용**(3중 드리프트 가드 비용 회피) + 신 디텍터(급등일 검출: 단일봉 close/prior_close≥1.15 ∧ money-surge 완화 재보정·급등고점 앵커 3-tier 버킷·단기 MA emit·**첫투매 v0 = 급등 후 최초의 조정 시퀀스[고점 후 첫 하락 구간·재돌파 전] 보수 정의**·stop=급등봉 저점) + 매트릭스 행(Tier-1/2=SUPPORT_WAIT[3/5·15/20 MA 레벨]·Tier-3=REVERSAL_CONFIRM_WAIT[CRR 게이트 재사용]). 대장주 게이트 v0 = RS_LEADER(theme_cluster는 뉴스 키워드 provider 부재 = 데이터 게이트 잔여) | §1-8·A1 |
| D3-8 | **미확정값**: 거래대금 임계 = 현행 money_surge 값(₩100억·5배)에서 출발하되 눌림목용 완화 계수는 env prior 노출(값 근거 = 현행 코드 prior)·첫투매 v0 정의는 보수·전부 shadow 보정 스탬프. 근거 없는 값(분할 비율·intraday 확인 신호)은 v0에서 미구현(기존 QUEUE_PULLBACK 사다리 기제 재사용) | 원칙 G·A |

## §3. 슬라이스 (plan.md가 계약화)
- **SL1**: 2단 라벨 스키마+1차 라벨 도출(D3-1) + 매트릭스 모듈+부착 교체(D3-2·D3-3) — 최대 슬라이스, a/b 분할 가능
- **SL2**: regime canonical 재배선(D3-4 — 검수 강도 상향)
- **SL3**: Signal 계약 어댑터(D3-5)
- **SL4**: 시나리오 보장(D3-6)
- **SL5**: 눌림목 신설(D3-7·D3-8)
- 잔여 예약: TRENDLINE_WAIT 집행(levels 빗각 좌표)·theme 대장주(뉴스 키워드 provider)·S2 이월(scout 게이트 감시 비대칭·seed score 스케일)
