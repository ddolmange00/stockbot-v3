# trade/levels — 가격 좌표 SSOT (흐름 2)

> S0 골격. 상세 설계(소스별 좌표 병합·강도 알고리즘)는 S1에서 채운다.

## 역할
가격 좌표(지지/저항·피보·이동평균·Value Area·매물대·상한가 거리)의 **단일 생산처**. 여러 소스의 후보
레벨을 병합·강도 산정해 LevelMap을 낸다. 진입·손절·타깃 geometry의 원료 좌표를 소유.

## 입력 → 출력
- 입력: observe의 OHLCV·봉 데이터.
- 출력: `LevelMap`(RawLevel·LevelZone 병합 — engine/strategy/level_map.py 구조) → **strategy/**(시나리오 산출)·
  **entry/**(zone 도달 감시)·**manage/**(SL/TP 앵커)가 소비.
- 인접 계약: **소비처는 좌표를 로컬 재계산하지 않는다** — levels가 낸 LevelMap을 그대로 참조(SSOT).

## 이주 소스 (engine/ 현 위치)
- `engine/strategy/level_map.py` — LevelMap·LevelZone·RawLevel·LevelMapParams (스캐너 경로 단독 생산,
  현 docstring이 `trade_plan._scenario_target ← thesis_classifier.derive_scenario ← level_map` 소비 체인 명시).
- 현재 `engine/strategy/` 안에 trade_plan·strategy_spec과 동거 → 재설계 시 좌표 생산만 levels/로 분리,
  시나리오·전략 부착은 strategy/로 귀속(역할 분리).
- + 좌표 생산자 6종: `engine/signals/specialists/{_swings,weekly_levels,ma_levels,fibonacci_levels,
  overhead_supply,level_confluence}.py` → trade/levels/producers/ (트랙C).
- 대략 ~1파일 + 소비처 로컬 재계산 흡수. **S1-W1 이주 완료(경로): level_map → trade/levels/level_map ·
  생산자 6종 → trade/levels/producers/*.**

## 불변식 / red line
- **좌표 SSOT**: 좌표는 levels/에서만 생산. 소비처(strategy·entry·manage)의 로컬 재계산 금지(이원화 방지).
- look-ahead 금지(과거 봉 기준 좌표만).
- **멀티 타임프레임 1급(owner 2026-07-11 #2)**: LevelMap은 타임프레임(일봉/4h/1h)을 좌표의 1급 속성으로
  가진다. **소비 타임프레임은 levels가 정하지 않는다** — strategy/의 스캔→진입 정합 매트릭스가 스캔 전략별로
  지정(돌파 대기 후보에 4h 지지선 일률 적용 같은 오배선 차단). levels는 요청된 타임프레임의 좌표를 정직하게
  생산할 뿐(없으면 honest-None).

## 귀속 스테이지
S1(좌표 생산 분리 이주). 소비처 재계산 흡수 검증은 S3(strategy 결정핵)·S5(manage)에서 동반.

## 미해결 설계 질문
- 현재 level_map이 `engine/strategy/` 안에 있고 trade_plan과 결합 — levels/로 좌표만 떼어낼 때 시나리오
  산출(strategy 귀속)과의 경계선을 어디에 그을지(LevelMap 생산 vs LevelZone→진입/손절 매핑) → S1/S3 확정.
