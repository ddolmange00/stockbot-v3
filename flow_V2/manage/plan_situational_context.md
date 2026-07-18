# 상황인지 컨텍스트 설계 — 시장 컨텍스트를 애매한 결정 경계에서만 참조

> **SSOT = 이 문서** (owner 2026-07-18 지시 · 설계 계약). 근거 memory = [[feedback-context-situational-not-fixed-20260718]].
> 상태: **설계 확정 (코드 0) → 슬라이스별 구현 대기**. 검수 = 자체 스택 단독·self-reviewed, no cross-model.
> 규율: prior-first(이론값 채워 shadow 보정) · red line 무접촉 · 기존 primitive 재사용(§7-6 via-negativa).

---

## §0. 목적 (왜 — 리터럴 요청 너머)

owner 리터럴 = "섹터·자금·뉴스를 매매에 반영". **진짜 목표 = 전문 트레이더의 상황 판단을 재현** —
명확한 신호(패턴 완성·스탑 히트)는 컨텍스트 무시하고, **애매한 결정 경계(margin)에서만** "이 섹터가
지금 자금 받나? 뉴스가 있나?"를 tiebreaker 로 참조. owner 예시(=문제 클래스의 포인터, §3-K):

| # | 상황 | margin | relevant 컨텍스트 | 방향 |
|---|---|---|---|---|
| a | 손절 애매한데 섹터 부진 | giveback/reverse 임계 근방 | 약섹터 → **위험 감소**(칼손절) | 자유 |
| b | 추세 좋고 힘 좋네 → 스윙 | PROMOTE margin | 강섹터+모멘텀 | 엄격(다축) |
| c | 단타인데 섹터 강세+자금+뉴스 | 연장/불타기 margin | 강섹터+flow+catalyst | 엄격(다축) |
| d | 장중 애매한 후보 | 진입 chase-demote | 약섹터 → 추격 억제 | 자유(강등) |

**핵심 불변식**(memory): ①고정 가중치 **금지** — margin only ②**방향 비대칭** — 위험 감소(칼손절·추격
억제)는 자유, 위험 증가(연장·불타기·손절 유예)는 다축 확인 ③red line 불변(하드스톱·raise-only·1R·
anti-martingale) ④기존 primitive 재사용.

---

## §1. 결정적 발견 — 배선 지점이 이미 lean 하나로 수렴한다

manage() 의 애매한 분기 **6종이 전부 하나의 `exit_forecast.lean` 을 소비**한다(researcher 실측·lead 대조):

| margin | 분기 | 현재 판정축 |
|---|---|---|
| giveback M-3 (이익보호 청산) | `position_manager.py:247` | **lean 변조**(winner_conviction_modulated) |
| reverse_signal #6 (역신호 청산) | `:259` → `dynamic_manage.py:25` | **lean 소비**(EXIT lean ∧ 붕괴 ∧ 패자 ∧ n_axes≥2) |
| pyramid ADD (불타기) | `:560` `_maybe_pyramid` | **lean 소비**(ADD lean) |
| trail 보류 #8 | `:401` `should_defer_trail_raise` | **lean 소비**(ADD lean ∧ danger zone) |
| dynamic TP #16/17 | `:191` `modulate_tp_ladder` | **lean 소비**(ADD/EXIT scale) |
| PROMOTE_TO_SWING #20 | `:454` | **lean 소비**(require_add_lean) |

그리고 `exit_forecast` 는 이미 **레짐 bias**(`_regime_bias`·±비대칭 가산)와 **촉매 bias**(`_catalyst_bias`·
≥0 only·A2 DART)를 흡수한다(`exit_forecast.py:244·288`). eff 합산 = `raw + regime + thesis + catalyst`
(`:324`), lean 판정 = eff 부호 + `n_axes ≥ min_axes(2)` (`:340`).

**∴ 빠진 것은 섹터뿐이다**(자금 = §2 검수 정정으로 이 축서 배제). exit_forecast 에 sector bias 축 하나를
추가하면 — regime 이 오는 방식 verbatim — **한 지점 수정으로 manage 전 margin 에 일괄 전파**된다.
단 전파 입도 = **lean-flip**: downstream 6 margin 은 범주형 lean(EXIT/HOLD/ADD)만 읽지 연속 eff 를 안
읽는다(`:328`) — 작은 bias 는 문턱(exit_thr/add_thr)을 못 넘기면 inert. 이건 margin-only 의도의 강점
(노이즈 bias 무효·경계 근방만 뒤집음)이나 "일괄 전파"가 lean 뒤집힘 입도에서만임을 명시. 이게 "고정 가중치"가 아닌
이유: bias 는 **lean 만 이동**시키고, downstream 의 하드스톱·1R clamp·anti-martingale·min_axes≥2 가
전부 선점한다. 명확한 신호(스톱 히트=분기 3·price only)는 bias 를 아예 안 본다.

---

## §2. 아키텍처 3층 (producer → bias → 전파)

```
[producer] SectorStrengthFeed (신규·OrderRuntime·kospi_regime_feed 동형 경로)
    │  종목 → 자기 섹터의 **상대 RS 강도만**(시장중립·regime 직교. 시장 전체 flow 는 배제 §2)
    ↓  order_loop _tick_protect 가 ctx 에 주입(catalyst _check_news_once 패턴 verbatim)
[bias] ManageContext.sector_strength  →  exit_forecast._sector_bias(± · eff 만·action_ok 불변)
    │  강섹터 = +가산(ADD 여유·min_axes 게이트) · 약섹터 = −가산(EXIT 문턱 가까이) · 중립/None = 0
    ↓  eff = raw + regime + thesis + catalyst + **sector**
[전파] lean → manage 6 margin (한 지점 수정으로 전부)
```

**비대칭 = owner 방향의 자연 구현**(⚠️검수 정정 2026-07-18): 섹터 bias 는 `_regime_bias`(±both) 템플릿과
동형 — **`eff` 에만 진입, `action_ok`(min_axes) 불변**. 양방향 모두 min_axes≥2 게이트 유지.
- **약섹터** = 음의 bias 로 eff 를 내려 EXIT lean 쪽으로 — 단 **min_axes 우회 아님**("음수 자유"=값 부호
  자유이지 게이트 우회 아님. thesis_bias 식 action_ok 배선 금지 = knife-edge 재도입 차단. §1 "min_axes 가
  선점"과 정합). 약섹터+구조 붕괴+패자 축이 함께 서야 reverse_signal 발화(기존 n_axes≥2 그대로).
- **강섹터** = 양의 bias 도 min_axes 우회 불가(catalyst 동일). 강섹터 **단독** 불타기/연장 불가. owner
  "애매하지만 **더** 들고"가 손절 유예로 변질되는 것 차단.
- 즉 비대칭의 실체 = **입력 부호 대칭(±) + 게이트 대칭(양방향 min_axes)** — owner 의 "위험 감소 자유"는
  약세 상황에서 EXIT 문턱이 자연히 가까워지는 것(bias 가 eff 를 내림)으로 달성되지, 게이트 완화가 아니다.

**⚠️ 입력 = 상대 섹터 RS 전용, 시장 전체 flow 배제**(검수 #4·필수): `kr_flow_state`(외인/기관 순매수)는
**섹터별이 아니라 시장 전체** 신호라 `_regime_bias`(레짐)와 **공선성**이다(약세장=foreign_distrib). 둘 다
eff 에 더하면 종목 고유 근거 0인데 regime(−0.5)+flow(−0.5)=−1.0 ≤ exit_thr 로 **시장 팩터만으로 EXIT**
(exit_forecast 자체 규율 "축 상관>0.9 배제" 위반). ∴ 섹터 bias 는 **시장중립인 상대 RS 만** 사용
(RS = 섹터수익−시장수익 = 구성상 regime 직교). 자금흐름을 원하면 **섹터-레벨 flow**(현재 미존재·W1
FHPUP02140000 거래대금 축)를 별도 확보한 뒤에만. 시장 전체 flow 는 이 축에 접지하지 않는다.

---

## §3. 컨텍스트 producer 현황 (무엇을 재사용하나)

| 컨텍스트 | 산출 현황 | manage 시점 gap |
|---|---|---|
| **레짐** | ✅ `kospi_regime_feed` → `ManageContext.regime_state` → `_regime_bias` | 완비(재사용) |
| **촉매(DART 호재)** | ✅ A2 `_check_news_once` → `positive_catalyst_severity` → `_catalyst_bias` | 완비(재사용) |
| **촉매(뉴스 velocity)** | 🟡 스캔서 NEWS_VELOCITY_SURGE 태그 산출(6층 필터 정화) — 관리 전파 미배선 | catalyst_bias 채널에 합류 가능(§5-C) |
| **섹터 강도(상대 RS)** | 🟡 sector_rs 전일 RS·SECTOR_LEADING vote(스캔·랭킹·grade ⑤축) — manage 미전파 | **SectorStrengthFeed 신규**(§5-A·이 축만 채택) |
| ~~자금 흐름(시장 전체)~~ | 🟡 market_context.kr_flow_state | ❌ **이 축 배제**(§2·regime 공선성). 섹터-레벨 flow 는 W1 거래대금 축 후 |

**⚠️ 섹터 팩터 복리 관리**(검수 #3·#5 정정): 섹터는 이미 **entry conviction grade ⑤축**(`conviction.py:125`
SECTOR_LEADING → ±1·사이징)에 들어간다. 시점(진입 vs 관리)·소비처(grade vs lean)는 다르나 **같은 섹터
베팅을 복리**한다 — 강섹터 → 진입 큰 사이즈 AND 관리 더 공격적. **pre-W1 에는 grade ⑤와 manage
sector_bias 가 동일한 전일 RS 값을 소비**(장중 불변 = 문자 그대로 같은 입력 double-dip). ∴ "이중계상
아님"이 아니라 **복리 노출 상한 관리**: `w_sector` cap 을 grade ⑤ 기여를 고려해 보수적으로 잡는다(강섹터
총 노출 = 진입 사이징 + 관리 공격성이 1R 예산·anti-martingale 안). activation `SectorAlignment`
(`conditions.py:181` inert)는 grade ⑤와 명백 이중이라 **배선하지 않는다**(제거 대상).

---

## §4. 진입측 — watcher chase-demote (2위 hook·별도 슬라이스)

진입 IMMEDIATE↔QUEUE margin(`watcher._chase_demoted:469`)은 이미 **순수 상황 tiebreaker OR-체인**
(R:R·상한가·VI·점심·do_not_chase). 여기에 "약섹터면 추격 억제(→QUEUE)" 1항 추가가 자연스럽다:
- **soft only**(진입 생성 불가·IMMEDIATE→QUEUE 강등만 = 위험 감소 방향 = owner 자유 허용).
- candidate 가 `SECTOR_LEADING/LAGGING` engine_vote 를 이미 운반 → **신규 배선 0**(candidate 직독).
- 강섹터로 **완화(QUEUE→IMMEDIATE 격상)는 금지** — 추격을 여는 건 위험 증가라 §0 비대칭 위반.

---

## §5. 구현 슬라이스 (prior-first·각 오프라인 검증 선행)

**A. 섹터 강도 manage 배선 (1순위·최대 레버리지) ✅ 구현 완료(2026-07-18)**
- `SectorRsLookup`(OrderRuntime.sector_rs_lookup·ObserveRuntime.sector_rs_lookup) — `build_sector_rs_provider`
  산출을 종목→**상대 RS 랭크 정규화**(`normalize_sector_strength`: rank 1→+1·rank n→−1·중앙 0·시장중립)
  룩업. boot 1회 build(전일 RS·day-cached·`build_sector_rs_lookup_for_session` = 단일 진입점,
  `KrxBarProvider._cutoff` 미러 look-ahead-safe anchor). 관리 시점 조회(W1 후 실시간 승격 §7).
- `ManageContext.sector_strength: float|None`(±정규화·중앙 0) + `_sector_bias`(exit_forecast)
  — `_regime_bias`(±) 템플릿 동형: **eff 에만·action_ok 불변·양방향 min_axes 게이트**. prior: `w_sector`/
  `sector_cap` env(SECTOR_BIAS_W/CAP·기본 0.3/0.3·ManageParams 1:1→ExitForecastParams). None = 0(graceful).
- order `_tick_protect` = catalyst 동일 caller-side 게이트(working SELL/BUY 심볼 스킵·lookup None 가드).
  shadow `_run_shadow_step`→`consider_manage_key` = 파리티(broker 부재라 working-order 스킵 없음 = 의도).
- 검증: exit_forecast 단위 테스트 7종(TestSectorBias — 축 추가·±비대칭·cap clamp·byte-inert None·단독
  flip 불가·margin-tiebreaker·normalize) + 전체 11667 passed·ruff clean. production 활성화 = 스캔의 동일
  pykrx 섹터 스택(시장일 가동 실증)·주말 KRX 빈응답 = fail-soft None(inert) 실측 확인.
- safety-auditor 감사(self-reviewed, no cross-model): S0/S1/S2 = 0. 6초점(action_ok 우회·caller 파리티·
  look-ahead·fail-soft·env fail-loud·red-line 도달성) 전부 코드 증거로 SAFE. finding A(S3 latent:
  n_sectors=2 에서 정규화 ±1 풀강도 vs is_leading rankable n≥3 자격 불일치) = **즉시 봉합**
  (`normalize_sector_strength` 하한을 `min_sectors_for_rank(3)` SSOT 로 정합·demote-only·경계 테스트 잠금).
- **잔여위험 귀속**: ①모델-독립 교차 부재 → 라이브 점화 attended 체크리스트의 Grok(`grok-4.5`) 교차에
  귀속(internal_review.md §8 — order_loop 실경로 포함 변경). ②w_sector/cap prior 0.3 = 이론값 → 평일
  shadow 관측으로 보정(§7 W1 실시간 승격과 함께).

**B. 진입 chase-demote 섹터 항 (2순위) ✅ 구현 완료(2026-07-19)**
- `_chase_demoted` OR-체인 6번째 축: `SECTOR_LAGGING` engine_vote(candidate 직독·신규 배선/추가 콜 0)
  → breakout-family IMMEDIATE→QUEUE(리테스트 resting 허용·soft). `SECTOR_LEADING` 미소비 = 격상
  (QUEUE→IMMEDIATE) 구조적 불가(§0 비대칭). env `SECTOR_CHASE_DEMOTE_ENABLED`(prior true·opt-out)
  — load_watcher_params 양 루프 단일 인스턴스 = shadow==live 자동. 로컬 리터럴 + producer SSOT
  (momentum.TAG_SECTOR_LAGGING) 드리프트 가드 테스트 잠금.
- 검증: TestSectorChaseDemote 6분기(강등+리테스트 지정가·leading 무완화/무격상·disabled 복원·WATCH
  불변·눌림 무접촉·드리프트 가드) + env roundtrip. 전체 11673 passed/0·ruff clean. safety-auditor
  좁은 감사(self-reviewed, no cross-model) 6계약 전부 반증 실패 = S0/S1/S2 0·apply now.
- **잔여위험 귀속(shadow 관측 항목)**: QUEUE↔IMMEDIATE 플립플롭 latent S3 = **inherited**(기존 5축
  [VI·점심·dnc·상한가·rr] 공통 클래스·이 변경 신규 도입 아님) — 평일 shadow 에서 sector vote 지속성
  (day-anchor RS 라 봉당 안정 추정)·flip 빈도 1회 관측.

**C. 뉴스 velocity → catalyst 채널 합류 (3순위) ✅ 구현 완료(2026-07-19)**
- NEWS_VELOCITY_SURGE + catalyst_age 를 관리 시점 catalyst_bias 에 합류 — **DART severity 와 OR(=max·
  같은 [0,scale] 축·이중계상 없음·catalyst 천장 불변)**. caller(order `_tick_protect`/shadow
  `consider_manage_key`)는 candidate 기운반 raw 사실 2종만 추출(vote 유무 + `catalyst_age_sec` 스캔시점
  나이·추가 콜 0) → `ManageContext.news_velocity_surge/news_catalyst_age_sec` → 매핑·신선도·join =
  `exit_forecast._catalyst_bias` 단일 수행. catalyst 채널 계약 전승(≥0 only·EXIT 불생성·min_axes 우회
  불가·enabled/working-skip caller 게이트 동형).
- prior: severity 10.0 = DART 최약 tier(무상증자 +10) — 관심 급증 < 확정 기업행위. 신선도 상한 23400s
  = ActivationParams.catalyst_max_age_sec **동일 prior**(드리프트 가드 테스트). age 미상 = 검증 불가 =
  무기여(CatalystConfirm NA 동형 보수측). env VELOCITY_CATALYST_SEVERITY/MAX_AGE_SEC(0=off·양 루프
  SAME env 드리프트 가드).
- 검증: TestVelocityCatalyst 9케이스(max-join 증명·stale/미상 inert·min_axes 불가·SSOT 가드) + 전체
  11682/0·ruff clean. safety-auditor 좁은 감사(self-reviewed, no cross-model + ollama narrow 보조 일치)
  6초점 전부 ✓ = **S0/S1/S2 0·apply now**(catalyst 천장 불변 = velocity 는 발화 *시점*만 바꿈).
- **잔여위험 귀속**: ①스캔시점 나이의 관리시점 낙관 편향 = 후보만료 드롭+23400s cap+재스캔 재계산이
  방어(정직 표기·조치 불요 판정) ②surge vote 재스캔 flip = 기존 DART 폴 변동과 동류(신규 클래스 아님)
  → 촉매 cohort 첫 실장중 관측(월요일·07-18 필터 후 분포 기준)에 합류.

**D. 대시보드 투영 (부산물·표시 only) ✅ 구현 완료(2026-07-19)**
- 체인(producer→투영 단방향): `ManageResult.forecast_trace`(manage 가 **실소비한** attribution — lean·
  score·n_axes·regime/thesis/catalyst/sector bias·`_result` 가 전 17분기 부착·per-call 리셋) →
  `ShadowPosition.last_forecast` 스탬프+D7 영속(재시작 생존·구 book=None honest) → surface_export·
  shadow_perf_reader 화이트리스트 passthrough(재계산 0) → index.html `forecastChips`(lean 배지 +
  |bias|>0 축만 칩·부재="—"). **표시가 매매를 만들지 않는다** = 결정 로직 어디서도 trace 미소비
  (감사 grep 전수 확증).
- 검증: manage trace 3케이스 + shadow 영속 라운드트립 2 + export 투영 3분기 + 브라우저 실렌더
  (`ADD +1.34·3축 레짐+0.40 촉매+0.13 섹터-0.20`·콘솔 에러 0). 전체 11688/0·ruff clean.
  safety-auditor 5초점(결정 무소비·인스턴스 상태·persist 하위호환/NaN·fail-soft·성능) 전부 반증 실패
  = **S0/S1/S2 0**(self-reviewed, no cross-model). 실데이터 채움 = 봇 재기동 후 첫 manage 틱부터.
- 잔여(트랙 밖·정보): write_json allow_nan=True 전역 latent = 별도 태스크 분리(파라미터 검증 소관).

---

## §6. red line·자가점검 (v3-quant-design 게이트)

- **hard/soft**: 전부 soft(bias=lean 이동·강등). 하드스톱·kill·1R·anti-martingale·진입생성 무접촉. ✅
- **고정 가중치 금지**: bias 는 eff 합산의 한 항이고 downstream clamp/min_axes 가 선점 = margin only. 명확
  신호(스톱 히트)는 bias 미참조. ✅ (context_multipliers 상시 곱셈 방식은 **기각** — 고정가중치화 위험).
- **매직넘버**: w_sector·cap 전부 env prior(코드 상수 금지)·shadow calibration. ✅
- **data-honest**: 섹터/flow None = bias 0(graceful·regime None 동형). 날조 0. ✅
- **섹터 복리(검수 #3)**: 진입 grade ⑤ × manage lean 이 같은 섹터 베팅 복리(pre-W1 동일 RS) — "이중계상
  아님"이 아니라 `w_sector` cap 을 grade 기여 고려해 보수적으로(1R·anti-martingale 안). SectorAlignment 미배선. 🟡
- **축 공선성(검수 #4)**: 시장 전체 flow 배제·상대 RS(시장중립)만 = regime 과 직교. ✅
- **LLM**: 무관(순수 수치 bias). ✅
- **측정**: 신규 신호(섹터 modulator)라 shadow forward 관측 — prior-first 로 배선하되 net-R cohort 로 보정.

---

## §7. 잔여·다음

- **pre-W1 = 관리 시점 조회 ≡ 진입 동결값**(검수 #5): sector_rs 는 일봉 기반 장중 불변이라 W1 전엔 관리
  시점 lookup 반환값 = 진입 시점값 = 동일(행동 차이 0). 관리 시점 조회 아키텍처는 **W1 이후에만 유효한
  forward-compat** — W1(실시간 섹터 FHPUP02140000·월요일 probe·거래대금 축) 배선 후 producer 만 교체
  (소비 무변)하면 장중 실시간 섹터 강도 + 섹터-레벨 flow(§2 배제했던 자금 축을 여기서 정당 확보)로 승격.
- 슬라이스 A→B→C 순·각 shadow 관측 후 다음. D(대시보드)는 A 후 언제든.
- 미장→국장 크로스마켓(전일 미장 레짐 컨텍스트)은 **범위 밖**(별도 트랙·Finnhub 클라이언트 소비 배선).
