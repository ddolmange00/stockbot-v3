# plan/MEA — 측정 (사다리 70 VALIDATION ENGINE · 60 HUMAN)

> 열린 항목만. 닫히면 지우고 `CHANGELOG.md` 한 줄. 레인 태그·사다리 = `PLAN.md`. 설계 원문을 길이 때문에 요약하지 않는다.
> 판정: `[100·C]` = 판단 정확성·리플레이 정직성·Human loop 원장(S4 하네스가 90 acceptance runner 가 되기 위해 필요). `[R]` = 알파·코호트 탐색 측정(100 이후 전략 튜닝 단계에서 수행).

## 4. MEA — 측정

- [ ] MEA-12 `[100·C]` 지표 검산(대표님 2026-09-15): 지표마다 기준값 fixture(수작업 계산·문헌 예제)로 단위 테스트 + look-ahead 감사(완료봉·as_of)를 quant-reviewer 가 1회 전수. 결과 = STRATEGY prior 표(BP-7) 의 "현행값" 열.
  - 20 B: Rust 커널 이식 시 같은 fixture 로 Python parity(`stockcore` PyO3) — 지표 정의(결손 처리·최소 관측 수·세션 경계·봉 종료 시각·조정 기준·반올림)는 `STRATEGY.md`·전략 패키지가 소유.
- [ ] MEA-4 `[100·C]` ASOF 태그 무한 카디널리티 → provenance 필드 이관(구 F3, quant).
- [ ] MEA-10 `[100·C]` SB-4: replay 산출 라이브 덮어쓰기 가드·resim n=0 위장·"LIVE funnel" 라벨·`/api/shadow` 소비자 0. S4 선행.
  - 70: 리플레이 산출은 `outcomes/` 별도 파티션, 라이브 원장과 writer 분리(single writer).
- [ ] MEA-11 `[100·C]` DK-8 잔여: shadow deny 원장 스탬프·us_shadow_book 무배선·사다리 스탬프 누락·번들 2-writer TOCTOU.
  - 40 D: deny/no-trade 도 `StateTransition` 이벤트로 Decision Tape 에 남김(why-not provenance, 100 조건 7).
- [ ] MEA-14 `[100·C]` 관측 5축(`ARCHITECTURE.md` §8) + 유효 베팅 수·섹터 합산 노출 표시(§8 표) — `gate_funnel.v1`·`data_completeness.v1` 확장 + 의미 단위 지표(`decision_age_ms`·`unknown_rate_by_capability`·`capital_denial_reason` 등).
  - (IN-0036) 노출 집계 축 = gross/net·sector·theme·factor·issuer·currency·event-risk, pending order/reservation 포함 · 화면은 어느 전략·lot 이 노출을 만들었는지 drill-down.
- [ ] MEA-13 `[100·C]` Human/Brain cohort(§11·§14): 토스 수동 체결 → `HUMAN_DECISION_EVENT` + Brain intent 스냅샷 + divergence, Decision/Outcome Quality 분리(60 HUMAN — `human.sqlite` `human_decision_events`).
- [ ] MEA-1 `[R]` conviction A등급 도달률 실측.
- [ ] MEA-2 `[R]` 강등·loose 사유 디스크 영속.
- [ ] MEA-3 `[R]` 슬리피지 분해 영속(체결 모델 3 arm 과 함께 — `STRATEGY.md` §11).
- [ ] MEA-5 `[R]` tag_edge 데스크 카드.
- [ ] MEA-6 `[R]` 잔여: narrative_coverage 분자·정산기·COUNTER_TREND registry 등록.
- [ ] MEA-7 `[R]` DK-16 이벤트 창 forward 성과 비교(조정은 측정 후).
- [ ] MEA-8 `[R]` DK-17 국면 판정 정산기(+5/+21 세션)·US SPY 축.
- [ ] MEA-9 `[R]` S11 US 역행 강도 발화 분포·`min_symbols/min_down_days` 적정성.
- [ ] MEA-15 `[100·C]` **연구 유효성·승격 거버넌스**(IN-0017, 70 — `STRATEGY.md` §11 [목표]): 데이터 구간 = DEV / VALIDATION / FINAL_UNTOUCHED, FINAL_UNTOUCHED 는 promotion 직전 제한 횟수만 개봉 · holdout_id 마다 개봉 횟수·주체·strategy_version append-only 원장 · holdout 결과를 본 뒤 전략/피처/PM/비용모델이 바뀌면 그 holdout 은 untouched 아님(새 버전 = 새 검증 경로) · overlapping horizon 은 availability 기반 purge/embargo 검증 · Shadow 튜닝도 데이터 사용(같은 기간을 다시 OOS 라 부르지 않음) · promotion evidence bundle = trial lineage·failed_siblings·data/feature/package/fill/cost version·untouched 결과·realistic/stressed Shadow 결과 · 미달 전략은 낮은 authority 유지 또는 NO_NEW/RETIRED, 결과 삭제 금지 · 수익성 기준 ≠ 플랫폼 correctness 기준(서로 덮지 못함). 종결 = 100 이후 튜닝이 새 Package/version + evidence bundle 생성으로만 반복.
  - (IN-0083) 난수 규율: RNG algorithm/version + seed 를 trial manifest 에, 병렬 worker 는 stable stream partitioning · seed 미지정 실행은 promotion evidence 생성 불가 · live core 는 RNG 의존 결정 금지.
  - (IN-0087) 라벨 계약: horizon 종료 전 상폐·거래정지·데이터 종료는 censored 로 구분(강제 win/loss 금지) · intrabar target/stop 동시 도달은 ambiguous precision tier · label generator version 을 trial fingerprint 에.
  - (IN-0088) 유효표본: 겹치는 보유기간·동일 섹터 군집·반복 심볼 노출을 반영한 effective n 을 raw n 과 구분해 승격 게이트에 사용 · 상위 1~2 거래 기여율 보고, slice 표본 부족은 shrinkage 또는 ABSTAIN.
  - (IN-0089) champion/challenger: Registry 에 champion·challenger 명시, challenger 는 evidence 통과 전 authority 0(shadow-only) · 같은 시장 기간 decision divergence·결과 차이 비교 · 승격 후 기존 champion 은 NO_NEW + open position pin 유지, rollback 조건·evidence 무효 범위 사전 정의(staged allocation 은 `[R]`).
  - (IN-0098) 재현 capsule: ReleaseBundle id + package set + RuntimeConfig hash + dataset generation + universe/calendar/corporate-action revision + fill/cost model + seed 를 한 capsule 로, 입력이 retention 으로 삭제되면 restore 위치·checksum 을 capsule 에 기록 · capsule 하나로 isolated 환경 replay 명령 생성, 월 1회 샘플 복원 재현 검증.
