# us_flow/execute — U5 자료조사 (미장 주문경로)

> 2026-07-13. 근거 = 외부 1차출처(github.com/koreainvestment/open-trading-api main·로컬 byte 검증) +
> 내부 실사(BrokerOrderClient·OSM 소속). V2 postmortem = `docs/reference/v2_us_autotrade_postmortem_2026-05-15.md`.
> ⚠️ **order-path = 추정 절대 금지**. 아래 계약은 1차출처 verbatim 확정분과 "미확인"을 엄격 분리한다.

## §1. ★ V2 사고 승계 (비타협 요건 — 이 문서의 존재 이유)

`docs/reference/v2_us_autotrade_postmortem_2026-05-15.md`: 2026-05-14 KIS 해외 실매매에서 **주문
`rt_cd=0`(접수=PENDING)을 체결(FILLED)로 오해석 → STUB 반복 매도/재매수 churn → daily DD -15.9% →
FULL AUTOEXEC NO-GO**. V2 실코드 원문도 이 교훈을 담고 있다(레퍼런스 707–771행): "rt_cd=0 은 '접수'일
뿐 체결 아님. filled_qty=0. fill_poller 가 inquire-ccnl polling 으로 실제 체결 시 FILLED 처리".

**∴ U5 비타협 3원칙**: ①`rt_cd=0` = **PENDING(합법 상태)** ≠ FILLED — 발주 응답만으로 체결 단정 금지
②FILLED 판정 = **별도 체결조회(ccnl) 폴링으로 `ft_ccld_qty` 누적 > 0** ③반복 주문 = churn 가드
(intent 멱등키 + 동일심볼 N회/분 상한)로 원천 차단.

## §2. KIS 해외 실전 주문 계약 (1차출처 verbatim 확정 — 2026-07-13)

> 확정 방법: open-trading-api main 저장소 raw 파일 로컬 byte 검증 + 공식 data.csv(column_mapping).

### 2-A. 주문 제출 [v1_해외주식-001] — `POST /uapi/overseas-stock/v1/trading/order`
- **TR**: 실전 매수 `TTTT1002U` / 매도 `TTTT1006U` · 모의 매수 `VTTT1002U` / **모의 매도 = 미확인**
  (저장소 자기모순 — 문서 `VTTT1001U` vs 코드 전송 `VTTT1006U`; 실전-only 구현이면 무영향).
- **body params**(verbatim): `CANO`·`ACNT_PRDT_CD`·`OVRS_EXCG_CD`·`PDNO`·`ORD_QTY`(str)·`OVRS_ORD_UNPR`
  (str·**시장가류도 "0" 입력**·공란 금지)·`ORD_DVSN`·`ORD_SVR_DVSN_CD`("0")·`SLL_TYPE`(**매수=""·매도="00"**)·
  `CTAC_TLNO`("")·`MGCO_APTM_ODNO`("").
- **OVRS_EXCG_CD 주문계 = `NASD`/`NYSE`/`AMEX`**(시세계 NAS/NYS/AMS와 **별개** — 확정). 미국 분기 =
  `ovrs_excg_cd ∈ {NASD,NYSE,AMEX}`.
- **ORD_DVSN 코드표(미국)**: 매수 `TTTT1002U` = `00`지정가·`32`LOO·`34`LOC(**시장가류 없음**) / 매도
  `TTTT1006U` = `00`·`31`MOO·`32`LOO·`33`MOC·`34`LOC. 모의는 매수/매도 **00 지정가만**.
  → **롱온리·limit-only 설계와 정합**: 진입(매수)은 00/32/34 만 = 시장가 매수 코드 자체가 부재.
- **hashkey = 미사용**(공식 샘플 주석: "현재는 hash key 필수 아님, 생략 가능"). 헤더 = Content-Type
  json + Bearer + appkey/appsecret + tr_id + custtype "P" + tr_cont.
- **응답**: `rt_cd`("0"=접수 성공)·`msg_cd`·`msg1` · output = `KRX_FWDG_ORD_ORGNO`(조직번호)·
  `ODNO`(주문번호)·`ORD_TMD`(주문시각). **rt_cd=0 = 접수(PENDING)·체결 아님**(§1).

### 2-B. 정정취소 [v1_해외주식-003] — `POST …/trading/order-rvsecncl`
- **TR**: 실전 `TTTT1004U` / 모의 `VTTT1004U`. body = CANO·ACNT_PRDT_CD·OVRS_EXCG_CD·PDNO·
  `ORGN_ODNO`(원주문 ODNO)·`RVSE_CNCL_DVSN_CD`(**01 정정·02 취소**)·ORD_QTY·OVRS_ORD_UNPR(취소 시 "0")·
  MGCO_APTM_ODNO·ORD_SVR_DVSN_CD("0"). 응답 output = KRX_FWDG_ORD_ORGNO·ODNO·ORD_TMD.

### 2-C. 미체결 조회 [v1_해외주식-005] — `GET …/trading/inquire-nccs` · TR `TTTS3018R`
- params: CANO·ACNT_PRDT_CD·`OVRS_EXCG_CD`(**NASD = 미국전체 조회**·공백 시 다음조회 불가)·`SORT_SQN`·
  CTX_AREA_FK200/NK200(pagination·헤더 tr_cont M/F). 응답: odno·orgn_odno·pdno·sll_buy_dvsn_cd·
  `rjct_rson`(거부사유)·`ft_ord_qty`·`ft_ccld_qty`·**`nccs_qty`(미체결수량)**·ft_ord_unpr3·ft_ccld_unpr3.

### 2-D. 체결내역 [v1_해외주식-007] — `GET …/trading/inquire-ccnl` · TR 실전 `TTTS3035R`/모의 `VTTS3035R`
- ⚠️ V2 경로 사고: `inquire-ccld`(404) → **`inquire-ccnl`** 정정(실코드 852행). params: CANO·ACNT_PRDT_CD·
  `PDNO`(전종목 "%")·ORD_STRT_DT/ORD_END_DT(YYYYMMDD 현지)·`SLL_BUY_DVSN`(00/01/02)·`CCLD_NCCS_DVSN`
  (00전체/01체결/02미체결)·OVRS_EXCG_CD(전종목 "%")·`ODNO`(**주문번호 검색 불가·"" 필수**)·FK/NK200.
  응답 핵심: **`ft_ccld_qty`(체결수량)·`ft_ccld_unpr3`(체결단가)**·nccs_qty·`prcs_stat_name`(처리상태명)·
  rjct_rson_name·odno·orgn_odno. **FILLED 판정 = ft_ccld_qty 누적**(§1).

### 2-E. 잔고 [v1_해외주식-006] — `GET …/trading/inquire-balance` · TR 실전 `TTTS3012R`/모의 `VTTS3012R`
- ⚠️ V2 경로 사고: `inquire-present-balance` → **`inquire-balance`** 정정(1400행). params: OVRS_EXCG_CD
  (**잔고선 NASD=미국전체·NAS=나스닥 별도** — 주문계와 또 다름!)·`TR_CRCY_CD`("USD")·FK/NK200.
  응답 output1: `ovrs_pdno`·`ovrs_cblc_qty`(잔고수량)·`ord_psbl_qty`(주문가능)·`pchs_avg_pric`(매입평균)·
  now_pric2. output2: tot_evlu_pfls_amt·frcr_buy_amt_smtl1 등.

## §3. 내부 지형 — 재사용/미러 판정 (BrokerOrderClient·OSM)

- **`BrokerOrderClient` Protocol**(`trade/execute/broker_order_client.py:57` — FORBIDDEN): 4메서드
  (submit_buy/submit_sell/cancel/…)·`OrderAck` 반환(TYPE_CHECKING import from kis_order_client).
  안전계약 6종 docstring(재시도 금지·order-id broker-durable fail-closed 등).
- **`OrderState` 머신**(`trade/execute/order_state_machine.py:50` — FORBIDDEN): PENDING_SUBMIT/
  ACKNOWLEDGED/PARTIALLY_FILLED/FILLED/PENDING_CANCEL/CANCELLED/PENDING_REPLACE/REJECTED·transition 표·
  threading.Lock. import = `trade.execute.paper_broker`(OrderType/Side) + trade.shared 만.
- **판정(U4 shadow 선례 동형 — 미러)**: KR OSM/Protocol 승격은 **KR 라이브 주문 안전코어를 건드림** =
  최고 위험. 데드라인·안전 우선(owner "차근차근 정확하게")이라 **US 전용 미러 신설**을 택한다:
  `us_trade/execute`에 UsOrderState(PENDING 합법·V2 postmortem 반영)·UsOrderAck·UsKisOrderClient
  (§2 계약 verbatim)·fill poller(ccnl)·reconciler(fail-closed)·churn 가드. KR 무접촉. 승격은 KR/US
  둘 다 안정화된 뒤 별도 리팩터 슬라이스(§6 일괄)로 — 지금은 아님.

## §4. probe (미확인 — 라이브 점화 전 실계좌 실측 필수·shadow 무관)

| # | 항목 | 닫힘 |
|---|---|---|
| P-U5-1 | 실전 주문 상태 전이 실측(rt_cd=0 후 ccnl 반영 지연·부분체결 시퀀스) | 라이브 점화 직전 실계좌 소액 1주 왕복(owner 게이트) |
| P-U5-2 | 분수주 미지원 경계(V2: int 절삭·1주 미만 IGW00007 사전거부) | 실전 주문 body 검증 시 재확인 |
| P-U5-3 | ORD_DVSN 34(LOC) 종가배팅 접수 시각/체결 규약 | 라이브 실측(종가 세션) |
| P-U5-4 | rate-limit 실전 20/s 주문경로 실측 + EGW00201 재시도 정책 | 라이브 점화 전 |
| P-U5-5 | 미체결/잔고 OVRS_EXCG_CD 코드 불일치(주문 NASD/NYSE/AMEX vs 잔고 NASD/NAS/…) reconcile 영향 | reconciler 구현 시 코드 매핑 테이블 명시 |

## §4-b. 검수 findings 귀속 (safety-auditor 2026-07-13 MERGE-OK 오프라인 게이트)

- **F1 sub-$1 가격 포맷(S2) = ✅ 즉시 수정**: `_fmt_us_price` 밴드-aware(≥$1 2소수·<$1 4소수) —
  us_tick 서브페니 격자 보존(2소수 고정이 매도 미달/매수 초과 유발하던 결함). pin 테스트 2.
- **F3 org_no 반쪽 계약(S3) = ✅ 정합화**: 해외 cancel 은 ORGN_ODNO 만 사용(§2-B) — 요구하나 미사용
  하던 org_no 파라미터 제거. UsOrderAck.org_no 는 여전히 결측 허용(해외 취소 불요라 무해).
- **F2 naked(reconciler 미구현) = ✅ 구현**: `us_fill_reconcile.apply_fills`(ccnl 델타·lost-ack 복구)+
  `reconcile_open_orders`(nccs 대조·불일치=UNKNOWN 진입동결). submit 예외 후 flat 오판을 구조 강제.
- **F4 RESOLVE cum 미조정(S3·latent)**: UNKNOWN→FILLED resolve 가 cum_filled_qty 를 재조정 안 함 —
  reconciler 가 진실 소유(FILL 이벤트 선반영) 전제라 의도적이나, 러너 배선 시 resolve 직전 cum 정합
  프로토콜 명시 필요. 귀속 = U5 러너 통합 슬라이스.

## §5. 검수 요건 (order-path = 최상 강도)

safety-auditor(deep-review order-path 렌즈 다보트) + **Grok 모델-독립 교차**(order-path = 예약 소환
대상·internal_review.md §8) + narrow-verifier. 라이브 점화 = owner 게이트 + 점화 체크리스트 US판.
