# S3 — 전략 결정핵 통일 (결과)

> 2026-07-11 완료. 커밋 = `aadc688`(SL1a) · `4f2909e`(SL1b+SL2) · `c79e59c`(SL4) · `115f15f`(SL5+SL3+진입권한).
> 체제 = Fable(lead: 판정 D3-1~D3-8·prior-first 교정 1건) + opus 서브 8기(researcher 2 → coder 6) +
> v3-quant 검수 1기(SL1b+SL2 — MERGE-OK S0/S1 0·probe 전수). 1기는 API 오류로 재투입.

## [원인] 통점 d(전략 억지 배선 — 하드코딩 태그·vote-only 어긋남)·e상류(시나리오 빈칸)·owner 2단 라벨 지시.

## [수정 내용]
- **SL1a**: scan_strategy(1차)·entry_strategy(2차) 스키마+도출(어휘 전부 기존 SSOT 재사용·하위호환).
- **SL1b**: `trade/strategy/matrix.py` 21행 단일 SSOT — 부여 3계층(어댑터 stamp 12곳·registry·랭커 grant)을
  랭커 단일 지점 매트릭스 lookup으로 교체. **부여 byte-identical**(검수 per-tag 전수 probe·확대 0%).
- **SL2**: regime canonical = market_regime(5-factor+Wilder ADX·264봉) — 구 ma20 제거(잔존 0)·conviction/
  order-path diff 0·판정 diff 정직 문서화·insufficient-bars 1회성 경보.
- **SL4**: 시나리오 보장 — 6케이스 분기표+`scenario_gap_reason` 6종(빈칸 무설명 구조적 불가·날조 0)·case②
  generic 강등 산출(shadow 거동 변화 = 의도).
- **SL3**: Signal 계약(conviction[-1,1]+thesis+abstain·date-as-of·views/positions 분리 — 재스케일 순수 투영·
  새 상수 0 증명).
- **SL5+grant**: `PULLBACK_MOMENTUM_LEADER` 신설(급등일-되돌림 3-tier·첫투매 v0·대장주 RS_LEADER v0·
  T1/T2 = SWING_PULLBACK_BUY 진입권한 **즉시 부여**[lead의 prior-first 교정 — measure-first 미루기 반려]·
  T3 = CRR 게이트 경유).

## [영향 범위] scanner-side 전략 결정핵 전체. order-path diff 0(검수 확인 — conviction 무수정·발주 무접촉).
case②·MPL 부여·regime 교체는 **의도된 shadow 거동 변화**(문서화 완료).

## [검증 결과] 전체 **9730 passed / 2 skipped / 0 failed**(S2 종료 시점 9460 → +270 신규 테스트·신규 실패 0
연속 유지) · ruff clean · v3-quant MERGE-OK(부여 byte-identity per-tag 전수 probe ALL PASS) · look-ahead
pin(눌림목·리샘플·regime). self-reviewed, no cross-model.

## [남은 위험 요소 — 귀속]
| # | 위험 | 해소 | 귀속 |
|---|---|---|---|
| 1 | KIS 지수 264봉 row-cap 미실측(부족 시 regime 라벨 inert — 경보는 배선됨) | 재기동 probe(rate probe와 함께 평일 장중) | 재기동 게이트 |
| 2 | case② + MPL 부여 = shadow 진입 거동 확대 | **라이브 점화 전 Grok 교차검수 예약**(order-path 소비 경로) + shadow net-R 실측 | 점화 게이트 |
| 3 | 눌림목 미확정값(임계·버킷·첫투매 SwingParams 종속) | env prior 노출 완료 → shadow cohort forward-edge 재보정 | shadow 관측 |
| 4 | theme 대장주 게이트(뉴스 키워드 provider 부재 — RS_LEADER v0로 대체 중) | provider 배선 + theme_cluster 소비(클러스터 내 순위 신설) | S5/별도 데이터 트랙 |
| 5 | TRENDLINE_WAIT(빗각) enum 예약만 — 좌표 생산 부재 | levels 추세선 생산자 신설 후 매트릭스 행 | 후속(owner 수요 시) |
| 6 | 라벨 우선순위 드리프트(cross-vote-only 후보)·LevelZone.tf max-규칙 | 매트릭스 level_tf가 시나리오 소비로 승격되는 시점(S4/S5) 재검 | S4/S5 |
| 7 | ENTRY_SETUP role↔측정 cohort 겸직(현 무해 — role 런타임 미소비) | role 기반 분기 도입 시 분리 재검 | S4+ |
| 8 | S2 이월(scout 게이트 워치종목 감시 비대칭·seed score 스케일) | 워치종목 스코어링 보장은 S4 러너 통합 시(스캔 실행 정책) | S4 |
