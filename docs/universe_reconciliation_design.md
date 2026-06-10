# Universe 재정합 설계 (SSOT) — 워치리스트 "소형 성장주" 의도 vs 스캐너 하한

> 산출: 체계적 멀티에이전트 파이프라인(research4→design→review→grade→gap-fill→plan, 12에이전트) + **메인 Claude 실코드 ground-truth**.
> 등급: **B → 설계 합성의 seam은 unbuildable(검수 2 MAJOR 적발), 그러나 PLAN이 더 안전·깨끗한 방향으로 재정립**.
> 검증 티어: deep-review 렌즈 + ollama narrow(deepseek-r1, 모델 독립) + 규율 + 메인 ground-truth. frontier(Codex) 교차 없음(scanner-side 자급, `internal_review §3`).
> 작성 2026-06-10.

---

## 0. 문제
워치리스트 시스템 의도 = **"가격 저렴 + 뉴스 양호 + 재무 탄탄한데 차트만 약한 소형 성장주" 추적**
(`watchlist_scalein_design_catalog.md:14`). 그러나 스캐너 universe 단일소스가 **소형주를 배제**:
`KR_MIN_MARKET_CAP_KRW=1000억`, `KR_MIN_TURNOVER_KRW=50억`, price 500–50만 (`krx_universe.py:23-26`, ✅ 확인).
VALUE_PULLBACK 분석이 노출(HARD-AND=0/80, 그 중 일부는 소형주 배제 탓).

## 1. ★검수가 적발한 것 — "하한을 낮춰 universe를 넓힌다"는 위험 (실코드 확인)
설계 합성의 1차 seam(단일 `universe_params`로 `run_scan` 확장)은 **빌드 불가**. 2 MAJOR(메인 ground-truth):
- **MAJOR-1 (seam이 트레이더로 샌다)**: `run_scan`엔 `filter_universe(raw)`가 **단 하나**(`scan_orchestrator.py:234`). 그 결과 `universe`가 `write_candidate_file`(:446) **와** `_update_thesis_tracking`(:463, 쓰여진 파일을 re-read해 thesis 파생)에 동시 공급. production `output_dir=shared/candidates`(트레이더가 glob). → **단일 필터를 넓히면 소형주가 트레이더-소비 파일 + thesis로 곧장 누수** = 주장한 격리의 정반대.
- **MAJOR-2 (family_scores는 방어가 아니다)**: `candidate_ranker.rank`는 `(-context_score, symbol)`로만 정렬, `context_score=scout_score`. `family_scores`는 emit되나 **정렬 키에 없음**(✅ `_build_ranked` 주석 "랭킹 미사용"). → family 비움은 **inert(점수 안 더함)이지 protective(못 끌어내림) 아님**. "family 비워서 top-N 못 든다"는 거짓.
- **BLOCKER (LIMIT 비용 붕괴)**: `slippage.py:115` — LIMIT은 `half_spread`만 반환(sqrt impact·taker 없음). 워치리스트 주력 주문=resting-LIMIT → A6가 진짜 주문형태를 모델하는 순간 소형주 size-aware 비용이 **고정 스프레드 절반으로 붕괴**(원칙 G 거짓안전). ⚠️**단 현재는 latent**: `round_trip_for`가 market_* 인자 미전달 → 양 leg MARKET 기본 → 오늘은 full sqrt 부과. A6 순서가 결정적(아래).

## 2. ★재정립된 핵심 사실 (PLAN이 발견, 메인 확인) — universe를 넓힐 필요가 없다
**소형주 UNIVERSE_FILTER reject는 이미 forward 측정되고 있다.** `_collect_reject_records`가 `raw`(full pre-filter
market) 전체를 순회하며 universe 탈락 종목마다 `UNIVERSE_FILTER` reject를 emit(turnover look-ahead-safe 영속,
`scan_orchestrator.py:598-600`, ✅ 확인). `load_reject_records`는 gate로 필터 안 함. (06-09 funnel: raw 10,120 →
universe_filter 차단 8,428 → 이 8,428이 전부 reject로 측정.)

→ **소형주 forward PRICE 측정은 이미 존재. filter_universe를 손댈 필요 없다.** 빠진 건 둘:
1. **A6 비용 정직성** — 이미 측정 중인 소형주 reject edge를 *진짜* net-of-cost로(과소측정 아님).
2. **소형주 다일(multi-day) thesis 채널** — thesis는 written top-N에서만 파생되므로 소형주는 per-day reject로 측정될 뿐 **여러 날 추적 안 됨**(워치리스트의 본질).

### ⚠️ 메인이 추가로 확인한 한계 (PLAN이 부분적으로 가린 점, 원칙 A)
UNIVERSE_FILTER reject는 **specialist 신호를 안 갖는다**(specialist는 universe 내 scout-passer ~80개에만 실행;
06-09 funnel: specialist 도달 80건). → reject_records로는 소형주 **forward PRICE**는 측정해도 **신호-조건부
cohort(우량∧reversal)**는 측정 불가(그 신호가 소형주엔 계산된 적 없음). 그걸 측정하려면 **측정 universe(낮은 하한)에서
펀넬(scout+specialist+enrichment)을 돌려야** 함 — 이는 written/trade universe와 분리된 별도 측정 경로(M-INTAKE 확장).

## 3. 채택 방향 (안전·원칙 G)
- **거래 universe 하한(1000억/50억) 절대 불변** (`krx_universe.py:23-26`). 거래되는 종목은 mid-large만 유지(2682 baseline 회귀 0).
- **`filter_universe`를 write/thesis seam에서 넓히지 않는다** (MAJOR-1 seam 영구 기각).
- **A6(size-aware 비용 정직화)를 HARD PREREQUISITE로**: 소형주 edge를 net-of-REAL-cost로 측정 못 하면 거짓 edge가 promotion 오염.
- 소형주 forward PRICE는 reject_records로 이미 측정. **신호-조건부 측정**은 측정-전용 universe 펀넬 + thesis 채널(분리).
- **거래 자격(trade-eligibility)은 전부 게이트**(order-path, 측정 후 + Codex/attended + L3 probe).

## 4. 슬라이스 (★PLAN 순서, 의존성)
| 슬라이스 | 파일 | trade-inert | 게이트 |
|---|---|---|---|
| **A6a** 측정 스프레드 tier화 (HARD 선결) | `reject_tracker/models.py` | ✅ | none(자체스택) |
| **A6b** backtest size-aware 배선 + LIMIT-entry/MARKET-exit 형태 (A6a 후) | `common/quant/backtest.py`·`thesis_cohort.py` | ✅ | none(자체스택 + ollama narrow) |
| **M-INTAKE** 측정-전용 소형주 thesis 채널 (reject_records 파생; 필요시 측정 universe 펀넬) | `scan_orchestrator.py`·`thesis_store.py` | ✅ | none(boundary+look-ahead 렌즈, AST 가드) |
| **[GATED] T-PROMOTE** 거래자격 선결(risk_flag emit·tier 전파·ADV cap·VI/±30% 인지) | `signal_enrichment.py`·`candidate_schema.py`·`order_loop.py`·`risk_sizer.py`·`risk_engine.py` | ❌ | 측정 edge 입증 + 오너 결정 + 모델독립 교차 + attended + L3 probe(BLOCKED) |

### A6 순서 (결정적)
**A6a(스프레드 tier) 먼저, A6b(LIMIT-leg 현실화) 나중.** 역순이면 소형주 비용 정직성이 *감소*한다 — LIMIT leg는
`half_spread`만 부과하므로(`slippage.py:115`) 스프레드가 size 신호의 **유일한 축**이 되는데, tier화 전에 LIMIT을 모델하면
고정 10bps 절반으로 붕괴. `measurement_spread_bps=10.0`(`models.py:364`)을 turnover/ADV-tiered 대표 스프레드로 교체.

### A6 임계 (R-A 권고, 산수 grounded)
equity 1억·notional 20% cap(2천만)에서 participation = 2천만/ADV: ADV 50억→0.4%(안전), 10억→2%(안전),
5억→4%, 2억→10%(impact 1.2–2.2%). 측정 하한 후보 = 시총 300억/거래대금 10억(KOSDAQ 상폐심사 플로어
schedule 2028=300억과 정합). **단 스프레드 tier VALUES는 KR L1 실측 전까지 명시적 보수 가정**(KIS L1 probe vs
turnover-tiered 대표값 = 오너결정). 미보정 가정 위 측정은 provisional 신호이지 promotion 정당화 edge 아님.

## 5. 트레이더 선결 결함 (T-PROMOTE, 거래자격 전 필수 — 측정엔 무관)
- `_ENTRY_TIER='large'` 하드코딩(`order_loop.py:150,1745,1789`) → 소형주도 large(atr_mult 1.2)로 사이징 → micro/small wider-stop 보호 미발동. `CandidateItem`은 market_cap/turnover 미전달(`candidate_schema.py:98`, liquidity 점수만).
- `low_liquidity`/`thin_float` risk_flag **producer 0곳** → `risk_engine` LIQUIDITY_TOO_LOW가 **dead path**.
- RiskSizer에 **ADV/참여율 cap 없음**(`risk_sizer.py:55` max_position_pct만). → `min(20% cap, ≤2% ADV)` 추가 필요(20% 하드플로어 불변).
- order-path에 VI/±30% 가격제한/circuit 핸들링 **없음** → L3 라이브 probe(BLOCKED).
- ATR tier 테이블 위치 = `risk_sizer.py:37-46`(large 1.2/small 2.0/micro 2.5). (설계 합성의 order_loop.py:39-45 인용은 오기, 정정.)

## 6. 오너 결정
- **A (전략, 권고)**: 거래 universe 넓히지 않는다. 소형주 측정 substrate는 이미 존재(reject_records). **A6 정직화 + 측정-전용 thesis 채널만** 추가. 거래자격 확대는 측정 edge 입증 후 별도 게이트 결정.
- **A6 스프레드 tier 소스**: turnover-tiered 대표 스프레드(싸다·scanner-side) vs KIS L1 실측(라이브 probe). 권고=측정층은 turnover-tiered 보수 가정, L1은 별도 attended order-path 슬라이스.
- **A6b 비용 basis**: LIMIT-entry + MARKET-exit(코드 일치). both-LIMIT은 절대 floor 금지(강제청산=MARKET-under-stress).
- **measurement_sigma_daily_bps=200**(`models.py:363`)도 cap-invariant — 소형주 고변동을 sigma 축에서 과소페널티. A6가 sigma도 tier할지 vs sqrt(notional/ADV) 항만 의존할지 결정.
- **신호-조건부 소형주 측정**(메인 §2 한계): reject_records는 PRICE만 → 측정-전용 universe 펀넬로 specialist를 소형주에 돌릴지(별도 슬라이스, 비용↑) 결정.
- T-PROMOTE 착수 시점: 측정 edge 입증 후로 연기 권고(원칙 G·order-path).

## 7. 잔여 위험
- frontier(Codex) 교차 부재 — A6b LIMIT-leg 비용은 미묘한 다파일 산수라 7B 약함 → 쿼터 가용 시 `/codex-quant` gold 권고(가산).
- A6 tier 값은 미보정 보수 가정(KRX 로그인게이트로 소형주 ADV 분포 sandbox 미측정).
- T-PROMOTE 4선결 미빌드 시 universe가 트레이더 도달하면 liquidity 백스톱 silent inert(dead path).
- KR ±30%/VI/조작(작전주, 2026 Samchundang -37% 등)은 order-path 미처리·L3 BLOCKED.
- 합성 DESIGN의 단일 universe_params seam은 **재부활 금지**(트레이더 누수).
- 신호-조건부 소형주 cohort 표본이 충분히 쌓일지 미측정 — sparse여도 정직(family 비움·INSUFFICIENT verdict).
