# 03 market_context — plan (stage 세부·구현현황·잔여)

> 상위 지도·불변식·로드맵 = `flow/system_flow_map.md`(§2 stage표 03행·§11 F7 등록부). 이 문서 = 03 stage
> 세부만(중복 서술 금지). 이론 근거·출처·prior 수치 = 동급 `research.md`. 검수 표기 = self-reviewed, no
> cross-model. 흡수 원본 = 구 `plan/` 11파일 + `research/` 12파일(전량 흡수·유실 0).

## 1. 역할·입출력 계약

01·02가 만든 **종목별** 신호 위에 **scan-level 시장 환경**(regime/breadth/sector/flow)을 얹는 계층. 후보를
*만들지 않고* — 이미 좋은 후보를 (a)가짜 강세장(지수↑·종목↓)에서 빼고 (b)수급·테마 순풍에 태우고 (c)패닉에서
손 떼게 하는 **환경 필터/사이저**다. 순수 산출(trade-inert)·hard-block은 거래소 객관 4종만(§6).

| 항목 | 계약 |
|---|---|
| 입력 | 지수 OHLCV(KOSPI/KOSDAQ)·`MarketBreadthSnapshot`·투자자별 순매수(`InvestorFlowDay`)·섹터 거래대금·뉴스 타이틀 |
| 출력 | `MarketContext`(`engine/shared/contracts/market_context.py`) = board별 `BoardContext` 2세트 |
| MarketContext 4축 | **trend**(bull/sideways/bear) · **volatility**(calm/normal/elevated/panic) · **composite**(후처리 LABEL) · **kr_flow**(foreign_accum/distrib/neutral) + breadth·sector·theme numeric 부속 |
| kospi_regime | KOSPI 지수 state machine(bull/sideways/bear + dwell 히스테리시스) — **코호트 LABEL·NOT a gate**(kospi_trend_ok 영구제거 후 보존) |
| 소비 경로 | ①05 provenance(`market_regime` str + `market_context` dict superset) ②11 cohort stratify ③trader conviction/risk soft weight(REGIME_WEAK·차단 아님) |

## 2. 현구현 매핑 (engine/market_context/ + kernel)

> 구 `v3_discord/scanner/*`·`v3_trader/*` 경로는 Stage 4에서 `git mv`(byte-identical R100)로 현 위치 정착.

| 모듈 | 역할 | 상태 |
|---|---|---|
| `kospi_regime.py`(214) | `KospiRegimeState`(StrEnum bull/sideways/bear)·`compute_kospi_regime`·dwell run. 코호트 LABEL | ✅ live |
| `kospi_regime_feed.py`(246) | `KospiRegimeFeed` 거래일-인지 라이브 feed(KIS 지수 일봉→regime 수치·stale calendar-우선) | ✅ live(order_loop/observe:import) |
| `kis_index_records.py`(85) | `IndexBar`·`parse_index_daily_bars`(KIS 지수 응답→OHLCV). feed가 소비 | ✅ live |
| `market_breadth.py`(184) | `compute_market_breadth`·`_classify_health`(adv/dec·집중도→4단계 health). scan-level | ✅ live(provenance.market_regime) |
| `breadth.py` | `MarketBreadthProvider` re-export shim(← market_breadth) | ✅ live |
| `sector_rs.py`(172) | `compute_sector_rs_map`·`SectorRsLookup`(섹터 cap-weighted RS 랭킹) | ✅ live(enrich/momentum vote) |
| `market_context_builder.py`(139) | `build_market_context`·`_board_context`(breadth+지수+수급→board별 MarketContext) | 🔶 **dormant**(§5) |
| `theme_cluster.py`(141) | `detect_theme_clusters`(뉴스 타이틀→≥2 심볼 공유 키워드 클러스터). measurement substrate | ◻ **dormant**(소비자 0) |
| `engine/shared/quant/market_regime.py`(kernel) | `compute_trend_state`(5-metric vote+ADX)·`compute_volatility_state`·`compute_composite_regime`·`compute_kr_flow_state` | ◻ dormant(builder만 호출·builder dormant) |

**live 실소비 = kospi_regime(→conviction bear/sideways 조정·`conviction.py:221,240`) + market_breadth(→RG-M1
`breadth_cohort`) + sector_rs(→enrich SECTOR_LEADING/LAGGING vote).** board-level MarketContext 4축은 아래 §5-1.

## 3. 구현 현황 (Stage 4 완료 — byte-identical relocation·로직 변경 0·원칙 G 동결)

- **8 유닛 전량 이동 완료**(kospi_regime[첫 v3_trader→engine]·feed·kis_index_records·market_breadth·sector_rs·
  market_context_builder·theme_cluster·breadth 재이관). `git mv` R100(SHA-identical)·소비처 재배선 완전·
  pytest 4329 회귀 0·ruff clean·순환 0·order-path diff = import 경로 1줄뿐. ⇒ **03 stage 종료(8/8)**.
- **계약·builder 골격 존재**: `MarketContext`/`BoardContext`·`build_market_context`(board별 조립·결손=None
  data-honest)·`compute_trend/volatility/composite/kr_flow_state`(kernel) 전부 구현·테스트됨. **배선만 dormant**.
- 1차 PR 규율(`00_layer_design` 부록): provenance-only·ranking-inert — `market_regime` str 무변경(RG-M1 보존)+
  `market_context` dict를 superset으로 병존. per-stock 천장(overhead_supply·limit_up)은 **코드 이동 0**(§6 골든 불변식).

## 4. 잔여 작업 (prior-first·family={} 분리생산 → forward 측정 후 가중)

- [ ] **board-level builder 활성화**(§5-1 해소) — `scan_orchestrator:466`이 지수 bars·flow days를 build에
  전달(현재 breadth만) → trend/vol/composite/kr_flow 4축 채우기. **선결 = regime taxonomy 단일화**(§5-2 F7).
- [ ] **board 필드 선결**(`00_layer Q4` 대표님 채택) — candidate에 KOSPI/KOSDAQ 필드(pykrx `get_market_ticker_list`).
  없으면 board별 context 소비 불가 → 1차는 KR 1세트. cross-board divergence는 그 후 cohort 축.
- [ ] **theme_heat 배선**(theme_cluster dormant 해소) — 거래대금 HHI·breadth·대장주 입력 producer 배선 후 `theme_hot` 소비.
- [ ] **microstructure**(⏳ KIS vi_cls_code probe 게이트) — 미가용=`unknown`(≠`normal`·fail-open 차단)·CB/sidecar 지수 산출.
- [ ] **VKOSPI band·외국인 비중 등 synthesis prior 운영전 재계산**(KRX 실데이터 percentile·미가용시 None·0/VIX폴백 금지).
- [ ] **BEAR_ACCUMULATION playbook**(`01_bear_accumulation_design`) — Mode A(항상-ON cohort 태그·측정 전용
  필드만·`support_zone_lo/hi` 직결 금지=CX-5 authority surface) → Mode B(composite_regime 켜지면 regime 사이징 격상).
  신규 표면 3개(regime trigger 배선·긴TF[일/주봉] support zone producer·regime_size_mult 사이저=order-path·attended).
  나머지 ~80%는 재사용(quality_reversal_cohort·tranche_plan·reversal_confirmation 등 `01_bear` §7 매핑표).
- [ ] **04 ranking soft delta**(3단계·불변식 전환: byte-identity→"의도된 +δ만 랭킹 변화") — composite_regime/sector_leaders/
  theme_hot/index_up_breadth_down. weight=0이면 1차 PR 산출과 byte 동일 핀(off-by-default 회귀 가드).

## 5. 감사 findings (2026-07-05 — system_flow_map §11 F7 귀속)

**5-1. board-level MarketContext 전면 dormant 🔶.** `build_market_context` 호출(`scan_orchestrator:466`)이 지수
bars·flow days 미전달(`snap`만) → `_board_context`가 trend/vol/composite/kr_flow를 항상 None으로 산출, confidence=
n_breadth/`_N_SUB_STATES`=**1/7 고정**(`market_context_builder.py:90,128`). 계약·kernel 로직·테스트는 실존하나
프로덕션 unreachable. **breadth 1축만 실가동.** 해소 = §4 첫 항목(입력 전달 + taxonomy 단일화 선결).

**5-2. KOSPI regime 이원화 잠복(F7·§3-J latent coupling) S3.** 같은 KOSPI closes에 두 taxonomy 병존:
(A) `kospi_regime.py` `KospiRegimeState`(dwell 히스테리시스 state machine) = **order_loop/conviction 실소비**(live) vs
(B) `market_regime.py` `compute_trend_state`(5-metric vote+ADX14≥20) = **dormant builder 소속**. 두 함수 모두 라벨은
bull/sideways/bear로 동일하나 **분류 로직이 상이** → B 활성화(§5-1 해소) 시 같은 시장에 다른 regime 판정 divergence.
현재는 B가 dormant라 무해하나 착수 시 침묵 금지 → **해소 방향 = 활성화 시 taxonomy 단일화 선행**(어느 쪽을 SSOT로
삼을지 결정 후 다른 쪽을 파생/은퇴). §5-1 board 활성화의 선결 조건.

**5-3. theme_cluster 완전 dormant ◻.** 비테스트 소비자 0(grep 확인)·keyword producer 미배선·141줄. measurement
substrate(`test_measurement_substrate_present.py`가 삭제 방지 보호 — 제거 금지). 해소 = §4 theme_heat 배선.

**5-4. premarket breadth spurious WEAK S3(trade-inert).** 장전 close==open → `ad_ratio` 분모/분자 degenerate로
0 오분류(`market_breadth.py:149` `dec>0` 분기) → health WEAK 오판. provenance 메타 오염이나 랭킹-inert(현 무해)·
board 활성화 시 정합 필요.

## 6. 불변식 (원칙 A·G — 착수 시 사전 분리·CX-5 firewall)

1. **vote byte-identity(골든)**: per-stock 천장 신호(overhead_supply·limit_up = `KeyLevels.supply_zone_*`/
   `limit_up_price`, writer 직결)·per-stock vote(`KOSPI_REGIME_SOFT_WEIGHT`·`SECTOR_LEADING`/`LAGGING`)는
   **코드 이동 0**. 03은 scan-level 신산물 *추가*이지 per-stock 신호 이동 아님. 재이동 시도 금지(`00_layer §2.4` registry 명시).
2. **ranking-inert**: 1차 PR은 provenance-only(랭킹 순서 무변경). soft delta는 별도 3단계, "의도된 +δ만 랭킹 변화" 불변식으로 전환.
3. **look-ahead 차단**: 일간 sub-state = 완료 KRX 세션 후 계산→다음 세션 적용. 확정 외국인/기관 flow = **EOD-only**
   (장중은 추정가집계 timestamp+confidence haircut). NXT 시간외 바를 KRX 정규 ORB/VWAP에 혼입 금지(read-only 측정만).
4. **data-honest None**: probe/provider 미가용 = `unknown`(≠`normal`)·결손 sub-state = None+confidence 하향. 날조 0.
5. **hard-block = 거래소 객관 4종만**: circuit_breaker/sidecar/market_closed/data_quality_fail. **confirmed-panic 제외**
   (`00_layer §0.2` — anti-single-gate 철학·`activation_policy.py:18` regime gate 금지 CI 가드와 정합). 하락장=차단 아닌 축소.
6. **HTF zone authority surface(CX-5)**: `support_zone_lo/hi`는 `watcher._support_zone_override`·`level_respect`
   activation이 직접 소비 = 진입 권한 표면. `family_scores={}`만으로 trade-inert 아님 → 측정 단계는 별도 태그(`HTF_SUPPORT_ZONE_NEAR`)로만.


## F7-A 후속 (2026-07-06 검수 귀속 — v3-quant PASS with fix)
- [ ] **MINOR-1 구조 해소**: board 지수 시리즈의 마지막 봉 날짜를 metrics/provenance 에 동봉(stale 여부를
      cohort 층화에서 구분 가능하게 — 현재는 경고 로그만·시리즈는 계속 사용).
- [ ] **MINOR-2**: board 4콜 fetch 가 breadth 성공 블록 내부에 중첩(scan_orchestrator) — breadth 단독
      장애 시 board 축 유실. builder 는 breadth=None 허용이라 구조 필연 아님 → fetch 를 블록 밖으로
      분리(측정 커버리지 보존). 현재 무해(§3-J 침묵 금지 기록).
- INFO: 당일 투자자 수급 = KRX 잠정치 성격(PIT 적법·확정치와 미세차 가능) — cohort 라벨 드리프트 기록만.
