# S1 research — 커널(shared)·관측(observe)·좌표(levels) 재설계 조사 (2026-07-11)

> opus researcher 3트랙 병렬 → Fable lead 종합. 전 항목 file:line 실열람 근거(각 트랙 보고 원문은 세션 산출 —
> 본 문서가 load-bearing 사실+판정의 박제 SSOT). read-only 조사·코드 무접촉.

## §1. 확정 사실 (설계를 바꾸는 것들)

### 트랙A — engine/shared 50파일
- **kis 8파일 = 전부 read/공용 1차요소**(주문 발주 코드 0 — `__init__` 명시·grep 확정). KisOrderClient는
  `engine/entry/execution/`에 있고 shared/kis의 auth·config·rate_limiter·transport **+ KisReadOnlyClient**를
  소비. observe측 소비 10+·execute측 소비 4 → **양쪽 공용 = trade/shared/kis 확정**(U7 지지). 내부 DAG 순환 0.
- **토큰 캐시 무간섭 이미 정합**: `auth.py:66-79` 캐시 파일이 credential fingerprint별 분리(`kis_token.{env}.{fp}.json`)
  → QUOTE 2nd 키와 order 키 물리 분리.
- **문서 drift 2곳(교정 대상)**: migration_map §3-2("kis 8 → trade/execute/kis")·trade/shared/DESIGN.md
  이주소스("kis 제외→execute")가 U7/MASTER §2-A("trade/shared/kis")와 모순 — 코드 증거는 U7 지지.
- **candidate_brief.py = surface-only**(core 소비 0·out_discord 2) → trade/shared 귀속 부적합.
- **quant/cross_validation.py = inert substrate**(prod 소비 0·walk_forward/purged_cpcv 미배선 — 존재 assert 테스트만).
- **중복 numeric 헬퍼**: `_norm_ppf` ×2(risk_metrics:86·overfitting:77 — 구현 다름·drift 위험)·`_finite` ×5·
  `_check_returns`/`_all_finite`/`_finite_nonneg` 각 ×2.
- **env_loader**: Settings/load_env(순수)와 Guard 2클래스(:205·:233)는 분리 가능 — "파일 전체 REWRITE(S4)"는 과대 범위.
- rate limiter 현행: max_calls_per_sec default None·쿨다운 2.0s·`KIS_QUOTE_CALLS_PER_SEC` env로 별도 limiter
  (live_boot.py:128). **rate 전용 probe 스크립트 부재** — probe_kis_tick.py 템플릿 재사용해 신설(측정 4항: quote 실한도·
  캐시 무간섭·order 예산 비잠식·장중 게이트).

### 트랙B — observe (discovery·market_context·피드·U8)
- **U8 반증 1건**: `engine/orchestration/orchestrator.py` = LoopParams 하나뿐(폐기된 Phase-5A 루프의 **order-path
  risk config 잔재**, 소비자 = order_loop.py:124,283 유일) → observe 아님, **S4 order-path 귀속으로 정정**.
  진짜 스캔 오케스트레이터는 `engine/discovery/orchestration/scan_orchestrator.py`(기매핑 observe).
- **U8 확정 2건**: scan_profile→observe(순수·providers가 CAP_* 소비) · engine_registry→strategy — 단
  `emits_playbooks`가 통점(d) 하드코딩 태그의 실체이므로 **단순 MOVE 아닌 S3 D3 매트릭스로 흡수·REWRITE**.
- **regime 2경로 이원화**: (a) scan측 market_breadth→candidate provenance (b) 루프측 KospiRegimeFeed→tick label.
  둘 다 soft label(불변식6 정합)이나 산출이 분기 — 신 observe에서 **단일 regime SSOT** 통합, action lookup은
  S3 strategy 귀속(observe는 사실만 산출).
- **DailyBar 타입 중복**: kis_daily_records.py:34 vs shared/market_data/daily_bar.py:21 — 필드 동일 이중 정의.
- **theme_cluster 실질 미배선**: detect_theme_clusters 소비 0(tokenize_title만 소비됨) — honest-None 처리 대상.
- **funnel 약점**: universe 하드컷(시총 1000억·거래대금 50억 — 소형주 원천 배제)·quality gate corrupt 시
  stale 가려짐(early-return, 계약 결함 자인 주석)·liquidity 게이트 미분리(NOT_EVALUATED 고정)·scout 임계
  근거 미검증("Quant Researcher review pending" 잔존). **watchlist seed 주입점 = filter_universe 직후 union**
  (scan_orchestrator.py:247 지점 — S2 확정).
- **look-ahead 3계약(재작성 시 회귀 pin 필수)**: ①당일 partial 봉 baseline 제외 ②expected_bar_date exact
  stale 게이트(:81-94) ③now_iso 주입 강제(wall-clock fallback 금지, :391-392). + fail-soft 측정 sink 격리 5지점.

### 트랙C — levels·A3
- **level_map = 생산자 아닌 병합기**(301줄·순수 모듈·상위 import 0): 좌표는 specialist들이 KeyLevels로 생산
  (weekly 3.0/daily_struct 2.0/volume 2.0/ma 1.5/pattern 1.5/fib 1.0/intraday 1.0 가중) → greedy 클러스터
  (0.5×ATR·first-value 기준) → LevelZone(strength=Σweight+diversity 0.5).
- **이중 클러스터링(핵심 결함)**: candidate_ranker.py:493의 `compute_level_confluence`가 level_map
  `_zones_from_raws`와 **동일 greedy 프리미티브의 flat 중복 구현**(level_map.py:17-20이 자인) — §9③ 소스분기.
- **A3-① 거래량 임계 피벗 게이트 = 부재 확정**(zigzag `_swings.py:61-103` 순수 가격·거래량 무관. VAP prominence
  게이트는 volume-at-price 질량이라 별개 메커니즘. 아날로그 = htf_support reclaim_vol_mult 1.2). → 차용 유효.
- **A3-② 역할 반전 = 정적 암묵만**(LevelZone.side를 스캔마다 재계산 — 매 스캔 stateless rebuild). 명시적
  zone identity+close-confirmed 전이 상태머신 부재. 재사용 프리미티브 = close_confirm_break.py(M-8).
- **멀티TF**: LevelZone에 tf 필드 부재(TF가 weight에만 녹음). KIS에 4h/1h 네이티브 없음 — **1분봉 리샘플로
  증분 API 비용 0**(이미 페치한 분봉 재사용). 요건 = 리샘플 유틸+tf 필드+생산자 태깅.
- **경계 절단선**: "존을 생산/질의 = levels, entry/stop/target 매핑 = strategy". level_map 통째 levels 귀속
  가능. nearest_support_zone_below/build_structures_below = 순수 geometry(levels 귀속 정합).

## §2. lead 판정 (S0 잔여 + 조사 발생 판정 — 전건 확정)

| # | 판정 | 근거 |
|---|---|---|
| P1 | U8 최종: orchestrator.py(LoopParams) → **S4 order-path 귀속**(observe 취소) · scan_profile→observe · engine_registry→**S3 REWRITE**(D3 매트릭스 흡수) | 트랙B 반증 |
| P2 | candidate_brief → **S6 discord/ 귀속**(S1 이주 제외·원위치 잔류) | surface-only 실측 |
| P3 | env_loader = **파일 통째 S1 MOVE**(Settings/load_env/Guard 포함·byte-identical), Guard 재작성은 S4에서 그 파일 수정 | 한 파일 두 위치 분할이 더 위험 |
| P4 | numeric 헬퍼 통합 = **S1 내 별도 개선 슬라이스**(W2-c) — byte-identical 이주 후 거동보존 리팩터+재테스트 | MOVE-BI와 분리 |
| P5 | cross_validation = 이주 + "inert substrate(미배선·S5 측정 배선 후보)" 주석 lock(삭제 금지) | 측정 기반 |
| P6 | 이중 클러스터 통일 = **W2-a 채택**(단일 cluster_levels SSOT + count/weighted 2 투영·거동보존 검증) | §9③ 해소 |
| P7 | 멀티TF = **W2-a에 tf 필드+리샘플 유틸까지**(태깅만·소비 TF 선택은 S3 매트릭스) | 비용 0 확인 |
| P8 | A3-① vol_strength = **W2-a에서 스키마+메타 부착까지**(weight 승격 계수는 env prior 노출·기본 보수적), A3-② = **role/zone_id 스키마만 S1**·전이 집행은 S3/S5 | prior-first·stateful 전환은 소비자와 결합 필요 |
| P9 | regime 단일 SSOT 통합 = **W2-b 채택**(scan측·루프측 산출 통합·soft label 불변·lookup은 S3) | 이원화 해소 |
| P10 | DailyBar 중복 제거 = W2-b(canonical daily_bar.DailyBar로 통일·소비자 kis_indicator_feed 재검) | 타입 SSOT |
| P11 | quality gate corrupt/stale 병렬 수집 계약 교체 = W2-b(신 파일 재작성 기회·기존 판정 결과는 동등성 검증) | 계약 결함 자인 |
| P12 | universe 하드컷·scout 임계 재정초 = **S1 범위 아님** — S2(워치리스트 seed)·S3(스캔 전략)에서 research prior로 | 랭킹·전략 결합 |
| P13 | 문서 교정(migration_map §3-2 kis stale·U8 노트·trade/shared/DESIGN.md 이주소스) = W1에 포함 | §3-J 모순 방치 금지 |
| P14 | KIS_QUOTE_* rate probe = probe 스크립트 신설·**장중(평일 09:00~15:20 KST)에만 실행** — S1 완료 게이트가 아닌 독립 probe 태스크(측정 4항) | 장외엔 무의미 |

## §3. 슬라이스 구조 (plan.md가 계약화)

- **W1 물리 이주+전역 재배선(기계적·byte-identical)**: shared 커널(quant·indicators·utils·contracts[제외 2]·kis)
  → trade/shared/* · market_data → trade/observe/market_data · 피드 4종 → trade/observe/feed ·
  discovery+market_context → trade/observe/* · level_map+레벨 생산자 6종 → trade/levels/* · 전 repo import
  전역 재배선 · 구 파일 삭제(shim 금지) · 문서 교정(P13). 검증 = pytest 전체 + ruff + import-smoke.
- **W2 업그레이드(병렬 3, W1 그린 후)**: a) levels(이중 클러스터 통일·tf 필드·A3 스키마) b) observe(DailyBar
  통일·quality gate 계약·regime SSOT·theme honest-None) c) shared(numeric 헬퍼 통합).
- **독립 probe**: KIS_QUOTE_* rate(장중 게이트).
