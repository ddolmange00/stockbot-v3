# flow/04 Phase 2-② — day/swing 스코어링 포크 설계 v2 (박사토론 REFINE 반영)

> **상태: 설계 v2** (자료조사 → 박사토론 5렌즈 REFINE → 재설계. Codex 최종검수 대기). 코드 변경 0.
> Multi-Sleeve Book §4-B. 대표님 결정(2026-06-23): 차별화 입력 파이프라인 신설 + 이론 prior로 채움(손추측 금지·
> 논문/실코드 근거) + 섀도우 사후검증.
> **v1 → v2 사유**: 박사토론(퀀트·KR시장·과적합·V3구조·measure규율 5렌즈·codex 교차)이 v1 §3을 **구현 불가**로
> 판정(family_scores 통로 비구현 + per-factor IC substrate 부재 + 0.7-anchor 잠금 = CRITICAL 3). 전체 박제 §8.
>
> **대표님 의도와 정합(핵심)**: 박사토론 "측정 substrate 먼저"는 대표님 "사후검증"의 **선결조건**(검증할
> per-factor 측정 채널이 현재 코드에 부재). prior는 섀도우 score에 **즉시 운영**(equal-within-family로·실작동·
> off-묵힘 아님)되되, **per-factor IC를 병행 측정**해 forward 보정 → 대표님 "채우고 돌려 검증" + 박사토론
> "측정·과적합 방지" 동시 충족.

---

## 0. 문제
`candidate_ranker.py:229-231` = `context_score == intraday_potential_score == swing_context_score == round(scout_score,2)`
(동일복사). `family_scores`는 §6.7로 26신호 전부 `{}` → `aggregate()` 항상 0. day/swing 실가중 부재.

---

## 1. 자료조사 종합 (검증완료 — v1 유지, 요지)
- **DAY edge**: OFI/체결강도(Cont 2010 arxiv 1011.6402, 분 decay) > intraday momentum(Heston 2010 arxiv 1005.3535) > RVOL(Gervais 2001) > VWAP/ORB/gap(**낮은 신뢰·학술 약함**).
- **SWING edge**: 12-1 momentum/RS(Jegadeesh-Titman 1993 ~1%/월) > 52주고점(George-Hwang 2004) > SUE/PEAD(Bernard-Thomas) > 수급streak > MA/ADX(품질확인용) > Piotroski(부실회피).
- **부호반전**: 단기급등 DAY`+`/SWING`0~-`; connors/oversold SWING`+`/DAY`-`; gapup DAY`+`/SWING`-`.
- **정규화 골격(qlib/alphalens 9/9 검증)**: winsorize p1/p99 → **rank pct**(z보다 안정)·log1p(비율형)·robust z median/MAD cap[-3,3]·available-weight renorm·**None-not-zero**. rank-then-weighted-sum.
- **맹신금지 적발**: codex가 Choi-Choi-Kang(1211.6517)을 "KR reversal" 출처로 **환각 오부착**. KR reversal 우세는 별도 근거(KOSPI200 weekly contrarian)로 **low-confidence**·방향만 사용·V3 forward 검증(원칙 G).
- 내부 인벤토리: DAY=intraday_signals·execution_strength·obi·foreign_member_trend·broker_flow / SWING=trend_state·rs_rating·factor_momentum·weekly_bars·pullback·vcp·connors_rsi·htf_support·차트16·supply_flow·piotroski·sue_pead / both=news·dart·volume_surge·gapup. 모든 신호 `*Params` frozen → prior 주입점 명확.

---

## 2. 구조 사실 + 박사토론 적발

| 사실 (실코드) | 함의 |
|---|---|
| `SpecialistVote.family_scores`만 수치통로([scanner_models.py:89]) | day/swing 신호별 가중 운반 **불가** ↓ |
| `aggregate()` _FAMILIES 8키 whitelist([family_score_aggregator.py:13,29]), unknown 키 **drop** | D1 "자유 dict 확장" = **silent no-op** |
| `max()` 집계([:30]), 음수 시작값 0.0([:24]) | 동일family 신호 뭉갬·음수 penalty `max(0,neg)=0` **소멸** |
| `rank()` 입력 = scout survivor(rvol≥1.5·scout≥40, [cheap_scout_runner.py:11-12]) | 안정 universe 아님·N<30 시 rank-pct 무의미 |
| per-factor raw가 측정 runner에 없음(backtest_overfitting_runner는 최종 RANK vs net만) | **forward IC 보정 substrate 부재** |
| `rank()` 정렬키 `(-context_score, symbol)`([candidate_ranker.py:75]), RANK_QUOTA reject=ranked[top_n:] | 정렬 불변 시 측정 무오염, but 코드 가드 부재(prose 약속만) |
| `_req_score`/`_parse_family_scores` 0-100 밖 raise | 음수/경계위반이 write 죽임(quarantine 위반) |

---

## 3. 아키텍처 v2

```
specialist: raw 측정값만 emit (self-normalize 금지) ──▶ 신규 signed-factor 채널
        │   (SpecialistVote에 raw_factors: dict[str,float] 신규 필드, family_scores와 분리)
        ▼
rank() 진입점 (전체 후보 batch, 단일 정규화 SSOT):
   안정 universe 위 winsorize p1/p99 → rank pct (mid-rank·zero-disp→None·N≥30 honest-None)
        │
        ├── day_profile (equal-within-family·부호/카테고리) 결합 ──▶ intraday_potential_score 0-100
        ├── swing_profile (동) 결합 ──▶ swing_context_score 0-100
        └── per-factor raw snapshot 영속 (측정전용·랭킹 inert) ──▶ forward IC runner

context_score = scout_score 유지 (정렬 불변 = drift-guard 테스트로 계약화)
```

### 채택 결정 (박사토론 → owner 권고)
- **D1 통로 = 신규 영속 필드** (`SpecialistVote.raw_factors` + `RankedCandidate.day_factor_scores/swing_factor_scores`). family_scores 위에 얹지 않음(aggregate→writer round-trip서 소실). 대표님 Q2 "family_scores 활용"은 구조적 불가 판명 → 신규 필드가 그 의도(신호별 day/swing 가중)를 실현.
- **D3 정규화 = ranker batch 단일 SSOT**. specialist self-normalize 제거(이중정규화·dispersion 손실 차단) → 슬라이스 충격 "26 specialist 변경"→"raw emit 필드 추가"로 축소.
- **정규화 universe = 안정 liquid universe**(scout survivor 아님; krx_rs_provider·rs_rating min_symbols 선례) + **N≥30 honest-None**.
- **결정론 계약 명문화**: finite-only(비유한→None 보존)·mid-rank([market_regime.py:286] 재사용)·zero-dispersion(max==min)→None·동률 mid-rank+canonical symbol. batch-size 의존은 "같은 batch 재현성"으로 한정.
- **음수 penalty**: 음수 weight 금지 → `aggregate` risk-invert 선례([family_score_aggregator.py:34-35]) 동형으로 "higher=safer" 양수 factor로 뒤집거나, composite 0-100 산출 후 별도 bounded subtraction(clamp 0-100). available_weight 임계는 **양수 weight gross 기준**.
- **drift-guard 회귀테스트(슬라이스 3 전제)**: rank() 정렬키가 intraday/swing score를 절대 안 씀·context_score==scout_score·intraday/swing score가 sort/quota/sleeve선택/human label에 미진입을 계약으로 박음(§4-B sleeve 독립 정렬 진입 시 회귀 즉시 포착).

### Codex 최종검수 v2→v3 보정 (thread 019ef292, REFINE)
- **None 계약 충돌(신규 CRITICAL) 해소**: `RankedCandidate.intraday/swing_score`는 `float` 0-100 필수([scanner_models.py:109]·`_req_score` 강제·[candidate_schema.py:556]). honest-None을 score에 직접 넣으면 writer hard-fail/fabricated fallback. → **score는 0-100 유지**(available 부족 시 0 아닌 부분가중; coverage는 별도 필드 또는 schema nullable 확장=별도 슬라이스). None은 **측정 snapshot에만**(랭킹 score 아님).
- **universe scope = factor별 명시(신규 CRITICAL 2 해소·codex 발전)**: full universe 아닌데 그리 부르면 측정 오염. 3 scope 명명: **`clean_ohlcv_universe`**(cheap OHLCV·RS·일봉 — 더 넓게) / **`scout_survivors`**(rank 입력·rvol≥1.5·scout≥40) / **`intraday_top_cap`**(OBI·거래원·외국계 = intraday_top_n cap만, [scan_orchestrator.py:292]). **DAY 미시구조 = `intraday_top_cap` 내부 rank로 정직 시작**(full universe raw 자체가 없음). SWING cheap OHLCV/RS만 더 넓은 universe 검토. rank()는 scout survivor만 받으므로([:358]) full-universe raw는 별도 공급(후속 슬라이스).
- **IC substrate 신설(CRITICAL 3)**: `engine.shared.quant.information_coefficient.spearman_ic` primitive 존재([:89])하나 raw factor snapshot **저장/로드/join 모델 부재** → S0에서 신설.
- **계약 가드**: `SpecialistVote.raw_factors: dict = field(default_factory=dict)`(다수 생성지점 파손 방지) · `CandidateItem.to_dict()/_parse_candidate_item` 새 필드 read/write 양방(unknown 미보존 → write-only 방지). `SELECTION_POLICY`는 정렬 scout 유지면 OK, day/swing score가 quota/정렬 진입 시 새 policy 분리.
- **anchor 운용상수 pre-register**: `prior_w=k/(k+n_eff)`의 k·n_eff·sign-flip 기준을 frozen 상수로 사전등록(손튜닝 통로 차단).

---

## 4. day/swing profile prior v2 (equal-within-family + 부호/카테고리)

> **cardinal 22수치(v1 §4) 폐기** — "학술 커버를 쓴 curve-fit"(과적합 렌즈, git `583e125`서 삭제한 hand-weight
> 재충전). prior가 인코딩하는 것 = **(a) factor의 DAY/SWING 소속 (b) 부호(+/penalty) (c) 카테고리(momentum/
> reversion/flow/quality)** 뿐. **크기는 family 내 균등**. 차등 weight는 forward IC가 FDR-significant ∧ sign-stable로
> 측정한 뒤에만(§5).

**day_profile 카테고리(+, equal-within-family)**: `intraday_momentum`(Heston) · `rvol_pace`(Gervais) · `execution_strength` · `volume_turnover`(log1p) · `news_velocity` · `institutional_flow`(외인/기관 — **volume서 분리**·KR 최강 단기 alpha). **보류/강등**: `order_book_imbalance`(static OBI≠signed-OFI·KR bid-wall 부호 미검증 → **prior 0/shadow**, 체결후 가격반응 cohort 검증 후 positive). `gapup`은 `normal_gap`(+)·`limit_lock`(→limit_up 축)·`VI_release`(제외/별도) **3 분리**. penalty: `negative_disclosure`(bounded subtraction).

**swing_profile 카테고리(equal-within-family)**: `momentum`(rs_rating·factor_momentum·52w breakout — **block↓**) · `reversion`(connors·oversold·tail·pullback — **block↑**, KR reversal 방향) · `trend_quality`(trend_state·weekly MTF) · `value_quality`(piotroski·sue_pead) · `accumulation`(supply_flow·short_cover·credit) · `support_structure`(htf_support hold+/broken−·level_confluence). penalty: `negative_disclosure`·`overextension`.

**KR momentum/reversion (D2)**: codex 글로벌(momentum 1순위)과 KR reversal 우세가 충돌 + broad claim low-confidence → **글로벌/KR 2-prior를 named frozen 경쟁가설로 pre-register**(Harvey-Liu-Zhu data-snooping 해독제). prior엔 방향만(momentum block↓·reversion block↑), 수치는 forward A/B. equal-within-family면 두 block 동일가중 시작 + KR 부호.

### 4-b. 외부 차용 prior 후보 (forward A/B 대상·pre-register 2026-06-26, `~/aibrain` stocks 도메인)

> 외부 라이브러리(IBD·Minervini 고전 셋업) 차용. **floor 준수**(원칙 G): sign-only·frozen·**LIVE 가중 0**·S4 forward IC(FDR/DSR joint) 통과 전 승격 금지. KR-적응 caveat 명시. shadow 측정 전용 named 경쟁가설로 등록(손튜닝 통로 차단).

- **`ibd_recency_rs` (momentum family 대체-입력 가설)**: 현 momentum = `rs_rating`(KrxRsRatingProvider top-N liquid percentile). IBD 구성은 **최근 분기 2배 가중** 상대수익 → `rs_raw = (cum_ret×2 + cum_ret_{t-63d}) / 3`, 그 다음 KRX 안정 universe 횡단면 percentile(rank_pct×100). 가설: 최근성 가중이 KR 단기 모멘텀에서 균등 1년 누적보다 forward IC 높다. **A/B = `ibd_recency_rs` vs 현 `rs_rating`**(같은 momentum block, 동일 universe·non-overlapping/purged). frozen 상수 = `{recent_mult:2, lookback_d:252, recent_anchor_d:63}`(US IBD 원전·KR 재추정은 forward 후). ⚠️KR-adapt: S&P 벤치 아닌 KOSPI/KOSDAQ 지수 상대, 거래정지·상장폐지 survivorship 가드. **현 rs_rating affine LIVE 불변**(§168)·이건 측정 후보일 뿐.
- **`minervini_trend_template` (trend_quality 후보 sub-signal)**: 8-point stage-2 상승추세 boolean — `close>SMA150>SMA200` ∧ `SMA150>SMA150_{t-20}`(150 상승) ∧ `close>SMA50` ∧ `close≥1.3×52wk_low`(52주저 30%+ 위) ∧ `close≥0.75×52wk_high`(52주고 25% 이내). 현 trend_quality = `trend_state`(SMA/ADX/Donchian 5-vote)+weekly MTF. 가설: Minervini 템플릿 통과 여부가 trend_quality 내 추가 +부호 ordinal로 forward IC 기여. sign-only(+)·frozen 경계(US 원전 상수)·equal-within-family. ⚠️KR-adapt: 거래일 기준 SMA 윈도우(252영업일≈52주)·우선주/관리종목 제외. **trapezoid/cardinal 금지**(§175 과적합 가드)·boolean ordinal만.

**둘 다 BUILD 게이트 = S4 forward IC primitive**(measurement 경로 provider 배선·§S4·owner #1). 봇-off·forward 데이터 부재 상태선 정의 등록만(forward 측정 primitive unfunded 인정·§10 owner #1과 동일 성격).

---

## 5. 구현 순서 v3 (S0 측정 substrate 먼저 — codex 권고)

> ⚠️ `factor_normalize.py`(순수함수)부터 시작 **금지**(소비자 없어 off-묵힘). **측정 snapshot이 첫 슬라이스**.
> 각 슬라이스 봇-off·trade-inert·Codex 검수.

- **S0. 측정 snapshot (첫 슬라이스·byte-identical)**: `ranked` 전체(writer top_n 절단 전) scanner-private factor snapshot 영속. candidate JSON **byte-identical 유지**. 기존 값만 적재(scout_score·rvol_score·level_proximity_score·close_strength·rank·run_id·scan_profile·selection_policy). 테스트: rank 불변·candidate body 불변·reject 수/blocked_gate 불변·snapshot=full ranked 수. → forward IC join substrate 토대.
- **S1. raw_factors 채널 + 일부 enricher**: `SpecialistVote.raw_factors`(`field(default_factory=dict)`·raw만·self-normalize 금지) + 한두 enricher raw 채워 snapshot 합류. 정규화/score 출력 아직 X.
  - **구현 완료 ✅ (채널 인프라 + raw-vote 분리)**: ①`scanner_models.SpecialistVote.raw_factors: dict = field(default_factory=dict)` ✅(생성 61곳 default·byte-identity). ②`factor_snapshot.FactorSnapshot.raw_factors` + `to_dict` omit-if-empty ✅. ③`scan_orchestrator` snapshot 생성 시 `specialist_votes` raw_factors dict union 병합 ✅. ④enrich raw=measurement vote ✅. ⑤테스트 ✅.
  - **⚠️ Codex 검수 NO-GO (thread 019ef2fb) — MAJOR: selection-conditioned raw 누락**: `intraday_vote`/`execution_strength_vote`가 votes 없으면(below-vwap·no-orb·neutral) None 반환 → 그 후보의 `vwap_dev_pct`/`buy_strength_pct`가 snapshot **누락**. 결측이 "positive tag 조건" 종속 → S2 횡단면 정규화 시 factor 분포 위로 편향(설계 §2 scout-survivor 오염과 동형 한 단계 더). (byte-identity·raw 출처·trade-inert·fail-soft·_merge 미소비는 검증 통과. MINOR=union key 충돌 last-wins·현재 키 안 겹침·future 네임스페이스 가드.)
  - **✅ raw-vote 분리 완료 (measurement-only vote·편향 해소)**: `intraday_measurement_vote`(votes=[]·family={}·key_levels={}·signal 있으면 votes 무관 raw 수집[vwap_dev_pct·orb_vol_ratio·buy_strength_pct])를 `enrich_intraday`가 항상 추가. `intraday_vote`/`execution_strength_vote`는 votes만 원복(raw 제거). below-vwap/neutral도 raw가 snapshot 도달(selection-conditioned 편향 차단). measurement vote 빈 값이라 _merge/aggregate/tag/writer 무기여=byte-identity. snapshot union 단일 source 충돌 0(MINOR 자연 해소). enrich_intraday 개수 +1=engine_name 기반 테스트 조정. **Codex 재검수 GO-able(C/M/m 0)**. 신규 테스트 4(measurement 수집·편향 차단 회귀·intraday_vote raw 빈·to_dict raw)·pytest 4351 회귀 0·ruff clean.
- **S2. 정규화·결합 순수 함수 ✅ 함수+단위테스트 완료(미커밋·S3와 함께 커밋)** `engine/ranking/factor_normalize.py` — `normalize_batch`(횡단면 mid-rank pct·`market_regime._percentile_rank` 재사용·finite-only·N≥30 None·zero-disp None·결정론; rank robust→winsorize/log1p monotone 불변이라 불필요)·`combine_profile`(available-weight 재정규화 가중평균·coverage<0.60 None·양수 weight만·음수 penalty는 S3 composite 후 bounded subtraction). 단위테스트 9 passed·ruff clean. **S3와 묶어 dangling 회피**(소비자=S3 ranker·다음 firing 통합 시 Codex+함께 커밋).
- **S3. ranker 통합 ✅ 완료 (day score 분리·swing은 S3b 대기)** — `rank()`가 `_apply_profile_scores`로 횡단면 batch 정규화(normalize_batch) + `DAY_PROFILE`(intraday raw equal-within-family) 결합 → **intraday_potential_score 실제 분리**(229-230 해소). `context_score`=scout 유지(정렬·top_n·reject 불변·drift-guard 5테스트). None→scout fallback·fail-soft. **Codex GO-able(C/M/m 0)**. ⚠️`swing_context_score`는 `SWING_PROFILE` 빈(swing raw 부재·S1 intraday만) → scout fallback(231 미해소).
- **S3b. swing measurement vote (swing raw·231 해소)** — swing 신호(rs_rating·factor_momentum·trend_state·htf_support·pullback·connors 등)를 measurement vote로 raw emit(S1 intraday 동형) → `SWING_PROFILE` 채움 → swing_context_score 분리. **day/swing 완전 분리 = 대표님 목표 완성**(S1이 intraday raw만 한 귀결·점진). swing raw 부호: momentum block↓·reversion block↑(KR 보정·§4 D2).
- **S4. per-factor forward IC runner** — 기존 측정통제 **재사용**(`engine/shared/quant/stratified_test.py` day-clustering CMH · `tag_day_stratified` BHY FDR · `backtest_overfitting_runner` DSR/PBO). horizon별 non-overlapping/purged block. naive per-date Spearman 병렬경로 **신설 금지**. IC가 FDR-significant∧sign-stable∧≥60일(권장 ≥200) 통과 후에만 차등 weight 승격(confidence-decaying anchor `prior_w=k/(k+n_eff)`·pre-register 상수 + hard sign-flip override).

---

## 6. 잔여 리스크 v2
1. **이론 prior 과적합** → equal-within-family로 자유도 최소화 + forward IC 게이트(원칙 G·§9).
2. **specialist raw emit** = SpecialistVote 계약 변경(byte-identity 영향) → 별도 슬라이스 격리·Codex.
3. **KR reversal 보정 불확실**(low-confidence) → 2-prior pre-register·forward A/B.
4. **안정 universe 선정** → scout survivor 회피, liquid universe 정의 필요(krx 선례).
5. **정렬 불변** → 진입 결정 미변(dashboard 표시·Phase 3 sleeve 독립 선별 선결, drift-guard로 계약).
6. **IC substrate 비용** = per-factor snapshot 영속 + runner 신설(측정 우선 트랙 비용).

---

## 7. 출처
codex thread 019ef292(방법론·실코드). 검증 agent(qlib processor.py·alphalens performance.py·arxiv·DOI 9/9). 박사토론 wf_3c069c20(5렌즈·codex 교차). 내부 인벤토리(engine/signals 전수).

---

## 8. 박사토론 박제 (wf_3c069c20 — 5렌즈·codex dual-source)

**CRITICAL (실코드 확정)**: ①family_scores 통로 비구현(frozen 8필드·whitelist drop·max 뭉갬·음수 소멸) ②forward-IC per-factor substrate 부재(채우면 보정불가 off-묵힘) ③0.7-anchor 잠금(죽은 0.22 prior가 live 0.03 reversion 능가, IC=-0.51 필요).
**MAJOR**: AUC-0.49 함정 재발(hand-weight 재충전)·scout survivor 정규화 오염(N<30·SE~9pp)·OBI 0.09 정의오류(static≠OFI·KR bid-wall 부호반전)·외인기관 수급이 미검증 OBI보다 낮게 priced·swing momentum:reversion 7.3배 vs KR reversal 충돌·60일 IC 추정불가(t=0.54)·음수penalty가 renorm 분모 오염→0-100 경계 raise·D3 무오염이 코드가드 없는 prose·day 0.67 intraday feed 의존→장초반 None·이중정규화·gapup이 ±30%/VI 3regime 평균화.
**owner decisions**: D1=신규필드(family 위에 X) · D2=글로벌/KR 2-prior pre-register·방향만 · D3=ranker batch 단일·안정universe·N≥30 · 구현순서 역전(측정 먼저) · prior 형식=equal-within-family + signed conduit(둘 다).
**lens conflict 해소**: Quant 정교함(signed conduit) vs 과적합 단순함(equal-within-family) = **통로는 signed factor 운반·prior 크기는 균등·차등은 IC 후** 한 점 수렴. KR 단정 vs 과적합 low-confidence = 방향만 prior·수치는 2-prior A/B.

---

## 9. Codex 최종검수 박제 (thread 019ef292, v2→v3 REFINE)

**신규 CRITICAL(실코드)**: ①None 정직성 vs `RankedCandidate.score: float` 0-100 필수 계약 충돌(writer hard-fail·[scanner_models.py:109]·[candidate_schema.py:556]) ②"안정 liquid universe"가 ranker에 실재 안 함(`rank()`=scout survivor만·[:358]·DAY enrich=`intraday_top_n` cap만 raw 보유·[:292]) ③per-factor IC substrate 부재(tag_verdict=engine_votes만·[tag_verdict.py:160]·runner=rank/tags만·[backtest_overfitting_runner.py:436]·`spearman_ic` primitive는 있으나[:89] raw snapshot join 모델 없음).
**MAJOR**: `SpecialistVote.raw_factors` default 없으면 전역 파손(다수 생성지점)·candidate schema unknown field 미보존(write-only·[:302,545])·reject_tracker accepted_count/RANK_QUOTA 기존 부채 상속([:362])·anchor 운용상수 미pre-register.
**MINOR**: `stratified_test.py`=`engine/shared/quant/`·`SELECTION_POLICY`는 score가 quota/정렬 진입 시 분리.
**첫 슬라이스 권고**: factor_normalize 순수함수 X(off-묵힘) → **S0 측정 snapshot 먼저**(byte-identical·기존 값만). **발전**: 정규화 scope factor별 명시(clean_ohlcv_universe/scout_survivors/intraday_top_cap)·DAY는 intraday_top_cap 내부 rank로 정직 시작·SWING cheap OHLCV/RS만 더 넓은 universe.
**판정**: REFINE → v3 반영 완료. S0(측정 snapshot)부터 구현(다음 세션·byte-identity·trade-inert).

---

## 10. swing 스코어링 방법 (S3b 설계 — codex 자료조사 2026-06-23·github agent·박사토론 대기)

> day(intraday linear mid-rank)와 달리 swing 신호는 **4종 분리**(codex thread 019ef292·문헌 근거). day 분리(S3·
> 229-230)는 완료. S3b는 이 방법으로 swing_context_score 분리(231). github factor 스코어링 agent·박사토론·Codex 후 확정.

**4종 스코어링(신호 성격별):**
- **monotonic percentile(linear)**: momentum(rs_rating·factor_momentum rating 1-99 → `((rating-1)/98)*100`·**후보군 재rank 금지**=full-universe percentile 유지·scout survivor 표본선택 회피)·SUE positive rank. 근거 JT1993·GH2004·Blitz residual.
- **hump/bucket(비선형)**: reversion(connors_rsi·pullback_ratio·tail drop) `trapezoid_score(bad_lo·good_lo·good_hi·bad_hi)` — 적정 과매도/눌림=100·극단(falling knife·trend break)=0. config bucket prior(connors 5-25=100·pullback 0.90-0.95=100·tail 5-12%=100). 조건부 cap(DOWNTREND∧¬support→≤40·disclosure→≤30). **linear rank 금지**(Lehmann/JT1990 단기반전=loser sort 평균반전·극단↑ 아님).
- **ordinal map**: trend_state{UPTREND:100·SIDEWAYS:50·DOWNTREND:0}·htf_support{RECLAIM:100·HOLD:80·NEAR:55·BROKEN:0}·piotroski bucket{0-2:0·3-4:25·5-6:55·7:80·8-9:100}. DOWNTREND **hard-exclude 금지**(reversion archetype서 trend_quality=0일 뿐·support reclaim이면 reversion 살아남).
- **saturating/cohort**: supply streak `100*(1-exp(-streak/3))`·short_cover ordinal(70·강세동반 90)·credit_drop cohort·level_confluence count saturation{1:30·2:65·3:85·4+:100}. **linear 금지**(10일 streak≠2배 alpha).

**합성**: `swing_context_score = mean_available_family_scores(momentum·reversion·trend_quality·value_quality·accumulation·support_structure)` → `apply_bounded_penalties(disclosure·overextension_1m·support_broken)`. equal-within-family(§4)·forward IC 후 차등.

**KR D2 2-prior(pre-register·과적합 회피)**: `global_momentum`(momentum + linear·reversion hump pullback/reversion archetype만·1m overextension penalty) vs `kr_reversion`(momentum capped unless support/trend confirms·reversion hump broader·overextension stronger). shadow 병렬·forward IC/stratified/DSR-PBO 전 승격 금지(Harvey-Liu-Zhu·Bailey-LdP).

**day linear 부적합(별도 처리)**: connors·oversold·tail·pullback·trend·piotroski·streak·short·credit·htf·level. **linear OK**: rs_rating·factor_momentum rating·SUE positive rank·flow intensity.

**구현 함의(S3b)**: SWING_PROFILE을 단일 linear weight dict로 못 둠 → 신호별 스코어러(trapezoid·ordinal·saturating·percentile) + family 합성. factor_normalize에 hump/ordinal/saturating 스코어러 추가 또는 swing 전용 모듈. measurement vote가 raw emit(S1 동형)·스코어러는 ranker. **⚠️규모: day(S3 linear 1함수)보다 큼 — github agent·박사토론·Codex 검수 후 확정·점진 구현.**

### 박사토론 종합 (wf_328cc79e·5렌즈+github OSS agent·REFINE → swing LIVE path 확정)

**충돌 3 해소(실코드 ground-truth)**:
- **(a) momentum = CODEX(재rank 금지·만장일치)**: rs_rating은 `krx_rs_provider` build 시점 **top-N liquid(~500)** 횡단면 percentile(upstream 고정·rs_rating.py:90-97). `normalize_batch`(scout survivor·rvol≥1.5·N<30·SE~9pp) 통과 시 `P(F≤x|scout_passed)` = selection-conditioned 오염·day-to-day drift. → **affine `((rating-1)/98)*100`·normalize_batch BYPASS·재rank 금지**. ⚠️scope = **provider top-N liquid**(NOT scout_survivors·NOT clean_ohlcv·hard contract).
- **(b) reversion = HYBRID anti-overfit**: hump 방향 이론 정당(Lehmann/JT1990·극단 falling-knife=edge 아님·linear 부호 오인코딩) but trapezoid 4경계×조건부 cap×4 factor = ~20-30 hand-tuned = Conviction 0.49/git 583e125 재발. **quantile-bucket primitive 부재(verified·grep 0)**. → **LIVE = coarse direction-only band·기존 frozen params 재사용**(ConnorsRsiParams oversold=15·oversold_strong=5·PullbackParams lo/hi·~1 DoF·신규 4점 상수 금지)·**trapezoid = pre-registered shadow**·hump 타당성 = **per-date quantile-bucket forward(BUILD 필요·CMH/BHY-FDR/DSR-PBO 위)로 earn**. DOWNTREND cap = archetype trend_quality=0(신규 cap 상수 X).
- **(c) categorical = AGENT(grouping/conditioning·4/5)**: trend_state·htf 순수 StrEnum(cardinal 부재). codex cardinal(UP:100·SIDE:50) = 거리 날조(등간격 미검증)·combine_profile linear mean에 hand-weight 밀반입=AUC-0.49 축소판. → **equal-step ordinal(순서/부호만·UPTREND>SIDEWAYS>DOWNTREND·fitted gap 없음)** + state를 **stratification/conditioning 키**로(이미 SUPPORT_ZONE_*·LEVEL_CONFLUENCE_n cohort·candidate_ranker.py:225-258·중복 금지). DOWNTREND hard-exclude 금지(trend_quality=0·support-reclaim reversion 생존).

**swing LIVE path 확정(sign-only·equal-within-family·DAY_PROFILE 불변 일관·과적합 0)**: momentum=affine(BYPASS·drift-guard 테스트=pool-percentile·survivor-rank 아님)·reversion=coarse band(frozen)·trend/support=equal-step ordinal+conditioning·value=piotroski equal-step ordinal+SUE monotone rank·accumulation=bounded presence+flow intensity monotone rank(scout_survivor scope·legit). **trapezoid/cardinal/saturating(decay 3 미검증)=전부 shadow/measurement(LIVE 금지)**.

**owner 결정 5건(대표님 검토)**: ①**quantile-bucket forward 측정 primitive 부재(load-bearing)** → build now(reversion/accumulation hump/saturation earn 해금) vs S3b coarse-only ship·defer(봇-off·forward 없어 defer 자연·forward 측정 primitive unfunded 인정). ②dual-path(momentum BYPASS vs combine_profile 0-100)·drift-guard 테스트 승인. ③scope contract HARD code(momentum top-N liquid·reversion scout_survivor·intraday cap·S1 leak 방지). ④KR D2 2-prior=hypothesis 2배·correlated A/B·60일 IC unestimable(t=0.54·≥200일)·decision rule 사전고정(sign-stable ≥2 disjoint cohort)·KR reversal low-confidence(Choi 환각·forward서 momentum 우세면 reversion sign flip). ⑤flow/OBI cohort-only defer·Phase 3 sleeve 소비는 flow 검증 후(KR 최강 alpha 누락/오부호 방지).

**과적합 가드 7**: equal-within-family/sign-only(day 불변)·frozen params 재사용(신규 상수 0)·equal-step ordinal·quantile-bucket 측정(BUILD·DoF pre-register)·forward IC gate(FDR/DSR **joint** across families+priors)·selection-conditioned-raw **unconditional emit**(S1 fix 동형)·cardinal-averaging category-error guard(combine_profile mean·sign-only ordinal만 LIVE).

**→ S3b LIVE 구현(coarse·과적합 0·owner #1 무관 가능·봇-off)**: swing measurement vote(raw unconditional·S1 동형) + family 스코어러(momentum affine·reversion coarse·equal-step ordinal·bounded presence) + SWING_PROFILE sign-only + scope contract + drift-guard. quantile-bucket(검증·#1)·trapezoid shadow·KR D2 2-prior = 후속·봇 가동·forward·owner.

**구현 진척(S3b-2~6 완료·`candidate_ranker.SWING_FAMILIES`)**: reversion(connors band half-open·pullback band closed)·trend_quality(trend_state equal-step ordinal)·support_structure(SUPPORT_ZONE 태그 ordinal)·value_quality(piotroski/SUE **coarse grade 태그** 2-level binary). family 2-level available-mean(`_swing_family_scores`)·context_score(정렬) 불변·day byte-identical·trade-inert·각 Codex GO. ⚠️**value_quality SUE = §171 "monotone rank" 미구현**(raw sue_value 미노출) → **coarse PREMIUM/DRIFT binary가 LIVE**(§168 coarse-LIVE 규율 정합), **SUE monotone rank(raw sue_value 횡단면 normalize)는 momentum(rs_rating·횡단면 universe 레이어)과 함께 후속 deferred**. 잔여 family = **momentum**(rs_rating affine·BYPASS normalize·provider top-N liquid universe 별 레이어)·**accumulation**(flow intensity·kr_flow) → 둘 다 횡단면/flow 데이터 레이어라 owner #5(flow defer)·#3(scope contract)와 함께 봇-가동/forward 게이트.

**[S3b-7 momentum 완료]**: rs_rating affine(`momentum_affine` ((r-1)/98)*100·BYPASS normalize_batch=per-candidate scorer라 횡단면 재rank 안 함·N<30서도 분리=universe percentile 직접). rs_rating_vote가 rated 전부 rating raw를 unconditional emit(mid-pack 포함·중간은 votes=[]·selection-bias 차단). ⚠️**provider-path 주의(Codex MINOR)**: rs_rating provider(KrxRsRatingProvider)는 **live PREMARKET_DAILY**에만 배선 → momentum family는 거기서 populate. `measurement_close`(shadow 측정) 경로는 rs_rating provider 미주입(기존 토폴로지·sector_rs/residual momentum 동일) → momentum absent→scout fallback(graceful). **S4 forward-IC로 momentum edge 측정하려면 measurement 경로 rs_rating 배선 필요 = forward-measurement 후속**(owner/S4·scoring substrate와 별개). **잔여 봇-off LIVE family = accumulation(flow·owner #5 defer)뿐** → 5/6 family 완료, swing 스코어링 substrate 사실상 소진(나머지는 forward/owner 게이트).
