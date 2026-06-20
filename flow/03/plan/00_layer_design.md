# flow/03 market_context — 단일 레이어 이론 설계

> 작성: 2026-06-20 · 트랙: flow/03 market_context 통합
> 입력: `flow/03/research/{regime_detection,market_breadth,sector_rotation,volume_profile,kr_microstructure,theme_momentum}.md` (6주제 종합)
> 목표: 시장맥락 신호가 **5곳에 분산**(specialist regime/매물대/상한가 · enrich sector · scan-level breadth) +
> `theme_cluster` dangling 인 현 상태를 **단일 `MarketContext` stage**로 통합. 목적 함수 = 최고 수익률.
> 규율: 원칙 A(추정 금지·식별자는 실코드 grep 확정)·골든 불변식(stage 이동 시 vote byte-identity)·
> measure-first 잔재(원칙 G)는 flow/00 패러다임대로 "측정-우선 게이트 강제"는 폐기하되 **family={} 분리 생산은 유지**
> (분리 생산 = 과적합 방어이지 절차주의가 아님 — flow/00 §0 "동작 정확성/구조" 유지 항목과 정합).

---

## ★ 대표님 결정 (2026-06-20 /goal) — 이 블록이 아래 본문 권고를 override

- **Q1 매물대/상한가** = 현 위치 유지(per-stock specialist, byte-identity 보존). market_context는 scan-level 환경만. (본문 권고대로)
- **Q2 weight** = 보수적 자동 시작(±0.05) 후 11 stage forward edge 측정 튜닝. (본문 권고대로)
- **Q4 board** = **candidate에 board(KOSPI/KOSDAQ) 필드 추가**(스키마 변경·즉시 분리). ⚠️ 본문 §0.3/Q4 권고는 "1차 KR 1세트·후속 분리"였으나 **대표님은 즉시 board 필드 추가 채택** → board 매핑(pykrx `get_market_ticker_list`) 선결 포함. 1차 PR byte-identity는 "기존 필드·순서·값 무변경 + board/market_context 신규 optional 필드만 추가"로 재정의.
- **Q3 패닉/하락장** = ★**진입 차단 안 함**. confirmed-panic도 entry-gate 제외 — 거래소 객관 4종(CB/사이드카/market-closed/data-fail)만 hard_block. **§0.2의 "별도 계좌-보호 breaker" 권고는 기각**(대표님: 차단 안 함). 기존 stop/A3 drawdown breaker는 별개 레이어로 유지(market_context 무관).
  - ★ **하락장 = 장기 지지선에서 우량주 담을 기회**. composite_regime(하락장)은 차단이 아니라 **regime-conditioned 진입 전략 전환 트리거** — 상승장=돌파/모멘텀, 하락장=**긴 4H·1H TF 지지구간 1·2차 분할매수 + 우량주 선별**. "스캔은 차트만이 아니라 좋은 종목 주울 기회"(대표님).
  - → 별도 자료조사+구현 = `bear-accumulation-research` Workflow → `flow/03/plan/01_bear_accumulation_design.md`. 메모리 VALUE_PULLBACK 아키타입(우량주 Piotroski/DART/SUE + 주요지지선) 정합.

---

## 0. 핵심 설계 결정 (먼저 — 왜 이 모양인가)

### 0.1 ★ 결정적 사실: 현 5개 소스는 "축(axis)"이 2종류다 (실코드 확정)

설계 전체를 가르는 단 하나의 사실. 6주제를 한 객체에 합치기 전에 **현재 무엇이 per-stock이고 무엇이 scan-level인지**를
실코드로 확정해야 byte-identity를 안 깬다. grep 결과(file:line):

| 현 소스 | 축 | 생산 위치 | 소비 경로 | **byte-identity 민감?** |
|---|---|---|---|---|
| **overhead_supply** (매물대) | **per-stock** | `specialists/overhead_supply.py` → `specialist_runner._ENGINES` | `KeyLevels.supply_zone_lo/hi/strength` → `candidate_writer` **직결** | **★ 예 (writer 직결)** |
| **limit_up** (상한가) | **per-stock** | `specialists/limit_up.py` → `_ENGINES` | `KeyLevels.limit_up_price` → `candidate_writer` **직결** | **★ 예 (writer 직결)** |
| **regime_engine** | per-stock (vote-only) | `specialist_runner._regime_engine:109` | engine_vote `KOSPI_REGIME_SOFT_WEIGHT` (family/level/activation 전부 빔) | 예 (vote 문자열) |
| **sector_rs** | per-stock (enrich) | `signal_enrichment/__init__.py` `sector_rs_vote` | engine_vote `SECTOR_LEADING`/`SECTOR_LAGGING` | 예 (vote 문자열) |
| **market_breadth** | **scan-level** | `scan_orchestrator.py:396` `get_market_breadth()` | `provenance.market_regime`(파일당 1값, RG-M1) | 아니오 (provenance 메타) |
| **theme_cluster** | scan-level (잠재) | `scanner/theme_cluster.py` | **production consumer 0 (dangling, grep 확인)** | 아니오 (미배선) |

→ **핵심 함의**: "단일 market_context 레이어"는 **per-stock 천장 신호(overhead/limit_up)를 흡수해서는 안 된다**.
그것들은 종목 *고유* geometry(이 종목 머리 위 벽이 어디인가)이지 *시장 맥락*이 아니다. 이름이 비슷해서 한 통에
넣으면 (a) writer 직결 vote가 깨지고(골든 불변식 위반) (b) 종목별 천장을 시장 1개 라벨로 뭉개는 오설계가 된다.

**그래서 통합 레이어 = scan-level "시장 환경" 객체 1개.** per-stock 천장(매물대·상한가)은 **04 ranking/key_levels에 그대로
남는다**(현 위치 = 정확한 위치). flow/00이 03에 묶은 "매물대·상한가"는 *물리적 코드 이동* 대상이 아니라 *개념적
시장맥락 family*일 뿐 — 코드는 per-stock specialist에 두고, 03 레이어는 그 위의 시장-전역 환경만 책임진다.

> 이 판단이 flow/00 §1 "03 = regime·breadth·sector·매물대·상한가"와 외형상 충돌하는 것처럼 보이나, 실제로는
> 골든 불변식("매물대/상한가 vote byte-identity, writer 직결")을 지키는 **유일한** 해석이다. flow/00 §3-2도
> "vote byte-identity 핀 필수(overhead/limit_up이 writer 직결)"를 명시 — 즉 이동 금지를 이미 요구한다. (열린질문 Q1)

### 0.2 단일 라벨 hard-gate 금지 → 분해된 feature bundle

6주제 design_implications가 만장일치(regime_detection §0·market_breadth §0·sector_rotation §0·theme_momentum §0):
**단일 regime 라벨로 hard-gate 하면 "bear인데 강한 기회"를 통째로 막는다**(kospi_trend_ok 영구제거 교훈,
memory [[project-shadow-default-trading-20260615]]). → `MarketContext`는 **독립 sub-state 7종 + composite 후처리 라벨**.

**hard block 허용 = 거래소가 객관적으로 "거래불가"를 선언한 경우만**(regime_detection §design·kr_microstructure §design 수렴):
서킷브레이커·사이드카·market-closed·data-quality 실패. 이 4종은 "살 수가 없다"라서 hard(불변식 ②).
**나머지(VKOSPI 중간대·외국인flow·USD/KRW·breadth·sector RS·theme heat)는 전부 soft + cohort 축.**

★ **confirmed-panic(VKOSPI+RV+breadth 2+ 동시)은 entry hard-gate에서 제외**(Codex Major F3, 실코드 정정). 이것은
"거래불가"가 아니라 "합성된 리스크 악화"다 — market_context의 entry gate로 넣으면 anti-single-gate 철학을 되돌리고
(`activation_policy.py:18` regime gate 금지·`test_shadow_default.py` CI 가드가 regime gate 부활을 차단), `risk_engine.py:423`이
`market_regime_bearish`를 hard가 아닌 `REGIME_WEAK` soft penalty로만 처리하는 현 설계와 충돌한다. → confirmed-panic은
**(a) cohort/soft 라벨로 측정** + **(b) 별도 계좌-보호 circuit-breaker**(operator kill-switch·A3 drawdown breaker 동형,
신규진입만 차단·청산 무접촉)로 분리한다. market_context의 `hard_block`은 **거래소 4종에만** 발화한다.

### 0.3 KOSPI / KOSDAQ 분리 산출 (전 주제 수렴)

KOSDAQ 변동성 ~1.3–2.0배·개인 70–90%·바이오/테크 주도(kr_microstructure §4). breadth는 "지수≠시장"이 KOSPI에서
만성(market_breadth §0: 2026-06-19 KOSPI +2.5% 상승250/하락2300). → **모든 z-score·threshold·decile을 board별 분리**.
`MarketContext`는 KOSPI/KOSDAQ 각각 1세트 + cross-board divergence 1축.

### 0.4 measure-first 잔재 처리 (flow/00 패러다임 정합)

flow/00은 "측정 통과 전 가중 금지" *게이트*를 폐기했다. 그러나 본 레이어는 **신규 시장맥락 feature를
랭킹/진입에 곧장 hard-wire 하지 않는다** — 이유는 절차주의가 아니라 **다중공선성·과적합 방어**(market_breadth §1
"13개 지표 = 1~2 잠재인자를 13번 셈"; v3-quant-design 불변식 ③⑤). 분해 feature는 **soft_score_delta + cohort 축**으로
생산하고, composite weight는 **config 주입값(출발점)** 으로 켜되 forward verdict(11 stage)로 사후 튜닝한다.
= "만들면 켠다"(flow/00) + "weight는 config·측정으로 보정"(v3-quant ③)의 교집합.

---

## ① 레이어 구조 — 입력 신호 → MarketContext 객체 → 소비처

### 1.1 입력 신호 (7 sub-state, board별 산출)

> 데이터 가용성은 v3-quant-design §2 맵으로 전건 확인. 🟢=가용·🟡=KIS probe·⏳=분봉 게이트.

```text
MarketContext (scan-level, board = KOSPI | KOSDAQ 각 1세트)
├─ trend_state       : bull | sideways | bear          # MA stacking + 200d + slope
├─ volatility_state  : calm | normal | elevated | panic # VKOSPI + realized vol + ATR/BBWidth
├─ breadth_state     : broad_strength | narrow_strength | broad_weakness | washout_rebound
│                                                        # %aboveMA + A/D + 집중도(R_cap−R_eq·HHI)
├─ kr_flow_state     : foreign_accum | foreign_distrib | neutral  # 외국인/기관 net z-score + streak
├─ sector_rotation   : leaders[] + rotation_regime      # 섹터 RS rank + 거래대금 share Δ
├─ theme_heat        : hot_themes[] + crowding          # 테마 turnover HHI + breadth + 대장주
└─ microstructure    : unknown | normal | VI_cluster | sidecar | circuit_breaker  # 거래소 이벤트(unknown=probe 미가용≠normal)

+ cross_board_divergence : KOSPI−KOSDAQ 20d 수익률 차 (분리측정 1축)
+ composite_regime       : bull | bear | range | high_vol | panic  # 후처리 LABEL only (gate 아님)
+ confidence             : 0.0~1.0  (결손 sub-state 비율로 하향)
+ data_sources           : {sub_state: source_name}   # data-honest(불변식 ⑥): 결손은 None, 날조 금지
```

각 sub-state의 1차 신호·파라미터·근거(전부 research 출처):

| sub-state | 1차 신호 (board별) | 데이터 | 출처·근거 |
|---|---|---|---|
| **trend** | `close/SMA200`, MA정배열(50/150/200 또는 KR 60/120/240), slope_20/63, 2연속종가 히스테리시스 | 🟢 pykrx/KIS 지수 OHLCV | Faber SSRN 962461 (200d MDD −83→−44%); regime §1 |
| **volatility** | VKOSPI band(calm<15…panic>60) + RV20/63/252 percentile + ATR/BBWidth squeeze | 🟢 pykrx VKOSPI · 지수 RV | VKOSPI(KRX 2009-04, Jiang-Tian); regime §2. ⚠️ band = synthesis prior, 운영전 재계산·미가용시 None |
| **breadth** | %above50/200, A/D ratio, **쏠림 = R_cap−R_eq · HHI · effective_leaders · index_up_breadth_down** | 🟢 pykrx MDCSTAT01602 등락률 | breadth §0(쏠림 1순위)·§6(다중공선성 경고). V3 `MarketBreadthSnapshot` 기존 substrate |
| **kr_flow** | 외국인/기관 net_buy/mcap z(20/60d) + consecutive streak + 반복등장 hits_5d | 🟢 pykrx 투자자별 거래대금 · 🟡 broker_flow | kr_micro §3(net/mcap 우선·기관 prior↑)·Choe-Kho-Stulz(regime-dependent). ⚠️ **확정 flow=EOD-only**(look-ahead 방화벽) |
| **sector_rotation** | 섹터 active_ret 20/60/120 percentile + 거래대금 share z + Mansfield RS | 🟢 pykrx 업종분류·거래대금 | Moskowitz-Grinblatt(1999 산업모멘텀)·sector §0. equal-weight+거래대금 cap(시총가중 금지=삼전 지배) |
| **theme_heat** | 테마 turnover HHI + breadth(up%·above_vwap) + 대장주 지속성 + crowding penalty | 🟢 pykrx 거래대금 · theme_cluster | theme §0(개별주 반전·테마/업종 견고)·§1. **dangling theme_cluster를 여기서 소비** |
| **microstructure** | CB(-8/-15/-20%)·sidecar(KOSPI200±5%/KOSDAQ150±6%∧±3%)·VI cluster·가격제한±30% | 🟡 KIS vi_cls_code probe · 지수 | KRX guide PDF(유일 검증 hard-gate 후보)·kr_micro §1-2. **broad VI cluster=soft→hard 에스컬레이션** |

> look-ahead 차단(전 주제 수렴): 일간 sub-state는 **완료 KRX 세션 후 계산 → 다음 세션 적용**. 장중은 직전 완료봉/
> 누적값만. smoothed HMM 확률 live 금지(filtered만). **NXT 시간외 바를 KRX 정규 ORB/VWAP에 혼입 금지**(read-only 측정만).
> 확정 외국인/기관 flow는 EOD-only → 장중은 추정가집계만 timestamp+confidence haircut(theme §design·kr_micro §design).

### 1.2 MarketContext 객체 (계약)

위치 = **`common/contracts/market_context.py` 신규** (discord·trader 양측 잠재 소비 → common; architecture.md
"양쪽 공유 1차요소는 common 승격" 정합. 단방향 base, 상위 레이어 비의존).

```python
@dataclass(frozen=True)
class BoardContext:           # board = "KOSPI" | "KOSDAQ"
    trend_state: str | None            # bull|sideways|bear|None(결손)
    volatility_state: str | None
    breadth_state: str | None
    kr_flow_state: str | None
    sector_leaders: tuple[str, ...]    # 섹터명 RS rank 상위 (빈 튜플=결손/honest)
    rotation_regime: str | None        # rotating|stable|None
    theme_hot: tuple[ThemeHeat, ...]   # 핫테마 (turnover HHI 기준) — theme_cluster 소비
    microstructure: str                # unknown|normal|VI_cluster|sidecar|circuit_breaker
    #   ★ probe/provider 미가용 = "unknown"(≠"normal"). normal="확인 결과 정상", unknown="미확인".
    #   미가용을 normal로 접으면 hard_block 판정이 fail-open(Codex Major F4 정정·불변식 ⑥ data-honest).
    composite_regime: str | None       # 후처리 LABEL only
    # numeric 부속(cohort 축·soft delta용, 전부 optional·결손 None):
    above_ma200_pct: float | None
    advance_decline_ratio: float | None
    concentration_hhi: float | None    # 쏠림(effective_leaders=1/HHI)
    index_up_breadth_down: bool | None # ★ "지수↑·종목↓" 플래그
    foreign_net_z20: float | None
    vkospi: float | None
    confidence: float                  # 0.0~1.0 (결손 sub-state 비율)

@dataclass(frozen=True)
class MarketContext:
    asof_session: str                  # 완료 세션 날짜(look-ahead 앵커)
    computed_at_utc: str
    kospi: BoardContext
    kosdaq: BoardContext
    cross_board_divergence_20d: float | None
    data_sources: dict[str, str]       # data-honest: sub_state → source (결손은 키 부재)
    hard_block: HardBlock | None       # None=거래가능 / not-None=거래소 객관 차단(§0.2)
```

**hard_block 은 별도 명시 타입** (soft와 칼분리, v3-quant 불변식 ②):
```python
@dataclass(frozen=True)
class HardBlock:
    # 거래소 객관 "거래불가" 4종만 (confirmed-panic 제외 — §0.2 정정):
    reason: str        # "circuit_breaker" | "sidecar" | "market_closed" | "data_quality_fail"
    board: str | None  # 해당 board (전시장이면 None)
    detail: str        # 관측 근거 (CB 단계·sidecar 방향 등)
```

### 1.3 생산자 (single producer)

위치 = **`v3_discord/scanner/pipeline/market_context_builder.py` 신규**. `run_scan` 내부에서 breadth 블록
(`scan_orchestrator.py:396`)을 대체·확장하는 **단일 build 함수** `build_market_context(providers, asof_session) -> MarketContext`.
- breadth provider(`MarketBreadthProvider`, 기존)·신규 trend/vol/flow/sector/theme provider를 받아 board별 조립.
- 각 sub-state는 **독립 순수 함수**(provider 실패 → 해당 sub-state None, 전체 abort 금지 — 현 breadth try/except 패턴 계승).
- `theme_cluster`(현 dangling)를 여기서 호출해 `theme_hot` 채움 = **dangling 해소**.
- microstructure는 KIS vi_cls_code probe 게이트(⏳) — 미가용 시 `unknown`(≠`normal`·fail-open 차단·불변식 ⑥),
  CB/sidecar는 지수 기반 산출.

### 1.4 소비처 (4곳, 전부 read-only)

1. **05 boundary / provenance** — `MarketContext`를 직렬화해 `provenance`에 **새 optional 필드 `market_context`(dict)로
   추가**. ★ **기존 `provenance.market_regime`(str) 필드는 절대 변경/대체 안 함** — 현 RG-M1 `breadth_cohort`가
   `provenance.market_regime`(str) 문자열을 직접 읽고(`breadth_cohort.py:5,171`), parser가 non-str을 None으로 버리므로
   (`candidate_schema.py:502`), 이 필드를 dict로 바꾸면 RG-M1이 즉시 깨진다(Codex Critical F1, 실코드 확인). →
   `market_regime`은 **현재대로 merged breadth health 문자열 유지** + `market_context`는 그 **superset**으로 병존.
   `breadth_cohort` 소비도 그대로 두고, 신 sub-state stratify는 `market_context`를 읽는 **별도 신규 consumer**로 추가
   (기존 consumer 무수정). **per-candidate engine_vote 아님**(scan-level → day-clustering, 종목 selection edge 오인 차단;
   scan_orchestrator:387 주석 계승).
2. **04 ranking (soft delta) — ⚠️ 03 통합 PR과 분리(별도 후속 단계).** composite_regime·sector_leaders·theme_hot·
   index_up_breadth_down을 랭킹 soft 가중(config weight, 출발점)하는 것은 **랭킹 순서·top_n을 바꾼다** → 그러면
   "통합 전후 같은 후보의 key_levels/engine_votes byte 동일" 비교가 **다른 후보 리스트 비교가 되어 무의미**해진다
   (Codex Critical F2, `candidate_ranker.py:64` 현재 scout_score만 정렬·family_scores 랭킹-inert 확인). → **03 통합 1차
   PR은 provenance-only·ranking-inert**(랭킹 무변경). soft delta는 그 뒤 별도 단계에서, 그때는 byte-identity 대신
   "랭킹 변화가 의도된 +δ에서만 발생" 불변식으로 핀(부록 구현순서 §6 반영). 예: 섹터 sector_leaders +δ, theme_hot +δ,
   index_up_breadth_down=True 전역 risk haircut — **전부 hard 컷 아님**(불변식 ②), 상대 percentile 위 delta(불변식 ③).
3. **06 activation/07 risk (trader-side)** — `MarketContext`를 candidate 파일로 전달(provenance 경유) → trader가
   read. trader-side regime 실평가(현 `risk_sizer`/`conditions` REGIME_WEAK soft weight, 게이트 아님; `risk_engine.py:423`
   확인)의 입력 상위호환. **hard_block 의 거래소 객관 차단(CB/sidecar/market-closed)만 진입 veto** — confirmed-panic은
   §0.2 정정대로 entry-gate 아님(아래 ④ Q3).
4. **11 measurement (cohort 축)** — `breadth_cohort.py`(기존 RG-M1 consumer)가 `provenance.market_context`를 READ →
   sub-state별 forward edge stratify. composite weight 사후 튜닝의 측정 기반.

---

## ② 기존 scanner funnel/ranking 통합 (★ byte-identity 주의)

### 2.1 골든 불변식 — 무엇을 절대 안 건드리나

**per-stock 천장 신호(overhead_supply·limit_up)는 코드 이동 0.** `specialist_runner._ENGINES`·`KeyLevels.supply_zone_*`·
`KeyLevels.limit_up_price`·`candidate_writer` 직렬화 경로 **전부 무접촉**. 이것이 골든 불변식의 본체("매물대/상한가가
candidate_writer 직결")다. → market_context 레이어 추출 전후로 **candidate 파일의 `key_levels` byte 동일**.

마찬가지로 per-stock vote 문자열(`KOSPI_REGIME_SOFT_WEIGHT`·`SECTOR_LEADING`/`SECTOR_LAGGING`)도 **engine_vote 경로
무접촉** — 이들은 종목별 cohort 태그라 03 scan-level 객체로 옮기면 stratify 단위가 깨진다. **현 위치 유지**.

> 즉 03 통합은 **삭제·이동이 아니라 "scan-level 신산물 추가 + 흩어진 scan-level breadth를 구조화"** 다.
> per-stock 신호 5개 중 4개(overhead·limit_up·regime·sector vote)는 제자리. 이동하는 것은 **scan-level breadth 1개뿐**
> (단일 라벨 → 7 sub-state 구조화) + theme_cluster 배선(dangling→소비).

### 2.2 통합 diff (실제 변경 표면)

| 파일 | 변경 | byte-identity 영향 |
|---|---|---|
| `common/contracts/market_context.py` | **신규** MarketContext/BoardContext/HardBlock 계약 | 없음(신규) |
| `pipeline/market_context_builder.py` | **신규** 단일 build 함수 | 없음(신규) |
| `scan_orchestrator.py:396-416` breadth 블록 | `build_market_context(...)` 호출로 **대체** (breadth_health 단일값 → MarketContext) | provenance 확장(하위호환 optional) |
| `candidate_writer.py:49,101` `market_regime` 인자 | `market_context` dict 인자 **추가**(market_regime 병행 유지=하위호환) | **key_levels 무접촉 → 후보 vote byte 동일** |
| `common/contracts/candidate_schema.py:373` `Provenance.market_regime` | `market_context: dict|None` 필드 **추가**(market_regime 보존) | provenance만 확장, candidate body 무관 |
| `theme_cluster.py` | builder가 소비(호출부 추가) | 없음(dangling→배선) |

> ★ **03 통합 1차 PR = provenance-only·ranking-inert로 못박는다**(Codex Critical F2). 위 표의 변경은 전부 **랭킹 순서를
> 안 바꾸는** 것만이다(provenance 추가·theme_cluster 호출). soft delta(04 ranking 가중)는 이 PR에 **포함하지 않는다** —
> 랭킹이 바뀌면 byte-identity 비교 자체가 무의미해지기 때문. soft delta는 §부록 §6 별도 단계.

**byte-identity 테스트(필수, flow/00 골든 불변식 — 1차 PR 한정)**:
1. 같은 입력으로 03 통합 전/후 `write_candidate_file` 산출 JSON의 **`candidates[]` 전체(순서·`key_levels`·`engine_votes`
   포함)가 byte 동일**(추가되는 것은 provenance.market_context dict뿐)을 핀. 랭킹-inert라 후보 리스트·순서가 동일해야 함.
   기존 `test_candidate_writer.py`·`test_specialist_adapters.py` 확장.
2. overhead/limit_up vote가 통합 전후 동일 zone/price를 emit(특히 supply_zone_strength·limit_up_price 부동소수 동일).
3. provenance는 **superset**(market_regime 문자열 그대로 유지 + market_context dict 추가) — 기존 RG-M1 `breadth_cohort`가
   `provenance.market_regime`(str)을 읽는 경로 무변경 핀(`breadth_cohort.py` 소비 회귀 0).

### 2.3 ranking 통합 (04 stage, soft only — ★ 별도 후속 단계)

`_build_ranked`(`candidate_ranker.py:76`)는 flow/00 §3-3에서 별도 분해 예정 — 03 1차 PR은 그 입력으로 `MarketContext`를
**read-only 전달**만(랭킹 무변경). soft delta는 그 분해 *후* 단계: 03이 04에 주는 것 ①composite_regime(label)
②sector_leaders/theme_hot(소속 후보 soft +δ) ③index_up_breadth_down(전역 risk haircut). 전부 **상대 percentile/top_n
정렬 위의 soft delta**(절대 floor 금지, 불변식 ③). **이 단계의 불변식은 byte-identity가 아니라** "랭킹 변화가 의도된
+δ가 걸린 후보에서만 발생(무관 후보 순서 보존)" + "soft delta off(weight=0)면 1차 PR 산출과 byte 동일"이다.
archetype quota(불변식 ④)는 04 책임 — 03은 무관.

### 2.4 per-stock market-map 신호 소유권 명시 (Codex Major F5)

overhead_supply·limit_up은 `specialist_runner._ENGINES`가 소유(코드 이동 0)하되, **개념상 market-context family**임을
03 layer registry/manifest에 1줄로 명시한다 — 그래야 후속 구현자가 "03에 매물대/상한가가 없네" 하고 **다시 물리 이동을
시도하는 사고를 차단**. 표기 예: "market-map per-stock signals (overhead_supply, limit_up) = owned by specialist_runner,
classified under market-context family, MUST NOT be moved to scan-level MarketContext (byte-identity)".

---

## ③ 수익 기여 thesis (왜 이게 수익을 높이나)

> 모든 thesis는 "측정으로 증명" 전제(11 stage forward verdict). 아래는 **수익 메커니즘 가설**이지 검증된 alpha 아님.

1. **"지수≠시장" 쏠림 포착 → 가짜 강세장 회피 (최대 기여 가설).** KOSPI는 삼전+SK하이닉스 쏠림으로 지수↑·중앙값↓가
   만성(market_breadth §0 실측: 상승250/하락2300). 현 V3는 `top_n_concentration_pct`(비중)만 측정·**기여수익(R_cap−R_eq)
   미측정**(갭). `index_up_breadth_down` + R_cap−R_eq를 cohort/soft로 넣으면 "지수만 오르는 날 산 후보가 forward에서
   더 죽는다"를 측정·회피 → **참여도 없는 랠리에서 진입 억제 = 손실 회피**. KR 시장의 #1 구조적 함정에 직접 대응.

2. **regime별 후보 성과 분리 → 자본 배분 타이밍.** Faber(200d, MDD −83→−44%)·TSMOM(58선물 전부 양수)는 추세 regime
   필터가 **노출 타이밍**으로 견고함을 보인다. composite_regime을 cohort 축으로 stratify하면 "같은 셋업이 bull vs
   panic에서 forward edge가 다른가"를 측정 → regime-conditioned sizing(panic에서 0.35×, thrust에서 1.15×, market_breadth
   §design risk_mult)로 **drawdown 압축**. 단일 gate(kospi_trend_ok)가 죽인 "bear의 좋은 기회"는 soft라 보존.

3. **외국인/기관 수급 = KR 1차 동인 → 흐름 추종.** 외국인 코스피 시총 ~38%·삼전 ~49%(kr_micro §3). regime-dependent
   (crisis에서 예측력↑, Choe-Kho-Stulz). net_buy/mcap z + 반복등장을 cohort로 측정 → 검증되면 "수급 붙은 후보 가중"
   = KR 고유 edge. ⚠️ 학술은 daily flow alpha≈0(sector §academic) vs X 실전 신념 충돌 → **정확히 측정 대상**(맹신 금지).

4. **테마 heat + 대장주 → 자금 몰리는 곳 추종 (개별주 반전 회피).** KR은 개별주 장기 모멘텀이 *반전*, 테마/업종
   모멘텀은 견고(theme §0, Moskowitz-Grinblatt). 거래대금 HHI로 핫테마 식별 + crowding penalty로 후반부(설거지) 회피
   → "주도 테마 초반 진입, 과열 진입 억제". dangling theme_cluster를 소비처에 연결 = **죽은 자산 회생**.

5. **거래소 객관 hard-block → tail-loss 차단.** CB/sidecar/market-closed/data-fail만 진입 veto(거래불가). 검증된 유일
   hard-gate(KRX guide). confirmed-panic은 별도 계좌-보호 breaker(§0.2)로 분리 — market_context의 entry gate 아님. 과도한
   gate 없이 **거래소가 멈춘 구간만** 차단 = 비대칭적 손실 회피(상방 보존, 하방 컷), anti-single-gate 철학 보존.

**종합 수익 논리**: market_context는 *후보를 만들지 않는다* — **이미 좋은 후보를 (a)가짜 강세장에서 빼고 (b)수급·테마
순풍에 태우고 (c)패닉에서 손 떼게** 하는 **환경 필터/사이저**다. KR 시장의 구조적 함정(쏠림·테마 순환·외국인 의존)에
직접 대응하므로, 같은 셋업이라도 진입 환경 선별로 기대수익을 끌어올린다는 것이 핵심 thesis. 검증은 11 stage cohort.

---

## ④ 열린 질문 (대표님 결정 필요)

**Q1. per-stock 천장(매물대·상한가)의 03 귀속 — 코드 이동 vs 개념적 family.**
본 설계 = **코드는 per-stock specialist에 유지**(byte-identity), 03은 scan-level만. flow/00 §1 표는 "매물대·상한가"를
03에 묶었으나 이는 *개념적 시장맥락 family* 표기로 해석. **대표님 확인 필요**: 이 해석이 맞나, 아니면 매물대/상한가를
물리적으로 03 stage 모듈로 옮기길 원하시나? (옮기면 골든 불변식 위반 위험 — 권고는 유지.)

**Q2. composite weight를 "켜고 시작" vs "측정 후 켜기".** flow/00 패러다임 = "만들면 켠다". 본 레이어는 sub-state를
**즉시 soft delta로 켜되 weight는 config 출발점**으로 둔다. 출발 weight 숫자(예: sector_leader +δ, theme_hot +δ,
index_up_breadth_down haircut)를 **대표님이 초기값 지정**하실지, 아니면 보수적 작은 값(예 ±0.05)으로 자동 시작 후 11
stage 튜닝에 맡길지.

**Q3. confirmed-panic 차단을 어느 층에 둘지(market_context는 §0.2대로 제외 확정).** CB/sidecar/market-closed/data-fail은
market_context hard_block. confirmed-panic(VKOSPI+RV+breadth 2+ 동시)은 entry gate에서 빠지되, **별도 계좌-보호 breaker로
둘지**(신규진입만 차단·청산 무접촉, A3 drawdown breaker 동형) 아니면 **순수 cohort 라벨로만** 둘지 결정 필요. 권고 =
**계좌-보호 breaker(신규진입만 차단)** — tail 보호하되 V자 반등 초입 청산은 안 건드림(kr_micro §design "사이드카 V자반등").

**Q4. KOSPI/KOSDAQ board 분리 — ★ 후보에 board 식별자가 없다(실코드 확정).** `MARKETS = {"US","KR","CRYPTO"}`
(`candidate_schema.py:22`)라 candidate 파일의 `market` = **"KR" 단일**, KOSPI/KOSDAQ 구분이 **없다**(Codex 추가지적, 확인).
→ board별 context를 **소비**하려면 후보→board 매핑 소스가 선결(pykrx `get_market_ticker_list`로 board 판별 가능, v3-quant §2).
**대표님 결정**: (a) candidate에 board 필드 추가(스키마 변경)할지 (b) trader-side에서 board 룩업할지 (c) 1차 PR은 board
무관(전시장 KR 1세트)으로 시작하고 board 분리는 후속 슬라이스로 미룰지. 권고 = **1차 PR은 KR 1세트(현 breadth와 동형)
+ board 분리는 board 매핑 선결 후 별도 슬라이스**(점진). cross-board divergence는 그때 cohort 축.

**Q5. VKOSPI band·외국인 비중 등 synthesis 숫자의 운영전 재계산 주체.** 전 research가 "synthesis prior, 운영전 KRX
실데이터 재계산·fail-loud(미가용시 None, 0/VIX폴백 금지)"를 명시. 이 재계산을 **이번 구현에 포함**할지(데이터 fetch +
percentile 산출 루틴), 아니면 별도 calibration 슬라이스로 분리할지.

**Q6. theme_cluster 소비 깊이.** dangling theme_cluster를 theme_hot 소비처로 연결하되, 현 theme_cluster 산출물이
research §theme의 "거래대금 HHI + breadth + 대장주" 명세를 충족하는지 실코드 재확인 필요(현 모듈은 title/keyword feed를
받기만 함, Codex 확인 `theme_cluster.py:18,113`). 미달이면 theme_cluster 보강(거래대금 입력 배선)이 03 통합에 포함되는지
(스코프 확대) 대표님 판단. + theme_hot이 먹을 **거래대금 입력 소스**가 무엇인지(pykrx 거래대금 vs 스캔 universe 누적).

**Q7. rollout 단계 분할 확정(Codex 권고).** 본 설계는 ①1차 PR = provenance-only·ranking-inert(byte-identity 핀)
②2단계 = 신 `market_context` cohort consumer + sub-state 확장(trend/vol/flow/sector/theme) ③3단계 = ranking soft delta
+ trader risk 소비(byte-identity 대신 "의도된 +δ만 랭킹 변화" 불변식)로 나눈다. 이 3단계 분할을 그대로 가져갈지,
어느 sub-state를 1차에 넣을지(breadth 구조화만 vs trend/vol까지) 대표님 우선순위 확인.

---

## 부록: 구현 순서 (flow/00 §4 워크플로우 1 stage = 본 03) — 3단계 rollout(Codex F2)

**1차 PR (provenance-only · ranking-inert · byte-identity 핀)**
1. `MarketContext`/`BoardContext`/`HardBlock` 계약(`common/contracts/market_context.py`) + `Provenance.market_context`
   **신규 optional dict 필드 추가**(★ `market_regime` str 필드 무변경 — RG-M1 보존). byte-identity 테스트 먼저.
2. `market_context_builder` 골격 + breadth sub-state를 기존 `MarketBreadthSnapshot`에서 구조화(현 `scan_orchestrator.py:396`
   breadth 블록 대체, **랭킹 무변경**·후보 리스트 byte 동일 핀). `market_regime`=현 merged health 그대로 병행 emit.

**2단계 (sub-state 확장 + cohort consumer, 랭킹 여전히 inert)**
3. trend/volatility sub-state(🟢 지수 OHLCV+VKOSPI) 추가 — board 매핑 선결 시 board별, 아니면 KR 1세트(Q4).
4. kr_flow/sector_rotation sub-state(🟢 pykrx 투자자별·업종) + theme_heat(theme_cluster 소비, Q6) 추가.
5. microstructure(🟡 KIS vi_cls_code probe 게이트, 미가용=unknown) + 거래소 4종 hard_block. confirmed-panic은 별도
   계좌-보호 breaker(§0.2, market_context 밖).
6. 신규 `market_context` cohort consumer 추가(기존 `breadth_cohort`는 `market_regime` str 계속 읽음·무수정) → 11 stage
   sub-state forward edge stratify.

**3단계 (ranking soft delta + trader risk 소비 — 불변식 전환: byte-identity → "의도된 +δ만 랭킹 변화")**
7. 04 ranking soft delta 배선(`candidate_ranker` 분해 후) + 06/07 trader-side `MarketContext` read 소비.
   weight=0이면 1차 PR 산출과 byte 동일을 핀(off-by-default 회귀 가드).

각 단계 Codex 모델-독립 적대검수(flow/00 §4.2).
