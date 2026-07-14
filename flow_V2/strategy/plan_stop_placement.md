# strategy 계층 — 진입 손절 배치 업그레이드 설계 (구조·진입TF 기반)

> **이 파일 = 진입 시나리오의 손절선(stop) 배치를 "프로 트레이더처럼" 재설계하는 SSOT(본문).**
> 현재 시스템(엔진 사전) = [README.md](README.md) · 상위 = [../README.md](../README.md) · 동적 관리(짝) = [../manage/plan.md](../manage/plan.md).
> **실행 슬라이스 ID = PLAN S1** ([../PLAN.md](../PLAN.md)) · 감사 갭 G1·G7 = [../FLOW_MAP.md](../FLOW_MAP.md) §3-E.
>
> **작성 근거 (2026-07-13, attended·opus)**: owner 지시 = "진입 전 시나리오 세울 때 손절선을 하드코딩 %가 아니라
> 진짜 전저점·**TF별 전저점**·봉 구조로 제대로 설계. 그래야 −44% 같은 게 안 나온다." + **메타 규율**: "예시 하나를
> point-fix 말고, 예시를 든 *이유(원리)*로 설계하라." → 이 문서는 특정 종목/값이 아니라 **일반 원리**를 박는다.
>
> **북극성**: 스탑 = "어디서 내 진입 논지가 *틀렸다*고 증명되는가"를 **진입 타임프레임의 실제 구조**로 정하고,
> 사이즈는 그 거리에서 파생한다(1R 고정). 인간 트레이더의 이 판단을 규모·일관성으로 재현. red line = 스탑 먼저·
> 사이즈 나중(절대 스탑을 사이즈에 맞추지 않음)·raise-only·1R 예산 고정.

---

## 0. 근본 원인 (실측 정정 — 원리 수준)

**증상**: 국장 shadow 손실들의 스탑이 진입가 −22~−43%. 스탑에 안 닿고 흘러 time_stop 소액손절.

**근본 원인 = 스탑을 *상위(일봉) 타임프레임 구조*로 잡는다** (진입은 장중인데). 실측:
- 진입 시각 **30분봉 전저점** = −2~−9% (007610 −2.3%·006340 −9.1%·035890 −5.3%·119850 −8.5%).
- **일봉 전저점** = −16~−37% (같은 종목). → 일봉 구조는 원천적으로 멀다.
- 스탑 소스(`spec.stop_source`)가 `support_zone_lo`/`support` 등 **일봉 스케일 레벨**로 해석됨([strategy_spec.py](../../trade/strategy/strategy_spec.py)·[level_map.py:167](../../trade/levels/level_map.py) `_FAMILY_TF` = D). `stop_source=None`(현재 3개)은 tier-ATR 폴백으로 더 벌어지나, **핵심은 None 여부가 아니라 소스의 타임프레임**.
- 문헌 CONFIRMED: "일봉 swing low는 S/R 존·추세 확인용, **스탑은 진입 TF 구조로**"(crosstrade·colibritrader). 상위 TF일수록 스탑이 노이즈에 비례해 넓어짐.

→ **원리: 진입 TF를 스탑 TF와 일치**시켜야 −44%가 안 나온다. 하드캡으로 뭉개는 것(band-aid)이 아니라 *올바른 구조*를 쓰는 것.

---

## 1. 이미 있는 자산 (싹 조사 — 재사용 최대·원칙 3)

내부 전수(researcher·직접 재대조). **골격 대부분 존재 — 배선만 프로급으로 고치면 됨.**

| 자산 | 상태 | 재사용 |
|---|---|---|
| **swing/pivot 탐지** `detect_swings` | 존재·순수·causal·look-ahead-safe([_swings.py:95](../../trade/levels/producers/_swings.py)) | ✅ **핵심 재사용** — 단 현재 일봉 전용 호출. **분봉 시퀀스 주입**(duck-typed `.high/.low/.close`)+파라미터 재보정으로 진입TF pivot 산출 |
| KR 분봉 파이프 | 존재([kis_intraday_provider.py](../../trade/observe/providers/kis_intraday_provider.py)·1m OHLCV) | ⚠️ **top-20만**(`INTRADAY_FETCH_TOP_N`)·soft·스캔시점 동결 = 데이터 관문(§4) |
| R:R 게이트(다층) | **DONE** | ✅ risk_engine min_rr_day 2.0/swing 3.0 하드 REJECT·portfolio_gates·watcher chase 강등 — "스탑 멀면 거르기" 이미 작동([risk_engine.py:69](../../trade/risk/risk_engine.py)) |
| 1R 자동 사이징 | **DONE** | ✅ qty=risk_amount/(entry−stop)·스탑 멀수록 자동 축소·너무 작으면 reject([risk_sizer.py:305](../../trade/shared/quant/risk_sizer.py)) |
| 전략별 stop_source 규약 | **DONE** | ✅ breakout=resistance/prior_high·pullback=support_zone_lo·ORB=orb_low·VWAP=vwap. **화이트리스트 확장**만 필요 |
| 스탑 산식 SSOT | **공유** | ✅ `_finish_plan`(표시)·`risk_sizer.size_long`(실주문)이 `_K_STOP_ATR`/버퍼 상수 **동일 SSOT**(드리프트 가드 강제·risk_sizer.py:132) = 이원화 낮음 |
| ORB range_low | 유일 실재 분봉 구조 | ✅ 09:00~15 레인지 저점([intraday_signals.py:185](../../trade/strategy/signals/specialists/intraday_signals.py)) — 진입TF 스탑의 씨앗 |

**결론: 신규 최소 = (a)`detect_swings` 분봉 재호출 얇은 producer (b)진입TF swing-low를 stop_source 화이트리스트에 추가 (c)분봉 fetch 관문 확대.** 나머지(R:R·사이징·SSOT·전략규약)는 이미 프로급으로 있음.

---

## 2. 설계 — 진입TF 구조 스탑 (문헌 CONFIRMED 7규칙·전부 prior→shadow)

원리 = "스탑 먼저(진입TF 구조), 사이즈 나중(1R), 못 맞추면 스킵". 값은 전부 env·shadow 보정(매직넘버 금지).

1. **스탑 TF = 진입 TF.** 진입TF `detect_swings` 최근접 swing low − **0.5×ATR(진입TF)** 버퍼. (일봉 swing low 는 스탑 아님 — S/R 존·thesis-invalidation 참조로만.)
2. **hybrid "둘 중 넓은 것" + ATR floor.** `stop = wider( 진입TF_swing_low − 0.5ATR , entry − 2.5×ATR_swing )`; 구조 거리 <1×ATR 이면 ATR floor(스윕 방지). — 타이트-하지만-유효.
3. **봉 구조 타이트 대안.** 강세 반전봉 진입 = 반전봉 저점 −버퍼 or 봉 midpoint(50%) 종가 무효. 거래량 평균이상 확인 필수.
4. **R:R 게이트(이미 있음·유지).** `rr=(target−entry)/(entry−stop) < min_rr` → 스킵. 넓은 스탑은 여기서 걸러짐.
5. **사이징(이미 있음·유지).** qty=1R/스탑거리·너무 작으면 스킵("스탑 억지 타이트닝 금지"·계좌 서서히 죽는 길).
6. **트레일(보유 중·manage 소관).** Chandelier HH(22)−3×ATR raise-only(기존 불변식 정합·[manage/plan.md](../manage/plan.md)).
7. **shadow 캘리브레이션.** 승리 거래 MAE/스탑거리 ∈ **[0.5, 0.85]** 목표 — 벗어나면 버퍼/배수 재보정(원칙 G·측정 게이트).

**전략별 차등(원리 유지·기존 규약 확장):** breakout=돌파레벨 재이탈(진입TF)·pullback=진입TF 지지 하단·ORB=레인지 저점·
reversal=반전봉 구조. 즉 stop_source 를 **진입TF 해석**으로 승격하고 화이트리스트에 `intraday_swing_low` 추가.

---

## 3. 왜 이게 "진짜 동적/프로"인가 (메타 규율 반영)

- 특정 5종목 −44% 를 캡으로 막는 게 아니라, **어떤 종목이 와도 진입 TF 구조로 스탑을 잡으니** −44%가 구조적으로 안 나옴.
- 스탑은 "편하게 잃을 %"(하드코딩)가 아니라 **진입 논지가 틀렸음을 증명하는 구조 레벨**(thesis-invalidation과 동일 축·[manage/plan.md §4](../manage/plan.md)).
- 이 값들(버퍼 0.5ATR·스윙 2.5ATR·R:R 2/3·MAE 0.5~0.85)은 **문헌 prior → shadow 실측 보정** — 7건에 fit 안 함.

---

## 4. 데이터 관문 — 전 후보 분봉 커버 (owner 2026-07-13: "모든 후보 KIS로·확장 필요하면 확대")

**top-20 캡은 표시/측정 예산 편의로 그은 임의선 — 스탑엔 전 후보가 진입TF 구조를 가져야 한다. 캡 제거·확장.**

- 현재: `INTRADAY_FETCH_TOP_N=20`([scan_runner.py:878](../../trade/infra/scan_runner.py))·분봉 enrich = 종목당 **4-13콜 페이지네이션**. 전 후보(~40) 스캔시점 fetch = 160-520콜/스캔 = rate-limit 부담.
- **효율 원리(전 후보를 싸게 커버): 스탑은 *실제 진입하는 후보*(하루 몇 개)에만 필요** → 스캔시점 전 후보 무거운 페이지네이션 대신, **arm/진입 시점에 진입 후보만 분봉 fetch**(현재 세션 1-2페이지·소수 심볼). 스캔은 관측 태그(ORB/VWAP)만 top-N 유지해도, **스탑용 진입TF 구조는 진입 직전 fresh fetch**로 전 후보 커버가 저렴해짐.
- **용량 확장(둘 다 열어둠·owner 승인)**: (a)`INTRADAY_FETCH_TOP_N` 상향/제거 (b)스탑 전용 arm-time 분봉 fetch 경로 신설 (c)rate headroom = **quote-split 2번째 앱키**(P2-6·계좌없는 시세전용·[security.md](../../.claude/rules/security.md)) 로 분산. rate-limit 실측(probe)로 (a)vs(b) 예산 확정.
- **US 분봉 = 미배선**(P-U3-4/U4b·`us_trade` 분봉 fill 미완) → us_flow 귀속, 파이프 배선 후 동형.

→ **원리: 전 후보가 진입TF 스탑을 갖는다**(20위 컷 폐기). 스캔시점 전량 fetch가 비싸면 arm-time fetch 로, 그래도 부족하면 quote-split 키·fetch 확대. 일봉 폴백은 분봉 파이프가 아예 없는 경로(US 미배선)에만 정직 표기.

**데이터 소스 확장 순위 (rate headroom):**
1. **KIS quote-split 2번째 앱키**(1순위) — `KisQuoteOnlyConfig` = 계좌 필드 부재 = **구조적 주문불가**·데이터 경로 안전(P2-6·[security.md](../../.claude/rules/security.md)).
2. **토스 Open API = 조건부 폴백만** (owner 2026-07-13 "필요하면 활용" 승인·단 [[reference-toss-api-evaluation-20260628]] 함정 유효): ⚠️**시세-only 스코프 없음(S2)** — 단일 토큰이 주문까지 → 데이터 경로에 order-capable 토큰 유입 = order-safety 충돌. 시세원 marginal(KR 분봉 제공 여부 미확인). **선결**: (a)분봉 OHLCV 실제 제공 확인 (b)재발급 키(과거 노출) (c)주문가능 토큰 데이터-경로 격리 설계. 미충족이면 warnings/실거래 보조로만(평가 결론).

---

## 5. 슬라이스 (구현 순서·각 단위 오프라인 검증 후)

| # | 슬라이스 | 재사용/신규 | 상태 |
|---|---|---|---|
| S-U1 | 진입TF swing-low producer — `detect_swings`에 분봉 주입(파라미터 재보정) → `intraday_swing_low` KeyLevels 필드 | detect_swings 재사용 | [x] 2026-07-14 (`compute_intraday_swing_low`·intraday_vote stamp·candidate_writer 전파·8 TDD·trade-inert) |
| S-U2 | `_STOP_SOURCES` 화이트리스트 확장 + 전략별 stop_source 를 진입TF 해석으로 승격 | strategy_spec 확장 | [x] 2026-07-14 (`resolve_stop_source_level` 단타×daily-scale 게이트→intraday_swing_low 우선·S03d/S05만·safety-auditor 검수 No-S0·F1 shadow structure_lo 가드 근본수정·8 TDD) |
| S-U3 | 스탑 산식 = hybrid wider-of-two + ATR floor (`_finish_plan`·`risk_sizer` **공유 SSOT**로) | 기존 SSOT 확장 | [x] 2026-07-14 (판정: 기존 min-floor 1xATR·buffer 0.4ATR SSOT 가 "너무 타이트/스윕" 방어를 이미 수행 → 별도 wider-of-two 신설 불요·§7-6 via-negativa. 버퍼값 캘리브레이션=S-U6) |
| S-U4 | 봉 구조 타이트 대안(반전봉/midpoint) — 해당 진입 전략만 | 신규(선택) | [ ] |
| S-U5a | 스탑용 arm-time 분봉 fetch 경로 — 진입 후보만 fresh 분봉→진입TF swing-low (전 후보 저렴 커버) | 신규 경로 | [ ] |
| S-U5b | `INTRADAY_FETCH_TOP_N` 캡 상향/제거 + quote-split 키 분산 — **KIS rate-limit probe로 예산 확정** | 관문·probe | [ ] |
| S-U6 | MAE 캘리브레이션 감사(shadow) — 승리 MAE/스탑 ∈ [0.5,0.85] | 측정 배선 | [ ] |
| — | (US) 분봉 파이프 배선 후 동형 적용 | us_flow 귀속 | [ ] |

> R:R 게이트·1R 사이징은 **이미 배선** — 이 업그레이드는 "스탑을 진입TF로 타이트하게" + "그 스탑을 두 경로 SSOT로"가 핵심.

---

## 6. 안전 불변식 (제약)

- **스탑 먼저·사이즈 나중** — 절대 스탑을 사이즈에 맞추지 않음(리스크 예산 파생).
- **raise-only** — 진입 후 스탑 확대 금지([stop_manager.py:21](../../trade/manage/stop_manager.py)).
- **1R 예산 고정** — qty=1R/스탑거리·너무 작으면 스킵.
- **look-ahead 금지** — swing/ATR 전부 완료봉·`detect_swings` causal(trailing leg 제외).
- **표시 == 실주문 스탑 SSOT** — `_finish_plan`/`risk_sizer` 이원화 금지(드리프트 가드 유지).

## 7. 잔여 (해소 메커니즘 + 귀속 트랙 · feedback-risk-residual-plan)

| 위험 | 닫는 법 | 귀속 |
|---|---|---|
| ~~**F2 표시/실행 이원화(safety-audit S2)**~~ ✅ **해소(2026-07-15)** — ①EV replay = `60d34ec`(extract_stop_map→`resolve_stop_source_level` 실행 stop 재현·구파일 scenario_stop 폴백) + ②표시 parity = `intraday_stop_override` SSOT 헬퍼 추출(executor+build_trade_plan 공유)로 스캐너 표시 `scenario_stop` 도 단타×daily-scale 은 intraday 반영. **부수 교정**: watcher chase R:R 게이트(scenario_stop 소비)가 실제 실행 stop 으로 판단 → daily 넓은 stop 기반 false IMMEDIATE→QUEUE 강등 제거(단조·실행 R:R 하드게이트 재검 유지). +5 TDD·safety-auditor 검수. | ✅ 닫힘 | — |
| **S03d/S05 shadow 코호트 population shift(safety-audit info)** — 과거 stop_too_wide 로 거부되던 진입이 이제 통과 → 코호트 구성 변화. | 재-baseline 후 net-R 읽기(과거 코호트와 직접 비교 금지). | **M-manage**(PLAN §3) |
| 분봉 fetch 확대 rate-limit 실측(probe) · US 분봉 파이프 | probe + us_flow 배선 | S-U5 · us_flow |
| 진입TF `detect_swings` 파라미터(reversal 1.5%·leg 5) 분봉 재보정값 | 승리 MAE/스탑 ∈ [0.5,0.85] 캘리브레이션 | **S-U6** |
| **표시 버퍼 env-드리프트(safety-audit S3 latent·사전존재)** — 표시 stop 버퍼는 하드코딩(`_K_STOP_ATR=0.4`·`_K_STOP_MIN_ATR=1.0`·trade_plan.py:50-51), 실행은 env(`STOP_BUFFER_ATR`/`STOP_MIN_ATR`·risk_sizer). 기본값 일치라 현재 무해(F2② 파리티 성립)이나 operator 가 env override 시 표시≠실행 재발산. | 드리프트 가드 테스트(두 소스 동일 강제·기존 P0-2 드리프트 가드 동형 확장) 또는 표시도 env 소비. | **infra**(config-drift 가드) |
| self-reviewed, no cross-model | 라이브 점화 직전 Grok 교차 | Phase L |

- 이 설계와 [manage/plan.md](../manage/plan.md)(동적 관리)는 한 쌍 — 진입TF 타이트 스탑이 있어야 1R 사이징·동적 관리·2차진입이 전부 제 스케일로 작동.
