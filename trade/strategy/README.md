# trade/strategy — 신호·랭킹·전략 부착

**역할**: 봉에서 패턴·수급·펀더멘털 신호를 뽑아 점수화·랭킹하고 "이 후보는 어떤 전략으로 들어가는가"를 붙인다(흐름 3).

```
확정 봉·ScoutResult·provider 수급/펀더멘털·levels 좌표
 → 디텍터 → vote 태그 → family 점수 → 랭킹 → 매트릭스 lookup → 시나리오 좌표
 → RankedCandidate(등급·2단 라벨·granted_playbooks) · TradePlan · ScenarioMatchSet
```

`observe`가 호출하고 `entry`·`infra`가 산출을 소비한다. **순수 계층**(파일 IO·네트워크 0).

## 모듈

### 최상위 — 전략 정체성·좌표 (소비자: entry·infra·observe·application)

`strategy_spec.py` 전략 1급 선언+레지스트리 · `matrix.py` **스캔→진입 부착 단일 SSOT**(`resolve_row`) · `labels.py` 2단 라벨 · `trade_plan.py` **진입 기하 단일 계산 지점**(`build_trade_plan`·`build_ladder_plan`) · `scenario_template.py` 전투 양식 12가족 · `scenario_matcher.py` 후보×플레이북 매치셋 · `entry_gate.py` 전략별 진입 게이트 · `engine_registry.py` 엔진 존재 SSOT · `signal_contract.py` Signal 표준화 · `watchlist.py` 자동 등록·제거 판정 · `regime_plan.py` 국면 배합 · `catalog_match.py` 카탈로그 대조

### `ranking/` — 점수·등급·스크리너 (소비자: observe·learn·application)

`candidate_ranker.py` 랭킹+등급+매트릭스 부여(`rank`) · `family_score_aggregator.py` family 대표 점수 · `factor_normalize.py` 정규화·결합 · `swing_score.py` 스윙 스코어러 · `screeners.py` 명명 검색식 15종 · `thesis_classifier.py` 논리 메타·무효화 · `approach_router.py` 돌파 vs 지지 대기 · `activation_policy.py` 활성화 조건 · `core_screen.py` CORE 스크린 · `sector_peers.py` 동종업계 순위 · `investment_sleeves.py` 투자 렌즈 3종 · `quality_reversal_cohort.py` 우량×반전

### `signals/` — 신호 생산 (소비자: observe·learn·application·strategy 내부)

- **`enrich/`**(provider 게이트 soft 태그): `enrich_runner.py` 러너 테이블 · `flow.py` 수급·공매도·신용·거래원 · `fundamentals.py` Piotroski/SUE·DART · `intraday.py` ORB/VWAP·체결강도·OBI · `momentum.py` RS·팩터 · `news.py` velocity
- **`flow_signals/`**(순수 수급 신호): `supply_flow.py`·`short_interest.py`·`credit_balance.py`·`broker_flow.py`·`foreign_member_trend.py`·`order_book_imbalance.py`·`close_strength.py`·`execution_strength.py`
- **`fundamentals/`**: `piotroski.py` F-Score · `sue_pead.py` 어닝 서프라이즈 · `dart_disclosure.py` 부정공시 severity · `dart_disclosure_enrich.py` 표제→요약
- **`event/`·`factors/`**: `news_velocity.py` · `rs_rating.py` IBD RS 1-99 · `factor_momentum.py` 커널 셔틀
- **`route/`**: `engine_router.py` 후보→디텍터 라우팅 · `specialist_runner.py` 실행(`run_all_specialists`)
- **`specialists/adapters/`**(디텍터→`SpecialistVote`): `breakout_volume.py` 돌파·거래량 · `chart_patterns.py` 차트패턴 · `cohort.py` 추세·레벨 · `reversion.py` 반전·MTF · `_helpers.py` NOT_EVALUATED

### `signals/specialists/` — 순수 디텍터 (소비자: adapters·manage)

- **패턴**: `vcp.py`·`cup_handle.py`·`bull_flag.py`·`bull_pennant.py`·`ascending_triangle.py`·`descending_triangle.py`·`symmetrical_triangle.py`·`falling_wedge.py`·`rectangle_breakout.py`·`price_channel.py`·`double_bottom.py`·`double_top.py`·`triple_bottom.py`·`inverse_head_shoulders.py`·`head_shoulders_top.py`·`rounding_bottom.py`·`island_bottom.py`·`wyckoff_spring.py`
- **돌파·모멘텀·거래량**: `momentum.py` 52주 돌파·포켓피벗 · `pullback.py` 52주 고점 풀백 · `squeeze.py` BB/TTM · `limit_up.py` 상한가 거리 · `gapup_continuation.py`·`momentum_pullback.py`·`volume_surge.py`·`volume_dryup.py`
- **반전·평균회귀**: `crr.py` 하락장 저점매수 · `gapdown.py` 갭다운 리클레임 · `reversal_confirmation.py` falling-knife · `oversold.py`·`tail_reversion.py`·`connors_rsi.py`
- **컨텍스트·코호트**: `trend_state.py` 3-state · `trend_template.py` Minervini SEPA · `htf_support.py` 장기TF 지지존 · `weekly_bars.py` 주봉+MTF · `intraday_signals.py` ORB/VWAP/RVOL-pace · `anchored_vwap.py`·`swing_measurement.py`·`_util.py`

## 계약·불변식

- **전략 부착은 매트릭스 한 곳**: 어댑터는 vote 태그만 내고 `allowed_playbooks` 를 비운다. 진입 권한은 랭커의 `matrix.resolve_row` lookup 으로만 부여된다.
- **`entry_strategy`(2차 라벨)는 trade-inert**: 표시·매트릭스 키 전용, 랭킹·진입 게이트 무영향.
- **전체 평균 금지**: 점수 통합은 family 대표 점수.
- **좌표 재계산 금지**: 가격 좌표는 `trade/levels` 생산물을 소비만 한다. 진입 기하의 유일한 계산 지점은 `trade_plan.py`.
- **정직한 미평가**: 판정 못 한 축은 거짓이 아니라 `NOT_EVALUATED`로 남는다(`adapters/_helpers.py`).
- **순수**: 네트워크·파일 IO 0.

## 상태 파일·원장

없다. `shared/paths.py` 를 import하지 않는다. 영속은 호출자 몫 — 후보 파일 = `observe/orchestration/candidate_writer.py`, 워치리스트 원장 = `shared/watchlist.py`.

## 테스트

`tests/unit/` 평면·모듈명 대응 — `test_matrix.py`·`test_strategy_spec.py`·`test_trade_plan.py`·`test_scenario_matcher.py`·`test_screeners.py`·`test_thesis_classifier.py`·`test_engine_registry.py`·`test_<패턴>_specialist.py`·`test_kr_strategy_e2e_matrix.py`.

## 알려진 한계

- 전략 규칙·임계·사이징 정본은 `../../STRATEGY.md`. 코드와 다르면 코드가 사실.
- `signals/factors/factor_momentum.py` 는 셔틀이고 계산 SSOT 는 `shared/quant/factor_momentum.py`.
- `scenario_matcher` 가 지원 못 하는 셋업은 `UnsupportedScenarioSetup` 으로 raise된다. 후보 단위 흡수는 `infra` 루프 책임.

구조 지도 = `../../ARCHITECTURE.md`
