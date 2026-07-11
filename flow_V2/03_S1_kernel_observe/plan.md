# S1 — 커널·관측·좌표 재설계 이주 (계약)

> research = [research.md](research.md) (조사 3트랙 + lead 판정 P1~P14). 이주 철학 = MASTER §5(재배치 금지·
> 신 구조에서 개선. 단 W1은 "물리 이주+재배선"이 목적이므로 byte-identical, 개선은 W2가 담당 — 두 파동 분리가
> 회귀 절연).

1. **목표 결과**: ①trade/shared(quant·indicators·utils·contracts·kis)·trade/observe(market_data·feed·discovery·
   market_context)·trade/levels(병합기+생산자 6종)가 실코드로 존재하고 전 repo가 신 경로만 import(구 engine/shared·
   engine/discovery·engine/market_context·engine/strategy/level_map·v3_trader 피드 = 삭제, shim 0) ②W2 개선 3종
   반영(이중 클러스터 SSOT·멀티TF tf 필드·A3 스키마 / DailyBar 통일·quality gate 계약·regime SSOT·theme
   honest-None / numeric 헬퍼 통합) ③문서 교정 3곳(P13).
2. **검증**: `.venv/bin/pytest tests/ -q` 전체 PASS(baseline 9386±신규) + `ruff check` 0 + import-smoke
   (`python -c "import trade.shared.quant, trade.shared.kis, trade.observe, trade.levels"`) + W2 각 항목
   거동보존/신규 테스트. 실패집합 ⊆ 비교(신규 회귀 0 증명).
3. **제약**: 실매매 금지 불변(ENABLE_TRADING 게이트·kill_switch·발주 경로 무접촉 — order-path 파일은 import
   경로 갱신 외 수정 금지). look-ahead 3계약 회귀 pin(research §1 트랙B). 비밀값 출력 금지.
4. **경계**: 쓰기 = trade/*·tests/*·flow_V2/03_*·migration_map(교정)·기존 engine/v3_trader(이주 대상 삭제와
   import 재배선만). 금지 = engine/entry·risk·position·orchestration/runtime 로직 수정(경로 갱신만)·
   strategy_catalog·candidate_brief 이동(P2)·env/ 파일.
5. **반복 전략**: W1(opus coder 1기·기계적) → 전체 pytest 그린 → W2 병렬 3기(opus·파일 소유 분할) →
   v3-quant 검수(scanner-side) → 보완 → result.md. 슬라이스마다 커밋.
6. **완료 조건**: 1의 ①②③ + 2의 검증 출력 인용 + 검수 verdict + result.md + STATUS 갱신 + 커밋.
7. **일시정지 조건**: W1 후 실패집합에 order-path 테스트 신규 실패 포함 시(경로 갱신 실수 아닌 거동 변화
   의심) STOP·원인 확정 전 W2 미착수. 같은 blocker 3연속 시 아키텍처 재검.
8. **증거 기록**: result.md에 pytest/ruff 출력·실패집합 비교·검수 verdict.

## W1 — 물리 이주 + 전역 재배선 (byte-identical)

| 이동 | 대상 → 새 위치 |
|---|---|
| quant 16·indicators 2 | engine/shared/{quant,indicators} → trade/shared/{quant,indicators} |
| utils 8 (env_loader 통째 — P3) | engine/shared/utils → trade/shared/utils |
| contracts 9 (strategy_catalog·candidate_brief 제외 — P2·U4) | engine/shared/contracts → trade/shared/contracts |
| kis 8 (read 스택 — U7) | engine/shared/kis → trade/shared/kis |
| market_data 4 | engine/shared/market_data → trade/observe/market_data |
| 피드 4종 (U7) | v3_trader/execution/{kis_daily_records,kis_feed,kis_minute_feed}·v3_trader/feed/replay_feed → trade/observe/feed |
| discovery 34 | engine/discovery → trade/observe/{providers,gates,classify,orchestration} |
| market_context 10 | engine/market_context → trade/observe/market_context |
| scan_profile (U8) | engine/orchestration/scan_profile.py → trade/observe/scan_profile.py |
| levels (병합기+생산자 — 트랙C) | engine/strategy/level_map.py → trade/levels/level_map.py · signals/specialists/{_swings,weekly_levels,ma_levels,fibonacci_levels,overhead_supply,level_confluence}.py → trade/levels/producers/ |
| 문서 교정 (P13) | migration_map §3-2 kis→shared 정정·U8 노트 정정(orchestrator=order-path config)·trade/shared/DESIGN.md 이주소스 정정 |

- 전 repo import 전역 재배선(engine.shared→trade.shared 등) 후 **구 파일 삭제**(re-export shim 금지 — 도리 B).
- engine/ 잔여 모듈(signals·ranking·entry·risk·position·runtime 등)은 신 경로를 import하도록 경로만 갱신
  (로직 무수정). 테스트도 경로 갱신(KEEP+REPATH 분류 = research 트랙A·B·C).
- 잔류(이번 아님): strategy_catalog(S3)·candidate_brief(S6)·engine/orchestration/{orchestrator,engine_registry}
  (S4/S3)·scan_runner(S4 러너 통합)·kis_indicator_feed(S3 signals와 함께 — 단 import 재배선은 W1에서).

## W2 — 업그레이드 (W1 그린 후 병렬 3, 전부 trade-inert)

- **W2-a levels**: ①단일 `cluster_levels()` SSOT + 2 투영(count/weighted) — ranker의 compute_level_confluence
  중복 제거·거동보존 검증(P6) ②LevelZone `tf` 필드 + 1분봉→60m/240m 리샘플 유틸 + 생산자 tf 태깅(P7)
  ③A3 스키마: `_swings` vol_strength 메타(피벗 봉 거래량/거래량MA 배수·완료봉만) + LevelZone `role`/`zone_id`
  필드(P8 — weight 승격 계수 env prior·기본 보수, 전이 집행은 S3/S5).
- **W2-b observe**: ①DailyBar canonical 통일(P10) ②quality gate corrupt/stale 병렬 수집 계약(P11 — 판정
  동등성 검증) ③regime 단일 SSOT(scan측·루프측 산출 통합·soft label 불변, P9) ④theme detect honest-None 정직화.
- **W2-c shared**: numeric 헬퍼 통합(`_numeric.py` — _finite류 5모듈·_norm_ppf 단일화, 거동보존 재테스트, P4).

## 독립 probe (S1 게이트 아님)
- KIS_QUOTE_* rate probe 신설(probe_kis_tick 템플릿) — 측정 4항(research §1 트랙A). **평일 09:00~15:20 KST에만
  실행**(P14). 결과는 `KIS_QUOTE_CALLS_PER_SEC` 실증값으로 env 반영.
