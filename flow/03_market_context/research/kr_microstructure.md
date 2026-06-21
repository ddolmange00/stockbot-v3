# 한국시장 미시구조 — market_context 레이어 조사

> 대상: STOCKBOT V3 (KOSPI/KOSDAQ 자동매매) `flow/03_market_context` 설계 입력
> 작성: 2026-06-20 / 조사도구: Codex(GPT-5.5 xhigh, 인용 포함 2회), X(twitter CLI), YouTube 자막(VTT), V3 내부 코드 교차
> 규율(원칙 A): 모든 주장에 출처(URL/핸들/영상ID). 미확인은 명시. 추정 금지.
> ⛔ 원칙 G: 아래 신호는 **전부 measure-first 후보**(family={}). forward edge(net-of-cost·day-stratified·DSR/PBO) 통과 전 hard 가중 금지. hard block은 "거래 불가 사실"(정지/관리종목/단일가 체결불가/과대 스프레드)만.

---

## 0. 핵심 결론 (먼저)

1. **상한가 자석효과(magnet)는 "있다" 쪽 근거가 확인됨** — Du/Liu/Rhee(2009)가 KSE 거래·호가장 자료로 limit hit 직전 활동 가속을 보고. 단 공개 초록에 계수/bps 없음 → 자체 event study 전 방향성 hard 가정 금지.
2. **외국인 = 항상 smart money 아님** — Choe/Kho/Stulz(2005): 외국인 운용자가 국내 대비 체결성과 불리(매수 +21bp, 매도 +16bp). 최근 X 트레이더·preprint는 "기관 > 외국인" 주장 증가 → 기관에 약간 높은 prior, 단 확정 정설 아님.
3. **수급 정규화는 `net_buy/mcap` 우선, `net_buy/turnover` 보조**. retail 실전 cohort = "N일간 외국인·기관 순매수 상위에 반복 등장(반복횟수)".
4. **VI·동시호가 단일가 print는 일반 분봉과 성격이 다름** → VWAP/ORB/ATR 학습에서 별도 bucket으로 분리해야 신호가 안 깨짐.
5. **KOSPI/KOSDAQ는 하나의 임계값으로 섞으면 과적합** → 모든 z-score·decile·threshold를 시장(board)별 분리.

---

## 1. 가격제한폭 ±30% / 상한가 (price limits)

### 1.1 메커니즘 (확인)
- 일일 가격제한폭 = **기준가(전일 종가) ±30%**. **2015-06-15에 ±15% → ±30%로 확대**.
  출처: Kim & Jun(2018) arXiv 1805.04728 (확대 시점·대상 명시) — https://arxiv.org/pdf/1805.04728 ; KRX 영문 가이드(제한폭 항목) — https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf
  ⚠️ KRX 영문 PDF는 일부 페이지가 구(pre-2023) 호가표 + 일일제한 15% **오기**(stale) — 제한폭은 현 ±30%가 맞음(V3 내부 주석에서도 stale 판정). 출처: `/Users/ljm/STOCKBOT_V3/common/utils/kr_tick.py:6`
- 상한가 = `prior_close × 1.30`을 유효 호가단위로 **내림**, 하한가 = `prior_close × 0.70`을 **올림**(실무 보수 관행).

### 1.2 호가단위 (tick size) — V3 정본 (2023-01-25 개편, KOSPI=KOSDAQ=NXT 동일 격자)
| 가격대(원) | 호가단위(원) |
|---|---|
| < 2,000 | 1 |
| 2,000 ~ < 5,000 | 5 |
| 5,000 ~ < 20,000 | 10 |
| 20,000 ~ < 50,000 | 50 |
| 50,000 ~ < 200,000 | 100 |
| 200,000 ~ < 500,000 | 500 |
| >= 500,000 | 1,000 |
출처(V3 내부 1차, 독립 2출처 수렴): `/Users/ljm/STOCKBOT_V3/common/utils/kr_tick.py:8-16` (Samsung POP 개편 공지 + Hanwha 안내 수렴). ⚠️ 최종 권위 = KIS broker 실수용(`scripts/probe_kis_tick.py`). 보통주 한정(ETF/ETN/ELW 5원 정액 별도).

### 1.3 자석효과 / 사후수익률 (학술)
- **Magnet effect 확인**: Du, Liu & Rhee (2009), *International Review of Finance* 9(1-2):83-110 — KSE transaction + LOB 자료, limit hit 직전 시장활동 가속·quadratic time-to-hit로 magnet 보고. 공개 초록에 계수 없음. 출처: https://ideas.repec.org/a/bla/irvfin/v9y2009i1-2p83-110.html
- **±30% 확대 후 장중 실현변동성 증가**: Kim & Jun (2018) — 200대 대형주, 2014-07-01~2016-05-31 tick data. RV 변화율 **+3.60% / +9.30% / +8.13%** (t = 3.58 / 9.26 / 8.30). 출처: https://arxiv.org/pdf/1805.04728
- **사후 continuation/reversal bps는 한국 공개 초록서 미확인** → 자체 event study 필요(다음날 label: next_open_gap / next_open_to_close / next_close_ret / 3d·5d CAR).

### 1.4 IPO 첫날 (따상 → 현 규칙)
- 현 IPO 상장일: 시초가가 공모가의 **60%~400%** 범위에서 형성, 이후 그날 ±30% 추가 적용(2023 개편). "따상"(공모가 2배 시초 후 상한가)은 **역사적 용어**. 일반 ±30% 신호에 IPO 첫날을 섞으면 안 됨.
  출처(실전): X @maso961210, post 2013921931448500324 ("시초가 매수 ➡️ 공모가 400%(상한가)에 주문 ... 공모주 상장일 시초가 60~400%"). ⚠️ 정확한 현행 규정 KRX 원문 재확인 권장(uncertain).

### 1.5 측정 신호 (feature) + 초기 파라미터
- 거리: `dist_to_limit_up_pct = (limit_up/last) - 1`, `headroom_ticks`
- 버킷: NEAR ≤ 5% / MID 5~15% / FAR > 15% (촘촘: ≤1% / ≤3% / ≤5%)
- 큐: `limit_bid_queue_ratio = limit_bid_qty / cum_volume`, `queue_to_adv20 = limit_bid_qty / adv20_volume`
- 잠김: `touch_count`, `unlock_count`, `locked_ratio = locked_minutes_after_first_touch / remaining_minutes`, `close_at_limit_flag`
- first-touch 버킷: 09:00-09:30 / 09:30-11:00 / 11:00-14:30 / 14:30-15:20 / close auction
- continuation 후보 초기 임계(측정용): `locked_ratio>=0.7`, `unlock_count<=1`, `close_at_limit=1`, `queue_to_adv20>=0.20`, `first_touch<=11:00`
- 점상한가 = 시초부터 상한 고정·장중 이탈 거의 없음(locked-limit). 큐 ADV 대비 크고 unlock 적으면 continuation 후보, 큐 급감·unlock 반복이면 exhaustion 후보.

### 1.6 V3 시사점
상한가 근접 = **momentum magnet**일 수도, **ceiling resistance / exit liquidity**일 수도 → hard 매수금지/매수신호 둘 다 금지. `LIMIT_UP_NEAR`/`LIMIT_LOCK_STRONG`/`LIMIT_UNLOCK_WEAK` cohort로 저장 후 forward 측정. (V3 기존 `limit_up.py`·`overhead_supply.py`와 정합 — 하드 천장 거리는 이미 단일 가격만 stamp.)

---

## 2. VI — 변동성완화장치 (volatility interruption)

### 2.1 메커니즘 (확인)
- VI 발동 시 연속매매가 **2분 단일가매매**로 전환, VI 유발 주문은 잠재체결가로 즉시 체결 안 됨(=VI 중 호가창 가격은 체결가능가 아님).
  출처: KRX 영문 가이드 — https://global.krx.co.kr/contents/GLB/01/0109/0109000000/guide_to_trading_in_the_korean_stock_market.pdf
- 단일가 종료 = 2분 + 최대 30초 랜덤연장 → **2분~2분30초**.
  출처(교육·실전 corroboration): YouTube 자막 영상ID `YhuYV6ZSr3Y` (".ko.vtt": "2분간 단일가 매매로 전환 ... 시간은 최대 30초까지 연장 ... 2분에서 2분30초 정도").

### 2.2 정적 VI / 동적 VI 임계 (교차 확인: Codex + MDPI + YouTube 자막)
- **정적 VI(static)**: 정규시간 중 **전일 종가(또는 직전 단일가 기준가) 대비 ±10%** 이탈 → 2분 단일가.
- **동적 VI(dynamic)**: 직전 체결가 대비 급변. 표(MDPI 15(3):105 + YouTube 자막 일치):
  | 종목군 | 정규 연속매매 | 마감 단일가 |
  |---|---|---|
  | KOSPI200 구성종목 | ±**3%** | ±**2%** |
  | 그 외 KOSPI 일반 + KOSDAQ 전 종목 | ±**6%** | ±**4%** |
  - ETF/ETN은 별도 2/3/4/6% 체계.
  - KOSDAQ은 사실상 일반종목 6%/4% 체계로 봄. KOSDAQ150 별도 예외 여부는 **uncertain — KRX 재확인**.
  출처: Eom et al. MDPI *J. Risk Financial Manag.* 15(3):105 — https://www.mdpi.com/1911-8074/15/3/105 ; YouTube `YhuYV6ZSr3Y` 자막("코스피200 ... 3% 2% 3% ... 그 외 코스피 일반·코스닥 6% ... 정적VI 전일 종가 기준 10%").

### 2.3 KIS API 관점
- `inquire-price (FHKST01010100)` 응답에 `vi_cls_code` 실측. 시간외 `ovtm_vi_cls_code`. UN/NX 통합시세에서 일부 누락.
- VI 전용 TR = `FHPST01390000 / inquire-vi-status` — V3 probe 스크립트 존재, 장중 필드 실측 대기.
  출처(V3 내부): `/Users/ljm/STOCKBOT_V3/v3_discord/scanner/gates/stock_status.py`, `/Users/ljm/STOCKBOT_V3/scripts/probe_kis_microstructure.py`

### 2.4 측정 신호 + 파라미터
- `vi_type=static/dynamic`, `vi_direction=up/down`, `vi_ref_price`, `vi_trigger_price`, `release_gap_pct`, `release_spread_bps`, `time_since_release_sec`
- `post_release_ret_1m/3m/5m/15m/close`, `repeat_vi_count_same_day`, `pre_vi_volume_z`
- conditioning: KOSPI200 여부 / KOSDAQ 여부 / 시총 decile / 당일 시장수익률 / 상한가까지 거리
- 운영 초기: VI 중 신규진입 금지(체결가 오인 차단), release 후 60~180초 관찰. bullish reaccel = `release_price>pre_vi_ref ∧ 3분 VWAP hold ∧ post_vi volume pace≥p80`. exhaustion = `5분 내 release_price 하회 ∨ VWAP fail ∨ second down-VI`.

### 2.5 V3 시사점
post-VI momentum/reversal의 **안정적 학술 효과크기는 공개범위서 미확인** → VI는 방향성 prior 없이 **volatility regime marker**로 라벨만 쌓는다. up-VI가 `release_gap>0 ∧ post_3m>0`일 때만 momentum 후보 태깅(보수).

---

## 3. 외국인·기관·프로그램 수급 (investor flow)

### 3.1 메커니즘 / 데이터
- KRX는 투자자 유형별(외국인·기관·개인) 순매수/순매도 공시. 기관 하위: 금융투자·보험·투신·사모·은행·기타금융·연기금 + 기타법인·국가/지자체(정확한 현행 분류명 **uncertain — KRX/MDC 재확인**).
- 프로그램매매: 차익(KOSPI200 현물 basket vs 선물/옵션 basis) / 비차익(basket execution). 대형주·KOSPI200에 장중 impact 큼.

### 3.2 예측력 (학술 — 중요)
- **Choe, Kho & Stulz (1999)** *JFE* 54(2):227-264 — 1996-11-30~1997말 KRX trade data. 외국인 herding/positive-feedback 확인하나, **위기구간서 약화 + 외국인 대량매도가 추가 음의 abnormal return 만들었다는 증거는 없음**(=destabilize 근거 약함). 출처: https://ideas.repec.org/a/eee/jfinec/v54y1999i2p227-264.html
- **Choe, Kho & Stulz (2005)** *RFS* 18(3):795-829 — 외국인 운용자 체결성과가 국내 대비 불리: **매수 +21bp, 매도 +16bp 불리**(=정보우위 자명하지 않음). 출처: https://ideas.repec.org/a/oup/rfinst/v18y2005i3p795-829.html
- **"기관 > 외국인" 최근 주장(미검증 preprint)**: 2025 arXiv 2512.14134 — 기관 순매수강도/시총 50일 CAR가 Q4 **+12.12%**, Q1 **+4.65%**로 단조 증가 주장. **peer-review 전·검증 전** → 측정 후보로만. 출처: https://arxiv.org/pdf/2512.14134

### 3.3 실전 트레이더 패턴 (X — 매우 일관 수렴)
- **"N일간 외국인·기관 순매수 상위에 반복 등장"(반복횟수)** cohort가 retail 실전 핵심 발굴법:
  - @NNN_INV (post 2049769719889305962, 2052654331112120633, 2057744738347077738, 2055195129271722185): 주별로 "외국인·기관 순매수 순위에 반복해서 올라온 종목 리스트"를 집계 — 반복횟수가 신호.
  - @story5935 (post 2067756037709729855): 단타~단기스윙 = "1. 외국인 순매수 상위종목 → 추세매매 → 자동매매" (V3 워치리스트와 동형).
  - @moneynena (post 1986359357861134759, likes 610): "단타 = 당일테마·당일 수급·당일 이슈만 보면 됨"(수급이 단타 1순위).
  - **"기관 > 외국인" 최근 체감**: @lionsslugger (post 2067928405543424022) "외국인 수급 좋다고 꼭 오르지도 않더라 차라리 기관 수급이 유의미"; @nyasu00001 (post 2012392347032748538) HPSP "기관 지속 순매수 누적 ... 개인·외국인 매도 물량을 기관이 구조적으로 흡수"(흡수 패턴).
  - **외국인의 ETF/레버리지 회피거래 주의**: @ginipigi (post 2066469252044062892, likes 1352) "외국인이 삼전닉스 팔고 레버리지 ETF 매매 반복 ... 박스권 가둘 가능성"(=naive 외국인 순매수 신호 함정).

### 3.4 측정 신호 + 파라미터
- 정규화: `inst_nb_mcap_1d`, `foreign_nb_mcap_1d`, `retail_nb_mcap_1d` (**mcap 정규화 우선**, turnover 보조)
- rolling: `sum_3d/5d/10d`; streak: `consecutive_positive_days` = 2/3/5/10
- **ranking recurrence(반복횟수)**: 최근 5거래일 top-net-buy rank 20/50 안 `hits_5d>=2`(강 cohort `>=3`)
- decay weights: D0 1.00 / D-1 0.70 / D-2 0.50 / D-3 0.35 / D-4 0.25
- `dual_buy_flag`(외인+기관 동시 양), `net_buy/turnover >= 3%/5%/10%`, `net_buy/mcap >= 0.05%/0.10%/0.30%`, z `>=1.5/2.0`
- 프로그램: `program_net_value`, `program_net_accel_5/15/30m`
- label: 1/3/5/20/50거래일 market-adjusted CAR. decay horizon 측정.

### 3.5 V3 시사점
외인+기관 동반매수 = hard filter 아닌 **수급 family soft score**. **기관에 약간 높은 prior**(단 hard weight 금지). KOSDAQ 소형주는 외국인 flow가 늦게/왜곡되게 보일 수 있어 `board`·`mcap_decile`·`liquidity_decile`별 cohort 분리 필수. 외국인 보유한도(통신·방송·항공 등 법정한도)는 `foreign_room_pct=(limit_qty-held_qty)/listed_qty`로 신호화(종목별 한도 **uncertain — KRX/FSC 재확인**).

---

## 4. KOSPI vs KOSDAQ 구조 차이

### 4.1 확인된 규칙 차이
- 보통주 제한폭 ±30% 동일, 호가단위 동일(2023 격자).
- 동적 VI: KOSPI200(3%/2%) vs 그 외+KOSDAQ(6%/4%) — §2.2.
- sidecar: KOSPI = KOSPI200 선물 ±5%·1분 / KOSDAQ = KOSDAQ150 선물 ±6% + 지수 ±3%·1분 — §6.
- 세션: 정규 09:00~15:30, 연속매매 09:00~15:20, 종가 단일가 15:20~15:30, 결제 T+2. 출처: KRX 가이드 (위 §2.1 PDF).
- 정성: KOSPI = 대형주·반도체/수출/금융·KOSPI200 파생·프로그램 영향 큼. KOSDAQ = 중소형 성장주·바이오/테크/테마·개인 비중↑·변동성↑. (교육영상 `YhuYV6ZSr3Y`: "코스피=자본 300억 이상 대기업, 코스닥=중소·벤처". ⚠️ "300억"은 영상 진술·정확 상장요건 KRX 재확인.)

### 4.2 경험 profile — **seed prior만**(확정값 아님, 자체 산출 필수)
- KOSDAQ 실현변동성: KOSPI 대비 **1.3~2.0배** 후보
- KOSDAQ turnover/mcap: KOSPI 대비 **2~4배** 후보
- KOSDAQ 개인 거래비중: **70~90%** 후보 / KOSPI **45~65%** 후보
- limit/VI 빈도: KOSDAQ이 KOSPI 대형주 대비 **수배 이상** 후보
출처: Codex seed(2026-06-20) — 운영 seed일 뿐, 확정값으로 말하면 안 됨. 실엔진은 board별 decile baseline으로 `atr20_pct`·`turnover_mcap`·`vi_rate_60d`·`limit_hit_rate_252d`·`retail_share_20d`·`return_autocorr_1d/5d`를 따로 학습.

### 4.3 실전 (X)
- @wan_na_pl (post 2058383084303872482): "코스피=단타 준비, 코스닥=스윙종목 홀딩"(board별 스타일 분리 실전 인식).
- 변동성 인식: @dondekeuma23842 (post 2031191973265391748) "코스피 코스닥 여전히 변동성 ... 하루는 갭상승 하루는 갭하락".

### 4.4 V3 시사점
board별 동일 threshold = 과적합/왜곡. 모든 microstructure 신호를 `KOSPI large` / `KOSPI mid-small` / `KOSDAQ liquid` / `KOSDAQ illiquid`로 cohort 분리.

---

## 5. NXT (넥스트레이드) — 대체거래소 ATS

### 5.1 메커니즘 (확인)
- **2025-03-04 출범**, 한국 첫 ATS, KRX와 경쟁. 출처: Lexology — https://www.lexology.com/library/detail.aspx?g=b7449ec3-44e7-406a-b2dc-2c67bd37dba3
- 거래시간(NXT 공식): 프리마켓 **08:00~08:50**, 메인 **09:00~15:20**, 애프터 **15:40~20:00**. 출처: https://www.nextrade.co.kr/marketOverview/content.do
- 가격제한폭/시장안정장치 = KRX와 동일 운영 공지(동 출처). "기준가격 = KRX 종가"는 V3 기존 리서치·실무자료 기준 타당하나 **공식 원문 직접링크 미확보 → uncertain, NXT/KRX 재확인**.

### 5.2 KIS 실측 (V3 내부)
- `FID_COND_MRKT_DIV_CODE`: `J=KRX`, `NX=NXT`, `UN=통합`. UN 거래량 = J+NX 합산 실측.
  출처: `/Users/ljm/STOCKBOT_V3/docs/kis_nxt_probe_20260604.md`

### 5.3 실전 (X)
- 거래시간 연장 논쟁: @blazingbees (post 2067743780049211894) "거래소 프리마켓 접고 애프터마켓만 가나 ... 속도조절"(NXT 시간 운영 변동성 — 시간표는 변동 가능, 재확인 필요 신호).
- @hsy3811 (post 1887186714248286616): "3월 4일부터 국내주식 애프터마켓 ... 국내 첫 대체거래소 넥스트레이드".

### 5.4 측정 신호 + V3 시사점
- `nxt_volume_share = NX/(J+NX)`, `nxt_premium_bps = (NX_last-KRX_last)/KRX_last`, `pre_nxt_gap_from_krx_close`, `after_nxt_drift`, `nxt_leads_krx_flag`, `UN_volume_pace`
- 초기: NXT pre/after `volume_share>=10/20/30%`, `premium>=20/50bps`, `after_drift>=1/2/3%` → 다음 KRX open gap hit 여부를 forward 측정.
- **현 단계 = read-only price discovery만**(대표님 4결정 정합). NXT 체결/라우팅은 best-execution·venue VI 차이·세션 차이·주문유형 별도 설계 전 금지.

---

## 6. 세션·동시호가·단일가 + 사이드카/CB

### 6.1 세션 구조 (확인)
- 개장 단일가(동시호가): 08:30~09:00 주문수집 → 09:00 cross. 종가 단일가: 15:20~15:30. VI 단일가: 발동 시 2분. 연속매매 = 가격우선·시간우선. 점심시간 없음(2000년 이후 연속). 출처: KRX 가이드(§2.1 PDF).
- **왜곡**: 09:00 첫 체결 = 08:30~09:00 누적주문 clearing print(일반 1분봉과 성격 다름). 15:20~15:30 종가도 단일가 clearing(연속 price action 아님). VI 단일가 동일.

### 6.2 동시호가 실전 주의 (X)
- IPO 시초가 60~400% 주문(@maso961210 post 2013921931448500324) — 시초 단일가 메커니즘.
- @byungjun7218 (post 2067935066198777977): "개장 30분, 오후 1시 30분~장마감 집중 매매 / 오전 10시반~오후 1시 횡보 쉰다"(=U-shape midday lull 실전 인식, §6.4 정합).

### 6.3 사이드카 / 서킷브레이커 (현행, KRX 가이드)
| 장치 | 조건 | 조치 |
|---|---|---|
| CB 1단계 | 지수 전일대비 **-8% 이상** 1분 지속 | 시장 20분 중단, 취소만 허용, 이후 10분 단일가 |
| CB 2단계 | **-15% 이상** ∧ 1단계 대비 추가 -1% 1분 | 동일 중단 후 단일가 |
| CB 3단계 | **-20% 이상** ∧ 2단계 대비 추가 -1% 1분 | 시장 종료 |
| KOSPI sidecar | 09:05 이후 KOSPI200 선물 ±5% 1분 | 프로그램매매 호가효력 5분 정지 |
| KOSDAQ sidecar | KOSDAQ150 선물 ±6% + 지수 ±3% 1분 | 프로그램매매 호가효력 5분 정지 |
출처: KRX 가이드(§2.1 PDF). ⚠️ 정확한 단계별 부가조건은 KRX rulebook 재확인 권장.

### 6.4 장중 계절성 (intraday seasonality)
- KR 고유 U-shape 공개수치 충분히 미확인. Kim/Jun도 tick 변동성 분석이지 분단위 계절성 표 아님(출처 1805.04728). → **자체 산출 필수**: 최근 60거래일 `volume_z_by_minute`, `rv_z_by_minute`.
- 구간 라벨: open shock 09:00-09:05 / ORB 09:00-09:15 / midday lull 11:30-13:30 / close pressure 14:50-15:20 / close auction 15:20-15:30.
- 실전 corroboration: @byungjun7218(위 §6.2) — 오전·마감 집중, 10:30~13:00 횡보.

### 6.5 측정 신호 + V3 시사점
- `session_phase`, `auction_flag`(call auction 구간), `opening_auction_gap_pct`, `opening_print_volume/adv20`, `first_3m_continuation`, `closing_auction_impact=(close/15:19_last)-1`, `closing_auction_volume_share`, `continuous_only_vwap`
- 왜곡 flag: `abs(open_5m_ret)/median_abs_5m_ret_60d >= 3`, `close_auction_volume/day_volume >= 0.15`
- 신규진입 금지 구간: 08:30~09:00, 15:20~15:30, VI auction. ORB = 09:00~09:15 기본(첫 auction print 포함/제외 variant 둘 다 측정). close review = KRX 완료봉 안정화 위해 15:45+ 권장.
- **첫/마지막 봉을 일반 분봉 지표에 섞으면 안 됨** → `session_phase`·`auction_flag`·`continuous_only_vwap` 분리해야 VWAP/ORB/체결강도 신호가 깨지지 않음.

---

## 7. V3 구현 우선순위 (measure-first 후보)

1. `limit_up_distance + queue_strength` cohort (LIMIT_UP_NEAR / LIMIT_LOCK_STRONG / LIMIT_UNLOCK_WEAK). 기존 `limit_up.py`·`overhead_supply.py`와 정합.
2. `VI release reacceleration / fail` intraday timing signal (방향성 prior 없이 라벨 누적).
3. `foreign + institution dual accumulation` EOD soft family (mcap 정규화 + 반복횟수 recurrence, 기관 prior 약간↑).
4. `NXT pre/after price-discovery` → next-open invalidation/cohort (read-only).
5. `auction-distortion flags` → ORB/VWAP 입력을 continuous-only / auction-inclusive로 분리.

전부 family={}로 시작 → reject_tracker·tag forward verdict·intraday MFE/MAE로 lift(net-of-cost·day-stratified·DSR/PBO) 통과 후에만 가중. board(KOSPI/KOSDAQ)별 cohort 분리 의무.

---

## 8. 미확인(uncertain) 항목 — 라이브 점화 전 재확인 필요

- IPO 첫날 가격범위 현행 정확 규정(60~400% + ±30% 적용 세부) — KRX
- 기관 하위 분류 현행 명칭 — KRX/MDC
- 종목별 외국인 보유한도 최신값(통신·방송·항공 등) — KRX/FSC
- NXT "기준가 = KRX 종가" 공식 원문, NXT 거래시간 변동 여부(프리/애프터 조정 논의 중) — NXT/KRX
- KOSDAQ150 동적 VI 별도 예외 여부 — KRX
- CB/sidecar 단계별 부가조건 정확 문구 — KRX rulebook
- 한국 VI 사후 momentum/reversal 효과크기 — 공개 학술 미확인(자체 event study)
- 상한가 hit 사후 next-day continuation/reversal bps — 공개 학술 미확인(자체 event study)
- KOSDAQ vs KOSPI 경험 profile 수치(§4.2) — 전부 seed, 자체 산출 필요
